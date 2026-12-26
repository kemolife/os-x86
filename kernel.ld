ENTRY(_start)
SECTIONS {
    . = 0x10000;
    .text : {
        boot/kernel_entry.o(.text*)
        cpu/interrupt.o(.text*)
        *(.text*)
    }
    .rodata ALIGN(4096) : { *(.rodata*) }
    .data   ALIGN(4096) : { *(.data*)   }
    .bss    ALIGN(4096) : {
        __bss_start = .;       /* zeroed by boot/kernel_entry.asm */
        *(.bss*)
        *(COMMON)
        __bss_end = .;
    }
    . = ALIGN(4096);
    PROVIDE(kernel_end = .);   /* first free 4KB-aligned address after the kernel */
    /DISCARD/ : { *(.eh_frame) *(.comment) }
}
