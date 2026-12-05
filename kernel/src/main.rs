#![no_std]
#![no_main]

extern crate alloc;

#[macro_use]
mod console;
mod caps;
mod config;
mod elf;
mod heap;
mod ipc;
mod irq;
mod lang_items;
mod mm;
mod sbi;
mod sync;
mod syscall;
mod task;
mod timer;
mod trap;
mod uart;

use alloc::sync::Arc;
use core::arch::global_asm;
use core::ptr::addr_of_mut;

global_asm!(include_str!("entry.asm"));

// 用户应用 ELF（构建管线：make 先编 userapp 再编 kernel——Makefile 顺序保证文件存在）
static HELLO_ELF: &[u8] = include_bytes!("../../userapp/target/riscv64gc-unknown-none-elf/release/hello");
static BADPTR_ELF: &[u8] = include_bytes!("../../userapp/target/riscv64gc-unknown-none-elf/release/badptr");
static WILDPAGE_ELF: &[u8] = include_bytes!("../../userapp/target/riscv64gc-unknown-none-elf/release/wildpage");
static UARTD_ELF: &[u8] = include_bytes!("../../userapp/target/riscv64gc-unknown-none-elf/release/uartd");
static DEADLOOP_ELF: &[u8] = include_bytes!("../../userapp/target/riscv64gc-unknown-none-elf/release/deadloop");

use caps::{Handle, KernelObject, RIGHT_READ, RIGHT_WRITE};
use ipc::{Channel, Message};
use task::process::{alloc_shared_frame, Process, SpawnInject};
use task::scheduler::{current, run_tasks, spawn_thread, yield_now};

// —— M5a IPC 协议常量（与 userapp/src/lib.rs 镜像；crate 拆分后归 userlib）——
const SHARED_COMM_VA: usize = 0x0200_0000;   // 客户端侧通信页 VA
const UARTD_COMM_BASE: usize = 0x0300_0000;  // uartd 侧：BASE + 客户端 pid * 4096

/// 客户端注入包：channel 句柄（首注入 = gen1/idx0 协议常量，句柄随消息返回的
/// Zircon 式握手是 M5b 债）。
fn client_inject(chan: &Arc<Channel>) -> SpawnInject {
    SpawnInject {
        device_pages: alloc::vec::Vec::new(),
        shared_pages: alloc::vec::Vec::new(),
        handles: alloc::vec![(
            KernelObject::Channel(chan.clone()),
            2, // obj_kind_tag: 2=Channel
            RIGHT_READ | RIGHT_WRITE
        )],
    }
}

unsafe extern "C" {
    fn sbss();
    fn ebss();
    fn __alltraps();
}

/// 清零 .bss（欠账④纪律：加载器不清 bss，不能假设 RAM 全零）
fn clear_bss() {
    unsafe {
        let sb = (unsafe { sbss as *const () as usize }) as *mut u8;
        let size = (unsafe { ebss as *const () as usize }) - (unsafe { sbss as *const () as usize });
        sb.write_bytes(0, size);
    }
}

// M4 demo 全局（单 crate 期直接静态持有；crate 拆分后归 Process 结构）
static mut ROOT_PROC: Option<Arc<Process>> = None;
static mut DEMO_CHANNEL: Option<Arc<Channel>> = None;
static mut H_CHAN: Handle = 0;

fn root() -> Arc<Process> {
    unsafe { (*addr_of_mut!(ROOT_PROC)).clone().unwrap() }
}
fn demo_chan() -> Arc<Channel> {
    unsafe { (*addr_of_mut!(DEMO_CHANNEL)).clone().unwrap() }
}

/// 线程 A：发起方（send ping → yield → recv pong），3 轮后做 T3/T6 验证并关机
fn task_a() -> ! {
    let me = current();
    let chan = demo_chan();
    for i in 0..3 {
        chan.send(Message::new(1, i, 0, 0), &me);
        println!("[A] sent ping #{}", i);
        yield_now(); // 让 B 跑（协作单核下消息协议的显式交接点）
        let msg = chan.recv(&me).expect("A: channel dead");
        println!(
            "[A] got pong #{} (data0={} round {}) — rendezvous verified",
            i, msg.data[0], msg.data[1]
        );
        yield_now();
    }

    // —— T3 验证：伪造句柄（generation 翻转）机制性失效 ——
    let proc = me.process.upgrade().expect("process dead");
    let real: Handle = unsafe { *addr_of_mut!(H_CHAN) };
    let fake: Handle = real ^ (1 << 48);
    println!(
        "[caps] real handle exists={} ; forged(gen-flipped) exists={}",
        proc.handles.exists(real),
        proc.handles.exists(fake)
    );
    // —— T6 验证：配额 charge/refund ——
    let ok = proc.charge(64);
    println!(
        "[quota] charge 64 pages -> {} ; remaining = {} pages",
        ok,
        proc.quota()
    );
    let refused = proc.charge(9999);
    println!("[quota] charge 9999 pages (over budget) -> {} (DoS closed)", refused);

    println!("[task] M4 primitive demo complete — shutdown");
    sbi::shutdown(false);
}

/// 线程 B：响应方（recv ping → send pong）
fn task_b() -> ! {
    let me = current();
    let chan = demo_chan();
    for i in 0..3 {
        let msg = chan.recv(&me).expect("B: channel dead");
        println!("[B] got ping #{} — sending pong", msg.data[1]);
        chan.send(Message::new(2, i, 0, 0), &me);
        println!("[B] sent pong #{}", i);
        yield_now();
    }
    // B 的使命完成：block 死（演示 Blocked 状态——由 A 负责 shutdown）
    loop {
        crate::task::scheduler::block_current();
    }
}

