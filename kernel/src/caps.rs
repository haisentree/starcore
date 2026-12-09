//! caps 原语：句柄表（T3 ADR / Zircon 线性模板）。
//! handle u64 = (generation:16) << 48 | (index:48)——slot 复用 generation+1，
//! 校验失败返回 None（代次防复用错绑；欠账⑤精神在引用层的延续）。
//! rights 最小集：DUPLICATE/TRANSFER/MAP/READ/WRITE。

use crate::ipc::Channel;
use crate::task::thread::Thread;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::cell::UnsafeCell;

#[allow(dead_code)] // rights 全集（T3 ADR）：DUPLICATE/TRANSFER/MAP 语义待句柄随行（M5c+）消费
pub const RIGHT_DUPLICATE: u32 = 1 << 0;
#[allow(dead_code)] // 同上
pub const RIGHT_TRANSFER: u32 = 1 << 1;
#[allow(dead_code)] // 同上：MAP 权对应 VMO 映射（caps.rs 预留注释）
pub const RIGHT_MAP: u32 = 1 << 2;
pub const RIGHT_READ: u32 = 1 << 3;
pub const RIGHT_WRITE: u32 = 1 << 4;

pub type Handle = u64;

/// 内核对象统一枚举（单 crate 期允许直接引用各原语类型；
/// crate 拆分日按 T1 ADR 换 trait object——见 caps::KernelObjectTrait 预留注释）
#[derive(Clone)]
pub enum KernelObject {
    #[allow(dead_code)] // 预埋：T1 crate 拆分（trait object 化）/VMO（M5c）前休眠
    Thread(Arc<Thread>),
    Channel(Arc<Channel>),
    // Vmo(...) —— M5b：内存对象（MMIO 授权/DMA 缓冲的引用计数形态）
}

#[derive(Clone, Copy)]
pub struct SlotEntry {
    #[allow(dead_code)] // 调试/校验标签——GDB 观测用；crate 拆分后是 kind 分发源
    pub obj_kind_tag: u8, // 调试/校验用标签（1=Thread 2=Channel）
    pub rights: u32,
    pub generation: u16,
    _private: (),
}

pub struct HandleTable {
    slots: UnsafeCell<Vec<Option<(KernelObject, SlotEntry)>>>,
    free: UnsafeCell<Vec<usize>>,
}

unsafe impl Sync for HandleTable {}

impl HandleTable {
    pub fn new() -> Self {
        Self { slots: UnsafeCell::new(Vec::new()), free: UnsafeCell::new(Vec::new()) }
    }

    fn slots(&self) -> &mut Vec<Option<(KernelObject, SlotEntry)>> {
        unsafe { &mut *self.slots.get() }
    }
    fn free_list(&self) -> &mut Vec<usize> {
        unsafe { &mut *self.free.get() }
    }

    fn pack(idx: usize, generation: u16) -> Handle {
        ((generation as u64) << 48) | (idx as u64)
    }

    fn unpack(h: Handle) -> (usize, u16) {
        ((h & 0xFFFF_FFFF_FFFF) as usize, (h >> 48) as u16)
    }

    /// 登记 → 发放句柄（&self：内部 UnsafeCell，单核协作安全）
    pub fn add(&self, obj: KernelObject, tag: u8, rights: u32) -> Handle {
        let slots = self.slots();
        let (idx, generation) = if let Some(i) = self.free_list().pop() {
            let next_gen = slots[i].as_ref().map(|(_, e)| e.generation.wrapping_add(1)).unwrap_or(1);
            slots[i] = None;
            (i, next_gen)
        } else {
            slots.push(None);
            (slots.len() - 1, 1)
        };
        slots[idx] = Some((
            obj,
            SlotEntry { obj_kind_tag: tag, rights, generation, _private: () },
        ));
        Self::pack(idx, generation)
    }

    /// 取对象（rights 检查：need 中的每一位都必须在句柄 rights 里）
    pub fn get(&self, h: Handle, need: u32) -> Option<KernelObject> {
        let (idx, gen_val) = Self::unpack(h);
        let (obj, entry) = self.slots().get(idx)?.as_ref()?;
        if entry.generation != gen_val {
            return None; // 代次不符：过期句柄（防复用错绑）
        }
        if entry.rights & need != need {
            return None; // 权限不足
        }
        Some(match obj {
            KernelObject::Thread(t) => KernelObject::Thread(t.clone()),
            KernelObject::Channel(c) => KernelObject::Channel(c.clone()),
        })
    }

    /// 调试：句柄有效性（不带 rights 检查）
    #[allow(dead_code)] // T3 伪造句柄验证的原读者（M4 demo task_a 已删）；句柄表取证/调试入口保留
    pub fn exists(&self, h: Handle) -> bool {
        let (idx, gen_val) = Self::unpack(h);
        self.slots()
            .get(idx)
            .and_then(|s| s.as_ref())
            .map(|(_, e)| e.generation == gen_val)
            .unwrap_or(false)
    }

    #[allow(dead_code)] // 句柄表占用观测（调试/GDB 用）
    pub fn len(&self) -> usize {
        self.slots().iter().filter(|s| s.is_some()).count()
    }
}
