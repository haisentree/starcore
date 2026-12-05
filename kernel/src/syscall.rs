//! syscall 边界（M4b）：欠账⑤纪律的第一次原生应用——
//! 全参数校验 + 翻译 Option 化 + 错误码返回，**永不 unwrap、永不陪葬**。
//! 攻击重放对齐实验的内核侧：恶意指针在 M1/M2 时代杀死内核（五次欠账⑤记录），
//! 在此边界下预期返回 -1。

use alloc::vec::Vec;
use crate::caps::{Handle, KernelObject, RIGHT_READ, RIGHT_WRITE};
use crate::ipc::{Channel, Message};
use crate::mm;
use crate::println;
use crate::task::scheduler::{current, schedule};
use crate::task::thread::ThreadStatus;

pub const SYSCALL_WRITE: usize = 64;  // 与 Linux 同号（ch7 argv/ABI 经验延续）
pub const SYSCALL_EXIT: usize = 93;
pub const SYSCALL_GETPID: usize = 172;
// starcore 服务面自定号段 101~120（M5a：channel send/recv——T4：syscall 固定表与 IPC 原语两套并存）
pub const SYSCALL_SEND: usize = 101;
pub const SYSCALL_RECV: usize = 102;
pub const SYSCALL_GETTIME: usize = 103; // rdtime（S 态读合法——M2 busy_ms 实测；U 态读非法因 mcounteren.time=0，M5a 实测 stval=0xc01）
pub const SYSCALL_SPAWN: usize = 104; // M5b 闭环：按应用编号 spawn（ELF 烤进内核，无 FS 故不传指针）

/// 应用表（名称 ↔ 编号 ↔ ELF）——shell 命令表的用户侧镜像（lib.rs/平协议）
/// ELFs 烤进内核镜像：块设备 + FS（M5b 余下/M6）之前这是唯一的应用来源。
static APP_TABLE: &[(&str, &[u8])] = &[
    ("hello", HELLO_ELF),
    ("badptr", BADPTR_ELF),
    ("wildpage", WILDPAGE_ELF),
    ("deadloop", DEADLOOP_ELF),
];

static HELLO_ELF: &[u8] = include_bytes!("../../userapp/target/riscv64gc-unknown-none-elf/release/hello");
static BADPTR_ELF: &[u8] = include_bytes!("../../userapp/target/riscv64gc-unknown-none-elf/release/badptr");
static WILDPAGE_ELF: &[u8] = include_bytes!("../../userapp/target/riscv64gc-unknown-none-elf/release/wildpage");
static DEADLOOP_ELF: &[u8] = include_bytes!("../../userapp/target/riscv64gc-unknown-none-elf/release/deadloop");

/// 分发入口。cx_pa = 当前线程 TrapContext 物理基址（参数读取用）。
/// M5a：参数槽扩到 4（a0~a3 = x10~x13）——channel 消息三数据字 + 句柄。
pub fn syscall(id: usize, args: [usize; 4], cx_pa: usize) -> isize {
    match id {
        SYSCALL_WRITE => sys_write(args[0], args[1], args[2]),
        SYSCALL_EXIT => sys_exit(args[0] as i32),
        SYSCALL_GETPID => {
            let t = current();
            t.process.upgrade().map(|p| p.pid as isize).unwrap_or(-1)
        }
        SYSCALL_SEND => sys_send(args[0], args[1], args[2], args[3]),
        SYSCALL_RECV => sys_recv(args[0], args[1]),
        SYSCALL_GETTIME => crate::timer::get_time() as isize,
        SYSCALL_SPAWN => sys_spawn(args[0]),
        _ => {
            println!("[syscall] unknown id {} — returning -1", id);
            -1
        }
    }
}

/// sys_spawn(app_id)：spawn 一个 uartd 客户端进程，返回 pid（失败 -1）。
/// trap 上下文做 ELF 解析+分配的重活——单核 OK（实测锚点：闭环验收）。
fn sys_spawn(app_id: usize) -> isize {
    let Some((_, elf)) = APP_TABLE.get(app_id) else {
        println!("[syscall] spawn: unknown app id {} — rejected (-1)", app_id);
        return -1;
    };
    let pid = crate::task::process::spawn_client(
        crate::mm::kernel_space().page_table.token(),
        crate::trap::trap_entry_addr(),
        crate::trap::trap_handler_addr(),
        elf,
        None,
    );
    match pid {
        Some(pid) => {
            println!("[syscall] spawn app_id={} → pid={}", app_id, pid);
            pid as isize
        }
        None => {
            println!("[syscall] spawn failed (uartd not ready / quota) — -1");
            -1
        }
    }
}

