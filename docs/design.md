# 设计总纲：定位、分层、借鉴

> 2026-12-04 M0 期设计笔记，2026-12-20 由 `positioning.md`、`arch-layering.md`、`borrowing.md` 合并。
> 标注"现状"的内容按 2026-12-20 的代码（提交 `7c80bcb`）核对，其余保留 M0 期的原始判断。

## 一、定位（D0）

starcore 是一个 Rust + 微内核 + RISC-V RV64 的自研**教学**内核。内核以 seL4 为标尺压到最小，只留调度、IPC、内存管理三原语（外加 trap 和中断桥两个机制面），驱动、文件系统、网络全部是用户态进程。

**诚实的前提**：若目标是"生产级通用 Rust 微内核 OS"，不该自研，该去给 Redox 提 PR，从零追它的成熟度是十年量级。若目标是"深入理解、探索、产出自己的体系"，自研完全成立，rCore 对我们也是这个价值（读它不是抄它）。学习是合法定位，但差异化不是"做得比 Redox 全"，而是**选一个 Redox 没占住的小点扎深**。

**候选方向与 Redox 留下的空隙**：

| 方向 | 内涵 | Redox 那边 | 新颖度 | 可行性 |
| --- | --- | --- | --- | --- |
| A. RISC-V 原生极简微内核 | 从 rv64（远期 rv32）出发，内核以 seL4 为标尺压最小 | 以 x86_64 为主战场，RISC-V 还在早期 | 中 | 高 |
| B. 可验证微内核 | 用 Verus/Kani 对 IPC、调度做规约与验证 | 没有形式化路线 | 高（学术空白带） | 中（验证门槛陡） |
| C. 类型系统能力安全 | capability 用 Rust 类型系统静态编码，不可伪造、可撤销 | 自己的探索点，与 ch8 所有权语义的经验衔接 | 高 | 中 |
| D. async 即 IPC | 内核调度器就是 Rust executor，任务间通信统一为 Future/Waker | 传统同步 IPC | 高 | 中 |
| E. 微内核教学线 | rCore-Tutorial 的微内核镜像：章节式、每步实测锚点、成体系笔记 | 通用桌面 OS，追功能广度，没有渐进式教学叙事 | 中（生态价值高） | 最高 |

**采用的方向：主轴 E，副轴 A，途中探索 C/D，B 列为远期可选。**

- E 最独特，也最匹配 notebook 的产出管道。starcore 的第一身份是"一部可以跟着写完的微内核"，Redox 是参考书不是竞品。A 是 E 的自然载体。
- C、D 原计划在 M4 顺路探索。**现状：都没有开始。** 句柄权限是 `u32` 位掩码（T3），调度是同步线程模型（T7）。
- B 等到 M7 之后若仍有兴致，用 Verus 验证 IPC 原语。

**定位一句话**：Redox 在造一辆车，starcore 在修一条"每一步都能看见路面"的路。前者是工程产物，后者是认知产物加教学产物。区分点不在功能多寡，而在**每条设计决策都必须可讲解、可实测、可复现**。

> 状态说明：本节原为"待定决策 D0，M1 前拍板"，一直没有单独的拍板记录。README §三 已按"主轴 E + 副轴 A"引用，工程实际按此推进。

## 二、架构可移植性与分层纪律

**结论：工具链只免费给"交叉编译"这一层。跨架构的主体是架构相关代码的重写，但好的分层能把第二个架构压到多花 20~40%，而不是再来一个 100%。**

**工具链免费给的**：交叉编译（`x86_64-unknown-none`、`aarch64-unknown-none`、`riscv32imac` 都是官方 target）、`core`/`alloc` 跨架构、`core::sync::atomic` 屏蔽 AMO / lock 前缀 / LSE 的差异、virtio 协议本身跨架构。

**必须每个架构重写的**（额外工作的主体）：

| 层 | RISC-V | x86_64 |
| --- | --- | --- |
| 引导 | SBI 交接，S 态入口 | UEFI/GRUB multiboot |
| Trap 上下文 | 32 个通用寄存器 + sstatus/sepc | 寄存器集完全不同，syscall/sysret |
| **页表** | SV39 三级 | **四级**（PML4→PDPT→PD→PT），flags 位不同，最大的一块 |
| 特权模型 | M/S/U + ecall | ring0~3 + 中断门/TSS |
| 中断控制器 | PLIC | APIC |
| 设备访问 | MMIO 为主 | port I/O（in/out）与 MMIO 混合 |
| 内存序 | fence，弱模型 | TSO，强模型 |

**目标分层**（决定第二个架构是 40% 还是 100%）：

```text
kernel/
├── task/ ipc/ mm/       ← 架构无关核心（调度/IPC/capability/策略），只面向 trait 编程
├── arch/
│   ├── riscv64/         ← entry.S、trap.S、sv39.rs、plic.rs、sbi.rs
│   └── x86_64/          ← 同一接口的另一套实现
└── drivers/virtio/      ← 天然跨架构共享
```

