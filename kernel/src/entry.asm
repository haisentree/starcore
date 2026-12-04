    .section .text.entry
    .globl _start
_start:
    # 内核第一条指令：把 sp 指到启动栈顶（栈在 .bss.stack，16 页 64KiB）
    la sp, boot_stack_top
    call rust_main

    .section .bss.stack
    .globl boot_stack_lower_bound
boot_stack_lower_bound:
    .space 4096 * 16
    .globl boot_stack_top
boot_stack_top:
