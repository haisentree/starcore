/// SBI 调用层（M1）。
/// 实测（M1 首跑）：rustsbi-qemu 0.2.0-alpha.2 的 legacy shutdown(8) **无效**
/// （QEMU 不退出，timeout 兜底）——D1 ADR 复审条件触发，切换 SRST 标准扩展。
/// legacy console_putchar(1) 实测有效，保留。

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
            in("a2") 0usize,
            in("a6") fid,
            in("a7") ext,
        );
    }
}

/// 单参数 legacy ecall（console_putchar）
fn legacy_call(ext: usize, arg: usize) {
    unsafe {
        core::arch::asm!(
            "ecall",
            inlateout("a0") arg => _,
            in("a6") 0usize,
            in("a7") ext,
        );
    }
}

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
