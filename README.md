# os-x86

Bare-metal x86 OS built from scratch in **Rust**. Covers a NASM bootloader, protected mode, IDT/ISR, VGA text driver, PS/2 keyboard, serial I/O, and a `#![no_std]` Rust kernel. Learning project following the OS-development-from-scratch approach.

## Features

- 16-bit real mode bootloader (NASM)
- Robust LBA→CHS disk loader (handles kernels larger than 64KB / one track)
- GDT setup + switch to 32-bit protected mode
- Interrupt Descriptor Table (IDT) with all 32 CPU exception handlers
- PIC remapping and 16 IRQ handlers
- VGA text mode screen driver (scrolling, backspace)
- PS/2 keyboard driver with scancode → ASCII mapping
- COM1 serial driver (output + IRQ4 input)
- PIT timer (IRQ0)
- Memory management: E820 map, physical frame allocator (PMM), 32-bit paging
  with on-demand mapping, page-fault handler (reports CR2), kernel heap with a
  `#[global_allocator]` (so `alloc::{Box, Vec, ...}` work)
- Preemptive multitasking: ring-0 kernel threads, round-robin scheduler driven
  by the timer IRQ, assembly context switch, `sleep(ms)`
- Storage: ATA (IDE) PIO disk driver (read + write), FAT12 filesystem
  (`read_file` / `write_file`)
- Interactive kernel shell with lowercase/shift keyboard + ↑/↓ history:
  `help mem ps ls cat save run uptime clear halt poweroff`
- User space: ring-3 execution with per-process page tables (isolation), a TSS,
  `int 0x80` syscalls (`write`, `exit`, `getpid`, `yield`, `sleep`), an ELF
  loader; finished tasks are reaped
- Two kernels in one workspace: **monolithic** (`mono`) and a **microkernel**
  (`micro`, IPC message passing) sharing the `kcore` HAL
- Minimal libc: `string`, `mem` (legacy bump allocator)

## Project Layout

```
boot/                   bootloader (NASM assembly)
  bootstrap.asm         MBR: loads kernel at 0x10000, switches to protected mode
  detect_memory.asm     BIOS E820 memory map -> 0x8000 (real mode)
  disk_load.asm         LBA→CHS sector-by-sector BIOS int 0x13 loader
  global_descriptor_table.asm  GDT definition
  switch_to_protected_mode.asm protected mode switch routine
  kernel_entry.asm      32-bit entry stub: clears .bss, calls kernel_main

cpu/
  interrupt.asm         Low-level ISR/IRQ stubs (pusha, iret) — only ASM kept

Cargo workspace — two kernels share one HAL and one bootloader:

kcore/   (lib)         shared HAL used by both kernels
  src/cpu/              ports, GDT, IDT, ISR/IRQ + PIC, PIT timer
  src/drivers/          VGA screen, PS/2 keyboard, COM1 serial, ATA disk
  src/mm/               E820, PMM, paging, heap (+ #[global_allocator])
  src/libc/             string, mem
  src/hooks.rs          syscall/tick indirections each kernel registers
  src/lib.rs            panic handler + global allocator

mono/     (staticlib)   MONOLITHIC kernel  → os-image-mono.bin
  src/kernel.rs         kernel_main (registers hooks)
  src/proc/             task table, scheduler, sleep, per-process address spaces
  src/syscall/          int 0x80 dispatch (write/exit/getpid/yield/sleep)
  src/fs/               FAT12 (read/write) + ELF loader
  src/shell.rs          interactive command shell

micro/    (staticlib)   MICROKERNEL        → os-image-micro.bin
  src/kernel.rs         minimal kernel_main + echo server/client tasks
  src/ipc.rs            send/recv message passing
  src/sched.rs          tiny round-robin scheduler

kernel.ld               linker script (links a kernel at 0x10000)
i686-kernel.json        custom bare-metal i686 target spec
user/program.asm        ring-3 user program (built to an ELF for `run`)

real_mode_routines/     Standalone 16-bit real mode examples (educational)
protected_mode_routines/ 32-bit print routine used by bootloader
```

Two kernels, built and run separately:

```bash
make mono  && make run-mono     # monolithic OS (shell, fs, ELF, ring 3)
make micro && make run-micro     # microkernel (IPC echo demo)
```
See [ROADMAP-microkernel.md](ROADMAP-microkernel.md) for the microkernel track.

## Toolchain

The kernel is compiled with the Rust **nightly** toolchain using `build-std`
(core + compiler_builtins + alloc) against a custom `i686-unknown-none` target, then
linked with `i686-linux-gnu-ld`. The provided Dockerfile bundles nightly Rust,
NASM, the i686 cross-linker, and QEMU — use it to avoid host setup.

## Quick Start (Docker — recommended)

