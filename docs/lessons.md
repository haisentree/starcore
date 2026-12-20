# 踩坑记录

> 2026-12-20 由 `decisions/M4B-WIP.md`、`decisions/M4B-HANDOFF-ARCHIVED.md` 合并，并收进 T8、T9、T10 里"实施中实锤"的 bug，以及提交 `7c80bcb` 的 RX 死亡案。
> 按主题归类，编号连续，每条给出规矩。调试过程本身（嫌疑链、对照实验 A/B/C、七种取证手段）已删，需要复盘时看 git 历史里的 M4B-WIP.md。
> M1~M3 的坑（`clobber_abi`、gas `.rept`、跳板页禁 PC 相对 call、手写堆的两个 bug）在 README 的里程碑表和 notebook 的 M1~M3 篇，这里不重复。

## 一、trap 与上下文切换

1. **trap 入口必须 4 字节对齐。** `stvec` 的低两位是模式位，入口地址没对齐时 QEMU 按 WARL 语义静默拒写，读回来还是旧值。M4b 的表象是"第二条 `csrw stvec` 被删了"，一度归因为 LLVM 把指令优化掉；release 反汇编证明两条指令都在。规矩：汇编入口加 `.align 2`。
2. **`asm!` 的 `options(nomem, nostack)` 与实际不符时，编译器可能折叠掉 CSR 写。** 这是 M4b 上篇的教训，和上一条是两回事，当时两个真因叠在一起误诊了一轮。规矩：写 CSR 的 `asm!` 用显式的 `lateout` 占位，或保守的 `options`。
3. **CSR 名是立即数。** 不能用寄存器泛型封装，`csrw a1, …` 这种形式非法，每个 CSR 手写一条指令。
4. **跳板用 `jr` 跳进处理函数时不写 `ra`。** Rust 函数 `ret` 会拿用户态留下的垃圾 `ra` 乱跳。规矩：用户态 handler 的结尾必须调 `trap_return()`，它不返回，经 `__restore` 和 `sret` 回用户态。
5. **TrapContext 的槽位要和汇编对上。** spawn 预存的 handler 必须是用户版 `trap_handler`，不能存 `trap_handler_k`；`__alltraps` 跳转前要把 `a0` 设成 cx 的地址。存错了的表象是 `ld a1, 0x128(a0)` 时 load fault，因为 `a0` 还是用户态 `x10` 的残值 0。
6. **`schedule()` 交出 CPU 之前要重新置位 `sstatus.SIE`。** 用户 trap 入口由硬件清 SIE，而 exit 和 kill 路径经 `schedule()`、`__switch` 回到调度器，不经过 `sret`。内核态"SIE=1"的约定在这里断链，空闲时的时钟中断全哑。
7. **stvec 在用户态和内核态之间的切换，收拢到 `__restore` 的尾段**（SIE=0 之后）。原先 `trap_return` 先写用户跳板，`set_kernel_entry` 再写内核入口，两者之间有竞态窗口。

## 二、内存与帧所有权

8. **`FrameTracker` 只能转移，不能复制。** ELF 装载循环里压进 `frames` 的是复制品，原件在循环结束时析构，帧被立刻回收，又被下一次分配复用，所有用户页挤进同一个物理帧；spawn 写 TrapContext 时把 ELF 首页覆盖成零。表象是 `sret` 之后 `illegal_instruction`，`tval=0`。规矩：`move` 原件。
9. **设备页和共享页不能进某个进程的 `frames`。** `FrameTracker` 析构等于归还帧分配器：设备页会被当成内存帧"归还"，共享页会在一端退出后让另一端的映射悬空。规矩：设备页用 `map_unowned`，共享帧由内核全局的 `SHARED_FRAMES` 托管。
10. **恒等映射只对真实存在的物理内存有效。** `map_id_range` 把用户栈的虚地址（`0xff0000..0x1000000`）映到了不存在的物理内存，RAM 从 `0x80000000` 开始。规矩：用户栈逐页分配帧。

