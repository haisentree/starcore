//! deadloop：S1 抢占验收对象（T7 二期）——2 秒纯自旋后优雅退出。
//! 协作调度下它会饿死就绪队列（M2~M4 纪律的代价），S1 下每 20ms 被切走一次；
//! 期间 [timer] 打印与邻居输出持续 = "死循环不得饿死邻居"的活证据。
//! 它也是场景 A 里最后一个退出的客户端——负责给 uartd 发 DIE（全退关机的前置）。

#![no_std]
#![no_main]

use userapp::{chan_send, exit, gettime, getpid, uart_puts, HCHAN, OP_DIE};

// U 态 rdtime 非法（mcounteren.time=0，M5a 首跑实测 illegal_instruction stval=0xc0102573）
// ——计时走内核代读 syscall，每 10k 次自旋查一次（ecall 频率可控）
// ★单位教训（M5a 首跑实锤 20s 而非 2s）：10MHz/10^4 = ms 单位；此前误按 0.1ms
//   单位加 deadline → 10 倍超时。时间换算必须在同一行内写明单位。
fn now_ms() -> usize {
    gettime() / 10_000 // 10MHz ticks → ms
}

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    uart_puts("deadloop: spinning 2s — S1 preemption fodder\n");
    let deadline = now_ms() + 2_000; // ms
    while now_ms() < deadline {
        for _ in 0..10_000 {
            core::hint::spin_loop();
        }
    }
    uart_puts("deadloop: survived 2s under preemption — exiting\n");
    chan_send(HCHAN, OP_DIE, getpid() as usize, 0); // 场景 A：末位客户端关灯
    exit(0);
}
