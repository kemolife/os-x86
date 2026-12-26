global _start
extern kernel_main
extern __bss_start              ; from kernel.ld
extern __bss_end
[bits 32]

_start:
    ; .bss is not stored in the image, so clear it before any Rust code runs.
    cld
    mov edi, __bss_start
    mov ecx, __bss_end
    sub ecx, edi
    xor eax, eax
    rep stosb

    call kernel_main            ; Rust entry point
    jmp $