## 三、调试方法

11. **GDB 读内存走当前 `satp` 的页表翻译。** `satp` 切到用户页表之后，GDB 读内核内存要么报 "Cannot access memory"，要么读到恰好命中的用户页。M4b 有好几轮"cx 页内容是垃圾""写入丢失"的判断都源于此。可信度从高到低：QEMU `-d int` / `-d exec` / `-d cpu` 日志（QEMU 内部产生，不经 gdbstub）> stdout 打印 > 寄存器 > GDB 读内存。在用户页表下读用户内存是可信的，翻译路径一致。
12. **旧构建的日志不能当当前代码的证据。** 872 万条 fault 的日志属于旧二进制，静态推理被它带偏了整轮；重跑 `-d int` 才发现第一个 trap 已经是用户入口处的 `illegal_instruction`。规矩：改完代码重新取日志。
13. **拿不到稳定断点时的两个手段。** 一是 `QEMU -S` 起步，由 gdb 完全控制执行流，逐步 continue 到故障前的最后一步。二是 watchpoint：`watch *(unsigned long*)addr` 监听具体的内存槽，一次就证明了"hello 的用户态从未成功 trap"。
14. **扫描法裁决无文档的寄存器。** 对候选寄存器区逐字写探针值再读回，找"粘住"的字，那就是真实寄存器的位置。文献互相矛盾又没有设备文档时，这是终审手段。M5b 用它裁决 PLIC 使能区的步长：在 `0x2000..0x22c0` 逐字写 bit10，只有 `0x2000` 和 `0x2080` 两簇粘住，步长 `0x80`。

## 四、中断与外设

15. **PLIC 的三个地址坑**（QEMU virt，教学线最贵的一段）。表中地址都相对 `PLIC_BASE = 0x0C00_0000`。

| 项 | 错误写法 | 实测症状 | 正确 |
| --- | --- | --- | --- |
| context 区基址 | `0x201000 + 0x2000 × ctx`，ctx1 落到 `0x203000`，错位页 | `uart_pending=1` 但 `sip.SEIP=0`；映射 `0x203000` 后访问 `0x201000` 时 store page fault，`stval=0xc201000` | `0x20_0000 + 0x1000 × ctx`，hart0 的 S 态 ctx1 在 `0x201000` |
| 使能区步长 | 文献两说 `0x80` 和 `0x100`，取了 `0x100`，写到不存在的 ctx2 | dump：`en@2080=0`、`en@2100=0`，写全丢 | `0x80`，ctx1 在 `0x2080`，扫描法实测裁决 |
| 内核地址空间映射 | 映射的页和实际访问的地址不同步 | load page fault，`scause=0xd`、`stval=0xc203000` | 映射 `0x0` / `0x1000` / `0x2000` / `0x201000` 四页 |

16. **没有 complete 的 claim 会被钉在 in-service。** QEMU 的 PLIC 对未完成的 claim 不再触发中断，"投递失败就先不 complete、等中断再来"永远等不到重试。
17. **complete 之后靠线电平重试会触发 trap 风暴。** FIFO 非空时 complete 之后线立即重新拉高，重断言比空闲线程取到消费者更快：36 万次 claim、0 次 dispatch。重试必须搬到可调度的上下文，也就是内核桥线程。
18. **桥线程也会被风暴饿死，投递失败时要屏蔽中断源。** 16 字节突发输入灌满信箱后，43 万次 forward、0 次消费，永久活锁。风暴每个周期只让出一条指令，"抢占保证订阅者拿到 CPU"的假设不成立。屏蔽期间电平触发的 pending 位照常锁存，不丢事件。现行规则见 decisions.md 的 T9。
19. **U 态读不了 `time`。** rustsbi 没有开 `mcounteren.time`，`csrr time` 在 U 态是非法指令，`stval=0xc0102573`。读时钟走 `GETTIME` syscall。非法指令（scause=2）要归进"杀进程、保内核"的列表。
20. **设备页的 U 态访问靠固件放行。** rustsbi 的 PMP 对 U 态访问 `0x1000_0000` 放行，这是 uartd 能直写 MMIO 的前提。换固件要先验证这一条。

