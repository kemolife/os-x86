# Two kernels share one boot + HAL (kcore). Build/run either separately:
#   make mono      / make run-mono        — monolithic kernel (shell, fs, ...)
#   make micro     / make run-micro       — microkernel (IPC echo demo)
#   make disk                             — FAT12 disk with a text file and a program
#   make test                             — boot both kernels and check their output
GDB = gdb
# Override for another toolchain, e.g. `make LD=x86_64-elf-ld` on macOS.
LD  = i686-linux-gnu-ld
OBJCOPY = $(LD:%ld=%objcopy)

RUST_TARGET = i686-kernel
CARGO_BUILD = cargo build \
    -Z json-target-spec \
    --target $(RUST_TARGET).json \
    -Z build-std=core,compiler_builtins,alloc \
    -Z build-std-features=compiler-builtins-mem \
    --release

ASM_OBJ = boot/kernel_entry.o cpu/interrupt.o cpu/switch.o
LDFLAGS = -m elf_i386 --gc-sections

# Sectors the boot sector reads from disk. Passed to bootstrap.asm and used to
# reject a kernel that would not be loaded completely.
KERNEL_SECTORS = 400

KERNELS     = mono micro
KERNEL_ELFS = $(KERNELS:%=bin/kernel/%.elf)
KERNEL_BINS = $(KERNELS:%=bin/kernel/%.bin)
IMAGES      = $(KERNELS:%=os-image-%.bin)

.PHONY: all mono micro run-mono run-micro user.elf disk test clean dir FORCE
.DELETE_ON_ERROR:

mono: os-image-mono.bin      # monolithic kernel
micro: os-image-micro.bin    # microkernel

# Link to ELF first: ld ignores --gc-sections with --oformat binary. The ELF
# also holds the symbols for GDB. FORCE lets cargo decide what is out of date.
$(KERNEL_ELFS): bin/kernel/%.elf: $(ASM_OBJ) kernel.ld FORCE | dir
	$(CARGO_BUILD) -p $*
	$(LD) -T kernel.ld $(LDFLAGS) -o $@ $(ASM_OBJ) \
	    target/$(RUST_TARGET)/release/lib$*.a

$(KERNEL_BINS): %.bin: %.elf
	$(OBJCOPY) -O binary $< $@
	@size=$$(wc -c < $@); max=$$(($(KERNEL_SECTORS) * 512)); \
	if [ $$size -gt $$max ]; then \
	    echo "error: $@ is $$size bytes, but the bootloader reads only $$max" \
	         "($(KERNEL_SECTORS) sectors). Raise KERNEL_SECTORS in the Makefile." >&2; \
	    exit 1; \
	fi

$(IMAGES): os-image-%.bin: boot/bootstrap.bin bin/kernel/%.bin
	cat $^ > $@
	truncate -s 1474560 $@

boot/bootstrap.bin: $(wildcard boot/*.asm) real_mode_routines/print/print_string.asm Makefile
	nasm boot/bootstrap.asm -f bin -DKERNEL_SECTORS=$(KERNEL_SECTORS) -o $@

# The shell reads the PS/2 keyboard, so it needs a display. Type `poweroff` to
# quit. A copy of the output goes to serial.log.
run-mono: mono disk
	qemu-system-i386 -m 128 -boot a -display curses -serial file:serial.log \
	    -drive file=os-image-mono.bin,format=raw,if=floppy \
	    -drive file=fat.img,format=raw,if=ide

# Prints to the terminal and takes no input. Quit with Ctrl-A, then X.

run-micro: micro
	qemu-system-i386 -m 128 -drive file=os-image-micro.bin,format=raw,if=floppy -nographic

# Default = the monolithic kernel.
all: mono

# Freestanding ring-3 user program (ELF32) for the monolithic kernel's `run`.
user.elf: bin/user/init.elf

bin/user/init.elf: user/program.asm
	mkdir -p bin/user
	nasm -f elf32 $< -o bin/user/program.o
	$(LD) -m elf_i386 -Ttext 0x40000000 -e _start -o $@ bin/user/program.o

# Data disk for `mono`. Files saved from the shell stay on it until the user
# program changes or `make clean` runs.
disk: fat.img

fat.img: bin/user/init.elf
	dd if=/dev/zero of=$@ bs=512 count=2880 2>/dev/null
	mkfs.fat -F 12 $@ >/dev/null
	echo "Hello from FAT12!" > bin/user/hello.txt
	mcopy -i $@ bin/user/hello.txt ::HELLO.TXT
	mcopy -i $@ bin/user/init.elf ::INIT.ELF

test: mono micro disk
	python3 tests/smoke.py

%.o: %.asm | dir
	nasm $< -f elf -o $@

%.bin: %.asm | dir
	nasm $< -f bin -o $@

dir:
	mkdir -p bin/boot bin/kernel

clean:
	rm -rf bin os-image-mono.bin os-image-micro.bin fat.img serial.log
	rm -f boot/*.bin boot/*.o cpu/*.o
	cargo clean
