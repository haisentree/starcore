//! trap 原语（M4b）：双跳板 + syscall 分发 + 用户进程故障处理。
//!
//! stvec 三态（★比 rCore 多一行防御：handler 入口显式切回内核入口，残留窗口归零——
//! rCore 靠"用户 VA ⊆ 内核恒等映射区"的隐式安全网存活，starcore 不赌布局）：
//!   引导期        stvec=__alltraps 物理
//!   内核态        stvec=__alltraps_k + sscratch=trap_handler_k（jalr 纪律）
//!   用户态(sret前) stvec=TRAMPOLINE + sscratch=TRAP_CONTEXT_VA（换栈）
//!
//! TrapContext（39 槽）：32=sstatus 33=sepc 34=kernel_satp 35=kernel_sp
//!   36=trap_handler（spawn 预存三值） 37=scause 38=stval；x2 槽=用户栈顶。

use core::arch::{asm, global_asm};

use crate::println;
use crate::syscall::syscall;
use crate::task::scheduler::{current, schedule};
use crate::task::thread::ThreadStatus;

global_asm!(include_str!("trap.S"));

unsafe extern "C" {
    fn __alltraps();
    fn __alltraps_k();
    fn __restore(cx_va: usize, user_satp: usize);
    fn __restore_user();
}

pub const CX_SSTATUS: usize = 32 * 8;
pub const CX_SEPC: usize = 33 * 8;
pub const CX_KERNEL_SATP: usize = 34 * 8;
pub const CX_KERNEL_SP: usize = 35 * 8;
pub const CX_TRAP_HANDLER: usize = 36 * 8;
pub const CX_SCAUSE: usize = 37 * 8;
pub const CX_STVAL: usize = 38 * 8;



// ★CSR 名是 immediate——不能用寄存器泛型封装（M4b 实测：csrw a1 形式非法）。
// 每个 CSR 手写具体指令。
// ★M4b 实测：options(nomem, nostack) 让 LLVM 把"无输出 CSR 写"视为可删/可重排
//   纯节点——set_kernel_entry 的 stvec/sscratch 写整段蒸发（读回仍是 rustsbi 初值
//   0xfffffffffffff010）。修复：去 options（默认最保守，不可删不可重排）。
//   ★连带修正 M3 结论：M3/M4b 的"跳板路径"此前从未真正生效——时钟中断一直走
//   init_phys 的物理直指 stvec（恒等映射恰好可用），本修复才是跳板首次启用。
fn set_stvec(v: usize) {
    unsafe { asm!("csrw stvec, {}", in(reg) v) }
}
fn set_sscratch(v: usize) {
    unsafe { asm!("csrw sscratch, {}", in(reg) v) }
}

/// 阶段 0（引导期，satp=0）：stvec 直指物理 __alltraps；sscratch=内核 handler（纪律）
pub fn init_phys() {
    set_stvec((unsafe { __alltraps as *const () as usize }));
    set_sscratch((unsafe { trap_handler_k as *const () as usize }));
}

/// 内核态入口（trap_handler_k Rust 入口首行调用——残留窗口归零防御）
pub fn set_kernel_entry() {
    set_stvec((unsafe { __alltraps_k as *const () as usize }));
    set_sscratch((unsafe { trap_handler_k as *const () as usize }));
}

/// 用户态入口（sret 前调用）：stvec = 跳板页恒等 VA（__alltraps 页内偏移）
/// ——两套页表对该 VA 映射同一物理页，satp 切换后取指无缝（恒等跳板方案）
pub fn set_user_entry() {
    let t = current();
    let cx_pa = t.inner().trap_cx_pa;
    let base = cx_pa & !0xFFF; // cx 页基址即跳板所在页？——跳板页 = stext 页（0x80200000）
    let _ = base;
    set_stvec(trap_page_user_va());
}

/// 跳板页的用户态 stvec：stext 物理页恒等 VA + __alltraps 页内偏移
fn trap_page_user_va() -> usize {
    let trap_pa = (unsafe { __alltraps as *const () as usize }) & !0xFFF;
    trap_pa + ((unsafe { __alltraps as *const () as usize }) & 0xFFF)
}

/// 页表激活后的标记性切换（内核态真实入口由 set_kernel_entry 定）
pub fn init_trampoline(stvec_value: usize) {
    set_stvec(stvec_value);
    set_kernel_entry();
}

