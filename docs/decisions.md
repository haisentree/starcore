# 决策记录

> 2026-12-20 由 `decisions/D1.md` 与 `T1.md`~`T10.md` 合并。保留原编号和 ADR 序号，代码注释里"T9 ADR"之类的引用继续有效。
> 每条固定四项：决策、现状、后果、复审条件。"现状"按 2026-12-20 的代码（提交 `7c80bcb`）核对；各里程碑的验收锚点在 README 的里程碑表里，这里不重复。
> 新决策追加在 T10 之后、欠账之前。下一个编号是 T11。原文里"多核 ADR 顺延到 T8/T9/T10/T11"的说法作废：多核 ADR 还没写。

## 总表

| 编号 | 主题 | 一句话 | 状态 |
| --- | --- | --- | --- |
| D1（ADR-002） | 起点形态 | RustSBI 引导，内核跑 S 态 | 已落地 |
| T1（ADR-001） | crate 结构 | 单 crate 起步，M4 拆五 crate | 只做到第一步，拆分欠到 M5c |
| T2（ADR-003） | 任务模型 | Thread 与地址空间分离，不做 fork | 已落地 |
| T3（ADR-004） | 句柄模型 | 句柄表挂 Process，代次防复用 | 已落地；Vmo 和三个权限位未实现 |
| T4（ADR-005） | syscall 与 IPC | 两套并存，不统一 | 已落地 |
| T5（ADR-006） | 消息形态 | 有界信箱，ipc 原语不超过 500 行 | 已落地；句柄随行未做 |
| T6（ADR-007） | 资源配额 | Process 持内存配额 | 部分：只在 spawn 时一次性扣 |
| T7（ADR-008） | 调度策略 | 固定优先级抢占，分四期兑现 | 一、二期已落地 |
| T8（ADR-009） | 驱动服务模型 | 注入设备页 + 共享页 + channel | 已落地（M5a） |
| T9（ADR-010） | irq 桥 | 查表 + 非阻塞投递 + 完成认领 | 已落地（M5b-1），投递规则修订两次 |
| T10（ADR-011） | 最小系统闭环 | 内核只起 uartd 和 shell | 已落地（M5b-2） |

## D1：M1 起点形态（ADR-002）

2026-12-04 拍板。

- **决策**：RustSBI 引导，`-bios rustsbi-qemu.bin`，内核在 S 态从 `0x80200000` 起。没选的是裸机 `-bios none` 全自主。SBI 是 M 态固件的合理职责边界；自研 SBI 曾列为 M5+ 候选，路线图里没有排期。
- **现状**：已落地。原定"console 和关机先走 legacy ecall"，这在 M1 首跑就被淘汰：legacy shutdown 无效，关机改走 SRST 标准扩展；legacy putchar 只保留低 8 位，console 改为 UART MMIO 直写；M2 起 `set_timer` 走 TIME 标准扩展。legacy 接口只剩一个备援的 `console_putchar`。
- **后果**：好处，M1 当天可点火，与 rCore 精读的经验衔接。代价，依赖 rustsbi 的配置，比如它没开 `mcounteren.time`，U 态读不了时钟。
- **复审条件**：legacy 接口在新版 rustsbi 上行为异常时，切标准扩展。关机部分已在 M1 触发并处理。

## T1：单 crate 还是多 crate（ADR-001）

2026-12-04 拍板。依据：ArceOS 定点精读（notebook《ArceOS 精读：组件化的边界与代价》）。

