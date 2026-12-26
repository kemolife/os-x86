//! System calls — the controlled gateway from user (ring 3) into the kernel.
//!
//! A user program loads the call number into EAX and arguments into EBX/ECX/EDX
//! and executes `int 0x80`. The interrupt handler routes here; the return value
//! goes back in EAX.

use kcore::drivers::console::write_bytes;
use kcore::kprintf;
use kcore::mm::paging::user_range_ok;

pub const SYS_WRITE: u32 = 1;
pub const SYS_EXIT: u32 = 2;
pub const SYS_GETPID: u32 = 3;
pub const SYS_YIELD: u32 = 4;
pub const SYS_SLEEP: u32 = 5;

/// Returned in EAX when a call fails.
pub const SYS_ERROR: u32 = u32::MAX;

pub unsafe fn dispatch(num: u32, a1: u32, a2: u32, a3: u32) -> u32 {
    match num {
        SYS_WRITE => sys_write(a1, a2 as *const u8, a3 as usize),
        SYS_EXIT => sys_exit(a1),
        SYS_GETPID => crate::proc::task::current_id(),
        SYS_YIELD => {
            crate::proc::schedule();
            0
        }
        SYS_SLEEP => {
            crate::proc::sleep(a1); // a1 = milliseconds
            0
        }
        _ => SYS_ERROR, // unknown syscall
    }
}

/// write(fd, buf, len) — every fd goes to the screen and the serial log.
/// Fails without printing anything if the program can't read all of `buf`.
unsafe fn sys_write(_fd: u32, buf: *const u8, len: usize) -> u32 {
    if !user_range_ok(buf as u32, len, false) {
        return SYS_ERROR;
    }
    if len > 0 {
        write_bytes(core::slice::from_raw_parts(buf, len));
    }
    len as u32
}

/// exit(code) — terminate the current task if one is running, else just report.
unsafe fn sys_exit(code: u32) -> u32 {
    kprintf!("[exit code={}]\n", code as i32);
    crate::proc::task::exit_current();
    0
}
