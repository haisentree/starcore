# M4b WIP 断点记录（2026-12-04 深夜）

## 已完成（提交 585d8f1 + 本轮 debug 提交）
KERNEL_SPACE 全局恢复 / 手写 ELF64 解析器 / AddressSpace::new_user（ELF U 位+栈+cx 页+跳板恒等映射）/
spawn_user 四步 / 双跳板 trap.S（用户版 sscratch 换栈+预存三值+jr 绝对跳）/ syscall.rs（write 翻译
Option 化+exit——欠账⑤边界）/ userapp crate（hello/badptr/wildpage）/ 构建分离（各自 .cargo + build.rs）

## 实测状态
spawn pid1~3 **成功**（四值全对：cx.ra/trap_cx_pa/user_satp 均合法）；首次调度进用户态后**无声卡死**。

## 卡点收窄（GDB 三轮取证）
- 现场：PC=恒等跳板 __alltraps、satp=0、sscratch=0、sp=8、stvec=恒等跳板、sie=STIE
- 嫌疑链（按置信度）：
  1. trap_handler（用户版）返回路径缺 trap_return 调用——跳板 jr 不写 ra，handler ret 用用户态垃圾 ra 乱跳；
  2. CSR 写蒸发两次实证（set_kernel_entry 的 stvec/sscratch 读回仍为初值）——已尝试 options 移除+合并 asm 块，
     合并后现场未复测；
  3. 恒等跳板方案与 rCore 高半区方案的取指时序差异待对照。
## 下一步方案
GDB **交互式**单步（batch 断点未命中原因待查——trap_return 是 #[unsafe(no_mangle)] pub fn，符号应存在）；
或改用 QEMU -d int,in_asm 日志对照。修复后：hello 输出 → badptr 攻击重放（-1）→ wildpage 被杀内核存活 → M4b 收官。

## 2026-12-05 终轮取证（QEMU -d int 1.32GB 完整日志）
**决定性时间线**（int3.log，872 万 trap 全量分析）：
- line1: cause=9 (SEnvCall) epc=0x80202e04 = timer::init 的 set_timer（SBI TIME 扩展）✓ 正常陷入 M 态
- line2: exec_page_fault epc=**0x0** ← SBI ecall 返回后 S 态取指跳了 0x0（rustsbi mret 目标=0 的嫌疑）
- line3+: exec_page_fault @0xfffffffffffff010 ×872 万（stvec=高半区自锁，因 fault 循环中 .text 被写坏）
- stdout 证据：[timer] armed（set_timer 后的打印）已出现 → set_timer 本身返回过，死点在返回后的极短窗口

**收束判断**：batch gdb 断点（0x8020007e）未命中 + printf 语法问题 + QEMU stdio 后台稳定性，非交互环境
无法完成交互式单步。**下一步开工即：交互式 GDB（tools/gdb-trace-restore.sh）单步 set_timer ecall 返回
的 3~5 条指令，rustsbi mret 目标当场现形**——嫌疑：rustsbi 0.2.0-alpha.2 在 SV39 激活状态下的 mepc
管理缺陷（ch3 同款 rustsbi 正常系因当时 satp=0）——修复候选：改用 M3 前置 set_timer（页表激活前
挂首闹钟）或升级 rustsbi 或手写 SBI STIP 直调。

## 2026-12-05 对照实验 C（终极裁决）
**实验**：完全移除 set_timer（时钟中断消失）→ **fault 模式不变**（exec@0x0 → 高半区自锁）
**裁决**：rustsbi mret 嫌疑排除；set_timer/时钟因果排除。**死点确认为用户态首跳链路本身**：
dispatch → __restore_user → __restore（satp 切用户 ✓ sscratch=cx_pa ✓）→ sret → 用户 hello._start
→ 跳 0x0（exec fault @0x0）→ 高半区自锁。**断链点在"用户态首跳 stvec/跳板的取指链"**。

## 已用尽的调试手段（7 种）
fault dump / GDB attach / GDB 内存链直读 / rustc JSON 诊断 / 双点 CSR 读证 /
QEMU -d int 全量日志（×2）/ QEMU -d exec 与 -d cpu
**剩余手段**：交互式 GDB 单步（tools/gdb-trace-restore.sh）或 -d in_asm 指令流对照——
需可交互环境（batch 模式断点命中/连接稳定性受限）。

## 复现最小步骤
make run → spawn 三进程 → dispatch tid=0 → 卡死（int 日志 line1 = exec fault @0x0）

## 2026-12-05 终极发现：GDB 内存访问的页表翻译陷阱（矛盾总根源）
**手工页表遍历实锤**：satp=用户页表（hello）时，GDB 读内核根表帧 0x802a8010 →
"Cannot access memory"——**gdbstub 的内存读取走当前 satp 翻译**——内核数据在用户
页表无映射 → GDB 读到的"cx 页内容"等所有内核内存 dump **全部不可信**（部分读走
用户映射恰好命中、部分 Cannot access）——**此前数轮"spawn 写入丢失/cx 页垃圾"
的判断全部需要按此重新审视**。

**可信证据清单**（不受影响）：
- -d int/-d exec/-d cpu（QEMU 内部日志，非 gdbstub）✓ 全部可信
- stdout 打印 ✓ 可信
- 寄存器（CPU 状态）✓ 可信

