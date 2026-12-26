//! The microkernel's core service: synchronous message passing between tasks.
//! `recv` blocks the caller until a message arrives; `send` delivers one and
//! wakes the receiver. This is what a microkernel is built around — drivers and
//! servers would talk to clients only through messages like these.
//!
//! Each task has one message slot. `send` blocks while the slot is full, so a
//! message is never overwritten before it is read. Checking a slot and blocking
//! on it happens with interrupts off; otherwise a wake-up could arrive between
//! the two steps and be missed.

use kcore::cpu::interrupts::without_interrupts;
use crate::sched;

const MAX: usize = sched::MAX;

static mut MSG: [u32; MAX] = [0; MAX];
static mut SRC: [usize; MAX] = [0; MAX];
static mut FULL: [bool; MAX] = [false; MAX];
/// Task whose slot this task is waiting to send into.
static mut WAITING_FOR: [Option<usize>; MAX] = [None; MAX];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SendError {
    /// The destination does not exist or has exited.
    NoSuchTask,
    /// Sending to yourself while your own slot is full would never finish.
    WouldDeadlock,
}

/// Send `val` to task `dst` (from the current task). Blocks until the previous
/// message to `dst` has been received.
pub unsafe fn send(dst: usize, val: u32) -> Result<(), SendError> {
    without_interrupts(|| {
        let me = sched::current();
        loop {
            // Checked on every pass: `dst` may exit while we wait.
            if !sched::alive(dst) {
                return Err(SendError::NoSuchTask);
            }
            if !FULL[dst] {
                break;
            }
            if dst == me {
                return Err(SendError::WouldDeadlock);
            }
            WAITING_FOR[me] = Some(dst);
            sched::block_current();
            WAITING_FOR[me] = None;
        }
        MSG[dst] = val;
        SRC[dst] = me;
        FULL[dst] = true;
        sched::unblock(dst);
        Ok(())
    })
}

/// Block until a message arrives; returns (sender task, value).
pub unsafe fn recv() -> (usize, u32) {
    without_interrupts(|| {
        let me = sched::current();
        while !FULL[me] {
            sched::block_current();
        }
        let message = (SRC[me], MSG[me]);
        FULL[me] = false;
        wake_senders(me);
        message
    })
}

/// Called when `task` exits: drop its unread message and release its senders.
pub unsafe fn task_exited(task: usize) {
    FULL[task] = false;
    wake_senders(task);
}

unsafe fn wake_senders(dst: usize) {
    for i in 0..MAX {
        if WAITING_FOR[i] == Some(dst) {
            sched::unblock(i);
        }
    }
}
