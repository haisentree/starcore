//! 地址类型系统（SV39）：PA/VA 与 PPN/VPN 的最小集。
//! rCore ch4 同构但裁剪：只保留 starcore 用到的操作。

pub const PAGE_SIZE: usize = 4096;
pub const PAGE_SIZE_BITS: usize = 12;

#[derive(Copy, Clone, Ord, PartialOrd, Eq, PartialEq, Debug)]
pub struct PhysAddr(pub usize);
#[derive(Copy, Clone, Ord, PartialOrd, Eq, PartialEq, Debug)]
pub struct VirtAddr(pub usize);
#[derive(Copy, Clone, Ord, PartialOrd, Eq, PartialEq, Debug)]
pub struct PhysPageNum(pub usize);
#[derive(Copy, Clone, Ord, PartialOrd, Eq, PartialEq, Debug)]
pub struct VirtPageNum(pub usize);

impl From<usize> for PhysAddr {
    fn from(v: usize) -> Self { Self(v) }
}
impl From<usize> for PhysPageNum {
    fn from(v: usize) -> Self { Self(v) }
}
impl From<usize> for VirtAddr {
    fn from(v: usize) -> Self { Self(v) }
}
impl From<usize> for VirtPageNum {
    fn from(v: usize) -> Self { Self(v) }
}

impl PhysAddr {
    pub fn page_floor(&self) -> PhysPageNum {
        PhysPageNum(self.0 / PAGE_SIZE)
    }
    #[allow(dead_code)] // 对齐断言工具：virtio-blk（M5c）物理页对齐校验的前置
    pub fn aligned(&self) -> bool {
        self.0 % PAGE_SIZE == 0
    }
}

impl VirtAddr {
    pub fn page_floor(&self) -> VirtPageNum {
        VirtPageNum(self.0 / PAGE_SIZE)
    }
    pub fn page_offset(&self) -> usize {
        self.0 & (PAGE_SIZE - 1)
    }
}

impl PhysPageNum {
    /// PTE 数组视图（页表页：512 个条目）——物理地址直访（恒等映射期）。
    /// PageTableEntry 是 #[repr(C)] usize，与 PTE 内存布局严格一致。
    pub fn pte_array(&self) -> &'static mut [crate::mm::page_table::PageTableEntry] {
        let pa = self.0 << PAGE_SIZE_BITS;
        unsafe { core::slice::from_raw_parts_mut(pa as *mut crate::mm::page_table::PageTableEntry, 512) }
    }
    /// 数据字节视图（帧内容直访）
    pub fn bytes_array(&self) -> &'static mut [u8] {
        let pa = self.0 << PAGE_SIZE_BITS;
        unsafe { core::slice::from_raw_parts_mut(pa as *mut u8, PAGE_SIZE) }
    }
}

impl VirtPageNum {
    /// SV39 三级索引：[27..36) 9 位 / [18..27) / [9..18)（自高向低）
    pub fn indexes(&self) -> [usize; 3] {
        let vpn = self.0;
        [
            vpn >> 18 & 0x1ff, // level 2（根表下标）
            vpn >> 9 & 0x1ff,  // level 1
            vpn & 0x1ff,       // level 0（叶子）
        ]
    }
    pub fn step(&mut self) {
        self.0 += 1;
    }
}
