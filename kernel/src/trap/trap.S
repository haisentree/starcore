# starcore M2 trap 入口（内核态版：不换栈，全量保存）
# 布局（40*8，36 字段 + 余量）：1=x1, 3..31=x3..x31, 32=sstatus, 33=sepc, 34=scause, 35=stval
# x0 恒 0 不存；x2=sp 即当前栈指针本身（内核态 trap 不换栈，恢复无需从栈取）

    .section .text.trap
    .globl __alltraps
    .align 2
__alltraps:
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
    sd t2, 34*8(sp)
    csrr t2, stval
    sd t2, 35*8(sp)
    mv a0, sp                  # a0 = TrapContext（栈上）
    # ★ 跳板纪律（ch9 实锤）：跳板虚地址 ≠ 符号链接虚地址，PC 相对的 call
    #   会跳进未映射区（M3 首跑实测：切跳板后时钟中断递归 fault 卡死）。
    #   解法 = sscratch 预存 trap_handler 链接地址，寄存器间接 jalr 绝对跳。
    csrr t2, sscratch
    jalr t2
    # 返回值 a0 = ctx（handler 处理完），落到 __restore（同 PC 流继续）
    mv sp, a0

__restore:
    ld t0, 32*8(sp)
    csrw sstatus, t0           # 写回 trap 前 sstatus（sret 时 SPIE→SIE 重开中断）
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
    sret                       # SPP=S → 返回 S 态原指令处
