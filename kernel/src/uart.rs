//! UART 直写（QEMU virt 板 ns16550a @ 0x1000_0000）——内核 console 专用。
//! M1 实测结论：rustsbi legacy putchar 低 8 位截断（非 ASCII 全灭），
//! 故 console 输出绕过 SBI 直接摸寄存器——starcore 第一次亲手操作硬件。
//! M3 起经内核 AS 的恒等映射（R|W）访问；M5a 起【用户输出走 uartd 服务进程】
//! （U 态持 U|RW 无主映射直写同页——PMP pmp01 对 U 态放行，实测锚点见 T8 ADR）。
//! 本文件保留的理由：boot/panic 打印不能依赖用户态服务（内核最小服务集合；
//! Redox 11 个最小 scheme 清单校验思想的 starcore 版）。

const UART_BASE: usize = 0x1000_0000;
const LSR_OFFSET: usize = 5; // Line Status Register
const LSR_THR_EMPTY: u8 = 1 << 5; // bit5：发送保持寄存器空，可写下一字节

pub fn write_byte(b: u8) {
    unsafe {
        // 忙等 THR 空（ch9 经验：写路径忙等是合理选择，读路径才值得中断化）
        while ((*((UART_BASE + LSR_OFFSET) as *const u8)) & LSR_THR_EMPTY) == 0 {
            core::hint::spin_loop();
        }
        (UART_BASE as *mut u8).write_volatile(b);
    }
}

pub fn write_bytes(bs: &[u8]) {
    for b in bs {
        write_byte(*b);
    }
}
