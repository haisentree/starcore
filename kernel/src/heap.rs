//! 内核堆：手写最简空闲链分配器（零依赖原则；buddy_system_allocator crate
//! 在网络不稳时不拉）。教学优先：单链空闲块 + first-fit + 相邻合并。
//!
//! 结构：UnsafeCell 包状态（单核协作安全，M5 中断场景再升级 IntrFreeCell 式）。

use core::alloc::{GlobalAlloc, Layout};
use core::cell::UnsafeCell;
use core::mem;
use core::ptr::{null, null_mut};

const HEAP_POOL_SIZE: usize = 256 * 1024; // 256KiB 内核堆

struct FreeBlock {
    size: usize, // 含本头部的总大小
    next: *mut FreeBlock,
}

struct ListState {
    head: *mut FreeBlock, // 空闲链头（按地址序）
}

pub struct KernelAllocator {
    state: UnsafeCell<ListState>,
    space: UnsafeCell<*mut u8>,
}

unsafe impl Sync for KernelAllocator {}

impl KernelAllocator {
    const fn new() -> Self {
        Self { state: UnsafeCell::new(ListState { head: null_mut() }), space: UnsafeCell::new(null_mut()) }
    }

    /// 初始化：整个池子成为单个空闲块（任何 alloc 前调用一次）
    unsafe fn init_once(&self, space: *mut u8, total: usize) {
        unsafe {
            let block = space as *mut FreeBlock;
            (*block).size = total;
            (*block).next = null_mut();
            (*self.state.get()) = ListState { head: block };
            (*self.space.get()) = space;
        }
    }
}

fn align_up(n: usize, align: usize) -> usize {
    (n + align - 1) & !(align - 1)
}

// 头部大小：用户数据从块头之后开始（★M3 实测教训：若返回头部地址，
// 用户数据会覆盖 size/next——链表立即损坏，first-fit 扫描拿着垃圾 next 走进深渊）
const HEAD: usize = mem::size_of::<FreeBlock>();

unsafe impl GlobalAlloc for KernelAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe {
        let total = align_up(
            layout.size() + HEAD,
            mem::align_of::<FreeBlock>().max(layout.align()),
        );
        let state = &mut *self.state.get();
        let mut prev: *mut FreeBlock = null_mut();
        let mut cur = state.head;
        // first-fit 扫描
        while !cur.is_null() {
            let csize = (*cur).size;
            if csize >= total {
                // ★ 关键：无论切块还是整块，cur 都必须从链中【摘除】——
                //   它现在是"已分配块"，其头部即将被用户数据覆盖。
                //   （M3 实测：漏摘时 cur 留链且数据区被写 → dealloc 回退 HEAD
                //    恰好命中自己 → 插入逻辑产生 next=自环 → first-fit 死循环）
                let remain = csize - total;
                let rest = if remain >= HEAD {
                    // 切块：块尾留下空闲块（接管 cur 的链位）
                    let new_block = (cur as *mut u8).add(total) as *mut FreeBlock;
                    (*new_block).size = remain;
                    (*new_block).next = (*cur).next;
                    (*cur).size = total;
                    new_block
                } else {
                    (*cur).next
                };
                if prev.is_null() {
                    state.head = rest;
                } else {
                    (*prev).next = rest;
                }
                return (cur as *mut u8).add(HEAD); // ★ 数据区 = 头部之后
            }
            prev = cur;
            cur = (*cur).next;
        }
        null_mut() // 堆耗尽
        }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe {
        let total = align_up(
            layout.size() + HEAD,
            mem::align_of::<FreeBlock>().max(layout.align()),
        );
        let state = &mut *self.state.get();
        let block = ptr.sub(HEAD) as *mut FreeBlock; // ★ 回退到块头
        (*block).size = total;
        // 按地址序插回，相邻合并
        let mut cur = state.head;
        let mut prev: *mut FreeBlock = null_mut();
        while !cur.is_null() && (cur as usize) < (block as usize) {
            prev = cur;
            cur = (*cur).next;
        }
        if prev.is_null() {
            state.head = block;
        } else {
            (*prev).next = block;
        }
        (*block).next = cur;
        if !cur.is_null() && (block as usize) + total == (cur as usize) {
            (*block).size += (*cur).size;
            (*block).next = (*cur).next;
        }
        if !prev.is_null() && (prev as usize) + (*prev).size == (block as usize) {
            (*prev).size += (*block).size;
            (*prev).next = (*block).next;
        }
        }
    }
}

static mut HEAP_SPACE: [u8; HEAP_POOL_SIZE] = [0; HEAP_POOL_SIZE];

#[global_allocator]
static HEAP: KernelAllocator = KernelAllocator::new();

/// 堆初始化（mm::init 里、任何 Vec/Box 之前调用）
pub fn init_heap() {
    unsafe {
        let space = (&raw mut HEAP_SPACE) as *mut u8;
        HEAP.init_once(space, HEAP_POOL_SIZE);
        let st = &*HEAP.state.get();
        let sp = *HEAP.space.get();
        crate::println!(
            "[heap] head={:#x} space={:#x} total={:#x}",
            st.head as usize, sp as usize, HEAP_POOL_SIZE
        );
        // 自检：head 应 = 池基址、池块大小应 = 总池
        let st = &*HEAP.state.get();
        let sp = *HEAP.space.get();
        crate::println!(
            "[heap] head={:#x} space={:#x} total={:#x}",
            st.head as usize, sp as usize, HEAP_POOL_SIZE
        );
    }
}

/// 自检辅助：当前空闲链头
pub fn debug_head() -> usize {
    unsafe { (&*HEAP.state.get()).head as usize }
}