核心（策略性代码）占内核代码量大头，而且天生架构无关，前提是它不散落 CSR、汇编、页表调用。参照 ArceOS 的模块化多架构布局。

**执行决策**：

1. 现在不为跨架构买单（YAGNI）：先 riscv64 单架构冲到 M4，架构边界在实践中自然浮现。
2. 但从第一天守纪律：MMIO 地址、CSR/汇编、页表操作集中到少数文件，内核核心禁止直接调 `riscv::register::xxx`。散落之后重构成本指数级。
3. 第二个架构的顺序：**rv32**（几乎免费，纯检验抽象层）→ **x86_64**（学 APIC 和四级页表）→ aarch64（真实设备生态）。
4. `arch/` 分层**从 M3（页表登场）开始强制执行**，那是第一块架构相关大件出现的地方。

**现状（2026-12-20 核对）**：

- **`arch/` 目录没有建立**，第 4 条没有执行。架构相关代码目前的分布：`kernel/src/boot/`（入口汇编、链接脚本）、`trap/trap.S` 和 `trap/mod.rs`（CSR 读写）、`mm/page_table.rs`（SV39）、`irq.rs`（PLIC 寄存器）、`sbi.rs`、`uart.rs`、`timer.rs`、`config.rs`（地址常量，文件头注明"将来归入 arch/riscv64/"）。
- **核心模块里有直接操作 CSR 的地方**：`task/scheduler.rs:179`（交出 CPU 前置 `sstatus.SIE`）、`mm/memory_set.rs:191`（写 `satp` 激活页表）。另有两处调试用的 `csrr stvec`（`scheduler.rs:82`、`main.rs:60`）。
- 内核对 crate 零依赖，没有用 `riscv` crate，CSR 全部手写 `asm!`（见第三节）。"只面向 trait 编程"的目标还没有起步，目前靠"集中在少数文件"的精神维持。内核约 2900 行，现在收拢成本最低。

## 三、借鉴清单

原则：**照搬的不羞耻，改造的不走样，避坑的不重交学费。** 状态列按 2026-12-20 的代码核对。

### 1. 直接照搬

| # | 借鉴物 | 来源 | 状态 | 说明 |
| --- | --- | --- | --- | --- |
| 1 | 构建管线：objcopy + Makefile + build.rs | rCore | 已用，形态有变 | Makefile（env/build/run/disasm/clean）+ `rust-objcopy` + build.rs 注入链接脚本。应用不是由 build.rs 生成链接脚本嵌进来，而是 `include_bytes!` 烤进内核。没有 gdbserver 目标和 qemu-ver-check |
| 2 | crate 依赖集：`riscv` / `virtio-drivers` / `bitflags` / `lazy_static` / `spin` | rCore | 未用 | **kernel 和 userapp 都是零依赖**，这是有意的纪律：CSR 直接写 `asm!`，PTE 标志位用裸常量，全局量用 `static mut` + `addr_of_mut!`。`virtio-drivers` 留给 M5c 的块驱动 |
| 3 | FrameTracker RAII：物理帧生命周期绑定类型，Drop 即归还 | rCore ch4 | 已用（M3 起） | |
| 4 | UPSafeCell 单核锁 | rCore ch8/ch9 | 已用 | 关中断版（UPIntrFreeCell）没有做，中断上下文的借用安全靠"trap 时 SIE=0"逐处论证。多核里程碑整体换 spinlock |
| 5 | RecycleAllocator：最小空位 + 回收复用 | rCore | 部分 | 只有帧分配器是回收优先（`StackFrameAllocator`）。pid 是只增不复用的计数器，句柄槽位的复用由 `HandleTable` 自己的空闲表加代次实现 |
| 6 | TrapContext 全量保存 + 跳板页双映射 | rCore | 已用（M2 起） | M4b 升级为双跳板（用户版 `__alltraps` + 内核版 `__alltraps_k`） |
| 7 | 环形缓冲 + "放锁 + 让出 + 重试" | rCore ch7 | 未用 | 驱动服务改用"共享页 + 回执协议" |
| 8 | 锁文档纪律：每把锁写明它保护什么不变量 | xv6 | 全程规范 | 零成本高回报 |
| 9 | smoltcp：无 alloc 的 TCP/IP 栈 | Rust 生态 | 未到（M6+） | 不自研网络栈 |

### 2. 改造后用（拿思想，换实现）

