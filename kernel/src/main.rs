#![no_std]
#![no_main]

#[macro_use]
mod console;
mod lang_items;
mod sbi;
mod uart;

use core::arch::global_asm;

global_asm!(include_str!("entry.asm"));

/// 内核入口（entry.asm 设置好栈后跳到这里）。
/// M1 里程碑验收：UART 输出两行 + 干净关机。
#[unsafe(no_mangle)]
pub fn rust_main() -> ! {
    println!("[starcore] M1 kernel booted @ 0x80200000 (S-mode via RustSBI)");
    println!("[starcore] hello from the kernel — UART via MMIO direct write");
    sbi::shutdown(false);
}
