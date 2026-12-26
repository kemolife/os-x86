# Roadmap

Each stage builds on the previous one.

This project is finished. Rows marked "not planned" are ideas that were left out.
Work continues in [os-x86_64](https://github.com/kemolife/os-x86_64).

---

## Stage 0 — Boot

| Feature | Why | Status |
|---------|-----|--------|
| BIOS E820 memory map | Detect actual usable RAM before kernel starts; required for proper PMM | ✓ |
| Multiboot header | Let GRUB load the kernel instead of custom bootloader; standard, debuggable | not planned |
| Higher-half kernel | Map kernel to `0xC0000000` virtual; separates kernel/user address space cleanly | not planned |

---

## Stage 1 — Memory Management

Prerequisite for everything else.

| Feature | Details | Status |
|---------|---------|--------|
| E820 map | `boot/detect_memory.asm` + `src/mm/e820.rs` | ✓ |
| Physical Memory Manager (PMM) | 4KB-frame bitmap, `alloc_frame`/`free_frame`/`alloc_contiguous`, reserves <1MB + non-usable E820 regions (`src/mm/pmm.rs`) | ✓ |
| Paging | Page dir + tables, identity-map low 16MB, enable `CR0.PG` (`src/mm/paging.rs`) | ✓ |
| Page fault handler | ISR14 reports the fault address (`CR2`) to VGA + serial | ✓ |
| Kernel heap | First-fit free list with coalescing + `#[global_allocator]` so `alloc::{Box,Vec}` work (`src/mm/heap.rs`) | ✓ |
| Virtual memory areas | Track kernel memory regions (code, heap, stack) — needed before user space | not planned |
| On-demand mapping | A page fault between 16MB and 32MB maps a new frame (`paging::handle_fault`) | ✓ |
| Growing heap | Grow the heap past its fixed 1MB | not planned |

---

## Stage 2 — Multitasking

| Feature | Details | Status |
|---------|---------|--------|
| Process control block (PCB) | `Task` { esp, stack, id, state } in `src/proc/task.rs` | ✓ |
| Context switch | `cpu/switch.asm` `switch_context` — pushf/pusha, swap ESP, popa/popf/ret | ✓ |
| Round-robin scheduler | `schedule()` picks next Ready task; `spawn(entry)` builds a bootstrap stack frame; threads end via a `task_exit` trampoline | ✓ |
| Timer preemption | IRQ0 (`timer_tick`) calls `schedule()` once enabled | ✓ |
| Kernel threads | `spawn(entry)` starts one; the idle task and the `run` launcher use it | ✓ |
| TSS (Task State Segment) | Gives the CPU a kernel stack when it leaves ring 3 (`kcore/src/cpu/gdt.rs`) | ✓ |
| `sleep(ms)` | Block a task for N ms using the PIT tick count; also a syscall | ✓ |

---

## Stage 3 — Storage

| Feature | Details | Status |
|---------|---------|--------|
| ATA/IDE PIO driver | LBA28 sector reads via ports `0x1F0`–`0x1F7`; floating-bus/timeout guard so a diskless boot doesn't hang (`src/drivers/ata.rs`) | ✓ |
| ATA writes | LBA28 polled sector writes + cache flush (`write_sectors`) | ✓ |
| FAT12 write | Allocate clusters, write data + FAT chain + dir entry (`write_file`); shell `save` | ✓ |
| IRQ-driven transfers | Currently polled | not planned |
| FAT12 read | Parse BPB + root dir + FAT chains; `read_file(8.3 name)` (`src/fs/fat12.rs`) | ✓ |
| Partition table parsing | Read MBR partition table to find a FAT partition | not planned |
| FAT12 list, overwrite, delete | `read_dir`, `write_file`, `remove_file`; shell `ls`, `save`, `rm` | ✓ |
| FAT16, subdirectories, append | | not planned |
| VFS layer | Unified interface over storage drivers. `vfs_open()`, `vfs_read()`, `vfs_write()` | not planned |

---

## Stage 4 — User Space

| Feature | Details | Status |
|---------|---------|--------|
| Ring 3 privilege | User code/data GDT descriptors (DPL 3) + TSS; `enter_user_mode` iret into ring 3 (`src/cpu/gdt.rs`) | ✓ |
| Syscall interface | `int 0x80` gate (DPL 3) + dispatch: write, exit, getpid, yield, sleep (`src/syscall`) | ✓ |
| ELF loader | Parse ELF32, load PT_LOAD segments, enter ring 3 at the entry; loads INIT.ELF off the FAT12 disk (`src/fs/elf.rs`, `user/program.asm`) | ✓ |
| Per-process page tables | Each program has its own address space (own CR3 + kernel stack); kernel is supervisor-only. Real isolation. | ✓ |
| Task reaping | Free a finished task's kernel stack, page tables, frames, and directory | ✓ |
| `fork` / `exec` | Clone address space; replace image with an ELF | not planned |

---

## Stage 5 — Shell & Drivers

| Feature | Details | Status |
|---------|---------|--------|
| Lowercase keyboard | Shift switches between two layouts. Caps Lock is ignored | ✓ |
| PS/2 mouse | IRQ12. Read 3-byte packets from port `0x60`. Report `(dx, dy, buttons)` | not planned |
| Kernel shell | Commands and history (up/down) | ✓ |
| Full shell | Tab completion, pipes, redirection (`>`) | not planned |
| PC speaker | IRQ, PIT channel 2. `beep(freq, duration)` | not planned |
| RTC (real-time clock) | IRQ8. Read date/time from CMOS. `time` shell command | not planned |
| Serial as second console | Accept commands over COM1, not just echo | not planned |

---

## Stage 6 — Advanced (not planned)

| Feature | Notes |
|---------|-------|
| SMP (multi-core) | APIC, startup IPI, per-CPU scheduler queues |
| Signals | Unix-style `kill`, `SIGINT`, `SIGKILL` for user processes |
| Network stack | NE2000 / RTL8139 driver, ARP, IP, UDP, TCP |
| VESA / framebuffer | Graphical mode via BIOS VESA, pixel drawing primitives |
| UEFI bootloader | Replace BIOS MBR with UEFI PE binary, load via firmware |
| `libc` port | Port musl or newlib against the syscall interface |

---

## Dependency Graph

```
E820 map
  └─ PMM
       └─ Paging
            └─ Kernel heap (kfree)
                 └─ Multitasking
                      ├─ Ring 3 / Syscalls
                      │    └─ ELF loader → user programs
                      └─ VFS
                           └─ ATA/IDE → FAT → Shell
```

---

## Alternative kernel: microkernel

There is a second kernel in this repo built in parallel on the same `kcore`
HAL — see **[ROADMAP-microkernel.md](ROADMAP-microkernel.md)**. It explores the
microkernel philosophy (IPC, user-space servers, capabilities) instead of the
monolithic design above. Build it with `make micro` / `make run-micro`.