Only requirement: [Docker](https://docs.docker.com/get-docker/) installed.

```bash
# 1. Build the Docker image (once). --platform is required on Apple Silicon.
docker build --platform=linux/amd64 -t os-x86 .

# 2. Compile the monolithic kernel — outputs os-image-mono.bin
docker run --rm --platform=linux/amd64 -v "$(pwd)":/os -w /os os-x86 make mono

# 3. Run in QEMU, serial on stdout
docker run --rm --platform=linux/amd64 -v "$(pwd)":/os -w /os os-x86 \
    qemu-system-i386 -drive file=os-image-mono.bin,format=raw,if=floppy -nographic -serial stdio
```

Expected serial output:
```
Started in 16 - bit Real Mode
Loading kernel into memory.
os-x86 ready. serial I/O active.
```

The interactive prompt (`Type something...` / `>`) renders to the VGA text
console. To see it, run with a display instead of `-nographic`:

```bash
docker run -it --rm --platform=linux/amd64 -v "$(pwd)":/os -w /os os-x86 \
    qemu-system-i386 -drive file=os-image-mono.bin,format=raw,if=floppy -display curses -serial stdio
```

### Debug inside Docker

```bash
# Terminal 1 — boot with the GDB stub exposed
docker run -it --rm --platform=linux/amd64 -v "$(pwd)":/os -w /os --network host os-x86 \
    qemu-system-i386 -s -S -drive file=os-image-mono.bin,format=raw,if=floppy -nographic

# Terminal 2 — attach GDB, load symbols from the linked ELF, stop at kernel_main
docker run -it --rm --platform=linux/amd64 -v "$(pwd)":/os -w /os --network host os-x86 \
    gdb -ex "symbol-file bin/kernel/mono.elf" -ex "target remote localhost:1234" \
        -ex "hbreak kernel_main" -ex "continue"
```

### Clean

```bash
docker run --rm --platform=linux/amd64 -v "$(pwd)":/os -w /os os-x86 make clean
```

---

## Native Setup (optional)

Skip this if using Docker.

```bash
# Rust nightly + the bare-metal source components
rustup toolchain install nightly
rustup component add rust-src --toolchain nightly

# NASM + QEMU + i686 cross-linker
#   macOS:  brew install nasm qemu; brew install x86_64-elf-binutils (or i686 variant)
#   Linux:  sudo apt install nasm qemu-system-x86 binutils-i686-linux-gnu
```

If the linker binary differs on your host, edit `LD` at the top of the `Makefile`
(`OBJCOPY` is derived from it).
Then:

```bash
make mono   # build os-image-mono.bin
make run-mono    # build + launch QEMU
```

## How It Works

```
BIOS → MBR (bootstrap.asm, 0x7c00)
  → load_kernel: reads 400 sectors → kernel.bin at 0x10000
      (LBA→CHS sector-by-sector loader; ES advances per sector so a read
       never crosses a 64KB DMA boundary or a floppy track edge)
  → sets up GDT
  → switches to 32-bit protected mode
  → jumps to kernel_entry.asm (_start at 0x10000), clears .bss
    → calls kernel_main() [Rust, mono]
      → register kcore hooks (syscall + timer-tick)
      → init_serial()        — COM1 8N1
      → mm::e820 / pmm / paging / heap — parse RAM, frame allocator, enable
                               paging, bring up the global-allocator heap
      → gdt::init()          — kernel + user segments + TSS
      → screen_init()        — configure VGA (80×25, 0xb8000)
      → isr_install / irq_install / init_timer(50) / init_keyboard
      → keyboard_set_handler(shell::run) — keyboard line → shell
      → syscall_install()    — int 0x80 gate (DPL 3)
      → proc::init / enable   — scheduler + idle task
      → shell prompt; type help / ls / cat / run / save / ps / mem / poweroff
```

(The `micro` kernel's `kernel_main` is far smaller: bring up the HAL, then run
an echo server + client as tasks talking over IPC — see
[ROADMAP-microkernel.md](ROADMAP-microkernel.md).)

## Memory Map

| Address | Content |
|---------|---------|
| `0x00000` – `0x07BFF` | Free (real-mode stack grows down from `0x9000`) |
| `0x07C00` | Boot sector (MBR) |
| `0x08000` | E820 memory map (count + entries) |
| `0x10000` | Kernel loaded here (~33KB image, `.bss` ends ~`0x1F000`) |
| `kernel_end` | PMM frame bitmap |
| `0x50000` | Legacy bump heap (`mem.rs`) |
| `0x90000` | Protected-mode stack top |
| `0xB8000` | VGA text framebuffer |
| `0x100000`+ | Extended RAM — PMM frames: page tables, then the 1MB kernel heap |

Paging identity-maps the low 16MB (physical == virtual), so every address
above is reachable unchanged. The kernel loads at `0x10000` (not `0x1000`) so a
kernel larger than ~26KB does not overwrite the boot sector at `0x7C00` while
`disk_load` is still running.

## Documentation

In-depth, beginner-friendly guides live in [`docs/`](docs/README.md) — one file
per subsystem (why it exists, how it's implemented, how to test it, what the
output means, with every abbreviation explained). Start with
[docs/00 — x86, BIOS & Assembly basics](docs/00-x86-bios-and-assembly.md).

## Roadmap

See [ROADMAP.md](ROADMAP.md) (monolithic track) and
[ROADMAP-microkernel.md](ROADMAP-microkernel.md) (microkernel track) for the
planned stages and what's done.

## Known Limitations

- No `fork`/`exec`; the shell is a kernel built-in, not a user process
- Kernel heap is a fixed 1MB and can't grow yet
- FAT12 is read + create-file only — no overwrite, delete, or subdirectories
- Microkernel (`micro`) IPC is step 1: a `u32` message, ring-0 server tasks
- Single CPU, no SMP
- The bootloader reads a fixed number of sectors (`KERNEL_SECTORS` in the `Makefile`, 400 = 200KB). The build fails if a kernel is larger; there is room for ~1024 sectors before the stack at `0x90000`
