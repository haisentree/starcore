# starcore M4b 双跳板 trap 入口（ch4 用户版 + ch9 内核版的星核合体）
#
# 两个世界、两个入口：
#   __alltraps   用户态 trap（stvec=TRAMPOLINE）：sscratch=TrapContext 页 VA（换栈用）
#                保存全量到 TrapContext（38 字段布局，尾部 34/35/36 为 spawn 预存的
#                kernel_satp / kernel_sp / trap_handler）→ 切内核 satp → jr t1 绝对跳
#   __alltraps_k 内核态 trap（stvec=__alltraps_k）：sscratch=trap_handler 链接地址
#                （M2/M3 纪律：内核态 sscratch 恒为 handler 地址，jalr 绝对跳）
#
# ★ 跳板纪律：跳板 VA ≠ 符号链接 VA——全程禁 call/auipc 符号引用，
#   一切目标地址走寄存器间接（jr/jalr）。★
#
# TrapContext 布局（*8 偏移）：0=x0占位, 1..31=x1..x31（2=用户栈顶）,
#   32=sstatus, 33=sepc, 34=kernel_satp, 35=kernel_sp, 36=trap_handler, 37=scause, 38=stval

    .section .text.trampoline
    .globl __alltraps
    .globl __restore
    .globl __alltraps_k
    .globl __restore_k
    .align 2

# ============ 用户态 trap 入口（在跳板 VA、用户页表下执行）============
__alltraps:
    csrrw sp, sscratch, sp      # 换栈：sp → TrapContext 页底 VA；用户栈顶进 sscratch
    sd x1, 1*8(sp)
    sd x3, 3*8(sp)
    sd x4, 4*8(sp)
    sd x5, 5*8(sp)
    sd x6, 6*8(sp)
    sd x7, 7*8(sp)
    sd x8, 8*8(sp)
    sd x9, 9*8(sp)
    sd x10, 10*8(sp)
    sd x11, 11*8(sp)
    sd x12, 12*8(sp)
    sd x13, 13*8(sp)
    sd x14, 14*8(sp)
    sd x15, 15*8(sp)
    sd x16, 16*8(sp)
    sd x17, 17*8(sp)
    sd x18, 18*8(sp)
    sd x19, 19*8(sp)
    sd x20, 20*8(sp)
    sd x21, 21*8(sp)
    sd x22, 22*8(sp)
    sd x23, 23*8(sp)
    sd x24, 24*8(sp)
    sd x25, 25*8(sp)
    sd x26, 26*8(sp)
    sd x27, 27*8(sp)
    sd x28, 28*8(sp)
    sd x29, 29*8(sp)
    sd x30, 30*8(sp)
    sd x31, 31*8(sp)
    csrr t0, sstatus
    sd t0, 32*8(sp)
    csrr t1, sepc
    sd t1, 33*8(sp)
    csrr t2, scause
    sd t2, 37*8(sp)
    csrr t2, stval
    sd t2, 38*8(sp)
    csrr t2, sscratch
    sd t2, 2*8(sp)              # 用户栈顶存 x2 槽
    # —— 读 spawn 预存三值，切换到内核世界 ——
    ld t0, 34*8(sp)             # kernel_satp
    ld t1, 36*8(sp)             # trap_handler（链接地址，内核 VA）
    ld sp, 35*8(sp)             # sp = 该线程的内核栈顶
    csrw satp, t0
    sfence.vma
    jr t1                       # 绝对跳：进入内核 trap_handler（内核页表下）

# ============ 用户态返回（两段式）============
# __restore_user：spawn_user 的首次调度入口——参数经 TaskContext 的 s0/s1 槽
# （__switch 原生恢复 callee-saved，绕开 Rust wrapper 的 LTO 不确定性——
#  trap_return 曾被 LTO 折叠消失，cx.ra 落到 __restore 且 a0/a1 为垃圾，实测卡死）
__restore_user:
    mv a0, s0                   # a0 = TrapContext 恒等 VA
    mv a1, s1                   # a1 = 用户 satp
    # fallthrough
