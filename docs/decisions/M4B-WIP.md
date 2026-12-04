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
