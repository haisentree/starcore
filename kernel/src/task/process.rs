//! Process 原语（T2/T3/T6 ADR）：资源容器 = AddressSpace + HandleTable + 配额 + Thread 列表。
//! M4a：AddressSpace 共享内核页表（用户态 AS 在 M4b 引入）；
//! 配额只记账（charge/refund），真实挂钩（分配即扣账）M5 强制。

use crate::caps::HandleTable;
use crate::caps::KernelObject;
use crate::caps::{RIGHT_READ, RIGHT_WRITE};
use crate::ipc::Channel;
use crate::mm::MemorySet;
use alloc::sync::{Arc, Weak};
use alloc::vec::{self, Vec};
use core::cell::UnsafeCell;
use core::ptr::addr_of_mut;

// —— M5b 闭环协议常量（与 userapp/src/lib.rs 镜像；crate 拆分后归 userlib）——
pub const SHARED_COMM_VA: usize = 0x0200_0000; // 客户端侧通信页 VA
pub const UARTD_COMM_BASE: usize = 0x0300_0000; // uartd 侧：BASE + 客户端 pid * 4096
pub const SHELL_PID: usize = 2; // 闭环形态：uartd=1、shell=2，应用由 shell 按需 spawn

static mut UARTD_PROC: Option<Arc<Process>> = None;
static mut REQ_CHAN: Option<Arc<Channel>> = None;
/// (pid → ack 通道)：shell 的 ack = 子进程 exit 通知的投递目的地（最小收尸：
/// 不做 waitpid/僵尸态——通知直达，shell 同步等待语义自己实现）
static mut ACK_TABLE: Option<Vec<(usize, Arc<Channel>)>> = None;

pub fn set_uartd(p: Arc<Process>) {
    unsafe { *addr_of_mut!(UARTD_PROC) = Some(p); }
}
pub fn set_req_chan(c: Arc<Channel>) {
    unsafe { *addr_of_mut!(REQ_CHAN) = Some(c); }
}

/// M5b 闭环：按 ELF spawn 一个 uartd 客户端——comm 页 + req/ack 句柄注入 +
/// uartd 侧 ack 句柄动态补挂（uartd 协议：ack 句柄 idx = pid-1）。
/// 开机编排（shell）与 sys_spawn（应用）共用此路径——进程创建从"内核硬编码
/// 列表"变成"单一服务面函数"，这是闭环的第一块基石。
pub fn spawn_client(
    kernel_satp: usize,
    trap_entry_pa: usize,
    trap_handler: usize,
    elf: &'static [u8],
    pre_ack: Option<Arc<Channel>>,
) -> Option<usize> {
    let (req, uartd) = unsafe {
        match (&*addr_of_mut!(REQ_CHAN), &*addr_of_mut!(UARTD_PROC)) {
            (Some(r), Some(u)) => (r.clone(), u.clone()),
            _ => return None, // uartd 未就绪（点火前不可 spawn 客户端）
        }
    };
    // ★ack 通道身份纪律（M5b 首跑实锤）：uartd 句柄表 idx1 的 ack 与客户端 recv 的
    //   ack 必须是【同一个 Arc】——main.rs 自建一份 + spawn_client 再建一份 = 两个
    //   不同通道，uartd 的回执投进无人 recv 的死通道（指针身份 trace 裁决：
    //   0x802510f8 ≠ 0x80259a88）。shell 的 ack 在 uartd 点火前预建并经 pre_ack 传入。
    let pre = pre_ack.is_some();
    let ack = pre_ack.unwrap_or_else(|| Channel::new());
    let inject = SpawnInject {
        device_pages: Vec::new(),
        shared_pages: Vec::new(),
        handles: alloc::vec![
            (KernelObject::Channel(req), 2, RIGHT_READ | RIGHT_WRITE),
            (KernelObject::Channel(ack.clone()), 2, RIGHT_READ),
        ],
    };
    let p = Process::spawn_user(elf, trap_entry_pa, kernel_satp, trap_handler, 256, inject)?;
    let ppn = alloc_shared_frame();
    p.map_shared_page(SHARED_COMM_VA, ppn, crate::mm::page_table::FLAG_R
        | crate::mm::page_table::FLAG_W | crate::mm::page_table::FLAG_U);
    uartd.map_shared_page(
        UARTD_COMM_BASE + p.pid * 4096,
        ppn,
        crate::mm::page_table::FLAG_R | crate::mm::page_table::FLAG_W | crate::mm::page_table::FLAG_U,
    );
    // uartd 句柄表动态补挂：ack 通道 idx = pid-1（uartd 协议常量 hack(pid) 依赖此布局；
    // uartd 此刻 Blocked/未运行，单核无并发借用——SIE=0 论证同 M5a）。
    // pre_ack=Some（shell）时该通道已在 uartd 点火注入（idx1），跳过避免重复槽位。
    if !pre {
        uartd.handles.add(KernelObject::Channel(ack.clone()), 2, RIGHT_WRITE);
    }
    unsafe {
        (*addr_of_mut!(ACK_TABLE)).get_or_insert_with(Vec::new).push((p.pid, ack));
    }
    Some(p.pid)
}