- **决策**：渐进式拆分。M1~M3 单 crate `kernel/`，内部按 mod 划分；M4 拆五 crate：`kernel-core`（组装 + syscall 边界）/ `task` / `ipc` / `mm` / `caps`；M5 起 `services/` 下每服务一个 crate。没选的两个选项：ArceOS 式多 crate、M1 就拆（manifest 税和 feature 网络太早压上来）；永远单 crate（被服务出核否定）。
- **配套纪律**：arch 相关（CSR、汇编、MMIO 地址）集中到 `arch/`；模块之间只经 pub 接口互访；每个模块一个目录。**明确不做**：14 行级的微 crate、axfeat 式的 feature 总控 crate、预置 crate_interface 回调（循环依赖真出现才引入）。
- **现状**：只做到第一阶段。M4 是在单 crate 里加了 `caps.rs`、`ipc.rs`、`task/`，五 crate 拆分没有发生，欠到 M5c。仓库现在是 `kernel/` 和 `userapp/` 两个独立 crate，根 workspace 已在提交 `966b118` 拆除。`arch/` 目录没有建立，见 design.md 第二节。
- **后果**：好处，每个里程碑是一个可通读的 diff，这是教学线的硬需求，ArceOS 自己也是先单后拆。代价，拆分那天要一次性处理循环依赖，预计在 caps 与 task、ipc 与 task 之间。
- **复审条件**：出现"模块间借用纪律事故"，或单个文件超过 8000 行，提前拆。2026-12-20 内核约 2900 行，未触发。

## T2：任务模型（ADR-003）

2026-12-04 拍板。依据：内核架构巡礼（六内核对照）、《fork 的分歧》、M3 实战。

- **决策**：Thread 与 AddressSpace 分离，L4 / Zircon 式，不做 fork。`Process` 是资源容器：AddressSpace + HandleTable（T3）+ 配额（T6）+ Thread 列表。`Thread` 是执行流：TaskContext + 内核栈 + 指向 Process 的弱引用 + 状态（Ready / Running / Blocked / Exited）。seL4、Zircon、Redox 三家一致。
- **spawn 四步**：① 建壳，新 Process 加用户地址空间，ELF 装载。② 主线程，内核栈加 TrapContext 初始化，预存 kernel_satp、kernel_sp、trap_handler。③ 能力注入，句柄、设备页、共享页，M5a 起用。④ 点火，主线程进就绪队列。
- **现状**：已落地（M4 提交 `7bc8829`）。用户进程的创建入口只有 `Process::spawn_user`（内核直接编排，目前只用于 uartd）和 `spawn_client`（起 uartd 的客户端，也就是 shell 和应用）。内核宿主进程 pid 固定为 0，没有用户地址空间，内核线程挂在它下面。
- **后果**：好处，微内核正统，地址空间可以共享，spawn 语义干净（最小授权）。代价，没有 fork，教学线用对照实验消化。
- **复审条件**：用户态 spawn 协议复杂到不可接受时，可以回退合并，概率低。

## T3：句柄模型（ADR-004）

2026-12-04 拍板。依据：巡礼修正案、Zircon Concepts、《资源的分歧》。

- **决策**：句柄表挂在 Process 上，不是 Thread，采用 Zircon 的线性模板。句柄是 u64，高 16 位代次，低 48 位索引；槽位复用时代次加一，旧句柄校验失败返回 None。每个槽是一个内核对象加 `rights: u32`，rights 最小集 DUPLICATE / TRANSFER / MAP / READ / WRITE。取对象时，请求的每一位都必须在句柄的 rights 里。
- **现状**：已落地（M4）。Vmo 没有实现。DUPLICATE、TRANSFER、MAP 只有定义，没有使用者；syscall 里实际检查的只有 channel 的 WRITE（send）和 READ（recv）。
- **后果**：好处，句柄跨线程共享，随 Process 整表销毁，伪造句柄在机制上失效。代价，rights 检查点分散在每个 syscall 边界，需要清单化纪律。rCore 的 fd 既无 rights 也无代次，是反面标本。
- **复审条件**：句柄随消息传递落地之后，rights 的语义不够再加位。

## T4：syscall 与 IPC 的关系（ADR-005）

2026-12-04 拍板。依据：巡礼、《IPC 的分歧》。

