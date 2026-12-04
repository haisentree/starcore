//! Process 原语（T2/T3/T6 ADR）：资源容器 = AddressSpace + HandleTable + 配额 + Thread 列表。
//! M4a：AddressSpace 共享内核页表（用户态 AS 在 M4b 引入）；
//! 配额只记账（charge/refund），真实挂钩（分配即扣账）M5 强制。

use crate::caps::HandleTable;
use crate::mm::MemorySet;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::ptr::addr_of_mut;

pub struct Process {
    pub pid: usize,
    pub address_space: Option<MemorySet>, // T2：用户进程 Some（独立页表）；内核 host=None（全局 KERNEL_SPACE）
    pub handles: HandleTable,
    quota: UnsafeCell<isize>,         // T6：内存配额（页数）——M5 起真实扣账
    threads: core::cell::UnsafeCell<Vec<Weak<crate::task::thread::Thread>>>,
}

static mut PID_ALLOCATOR: usize = 1; // 0 保留给内核本体
pub const IDLE_PID: usize = 1;

impl Process {
    pub fn new_kernel_host() -> Arc<Self> {
        unsafe {
            let pid = PID_ALLOCATOR;
            PID_ALLOCATOR += 1;
            Arc::new(Self {
                pid,
                // M4a：全部进程共享内核 AS（用户态独立 AS 于 M4b）
                address_space: None, // host 进程：内核线程跑全局 KERNEL_SPACE
                handles: HandleTable::new(),
                quota: UnsafeCell::new(256), // 256 页配额（demo 起始值）
                threads: core::cell::UnsafeCell::new(Vec::new()),
            })
        }
    }

    /// T6 配额接口：申请 n 页配额（成功则扣减并返回 true；不足拒绝=M5 DoS 防御闭环）
    pub fn charge(&self, pages: isize) -> bool {
        let q = self.quota.get();
        unsafe {
            if *q >= pages {
                *q -= pages;
                true
            } else {
                false
            }
        }
    }

    pub fn refund(&self, pages: isize) {
        unsafe {
            *self.quota.get() += pages;
        }
    }

    pub fn quota(&self) -> isize {
        unsafe { *self.quota.get() }
    }

    /// 注册线程（&self：内部 UnsafeCell）
    pub fn add_thread(&self, weak: Weak<crate::task::thread::Thread>) {
        unsafe {
            (*self.threads.get()).push(weak);
        }
    }

    pub fn thread_count(&self) -> usize {
        unsafe { (*self.threads.get()).len() }
    }

    pub fn all_threads_exited(&self) -> bool {
        unsafe {
            (*self.threads.get()).iter().all(|w| {
                w.upgrade()
                    .map(|t| t.inner().status == crate::task::thread::ThreadStatus::Exited)
                    .unwrap_or(true)
            })
        }
    }

    /// ★spawn ABI（M4b，fork 篇四步的内核版）：
    /// ① 建壳：新 Process + 用户 AddressSpace（ELF 装载，U 位谎言地址）
    /// ② 主线程：内核栈 + TrapContext 页初始化（预存 kernel_satp/kernel_sp/trap_handler）
    /// ③ 能力注入：M4b 简化——无句柄注入（channel 注入 M5 驱动出核时）
    /// ④ 点火：主线程入就绪队列，TaskContext.ra=trap_return → __restore → sret 进用户
    pub fn spawn_user(
        elf_data: &[u8],
        trap_entry_pa: usize,
        kernel_satp: usize,
        trap_handler: usize,
    ) -> Option<Arc<Self>> {
        use crate::task::scheduler;
        use crate::task::thread::Thread;
        use crate::mm::memory_set::{TRAP_CONTEXT_VA, USER_STACK_TOP};

        let (as_obj, entry, cx_pa) = MemorySet::new_user(elf_data, trap_entry_pa)?;
        let pid = unsafe {
            let p = addr_of_mut!(PID_ALLOCATOR);
            let v = *p;
            *p += 1;
            v
        };
        let proc = Arc::new(Self {
            pid,
            address_space: Some(as_obj),
            handles: HandleTable::new(),
            quota: core::cell::UnsafeCell::new(256),
            threads: core::cell::UnsafeCell::new(Vec::new()),
        });

        // 主线程：内核栈（堆分配，内核 AS 视角）+ TrapContext 初始化
        let t = Thread::new(0, &proc, crate::mm::memory_set::KERNEL_STACK_SIZE);
        let kstack_top = t.stack_top();
        let wr = |off: usize, v: usize| unsafe { ((cx_pa + off) as *mut usize).write_volatile(v) };
        wr(34 * 8, kernel_satp);            // kernel_satp：trap 时切内核页表
        wr(35 * 8, kstack_top);             // kernel_sp：内核栈顶
        wr(36 * 8, trap_handler);           // trap_handler：内核处理函数（绝对地址）
        wr(33 * 8, entry);                  // sepc = 用户入口
        wr(32 * 8, 0x20);                   // sstatus：SPIE=1，SPP=0（用户），SIE=0
        wr(2 * 8, USER_STACK_TOP);          // x2 = 用户栈顶
        // x0=0（帧分配即清零）、x10=0（argc=0，M4b 简化）
        t.inner().trap_cx_pa = cx_pa;
        t.inner().user_satp = proc.address_space.as_ref().unwrap().page_table.token();
        // 首次调度落点：__restore_user（s0/s1 参数协议）→ 切用户页表 → sret 进用户
        let user_satp = proc.address_space.as_ref().unwrap().page_table.token();
        t.inner().cx = crate::task::thread::TaskContext::goto_restore_user(
            cx_pa,
            user_satp,
            kstack_top,
        );
        {
            let inner = t.inner();
            crate::println!(
                "[spawn dbg] pid={} cx.ra={:#x} cx.sp={:#x} trap_cx_pa={:#x} user_satp={:#x}",
                proc.pid, inner.cx.ra, inner.cx.sp, inner.trap_cx_pa, inner.user_satp
            );
        }
        scheduler::spawn_ready(&t);
        proc.add_thread(Arc::downgrade(&t));
        register_process(proc.clone()); // 注册表：idle 的"全退关机"判定依赖
        Some(proc)
    }
}

/// 进程注册表（pid → Process；M4a 单进程足够，结构先行）
pub static mut PROCESS_TABLE: Option<Vec<Arc<Process>>> = None;

pub fn register_process(p: Arc<Process>) {
    unsafe {
        let table = (*addr_of_mut!(PROCESS_TABLE)).get_or_insert_with(Vec::new);
        table.push(p);
    }
}

/// 全部已注册进程的所有线程均已退出？（idle 判"干净关机"用；空表=尚未 spawn=false）
pub fn all_user_processes_exited() -> bool {
    unsafe {
        match &*addr_of_mut!(PROCESS_TABLE) {
            Some(table) if !table.is_empty() => table.iter().all(|p| p.all_threads_exited()),
            _ => false,
        }
    }
}
