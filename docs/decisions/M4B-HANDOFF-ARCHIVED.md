# starcore M4b 交接文档（用户态首跳链路 · 最后一关）
> **【已归档 2026-12-05】本案已破并收官：四 bug（stvec WARL 拒写/槽 36 接线错/帧双重所有权/用户栈幻影映射）+ SIE 断链，全数修复，三连验收 + 干净关机 + 时钟中断回归全绿。终局记录见同目录 M4B-WIP.md「破案终局」节；破案叙事见 notebook noting/starcore/ M4b 下篇。本文保留交接时点现场，供复盘调试方法论。**

> 接手窗口请先完整阅读本文，再按 §五 单步方案开工。预计工作量：交互式 GDB 裁决（30 分钟）+ 修复 + 三连验收 + 收官动作（合计约 2~3 小时）。

## 接手开场指令（可直接作为第一条消息）

```text
继续 starcore M4b 调试。先完整阅读 HANDOFF-M4B.md 与 docs/decisions/M4B-WIP.md，
理解卡点（用户态首跳链路无声卡死）、已排除项与嫌疑链，然后按 §五 单步方案开工：
交互式 GDB（tools/gdb-trace-restore.sh 流程）单步裁决跳板链路，修复后跑
hello/badptr/wildpage 三连验收，完成 M4b 收官动作（§六 清单）。
红线：不碰 notebook 仓库在途改动；starcore 笔记未提交由用户定。
```

## 一、项目与当前状态

| 项 | 内容 |
| --- | --- |
| 工程 | `/root/Project/Work-main/starcore`（Rust + 微内核 + RISC-V 自研内核，本地 master 分支，未推远端） |
| 里程碑 | M0~M4a **全绿收官**（M4a 提交 7bc8829）；**M4b 上半场基建 100% 完成，卡在最后一关** |
| 配套 | notebook `noting/starcore/` 12 篇笔记（设计主线/巡礼/世界观七篇/M1~M4b 实录）；rCore 精读 os-study 9 篇 |
| 决策 | ADR 齐备：docs/decisions/（T1~T6 + D0~D1 全部拍板，无待决项） |
| 调试文档 | `docs/decisions/M4B-WIP.md`（嫌疑链/实验记录/取证方法——**与本文互补，必读**） |

## 二、M4b 已完成部分（不要重做）

- **AddressSpace::new_user**（mm/memory_set.rs）：ELF 装载（U 位谎言地址 0x80400000）+ 用户栈（0x1000000）+ TrapContext 页（TRAMPOLINE-PAGE_SIZE 恒等 VA）+ 跳板页恒等映射
- **spawn_user 四步**（task/process.rs）：建壳 → 主线程（内核栈 + TrapContext 预存 kernel_satp/kernel_sp/trap_handler 三值）→ 能力注入（M4b 空）→ 点火
- **双跳板 trap.S**：`__alltraps`（用户版：sscratch 换栈到 cx 页 + 全量保存 + 读预存三值 + 切 satp + **jr t1 绝对跳**）/ `__alltraps_k`（内核版：sscratch=handler jalr——M2 纪律）/ `__restore_user`（s0/s1 参数协议入口）
- **syscall.rs**：write（**用户 AS 翻译 Option 化**——欠账⑤原生防御）/ exit / getpid
- **userapp crate**：userlib（ecall 包装/panic）+ hello/badptr/wildpage 三应用 + 独立构建（userapp/.cargo + src/linker.ld @0x80400000）
- **构建分离**：kernel 与 userapp 各自 .cargo（cargo config 是合并式的——分目录构建是唯一解）+ kernel build.rs（CARGO_MANIFEST_DIR 绝对路径注入 linker）

**实测已过**：spawn 三进程四值全对（cx.ra=0x8020007e=__restore_user ✓ trap_cx_pa ✓ user_satp ✓）；dispatch 正常进入。

## 三、卡点（核心）

### 现象
dispatch tid=0（hello）→ **无声卡死**。QEMU -d int（1.32GB 日志）铁证：
```text
trap1: cause=9 (S态ecall) epc=0x80202e04   ← timer::init 的 set_timer（正常陷入 M 态）
trap2: exec_page_fault epc=0x0             ← ★死点：取指跳 0x0
trap3+: exec_page_fault @0xfffffffffffff010 ×872 万（高半区自锁）
```
- stdout 证据：[timer] armed（set_timer **之后**的打印）已出现 → **死点在 timer::init 之后、hello 首次输出之前**
- [sched] dispatch 打印 stvec=高半区（0xfffffffffffff010）——**stvec 写蒸发实锤**（详见 §四）

### 已排除（不要重查）
| 假设 | 排除方式 |
| --- | --- |
| rustsbi mret/mepc 管理 | 实验 B：timer::init 前置到 satp=0 阶段（set_timer 同环境）→ fault 模式不变 |
| set_timer/时钟因果 | 实验 C：完全移除 set_timer → fault 模式不变 |
| init_trampoline 毒源行 | 实验 A：注释高半区 set_stvec → 无效 |
| ELF 解析错误 | python 手工解析 hello ELF：entry/段全部正常 |