- **决策**：两套，不统一。syscall 是固定的入口表，是用户进内核的合法通道，做全量参数校验。IPC 是内核对象原语，是用户态服务之间的通道。不采纳 L4 的"syscall 即 IPC"：教学上不把"进入内核"和"跨服务通信"混为一谈，Zircon 的 syscall 也是固定表。
- **现状**：已落地。表在 `kernel/src/syscall.rs`。write、exit、getpid 沿用 Linux 编号（64 / 93 / 172）；send、recv、gettime、spawn 是自定号段 101~120，现在是 101~104。
- **后果**：好处，参数校验有唯一的落点。代价，两套 ABI 长期有重复设计的压力。
- **复审条件**：M6 之后，若 syscall 里纯转发 IPC 的比例过高，重新评估。

## T5：消息形态（ADR-006）

2026-12-04 拍板。依据：巡礼（Zircon channel、seL4 Notification）、《IPC 的分歧》、M2 实战。

- **决策**：channel 是带同步 rendezvous 语义的有界信箱：一个消息队列，加两个等待队列（发送方等空位，接收方等消息），由调度器的 block/wakeup 兑现。有界信箱是 rendezvous 的工程化泛化，纯 rendezvous 在教学线上反而难展示阻塞和唤醒。消息体是 4 个机器字，加随行的句柄列表。异步的轻量信号（seL4 Notification 式）按需追加。**红线：ipc 原语不超过 500 行**，Mach 的教训是 IPC 层臃肿等于微内核死刑。
- **现状**：已落地（M4）。容量在 M4a 是 4，M5a 扩到 16（`CHANNEL_CAP`）。`ipc.rs` 现在 110 行。syscall 只传前三个数据字。句柄随行只有字段，`Message.handles` 恒为空。M5b 为 irq 桥加了非阻塞的 `try_send`。异步信号没有做。
- **后果**：好处，阻塞、唤醒、唤醒丢失的防御全部可见可测。代价，它有缓冲，不是纯 rendezvous，教学时要标注差异。
- **复审条件**：消息拷贝成本实测之后，决定是否引入大消息的共享页（VMO grant）。

## T6：资源配额（ADR-007）

2026-12-04 拍板。依据：巡礼（Genode quota、Zircon Job）、《资源的分歧》。

- **决策**：Process 持有内存配额账本。`quota` 记余量，`charge(n)` 申请，`refund(n)` 归还。原则是分配即扣账，配额耗尽就拒绝分配，形成 DoS 防御闭环。参照 Genode：谁要资源谁出钱。
- **现状**：部分落地。M5a 起 `Process::spawn_user` 在 spawn 时把新地址空间的全部帧数一次性扣掉，每个进程 256 页，不够就拒绝创建。运行期的分配不扣账；`charge`、`refund`、`quota` 三个接口目前没有调用者。
- **后果**：好处，内存 DoS 在机制上不可能，配额本身就是审计。代价，所有内存分配路径都要挂账。
- **复审条件**：逐次扣账拖慢 frame_alloc 热路径时改批量记账。目前用的就是批量。

## T7：调度策略与配置面（ADR-008）

2026-12-05 拍板。依据：notebook《调度全貌——T7 拍板底账》、《调度的分歧》、Linux 答卷对照。

- **决策**：长期主轨是**固定优先级抢占**，调度参数经 syscall 传入（配置面形态 A，QNX 式）。分四期兑现：

| 期 | 内容 | 状态 |
| --- | --- | --- |
| 一期 | 调度器不动。`Thread` 预留 `priority`、`budget`、`period` 三个字段；`sys_thread_create` 的签名定为 `(entry, arg, policy, priority, budget, period)` | 字段已预留；`sys_thread_create` 没有做 |
| 二期 S1 | 时间片抢占：时钟计满时间片就回队尾重新调度，FIFO 升为轮转。死循环进程不得饿死邻居 | 已落地（M5a） |
| 三期 S2 | 优先级生效。优先级继承（PI）和第一个优先级使用者**在同一个提交里上线**。照搬 Linux 的 RT 节流（95% 封顶）和 rt_mutex 式的 PI 链 | 未做（M5c） |
| 远期 S3 | 预算账本，CBS 蓝本：runtime / deadline / period，加准入控制和节流，记账复用 T6。不用 MCS 的 timeout exception，CBS 节流更便宜 | 未做 |

