//! syscall 边界（M4b）：欠账⑤纪律的第一次原生应用——
//! 全参数校验 + 翻译 Option 化 + 错误码返回，**永不 unwrap、永不陪葬**。
//! 攻击重放对齐实验的内核侧：恶意指针在 M1/M2 时代杀死内核（五次欠账⑤记录），
//! 在此边界下预期返回 -1。

use alloc::vec::Vec;
use crate::mm;
use crate::println;
use crate::task::scheduler::{current, schedule};
use crate::task::thread::ThreadStatus;

pub const SYSCALL_WRITE: usize = 64;  // 与 Linux 同号（ch7 argv/ABI 经验延续）
pub const SYSCALL_EXIT: usize = 93;
pub const SYSCALL_GETPID: usize = 172;

/// 分发入口。cx_pa = 当前线程 TrapContext 物理基址（参数读取用）。
pub fn syscall(id: usize, args: [usize; 3], cx_pa: usize) -> isize {
    match id {
        SYSCALL_WRITE => sys_write(args[0], args[1], args[2]),
        SYSCALL_EXIT => sys_exit(args[0] as i32),
        SYSCALL_GETPID => {
            let t = current();
            t.process.upgrade().map(|p| p.pid as isize).unwrap_or(-1)
        }
        _ => {
            println!("[syscall] unknown id {} — returning -1", id);
            -1
        }
    }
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
    let as_ref = proc
        .address_space
        .as_ref()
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
fn sys_exit(code: i32) -> ! {
    let t = current();
    println!("[syscall] exit tid={} code={}", t.inner().tid, code);
    t.inner().status = ThreadStatus::Exited;
    schedule();
    unreachable!("exited thread never rescheduled")
}