### 已修复（已入码，勿回退）
| bug | 修复 |
| --- | --- |
| **帧所有权泄漏（全案根因之一）**：new_user 的 frame_alloc FrameTracker 为局部变量 → 循环内 Drop → 帧立即归还 → 被后续分配复用覆盖 → 用户 ELF 数据/TrapContext 页全部损坏 | MemorySet.frames: Vec<FrameTracker> 持有全部帧（cx 页 + ELF 段页） |
| cx.ra 语义错改（曾指向 __restore 直接地址——垃圾参数） | trap_return_symbol → __restore_user（s0/s1 参数协议） |
| __restore 缺 stvec 维护 | 已加 `la t2, __alltraps; csrw stvec, t2`（la PC 相对 = 恒等 VA，因 __restore 链接地址在恒等映射页内） |

### 剩余嫌疑链（按优先级）
1. **__restore 尾段**（csrw sstatus/sepc → ld x1..x31 → ld sp, 2*8(sp) → sret）的执行/取指链——GDB 单步直接裁决
2. **sret 后用户态首指令**（entry=0x80400000）——ELF 数据装载正确性未独立验证（可用 GDB `x/4xb 0x80400000` 对照 ELF 文件字节）
3. **sscratch 双值维护窗口**（用户态 sscratch=cx_va ✓ 已验证；内核态 sscratch=handler ✓ set_kernel_entry 维护）

### ⚠️ 调试陷阱（血泪，必读）
- **GDB 内存读取走当前 satp 翻译**——用户态卡死现场读内核内存（cx 页/根表/IDLE_CX）全部走用户页表翻译 → "Cannot access"或垃圾——**此前数轮"cx 页内容垃圾/写入丢失"的判断部分源于此**。可信度分级：-d int/-d exec/-d cpu（QEMU 内部）> stdout 打印 > GDB 寄存器 > GDB 内存读取
- **CSR 写可能被 LLVM 蒸发**（两次实证：options(nomem,nostack) 撒谎、LTO 内联折叠）——终结方案：显式 lateout 占位（`lateout("t0") _`）+ 多 CSR 合并单 asm 块
- **M3 结论修正**：M3/M4b 的"跳板路径"此前从未真正生效（stvec 写蒸发）——时钟中断一直走 init_phys 物理直指（恒等映射恰好可用）。M3 笔记结论待降级修正

## 四、环境备忘（全是踩过的坑）

```bash
export PATH="$HOME/.cargo/bin:$PATH"        # 每个 shell 必需
# 构建（userapp 必须先于 kernel——include_bytes 依赖）：
make build
# 运行（30 秒内 dispatch 后卡死可复现）：
make run
# 收尸：pkill -9 -f "[q]emu-system-riscv64"
# 工具：rustc stable(=1.100.1) / QEMU 8.2.2 / gdb-multiarch / rust-objdump
```

- kernel 与 userapp **分目录构建**（cd kernel / cd userapp——各自 .cargo/config 生效）；产物均在**根 target**（workspace member 例外：userapp 独立 workspace → userapp/target）
- gdb batch 的断点命中/printf 在此环境不稳定——**用 tools/gdb-trace-restore.sh 的交互式两终端流程**
- QEMU -d int/-d exec/-d cpu 日志（/tmp/）是可信取证源；GDB 内存读取不可信（用户页表翻译陷阱）
- 每次改动 trap.S 后必须确认重编（cargo 增量检查 mtime；touch src/main.rs 强制）

## 五、单步方案（开工第一步）

**交互式两终端**（tools/gdb-trace-restore.sh 已脚本化）：
- 终端 1：`cd kernel && qemu-system-riscv64 -machine virt -serial stdio -display none -bios ../bootloader/rustsbi-qemu.bin -device loader,file=target/riscv64gc-unknown-none-elf/release/kernel.bin,addr=0x80200000 -s`
- 终端 2：`bash tools/gdb-trace-restore.sh`（断点 0x8020007e=__restore_user 入口 → 读 s0/s1 → stepi 逐条跟 csrw satp/sfence/sscratch/mv sp/恢复序列/sret）
- **裁决点**：sret 后用户态 PC=entry=0x80400000？（是→跳嫌疑 2；否→嫌疑 1）
- 备选：QEMU `-d int` + `-d exec,nochain` 组合（batch 可用，已验证）

**嫌疑 2 的独立验证（不依赖 GDB）**：GDB 用户页表态 `x/4xb 0x80400000` 对照 ELF 文件偏移 0x1000 起的字节（hello 的 .text 首页）——**在 satp=用户态时读用户内存是可信的**（翻译路径一致）。

## 六、M4b 收官动作清单（修复后依次执行）

1. hello 输出 `hello from userland` → exit(0) → idle 接管
2. badptr：恶意指针 → `returned -1` → **欠账⑤攻击重放闭环**（对照 rCore ch1~ch8 时代 unwrap 陪葬）
3. wildpage：U 态摸内核 → `user fault — killed (kernel alive)` → **爆炸半径收缩验证**
4. 全部退出 → idle `all user processes exited — shutdown` → EXIT=0
5. **收官动作**：
   - set_timer 恢复（timer.rs 去注释——跳板修好后时钟中断回归）
   - M4b 笔记下半场（noting/starcore/）+ 跳板链路破案全文
   - README 里程碑表 M4b ✅
   - M3 笔记"跳板路径恢复"结论降级修正（stvec 写蒸发发现）
   - starcore 提交（含 HANDOFF 归档）

## 七、红线

- 不碰 notebook 仓库在途改动（misc/rewrite/archive 等用户文件）
- starcore 与 notebook 的笔记未提交由用户定
- code-reading 仓库 main 勿推送
- 每个结论带实测锚点（os-study 方法论）——诚实记录失败与修正
