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
    pub address_space: MemorySet,     // T2：AddressSpace 与 Thread 分离的本体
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
                address_space: take_kernel_space(),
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
}

/// M3 的内核 AS 移交（全局单例 → 首个 Process 持有）
fn take_kernel_space() -> MemorySet {
    use crate::mm;
    unsafe {
        let space = (*addr_of_mut!(mm::KERNEL_SPACE)).take().expect("kernel space not init");
        space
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
