//! 细分篇 7 的爆炸半径实验：U 态直接摸内核 .text（ch2 攻击的 starcore 版）。
//! 预期：PageFault → 内核杀进程（fault 消息）→ 内核存活、继续调度。
//! 输出走 uartd（IPC console）——攻击前的告别语也要过服务进程。

#![no_std]
#![no_main]

use userapp::{exit, uart_puts};
use core::arch::asm;

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    uart_puts("wildpage: touching kernel .text @ 0x80200000 from U-mode...\n");
    unsafe {
        let p = 0x8020_0000usize as *const u8;
        let mut x: u8;
        asm!("lb {}, 0({})", out(reg) x, in(reg) p, options(nomem));
        let _ = x;
    }
    // 永不到达——fault 已杀进程；防御性死循环
    loop {
        core::hint::spin_loop();
    }
}
