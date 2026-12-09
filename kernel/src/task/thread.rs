//! Thread 原语（T2 ADR）：执行流 + 所属 Process。状态机 Ready/Running/Blocked。

use crate::sync::UPSafeCell;
use crate::task::process::Process;
use alloc::sync::{Arc, Weak};
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefMut;

#[derive(Copy, Clone, PartialEq, Debug)]
pub enum ThreadStatus {
    Ready,
    Running,
    Blocked,
    Exited,
}

/// TaskContext：__switch 的 callee-saved 集（ch3 同款 14 字段）
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TaskContext {
    pub ra: usize,
    pub sp: usize,
    pub s: [usize; 12],
}

impl TaskContext {
    pub const fn empty() -> Self {
        Self { ra: 0, sp: 0, s: [0; 12] }
    }

    /// 首次被调度：__switch 的 ret 直接落入 entry
    pub fn goto_entry(entry: usize, kstack_top: usize) -> Self {
        Self { ra: entry, sp: kstack_top, s: [0; 12] }
    }

    /// 用户线程首次调度：经 __restore_user（s0=cx 恒等 VA, s1=用户 satp）切进用户态
    pub fn goto_restore_user(cx_va: usize, user_satp: usize, kstack_top: usize) -> Self {
        let mut s = [0usize; 12];
        s[0] = cx_va;
        s[1] = user_satp;
        Self {
            ra: crate::trap::__restore_user_addr(),
            sp: kstack_top,
            s,
        }
    }
}

pub struct ThreadInner {
    pub cx: TaskContext,
    pub status: ThreadStatus,
    pub tid: usize,
    pub trap_cx_pa: usize,  // 用户线程：TrapContext 物理页基址（内核态直访）；内核线程 0
    pub user_satp: usize,   // 用户线程：所属 AS 的 satp（__restore 切换用）；内核线程 0
    // —— T7 一期字段（字段在场、逻辑不在——空槽位纪律，同 T6 账本）——
    // priority/budget/period：S2 优先级激活（M5b）与 CBS 预算（S3/远期）的槽位，
    // 当前调度轨只有 S1 时间片轮转（FIFO+RR），三者被忽略。
    // sys_thread_create ABI（entry, arg, policy, priority, budget, period）本工程
    // 无此 syscall——进程创建走 spawn ABI；签名定型记录于 T7/T8，落地随服务化需要。
    #[allow(dead_code)] // T7 一期空槽位（见上注释）：S2 优先级/CBS 预算激活（M5c）时接通
    pub priority: u8,
    #[allow(dead_code)] // 同上
    pub budget: usize,
    #[allow(dead_code)] // 同上
    pub period: usize,
    pub quantum: usize,     // S1 抢占：连续运行 tick 计数（dispatch 清零、计满即切）
}

pub struct Thread {
    pub inner: UPSafeCell<ThreadInner>,
    pub stack: Vec<u8>,            // 内核栈（Thread 拥有；栈顶 = 基址+长度）
    pub process: Weak<Process>,    // 所属资源容器（不持有——进程死则线程亡）
}

impl Thread {
    pub fn new(tid: usize, process: &Arc<Process>, stack_size: usize) -> Arc<Self> {
        let stack = vec![0u8; stack_size];
        Arc::new(Self {
            inner: unsafe {
                UPSafeCell::new(ThreadInner {
                    cx: TaskContext::empty(),
                    status: ThreadStatus::Ready,
                    tid,
                    trap_cx_pa: 0,
                    user_satp: 0,
                    priority: 0,
                    budget: 0,
                    period: 0,
                    quantum: 0,
                })
            },
            stack,
            process: Arc::downgrade(process),
        })
    }

    pub fn inner(&self) -> RefMut<'_, ThreadInner> {
        self.inner.exclusive_access()
    }

    pub fn stack_top(&self) -> usize {
        self.stack.as_ptr() as usize + self.stack.len()
    }

    pub fn arm_entry(&self, entry: usize) {
        let top = self.stack_top();
        self.inner().cx = TaskContext::goto_entry(entry, top);
    }
}