| # | 原型 | 来源 | starcore 版 | 状态 |
| --- | --- | --- | --- | --- |
| 1 | endpoint 对象 + 同步 rendezvous IPC | seL4 | 简化为"channel + 有界信箱"，不做 capability 的完整语义（T5） | 已用（M4） |
| 2 | capability：CTable / cap 空间 | seL4 | 简化为"索引 + 权限位 + 代次"（T3）；类型系统能力安全是方向 C 的探索 | 已用（M4）；方向 C 未开始 |
| 3 | scheme 资源命名（file:/irq:/display: 统一 URL） | Redox | 简化为"服务路径"，不引入全套 scheme 动态派发 | 未用（M5 计划；应用目前按编号 `sys_spawn`） |
| 4 | 驱动用户态化 + 崩溃重启（reincarnation server） | MINIX3 / Redox | supervisor：驱动死，内核通知，重启重建，IPC 结构不变 | 用户态化已用（M5a，T8）；重启未做（M5c） |
| 5 | 组件化 crates + feature gate 组合 | ArceOS | 渐进式拆分：M1~M3 单 crate，M4 拆五 crate（T1）。不照搬 15-crate 起步、axconfig（14 行）、axfeat（总控）的教条化形态 | 未完成：目前 `kernel/` + `userapp/` 两个 crate，五 crate 拆分欠到 M5c |
| 5b | 调度器编译期插拔（`cfg_if!` 选 sched-rr / sched-cfs，零运行时开销） | ArceOS axtask | 调度策略探索先用这个形态 | 未用：T7 改成分期兑现的单一主轨 |
| 5c | crate_interface 回调解耦（下层定义 trait，上层静态注册，解循环依赖） | ArceOS | 仅在拆 crate 出现循环依赖时引入 | 未引入（条件未触发） |
| 5d | 配置宏生成（TOML 平台配置经过程序宏生成常量 crate） | ArceOS axconfig | 暂不照搬，配置量小，直接用 const | 远期 |
| 6 | 多架构 HAL trait 层 | ArceOS | `arch/riscv64` + 内核核心只面向 trait（第二节） | 未做 |
| 7 | 文件系统日志（log 层，写前记 intent） | xv6 | 崩溃一致性的最小实现，easy-fs 没有的东西 | 未到（M6） |
| 8 | 回归测试框架（SUCC/FAIL 双表） | rCore | 搬之前先修掉三个假失败：FAIL 清单进 CI，预期失败逐项核对根因 | 未用：回归目前靠管道剧本（六命令）和 QEMU 退出码 |
| 9 | 中断的上半部搬运 + 下半部业务 | rCore ch9 | 内核 IRQ 最小化，服务进程做剩余工作 | 已用（M5b，irq 桥 + 桥线程，T9） |

### 3. 只看不做（照搬成本大于收益）

| 原型 | 为什么不搬 |
| --- | --- |
| seL4 形式化全量验证 | 验证成本十年量级；方向 B（远期）只验证 IPC 一个原语 |
| Redox scheme 全家桶 + 自研 libc | 通用 OS 的复杂度，教学线背不动 |
| L4 fastpath（IPC 快路径手写汇编） | 先用朴素实现做对，fastpath 列远期优化 |
| TockOS capsule / MPU 模型 | 面向无 MMU 场景，与本路线正交 |

### 4. 反面清单：rCore 的欠账换来的纪律

| 欠账 | 纪律 | 何时 |
| --- | --- | --- |
| ⑤ `translated_*` unwrap，恶意指针杀内核 | 用户指针处理返回 Result，**永不 unwrap** | M2 起，第一个 syscall 出现时 |
| ⑧ IO 睡眠化了但上层无锁，`Inode::find` 静默挂死 | **先给共享层加锁，再让 IO 变成调度点**，顺序不可反 | M5 驱动出核的前置条件 |
| ⑥ panic 递归死循环 | 所有 fail-fast 路径必须能终结；panic handler 不依赖不可用的机制 | M2 |
| ⑦ pipe 没有 SIGPIPE | 错误传播语义上线时同步设计 | M5 |
| usertests 三个假失败 | 预期失败清单逐项审计根因，CI 里显式列出 | M2 起 |
| yield 轮询点越攒越多 | 每个新阻塞点直接做睡眠唤醒 | 全程 |
| 恶意指针、越界在翻译层才被拦 | 权限检查前置到语义层（capability 天然解决） | M4 |

已落实的三条：用户指针（`syscall.rs` 全参数校验，翻译失败返回 -1）；阻塞点一律睡眠唤醒（channel 的 send/recv 走 `block_current` / `wakeup`）；权限检查前置到句柄层（`lookup_channel` 的 rights 校验，伪造或过期的句柄直接 -1）。

**一句话收束**：工程外壳照搬 rCore（管线、RAII 模式），架构思想照搬 seL4 + ArceOS（IPC 形态、模块分层），容错蓝图照搬 MINIX3，安全思想照搬 xv6 的锁纪律。starcore 自己要写的只有"把这些装进微内核的三原语里"，以及每一步的实测锚点。
