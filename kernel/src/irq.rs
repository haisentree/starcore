//! irq 桥（M5b，T9 ADR）：内核中断处理的全部职责 = 查表 + 发消息。
//! 《驱动的分歧》铁律：内核不认识设备，只认识"源号 → 订阅者 channel"一张表；
//! 不做任何业务解析（读 FIFO/状态寄存器都是订阅驱动自己的事）。
//!
//! 投递纪律（中断上下文永不阻塞）：
//!   `forward` 用 Channel::try_send 非阻塞投递；投不出去（信箱满）则【不 claim】，
//!   PLIC 电平触发语义保证源仍 pending → sret 后重陷 → 重试，直到订阅者（uartd）
//!   排空信箱腾位。空转收敛性：信箱满的充要前提是 uartd 忙于处理（µs 级），
//!   它消费一条即唤醒/腾位，重试循环终止（T9 ADR 论证）。
//!
//! 借用安全：本模块所有 channel inner 的借用都发生在 trap 上下文（SIE=0，
//! 不可再被打断）——M5a 借用跨打印竞态的同款论证。

use crate::config::{PLIC_BASE, PLIC_S_CTX};
use crate::ipc::Channel;
use crate::sync::UPSafeCell;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ptr::addr_of_mut;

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

/// irq 桥主入口（双 trap_handler 的 EXTERNAL 分支调用）：查表 → try_send → complete
pub fn forward() {
    let src = claim();
    if src == 0 {
        return; // 无人认领（假中断/已清）
    }
    let delivered = unsafe {
        let table = (*addr_of_mut!(BRIDGE)).as_ref();
        let Some(table) = table else { return };
        let mut delivered = false;
        for (s, chan) in table.inner.exclusive_access().iter() {
            if *s == src as usize {
                // 消息 [OP_IRQ, src, 0]——OP_IRQ=4 与 userapp 协议面镜像
                delivered = chan.try_send(crate::ipc::Message::new(4, src as usize, 0, 0));
                break;
            }
        }
        delivered
    };
    if delivered {
        complete(src);
    }
    // 未投递：不 complete——源保持 pending，电平语义下重陷重试（见模块头论证）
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
