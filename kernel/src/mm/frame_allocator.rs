//! 物理帧分配器：StackFrameAllocator（rCore ch4 同款简化）+ FrameTracker RAII。
//! 照搬清单第 3 项：帧生命周期绑定类型，Drop 即归还。
//! 欠账④纪律：分配即清零（新帧内容不可假设为零）。

use crate::config::MEMORY_END;
use crate::mm::address::{PhysAddr, PhysPageNum};
use alloc::vec::Vec;
use core::ptr::addr_of_mut;

static mut FRAME_ALLOCATOR: Option<StackFrameAllocator> = None;

/// 栈式分配：recycled 优先（归还的帧），否则推进 current
pub struct StackFrameAllocator {
    current: usize,       // 下一个待分配页号
    end: usize,           // 物理内存上界页号
    recycled: Vec<usize>, // 已归还可复用页号栈
}

impl StackFrameAllocator {
    pub fn new(ekernel: usize) -> Self {
        let start = PhysAddr::from(ekernel).page_floor().0 + 1;
        let end = PhysAddr::from(MEMORY_END).page_floor().0;
        crate::println!("[frame] delivery starts at ppn {:#x} (pa {:#x})", start, start << 12);
        Self { current: start, end, recycled: Vec::new() }
    }

    fn alloc(&mut self) -> Option<PhysPageNum> {
        if let Some(ppn) = self.recycled.pop() {
            Some(ppn.into())
        } else if self.current < self.end {
            let p = self.current;
            self.current += 1;
            Some(p.into())
        } else {
            None
        }
    }

    fn dealloc(&mut self, ppn: PhysPageNum) {
        let ppn = ppn.0;
        // 双重归还防御（rCore 同款）
        if ppn >= self.current || self.recycled.iter().any(|&v| v == ppn) {
            panic!("[starcore][frame] double-dealloc of ppn {:#x}", ppn);
        }
        self.recycled.push(ppn);
    }
}

/// 帧句柄：RAII。持有 = 占用；Drop = 归还。
pub struct FrameTracker(pub PhysPageNum);

impl FrameTracker {
    pub fn ppn(&self) -> PhysPageNum {
        self.0
    }
}

impl Drop for FrameTracker {
    fn drop(&mut self) {
        frame_dealloc(self.0);
    }
}

/// 分配一帧（**分配即清零**——欠账④纪律）
pub fn frame_alloc() -> Option<FrameTracker> {
    let f = frame_allocator().alloc().map(FrameTracker);
    if let Some(t) = &f {
        t.0.bytes_array().fill(0);
    }
    f
}

pub fn frame_dealloc(ppn: PhysPageNum) {
    frame_allocator().dealloc(ppn);
}

fn frame_allocator() -> &'static mut StackFrameAllocator {
    unsafe {
        (*addr_of_mut!(FRAME_ALLOCATOR)).as_mut().unwrap()
    }
}

/// 交付区起点 = ekernel（linker 符号，linker.ld 的 PROVIDE）
pub fn init_frame_allocator(ekernel: usize) {
    unsafe {
        *addr_of_mut!(FRAME_ALLOCATOR) = Some(StackFrameAllocator::new(ekernel));
    }
}
