# __switch：内核执行流（协作任务）的上下文切换。
# 保存/恢复 callee-saved 集（ra, sp, s0~s11 共 14 字段 ×8 = 112 字节）——
# 调用者寄存器由 Rust ABI 在调用点自行保证（rCore ch3 精读同款）。
# a0 = current TaskContext*（保存目标），a1 = next TaskContext*（恢复来源）

    .section .text.task
    .globl __switch
    .align 2
__switch:
    # —— 保存当前执行流的上下文 ——
    sd ra, 0(a0)
    sd sp, 8(a0)
    sd s0, 16(a0)
    sd s1, 24(a0)
    sd s2, 32(a0)
    sd s3, 40(a0)
    sd s4, 48(a0)
    sd s5, 56(a0)
    sd s6, 64(a0)
    sd s7, 72(a0)
    sd s8, 80(a0)
    sd s9, 88(a0)
    sd s10, 96(a0)
    sd s11, 104(a0)
    # —— 恢复下一执行流的上下文 ——
    ld ra, 0(a1)
    ld sp, 8(a1)
    ld s0, 16(a1)
    ld s1, 24(a1)
    ld s2, 32(a1)
    ld s3, 40(a1)
    ld s4, 48(a1)
    ld s5, 56(a1)
    ld s6, 64(a1)
    ld s7, 72(a1)
    ld s8, 80(a1)
    ld s9, 88(a1)
    ld s10, 96(a1)
    ld s11, 104(a1)
    ret                            # ra = 下一执行流的落点（首次 = 任务入口）
