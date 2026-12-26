//! Microkernel entry. The kernel itself stays minimal: bring up the HAL, then
//! run an echo *server* and two *clients* as separate tasks that talk only through
//! IPC messages — the defining microkernel pattern.

use kcore::drivers::screen::{screen_init, SCREEN_VGA_DEFAULT};
use kcore::drivers::serial::{init_serial, serial_write_str};
use kcore::cpu::interrupts::without_interrupts;
use kcore::kprintf;
use kcore::cpu::isr::{isr_install, irq_install};
use kcore::cpu::timer::init_timer;

use crate::{ipc, sched};

const SERVER: usize = 1; // task index of the echo server

static mut ENABLED: bool = false;

fn tick_hook() {
    unsafe {
        if ENABLED {
            sched::schedule();
        }
    }
}

// Echo server: receive a message, send the same value back to its sender.
extern "C" fn server() {
    unsafe {
        loop {
            let (from, val) = ipc::recv();
            // A client that has exited no longer needs its reply.
            let _ = ipc::send(from, val);
        }
    }
}

// Client: send three requests, check and print each reply, then stop. Two of
// these run at once; the task index in the value tells their messages apart.
extern "C" fn client() {
    unsafe {
        let me = sched::current();
        for i in 0..3 {
            let request = 0xA000 | (me as u32) << 8 | i;
            if let Err(e) = ipc::send(SERVER, request) {
                report(format_args!("client {}: send failed: {:?}", me, e));
                return;
            }
            let (_, reply) = ipc::recv();
            let verdict = if reply == request { "" } else { " (WRONG)" };
            report(format_args!("client {}: echo reply = {:#x}{}", me, reply, verdict));
        }
        report(format_args!("client {}: done", me));
    }
}

/// Print one line without another task's output landing in the middle of it.
fn report(line: core::fmt::Arguments) {
    without_interrupts(|| kprintf!("{}\n", line));
}

#[no_mangle]
pub unsafe extern "C" fn kernel_main() {
    kcore::hooks::set_tick(tick_hook);

    init_serial();
    kcore::mm::pmm::init();
    kcore::mm::paging::init();
    kcore::mm::heap::init();
    kcore::cpu::gdt::init();
    screen_init(SCREEN_VGA_DEFAULT);
    isr_install();
    irq_install();
    init_timer(50);

    sched::init();
    let started = sched::spawn(server) == Some(SERVER)
        && sched::spawn(client).is_some()
        && sched::spawn(client).is_some();
    assert!(started, "could not start the demo tasks");
    ENABLED = true;

    serial_write_str(b"micro: IPC echo demo (server + two client tasks)\n\0".as_ptr());

    // Idle: the timer preempts us into the server/client tasks.
    loop {
        core::arch::asm!("hlt", options(nostack, nomem));
    }
}
