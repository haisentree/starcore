/* userapp 链接脚本：0x80400000（用户"谎言地址"——与内核恒等区物理重叠但页表隔离）
 * rCore ch4 同款布局，_start 置段首 */
OUTPUT_ARCH(riscv)
ENTRY(_start)
BASE_ADDRESS = 0x80400000;

SECTIONS
{
    . = BASE_ADDRESS;
    .text : {
        *(.text.entry)
        *(.text .text.*)
        . = ALIGN(4K);
    }
    .rodata : {
        *(.rodata .rodata.*)
        . = ALIGN(4K);
    }
    .data : {
        *(.data .data.*)
        *(.sdata .sdata.*)
        . = ALIGN(4K);
    }
    .bss (NOLOAD) : {
        *(.bss .bss.*)
        *(.sbss .sbss.*)
        . = ALIGN(4K);
    }
}
