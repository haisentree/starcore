use core::fmt::{self, Write};
use crate::uart;

struct Stdout;

impl Write for Stdout {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        // str.as_bytes() 本身就是 UTF-8 编码——UART 按字节原样发，
        // 终端按 UTF-8 渲染，非 ASCII（如 "—" = E2 80 94）完整无损。
        // （M1 实测三连：legacy putchar 码点截断 → 字节再编码 → 最终 MMIO 直写）
        uart::write_bytes(s.as_bytes());
        Ok(())
    }
}

pub fn print(args: fmt::Arguments) {
    Stdout.write_fmt(args).unwrap();
}

#[macro_export]
macro_rules! print {
    ($fmt: literal $(, $($arg: tt)+)?) => {
        $crate::console::print(format_args!($fmt $(, $($arg)+)?))
    }
}

#[macro_export]
macro_rules! println {
    ($fmt: literal $(, $($arg: tt)+)?) => {
        $crate::console::print(format_args!(concat!($fmt, "\n") $(, $($arg)+)?))
    }
}
