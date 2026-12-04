pub mod address;
pub mod frame_allocator;
pub mod memory_set;
pub mod page_table;

pub use address::{PhysAddr, PhysPageNum, VirtAddr, VirtPageNum};
pub use frame_allocator::{frame_alloc, FrameTracker};
pub use memory_set::MemorySet;
pub use page_table::PageTable;

pub const PAGE_SIZE: usize = address::PAGE_SIZE;
pub const PAGE_SIZE_BITS: usize = address::PAGE_SIZE_BITS;

/// 全局内核地址空间（mm::init 建立；**永不移交**——所有用户 trap 切换到它执行内核逻辑）
pub static mut KERNEL_SPACE: Option<MemorySet> = None;

use core::ptr::addr_of_mut;

pub fn kernel_space() -> &'static mut MemorySet {
    unsafe { (*addr_of_mut!(KERNEL_SPACE)).as_mut().unwrap() }
}

/// M3 初始化：clear_bss 之后、任何堆使用之前调用。
/// 返回跳板形态的 stvec 值（trap::init_trampoline 用）。
pub fn init(trap_entry_pa: usize) -> usize {
    crate::heap::init_heap();
    frame_allocator::init_frame_allocator(ekernel_symbol());
    let space = MemorySet::new_kernel(trap_entry_pa);
    let stvec = space.trampoline_stvec(trap_entry_pa);
    space.activate();
    unsafe {
        *addr_of_mut!(KERNEL_SPACE) = Some(space);
    }
    stvec
}

unsafe extern "C" {
    fn ekernel();
}

fn ekernel_symbol() -> usize {
    unsafe { ekernel as *const () as usize }
}
