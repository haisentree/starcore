//! irq 桥（M5b，T9 ADR）：内核中断处理的全部职责 = 查表 + 发消息。
//! 《驱动的分歧》铁律：内核不认识设备，只认识"源号 → 订阅者 channel"一张表；
//! 不做任何业务解析（读 FIFO/状态寄存器都是订阅驱动自己的事）。
//!
//! 投递纪律（中断上下文永不阻塞）：
//!   `forward` 用 Channel::try_send 非阻塞投递，随后【永远 complete】。
//!   ★M5b 实测翻案：曾设计"投递失败不 complete 留 pending 重试"——QEMU PLIC
//!   把未 complete 的 claim 钉死在 in-service（pending=1 SEIP=0 铁证），电平
//!   重试永不发生，反而锁死源。重试由【线电平】保证：投递失败时 UART FIFO
//!   非空 → 线仍高 → complete 后立即重新断言重试，直到订阅者腾位（收敛性：
//!   信箱满 ⟺ 订阅者忙于消费，S1 抢占保证其拿到 CPU）。
//!
//! 借用安全：本模块所有 channel inner 的借用都发生在 trap 上下文（SIE=0，
//! 不可再被打断）——M5a 借用跨打印竞态的同款论证。

use crate::config::{PLIC_BASE, PLIC_S_CTX};
use crate::ipc::Channel;
use crate::sync::UPSafeCell;
use crate::task::scheduler::wakeup;
use crate::task::thread::Thread;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ptr::addr_of_mut;

/// 待重投源号（0=无）：bridge_thread 的重试槽（M5b 单源；多源丢覆写=债）
static mut PENDING_SRC: usize = 0;
static mut IRQD: Option<Arc<Thread>> = None;

pub fn set_irqd(t: Arc<Thread>) {
    unsafe { *addr_of_mut!(IRQD) = Some(t); }
}

/// 源号 → 订阅者 channel 的桥表（M5b 单条；多条订阅者/分发策略是后续债）
struct SubscriberTable {
    inner: UPSafeCell<Vec<(usize, Arc<Channel>)>>,
}

static mut BRIDGE: Option<SubscriberTable> = None;

/// 注册订阅：src → channel（main.rs 在点火前调用）
pub fn subscribe(src: usize, chan: Arc<Channel>) {
    unsafe {
        let table = (*addr_of_mut!(BRIDGE)).get_or_insert(SubscriberTable {
            inner: UPSafeCell::new(Vec::new()),
        });
        table.inner.exclusive_access().push((src, chan));
    }
}

/// irq 桥主入口（双 trap_handler 的 EXTERNAL 分支调用）：
/// claim → ★永远 complete（in-service 钉死教训）→ 投递；满则【屏蔽源】+ 挂 pending
/// + 唤醒桥线程。
/// ★RX 死亡案修复（2026-12-11 实测：16 字节突发灌满信箱 → complete 后线仍高 →
///   SEIP 立即重断言 → trap 风暴钉死 CPU → Ready 的订阅者与桥线程双双饿死 →
///   永久活锁，43 万次 forward 0 消费）。旧纪律"线电平重试直到订阅者腾位"的
///   收敛假设（S1 抢占保证拿到 CPU）在 trap 内重试风暴下不成立——风暴只还
///   CPU 每周期一条指令，订阅者永远排不上。解法 = Linux threaded-IRQ 同款：
///   硬中断投递失败即【屏蔽 PLIC 源】掐断风暴，桥线程投递成功后重新使能；
///   电平语义下 pending 位照常锁存，屏蔽期不丢事件。
pub fn forward() {
    let src = claim();
    if src == 0 {
        return; // 无人认领（假中断/已清）
    }
    complete(src);
    if deliver(src as usize) {
        return;
    }
    mask(src as usize); // ★掐断风暴：屏蔽期线电平不产生 SEIP，CPU 交还调度器
    unsafe {
        *addr_of_mut!(PENDING_SRC) = src as usize;
    }
    if let Some(t) = unsafe { (*addr_of_mut!(IRQD)).clone() } {
        wakeup(t);
    }
}

/// 查表投递（try_send 非阻塞）；无订阅者/信箱满 → false
fn deliver(src: usize) -> bool {
    unsafe {
        let table = (*addr_of_mut!(BRIDGE)).as_ref();
        let Some(table) = table else { return false };
        for (s, chan) in table.inner.exclusive_access().iter() {
            if *s == src {
                // 消息 [OP_IRQ, src, 0]——OP_IRQ=4 与 userapp 协议面镜像
                return chan.try_send(crate::ipc::Message::new(4, src, 0, 0));
            }
        }
        false
    }
}

/// 清除源使能位（掐断风暴用；电平语义下 pending 位不受影响，重使能即补收）
pub fn mask(src: usize) {
    let addr = PLIC_BASE + 0x2000 + 0x80 * PLIC_S_CTX + (src / 32) * 4;
    unsafe {
        let p = addr as *mut u32;
        p.write_volatile(p.read_volatile() & !(1u32 << (src % 32)));
    }
}

