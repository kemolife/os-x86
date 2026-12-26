//! Minimal ELF32 loader: read a program off the FAT12 disk and run it in ring 3
//! inside its own address space.
//!
//! ELF = Executable and Linkable Format. We handle a 32-bit executable with
//! PT_LOAD segments. Each program gets a fresh page directory (sharing the
//! kernel's supervisor identity map); its segments and a user stack are backed
//! by freshly allocated physical frames mapped USER-accessible. So two programs
//! can't see each other's memory or the kernel's.

use alloc::vec::Vec;
use kcore::cpu::gdt::enter_user_mode;
use kcore::cpu::interrupts::without_interrupts;
use crate::fs::fat12;
use kcore::mm::{paging, pmm};

const USER_STACK_ADDR: u32 = 0x5000_0000;
const USER_STACK_TOP: u32 = USER_STACK_ADDR + FRAME; // one page
/// Segments must load above the kernel's identity map and demand-paging window
/// (whose page tables are shared by every program) and below the user stack.
const USER_BASE: u32 = paging::GROW_TOP;
const MAX_FILE: usize = 64 * 1024;
const PT_LOAD: u32 = 1;
const FRAME: u32 = 4096;

const INVALID: &str = "not a valid ELF32 program";
const NO_MEMORY: &str = "out of memory";

fn u16le(b: &[u8], o: usize) -> u32 {
    b[o] as u32 | (b[o + 1] as u32) << 8
}
fn u32le(b: &[u8], o: usize) -> u32 {
    b[o] as u32 | (b[o + 1] as u32) << 8 | (b[o + 2] as u32) << 16 | (b[o + 3] as u32) << 24
}

/// Load and run `name` (an 11-byte 8.3 name). On success this enters ring 3 in
/// the program's own address space and never returns; on failure it returns the
/// reason, with everything it allocated freed.
pub unsafe fn exec(name: &[u8; 11]) -> &'static str {
    // The shell reads and writes the same disk from the keyboard interrupt, and
    // the ATA registers hold one command at a time. Keep it out until the file
    // is loaded.
    let (dir, entry) = match without_interrupts(|| load(name)) {
        Ok(program) => program,
        Err(reason) => return reason,
    };
    // Bind the address space to this task, activate it, and drop to ring 3.
    // Nothing on this stack is ever dropped after this point, so `load` must
    // have released its file buffer already.
    crate::proc::task::set_current_page_dir(dir);
    paging::switch_address_space(dir);
    enter_user_mode(entry, USER_STACK_TOP)
}

/// Build an address space for the program. Returns (page directory, entry point).
unsafe fn load(name: &[u8; 11]) -> Result<(u32, u32), &'static str> {
    let mut buf: Vec<u8> = Vec::new();
    buf.try_reserve_exact(MAX_FILE).map_err(|_| NO_MEMORY)?;
    buf.resize(MAX_FILE, 0);
    let n = fat12::read_file(name, &mut buf).map_err(|e| e.message())?;
    let elf = &buf[..n];

    if elf.len() < 52 || elf[..4] != *b"\x7fELF" {
        return Err(INVALID);
    }
    let entry = u32le(elf, 0x18);

    let dir = paging::new_address_space().ok_or(NO_MEMORY)?;
    match map_program(elf, dir) {
        Ok(()) => Ok((dir, entry)),
        Err(reason) => {
            paging::free_address_space(dir);
            Err(reason)
        }
    }
}

/// Map every PT_LOAD segment and the user stack into `dir`.
unsafe fn map_program(elf: &[u8], dir: u32) -> Result<(), &'static str> {
    let phoff = u32le(elf, 0x1C) as usize;
    let phentsize = u16le(elf, 0x2A) as usize;
    let phnum = u16le(elf, 0x2C) as usize;

    for i in 0..phnum {
        let ph = phoff.checked_add(i * phentsize).ok_or(INVALID)?;
        let ph = elf.get(ph..).and_then(|t| t.get(..32)).ok_or(INVALID)?;
        if u32le(ph, 0) != PT_LOAD {
            continue;
        }
        let off = u32le(ph, 0x04) as usize;
        let vaddr = u32le(ph, 0x08);
        let filesz = u32le(ph, 0x10) as usize;
        let memsz = u32le(ph, 0x14);
        let data = elf.get(off..).and_then(|d| d.get(..filesz)).ok_or(INVALID)?;
        let end = vaddr.checked_add(memsz).ok_or(INVALID)?;
        if filesz > memsz as usize || vaddr < USER_BASE || end > USER_STACK_ADDR {
            return Err(INVALID);
        }

        // Map and fill one page at a time across [vaddr, end).
        let mut page = vaddr & !(FRAME - 1);
        while page < end {
            let frame = user_page(dir, page)?;
            // Part of the file data that falls in this page.
            let from = vaddr.max(page);
            let to = (vaddr + filesz as u32).min(page + FRAME);
            if from < to {
                core::ptr::copy_nonoverlapping(
                    data.as_ptr().add((from - vaddr) as usize),
                    (frame + (from - page)) as *mut u8,
                    (to - from) as usize,
                );
            }
            page += FRAME;
        }
    }

    user_page(dir, USER_STACK_ADDR).map(|_| ())
}

/// Frame backing the user page `virt`, allocated zero-filled on first use. Two
/// segments may share a page, so an existing frame is kept.
unsafe fn user_page(dir: u32, virt: u32) -> Result<u32, &'static str> {
    if let Some(frame) = paging::user_frame(dir, virt) {
        return Ok(frame);
    }
    let frame = paging::alloc_zeroed_frame().ok_or(NO_MEMORY)?;
    if !paging::map_user_page(dir, virt, frame) {
        pmm::free_frame(frame as u64);
        return Err(NO_MEMORY);
    }
    Ok(frame)
}
