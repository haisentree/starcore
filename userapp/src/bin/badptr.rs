#![no_std]
#![no_main]

use userapp::{exit, syscall, write_str};

/// 欠账⑤攻击重放：向 sys_write 出示恶意指针（0x0）。
/// rCore ch1~ch8 时代：内核 translate unwrap → 内核陪葬。
/// starcore M4b 边界：翻译 Option 化 → 返回 -1，内核无恙。
#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    write_str("badptr: firing sys_write(1, NULL, 16)...\n");
    let ret = syscall(64, 1, 0x0, 16);
    if ret == -1 {
        write_str("badptr: returned -1 — kernel alive, debt-5 defense works\n");
    } else {
        write_str("badptr: UNEXPECTED return\n");
    }
    exit(0);
}