/// channel 句柄 rights 校验（欠账⑤引用层防线：伪造/过期句柄 → None → -1）
fn lookup_channel(h: usize, need: u32) -> Option<(alloc::sync::Arc<crate::task::thread::Thread>, alloc::sync::Arc<Channel>)> {
    let t = current();
    let proc = t.process.upgrade()?;
    let pid = proc.pid;
    match proc.handles.get(h as Handle, need) {
        Some(KernelObject::Channel(c)) => Some((t, c)),
        _ => None,
        None => None,
    }
}

/// sys_send(h, m0, m1, m2)：向 channel 发一条三数据字消息。
/// 阻塞语义 = Channel::send（满则睡，被 recv 唤醒重试）。
fn sys_send(h: usize, m0: usize, m1: usize, m2: usize) -> isize {
    let Some((t, chan)) = lookup_channel(h, RIGHT_WRITE) else {
        println!("[syscall] send: bad handle {:#x} — rejected (-1)", h);
        return -1;
    };
    chan.send(Message::new(m0, m1, m2, 0), &t);
    0
}

/// sys_recv(h, buf_va)：收一条消息，三数据字写入用户缓冲（12 字节）。
/// 阻塞语义 = Channel::recv（空则睡）；缓冲逐字节翻译（欠账⑤：坏指针 → -1）。
fn sys_recv(h: usize, buf_va: usize) -> isize {
    let Some((t, chan)) = lookup_channel(h, RIGHT_READ) else {
        println!("[syscall] recv: bad handle {:#x} — rejected (-1)", h);
        return -1;
    };
    let msg = match chan.recv(&t) {
        Some(m) => m,
        None => return -1,
    };
    let proc = t.process.upgrade().expect("orphan thread");
    let as_ref = unsafe { (*proc.address_space.get()).as_ref() }
        .expect("kernel thread cannot recv");
    for (i, word) in msg.data.iter().take(3).enumerate() {
        let bytes = word.to_le_bytes();
        for (j, b) in bytes.iter().enumerate() {
            let va = buf_va + i * 8 + j;
            match as_ref.translate(crate::mm::VirtAddr::from(va)) {
                Some(pa) => unsafe {
                    crate::mm::address::PhysPageNum(pa.0 >> 12).bytes_array()
                        [(pa.0 & 0xfff) as usize] = *b;
                },
                None => {
                    println!("[syscall] recv: bad buffer va={:#x} — rejected (-1)", buf_va);
                    return -1;
                }
            }
        }
    }
    0
}

/// write(fd, buf_user_va, len)：fd 必须 1/2；buf 经【用户 AS】翻译（欠账⑤防御）。
/// 恶意指针 → None → 返回 -1，内核无恙（与 M1/M2 时代 unwrap 陪葬对照）。
fn sys_write(fd: usize, buf_va: usize, len: usize) -> isize {
    if fd != 1 && fd != 2 {
        return -1;
    }
    if len > 4096 {
        return -1; // 上限防御（越界扫描 protection）
    }
    let proc = current().process.upgrade().expect("orphan thread");
    let as_ref = unsafe { (*proc.address_space.get()).as_ref() }
        .expect("kernel thread cannot write via syscall");
    // 逐字节翻译（M4b 最小实现；M5 换 UserBuffer 批翻译）
    let mut out = Vec::new();
    for i in 0..len {
        match as_ref.translate(crate::mm::VirtAddr::from(buf_va + i)) {
            Some(pa) => unsafe {
                out.push(crate::mm::address::PhysPageNum(pa.0 >> 12).bytes_array()
                    [(pa.0 & 0xfff) as usize]);
            },
            None => {
                println!("[syscall] write: bad buffer va={:#x} — rejected (-1)", buf_va);
                return -1; // 欠账⑤防御实况：翻译失败即拒绝
            }
        }
    }
    let s = alloc::string::String::from_utf8_lossy(&out);
    print!("{}", s);
    out.len() as isize
}

/// exit(code)：当前用户线程置 Exited（若为最后一线程，进程随之消亡——
/// FrameTracker RAII 归还全部内存），调度器切走不返回。
/// M5b 闭环：exit 通知直达 shell（最小收尸，无 waitpid/僵尸态）。
fn sys_exit(code: i32) -> ! {
    let t = current();
    println!("[syscall] exit tid={} code={}", t.inner().tid, code);
    let pid = t.process.upgrade().map(|p| p.pid).unwrap_or(0);
    crate::task::process::notify_exit(pid, code as isize);
    t.inner().status = ThreadStatus::Exited;
    schedule();
    unreachable!("exited thread never rescheduled")
}
