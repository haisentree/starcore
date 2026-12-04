//! 地址空间（M4b）：内核 AS（恒等，全局单例）+ 用户 AS（ELF 装载，T2 分离本体）。
//! 欠账纪律：翻译全 Option（⑤）、新帧清零（④）——出生即内置。

use crate::config::{TRAMPOLINE, UART_BASE};
use crate::elf::{elf_flags_to_pte, parse_elf};
use crate::mm::address::{PhysAddr, PhysPageNum, VirtAddr, VirtPageNum};
use alloc::vec::Vec;
use crate::mm::frame_allocator::{frame_alloc, FrameTracker};
use crate::mm::page_table::{PageTable, FLAG_R, FLAG_U, FLAG_W, FLAG_X};
use crate::mm::{PAGE_SIZE, PAGE_SIZE_BITS};

/// 用户虚地址布局（arch 相关，将来归 arch/riscv64/）
pub const USER_STACK_TOP: usize = 0x0100_0000;          // 16MB 处
pub const USER_STACK_PAGES: usize = 16;
pub const TRAP_CONTEXT_VA: usize = TRAMPOLINE - PAGE_SIZE; // 用户态 trap 换栈目标
pub const KERNEL_STACK_SIZE: usize = 32 * 1024;

pub struct MemorySet {
    pub page_table: PageTable,
    /// ★M4b 全案根因修复：本 AS 拥有的全部物理帧（RAII 持有）。
    ///   此前 frame_alloc 的 FrameTracker 为局部变量，循环内 Drop → 帧立即归还
    ///   → 被后续分配复用覆盖 → 用户 ELF 数据/TrapContext 页全部损坏（死循环根因）。
    pub frames: Vec<FrameTracker>,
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
    /// 构造内核地址空间（恒等 + 跳板双映射；trap_entry_pa 由 trap 模块传入）
    pub fn new_kernel(trap_entry_pa: usize) -> Self {
        let mut ms = Self { page_table: PageTable::new(), frames: Vec::new() };
        let pt = &mut ms.page_table;

        map_id_range(pt, (unsafe { stext as *const () as usize }), (unsafe { etext as *const () as usize }), FLAG_R | FLAG_X);
        map_id_range(pt, (unsafe { srodata as *const () as usize }), (unsafe { erodata as *const () as usize }), FLAG_R);
        map_id_range(pt, (unsafe { sdata as *const () as usize }), (unsafe { edata as *const () as usize }), FLAG_R | FLAG_W);
        map_id_range(pt, (unsafe { sbss as *const () as usize }), (unsafe { ebss as *const () as usize }), FLAG_R | FLAG_W);
        map_id_range(pt, (unsafe { ekernel as *const () as usize }), crate::config::MEMORY_END, FLAG_R | FLAG_W);
        map_id_range(pt, UART_BASE, UART_BASE + PAGE_SIZE, FLAG_R | FLAG_W);

        // 跳板双映射：TRAMPOLINE → __alltraps 物理页
        let trap_page_ppn = PhysAddr::from(trap_entry_pa).page_floor();
        pt.map(
            VirtAddr::from(TRAMPOLINE).page_floor(),
            trap_page_ppn,
            FLAG_R | FLAG_X,
        );
        ms
    }

    /// 构造用户地址空间：ELF PT_LOAD 段（U 位，非恒等——用户的"谎言地址"）
    /// + 用户栈 + TrapContext 页（R|W 无 U）+ 跳板双映射。
    /// 返回 (MemorySet, 用户入口虚地址, TrapContext 页物理基址)
    pub fn new_user(elf_data: &[u8], trap_entry_pa: usize) -> Option<(Self, usize, usize)> {
        let elf = parse_elf(elf_data)?;
        let mut ms = Self { page_table: PageTable::new(), frames: Vec::new() };
        let pt = &mut ms.page_table;

        // ① ELF 段：逐页分配 + 文件数据拷贝 + U 位映射
        for seg in &elf.segments {
            let start_va = seg.vaddr;
            let end_va = seg.vaddr.saturating_add(seg.memsz);
            let mut vpn = VirtAddr::from(start_va).page_floor();
            let end_vpn = VirtAddr::from(align_up(end_va)).page_floor();
            let pte_flags = elf_flags_to_pte(seg.flags) | FLAG_U;
            while vpn.0 < end_vpn.0 {
                let frame = frame_alloc().expect("user as: alloc segment frame failed");
                ms.frames.push(
                    // ★帧所有权移交 MemorySet（防止循环内 Drop 提前归还——全案根因）
                    crate::mm::frame_allocator::FrameTracker(frame.ppn()),
                );
                let page_base_va = vpn.0 << PAGE_SIZE_BITS;
                // 文件数据覆盖段（filesz 部分）；memsz-filesz 尾部保持清零（.bss 语义，欠账④）
                let seg_file_start = seg.offset;
                let seg_file_end = seg.offset.saturating_add(seg.filesz);
                for (i, byte_slot) in frame.ppn().bytes_array().iter_mut().enumerate() {
                    let va = page_base_va + i;
                    if va >= start_va && va < start_va + seg.filesz {
                        let file_idx = seg_file_start + (va - start_va);
                        if file_idx < seg_file_end {
                            *byte_slot = elf_data[file_idx];
                        }
                    }
                }
                pt.map(vpn, frame.ppn(), pte_flags);
                vpn.step();
            }
        }

        // ② 用户栈：U|R|W
        let stack_start = USER_STACK_TOP - USER_STACK_PAGES * PAGE_SIZE;
        map_id_range(pt, stack_start, USER_STACK_TOP, FLAG_R | FLAG_W | FLAG_U);

        // ③★恒等跳板方案（比 rCore 高半区更简：两套页表同 VA 可见，切表取指无缝）
        //    cx 页：按其物理地址恒等映射（R|W 无 U——用户不可见，S 态 __alltraps 可写）
        let cx_frame = frame_alloc().expect("user as: alloc trap context failed");
        let cx_pa = cx_frame.ppn().0 << PAGE_SIZE_BITS;
        let cx_ppn = cx_frame.ppn();
        ms.frames.push(cx_frame); // ★cx 页所有权移交 MemorySet（同上，防提前归还）
        pt.map(
            VirtAddr::from(cx_pa).page_floor(),
            cx_ppn,
            FLAG_R | FLAG_W,
        );

        // ④ 跳板页恒等映射：0x80200000 页（__alltraps 所在页）R|X 无 U
        //    stvec（用户态）= 0x80200000 + 页内偏移——两个页表对同一 VA 都映射到同一物理页
        let trap_page_ppn = PhysAddr::from(trap_entry_pa).page_floor();
        pt.map(
            VirtAddr::from(trap_page_ppn.0 << PAGE_SIZE_BITS).page_floor(),
            trap_page_ppn,
            FLAG_R | FLAG_X,
        );

        Some((ms, elf.entry, cx_pa))
    }

    /// stvec 的跳板形态：TRAMPOLINE 页虚地址 + __alltraps 页内偏移
    pub fn trampoline_stvec(&self, trap_entry_pa: usize) -> usize {
        TRAMPOLINE + (trap_entry_pa % PAGE_SIZE)
    }

    /// 激活：写 satp + sfence.vma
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
