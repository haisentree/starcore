use core::arch::asm;
use core::ptr::addr_of_mut;

use crate::sbi;
use crate::println;

const TICKS_PER_SEC: usize = 100;
// QEMU virt 平台 time/cycle 频率 10MHz（ch3 实测锚点：rdtime 与 set_timer 同频）
const CLOCK_FREQ: usize = 10_000_000;

static mut TICKS: usize = 0;

/// rdtime：机器时间寄存器（rdtime = rdcycle 的 time 别名）
pub fn get_time() -> usize {
    unsafe {
        let t;
        asm!("rdtime {}", out(reg) t);
        t
    }
}

pub fn set_next_trigger() {
    // ★M4b 收官恢复（2026-12-05）：跳板链路四缺陷修复并三连验收通过后回归。
    //   （实验 C 隔离变量期间的移除状态就此终结——时钟中断走 __alltraps/__alltraps_k。）
    let ret = sbi::set_timer((get_time() + CLOCK_FREQ / TICKS_PER_SEC) as u64);
    if ret != 0 {
        panic!("[starcore][timer] SBI set_timer failed, error = {}", ret);
    }
}

/// 时间基准忙等（rdtime 校准，10MHz → 1ms = 10000 tick）
pub fn busy_ms(ms: usize) {
    let deadline = get_time() + ms * 10_000;
    while get_time() < deadline {
        core::hint::spin_loop();
    }
}

/// 时钟基础设施初始化：使能 STIE + sstatus.SIE，挂第一只闹钟。
pub fn init() {
    unsafe {
        // sie.STIE = bit5
        asm!("csrs sie, {}", in(reg) 1usize << 5);
        // sstatus.SIE = bit1（全局中断开关；trap 进出时硬件会与 SPIE 联动）
        asm!("csrs sstatus, {}", in(reg) 1usize << 1);
    }
    set_next_trigger();
}

/// 每次 SupervisorTimer 到来调用（trap_handler 内）。
pub fn tick() {
    // ★S1 抢占判定先行（T7 二期）：计满时间片即切走；set_next_trigger 在调用方
    //   trap_handler 的 TIMER 分支已先执行，闹钟链条不受切换影响。
    crate::task::scheduler::tick_preempt();
    let ticks = addr_of_mut!(TICKS);
    unsafe {
        *ticks += 1;
        if *ticks % TICKS_PER_SEC == 0 {
            println!(
                "[timer] {}s elapsed ({} ticks) — interrupt served, task continues",
                *ticks / TICKS_PER_SEC,
                *ticks
            );
        }
    }
}
