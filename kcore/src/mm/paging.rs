//! 32-bit paging (no PAE). One page directory of 1024 entries, each pointing
//! at a 1024-entry page table that maps 4MB. We identity-map the low RAM so
//! that physical == virtual for the kernel, then turn on CR0.PG.
//!
//! The page directory and page tables are themselves allocated from the PMM —
//! they live in identity-mapped low RAM, so the CPU can walk them once paging
//! is enabled.

use crate::mm::pmm;

const PAGE_PRESENT: u32 = 1 << 0;
const PAGE_WRITE: u32 = 1 << 1;
const PAGE_USER: u32 = 1 << 2; // accessible from ring 3

/// Number of 4MB page tables to identity-map (16MB covers the kernel, the
/// bitmap, the bump heap, VGA, and the first slice of extended RAM).
const IDENTITY_TABLES: usize = 4;

/// End of the identity map. The kernel can only reach frames below this.
pub const IDENTITY_TOP: u32 = (IDENTITY_TABLES as u32) << 22;

static mut PAGE_DIR: *mut u32 = core::ptr::null_mut();

pub unsafe fn init() {
    let dir = pmm::alloc_frame().expect("no frame for page directory") as *mut u32;
    for i in 0..1024 {
        *dir.add(i) = 0;
    }

    for t in 0..IDENTITY_TABLES {
        let table = pmm::alloc_frame().expect("no frame for page table") as *mut u32;
        for i in 0..1024 {
            let phys = ((t * 1024 + i) * 0x1000) as u32;
            // Supervisor-only: the kernel identity map is not reachable from
            // ring 3. User programs get their own pages in a separate space.
            *table.add(i) = phys | PAGE_PRESENT | PAGE_WRITE;
        }
        *dir.add(t) = (table as u32) | PAGE_PRESENT | PAGE_WRITE;
    }

    PAGE_DIR = dir;

    core::arch::asm!("mov cr3, {}", in(reg) dir as u32, options(nostack));
    let mut cr0: u32;
    core::arch::asm!("mov {}, cr0", out(reg) cr0, options(nostack));
    cr0 |= 1 << 31; // PG
    core::arch::asm!("mov cr0, {}", in(reg) cr0, options(nostack));
}

/// Allocate a zero-filled frame that the kernel can reach through the identity
/// map. Returns None when low memory is used up, even if higher frames are free.
pub unsafe fn alloc_zeroed_frame() -> Option<u32> {
    let frame = pmm::alloc_frame()?;
    if frame >= IDENTITY_TOP as u64 {
        pmm::free_frame(frame);
        return None;
    }
    core::ptr::write_bytes(frame as u32 as *mut u8, 0, pmm::FRAME_SIZE);
    Some(frame as u32)
}

/// Create a new address space: a fresh page directory that shares the kernel's
/// identity-mapped (supervisor) low memory, with no user mappings yet. Returns
/// the directory's physical address, or None if memory is used up.
pub unsafe fn new_address_space() -> Option<u32> {
    let dir = alloc_zeroed_frame()? as *mut u32;
    // Share the kernel's identity-map page tables so the kernel stays mapped
    // (supervisor) in every address space — needed for syscalls/interrupts.
    for i in 0..IDENTITY_TABLES {
        *dir.add(i) = *PAGE_DIR.add(i);
    }
    Some(dir as u32)
}

/// Map a user-accessible page `virt` -> `phys` in the address space `dir_phys`,
/// creating the page table if needed. `dir_phys` need not be the active space.
/// Returns false, with nothing mapped, if there is no memory for the table.
pub unsafe fn map_user_page(dir_phys: u32, virt: u32, phys: u32) -> bool {
    let dir = dir_phys as *mut u32;
    let di = (virt >> 22) as usize;
    let ti = ((virt >> 12) & 0x3FF) as usize;
    if *dir.add(di) & PAGE_PRESENT == 0 {
        let table = match alloc_zeroed_frame() {
            Some(table) => table,
            None => return false,
        };
        *dir.add(di) = table | PAGE_PRESENT | PAGE_WRITE | PAGE_USER;
    }
    let table = (*dir.add(di) & !0xFFF) as *mut u32;
    *table.add(ti) = (phys & !0xFFF) | PAGE_PRESENT | PAGE_WRITE | PAGE_USER;
    true
}

/// Page-table entry for `virt` in the address space `dir_phys`, or 0 if it is
/// not mapped for ring 3.
unsafe fn user_pte(dir_phys: u32, virt: u32) -> u32 {
    const NEED: u32 = PAGE_PRESENT | PAGE_USER;
    let pde = *(dir_phys as *const u32).add((virt >> 22) as usize);
    if pde & NEED != NEED {
        return 0;
    }
    let pte = *((pde & !0xFFF) as *const u32).add(((virt >> 12) & 0x3FF) as usize);
    if pte & NEED == NEED { pte } else { 0 }
}

