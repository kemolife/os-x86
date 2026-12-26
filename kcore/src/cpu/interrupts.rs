//! Interrupt masking.

/// Run `f` with interrupts disabled, then restore the previous state. Use it for
/// shared state that an interrupt handler or a preempting task also touches.
pub fn without_interrupts<R>(f: impl FnOnce() -> R) -> R {
    const IF: u32 = 1 << 9;
    let flags: u32;
    // No `nomem`: the compiler must not move memory accesses across these.
    unsafe { core::arch::asm!("pushfd", "pop {}", "cli", out(reg) flags) };
    let result = f();
    if flags & IF != 0 {
        unsafe { core::arch::asm!("sti", options(nostack)) };
    }
    result
}

/// Stop this CPU for good. Interrupts are off, so nothing else gets scheduled.
pub fn halt_forever() -> ! {
    loop {
        unsafe { core::arch::asm!("cli; hlt", options(nostack, nomem)) };
    }
}