明确不做：公平调度（weight / vruntime）和 MLFQ，连字段位都不预留，将来也不做，桌面化需求出现时重开 ADR。用户态调度服务（S4）只是方向 D 的实验，永不进主路径。"优先级与锁协议不许分批上线"的铁律来自 Pathfinder（1997）；反面教材是 O(1) 调度器的交互启发式被 CFS 证伪。

- **现状**：S1 是 `TIMESLICE_TICKS = 2`，100 Hz 下一个时间片 20 ms。抢占点在 trap 的时钟分支里：`__alltraps` 已经存好被打断的上下文，`schedule()` 里的 `__switch` 保存内核续体，恢复之后从 trap 返回路径接着执行，所以不需要改造入口。`sys_thread_create` 没有落地，进程创建只有 `sys_spawn(app_id)`；三个预留字段没有被任何代码读取，`task/thread.rs` 的注释写的是"落地随服务化需要"。
- **后果**：好处，二期的改动面最小，timer 已经在计数，只差"计满即切"。代价，字段在场、逻辑不在，是空槽位，与 T6 一起清账；抢占改的是 trap 返回路径，必须和跳板的回归测试一起跑。
- **复审条件**：抢占延迟的数字不可接受时，先调 `TIMESLICE_TICKS`，再动切换触发点。第一个实时服务需要预算语义时，提前启动 S3。多核另开 ADR（per-cpu 队列、work stealing，参照 Redox），本决策只管单核。

## T8：驱动服务模型（ADR-009）

2026-12-05 拍板，M5a 兑现。依据：《驱动的分歧》、《IPC 的分歧》、《故障的分歧》、os-study ch9。

- **决策**：驱动出核的最小完整形态，UART 先行：spawn 时注入授权，共享页做数据面，回执协议保正确。
  - 设备页（授权）：`map_unowned(va, pa, U|R|W)`，无主映射。设备页绝不进地址空间的 `frames`，否则 `FrameTracker` 析构时会把它归还给帧分配器。前提是 rustsbi 的 PMP 对 U 态访问 `0x1000_0000` 放行，这是实测锚点。
  - 共享页（数据）：每个客户端一页，两端各自映射，客户端在 `0x0200_0000`，uartd 在 `0x0300_0000 + pid × 4096`。帧由内核全局的 `SHARED_FRAMES` 托管，生命周期等于整个系统。
  - channel（事件）：一条 req 通道（句柄 idx 0），每个客户端一条 ACK 通道（idx 1，uartd 侧的 idx 等于客户端 pid 减一）。单条 req 通道按 pid 路由，容量从 4 扩到 16。
  - 回执协议：`uart_puts` 把串写进共享页，发 `OP_WRITE(pid, (seq << 16) | len)`，阻塞等 ACK 通道回同一个 seq。首跑没有回执，单缓冲竞态当场复现，见 lessons.md。
  - 内核 console 边界：boot、panic、`[timer]` 这类内核打印继续直写 UART，panic 不能依赖用户态服务。两条输出路径在 stdout 上交错是教学点，不是缺陷。
  - 服务出核的门槛：死相问卷加杀服务实验，后者是编译期开关 `KILL_EXPERIMENT`。抢占（T7 二期）随本决策同批落地。
