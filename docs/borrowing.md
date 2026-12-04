# 借鉴清单：照搬 / 改造 / 避坑

> 2026-12-04，M0 期设计笔记。原则：**照搬的不羞耻，改造的不走样，避坑的不重交学费**。按里程碑标注启用时点。

## 一、直接照搬（拿来就用）

| # | 借鉴物 | 来源 | 启用 | 说明 |
| --- | --- | --- | --- | --- |
| 1 | 构建管线五件套：build.rs 生成链接应用 + objcopy + Makefile（build/run/gdbserver/disasm）+ qemu-ver-check + rerun-if-changed | rCore | **M1** | 九章实测验证过的管线，一行不改直接用 |
| 2 | crate 依赖集：`riscv`（CSR 抽象）/ `virtio-drivers`（设备协议栈）/ `bitflags` / `lazy_static` / `spin` | rCore | **M1** | CSR 和 virtio 不必手写——生态现成 |
| 3 | FrameTracker RAII：物理帧生命周期绑定类型，Drop 即归还 | rCore ch4 | M3 | Rust OS 的招牌模式 |
| 4 | UPSafeCell / UPIntrFreeCell 单核锁 | rCore ch8/ch9 | M2~M5 | 单核期全套照搬；**多核里程碑整体换 spinlock**（ch4 D4） |
| 5 | RecycleAllocator：最小空位 + 回收复用 | rCore | M3 起 | pid/tid/fd 全靠它；未来 cap id 同款 |
| 6 | TrapContext 全量保存 + 跳板页双映射（strampoline=__alltraps） | rCore | M2 | 用户态/内核态切换的成熟结构 |
| 7 | 环形缓冲 + "放锁+让出+重试"三件套 | rCore ch7 | M5 | 微内核的用户态驱动服务内部仍可用 |
| 8 | xv6 锁文档纪律：每个锁写明"它保护什么不变量" | xv6 | **全程代码规范** | 零成本高回报，从第一行代码开始 |
| 9 | smoltcp：无 alloc 的 TCP/IP 栈 | Rust 生态 | M6+ | 不自研网络栈（rCore 的 net/ 教学版仅 UDP） |

## 二、改造后用（拿思想，换实现）

| # | 原型 | 来源 | 星核版 | 启用 |
| --- | --- | --- | --- | --- |
| 1 | endpoint 对象 + 同步 rendezvous IPC | seL4 | 简化为"channel + 消息寄存器" rendezvous，先不做 capability 完整语义（D2） | **M4** |
| 2 | capability：CTable/cap 空间 | seL4 | 简化为"索引 + 权限位 + 代次防重用"（D3），类型系统能力安全作为 C 方向探索 | M4 |
| 3 | scheme 资源命名（file:/irq:/display: 统一 URL） | Redox | 简化为"服务路径"——用户态服务的寻址方式，不引入全套 scheme 动态派发 | M5 |
| 4 | 驱动用户态化 + 崩溃重启（reincarnation server） | MINIX3/Redox | 星核版 supervisor：驱动死→内核通知→重启重建（IPC 结构不变） | M5 |
| 5 | 组件化 crates + feature gate 组合 | ArceOS | workspace 布局照它：每能力一 crate，kernel/services/userlib 分层（README §五已按此规划）；**拆分节奏修正（T1 ADR）**：渐进式，M4 才拆五 crate，不照搬 ArceOS 的 15-crate 起步与其 axconfig(14行)/axfeat(总控) 教条化形态 | **M1** |
| 5b | **调度器编译期插拔**：cfg_if! { feature="sched-rr"/"sched-cfs" } 分支选择，零运行时开销 | ArceOS axtask | starcore 的调度策略探索（D 副轴）先用此形态，运行时策略上移远期再议 | M4 |
| 5c | **crate_interface 回调解耦**（下层定义 trait+上层静态注册，解循环依赖） | ArceOS | **仅在 M4 拆分出现循环依赖时引入**——单 crate 时代同层互调无此需求，宏魔法不过早预置 | M4 条件触发 |
| 5d | **配置宏生成**：TOML 平台配置经过程宏生成常量 crate | ArceOS axconfig | 暂不照搬（星核配置量小，直接 const）；平台配置多样化时再议 | 远期 |
| 6 | 多架构 HAL trait 层 | ArceOS | `arch/riscv64` + 内核核心只面向 trait（docs/arch-layering.md 决策） | M3 |
| 7 | 文件系统日志（log 层写前记 intent） | xv6 | 崩溃一致性最小实现——easy-fs 没有的东西 | M6 |
| 8 | 回归测试框架 SUCC/FAIL 双表 | rCore | **修掉三个假失败**再搬：FAIL 清单审计进 CI（预期失败必须逐项核对根因） | M2 起 |
| 9 | 上半部搬运+下半部业务的 IRQ 结构 | rCore ch9 | 驱动出核后自然变成"内核 IRQ 最小化 + 服务进程做剩余工作"——微内核天生解决 | M5 |

## 三、只看不做（思想税，照搬成本 > 收益）

| 原型 | 为什么不搬 |
| --- | --- |
| seL4 形式化全量验证 | 验证成本十年量级；B 方向（远期）只验证 IPC 一个原语 |
| Redox scheme 全家桶 + 自研 libc | 通用 OS 复杂度，教学线背不动 |
| L4 fastpath 性能魔术（IPC 快路径手写汇编） | M4 用朴素实现先正确，fastpath 列远期优化 |
| TockOS capsule/MPU 模型 | 面向无 MMU 场景，与星核路线正交 |

## 四、反面清单：照"避"不照"搬"（rCore 八笔欠账的血泪价）

| 欠账 | 避坑纪律 | 进哪个里程碑 |
| --- | --- | --- |
| ⑤ translated_* unwrap 恶意指针杀内核 | 用户指针处理返回 Result，**永不 unwrap**；第一天做 | **M2 起**（第一个 syscall 出现时） |
| ⑧ IO 睡眠化但上层无锁 → Inode::find 静默挂死 | **先给共享层加锁，再让 IO 变调度点**——顺序不可反 | M5（驱动出核）前置条件 |
| ⑥ panic 递归死循环 | 所有 fail-fast 路径必须能"终结"；panic_handler 不依赖不可用机制 | M2 |
| ⑦ pipe 无 SIGPIPE | 错误传播语义上线时同步设计 | M5 |
| usertests 三个假失败 | 预期失败清单逐项审计根因，CI 里显式列出 | M2 起 |
| yield 轮据点越攒越多 | 每个新阻塞点直接做睡眠唤醒（ch8 起的纪律） | 全程 |
| 恶意指针/越界在翻译层才拦 | 权限检查前置到语义层（capability 天然解决） | M4 |

**一句话收束**：工程外壳照搬 rCore（管线/依赖/RAII 模式），架构思想照搬 seL4+ArceOS（IPC 形态/模块分层），容错蓝图照搬 MINIX3，安全思想照搬 xv6 的锁纪律——starcore 自己要写的，只有"把这些装进微内核的三原语里"和每一步的实测锚点。
