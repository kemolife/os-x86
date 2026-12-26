# 06 — Storage (ATA)

## Why we need it

To read and write persistent data — eventually a filesystem and user programs —
the kernel must talk to a disk. The standard interface on a PC is **ATA**
(AT Attachment, historically called **IDE** — Integrated Drive Electronics).

## Key terms

- **ATA / IDE** — the hard-disk interface and its register set.
- **PIO** (Programmed I/O) — the CPU moves every word of data through an I/O
  port itself. Simple but slow. The alternative, **DMA** (Direct Memory Access),
  lets the disk copy into RAM without the CPU; we don't use it yet.
- **LBA28** (Linear Block Addressing, 28-bit) — sectors are numbered
  0, 1, 2, … instead of by cylinder/head/sector. 28 bits addresses up to 2^28
  sectors ≈ 128GB.
- **sector** — the disk's unit of transfer: 512 bytes.

## File structure

```
kcore/src/drivers/ata.rs    LBA28 PIO sector reads on the primary master
kcore/src/cpu/ports.rs      port_word_in (the data port is 16-bit)
```

## How it works

The primary ATA bus exposes registers as I/O ports `0x1F0`–`0x1F7`:

| Port | Purpose |
|------|---------|
| `0x1F0` | data (16-bit, read/write the sector bytes) |
| `0x1F2` | sector count |
| `0x1F3`/`0x1F4`/`0x1F5` | LBA low / mid / high bytes |
| `0x1F6` | drive select + top LBA nibble |
| `0x1F7` | status (when read) / command (when written) |

`read_sectors(lba, count, buf)`:

1. Wait until the drive is not **BSY** (busy).
2. Write `0xE0 | (lba>>24 & 0xF)` to `0x1F6` — select LBA mode + master drive.
3. Write the sector count and the three LBA bytes.
4. Write command `0x20` (READ SECTORS) to `0x1F7`.
5. For each sector: poll the status port until **DRQ** (Data ReQuest) is set,
   then read 256 16-bit words (= 512 bytes) from the data port into the buffer.

```rust
for _ in 0..256 {
    let w = port_word_in(0x1F0);
    *buf.add(off)     = (w & 0xFF) as u8;
    *buf.add(off + 1) = (w >> 8) as u8;
    off += 2;
}
```

### Diskless safety

If no drive is attached, the status port "floats" to `0xFF` and a naive
busy-wait would loop forever. The driver treats `0xFF` as "no drive" and also
bounds every wait with a spin counter, so a normal floppy-only boot reports a
clean error instead of hanging.

## How to test it

Boot with the FAT12 disk that `make disk` creates, attached as an IDE drive:

```bash
docker run -it --rm --platform=linux/amd64 -v "$(pwd)":/os -w /os os-x86 make run-mono
```

`ls` reads sector 0 and the root directory from it:

```
> ls
HELLO.TXT
INIT.ELF
```

`save` writes sectors. Compare from the host with an independent tool after
`poweroff`:

```
> save notes.txt
save: ok
> poweroff
$ mtype -i fat.img ::NOTES.TXT
saved by the os-x86 shell
```

Without an IDE disk (the `-nographic` command in [01](01-bootloader.md) attaches
none) the kernel still boots, and `ls` prints `ls: disk error (no disk?)`.
`make test` checks both cases.

## Limits

Transfers are polled and use the primary master drive only. The kernel expects the
FAT12 filesystem to start at sector 0, without a partition table.