- **现状**：已落地。提交 `7c80bcb`（RX 死亡案）之后有两处修订。通信页静态分区：前 2 KB 是 TX 区，客户端输出，上限 2048 字节；后 2 KB 是 RX 区，uartd 向 shell 投递行。shell 的 ACK 通道是三合一信箱，`uart_puts` 等回执时收到的其他消息存进 stash，由 `pump_pending` 取出。
- **uartd 死相问卷**：无状态，寄存器即状态。没有人主动发现它死了，后续客户端冻死在等回执上。重启即愈，但重启机制未做。客户端"不知道，等到死"，超时未做。
- **杀服务实验**（场景 B）：uartd 被杀之后，等它的进程冻死，其余进程照常退出，内核存活，但全退判定失效，QEMU 退不掉，EXIT=124。"挂死从系统灾难降级为局部事故"成立，"局部事故拖垮全局判定"是欠账。
- **后果**：好处，授权、数据、事件三个面齐备，都有实测锚点；死相问卷加杀服务实验成了服务出核的标准流程，M5c 的块驱动和 M6 的文件系统沿用。代价，`uart_puts` 变成阻塞往返，吞吐换正确性；场景开关是编译期常量；共享帧全局托管；关机判定没有超时。
- **复审条件**：S2 的优先级生效时 uartd 拿高优先级。客户端与 uartd 竞争内核对象时，PI 与第一个使用者同提交。

## T9：irq 桥（ADR-010）

2026-12-05 拍板，M5b-1 兑现。投递规则在 M5b-2 和提交 `7c80bcb` 修订过两次。依据：《驱动的分歧》、os-study ch9（PLIC 接入）、M5b 实测。

- **决策**：内核对中断的全部职责是**查表、非阻塞投递、完成认领**，不做任何业务解析。`irq::subscribe(src, channel)` 把中断源号映射到订阅者的 req 通道。读路径的事件流：uartd 自己打开 UART 的 RX 中断，经 PLIC 源 10 到内核桥，`OP_IRQ` 进 req 通道，uartd 排空 FIFO、回显、组行。写路径保持忙等，这是 ch9 的结论。
- **投递纪律（现行）**：claim 之后立刻 complete，再 `try_send([OP_IRQ, src, 0])`。投递成功即结束；失败则屏蔽这个中断源，记下待投递的源号，唤醒内核桥线程。桥线程在可调度的上下文里重试，成功后重新使能中断源。屏蔽期间线电平照常把 pending 位锁存，不丢事件。中断上下文永不阻塞。
- **修订记录**，两次都由实测推翻：

| 版本 | 规则 | 为什么错 |
| --- | --- | --- |
| 初版（M5b-1） | 投递失败就不 complete，靠中断重新进来重试 | QEMU 的 PLIC 把没有完成的 claim 钉在 in-service，中断不再触发 |
| M5b-2 | 永远 complete，重试交给线电平 | trap 风暴：重断言比空闲线程取到订阅者更快，36 万次 claim、0 次 dispatch。于是把重试搬进内核桥线程 |
| `7c80bcb` | 投递失败就屏蔽中断源，桥线程成功后再打开 | 桥线程也在风暴里被饿死：16 字节突发输入灌满信箱后，43 万次 forward、0 次消费，永久活锁。与 Linux 的 threaded IRQ 做法相同 |

- **PLIC 地址**（QEMU virt 实测，三个文献坑的完整记录见 lessons.md）：context 区基址是 `PLIC_BASE + 0x20_0000 + 0x1000 × ctx`，hart0 的 S 态 ctx1 在 `0x201000`；使能区步长是 `0x80`。
- **现状**：已落地，代码在 `kernel/src/irq.rs`。桥表是全局静态；待投递的源号只有一个槽（`PENDING_SRC`），多源会互相覆盖；`OP_IRQ` 和客户端消息混在同一条 req 通道里。
- **后果**：好处，irq 桥成了一个原语，uartd 从忙等变成纯事件循环，下一个设备接入只是 subscribe 一行。代价，多核的 per-hart 桥表另议；事件优先级待复审。
- **复审条件**：订阅者死掉之后，桥要能摘表，随复活协议一起做。

## T10：最小系统闭环（ADR-011）

2026-12-05 拍板，M5b-2 兑现。依据：README M7 的"shell 自举感"、用户拍板的"内核生二进程"形态。

