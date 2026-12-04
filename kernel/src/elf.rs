//! 手写 ELF64 最小解析器（零依赖；PT_LOAD 段提取）。
//! 覆盖 rCore xmas_elf 用到的全部能力（M4b 的加载需求）——
//! 教学线红利：亲手走过一遍 ELF 布局（M1 反汇编经验的静态版）。

use alloc::vec::Vec;

pub const PT_LOAD: u32 = 1;

pub struct ElfSegment {
    pub offset: usize,  // 文件内偏移
    pub vaddr: usize,   // 目标虚地址
    pub filesz: usize,  // 文件字节数
    pub memsz: usize,   // 内存字节数（filesz 之外的填零——.bss 语义）
    pub flags: u8,      // PF_X=1 PF_W=2 PF_R=4 → 转页表 FLAG_R/W/X
}

pub struct ElfInfo {
    pub entry: usize,
    pub segments: Vec<ElfSegment>,
}

fn rd_u16(data: &[u8], off: usize) -> Option<u16> {
    if off + 2 > data.len() { return None; }
    Some(u16::from_le_bytes([data[off], data[off + 1]]))
}
fn rd_u32(data: &[u8], off: usize) -> Option<u32> {
    if off + 4 > data.len() { return None; }
    Some(u32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]]))
}
fn rd_u64(data: &[u8], off: usize) -> Option<u64> {
    if off + 8 > data.len() { return None; }
    Some(u64::from_le_bytes([
        data[off], data[off + 1], data[off + 2], data[off + 3],
        data[off + 4], data[off + 5], data[off + 6], data[off + 7],
    ]))
}

/// 解析 ELF64 小端（RISC-V 产出）。魔数/类校验失败返回 None。
pub fn parse_elf(data: &[u8]) -> Option<ElfInfo> {
    // 魔数 \x7fELF + 64 位(2) + 小端(1)
    if data.len() < 64 || data[..4] != [0x7f, b'E', b'L', b'F'] || data[4] != 2 || data[5] != 1 {
        return None;
    }
    let entry = rd_u64(data, 24)? as usize;
    let phoff = rd_u64(data, 32)? as usize;
    let phentsize = rd_u16(data, 54)? as usize;
    let phnum = rd_u16(data, 56)? as usize;

    let mut segments = Vec::new();
    for i in 0..phnum {
        let base = phoff + i * phentsize;
        if base + 56 > data.len() { return None; }
        let p_type = rd_u32(data, base)?;
        if p_type != PT_LOAD {
            continue;
        }
        let p_flags = rd_u32(data, base + 4)? as u8;
        let p_offset = rd_u64(data, base + 8)? as usize;
        let p_vaddr = rd_u64(data, base + 16)? as usize;
        let p_filesz = rd_u64(data, base + 32)? as usize;
        let p_memsz = rd_u64(data, base + 40)? as usize;
        if p_offset + p_filesz > data.len() { return None; }
        segments.push(ElfSegment { offset: p_offset, vaddr: p_vaddr, filesz: p_filesz, memsz: p_memsz, flags: p_flags });
    }
    if segments.is_empty() { return None; }
    Some(ElfInfo { entry, segments })
}

/// ELF p_flags → SV39 页表 flag 位（页表 FLAG_R/W/X）
pub fn elf_flags_to_pte(elf_flags: u8) -> u8 {
    use crate::mm::page_table::{FLAG_R, FLAG_W, FLAG_X};
    let mut f = 0;
    if elf_flags & 4 != 0 { f |= FLAG_R; } // PF_R
    if elf_flags & 2 != 0 { f |= FLAG_W; } // PF_W
    if elf_flags & 1 != 0 { f |= FLAG_X; } // PF_X
    f
}
