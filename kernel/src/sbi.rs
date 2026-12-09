/// SBI 调用层（M1）。
/// 实测（M1 首跑）：rustsbi-qemu 0.2.0-alpha.2 的 legacy shutdown(8) **无效**
/// （QEMU 不退出，timeout 兜底）——D1 ADR 复审条件触发，切换 SRST 标准扩展。
/// legacy console_putchar(1) 实测有效，保留。

#[allow(dead_code)] // M1 案底：legacy putchar 低 8 位截断的案发现场（勿删，见头注释）
const LEGACY_CONSOLE_PUTCHAR: usize = 1;

/// SBI SRST（system reset）标准扩展
const SRST_EID: usize = 0x5352_5354;
const SRST_FID_SYSTEM_RESET: usize = 0;
const SRST_RESET_TYPE_SHUTDOWN: usize = 0;
const SRST_REASON_NO_REASON: usize = 0;
const SRST_REASON_SYSTEM_FAILURE: usize = 1;

/// 双参数 ecall（SRST 用 a0=reset_type a1=reason；a6=FID；a7=EID）
fn sbi_call_2(ext: usize, fid: usize, arg0: usize, arg1: usize) {
    unsafe {
        core::arch::asm!(
            "ecall",
            inlateout("a0") arg0 => _,
            inlateout("a1") arg1 => _,
            in("a6") fid,
            in("a7") ext,
            clobber_abi("C"),   // ★ SBI 调用跨 C ABI：caller-saved（a1/t*）全视为破坏——
                                //   实测教训：缺它时编译器把 la 的 auipc 调度到 ecall 前，
                                //   a1 被 SBI 返回值覆盖 → 符号地址变垃圾 → Load access fault
        );
    }
}

/// 单参数 legacy ecall（console_putchar）
#[allow(dead_code)] // 案底机械 + 备援通道：UART 直写失效时的 SBI 退路（头注释"实测有效，保留"）
fn legacy_call(ext: usize, arg: usize) {
    unsafe {
        core::arch::asm!(
            "ecall",
            inlateout("a0") arg => _,
            in("a6") 0usize,
            in("a7") ext,
            clobber_abi("C"),
        );
    }
}

#[allow(dead_code)] // 备援输出：与 uart 直写（uart.rs）并存，M1 实测有效
pub fn console_putchar(c: usize) {
    legacy_call(LEGACY_CONSOLE_PUTCHAR, c);
}

/// 关机。failure=true 以非零码退出 QEMU（SystemFailure），false 正常退出。
pub fn shutdown(failure: bool) -> ! {
    let reason = if failure {
        SRST_REASON_SYSTEM_FAILURE
    } else {
        SRST_REASON_NO_REASON
    };
    sbi_call_2(SRST_EID, SRST_FID_SYSTEM_RESET, SRST_RESET_TYPE_SHUTDOWN, reason);
    // SRST 若异常，兜底死循环（timeout 杀 QEMU 兜底可观测）
    loop {
        core::hint::spin_loop();
    }
}
/// SBI TIME 扩展（EID 0x54494D45）：set_timer——给 S 态挂 stime 时刻的时钟闹钟。
/// （M1 实测 legacy shutdown 无效的教训：M2 起标准扩展优先，不再用 legacy set_timer。）
const TIME_EID: usize = 0x5449_4D45;
const TIME_FID_SET_TIMER: usize = 0;

pub fn set_timer(stime_value: u64) -> isize {
    // 返回 SBI 错误码（0 = success；非 0 说明扩展不可用——debug 用）
    let mut err: isize = -1;
    unsafe {
        core::arch::asm!(
            "ecall",
            inlateout("a0") stime_value => err,
            in("a6") TIME_FID_SET_TIMER,
            in("a7") TIME_EID,
            clobber_abi("C"),   // 同上：跨 C ABI，防符号地址跨 ecall 缓存
        );
    }
    err
}