- **决策**：最小闭环是"输入 → 命令 → spawn → 输出 → 收尸 → 提示符"走完全程，除调度、IPC、mm、trap、irq 桥之外全部在用户态。
  - 开机只起 uartd（pid 1）和 shell（pid 2）。应用由 shell 按需 `sys_spawn(app_id)` 创建。ELF 用 `include_bytes!` 烤进内核，没有文件系统，所以传编号不传指针。开机起 shell 和应用 spawn 走同一条路径 `spawn_client()`。
  - uartd 行服务：RX 中断之后回显加行组装，行写进 shell 通信页的 RX 区，发 `OP_RXLINE(seq, len)`，**等 shell 的 ACK 才复用行缓冲**。等待期间来的完整行进 held 队列，容量 4，溢出响铃丢弃。
  - 最小收尸：`notify_exit` 挂在 `sys_exit` 和 fault 杀进程两条路径上，用 `try_send` 把 `OP_CHILD_EXIT` 直达 shell 的 ACK 通道。不做 waitpid、僵尸态、孤儿链，同步等待的语义由 shell 自己实现。
  - shell：按 op 区分 `OP_RXLINE` 和 `OP_CHILD_EXIT`，命令表是内核应用表的用户侧镜像。`exit` 命令让 uartd `OP_DIE`，两个进程都退出，全退判定成立后干净关机。
  - ACK 通道身份纪律：注入给 uartd 的 shell ACK 通道，和 shell 自己用来收的，必须是同一个对象。做法是预建之后经 `spawn_client` 的 `pre_ack` 参数传入同一个 `Arc`。
- **现状**：已落地。shell 的 ACK 通道仍然是三合一信箱，靠 `7c80bcb` 加的 stash 保全消息，见 T8。`OP_CHILD_EXIT` 在信箱满时直接丢弃，没有计数。
- **后果**：好处，微内核的叙事收口，内核就是调度、IPC、mm、trap、irq 桥五个原语面，README M7 的前半提前兑现，spawn、收尸、行服务三个可复用件就位。代价，见文末欠账。
- **复审条件**：句柄随行落地之后，收拢成"内核只起一个 init"的正统形态。块设备落地之后，shell 的命令表换成路径查找，也就是真正的 exec。

## 欠账（M5c 及以后）

各决策里的代价和复审条件合并成一张表。

| 欠账 | 来源 | 现状（2026-12-20） |
| --- | --- | --- |
| virtio-blk 块驱动出核 | T8 | 未开始 |
| 复活协议：驱动死后重启、客户端超时、关机判定超时、桥在订阅者死后摘表 | T8、T9、T10 | 未开始。现在 uartd 一死，等它的进程永久冻住，QEMU 退不掉 |
| S2 优先级加 PI，同一个提交上线；uartd 拿高优先级 | T7、T8 | 未开始 |
| kernel 拆五 crate，`services/` 每服务一个 crate | T1，自 M4 滚入 | 未开始 |
| VMO：共享内存改成引用计数，替换全局 `SHARED_FRAMES` | T3、T8 | 未开始 |
| 句柄随消息传递 | T3、T5、T10 | 字段已预留，恒为空。它是"内核只起 init"的前置条件 |
| `arch/` 分层 | arch-layering、T1 | 未开始，见 design.md 第二节 |
| T6 逐次分配扣账；T7 的 `sys_thread_create` 和三个预留字段接通 | T6、T7 | 空槽位：前者只在 spawn 时批量扣，后者签名只在纸面 |
| shell 的 ACK 通道三合一，需要多读者或优先级；`OP_CHILD_EXIT` 信箱满即丢 | T10 | 结构未变；stash 已止住消息丢失，丢弃仍无计数 |
| `KILL_EXPERIMENT` 从编译期常量改成运行时参数 | T8 | 仍是 `badptr.rs` 里的常量 |
| 内核宿主进程占着进程表，永不释放 | T10 | 未改；全退判定已把它排除在外 |
| irq 桥待投递源号只有一个槽，多源互相覆盖；多订阅者分发 | T9 | 单源够用 |
| 用户缓冲区逐字节翻译，换 UserBuffer 批翻译 | T8 | `write` 和 `recv` 都是逐字节 |
| 回归从"管道剧本加退出码"升级成 SUCC/FAIL 表 | borrowing | 未做 |
