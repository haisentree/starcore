use core::arch::{asm, global_asm};

use crate::println;
use crate::timer;

global_asm!(include_str!("trap.S"));

unsafe extern "C" {
    fn __alltraps();
}

/// 阶段 1（页表激活前）：stvec 直指 __alltraps 物理地址；
/// **sscratch 预存 trap_handler 链接地址**——跳板 VA 执行时寄存器间接绝对跳转
/// （ch9 __alltraps_k 同款：跳板页是"地址无关代码"，只准 jr/jalr 不准 call）。
pub fn init_phys() {
    unsafe {
        asm!("csrw stvec, {}", in(reg) __alltraps as usize);
        asm!("csrw sscratch, {}", in(reg) trap_handler as usize);
    }
}

/// 阶段 2（页表激活后）：stvec 切跳板虚地址——时钟中断经高半区 TRAMPOLINE
/// 页表翻译命中 __alltraps 物理页（M2 留缺口的偿还，跳板双映射的实态验证）。
pub fn init_trampoline(stvec_value: usize) {
    unsafe {
        asm!("csrw stvec, {}", in(reg) stvec_value);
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
