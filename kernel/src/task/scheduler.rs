//! 调度器（M4）：就绪队列 FIFO + block/wakeup——rCore ch5 三分离的星核简化版。
//! idle 循环（Processor 角色）+ 队列（Manager 角色）+ 当前指针合一（单核单 CPU，
//! 分离的完整形态在多核里程碑恢复——T1 渐进原则）。
//!
//! 抢占式调度不在 M2~M4（时钟中断只计数不切换，ch9 "do not schedule now" 同款）；
//! 协作 + rendezvous 阻塞语义已能完整演示 IPC。
//!
//! ★借用纪律（ch9 铁律的 starcore 版）：**切换走之前必须释放所有 RefMut**——
//! 被切走的线程若还攥着自身 inner 的借用，其他路径的 wakeup(t).inner() 会
//! RefCell borrow panic。一切切换前：先取 cx 裸指针（借用即释），再 __switch。

use crate::task::process::Process;
use crate::task::thread::{TaskContext, Thread, ThreadStatus};
use alloc::collections::VecDeque;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::arch::{asm, global_asm};
use core::ptr::addr_of_mut;

global_asm!(include_str!("switch.S"));

unsafe extern "C" {
    fn __switch(current: *mut TaskContext, next: *const TaskContext);
}

static mut READY_QUEUE: Option<VecDeque<Arc<Thread>>> = None;
static mut CURRENT: Option<Arc<Thread>> = None;
static mut IDLE_CX: TaskContext = TaskContext::empty();

fn ready_queue() -> &'static mut VecDeque<Arc<Thread>> {
    unsafe {
        (*addr_of_mut!(READY_QUEUE)).get_or_insert_with(VecDeque::new)
    }
}

pub fn current() -> Arc<Thread> {
    unsafe { (*addr_of_mut!(CURRENT)).clone().expect("no current thread") }
}

/// 已构造线程直接入就绪队列（spawn_user 路径用）
pub fn spawn_ready(t: &Arc<Thread>) {
    ready_queue().push_back(t.clone());
}

/// 建线程并挂入就绪队列
pub fn spawn_thread(entry: usize, proc: &Arc<Process>) -> Arc<Thread> {
    let t = Thread::new(proc.thread_count(), proc, 32 * 1024);
    t.arm_entry(entry);
    t.inner().status = ThreadStatus::Ready;
    proc.add_thread(Arc::downgrade(&t));
    ready_queue().push_back(t.clone());
    t
}

/// idle 循环：就绪队列取线程上 CPU；空则"全系统睡眠"可观测状态（ch9 经验）
pub fn run_tasks() -> ! {
    loop {
        let next = ready_queue().pop_front();
        match next {
            Some(t) => {
                if !cfg!(test) {
                    let mut inner = t.inner();
                    println!(
                        "[sched] dispatch tid={} cx.ra={:#x} cx.sp={:#x} stvec_before={:#x} (alltraps_k={:#x})",
                        inner.tid, inner.cx.ra, inner.cx.sp, {
                            let v: usize;
                            unsafe { asm!("csrr {}, stvec", out(reg) v); }
                            v
                        },
                        (unsafe { crate::trap::__alltraps_k_addr() })
                    );
                }
                t.inner().status = ThreadStatus::Running;
                unsafe {
                    *addr_of_mut!(CURRENT) = Some(t.clone());
                }
                // 借用即释：RefMut 在块末 drop，裸指针出块续用（数据在 UnsafeCell 里存续）
                let cx_ptr: *mut TaskContext = {
                    let mut inner = t.inner();
                    &mut inner.cx as *mut TaskContext
                };
                unsafe {
                    __switch(addr_of_mut!(IDLE_CX), cx_ptr);
                }
                // 被 yield/block 切回——继续取下一个
            }
            None => {
                // M4b 收官：就绪队列空且注册表内全部线程 Exited → 干净关机（EXIT=0）。
                // （未 spawn 或仍有存活线程时保持可观测的 idle 心跳。）
                if crate::task::process::all_user_processes_exited() {
                    // ★时钟中断可观测窗口：闹钟 10ms 一挂，但三应用 <10ms 就跑完，
                    //   首只闹钟响前系统已关机（-d int 实测 S-timer=0 次）。关机前
                    //   忙等 1.1s，内核态时钟中断走 __alltraps_k 路径服务 ≥1 次
                    //   （[timer] 1s elapsed 打印为活证据，回归 M2/M3 的中断链路）。
                    println!("[idle] all user processes exited — grace window for timer interrupts");
                    crate::timer::busy_ms(1100);
                    println!("[idle] all user processes exited — shutdown");
                    crate::sbi::shutdown(false);
                }
                println!("[idle] no tasks ready — all sleeping");
                for _ in 0..500_000 {
                    core::hint::spin_loop();
                }
            }
        }
    }
}

/// 主动让出：当前线程回就绪队列尾，idle 接管
pub fn yield_now() {
    let t = current();
    t.inner().status = ThreadStatus::Ready;
    ready_queue().push_back(t.clone());
    schedule();
}

/// 阻塞：当前线程状态置 Blocked 且**不入就绪队列**
/// （持有权已移交调用方的等待队列——M2 纪律：block 前先入队）
pub fn block_current() {
    let t = current();
    t.inner().status = ThreadStatus::Blocked;
    schedule();
}

/// 唤醒：Blocked → Ready → 就绪队列尾（事件方调用：channel send/recv 等）
pub fn wakeup(t: Arc<Thread>) {
    if t.inner().status == ThreadStatus::Blocked {
        t.inner().status = ThreadStatus::Ready;
        ready_queue().push_back(t);
    }
}

/// 当前线程 ↔ idle 切换。借用纪律：cx 裸指针在借用释放后使用。
pub fn schedule() {
    let cx_ptr: *mut TaskContext = {
        let t = current();
        let mut inner = t.inner();
        &mut inner.cx as *mut TaskContext
    };
    // ★SIE 再武装（M4b 实测补丁）：用户 trap 入口硬件清 sstatus.SIE（SPIE←SIE），
    //   而 exit/kill 路径从 handler 经 schedule()→__switch 交还调度器【不经 sret】
    //   → 内核态 SIE=1 的 boot 约定断链，idle 时钟中断全哑（实测：宽限窗口内
    //   S-timer=0 次、[timer] 无打印）。交出 CPU 前恢复 boot 约定（SIE=bit1）。
    //   中断若在 __switch 中途到来：__alltraps_k/__restore_k 全量保存恢复寄存器，
    //   单核 UP 下安全（rCore 同款论证）。
    unsafe { core::arch::asm!("csrs sstatus, {}", in(reg) 2usize); }
    unsafe {
        __switch(cx_ptr, addr_of_mut!(IDLE_CX));
    }
}