/// Physical frame behind the user page `virt`, if it is mapped.
pub unsafe fn user_frame(dir_phys: u32, virt: u32) -> Option<u32> {
    match user_pte(dir_phys, virt) {
        0 => None,
        pte => Some(pte & !0xFFF),
    }
}

/// Can the running program access all of `[ptr, ptr + len)` itself? System calls
/// must check every user pointer with this first, because ring 0 can reach
/// kernel memory that the program cannot. Pass `write` for buffers the kernel
/// fills.
pub unsafe fn user_range_ok(ptr: u32, len: usize, write: bool) -> bool {
    if len == 0 {
        return true;
    }
    let last = match ptr.checked_add(len as u32 - 1) {
        Some(last) => last,
        None => return false, // wraps around the address space
    };
    let dir: u32;
    core::arch::asm!("mov {}, cr3", out(reg) dir, options(nostack, nomem));
    for page in ptr >> 12..=last >> 12 {
        let pte = user_pte(dir & !0xFFF, page << 12);
        if pte == 0 || (write && pte & PAGE_WRITE == 0) {
            return false;
        }
    }
    true
}

/// Free a user address space: its user page tables, the frames they map, and
/// the directory itself. The shared kernel page tables (the first
/// IDENTITY_TABLES entries) are left alone. Must be called from the kernel
/// address space (the directory/table frames are accessed by physical address).
pub unsafe fn free_address_space(dir_phys: u32) {
    let dir = dir_phys as *mut u32;
    for i in IDENTITY_TABLES..1024 {
        let pde = *dir.add(i);
        if pde & PAGE_PRESENT == 0 {
            continue;
        }
        let table = (pde & !0xFFF) as *mut u32;
        for j in 0..1024 {
            let pte = *table.add(j);
            if pte & PAGE_PRESENT != 0 {
                pmm::free_frame((pte & !0xFFF) as u64);
            }
        }
        pmm::free_frame((pde & !0xFFF) as u64);
    }
    pmm::free_frame(dir_phys as u64);
}

/// Switch the active address space (load CR3 with a page-directory physical addr).
pub unsafe fn switch_address_space(dir_phys: u32) {
    core::arch::asm!("mov cr3, {}", in(reg) dir_phys, options(nostack));
}

/// Switch back to the shared kernel address space.
pub unsafe fn switch_to_kernel_space() {
    core::arch::asm!("mov cr3, {}", in(reg) PAGE_DIR as u32, options(nostack));
}

/// Physical address of the kernel page directory.
pub unsafe fn kernel_dir() -> u32 {
    PAGE_DIR as u32
}

/// Read the faulting linear address from CR2 (used by the page-fault handler).
pub unsafe fn fault_address() -> u32 {
    let cr2: u32;
    core::arch::asm!("mov {}, cr2", out(reg) cr2, options(nostack, nomem));
    cr2
}

/// Demand-paging window: faults here are satisfied by mapping a fresh frame.
/// It sits just above the identity-mapped region.
const GROW_BASE: u32 = 0x0100_0000; // 16MB
pub const GROW_TOP: u32 = 0x0200_0000; // 32MB

/// Map one 4KB page `virt` -> `phys`, creating the page table if needed.
pub unsafe fn map_page(virt: u32, phys: u32, flags: u32) {
    let di = (virt >> 22) as usize;
    let ti = ((virt >> 12) & 0x3FF) as usize;

    if *PAGE_DIR.add(di) & PAGE_PRESENT == 0 {
        let table = pmm::alloc_frame().expect("no frame for page table") as u32;
        let t = table as *mut u32;
        for i in 0..1024 {
            *t.add(i) = 0;
        }
        *PAGE_DIR.add(di) = table | PAGE_PRESENT | PAGE_WRITE;
    }

    let table = (*PAGE_DIR.add(di) & !0xFFF) as *mut u32;
    *table.add(ti) = (phys & !0xFFF) | flags | PAGE_PRESENT;
    core::arch::asm!("invlpg [{}]", in(reg) virt, options(nostack));
}

/// Page-fault recovery: if the fault is in the demand-paging window, back it
/// with a fresh frame and report success so the faulting instruction retries.
pub unsafe fn handle_fault(addr: u32) -> bool {
    if addr >= GROW_BASE && addr < GROW_TOP {
        if let Some(frame) = pmm::alloc_frame() {
            map_page(addr & !0xFFF, frame as u32, PAGE_WRITE);
            return true;
        }
    }
    false
}