/// 最小收尸：子进程退出通知直达 shell 的 ack 通道（try_send 永不阻塞；
/// shell 不收则缓冲 cap 16，满则丢+无计数——诚实债单）。shell 自身退出不通知。
pub fn notify_exit(pid: usize, code: isize) {
    if pid == SHELL_PID {
        return;
    }
    unsafe {
        let table = (*addr_of_mut!(ACK_TABLE)).as_ref();
        if let Some(table) = table {
            for (p, ack) in table {
                if *p == SHELL_PID {
                    ack.try_send(crate::ipc::Message::new(6, pid, code as usize, 0));
                    return;
                }
            }
        }
    }
}

/// ★能力注入包（T2 spawn 第③步，M5a 点火）：句柄 + 设备页 + 共享页。
/// 映射在点火前完成（单核安全）；句柄在句柄表发放（rights 随包）。
pub struct SpawnInject {
    /// 无主设备页 (va, pa)——MMIO 直授权（绝不入 frames：设备页不属于本 AS）
    pub device_pages: Vec<(usize, usize)>,
    /// 有主共享页 (va, ppn)——帧由内核全局 SHARED_FRAMES 持有
    pub shared_pages: Vec<(usize, crate::mm::PhysPageNum)>,
    /// 句柄注入 (对象, tag, rights)
    pub handles: Vec<(KernelObject, u8, u32)>,
}

impl SpawnInject {
    pub fn empty() -> Self {
        Self { device_pages: Vec::new(), shared_pages: Vec::new(), handles: Vec::new() }
    }
}

/// 共享通信帧登记（生命周期=系统全局——VMO 引用计数共享是 M5b 债）。
/// 若挂进某个 Process 的 frames，进程退出即归还 → 对端映射变悬空（UAF），
/// 服务端比客户端活得久不是可依赖的不变量，故上收内核。
static mut SHARED_FRAMES: Option<Vec<crate::mm::FrameTracker>> = None;

fn park_shared_frame(f: crate::mm::FrameTracker) -> crate::mm::PhysPageNum {
    let ppn = f.ppn();
    unsafe {
        (*addr_of_mut!(SHARED_FRAMES)).get_or_insert_with(Vec::new).push(f);
    }
    ppn
}

/// M5a 编排入口（main.rs 用）：分配一帧、全局托管、返回页号——
/// 客户端与 uartd 两侧各自 map_shared_page 同一 ppn。
pub fn alloc_shared_frame() -> crate::mm::PhysPageNum {
    let frame = crate::mm::frame_alloc().expect("shared comm frame alloc failed");
    park_shared_frame(frame)
}

pub struct Process {
    pub pid: usize,
    // T2：用户进程 Some（独立页表）；内核 host=None（全局 KERNEL_SPACE）。
    // M5a：UnsafeCell 内部化——spawn 后、点火前补挂共享页（&self 方法，单核纪律）
    pub address_space: UnsafeCell<Option<MemorySet>>,
    pub handles: HandleTable,
    quota: UnsafeCell<isize>,         // T6：内存配额（页数）——M5a 起真实扣账
    threads: core::cell::UnsafeCell<Vec<Weak<crate::task::thread::Thread>>>,
}

static mut PID_ALLOCATOR: usize = 1; // 0 保留给内核本体
pub const IDLE_PID: usize = 1;

