//! Interrupt masking.

/// Stop this CPU for good. Interrupts are off, so nothing else gets scheduled.
pub fn halt_forever() -> ! {
    loop {
        unsafe { core::arch::asm!("cli; hlt", options(nostack, nomem)) };
    }
}
