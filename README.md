# starcore

**Rust + 微内核 + RISC-V 的自研内核系统。** 一颗从最小集合长起来的星核：内核只保留"任务、IPC、内存"三原语，驱动、文件系统、网络全部用户态化。

> 本仓库是工程主体；理论基础在 [notebook](../notebook) 仓库 `noting/os-study/`（rCore-Tutorial-v3 ch1~ch9 精读九篇，全部完结）；逐行参照实现在 [code-reading](../code-reading) 仓库 `rcore-ch1`~`rcore-ch9` 分支。

## 一、起步

### 1. 介绍

**starcore 是一个 Rust + 微内核 + RISC-V RV64 的自研教学内核。** 设计哲学是"内核只留最小集合"（以 seL4 为标尺）：内核只保留**任务、IPC、内存**三个原语，驱动、文件系统、网络全部拆到用户态进程。

| 关键点 | 说明 |
| --- | --- |
| 语言/架构 | Rust（no_std 内核）+ RISC-V RV64（QEMU virt 机型起步，单核） |
| 当前进度 | **M5b-2 最小系统闭环** ✅：shell + sys_spawn + uartd 行服务 + 最小收尸 + PLIC 中断桥；内核只剩调度/IPC/mm/trap/irq 桥五个原语面，应用全部用户态按需创建（详见 §四 路线图） |
| 方法论 | 每个里程碑带实测锚点（GDB/QEMU -d/对照实验），设计决策写成 ADR，追加到 `docs/decisions.md`（详见 §八 工作流） |
| 工具链 | rustc 1.100.1（`rust-toolchain.toml` 钉定）、QEMU 8.2.2、RustSBI 固件引导、gdb-multiarch 调试（实测版本见 §七） |

### 2. 目录介绍

```text
starcore/
├── Makefile               # 构建入口：build / run / disasm / clean / env
├── rust-toolchain.toml    # 工具链钉定（stable 1.100.1 + rust-src + llvm-tools）
├── .cargo/config.toml     # 仓库级 target：riscv64gc-unknown-none-elf
│
├── kernel/                # ★ 内核本体（no_std crate，链接到 0x80200000）
│   ├── src/main.rs        #   内核入口与初始化主线
│   ├── src/boot/          #   启动与内存布局（平台专属物）
│   │   ├── entry.asm      #     入口汇编（栈设置 → rust_main）
│   │   └── linker.ld      #     链接脚本：内核基址 0x80200000
│   ├── src/caps.rs        #   capability 权限模型（句柄/配额）
│   ├── src/ipc.rs         #   同步 IPC（rendezvous 消息传递）
│   ├── src/task/          #   任务子系统：线程/进程/调度器/__switch 上下文切换
│   ├── src/mm/            #   内存管理：SV39 页表/物理帧分配/地址空间/内核堆/ELF 解析
│   ├── src/trap/          #   陷入处理：trap.S 双跳板 + 内核 trap handler
│   ├── src/irq.rs         #   irq 桥：PLIC 查表发消息（中断 → 用户态驱动）
│   ├── src/syscall.rs     #   syscall 边界（带恶意指针防御）
│   └── src/…              #   uart/console/sbi/timer/sync/lang_items
│
├── userapp/               # ★ 用户态程序 crate（独立链接脚本，独立页表加载）
│   ├── src/bin/shell.rs   #   shell 进程：六命令剧本（spawn 按需创建应用）
│   ├── src/bin/uartd.rs   #   串口驱动服务（U 态直写 MMIO + 行组装 + ACK 门控）
│   ├── src/bin/hello.rs   #   经 IPC 输出 hello
│   ├── src/bin/badptr.rs  #   恶意指针攻击样本 → 应被 syscall 拒绝（-1）
│   ├── src/bin/wildpage.rs#   U 位页攻击样本 → 应被 fault-killed
│   ├── src/bin/deadloop.rs#   死循环样本 → 应被时间片抢占
│   └── src/lib.rs         #   用户态运行时（syscall 封装，libc 替代）
│
├── bootloader/
│   └── rustsbi-qemu.bin   # SBI 固件（D1-a 路线：固件跑 M 态，内核跑 S 态）
│
├── tools/
│   └── gdb-trace-restore.sh  # GDB 单步取证脚本（断在 __restore_user 跳板链路）
│
└── docs/                  # 设计笔记与 ADR 决策记录
    ├── design.md          #   定位（D0）+ 架构分层纪律 + 借鉴清单
    ├── decisions.md       #   决策记录：D1 + T1~T10 + 欠账清单
    └── lessons.md         #   踩坑记录：trap / 内存 / 调试 / 中断 / 并发 / 协议
```

