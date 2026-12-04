use core::arch::{asm, global_asm};

use crate::println;
use crate::timer;

global_asm!(include_str!("trap.S"));

unsafe extern "C" {
    fn __alltraps();
}

/// stvec 直指内核 trap 入口。
/// M2 无用户态、无页表（satp 直通）：物理地址 = 虚地址，无需 ch4 式跳板。
/// （跳板页双映射是"换页表而不丢 trap 入口"的机制——M3 页表登场时补。）
pub fn init() {
    unsafe {
        asm!("csrw stvec, {}", in(reg) __alltraps as usize);
    }
}

/// trap 处理器：a0 = 栈上 TrapContext 指针，返回值 = 继续__restore 的 ctx。
/// 布局（与 trap.S 对齐）：+32*8 = sstatus, +33*8 = sepc, +34*8 = scause, +35*8 = stval
#[unsafe(no_mangle)]
pub fn trap_handler(cx: usize) -> usize {
    let cell = |off: usize| unsafe { ((cx + off) as *const usize).read_volatile() };
    let scause = cell(34 * 8);
    let stval = cell(35 * 8);
    let sepc = cell(33 * 8);

    // scause bit63 = Interrupt；低 63 位 = code。SupervisorTimer = 5。
    const TIMER: usize = 1 << 63 | 5;
    match scause {
        TIMER => {
            // 时钟节拍：续上闹钟 + 计数（策略：M2 只计数，M4 起此处是抢占/预算的挂点）
            timer::set_next_trigger();
            timer::tick();
        }
        _ => {
            println!(
                "[starcore][trap] Unsupported: scause={:#x} stval={:#x} sepc={:#x} ctx_sp={:#x}",
                scause, stval, sepc, cx
            );
            panic!("[starcore][trap] fault dump above");
        }
    }
    cx
}
