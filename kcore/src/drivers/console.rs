//! Formatted kernel output to both the VGA screen and the serial log.

use core::fmt;
use crate::drivers::screen::kprint;
use crate::drivers::serial::serial_write;

pub struct Console;

/// Write raw bytes to both outputs (`\n` becomes `\r\n` on serial).
pub unsafe fn write_bytes(bytes: &[u8]) {
    for &b in bytes {
        if b == b'\n' {
            serial_write(b'\r');
        }
        serial_write(b);
        kprint([b, 0].as_ptr());
    }
}

impl fmt::Write for Console {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        unsafe { write_bytes(s.as_bytes()) };
        Ok(())
    }
}

/// `print!` for the kernel. Does not allocate, so it is safe in fault handlers.
#[macro_export]
macro_rules! kprintf {
    ($($arg:tt)*) => {{
        use core::fmt::Write;
        let _ = write!($crate::drivers::console::Console, $($arg)*);
    }};
}