# __restore：内核 VA 执行；a0=cx 恒等 VA，a1=用户 satp
__restore:
    la t2, __alltraps           # ★PC 相对 = 恒等 VA（__restore 链接地址在恒等映射页内）
    csrw stvec, t2              # ★用户态 stvec（切用户页表后 ecall 跳恒等跳板）
    csrw satp, a1               # 切用户页表
    sfence.vma
    csrw sscratch, a0           # sscratch = TrapContext VA（下次用户 trap 换栈用）
    mv sp, a0
    ld t0, 32*8(sp)
    csrw sstatus, t0            # 恢复用户 sstatus（sret 时 SPIE→SIE、SPP→U 回用户态）
    ld t1, 33*8(sp)
    csrw sepc, t1
    ld x1, 1*8(sp)
    ld x3, 3*8(sp)
    ld x4, 4*8(sp)
    ld x5, 5*8(sp)
    ld x6, 6*8(sp)
    ld x7, 7*8(sp)
    ld x8, 8*8(sp)
    ld x9, 9*8(sp)
    ld x10, 10*8(sp)
    ld x11, 11*8(sp)
    ld x12, 12*8(sp)
    ld x13, 13*8(sp)
    ld x14, 14*8(sp)
    ld x15, 15*8(sp)
    ld x16, 16*8(sp)
    ld x17, 17*8(sp)
    ld x18, 18*8(sp)
    ld x19, 19*8(sp)
    ld x20, 20*8(sp)
    ld x21, 21*8(sp)
    ld x22, 22*8(sp)
    ld x23, 23*8(sp)
    ld x24, 24*8(sp)
    ld x25, 25*8(sp)
    ld x26, 26*8(sp)
    ld x27, 27*8(sp)
    ld x28, 28*8(sp)
    ld x29, 29*8(sp)
    ld x30, 30*8(sp)
    ld x31, 31*8(sp)
    ld sp, 2*8(sp)              # 恢复用户栈顶
    sret                        # SPP=U → 返回用户态

# ============ 内核态 trap 入口（M2/M3 纪律：sscratch=trap_handler jalr）============
__alltraps_k:
    addi sp, sp, -40*8
    sd x1, 1*8(sp)
    sd x3, 3*8(sp)
    sd x4, 4*8(sp)
    sd x5, 5*8(sp)
    sd x6, 6*8(sp)
    sd x7, 7*8(sp)
    sd x8, 8*8(sp)
    sd x9, 9*8(sp)
    sd x10, 10*8(sp)
    sd x11, 11*8(sp)
    sd x12, 12*8(sp)
    sd x13, 13*8(sp)
    sd x14, 14*8(sp)
    sd x15, 15*8(sp)
    sd x16, 16*8(sp)
    sd x17, 17*8(sp)
    sd x18, 18*8(sp)
    sd x19, 19*8(sp)
    sd x20, 20*8(sp)
    sd x21, 21*8(sp)
    sd x22, 22*8(sp)
    sd x23, 23*8(sp)
    sd x24, 24*8(sp)
    sd x25, 25*8(sp)
    sd x26, 26*8(sp)
    sd x27, 27*8(sp)
    sd x28, 28*8(sp)
    sd x29, 29*8(sp)
    sd x30, 30*8(sp)
    sd x31, 31*8(sp)
    csrr t0, sstatus
    sd t0, 32*8(sp)
    csrr t1, sepc
    sd t1, 33*8(sp)
    csrr t2, scause
    sd t2, 37*8(sp)
    csrr t2, stval
    sd t2, 38*8(sp)
    mv a0, sp
    csrr t2, sscratch           # sscratch = trap_handler 链接地址（内核态恒定）
    jalr t2                     # 绝对跳进 Rust trap_handler

__restore_k:
    ld t0, 32*8(sp)
    csrw sstatus, t0
    ld t1, 33*8(sp)
    csrw sepc, t1
    ld x1, 1*8(sp)
    ld x3, 3*8(sp)
    ld x4, 4*8(sp)
    ld x5, 5*8(sp)
    ld x6, 6*8(sp)
    ld x7, 7*8(sp)
    ld x8, 8*8(sp)
    ld x9, 9*8(sp)
    ld x10, 10*8(sp)
    ld x11, 11*8(sp)
    ld x12, 12*8(sp)
    ld x13, 13*8(sp)
    ld x14, 14*8(sp)
    ld x15, 15*8(sp)
    ld x16, 16*8(sp)
    ld x17, 17*8(sp)
    ld x18, 18*8(sp)
    ld x19, 19*8(sp)
    ld x20, 20*8(sp)
    ld x21, 21*8(sp)
    ld x22, 22*8(sp)
    ld x23, 23*8(sp)
    ld x24, 24*8(sp)
    ld x25, 25*8(sp)
    ld x26, 26*8(sp)
    ld x27, 27*8(sp)
    ld x28, 28*8(sp)
    ld x29, 29*8(sp)
    ld x30, 30*8(sp)
    ld x31, 31*8(sp)
    addi sp, sp, 40*8
    sret
