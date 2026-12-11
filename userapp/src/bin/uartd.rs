//! uartd：UART 服务进程（M5a 驱动出核；M5b 闭环升级为"行服务"）。
//! 授权三件套（驱动的分歧篇的星核版）：
//!   ① MMIO 访问权：spawn 注入 0x1000_0000 页 U|RW 无主映射（内核不经手）；
//!   ② 数据面：共享通信页（客户端 VA 0x0200_0000 ↔ 本进程 BASE+pid*4096，同帧）；
//!   ③ 事件面：req 通道（客户端 WRITE + 内核 irq 桥 OP_IRQ）+ per-client ACK 通道。
//!
//! 读路径（M5b 闭环）：RX 中断 → 字节回显 + 行组装 → 行完整后写入【读者】
//! （shell，pid=2）的 comm 页槽 → OP_RXLINE(seq,len) → 等 shell ACK 才复用行缓冲
//! （M5a 单缓冲竞态教训的对称应用：ACK 前不覆写）。等待期间的完整行进 held 队列
//! （容量 4，溢出响铃丢弃）。写路径保持忙等（ch9 结论）。
//! 死相问卷（T8 ADR）：无状态（行缓冲可丢）/ shell 的 OP_ACK 永不到达被发现 /
//! 重启即愈（M5b reincarnation）/ 超时（M5b）。

#![no_std]
#![no_main]

use userapp::{chan_recv, chan_send, exit, OP_ACK, OP_DIE, OP_IRQ, OP_RXLINE, OP_WRITE};

const UART_BASE: usize = 0x1000_0000; // THR/RBR=+0 IER=+1 FCR=+2 LSR=+5
const UARTD_COMM_BASE: usize = 0x0300_0000; // 槽 = 客户端 pid（内核编排镜像）
const HCHAN: usize = 1usize << 48; // req 通道句柄（idx0）
// 回程句柄：本进程句柄表 idx = 客户端 pid - 1（内核按 spawn 顺序注入 ack 通道）
const HACK: fn(usize) -> usize = |pid| (1usize << 48) | (pid - 1);
const SHELL_PID: usize = 2; // 读订阅者（闭环形态：内核只生 uartd+shell）

const LINE_CAP: usize = 96;
const HELD_CAP: usize = 4;
/// RX 区偏移（通信页区域切分：后 2KB 专用于 uartd→client 行投递，防 client 输出踩行）
const SHELL_RX_OFF: usize = 2048;
const LSR_OFFSET: usize = 5; // Line Status Register（寄存器映射见 UART_BASE 注释）
const LSR_THR_EMPTY: u8 = 1 << 5; // THR 空——可写下一字节
const LSR_RX_READY: u8 = 1 << 0;

// —— 行组装状态（本进程私有，进程即状态——退出即清零）——
static mut LINE: [u8; LINE_CAP] = [0; LINE_CAP];
static mut LINE_LEN: usize = 0;
static mut RX_SEQ: usize = 0;
static mut ACK_WAIT: usize = 0; // 0 = 无在途回执
static mut HELD: [[u8; LINE_CAP]; HELD_CAP] = [[0; LINE_CAP]; HELD_CAP];
static mut HELD_LEN: [usize; HELD_CAP] = [0; HELD_CAP];
static mut HELD_HEAD: usize = 0;
static mut HELD_CNT: usize = 0;

fn putb(b: u8) {
    unsafe {
        while ((*((UART_BASE + LSR_OFFSET) as *const u8)) & LSR_THR_EMPTY) == 0 {
            core::hint::spin_loop();
        }
        (UART_BASE as *mut u8).write_volatile(b);
    }
}

fn rx_ready() -> bool {
    unsafe { (*((UART_BASE + LSR_OFFSET) as *const u8)) & LSR_RX_READY != 0 }
}

fn rx_byte() -> u8 {
    unsafe { (UART_BASE as *const u8).read_volatile() }
}

/// init 期直写 MMIO（鸡生蛋纪律：初始化不依赖 IPC/中断）
fn puts_direct(s: &str) {
    for b in s.as_bytes() {
        putb(*b);
    }
}

/// 行投递：写读者（shell）comm 页槽 → OP_RXLINE(seq,len) → 挂起等 ACK
fn deliver_line() {
    unsafe {
        RX_SEQ += 1;
        let slot = (UARTD_COMM_BASE + SHELL_PID * 4096 + SHELL_RX_OFF) as *mut u8;
        for i in 0..LINE_LEN {
            slot.add(i).write_volatile(LINE[i]);
        }
        chan_send(HACK(SHELL_PID), OP_RXLINE, RX_SEQ, LINE_LEN);
        ACK_WAIT = RX_SEQ;
        LINE_LEN = 0;
    }
}

/// 行完整：无在途回执则直接投递；否则进 held 队列（满则响铃丢弃）
fn complete_line() {
    unsafe {
        if ACK_WAIT == 0 {
            deliver_line();
            return;
        }
        if HELD_CNT < HELD_CAP {
            let tail = (HELD_HEAD + HELD_CNT) % HELD_CAP;
            HELD[tail][..LINE_LEN].copy_from_slice(&LINE[..LINE_LEN]);
            HELD_LEN[tail] = LINE_LEN;
            HELD_CNT += 1;
            LINE_LEN = 0;
        } else {
            putb(0x07); // bell：行缓冲满，丢弃
            LINE_LEN = 0;
        }
    }
}

/// RX 中断事件：排空 FIFO——逐字节回显 + 行组装
fn on_rx() {
    while rx_ready() {
        let b = rx_byte();
        putb(b);
        if b == b'\r' || b == b'\n' {
            if b == b'\r' {
                putb(b'\n'); // 终端 CRLF 归一
            }
            unsafe {
                if LINE_LEN > 0 {
                    complete_line();
                }
            }
        } else if (0x20..=0x7e).contains(&b) {
            unsafe {
                if LINE_LEN < LINE_CAP {
                    LINE[LINE_LEN] = b;
                    LINE_LEN += 1;
                }
            }
        }
        // 其余控制字符忽略（退格/历史编辑 = M5b 债）
    }
}

/// 消费 held 队头（ACK 后调用）
fn deliver_held_if_any() {
    unsafe {
        if HELD_CNT > 0 && ACK_WAIT == 0 {
            LINE[..HELD_LEN[HELD_HEAD]].copy_from_slice(&HELD[HELD_HEAD][..HELD_LEN[HELD_HEAD]]);
            LINE_LEN = HELD_LEN[HELD_HEAD];
            HELD_HEAD = (HELD_HEAD + 1) % HELD_CAP;
            HELD_CNT -= 1;
            deliver_line();
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    puts_direct("[uartd] up — uart MMIO (U|RW) granted, channel bound; serving\n");
    // 读路径中断化（M5b）：开 RX 中断 + RX FIFO
    unsafe {
        ((UART_BASE + 2) as *mut u8).write_volatile(0x07); // FCR：FIFO 使能+清空
        ((UART_BASE + 1) as *mut u8).write_volatile(0x01); // IER bit0：RX 中断
    }
    let mut msg = [0u64; 3];
    loop {
        if chan_recv(HCHAN, msg.as_mut_ptr()) != 0 {
            puts_direct("[uartd] recv error — exiting\n");
            exit(-1);
        }
        let op = msg[0] as usize;
        let pid = msg[1] as usize;
        let packed = msg[2] as usize;
        let seq = packed >> 16;
        let len = packed & 0xFFFF;
        match op {
            OP_WRITE => {
                if len > 2048 {
                    // TX 区上限（client 越界会踩本页后 2KB 的 RX 区——区域切分纪律）
                    puts_direct("[uartd] reject oversized request\n");
                } else {
                    let src = (UARTD_COMM_BASE + pid * 4096) as *const u8;
                    unsafe {
                        for i in 0..len {
                            putb(src.add(i).read_volatile());
                        }
                    }
                }
                // 回执协议：处理完即 ACK（客户端 ACK 前不覆写共享页）
                chan_send(HACK(pid), OP_ACK, seq, 0);
            }
            OP_IRQ => on_rx(),
            OP_ACK => {
                // shell 的行回执：解除在途挂起，消费 held 队列
                unsafe {
                    if ACK_WAIT != 0 && msg[1] as usize == ACK_WAIT {
                        ACK_WAIT = 0;
                    }
                }
                deliver_held_if_any();
            }
            OP_DIE => {
                unsafe {
                    ((UART_BASE + 1) as *mut u8).write_volatile(0x00); // 关 IER——不留悬空中断源
                }
                puts_direct("[uartd] DIE — irq disabled, draining done, exiting\n");
                exit(0);
            }
            _ => {
                puts_direct("[uartd] unknown op — ignored\n");
            }
        }
    }
}