## 五、并发与借用（单核）

21. **`RefCell` 的借用不能跨 `println!`，也不能跨任何可能被中断拉长的窗口。** 时钟中断可能在打印中途打响，`tick_preempt` 再次借用同一线程的 inner，触发 "already borrowed" panic。更一般的规矩（M4 起）：切换走之前必须释放所有 `RefMut`，否则被切走的线程还攥着自身 inner 的借用，别的路径唤醒它时会 panic。
22. **`CURRENT` 在出队时立刻设置**，要早于任何可能被中断拉长的窗口，比如 dispatch 的打印。否则中断里的 `current()` 会 panic "no current thread"。
23. **中断上下文永不阻塞。** 不用阻塞版的 `send`：`me` 参数在 idle 或中断窗口里的语义是坑，阻塞会污染"当前线程"的标记。

## 六、协议与身份

24. **单缓冲必须由回执门控。** 客户端 send 之后立刻覆写共享页，uartd 消费第一条时读到第二条的内容，badptr 首行丢失、次行重印。规矩：写方等 ACK 才复用缓冲。uartd 向 shell 投行时同样等 ACK。
25. **双向共用的页要分区。** 单页双向复用时，客户端的输出踩掉了 uartd 投来的行，灌入测试时 shell 读到的是自己刚写的提示符。规矩：前 2 KB 做 TX，后 2 KB 做 RX，静态分区，越界拒绝。
26. **等某一类消息时，收到的其他消息不能丢。** `uart_puts` 等回执的循环曾直接丢弃一切 seq 不符的消息，而 shell 的 ACK 通道是三合一信箱，`OP_RXLINE` 被吞之后 uartd 永久挂起、命令蒸发，灌入测试 3/3 复现。规矩：存进 stash，主循环优先取。
27. **同一端口的通道必须是同一个对象。** 内核 `main.rs` 自建一份，`spawn_client` 再建一份，两个通道地址不同（`0x802510f8` 和 `0x80259a88`），回执投进了没人收的那个。规矩：预建之后经参数注入同一个 `Arc`。
28. **内核宿主进程的 pid 固定为 0。** 宿主若走 pid 分配器会抢到 pid 1，把 uartd 和 shell 的协议常量（`hack(pid) = idx(pid − 1)`、`SHELL_PID = 2`）整体挤错位，表象是 ACK miss 和行投递 store fault。
29. **换算单位和累加单位写在同一行。** deadloop 实转 20 秒，预期 2 秒：ticks 除以 10⁴ 得到毫秒，却按 0.1 毫秒去加 deadline。

## 七、环境与工具

M4b 调试期间（2026-12-04 至 12-05）记录，构建相关的几条在 `7c80bcb` 核对过。

- 每个新 shell 先 `export PATH="$HOME/.cargo/bin:$PATH"`。
- 构建顺序：userapp 必须先于 kernel，内核用 `include_bytes!` 引用 userapp 的产物。`make build` 已经封装了这个顺序。
- kernel 和 userapp 分目录构建，各自的 `.cargo/config` 才生效，cargo config 是合并式的。
- 改了 `trap.S` 要确认真的重编了：cargo 增量按 mtime 判断，必要时 `touch src/main.rs` 强制。
- gdb batch 模式的断点命中和 printf 在这个环境里不稳定，用 `tools/gdb-trace-restore.sh` 的交互式两终端流程。脚本里写死的断点 `0x8020007e` 是 M4b 交接那次构建的 `__restore_user` 地址，之后代码有改动，用前要重取。
- QEMU 卡死时收尾：`pkill -9 -f "[q]emu-system-riscv64"`。
- 交接时立下的协作规矩：不碰 notebook 仓库的在途改动；code-reading 仓库的 main 不推送；每个结论带实测锚点，诚实记录失败与修正。
