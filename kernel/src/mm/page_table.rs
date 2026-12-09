//! SV39 页表：PTE + 三级 PageTable。
//! **欠账⑤纪律（从第一天）**：translate 永不 unwrap——叶子级 V 位检查 + 全 Option 返回。
//! （rCore ch8 修复实验的两层防御，在 starcore 出生即内置。）
//! PTE 标志位用裸常量（零依赖纪律：8 个 flag 不值得引 bitflags crate）。

use crate::config::PAGE_SIZE_BITS;
use crate::mm::address::{PhysAddr, PhysPageNum, VirtAddr, VirtPageNum};
use alloc::vec::Vec;
use alloc::vec;
use crate::mm::frame_allocator::{frame_alloc, FrameTracker};

// PTE 标志位（RISC-V Sv39 规范位）
pub const FLAG_V: u8 = 1 << 0;
pub const FLAG_R: u8 = 1 << 1;
pub const FLAG_W: u8 = 1 << 2;
pub const FLAG_X: u8 = 1 << 3;
pub const FLAG_U: u8 = 1 << 4;
#[allow(dead_code)] // Sv39 规范位全集（G/A/D 当前未消费：硬件 A/D 位启用或全局映射时接通）
pub const FLAG_G: u8 = 1 << 5;
#[allow(dead_code)] // 同上
pub const FLAG_A: u8 = 1 << 6;
#[allow(dead_code)] // 同上
pub const FLAG_D: u8 = 1 << 7;

#[derive(Copy, Clone)]
#[repr(C)]
pub struct PageTableEntry {
    pub bits: usize,
}

impl PageTableEntry {
    pub fn new(ppn: PhysPageNum, flags: u8) -> Self {
        Self { bits: ppn.0 << 10 | flags as usize }
    }
    #[allow(dead_code)] // unmap 的搭子（反映射清位）——随 unmap 一并预埋
    pub fn empty() -> Self {
        Self { bits: 0 }
    }
    pub fn ppn(&self) -> PhysPageNum {
        PhysPageNum(self.bits >> 10 & 0xfff_ffff_ffff)
    }
    pub fn is_valid(&self) -> bool {
        (self.bits & FLAG_V as usize) != 0
    }
}

/// 页表本体：根页帧 + 全部页表帧的 RAII 登记（析构 = 整树释放，rCore ch4 同款）
pub struct PageTable {
    root_ppn: PhysPageNum,
    frames: Vec<FrameTracker>,
}

impl PageTable {
    pub fn new() -> Self {
        crate::println!("[pt dbg] before frame_alloc, heap head = {:#x}", crate::mm::heap::debug_head());
        let frame = frame_alloc().expect("pt: alloc root frame failed");
        crate::println!("[pt dbg] frame_alloc ok, heap head = {:#x}", crate::mm::heap::debug_head());
        let root = frame.ppn();
        let v = vec![frame];
        crate::println!("[pt dbg] vec![frame] ok, heap head = {:#x}", crate::mm::heap::debug_head());
        Self { root_ppn: root, frames: v }
    }

    /// 查找 PTE（不创建中间节点）。叶子级同样查 V 位——
    /// 欠账⑤防御第 1 层："父齐叶缺返回垃圾 PTE"的老坑在 starcore 不存在。
    fn find_pte(&self, vpn: VirtPageNum) -> Option<&mut PageTableEntry> {
        let idxs = vpn.indexes();
        let mut ppn = self.root_ppn;
        for (i, idx) in idxs.iter().enumerate() {
            let pte = &mut ppn.pte_array()[*idx];
            if i == 2 {
                return if pte.is_valid() { Some(pte) } else { None };
            }
            if !pte.is_valid() {
                return None;
            }
            ppn = pte.ppn();
        }
        unreachable!()
    }

    /// 查找并按需创建中间节点（map 用）
    fn find_pte_create(&mut self, vpn: VirtPageNum) -> &mut PageTableEntry {
        let idxs = vpn.indexes();
        let mut ppn = self.root_ppn;
        for (i, idx) in idxs.iter().enumerate() {
            let pte = &mut ppn.pte_array()[*idx];
            if i == 2 {
                return pte;
            }
            if !pte.is_valid() {
                let frame = frame_alloc().expect("pt: alloc mid frame failed");
                *pte = PageTableEntry::new(frame.ppn(), FLAG_V); // 中间节点只设 V
                self.frames.push(frame);
            }
            ppn = pte.ppn();
        }
        unreachable!()
    }

    pub fn map(&mut self, vpn: VirtPageNum, ppn: PhysPageNum, flags: u8) {
        let pte = self.find_pte_create(vpn);
        assert!(!pte.is_valid(), "pt: vpn {:#x} already mapped", vpn.0 << PAGE_SIZE_BITS);
        *pte = PageTableEntry::new(ppn, flags | FLAG_V);
    }

    #[allow(dead_code)] // 反映射原语：进程退出回收/M6 FS 緩存逐出时接通
    pub fn unmap(&mut self, vpn: VirtPageNum) {
        let pte = self.find_pte(vpn).expect("pt: vpn not mapped before unmap");
        assert!(pte.is_valid(), "pt: vpn invalid before unmap");
        *pte = PageTableEntry::empty();
    }

    /// 虚页号 → PTE（Option——欠账⑤防御第 2 层：翻译失败交给调用方，永不 panic）
    pub fn translate(&self, vpn: VirtPageNum) -> Option<PageTableEntry> {
        self.find_pte(vpn).map(|pte| *pte)
    }

    pub fn translate_va(&self, va: VirtAddr) -> Option<PhysAddr> {
        let pte = self.translate(va.page_floor())?;
        let pa = (pte.ppn().0 << PAGE_SIZE_BITS).checked_add(va.page_offset())?;
        Some(PhysAddr::from(pa))
    }

    /// satp 值：MODE=8(SV39) | 根页号
    pub fn token(&self) -> usize {
        8usize << 60 | self.root_ppn.0
    }
}