/// 内核桥线程（线程化中断处理——Linux threaded irq 的微内核版）：
/// 平时 Blocked；被 forward 唤醒后重投 pending 源，★投递成功后重新使能源
/// （forward 失败路径已屏蔽——解禁后若线仍高，新 IRQ 照常进来，收敛如常）。
pub fn bridge_thread() -> ! {
    loop {
        let src = unsafe {
            let p = addr_of_mut!(PENDING_SRC);
            let v = *p;
            *p = 0;
            v
        };
        if src != 0 {
            if deliver(src) {
                enable(src); // 投递成功 → 解禁源（屏蔽期 pending 已锁存，不丢事件）
            } else {
                unsafe { *addr_of_mut!(PENDING_SRC) = src; } // 仍满——留待下次唤醒
            }
        }
        crate::task::scheduler::block_current();
    }
}

// —— PLIC 寄存器层（rCore ch9 同款布局；QEMU virt 实测锚点见 T9 ADR）——

/// S 态使能某源（context = hart*2+1）
/// ★stride=0x80（M5b 扫描实测裁决：文献两说 0x80/0x100，0x100 写到不存在的
///   ctx2 全部丢失——en@2080=0x400 粘住、en@2100 恒 0，扫描法见 T9 ADR）
pub fn enable(src: usize) {
    let addr = PLIC_BASE + 0x2000 + 0x80 * PLIC_S_CTX + (src / 32) * 4;
    unsafe {
        let p = addr as *mut u32;
        p.write_volatile(p.read_volatile() | (1u32 << (src % 32)));
    }
}

/// 读 pending 位（pending 区 0x1000 + (src/32)*4 的 bit src%32）
#[allow(dead_code)] // 取证/观测入口：T9 bring-up 的 SEIP 断案读数（stval=0xc201000 纠正案）
pub fn pending(src: usize) -> bool {
    let addr = PLIC_BASE + 0x1000 + (src / 32) * 4;
    unsafe { ((addr as *const u32).read_volatile() >> (src % 32)) & 1 == 1 }
}


/// 阈值 0（任何优先级 ≥1 的源都可上）
/// ★地址修正（M5b 实测锚点：旧式 0x201000+0x2000*ctx 落到 0x203000=错位上下文，
///   SEIP 永不断言——uart_pending=1 sip.SEIP=0 铁证）：context 区基址 0x200000、
///   stride 0x1000，hart0-S(ctx1) = 0x201000。
pub fn init_threshold() {
    let addr = PLIC_BASE + 0x20_0000 + 0x1000 * PLIC_S_CTX;
    unsafe { (addr as *mut u32).write_volatile(0) };
}

/// 源优先级（1 即可过 0 阈值）
pub fn set_priority(src: usize, prio: u8) {
    unsafe { ((PLIC_BASE + src * 4) as *mut u32).write_volatile(prio as u32) };
}

/// 认领：返回源号（0 = 无）
pub fn claim() -> u32 {
    let addr = PLIC_BASE + 0x20_0000 + 0x1000 * PLIC_S_CTX + 4;
    unsafe { (addr as *mut u32).read_volatile() }
}

/// 完成认领
pub fn complete(src: u32) {
    let addr = PLIC_BASE + 0x20_0000 + 0x1000 * PLIC_S_CTX + 4;
    unsafe { (addr as *mut u32).write_volatile(src) };
}

/// 使能 S 态外部中断（sie.SEIE = bit9）——与 timer::init 的 STIE 同款纪律
pub fn enable_seie() {
    unsafe {
        core::arch::asm!("csrs sie, {}", in(reg) 1usize << 9);
    }
}

/// ★使能区扫描（bring-up 手段）：对 0x2000..0x22c0 每字写 bit10，读回找"粘住"的
/// 字——裁决 QEMU 使能区真实 stride。粘住的字全部保留（非本上下文写入无害）。
#[allow(dead_code)] // bring-up 取证手段（T9 ADR）：使能区 stride 裁决扫描，留作再障复盘工具
pub fn debug_sweep_enable(src: usize) {
    let bit = 1u32 << (src % 32);
    let mut hit = false;
    for i in 0..176usize {
        let addr = PLIC_BASE + 0x2000 + i * 4;
        unsafe {
            let before = (addr as *const u32).read_volatile();
            (addr as *mut u32).write_volatile(before | bit);
            let after = (addr as *const u32).read_volatile();
            if after != before && (after & bit) != 0 {
                println!("[irq sweep] en word {:#x} sticks (={:#x})", addr, after);
                hit = true;
            }
        }
    }
    if !hit {
        println!("[irq sweep] NO word sticks — enable region not in 0x2000..0x22c0");
    }
}
