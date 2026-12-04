//! UART 直写（QEMU virt 板 ns16550a @ 0x1000_0000）。
//! M1 实测结论：rustsbi legacy putchar 低 8 位截断（非 ASCII 全灭），
//! 故 console 输出绕过 SBI 直接摸寄存器——starcore 第一次亲手操作硬件。
//! S 态、satp 直通（无页表），物理地址直访。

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
