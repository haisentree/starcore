//! userapp 共享库（starcore 的"userlib"最小版）：ecall 包装 + panic handler。
//! syscall 号与 Linux 对齐（64=write / 93=exit / 172=getpid）；
//! starcore 服务面自定号段 101~120（M5a：channel send/recv）。

#![no_std]

use core::arch::asm;

pub fn syscall(id: usize, a0: usize, a1: usize, a2: usize) -> isize {
    let ret;
    unsafe {
        asm!(
            "ecall",
            inlateout("a0") a0 => ret,
            in("a1") a1,
            in("a2") a2,
            in("a7") id,
            options(nostack)
        );
    }
    ret
}

/// 四参数 ecall（M5a：channel 三数据字 + 句柄——内核 trap 取参已扩 x13）
pub fn syscall4(id: usize, a0: usize, a1: usize, a2: usize, a3: usize) -> isize {
    let ret;
    unsafe {
        asm!(
            "ecall",
            inlateout("a0") a0 => ret,
            in("a1") a1,
            in("a2") a2,
            in("a3") a3,
            in("a7") id,
            options(nostack)
        );
    }
    ret
}

/// 内核直写（fd=1）——M5a 教学对照路径（欠账⑤攻击目标）+ panic 通道。
/// 应用常规输出走 uart_puts（IPC 链路）。
pub fn write_str(s: &str) -> isize {
    syscall(64, 1, s.as_ptr() as usize, s.len())
}

pub fn exit(code: i32) -> ! {
    syscall(93, code as usize, 0, 0);
    loop {
        core::hint::spin_loop();
    }
}

// —— M5a channel 协议面（与 kernel/src/main.rs 镜像）——

/// spawn 注入的首个句柄：gen=1, idx=0（句柄随消息返回的 Zircon 式握手 = M5b 债）
pub const HCHAN: usize = 1usize << 48;
/// 回程 ACK 句柄：gen=1, idx=1（内核为每个客户端注入第二条 channel——QNX reply
/// 语义的最小前奏。首跑实测无回执时单缓冲被覆写：badptr 首行丢失/次行重印）
pub const HACK: usize = (1usize << 48) | 1;
pub const OP_WRITE: usize = 1;
pub const OP_DIE: usize = 2;
pub const OP_ACK: usize = 3;
/// irq 桥消息（内核 forward 发入 req 通道——数据面在设备寄存器，事件面在消息）
pub const OP_IRQ: usize = 4;
/// uartd → 读者（shell）：一行就绪（数据在读者 comm 页槽；ACK 前不复用行缓冲）
pub const OP_RXLINE: usize = 5;
/// 内核 → shell：子进程退出（最小收尸——通知直达，无 waitpid/僵尸态）
pub const OP_CHILD_EXIT: usize = 6;
/// 客户端通信页 VA（内核 spawn 注入映射；数据在用户页里，内核只投递）
pub const SHARED_COMM_VA: usize = 0x0200_0000;
/// 通信页区域切分（RX 死亡案第二层修复）：单页双向复用曾让 client 输出踩掉
/// uartd 投递的 RX 行（flood 实测 unk:[shell>]——槽里是自己的提示符）。前 2KB
/// TX 区（client→uartd 输出），后 2KB RX 区（uartd→client 行投递），静态分区。
pub const RX_SLOT_OFF: usize = 2048;
pub const TX_REGION_MAX: usize = 2048; // client 输出上限（越界会踩 RX 区）
pub const COMM_LEN_MAX: usize = 4096; // 12bit——m2 = (seq<<16)|len 的打包上限

pub fn getpid() -> isize {
    syscall(172, 0, 0, 0)
}

/// rdtime 经内核代读（U 态 rdtime 非法——mcounteren.time=0；内核态读 M2 已实测）
pub fn gettime() -> usize {
    syscall(103, 0, 0, 0) as usize
}

/// 按应用编号 spawn（内核 APP 表镜像：0=hello 1=badptr 2=wildpage 3=deadloop）
pub fn spawn_app(app_id: usize) -> isize {
    syscall(104, app_id, 0, 0)
}

pub fn chan_send(h: usize, op: usize, arg: usize, arg2: usize) -> isize {
    syscall4(101, h, op, arg, arg2)
}

pub fn chan_recv(h: usize, buf: *mut u64) -> isize {
    syscall(102, h, buf as usize, 0)
}

// —— 非 ACK 消息保全 stash（RX 死亡案修复）——
// ★uart_puts 的回执等待循环曾直接丢弃一切非本 seq 的 ACK——而 shell 的 ack 通道
//   是三合一信箱（打印回执 + uartd 的 OP_RXLINE + 内核的 OP_CHILD_EXIT 同队列）。
//   消息交错时 RXLINE 被 uart_puts 静默吞掉：无 ACK 回 uartd（ACK_WAIT 永久挂起）、
//   命令蒸发（flood 实测 3/3 复现：badptr 行被吞，0 spawn）。普通应用不受影响
//   （它们的 ack 通道只有自己的 ACK），故 stash 对它们恒为空、行为不变。
const STASH_CAP: usize = 32;
static mut STASH: [[u64; 3]; STASH_CAP] = [[0; 3]; STASH_CAP];
static mut STASH_N: usize = 0;

fn stash_push(ack: &[u64; 3]) {
    unsafe {
        if STASH_N < STASH_CAP {
            STASH[STASH_N] = *ack;
            STASH_N += 1;
        } // 满：理论不可达（单进程串行），溢出视为丢消息并留观察
    }
}

/// shell 主循环优先消费 stash（FIFO）：有则取出一条到 buf 返回 true
pub fn pump_pending(buf: *mut u64) -> bool {
    unsafe {
        if STASH_N == 0 {
            return false;
        }
        let head = STASH[0];
        for i in 1..STASH_N {
            STASH[i - 1] = STASH[i];
        }
        STASH_N -= 1;
        (*buf) = head[0];
        (*buf.add(1)) = head[1];
        (*buf.add(2)) = head[2];
        true
    }
}

/// IPC 输出（回执协议）：串拷共享页 → REQ(OP_WRITE, pid, (seq<<16)|len) →
/// 阻塞等本客户端 ACK 通道回同 seq → 返回。ACK 到达前不覆写页——
/// 首跑无回执版实锤"单缓冲竞态：badptr 首行被次行覆写、uartd 读到重复内容"。
pub fn uart_puts(s: &str) -> isize {
    static mut SEQ: usize = 0;
    let bytes = s.as_bytes();
    if bytes.len() > COMM_LEN_MAX {
        return -1;
    }
    unsafe {
        let comm = SHARED_COMM_VA as *mut u8;
        for (i, b) in bytes.iter().enumerate() {
            comm.add(i).write_volatile(*b);
        }
        SEQ += 1;
        let seq = SEQ;
        let packed = (seq << 16) | bytes.len();
        chan_send(HCHAN, OP_WRITE, getpid() as usize, packed);
        // 等回执：非本 seq 的消息【存 stash 不丢】（shell 三合一信箱场景：
        // RXLINE/CHILD_EXIT 由主循环经 pump_pending 消费——RX 死亡案修复）
        let mut ack = [0u64; 3];
        loop {
            if chan_recv(HACK, ack.as_mut_ptr()) != 0 {
                return -1;
            }
            if ack[0] == OP_ACK as u64 && ack[1] as usize == seq {
                return 0;
            }
            stash_push(&ack);
        }
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    if let Some(loc) = info.location() {
        write_str("[user] panicked\n");
        let _ = loc;
    }
    exit(-1);
}
