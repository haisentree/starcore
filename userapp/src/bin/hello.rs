#![no_std]
#![no_main]

use userapp::{exit, write_str};

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    write_str("hello from userland — spawn ABI works! (U-mode, own page table)\n");
    exit(0);
}
