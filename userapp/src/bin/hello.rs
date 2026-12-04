//! hello：IPC console 版（M5a）——输出经共享页 + channel 到 uartd，
//! 内核零拷贝零经手（对照：内核直写 sys_write 见 badptr 的攻击消息）。

#![no_std]
#![no_main]

use userapp::{exit, uart_puts};

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    uart_puts("hello from userland — via uartd (shared page + channel, kernel never copies)\n");
    exit(0);
}
