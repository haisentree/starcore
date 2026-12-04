//! userapp 共享库（starcore 的"userlib"最小版）：ecall 包装 + panic handler。
//! syscall 号与 Linux 对齐（64=write / 93=exit / 172=getpid）——ch7 ABI 经验延续。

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

/// 输出字符串（fd=1）。恶意指针场景见 badptr 示例。
pub fn write_str(s: &str) -> isize {
    syscall(64, 1, s.as_ptr() as usize, s.len())
}

pub fn exit(code: i32) -> ! {
    syscall(93, code as usize, 0, 0);
    loop {
        core::hint::spin_loop();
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