**正确的下一步**（单页表可读窗口取证）：
satp=内核页表时 attach（内核态死循环窗口：satp=kernel、PC=高半区 fault——**内核
页表也无高半区映射 → 同样取指循环**——CPU 永不在内核页表态稳定停住——**唯一窗口
=QEMU -S 起步后单步跑（-S + gdb 完全控制执行流，逐步 continue 到 fault 前最后一步）**：
gdb -S 模式：连接后单步驱动整个 boot+spawn 流程，在 __restore 前设观察点
（watch *(unsigned long*)0x802ad108）捕获"cx 页被谁覆盖"——**watchpoint 是终极武器**。

## 2026-12-05 Watchpoint 终极取证（decisive）
**watch *(unsigned long*)0x802ad108（cx 页 sepc 槽）全程监听**：
- 唯一命中：spawn_user 写 sepc=0x80400000 ✓（pc=0x802026a6 in spawn_user）
- **此后零命中**——__alltraps 的 trap 保存写从未发生 = **hello 用户态从未成功 trap**
- **死锁定位收窄**：trap_return → __restore → sret → 用户 _start → ecall 的链路中，
  在"用户态第一个 ecall"之前就死锁——嫌疑收窄至：
  a) __restore 的 csrw satp 切用户页表后，取指/数据访问 fault（恒等跳板/cx 页映射验证过存在，
     但【la t2, __alltraps 的 PC 相对计算】在用户页表下算出的值待验）
  b) sret 后用户态 stvec 未正确设置（__restore 汇编的 csrw stvec, t2 生效性待验）
  c) 用户态第一条指令 fault 且 fault 跳 stvec（恒等跳板）→ 跳板页 fault 递归
- **下轮第一工具**：QEMU -d exec 重跑当前版（看死循环执行块的新地址——
  旧版循环在 spawn_user ELF 拷贝 0x80200554，当前版若不同即新线索）

## 2026-12-05 破案终局（M4b 收官）——四 bug 全部落码，三连验收全绿
**破案转折**：新跑一轮 `-d int` 发现日志与旧版**完全不同**——trap1 是
`illegal_instruction @0x80400000 tval=0x0`：**sret→用户入口其实成功了**，
死的是入口页内容（全零）。此前 872 万 fault 的旧日志属于旧二进制，静态推理
长期被它带偏。教训：**跨构建版本的日志不能当当前代码的证据**。

**四 bug（按杀伤顺序）**：
1. **stvec WARL 拒写（"CSR 写蒸发"真凶，LLVM 论被推翻）**：`__alltraps_k`
   链接在 0x802000ea（低 2 位=10b 保留 mode），QEMU 对 csrw stvec 拒写保原值
   → 内核态 stvec 停在高半区 0xfffffffffffff010。反汇编铁证：两条 csrw 都在
   且顺序正确，"蒸发"的不是指令是【写入效果】。修复：trap.S `.align 2`。
   实测：boot 打印 stvec=0x802000ec=__alltraps_k ✓
2. **槽 36 接线错**：spawn 预存的是 trap_handler_k 地址，用户版 __alltraps
   jr 过去后 a0=用户 x10 残值(0)，`ld a1,0x128(a0)` → load fault @0x128
   （=CX_SCAUSE 偏移，-d int epc=0x8020069c 铁证）。修复：__alltraps 设
   a0=cx_va + 槽 36 改存用户态 trap_handler。
3. **帧双重所有权**：new_user ELF 循环 push 的 FrameTracker 是复制品，原始
   tracker 循环内 Drop → frame_dealloc → recycled-first 立即复用 → 所有用户
   页挤同一物理帧，spawn 的 cx 预存写覆盖 ELF 首页 → 入口指令全零
   （illegal@0x80400000 tval=0 铁证）。修复：move 原始 tracker。
4. **用户栈幻影映射**：map_id_range 恒等映射把 VA 0xff0000..0x1000000 映到
   不存在的物理内存（RAM 起点 0x80000000）。修复：逐页分配帧。
5. （修复后新现）**SIE 断链**：用户 trap 入口硬件清 SIE，exit/kill 经
   schedule()→__switch 交还不经 sret → 内核态 SIE=1 约定断链 → idle 时钟
   中断全哑（宽限窗口 S-timer=0 实测）。修复：schedule() 前 csrs sstatus,2。

**附带修正（诚实记录）**：
- "LLVM 蒸发论"（M4b 上篇坑 1、HANDOFF 嫌疑链）被反汇编推翻——历史上的
  options(nomem,nostack) 教训仍然成立，但本案两真因叠加造成误诊链。
- "M3/M4b 跳板路径从未真正生效"降级修正：M3 单跳板时代 stvec 写合法且生效，
  该结论只对 M4b 双跳板时代的 misaligned __alltraps_k 成立。
- GDB 内存翻译陷阱结论保留（gdbstub 走当前 satp 翻译，仍为有效教训）。

**验收终局**（2026-12-05，-d int + stdout 双源）：
- hello 输出 → exit code=0 ✓；badptr 恶意指针 → -1 → "kernel alive" ✓（欠账⑤闭环）
- wildpage U 位攻击 → scause=0xd stval=0x80200000 → killed (kernel alive) ✓（爆炸半径收缩）
- 全退 → idle "all user processes exited — shutdown" → **QEMU EXIT=0** ✓
- set_timer 恢复，宽限窗口 1.1s 内 **105 次 s_timer @ epc=__alltraps_k** ✓（中断回归，
  全日志同步异常仅 wildpage 预期的 1 次 load fault）
- 提交：见 git log（M4b 收官提交）；HANDOFF-M4B.md 归档至 docs/decisions/
