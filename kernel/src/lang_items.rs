use core::panic::PanicInfo;

use crate::sbi;

/// 内核 panic 处理：打印现场后关机。
/// M2 起这里只关内核资产（panic 域纪律，细分篇 7）；
/// M1 阶段内核 = 全部，直接 shutdown。
#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    if let Some(location) = info.location() {
        println!(
            "[starcore][kernel] Panicked at {}:{} {}",
            location.file(),
            location.line(),
            info.message()
        );
    } else {
        println!("[starcore][kernel] Panicked: {}", info.message());
    }
    sbi::shutdown(true)
}
