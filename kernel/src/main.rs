#![no_std]
#![no_main]

#[macro_use]
mod console;
mod lang_items;
mod sbi;
mod uart;
mod trap;
mod timer;
mod task;

use core::arch::global_asm;

global_asm!(include_str!("entry.asm"));

/// 内核入口（entry.asm 设置好栈后跳到这里）。
/// M2 验收：trap 基础设施 + 100Hz 时钟节拍 + 三执行流协作轮转 + SRST 干净关机。
#[unsafe(no_mangle)]
pub fn rust_main() -> ! {
    println!("[starcore] M2 boot @ 0x80200000 (S-mode via RustSBI)");
    trap::init();
    println!("[trap] stvec -> __alltraps (kernel-direct, no trampoline yet)");
    timer::init();
    println!("[timer] STIE armed, 100Hz via SBI TIME extension");
    println!("[task] launching 3-flow collaboration demo");
    task::demo_collab();
}