/// 内核态 trap 处理（__alltraps_k jalr 进入；a0 = 内核栈上 ctx）
#[unsafe(no_mangle)]
pub fn trap_handler_k(ctx_kstack: usize) -> usize {
    let rd = |off: usize| unsafe { ((ctx_kstack + off) as *const usize).read_volatile() };
    let scause = rd(CX_SCAUSE);
    let stval = rd(CX_STVAL);

    const TIMER: usize = 1 << 63 | 5;
    match scause {
        TIMER => {
            crate::timer::set_next_trigger();
            crate::timer::tick();
        }
        _ => panic!(
            "[starcore][trap-k] Unsupported: scause={:#x} stval={:#x} sepc={:#x}",
            scause,
            stval,
            rd(33 * 8)
        ),
    }
    ctx_kstack
}

/// 用户态 trap 处理（跳板 jr 进入；内核 AS 下 cx 物理直访）。
/// cx_user_va = 用户 AS 视角 TrapContext VA（__restore 返回用）。
#[unsafe(no_mangle)]
pub fn trap_handler(cx_user_va: usize) -> ! {
    // ★ 残留窗口归零防御（rCore 无此行）
    set_kernel_entry();

    let t = current();
    let cx_pa = t.inner().trap_cx_pa;
    let rd = |off: usize| unsafe { ((cx_pa + off) as *const usize).read_volatile() };
    let wr = |off: usize, v: usize| unsafe { ((cx_pa + off) as *mut usize).write_volatile(v) };

    let scause = rd(CX_SCAUSE);
    let stval = rd(CX_STVAL);

    const UENV_CALL: usize = 8;
    const TIMER: usize = 1 << 63 | 5;

    if scause == UENV_CALL {
        // syscall：a7=x[17]，参数 a0~a2=x[10..13]；返回值写 x[10]；sepc+=4
        let args = [rd(10 * 8), rd(11 * 8), rd(12 * 8)];
        let id = rd(17 * 8);
        let ret = syscall(id, args, cx_pa);
        wr(10 * 8, ret as usize);
        wr(CX_SEPC, rd(CX_SEPC) + 4);
    } else if scause == TIMER {
        crate::timer::set_next_trigger();
        crate::timer::tick();
    } else if scause & (1 << 63) == 0 && matches!(scause, 1 | 5 | 7 | 12 | 13 | 15) {
        // 用户态访存类 fault：**杀进程、保内核**（细分篇 7 的爆炸半径收缩首实现）
        println!(
            "[starcore] user fault: tid={} scause={:#x} stval={:#x} sepc={:#x} — killed (kernel alive)",
            t.inner().tid,
            scause,
            stval,
            rd(CX_SEPC)
        );
        t.inner().status = ThreadStatus::Exited;
        schedule();
    } else {
        panic!(
            "[starcore][trap] Unsupported user trap: scause={:#x} stval={:#x} sepc={:#x}",
            scause,
            stval,
            rd(CX_SEPC)
        );
    }
    // ★ 修复（M4b 实测）：跳板 jr 进入本函数【不写 ra】——Rust 返回时 ret 用
    //   用户态遗留的垃圾 ra → 跳随机地址 → fault 自锁。rCore 同款：
    //   handler 尾部必调 trap_return()（noreturn，__restore → sret 回用户态）。
    trap_return()
}

/// 用户线程的内核返回出口（首次调度/每次 syscall 完）：
/// 切用户 stvec + __restore(cx_va, user_satp) → sret 进用户态。
pub fn trap_return() -> ! {
    set_user_entry();
    let t = current();
    let cx_va = t.inner().trap_cx_pa;   // 恒等 VA = 物理基址（两表同 VA 可见）
    let user_satp = t.inner().user_satp;
    unsafe {
        asm!("csrw stvec, {}", in(reg) trap_page_user_va());
        __restore(cx_va, user_satp);
    }
    unreachable!("__restore must sret")
}

/// spawn_user 用：内核 trap handler 链接地址（TrapContext 预存 36 槽）
pub fn trap_handler_k_addr() -> usize {
    (unsafe { trap_handler_k as *const () as usize })
}

/// spawn_user 用：trap_return 的链接地址（用户线程首次调度落点）
pub fn trap_return_symbol() -> usize {
    __restore as *const () as usize
}

pub fn __alltraps_k_addr() -> usize {
    unsafe { __alltraps_k as *const () as usize }
}

/// spawn_user 用：__restore_user 的链接地址（s0/s1 参数协议，见 trap.S）
pub fn __restore_user_addr() -> usize {
    __restore_user as *const () as usize
}