### 3. 运行

**环境准备（一次性）：**

```bash
make env    # 自动安装 riscv64gc-unknown-none-elf target + cargo-binutils
# 每个新 shell 会话：
export PATH="$HOME/.cargo/bin:$PATH"
```

**编译与链接（一条命令完成）：**

```bash
make build
```

流程分解：编译 userapp 六个应用 → 编译 kernel（按 `kernel/src/boot/linker.ld` 链接为 ELF）→ `rust-objcopy` 剥离成裸二进制 `kernel.bin`（供 QEMU 直载）。

**运行：**

```bash
make run
```

等价于：

```bash
qemu-system-riscv64 -machine virt -serial stdio -display none \
    -bios bootloader/rustsbi-qemu.bin \
    -device loader,file=kernel.bin,addr=0x80200000
```

- RustSBI 先启动（M 态），再把 `kernel.bin` 装载到物理地址 `0x80200000` 跳入内核（S 态）
- `-serial stdio`：终端即串口——**敲入的字符经 UART RX 中断 → irq 桥 → uartd 行服务 → shell**，输出原路返回
- shell 可用命令：`hello`（IPC 输出）、`badptr`/`wildpage`（攻击样本，应被防御/击杀）、`deadloop`（验证抢占）、`foo`（unknown 提示）、`exit`（干净关机，EXIT=0）

**调试（GDB 两终端法）：**

```bash
# 终端 1：QEMU 加 -s 开 gdbstub（监听 localhost:1234）
cd kernel && qemu-system-riscv64 -machine virt -serial stdio -display none \
    -bios ../bootloader/rustsbi-qemu.bin \
    -device loader,file=target/riscv64gc-unknown-none-elf/release/kernel.bin,addr=0x80200000 -s

# 终端 2：一键断点单步
bash tools/gdb-trace-restore.sh
```

> 必须用 `gdb-multiarch`（原生 gdb 不支持 RISC-V）。

**辅助与收尾：**

```bash
make disasm    # 反汇编内核（源码交错），less 查看
make clean     # cargo clean
pkill -9 -f "[q]emu-system-riscv64"   # QEMU 卡死时强制收尾
```

## 二、目标与非目标

| 目标 ✅ | 非目标 ❌ |
| --- | --- |
| Rust 编写（no_std 内核 + 用户态服务） | 追求生产可用/全 POSIX 兼容 |
| 微内核架构：驱动/FS/网络出核 | 大一统内核（monolithic） |
| RISC-V RV64（QEMU virt 起步） | 多架构 |
| 每个里程碑带实测锚点（GDB/QEMU -d/对照实验） | 写完再说 |
| 学习与探索：理解每一条设计决策的 why | 跟风堆特性 |

**微内核的"小"以 seL4 为标尺**：内核 = IPC + 调度 + 基本内存管理，其余皆是用户进程。

## 三、对照组（站在谁的肩膀上）