#[unsafe(no_mangle)]
pub fn rust_main() -> ! {
    println!("[starcore] M4 boot @ 0x80200000 (primitives milestone)");
    clear_bss();

    trap::init_phys();
    let stvec_trampoline = mm::init((unsafe { __alltraps as *const () as usize }));
    // 三项翻译验证（M3 复检，已内嵌于 mm::init 打印）
    trap::init_trampoline(stvec_trampoline);
    let sv: usize;
    unsafe { core::arch::asm!("csrr {}, stvec", out(reg) sv); }
    println!("[trap] after init_trampoline: stvec={:#x} (expect __alltraps_k identity)", sv);
    timer::init();
    println!("[timer] armed 100Hz");
    // —— M5b：irq 桥上线（PLIC S 态初始化 + SEIE）——订阅在 channel 建立后注册 ——
    irq::init_threshold();
    irq::set_priority(crate::config::UART_IRQ, 1);
    irq::enable(crate::config::UART_IRQ);
    irq::enable_seie();
    println!("[irq] PLIC armed (uart src {})", crate::config::UART_IRQ);

    // —— M5a：驱动出核——uartd 服务进程 + 客户端注入（T2 第③步首次点亮）——
    let kernel_satp = mm::kernel_space().page_table.token();
    let entry_pa = unsafe { __alltraps as *const () as usize };
    // ★槽 36 必须是【用户态】trap_handler（syscall/fault 分发 + trap_return 返回链）。
    //   误存 trap_handler_k 的实测后果：__alltraps 跳进去 a0 残值、rd(CX_SCAUSE)
    //   读 ctx_kstack+0x128 → load page fault（-d int: epc=0x8020069c tval=0x128）。
    let th = trap::trap_handler_addr();

    let chan = Channel::new();
    irq::subscribe(crate::config::UART_IRQ, chan.clone()); // irq 桥：源 10 → uartd req 通道
    // per-client ACK 通道（回执协议：uartd 处理完 → ACK → 客户端才可复用共享页——
    // 首跑无回执实锤单缓冲竞态：badptr 首行被次行覆写、uartd 读到重复内容）。
    // uartd 句柄表布局：idx0=req 通道，idx1..4=按 spawn 顺序的客户端 ACK 通道。
    let acks: [_; 4] = [Channel::new(), Channel::new(), Channel::new(), Channel::new()];
    println!("[spawn] M5a: uartd service + 4 clients (S1 preemptive, IPC console)");

    // 服务端：UART MMIO 页授权（无主映射 U|RW——驱动出核的第一张许可证）
    let inject_uartd = SpawnInject {
        device_pages: alloc::vec![(crate::config::UART_BASE, crate::config::UART_BASE)],
        shared_pages: alloc::vec::Vec::new(),
        handles: alloc::vec![
            (KernelObject::Channel(chan.clone()), 2, RIGHT_READ | RIGHT_WRITE),
            (KernelObject::Channel(acks[0].clone()), 2, RIGHT_WRITE),
            (KernelObject::Channel(acks[1].clone()), 2, RIGHT_WRITE),
            (KernelObject::Channel(acks[2].clone()), 2, RIGHT_WRITE),
            (KernelObject::Channel(acks[3].clone()), 2, RIGHT_WRITE),
        ],
    };
    let uartd = Process::spawn_user(UARTD_ELF, entry_pa, kernel_satp, th, 256, inject_uartd)
        .expect("spawn uartd failed");
    println!("[spawn] uartd → pid={} (uart MMIO granted)", uartd.pid);

    // 客户端：spawn 后、点火前补挂共享通信页（客户端 VA 固定，uartd 侧按 pid 槽）；
    // ACK 通道按 spawn 顺序配对（uartd 句柄 idx = pid-1 的依据）
    for (i, (elf, name, quota)) in [
        (HELLO_ELF, "hello", 256isize),
        (BADPTR_ELF, "badptr", 256isize),
        (WILDPAGE_ELF, "wildpage", 256isize),
        (DEADLOOP_ELF, "deadloop", 256isize),
    ].into_iter().enumerate() {
        let mut inject = client_inject(&chan);
        inject.handles.push((
            KernelObject::Channel(acks[i].clone()),
            2,
            RIGHT_READ,
        ));
        let p = Process::spawn_user(elf, entry_pa, kernel_satp, th, quota, inject)
            .unwrap_or_else(|| panic!("spawn {} failed", name));
        let ppn = alloc_shared_frame();
        p.map_shared_page(SHARED_COMM_VA, ppn, crate::mm::page_table::FLAG_R
            | crate::mm::page_table::FLAG_W | crate::mm::page_table::FLAG_U);
        uartd.map_shared_page(
            UARTD_COMM_BASE + p.pid * 4096,
            ppn,
            crate::mm::page_table::FLAG_R | crate::mm::page_table::FLAG_W | crate::mm::page_table::FLAG_U,
        );
        println!(
            "[spawn] {} → pid={} (comm page: app {:#x} ↔ uartd {:#x})",
            name, p.pid, SHARED_COMM_VA, UARTD_COMM_BASE + p.pid * 4096
        );
    }

    // T6 配额拒绝演示：同一 ELF、4 页配额——预期拒绝（DoS 在机制上不可能）
    let _rejected = Process::spawn_user(HELLO_ELF, entry_pa, kernel_satp, th, 4, SpawnInject::empty());
    println!("[quota] small-quota spawn demo done (see reject line above)");

    run_tasks();
}
