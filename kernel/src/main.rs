#![no_std]
#![no_main]

extern crate alloc;

#[macro_use]
mod console;
mod caps;
mod config;
mod heap;
mod ipc;
mod lang_items;
mod mm;
mod sbi;
mod sync;
mod task;
mod timer;
mod trap;
mod uart;

use alloc::sync::Arc;
use core::arch::global_asm;
use core::ptr::addr_of_mut;

global_asm!(include_str!("entry.asm"));

use caps::{Handle, KernelObject, RIGHT_READ, RIGHT_WRITE};
use ipc::{Channel, Message};
use task::process::Process;
use task::scheduler::{current, run_tasks, spawn_thread, yield_now};

unsafe extern "C" {
    fn sbss();
    fn ebss();
    fn __alltraps();
}

/// 清零 .bss（欠账④纪律：加载器不清 bss，不能假设 RAM 全零）
fn clear_bss() {
    unsafe {
        let sb = sbss as usize as *mut u8;
        let size = ebss as usize - sbss as usize;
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
    let stvec_trampoline = mm::init(__alltraps as usize);
    // 三项翻译验证（M3 复检，已内嵌于 mm::init 打印）
    trap::init_trampoline(stvec_trampoline);
    println!("[trap] stvec -> TRAMPOLINE (paging path)");
    timer::init();
    println!("[timer] armed 100Hz");

    // —— M4 三原语落地 ——
    let root = Process::new_kernel_host();
    println!("[caps] host process pid={} created (owns kernel AddressSpace)", root.pid);
    {
        let chan = Channel::new();
        let h = root
            .handles
            .add(KernelObject::Channel(chan.clone()), 2, RIGHT_READ | RIGHT_WRITE);
        unsafe {
            *addr_of_mut!(DEMO_CHANNEL) = Some(chan);
            *addr_of_mut!(H_CHAN) = h;
            (*addr_of_mut!(ROOT_PROC)) = Some(root.clone());
        }
        println!(
            "[caps] channel registered: handle={:#x} (gen={} idx={}) rights=R|W",
            h,
            h >> 48,
            h & 0xFFFF
        );
    }
    task::scheduler::spawn_thread(task_a as *const () as usize, &root);
    task::scheduler::spawn_thread(task_b as *const () as usize, &root);
    println!("[task] A/B spawned, entering scheduler");

    run_tasks();
}
