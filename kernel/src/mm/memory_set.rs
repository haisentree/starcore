//! 内核地址空间（M3 最小版）：
//! - 全部段恒等映射（text R|X / rodata R / data·bss W）
//! - 交付区 [ekernel, MEMORY_END) W（帧分配器/页表帧/堆可访问的前提）
//! - TRAMPOLINE 高半区页 → __alltraps 物理页（跳板双映射，M2 留缺口的偿还）
//! - UART MMIO W（M1 直写在新页表下继续工作）
//!
//! M4 用户态时此处扩展为完整 MemorySet（多 AS + 线程资源），结构已预留。

use crate::config::{TRAMPOLINE, UART_BASE};
use crate::mm::address::{PhysAddr, PhysPageNum, VirtAddr, VirtPageNum};
use crate::mm::page_table::{PageTable, FLAG_R, FLAG_W, FLAG_X};
use crate::mm::PAGE_SIZE;

pub struct MemorySet {
    pub page_table: PageTable,
}

unsafe extern "C" {
    fn stext();
    fn etext();
    fn srodata();
    fn erodata();
    fn sdata();
    fn edata();
    fn sbss();
    fn ebss();
    fn ekernel();
}

fn align_up(n: usize) -> usize {
    (n + PAGE_SIZE - 1) & !(PAGE_SIZE - 1)
}

/// 恒等映射一段（ppn = vpn）
fn map_id_range(pt: &mut PageTable, start: usize, end: usize, flags: u8) {
    let mut vpn = VirtAddr::from(start).page_floor();
    let end_vpn = VirtAddr::from(align_up(end)).page_floor();
    while vpn.0 < end_vpn.0 {
        pt.map(vpn, PhysPageNum(vpn.0), flags);
        vpn.step();
    }
}

impl MemorySet {
    /// 构造内核地址空间。
    /// `trap_entry_pa`：__alltraps 物理地址（trap 模块传入，打破模块循环依赖）。
    pub fn new_kernel(trap_entry_pa: usize) -> Self {
        let mut ms = Self { page_table: PageTable::new() };
        let pt = &mut ms.page_table;

        map_id_range(pt, stext as usize, etext as usize, FLAG_R | FLAG_X);
        map_id_range(pt, srodata as usize, erodata as usize, FLAG_R);
        map_id_range(pt, sdata as usize, edata as usize, FLAG_R | FLAG_W);
        map_id_range(pt, sbss as usize, ebss as usize, FLAG_R | FLAG_W);
        map_id_range(pt, ekernel as usize, crate::config::MEMORY_END, FLAG_R | FLAG_W);
        map_id_range(pt, UART_BASE, UART_BASE + PAGE_SIZE, FLAG_R | FLAG_W);

        // 跳板双映射：TRAMPOLINE 高半区页 → __alltraps 所在物理页（stext 页首）
        let trap_page_ppn = PhysAddr::from(trap_entry_pa).page_floor();
        ms.page_table.map(
            VirtAddr::from(TRAMPOLINE).page_floor(),
            trap_page_ppn,
            FLAG_R | FLAG_X,
        );
        ms
    }

    /// stvec 的跳板形态：TRAMPOLINE 页虚地址 + __alltraps 页内偏移
    pub fn trampoline_stvec(&self, trap_entry_pa: usize) -> usize {
        TRAMPOLINE + (trap_entry_pa % PAGE_SIZE)
    }

    /// 激活：写 satp + sfence.vma（从此 CPU 按本页表翻译）
    pub fn activate(&self) {
        let satp = self.page_table.token();
        unsafe {
            core::arch::asm!("csrw satp, {}", in(reg) satp);
            core::arch::asm!("sfence.vma");
        }
    }

    /// 翻译（Option——欠账⑤纪律）
    pub fn translate(&self, va: VirtAddr) -> Option<PhysAddr> {
        self.page_table.translate_va(va)
    }
}