impl Process {
    pub fn new_kernel_host() -> Arc<Self> {
        unsafe {
            // ★pid=0（"0 保留给内核本体"落地）——M5b 实测：宿主若走分配器会抢走
            //   pid=1，把 uartd/shell 的协议常量（hack(pid)=idx(pid-1)、SHELL_PID=2）
            //   整体挤错位 → uartd ACK miss + 行投递 store fault（stval=0x3002000）。
            //   宿主无用户态语义，不该占用户 pid。
            let pid = 0;
            Arc::new(Self {
                pid,
                // M4a：全部进程共享内核 AS（用户态独立 AS 于 M4b）
                address_space: UnsafeCell::new(None), // host 进程：内核线程跑全局 KERNEL_SPACE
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

    /// ★spawn ABI（M4b，fork 篇四步的内核版；M5a 第③步首次点亮）：
    /// ① 建壳：新 Process + 用户 AddressSpace（ELF 装载，U 位谎言地址）
    /// ② 主线程：内核栈 + TrapContext 页初始化（预存 kernel_satp/kernel_sp/trap_handler）
    /// ③ 能力注入：句柄表发放（channel 句柄）+ 无主设备页映射 + 共享页映射
    /// ④ 点火：主线程入就绪队列，TaskContext.ra=__restore_user → sret 进用户
    ///
    /// T6 强制执行：AS 全部帧 spawn 期一次性 charge，不足拒绝（返回 None，
    /// FrameTracker RAII 整体回收——DoS 在机制上不可能）。批量记账（复审条款）。
    pub fn spawn_user(
        elf_data: &[u8],
        trap_entry_pa: usize,
        kernel_satp: usize,
        trap_handler: usize,
        quota_pages: isize,
        inject: SpawnInject,
    ) -> Option<Arc<Self>> {
        use crate::task::scheduler;
        use crate::task::thread::Thread;
        use crate::mm::memory_set::{TRAP_CONTEXT_VA, USER_STACK_TOP};

        let (mut as_obj, entry, cx_pa) = MemorySet::new_user(elf_data, trap_entry_pa)?;

        // —— ③ 能力注入：映射先行（都在点火前，单核安全）——
        for (va, pa) in &inject.device_pages {
            as_obj.map_unowned(*va, *pa, crate::mm::page_table::FLAG_R
                | crate::mm::page_table::FLAG_W | crate::mm::page_table::FLAG_U);
        }
        for (va, ppn) in &inject.shared_pages {
            as_obj.map_shared(*va, *ppn, crate::mm::page_table::FLAG_R
                | crate::mm::page_table::FLAG_W | crate::mm::page_table::FLAG_U);
        }

        // —— T6 配额：AS 帧批量 charge（ELF+栈+cx 页；共享页/设备页不占本 AS 帧）——
        let pages_needed = as_obj.frames.len() as isize;
        if pages_needed > quota_pages {
            crate::println!(
                "[quota] spawn rejected: needs {} pages > quota {} (DoS closed)",
                pages_needed,
                quota_pages
            );
            return None; // as_obj Drop → FrameTracker RAII 整体归还
        }

        let pid = unsafe {
            let p = addr_of_mut!(PID_ALLOCATOR);
            let v = *p;
            *p += 1;
            v
        };
        let proc = Arc::new(Self {
            pid,
            address_space: UnsafeCell::new(Some(as_obj)),
            handles: HandleTable::new(),
            quota: UnsafeCell::new(quota_pages - pages_needed), // 扣账后余量
            threads: UnsafeCell::new(Vec::new()),
        });

        // 句柄注入（全工程首次点亮 Channel→句柄表 链路——T2 第③步）
        for (obj, tag, rights) in &inject.handles {
            proc.handles.add(obj.clone(), *tag, *rights);
        }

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
        let user_satp = proc.aspace().page_table.token();
        t.inner().user_satp = user_satp;
        // 首次调度落点：__restore_user（s0/s1 参数协议）→ 切用户页表 → sret 进用户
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

    /// AS 访问（UnsafeCell 内部化，&self——单核协作纪律）
    fn aspace(&self) -> &MemorySet {
        unsafe { (*self.address_space.get()).as_ref().expect("kernel host has no AS") }
    }

    /// 点火前补挂共享页（uartd 侧按客户端 pid 逐个追加映射——M5a 编排由 main.rs 完成；
    /// VMO 式引用计数共享是 M5b 债，当前共享帧生命周期=内核全局 SHARED_FRAMES）
    pub fn map_shared_page(&self, va: usize, ppn: crate::mm::PhysPageNum, flags: u8) {
        unsafe {
            (*self.address_space.get())
                .as_mut()
                .expect("kernel host has no AS")
                .map_shared(va, ppn, flags);
        }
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
            // ★内核 host 进程（无 AS，如 bridge 线程宿主）不计入——其线程永不退出
            Some(table) if !table.is_empty() => table
                .iter()
                .filter(|p| unsafe { (*p.address_space.get()).is_some() })
                .all(|p| p.all_threads_exited()),
            _ => false,
        }
    }
}
