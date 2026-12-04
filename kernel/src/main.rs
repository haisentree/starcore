#![no_std]
#![no_main]
extern crate alloc;

#[macro_use]
mod console;
mod config;
mod heap;
mod lang_items;
mod mm;
mod sbi;
mod sync;
mod task;
mod timer;
mod trap;
mod uart;

use core::arch::global_asm;

global_asm!(include_str!("entry.asm"));

unsafe extern "C" {
    fn sbss();
    fn ebss();
    fn __alltraps();
}

/// 清零 .bss（欠账④纪律：加载器不清 bss，不能假设 RAM 全零）
fn clear_bss() {
    unsafe {
        let sb = sbss as usize as *mut u8;
        let size = ebss as usize - sbss as usize;
        sb.write_bytes(0, size);
    }
}

/// 内核入口（entry.asm 设置好栈后跳到这里）。
/// M3 验收：堆 + 帧分配器 + SV39 内核地址空间（恒等映射）+ 跳板双映射 + satp 切换
/// + 三项翻译验证（恒等/跳板/野地址 None）+ M2 的时钟与协作调度在新页表下继续工作。
#[unsafe(no_mangle)]
pub fn rust_main() -> ! {
    println!("[starcore] M3 boot @ 0x80200000 (M1/M2 复检)");
    clear_bss();
    println!("[mm] bss cleared, heap initialized");

    trap::init_phys(); // M2 老路径：stvec 直指物理 __alltraps（页表激活前的唯一选项）
    timer::init(); // 先挂闹钟再切页表——切换后 10ms 内的第一响就应从跳板进来

    println!("[mm] building kernel address space...");
    let stvec_trampoline = mm::init(__alltraps as usize);
    println!("[mm] kernel AS activated: satp = {:#x}", mm::kernel_space().page_table.token());

    // —— 三项翻译验证（欠账⑤纪律的第一次自用）——
    let t1 = mm::kernel_space().translate(crate::mm::VirtAddr::from(0x8020_0000));
    println!("[mm] translate(0x80200000) = {:?}  (identity expected)", t1.map(|pa| pa.0));
    let t2 = mm::kernel_space().translate(crate::mm::VirtAddr::from(crate::config::TRAMPOLINE));
    println!(
        "[mm] translate(TRAMPOLINE) = {:?}  (→ stext page {})",
        t2.map(|pa| pa.0),
        0x8020_0000usize / 4096 * 4096
    );
    let t3 = mm::kernel_space().translate(crate::mm::VirtAddr::from(0x0));
    println!("[mm] translate(0x0) = {:?}  (None expected — debt-5 defense)", t3.map(|pa| pa.0));

    // stvec 切跳板：此后时钟中断从高半区 TRAMPOLINE 进来（页表翻译命中）
    trap::init_trampoline(stvec_trampoline);
    println!("[trap] stvec -> TRAMPOLINE (paging path)");

    println!("[task] relaunching collaboration under paging");
    task::demo_collab(); // M2 的三流轮转在新页表下重跑——中断/切换/打印全链路复检
}
