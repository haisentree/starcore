#![no_std]
#![no_main]

extern crate alloc;

#[macro_use]
mod console;
mod caps;
mod config;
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

use core::arch::global_asm;

global_asm!(include_str!("boot/entry.asm"));

// 开机服务 ELF（应用 ELF 表在 syscall.rs——闭环后应用由 shell 按需 spawn）
static UARTD_ELF: &[u8] = include_bytes!("../../userapp/target/riscv64gc-unknown-none-elf/release/uartd");
static SHELL_ELF: &[u8] = include_bytes!("../../userapp/target/riscv64gc-unknown-none-elf/release/shell");

use caps::{KernelObject, RIGHT_READ, RIGHT_WRITE};
use ipc::Channel;
use task::process::{set_req_chan, set_uartd, spawn_client, Process, SpawnInject};
use task::scheduler::run_tasks;

unsafe extern "C" {
    fn sbss();
    fn ebss();
    fn __alltraps();
}

/// 清零 .bss（欠账④纪律：加载器不清 bss，不能假设 RAM 全零）
fn clear_bss() {
    unsafe {
        let sb = (sbss as *const () as usize) as *mut u8;
        let size = (ebss as *const () as usize) - (sbss as *const () as usize);
        sb.write_bytes(0, size);
    }
}

#[unsafe(no_mangle)]
pub fn rust_main() -> ! {
    println!("[starcore] M4 boot @ 0x80200000 (primitives milestone)");
    clear_bss();

    trap::init_phys();
    let stvec_trampoline = mm::init(__alltraps as *const () as usize);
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

    // —— M5b 最小闭环：内核只生两个进程，其余皆 shell 按需 spawn ——
    // （"内核只生 init"的正统形态要句柄随行传递（T5 欠账）——本形态是它的前置简化）
    let kernel_satp = mm::kernel_space().page_table.token();
    let entry_pa = trap::trap_entry_addr();
    let th = trap::trap_handler_addr();

    let chan = Channel::new();
    irq::subscribe(crate::config::UART_IRQ, chan.clone()); // irq 桥：源 10 → uartd req 通道
    set_req_chan(chan.clone());
    // ★桥线程（线程化中断处理）：信箱满时的延后重投者——中断上下文只做
    //   "挂 pending + 唤醒"，重试在可调度上下文完成（trap 风暴饿死消费者的教训）
    let root = Process::new_kernel_host();
    crate::task::process::register_process(root.clone());
    let irqd = crate::task::scheduler::spawn_thread(irq::bridge_thread as *const () as usize, &root);
    irq::set_irqd(irqd);

    // uartd（pid=1）：UART MMIO 授权 + req 通道 + shell 的 ack 通道（idx1——
    // uartd 协议 hack(pid)=idx pid-1，shell pid=2）
    let ack_shell = Channel::new();
    let inject_uartd = SpawnInject {
        device_pages: alloc::vec![(crate::config::UART_BASE, crate::config::UART_BASE)],
        shared_pages: alloc::vec::Vec::new(),
        handles: alloc::vec![
            (KernelObject::Channel(chan.clone()), 2, RIGHT_READ | RIGHT_WRITE),
            (KernelObject::Channel(ack_shell.clone()), 2, RIGHT_READ | RIGHT_WRITE),
        ],
    };
    let uartd = Process::spawn_user(UARTD_ELF, entry_pa, kernel_satp, th, 256, inject_uartd)
        .expect("spawn uartd failed");
    set_uartd(uartd.clone());
    println!("[spawn] uartd → pid={} (uart MMIO granted)", uartd.pid);

    // shell（pid=2）：普通 uartd 客户端——spawn 路径与 sys_spawn 完全同一条
    let shell_pid =
        spawn_client(kernel_satp, entry_pa, th, SHELL_ELF, Some(ack_shell.clone()))
            .expect("spawn shell failed");
    println!("[spawn] shell → pid={} (minimal closed loop: apps via commands)", shell_pid);
    println!("[boot] minimal system closed loop — type a command at the prompt");

    run_tasks();
}
