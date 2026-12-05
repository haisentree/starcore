//! trap 原语（M4b）：双跳板 + syscall 分发 + 用户进程故障处理。
//!
//! stvec 三态（★比 rCore 多一行防御：handler 入口显式切回内核入口，残留窗口归零——
//! rCore 靠"用户 VA ⊆ 内核恒等映射区"的隐式安全网存活，starcore 不赌布局）：
//!   引导期        stvec=__alltraps（恒等 VA，两表同视）
//!   内核态        stvec=__alltraps_k + sscratch=trap_handler_k（jalr 纪律；
//!                 ★__alltraps_k 必须 4 字节对齐——stvec 是 WARL，mode=10b 拒写）
//!   用户态        stvec=__alltraps（恒等 VA）+ sscratch=cx 页 VA（换栈）；
//!                 由 __restore 在 SIE=0 窗口内写入（trap_return 不再先行写）
//!
//! TrapContext（39 槽）：32=sstatus 33=sepc 34=kernel_satp 35=kernel_sp
//!   36=用户态 trap_handler（spawn 预存三值） 37=scause 38=stval；x2 槽=用户栈顶。
//!   __alltraps 跳 trap_handler 时以 a0 传 cx VA（jr 不传参的坑已修）。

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
// ★M4b 破案修正（2026-12-05 反汇编+WARL 复核）："stvec 写蒸发"的最终解释
//   【不是 LLVM】——release 反汇编证明 init_trampoline 的两条 csrw 都在且顺序正确；
//   真凶是【stvec 的 WARL 语义】：__alltraps_k 链接在 0x802000ea（低 2 位=10b 保留
//   mode），QEMU 拒写保原值 → 读回仍是前一条写入的高半区值，表象酷似"第二条被删"。
//   trap.S 给 __alltraps_k 加 .align 2 后写入生效（boot 打印 stvec=__alltraps_k 实测）。
//   （历史上 options(nomem,nostack) 的 LLVM 折叠教训仍成立——CSR 写务必显式 lateout
//   或保守 options；本案是两个真因叠加造成的误诊链。）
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

/// 跳板页的用户态 stvec：stext 物理页恒等 VA + __alltraps 页内偏移
/// （恒等跳板方案：__alltraps 链接地址=用户 AS 映射的同 VA；__restore 尾段自行写入）
fn trap_page_user_va() -> usize {
    unsafe { __alltraps as *const () as usize }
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
    const EXTERNAL: usize = 1 << 63 | 9;
    match scause {
        TIMER => {
            crate::timer::set_next_trigger();
            crate::timer::tick();
        }
        // ★irq 桥（M5b）：内核态外部中断——查表发消息，不做业务解析（T9 ADR）
        EXTERNAL => crate::irq::forward(),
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
        // syscall：a7=x[17]，参数 a0~a3=x[10..14]（M5a 扩到 4 槽：channel 消息三数据字+句柄）；
        // 返回值写 x[10]；sepc+=4
        let args = [rd(10 * 8), rd(11 * 8), rd(12 * 8), rd(13 * 8)];
        let id = rd(17 * 8);
        let ret = syscall(id, args, cx_pa);
        wr(10 * 8, ret as usize);
        wr(CX_SEPC, rd(CX_SEPC) + 4);
    } else if scause == TIMER {
        crate::timer::set_next_trigger();
        crate::timer::tick();
    } else if scause == (1 << 63 | 9) {
        // ★irq 桥（M5b）：U 态期间的外部中断——同内核态路径，查表发消息即返回
        crate::irq::forward();
    } else if scause & (1 << 63) == 0 && matches!(scause, 1 | 2 | 5 | 7 | 12 | 13 | 15) {
        // ★2 = illegal instruction（M5a 实测：U 态 rdtime 撞 mcounteren.time=0 → csrr time 非法）
        //   归入杀进程保内核——进程 bug 不该陪葬内核（wildpage 同款待遇）
        // 用户态访存类 fault：**杀进程、保内核**（细分篇 7 的爆炸半径收缩首实现）
        println!(
            "[starcore] user fault: tid={} scause={:#x} stval={:#x} sepc={:#x} — killed (kernel alive)",
            t.inner().tid,
            scause,
            stval,
            rd(CX_SEPC)
        );
        // 最小收尸（M5b 闭环）：fault 杀死 = code -1，通知 shell
        let pid = t.process.upgrade().map(|p| p.pid).unwrap_or(0);
        crate::task::process::notify_exit(pid, -1);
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
/// __restore(cx_va, user_satp) → 切页表/关中断/设 stvec/sscratch → sret 进用户态。
/// ★stvec 的写入收拢进 __restore 尾段（SIE=0 之后）——此前 trap_return 先行
///   csrw 用户跳板，与 set_kernel_entry 的内核态语义存在竞态窗口（M4b 收口）。
pub fn trap_return() -> ! {
    let t = current();
    let cx_va = t.inner().trap_cx_pa;   // 恒等 VA = 物理基址（两表同 VA 可见）
    let user_satp = t.inner().user_satp;
    unsafe {
        __restore(cx_va, user_satp);
    }
    unreachable!("__restore must sret")
}

/// spawn_user 用：内核 trap handler 链接地址（内核态 sscratch 纪律用）
pub fn trap_handler_k_addr() -> usize {
    (unsafe { trap_handler_k as *const () as usize })
}

/// spawn_user 用：【用户态】trap_handler 链接地址（TrapContext 预存 36 槽）。
/// ★M4b 破案：此前误存 trap_handler_k 地址——用户版 __alltraps 跳进去后
///   语义完全错位（kstack ctx vs cx 页、缺 syscall/fault 分发、无 trap_return）。
pub fn trap_handler_addr() -> usize {
    trap_handler as *const () as usize
}

/// sys_spawn 用：__alltraps 链接地址（客户端 TrapContext 预存的跳板入口）
pub fn trap_entry_addr() -> usize {
    unsafe { __alltraps as *const () as usize }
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
