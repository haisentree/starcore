# 架构可移植性：跨架构支持的成本与分层纪律

> 2026-12-04，M0 期设计笔记。回答：写出的内核支持 x86/ARM 等"其他架构"，是 Rust 工具链免费给的，还是额外工作？

## 结论一句话

**工具链只免费给"交叉编译"这一层；跨架构的主体是架构相关代码的重写，但好的分层能把第二个架构压到 +20~40%，而不是再来一个 100%。**

## 三层拆解

### 1. 工具链免费层（不写一行架构代码就有的）

| 能力 | 说明 |
| --- | --- |
| 交叉编译 | `cargo build --target x86_64-unknown-none`（裸机 x86）、`aarch64-unknown-none`、`riscv32imac` 全是官方 tier 1/2 target |
| core/alloc 跨架构 | 代码不碰架构特定物即可换 target 编译 |
| 原子操作抽象 | `core::sync::atomic` 屏蔽 RISC-V AMO / x86 lock 前缀 / ARM LSE 差异 |
| virtio 协议 | 设备协议本身跨架构，virtio 驱动可全架构共享 |

### 2. 必须每架构重写层（额外工作的主体）

| 层 | RISC-V | x86_64 |
| --- | --- | --- |
| 引导 | SBI 交接 → S 态入口 | UEFI/GRUB multiboot |
| Trap 上下文 | 32 GPR + sstatus/sepc | 寄存器集完全不同，syscall/sysret |
| **页表** | SV39 三级 | **四级**（PML4→PDPT→PD→PT），flags 位不同——最大的一块 |
| 特权模型 | M/S/U + ecall | ring0~3 + 中断门/TSS |
| 中断控制器 | PLIC | APIC |
| 设备访问 | MMIO 为主 | port I/O（in/out）+ MMIO 混合 |
| 内存序 | fence 弱模型 | TSO 强模型（锁实现可更宽松） |

### 3. 分层纪律层（决定第二架构是 40% 还是 100%）

```text
kernel/
├── task/ ipc/ mm/       ← 架构无关核心（调度/IPC/capability/策略），只面向 trait 编程
├── arch/
│   ├── riscv64/         ← entry.S、trap.S、sv39.rs、plic.rs、sbi.rs
│   └── x86_64/          ← 同一接口的另一套实现
└── drivers/virtio/      ← 天然跨架构共享
```

核心（策略性代码）占内核代码量大头且天生架构无关——**前提是它不散落 CSR/汇编/页表调用**。

## 对 starcore 的执行决策

1. **现在不为跨架构买单**（YAGNI）：先 riscv64 单架构冲到 M4，架构边界在实践中自然浮现；
2. **但从第一天守纪律**：MMIO 地址、CSR/汇编、页表操作集中到少数文件，内核核心禁止出现 `riscv::register::xxx` 直调——散落后重构成本指数级；
3. 第二架构推荐顺序：**rv32**（几乎免费，纯检验抽象层）→ **x86_64**（学 APIC/四级页表）→ aarch64（真实设备生态）；
4. `arch/` 分层**从 M3（页表登场）开始强制执行**——那是第一块架构相关大件出现的地方。

> 参照：ArceOS 的模块化多架构布局（riscv64/aarch64/x86_64 共享内核核心）。
