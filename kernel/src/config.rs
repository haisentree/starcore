//! 全局常量（M3）。MMIO 地址、页表布局等 arch 相关常量的集中地（T1 ADR 纪律：
//! arch 相关物集中在少数文件——本文件将来归入 arch/riscv64/）。

pub const PAGE_SIZE: usize = 4096;
pub const PAGE_SIZE_BITS: usize = 12;

/// SV39 三级页表的跳板页：虚地址高半区最后一页（合法 canonical 高地址）。
/// 页表路径 root[511] → mid[511] → leaf[511]（rCore ch4 同款选址）。
pub const TRAMPOLINE: usize = 0xFFFF_FFFF_FFFF_F000;

/// 物理内存上界（QEMU virt 默认 128MiB：0x80000000..0x88000000，rustsbi 日志实测）
pub const MEMORY_END: usize = 0x8800_0000;

/// UART MMIO（M1 已直写，此处登记为常量——arch 集中纪律）
pub const UART_BASE: usize = 0x1000_0000;
/// UART 在 PLIC 上的中断源号（QEMU virt 板：UART0 = 10）
pub const UART_IRQ: usize = 10;
/// PLIC 基址（QEMU virt；寄存器布局按 rCore ch9 同款，实测锚点见 T9 ADR）
pub const PLIC_BASE: usize = 0x0C00_0000;
/// hart 0 的 S 态 PLIC context = hart*2+1 = 1
pub const PLIC_S_CTX: usize = 1;
