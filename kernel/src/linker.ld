/* starcore 内核链接脚本（M1）
 * 基址 0x80200000：RustSBI 交接给 S 态的约定地址（D1 ADR）。
 * 段布局参照 rCore ch1（text/rodata/data/bss + 启动栈），诚实地站在精读经验上。 */
OUTPUT_ARCH(riscv)
ENTRY(_start)
BASE_ADDRESS = 0x80200000;

SECTIONS
{
    . = BASE_ADDRESS;
    skernel = .;

    .text : {
        stext = .;
        *(.text.entry)          /* _start 必须在最前：SBI 跳转目标 */
        *(.text .text.*)
        . = ALIGN(4K);
        etext = .;
    }

    .rodata : {
        srodata = .;
        *(.rodata .rodata.*)
        . = ALIGN(4K);
        erodata = .;
    }

    .data : {
        sdata = .;
        *(.data .data.*)
        *(.sdata .sdata.*)
        . = ALIGN(4K);
        edata = .;
    }

    .bss (NOLOAD) : {
        sbss = .;
        *(.bss.stack)           /* 启动栈（entry.asm） */
        *(.bss .bss.*)
        *(.sbss .sbss.*)
        . = ALIGN(4K);
        ebss = .;
    }

    PROVIDE(ekernel = .);
}
