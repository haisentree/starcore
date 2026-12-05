//! uartd：UART 服务进程（starcore 第一个驱动出核——M5a；M5b 读路径中断化）。
//! 授权三件套（驱动的分歧篇的星核版）：
//!   ① MMIO 访问权：spawn 注入 0x1000_0000 页 U|RW 无主映射（内核不经手）；
//!   ② 数据面：共享通信页（客户端 VA 0x0200_0000 ↔ 本进程 BASE+pid*4096，同帧）；
//!   ③ 事件面：channel 句柄（req）+ irq 桥消息（内核只查表发消息——T9 ADR）。
//! 读路径中断化（ch9 半中断化的"读中断"半）：本进程开 IER bit0，RX 中断经
//! PLIC → 内核查表 → OP_IRQ 消息入 req 通道 → 本进程排空 FIFO 回显。
//! 写路径保持忙等（ch9 结论：下行高频短操作忙等更便宜）。
//! 死相问卷（T8 ADR）：无状态 / ACK 永不到达被发现 / 重启即愈（M5b reincarnation）
//! / 客户端超时（M5b）。

#![no_std]
#![no_main]

use userapp::{chan_recv, chan_send, exit, OP_ACK, OP_DIE, OP_IRQ};

const UART_BASE: usize = 0x1000_0000; // THR=+0 RBR=+0 IER=+1 FCR=+2 LSR=+5
const UARTD_COMM_BASE: usize = 0x0300_0000; // 槽 = 客户端 pid（内核编排镜像）
const HCHAN: usize = 1usize << 48; // spawn 注入的首个句柄：req 通道
// 回程 ACK 句柄：本进程句柄表 idx = 客户端 pid - 1（内核按 spawn 顺序注入 ack 通道）；
// 客户端 pid 从 2 起 → idx 1..4。句柄 = (1<<48)|idx。
const hack: fn(usize) -> usize = |pid| (1usize << 48) | (pid - 1);

const LSR_RX_READY: u8 = 1 << 0; // LSR bit0：接收缓冲有数据

fn putb(b: u8) {
    unsafe {
        while ((*((UART_BASE + 5) as *const u8)) & 0x20) == 0 {
            core::hint::spin_loop();
        }
        (UART_BASE as *mut u8).write_volatile(b);
    }
}

fn getb_ready() -> bool {
    unsafe { (*((UART_BASE + 5) as *const u8)) & LSR_RX_READY != 0 }
}

fn getb() -> u8 {
    unsafe { (UART_BASE as *const u8).read_volatile() }
}

/// init 期直写 MMIO（鸡生蛋纪律：初始化不依赖 IPC/中断——rCore 双模式开关的用户态版）
fn puts_direct(s: &str) {
    for b in s.as_bytes() {
        putb(*b);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    puts_direct("[uartd] up — uart MMIO (U|RW) granted, channel bound; serving\n");
    // ★读路径中断化（M5b）：开 RX 中断 + RX FIFO——事件从 PLIC→内核桥→req 通道来，
    //   本进程从"谁也不等"变成纯事件循环（写路径仍忙等）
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
            userapp::OP_WRITE => {
                if len > 4096 {
                    puts_direct("[uartd] reject oversized request\n");
                } else {
                    // 从本 AS 的共享页映射读出客户端数据，直写 UART（写路径忙等——ch9 结论）
                    let src = (UARTD_COMM_BASE + pid * 4096) as *const u8;
                    unsafe {
                        for i in 0..len {
                            putb(src.add(i).read_volatile());
                        }
                    }
                }
                // 回执协议：处理完即 ACK（per-client 通道，seq 随行——客户端 ACK 前不覆写共享页）
                chan_send(hack(pid), OP_ACK, seq, 0);
            }
            OP_IRQ => {
                // RX 中断事件：排空 FIFO 回显（电平语义——排到空为止，不丢尾字节）
                while getb_ready() {
                    putb(getb());
                }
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
