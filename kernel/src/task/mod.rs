use core::arch::{asm, global_asm};
use core::ptr::addr_of_mut;

use crate::println;
use crate::sbi;

global_asm!(include_str!("switch.S"));

unsafe extern "C" {
    fn __switch(current: *mut TaskContext, next: *const TaskContext);
}

/// 内核执行流的切换上下文：仅 callee-saved 集（ch3 精读：14 字段够用，
/// caller-saved 由 Rust ABI 在调用点保存）。
#[repr(C)]
pub struct TaskContext {
    ra: usize,     // 切入落点（ret 目标）
    sp: usize,     // 该执行流的栈顶
    s: [usize; 12] // s0~s11
}

impl TaskContext {
    pub const fn empty() -> Self {
        Self { ra: 0, sp: 0, s: [0; 12] }
    }

    /// 首次被切到的执行流：__switch 的 ret 直接落入 entry（无 sret、无 TrapContext——
    /// 内核任务不返回用户态，与 rCore ch3 用户任务的 goto_restore 不同）。
    pub fn goto_entry(entry: usize, kstack_top: usize) -> Self {
        Self { ra: entry, sp: kstack_top, s: [0; 12] }
    }
}

#[repr(align(16))] // sp 必须 16 字节对齐（RISC-V ABI）
struct AlignedStack([u8; 8192]);

static mut BOOT_CX: TaskContext = TaskContext::empty();
static mut A_CX: TaskContext = TaskContext::empty();
static mut B_CX: TaskContext = TaskContext::empty();
static mut A_STACK: AlignedStack = AlignedStack([0; 8192]);
static mut B_STACK: AlignedStack = AlignedStack([0; 8192]);
static mut ROUNDS: usize = 0;
const LIMIT: usize = 10;

use crate::timer::busy_ms;

fn task_a() -> ! {
    loop {
        busy_ms(300);
        println!("[A] 300ms slice done, yield to B");
        unsafe {
            __switch(addr_of_mut!(A_CX), addr_of_mut!(B_CX));
        }
    }
}

fn task_b() -> ! {
    loop {
        busy_ms(300);
        println!("[B] 300ms slice done, yield back to BOOT");
        unsafe {
            __switch(addr_of_mut!(B_CX), addr_of_mut!(BOOT_CX));
        }
    }
}

/// M2 协作调度演示：BOOT ↔ A ↔ B 轮转 LIMIT 轮（轮转全程时钟中断透明穿插）。
/// 完成后 SRST 关机。
pub fn demo_collab() -> ! {
    unsafe {
        *addr_of_mut!(A_CX) = TaskContext::goto_entry(task_a as *const () as usize, addr_of_mut!(A_STACK).cast::<u8>().add(8192) as usize);
        *addr_of_mut!(B_CX) = TaskContext::goto_entry(task_b as *const () as usize, addr_of_mut!(B_STACK).cast::<u8>().add(8192) as usize);
    }
    println!("[task] A/B armed with private stacks, BOOT yields to A");

    loop {
        unsafe {
            if *addr_of_mut!(ROUNDS) >= LIMIT {
                println!("[task] {} rounds done — collaboration verified", LIMIT);
                sbi::shutdown(false);
            }
            println!("[BOOT] round {} complete, yielding to A", *addr_of_mut!(ROUNDS));
            __switch(addr_of_mut!(BOOT_CX), addr_of_mut!(A_CX));
            // 被 B 切回：轮转 BOOT→A→B→BOOT 完成
            *addr_of_mut!(ROUNDS) += 1;
        }
    }
}
