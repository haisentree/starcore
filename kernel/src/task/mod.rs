//! task 原语组（M4，T2 ADR）：Process（资源容器）/ Thread（执行流）/ 调度器。
//! T1 渐进纪律：M4 在单 crate 内定型结构，crate 物理拆分待边界稳定（M4b 后）。

pub mod process;
pub mod scheduler;
pub mod thread;

pub use scheduler::{block_current, run_tasks, spawn_thread, wakeup, yield_now};
pub mod syscall_shim {}
pub use thread::{TaskContext, ThreadStatus};