| 项目 | 学什么 | 差异点 |
| --- | --- | --- |
| [Redox](https://gitlab.redox-os.org/redox-os/redox) | **首要对照**：最成熟的 Rust 微内核——scheme 抽象、驱动用户态化、URL 资源命名 | Redox 面向通用 OS（x86 主战场、功能广度）；starcore 的差异化轴见 `docs/design.md`（D0：教学线主轴 + RISC-V-native + 类型系统能力探索） |
| seL4 | 内核最小集合的标尺：capability 权限模型、同步 IPC | seL4 有形式化验证；starcore 取其架构不取其严格性 |
| MINIX3 | 容错思想：驱动崩溃自动重启 | |
| rCore-Tutorial-v3 | 宏内核教学基线（九篇精读的经验来源）——**很多东西先抄它再拆它** | rCore 是宏内核：所有服务在内核态，starcore 要拆出去 |

## 四、里程碑路线图

| 里程碑 | 内容 | 对应精读经验 | 状态 |
| --- | --- | --- | --- |
| **M0** | 仓库骨架：蓝图/工具链/布局规划 | — | ✅ 本期 |
| **M1** | 内核第一条指令 + UART 输出（起点形态见 §五 决策 D1） | ch1 裸机/rustsbi 两条路都趟过 | ✅ 2026-12-04（提交 3c2d8f1：MMIO 直写 UART + SRST 关机，三连踩坑实录见 notebook M1 篇） |
| **M2** | Trap + 时钟中断 + 协作调度 | ch2/ch3（__switch/时间片） | ✅ 2026-12-04（提交 fbd97cd：trap 全量保存 + 100Hz 时钟穿插 + 三执行流协作 10 轮；clobber_abi 幽灵 fault 教训见 notebook M2 篇） |
| **M3** | 物理帧分配 + SV39 页表 + 内核隔离 | ch4（FrameTracker RAII/恒等映射/跳板） | ✅ 2026-12-04（提交 048f015：FrameTracker/SV39/跳板双映射+sscratch 绝对跳纪律/欠账⑤原生防御三项翻译验证全过；手写堆两 bug GDB 取证实录见 notebook M3 篇） |
| **M4** | ★**微内核分水岭**：任务（线程）+ IPC（同步消息传递）+ 基本内存管理三原语定型 | ch5/ch8（TCB/调度/睡眠唤醒） | ✅ 2026-12-04（提交 7bc8829：caps/ipc/task 三原语落地 + T2~T6 五份 ADR；rendezvous 三轮/伪造句柄失效/配额 DoS closed 全绿——notebook M4 篇） |
| **M4b** | 用户态进程：独立页表（new_user/spawn_user 四步）+ 双跳板 trap.S + syscall 边界（欠账⑤原生防御）+ userapp 三应用 | ch2+ch4 合体（加载器/地址空间/跳板） | ✅ 2026-12-05（hello 输出→exit 0；badptr 恶意指针→-1 内核无恙；wildpage U 位攻击→user fault 被杀内核存活；全退→idle 干净关机 EXIT=0；时钟中断回归实测 105 次 s_timer 走 __alltraps_k。无声卡死破案四 bug——stvec WARL 拒写/槽 36 接线错/帧双重所有权/用户栈幻影映射，全文见 notebook M4b 下篇） |
| **M5a** | **驱动出核前半**：S1 抢占（T7 二期：tick_preempt 20ms 时间片，死循环不饿死邻居）+ UART 服务化（spawn 能力注入第③步首次点亮：UART 页无主映射 U\|RW / 共享通信页 / req+ACK 双 channel 回执协议）+ T6 配额强制（spawn 期批量 charge，拒绝演示）+ 杀服务实验 | ch2+ch9 前半（时间片/写路径忙等） | ✅ 2026-12-05（uartd U 态直写 MMIO banner；hello 经 IPC 输出零拷贝；deadloop 2s 生还 110 次 dispatch 抢占风暴；badptr 攻击 -1/wildpage fault-killed 回归不变；杀服务场景 B：EXIT=124 内核 24 次 timer 心跳——T8 ADR 四 bug 实锤：U 态 rdtime 非法/CURRENT 竞态/借用跨打印/单缓冲竞态→回执协议） |
| **M5b-1** | irq 桥原语（T9 ADR）：PLIC 初始化 + 查表发消息（try_send 非阻塞）+ uartd 读路径中断化 | ch9 前半（串口中断） | ✅ 2026-12-05（stdin 注入经 RX 中断回显实测；PLIC 地址三课见 `docs/lessons.md`） |
| **M5b-2** | ★**最小系统闭环**（T10 ADR）：sys_spawn（spawn 编排收拢为 spawn_client 单路径）+ uartd 行服务（行组装+ACK 门控）+ 最小收尸（OP_CHILD_EXIT 直达）+ shell 进程 + irq 桥线程化（trap 风暴翻案）+ 内核宿主 pid=0 | ch7 前半（shell 自举感） | ✅ 2026-12-05（六命令剧本全过 EXIT=0：hello/badptr/wildpage/deadloop 按需 spawn+收尸、foo unknown、exit 关灯；杀服务场景 B EXIT=124 语义保持。内核只剩调度/IPC/mm/trap/irq 桥五原语面，应用全部用户态按需创建） |
| **M5c** | 驱动出核收尾：virtio-blk 块驱动 + 复活协议（reincarnation/超时 + 桥摘表）+ S2 优先级+PI（T7 三期）+ services/ 独立 crate（T1）+ VMO/句柄随行 | ch9 后半（中断驱动 IO） | ⬜（欠账清单见 `docs/decisions.md` 末节） |
| **M6** | 文件系统作为用户态服务（easy-fs 的教训：无锁并发债不再犯） | ch6（五层结构） | ⬜ |
| **M7** | POSIX 兼容层 / 跑起真实程序（argv/重定向/动态程序） | ch7（argv/重定向） | ◐ shell 自举感已由 M5b-2 提前兑现（烤内核应用表）；argv/重定向待块设备+FS |

**风险预登记**（来自 rCore 的三条前车之鉴）：①IO 睡眠化前先给上层加锁（rCore ch9 的 Inode::find 挂死）；②恶意指针防御从第一天做（translated_* unwrap 五次欠账的教训）；③每章结束跑全量回归并审计"预期失败"清单（usertests 三个假失败的教训）。

## 五、待定架构决策（M1~M4 开工时定，先留白）

| # | 决策 | 选项 | 倾向 |
| --- | --- | --- | --- |
| D0 | **项目定位/差异化轴** | 见 `docs/design.md`：学习→教学线(E)+RISC-V-native(A)+类型能力(C)/async IPC(D)组合 vs 纯学习 | 主轴 E + 副轴 A，M1 前拍板 |
| --- | --- | --- | --- |
| D1 | M1 起点形态 | a. RustSBI 引导（内核 S 态 0x80200000，ecall 拿固件服务）/ b. 裸机 `-bios none` 全自主（自定 M/S 边界） | a 起步快衔接经验；b 更彻底——**可 a 起步、把"自研 SBI"列为 M5+ 里程碑** |
| D2 | IPC 形态 | 同步 rendezvous（seL4 式，端点即对象）/ 异步端口（Mach 式） | 同步优先（简单、可推理） |
| D3 | 权限模型 | capability table / 简化 fd-style 权限位 | M4 前调研 seL4 手册后定 |
| D4 | 单核还是直接 -smp | 单核先行（UPSafeCell 类工具）/ 直接多核（spinlock + 内存序） | 单核先行，多核列为独立里程碑（这是 rCore 没教的最大盲区，届时参考 xv6-riscv locks lab） |
| D5 | 异步执行器 | 内核内自研 executor / 引入现有库 | 远期；与 ch8 协程对照经验衔接 |

## 六、仓库布局规划（M1 起逐步成形）

```text
starcore/
├── README.md              # 本文件：蓝图与决策记录
├── rust-toolchain.toml    # 工具链钉定（1.100.1）
├── .cargo/config.toml     # target 与编译参数（M1 启用）
├── kernel/                # 内核本体（微内核三原语）——M1 建 crate
├── services/              # 用户态服务（驱动/FS/网络）——M5 起
├── userlib/               # 用户态运行时库（syscall 封装/libc 替代）——M4 建
├── docs/                  # 设计笔记与决策记录（ADR）
└── tools/                 # 构建/调试辅助（xtask 候选）
```

## 七、工具链与环境（实测版本）

| 组件 | 版本 | 备注 |
| --- | --- | --- |
| rustc | 1.100.1（rust-toolchain.toml 钉定） | target `riscv64gc-unknown-none-elf` |
| QEMU | 8.2.2 | `qemu-system-riscv64` |
| 调试 | gdb-multiarch | 原生 gdb 不支持 RISC-V；batch 断点法（GDB 三坑：mtime 观察者效应/printf %#x 截断/压缩指令断点） |
| objcopy/objdump | rust-objcopy / rust-objdump | cargo-binutils |
| SBI（若走 D1-a） | rustsbi-qemu.bin | 从 code-reading 仓库同款获取 |

> 环境备忘：每个 shell 会话 `export PATH="$HOME/.cargo/bin:$PATH"`；QEMU 收尾用 `pkill -9 -f "[q]emu-system-riscv64"`；GitHub 间歇阻断时 fetch 走 `https://gh-proxy.com/https://github.com/...`。

## 八、里程碑工作流（沿用 os-study 九章验证过的流水线）

每里程碑四步：**基线设计 → 实现与首跑 → 解剖实测（带锚点）→ 笔记回档**。设计笔记放 `docs/`（决策追加到 `docs/decisions.md`，踩坑追加到 `docs/lessons.md`），验证性实验的对照代码进本仓库独立分支（`starcore-exp/<主题>`），学习笔记仍归 notebook 仓库。
