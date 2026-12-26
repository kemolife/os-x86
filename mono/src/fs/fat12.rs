//! Minimal FAT12 filesystem on the primary ATA disk (read + simple write).
//!
//! FAT = File Allocation Table. FAT12 stores 12 bits per cluster in that table,
//! chaining the clusters of each file together. Layout of the disk:
//!
//!   [ boot sector + BPB ][ FAT copies ][ root directory ][ data clusters ]
//!
//! BPB = BIOS Parameter Block: geometry fields inside the boot sector. We read
//! it to locate the FAT, the root directory, and the data region, then walk a
//! file's cluster chain.

use alloc::vec;
use alloc::vec::Vec;
use kcore::drivers::ata;

fn fat12_get(fat: &[u8], c: u32) -> u32 {
    let fo = (c + c / 2) as usize;
    let raw = fat[fo] as u32 | (fat[fo + 1] as u32) << 8;
    if c & 1 == 1 { raw >> 4 } else { raw & 0xFFF }
}

fn fat12_set(fat: &mut [u8], c: u32, val: u32) {
    let fo = (c + c / 2) as usize;
    if c & 1 == 0 {
        fat[fo] = (val & 0xFF) as u8;
        fat[fo + 1] = (fat[fo + 1] & 0xF0) | ((val >> 8) & 0x0F) as u8;
    } else {
        fat[fo] = (fat[fo] & 0x0F) | (((val << 4) & 0xF0) as u8);
        fat[fo + 1] = ((val >> 4) & 0xFF) as u8;
    }
}

fn u16le(b: &[u8], off: usize) -> u32 {
    b[off] as u32 | (b[off + 1] as u32) << 8
}

fn u32le(b: &[u8], off: usize) -> u32 {
    b[off] as u32 | (b[off + 1] as u32) << 8 | (b[off + 2] as u32) << 16 | (b[off + 3] as u32) << 24
}

const SECTOR: usize = 512;
const ENTRY: usize = 32; // bytes per directory entry
const END_OF_CHAIN: u32 = 0xFFF;

const ATTR_VOLUME: u8 = 0x08;
const ATTR_DIRECTORY: u8 = 0x10;
const ATTR_ARCHIVE: u8 = 0x20;
const ATTR_LFN: u8 = 0x0F; // long-filename fragment

const ENTRY_FREE: u8 = 0x00; // unused, and no entries after it
const ENTRY_DELETED: u8 = 0xE5;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum FsError {
    Io,         // no disk, or a drive error
    NotFat12,   // unsupported or missing filesystem
    NotFound,
    NotAFile,   // the name belongs to a directory
    TooLarge,   // the file does not fit in the caller's buffer
    Corrupt,    // broken cluster chain
    DiskFull,
    RootFull,
}

impl FsError {
    pub fn message(self) -> &'static str {
        match self {
            FsError::Io => "disk error (no disk?)",
            FsError::NotFat12 => "not a FAT12 disk",
            FsError::NotFound => "file not found",
            FsError::NotAFile => "is a directory",
            FsError::TooLarge => "file too large",
            FsError::Corrupt => "damaged file",
            FsError::DiskFull => "disk full",
            FsError::RootFull => "root directory full",
        }
    }
}

unsafe fn read(lba: u32, buf: &mut [u8; SECTOR]) -> Result<(), FsError> {
    if ata::read_sectors(lba, 1, buf.as_mut_ptr()) { Ok(()) } else { Err(FsError::Io) }
}

/// Disk layout, from the BPB.
struct Volume {
    sec_per_clus: u32,
    fat_start: u32,
    num_fats: u32,
    sec_per_fat: u32,
    root_start: u32,
    root_sectors: u32,
    data_start: u32,
    max_cluster: u32, // one past the last valid cluster number
}

impl Volume {
    unsafe fn open() -> Result<Volume, FsError> {
        let mut bs = [0u8; SECTOR];
        read(0, &mut bs)?;
        let sec_per_clus = bs[0x0D] as u32;
        let fat_start = u16le(&bs, 0x0E);
        let num_fats = bs[0x10] as u32;
        let root_entries = u16le(&bs, 0x11);
        let total_sectors = u16le(&bs, 0x13);
        let sec_per_fat = u16le(&bs, 0x16);
        if u16le(&bs, 0x0B) != SECTOR as u32 || sec_per_clus == 0 || num_fats == 0 {
            return Err(FsError::NotFat12);
        }

        let root_start = fat_start + num_fats * sec_per_fat;
        let root_sectors = (root_entries * ENTRY as u32 + SECTOR as u32 - 1) / SECTOR as u32;
        let data_start = root_start + root_sectors;
        if total_sectors <= data_start {
            return Err(FsError::NotFat12);
        }
        let clusters = (total_sectors - data_start) / sec_per_clus;
        let max_cluster = clusters + 2;
        // 4085+ clusters means FAT16. Each FAT12 entry needs 1.5 bytes.
        let fat_bytes = sec_per_fat * SECTOR as u32;
        if clusters >= 4085 || max_cluster + max_cluster / 2 + 1 > fat_bytes {
            return Err(FsError::NotFat12);
        }
        Ok(Volume {
            sec_per_clus, fat_start, num_fats, sec_per_fat,
            root_start, root_sectors, data_start, max_cluster,
        })
    }

    fn cluster_sector(&self, cluster: u32) -> u32 {
        self.data_start + (cluster - 2) * self.sec_per_clus
    }

    fn valid(&self, cluster: u32) -> bool {
        cluster >= 2 && cluster < self.max_cluster
    }

    unsafe fn read_region(&self, start: u32, sectors: u32) -> Result<Vec<u8>, FsError> {
        let mut data = vec![0u8; sectors as usize * SECTOR];
        for s in 0..sectors {
            if !ata::read_sectors(start + s, 1, data.as_mut_ptr().add(s as usize * SECTOR)) {
                return Err(FsError::Io);
            }
        }
        Ok(data)
    }

    unsafe fn load_fat(&self) -> Result<Vec<u8>, FsError> {
        self.read_region(self.fat_start, self.sec_per_fat)
    }

    unsafe fn load_root(&self) -> Result<Vec<u8>, FsError> {
        self.read_region(self.root_start, self.root_sectors)
    }

    /// Write every FAT copy.
    unsafe fn store_fat(&self, fat: &[u8]) -> Result<(), FsError> {
        for f in 0..self.num_fats {
            for s in 0..self.sec_per_fat {
                let src = fat.as_ptr().add(s as usize * SECTOR);
                if !ata::write_sectors(self.fat_start + f * self.sec_per_fat + s, 1, src) {
                    return Err(FsError::Io);
                }
            }
        }
        Ok(())
    }

    /// Write back the root-directory sectors holding entries `first..=last`.
    unsafe fn store_root(&self, root: &[u8], first: usize, last: usize) -> Result<(), FsError> {
        for s in first * ENTRY / SECTOR..=last * ENTRY / SECTOR {
            if !ata::write_sectors(self.root_start + s as u32, 1, root.as_ptr().add(s * SECTOR)) {
                return Err(FsError::Io);
            }
        }
        Ok(())
    }

    /// Mark a file's clusters free in `fat` (in memory only).
    fn free_chain(&self, fat: &mut [u8], first: u32) {
        let mut cluster = first;
        // A freed entry reads as 0, so a looping chain ends too.
        while self.valid(cluster) {
            let next = fat12_get(fat, cluster);
            fat12_set(fat, cluster, 0);
            cluster = next;
        }
    }
}

fn is_lfn(entry: &[u8]) -> bool {
    entry[0x0B] & 0x0F == ATTR_LFN
}

fn first_cluster(entry: &[u8]) -> u32 {
    u16le(entry, 0x1A)
}

/// Index of the root-directory entry for `name`.
fn find(root: &[u8], name: &[u8; 11]) -> Option<usize> {
    for (i, e) in root.chunks_exact(ENTRY).enumerate() {
        if e[0] == ENTRY_FREE {
            break;
        }
        if e[0] != ENTRY_DELETED && !is_lfn(e) && e[0x0B] & ATTR_VOLUME == 0 && e[..11] == *name {
            return Some(i);
        }
    }
    None
}

/// Like `find`, but only accepts regular files.
fn find_file(root: &[u8], name: &[u8; 11]) -> Result<usize, FsError> {
    let i = find(root, name).ok_or(FsError::NotFound)?;
    if root[i * ENTRY + 0x0B] & ATTR_DIRECTORY != 0 {
        return Err(FsError::NotAFile);
    }
    Ok(i)
}

/// List the root directory: fill up to `max` 11-byte 8.3 names, return the count.
pub unsafe fn read_dir(out: *mut [u8; 11], max: usize) -> usize {
    let root = match Volume::open().and_then(|v| v.load_root()) {
        Ok(r) => r,
        Err(_) => return 0,
    };
    let mut count = 0usize;
    for e in root.chunks_exact(ENTRY) {
        if e[0] == ENTRY_FREE || count >= max {
            break;
        }
        if e[0] == ENTRY_DELETED || is_lfn(e) || e[0x0B] & ATTR_VOLUME != 0 {
            continue;
        }
        (*out.add(count)).copy_from_slice(&e[..11]);
        count += 1;
    }
    count
}

/// Read file `name` (an 11-byte 8.3 name, space-padded, e.g. b"HELLO   TXT")
/// sector by sector, passing each piece to `sink`. Works for files of any size
/// because it never holds the whole file in memory.
pub unsafe fn read_chunks(
    name: &[u8; 11],
    mut sink: impl FnMut(&[u8]) -> Result<(), FsError>,
) -> Result<(), FsError> {
    let vol = Volume::open()?;
    let root = vol.load_root()?;
    let at = find_file(&root, name)? * ENTRY;
    let mut cluster = first_cluster(&root[at..]);
    let mut left = u32le(&root, at + 0x1C) as usize;
    let fat = vol.load_fat()?;

    while left > 0 {
        if !vol.valid(cluster) {
            return Err(FsError::Corrupt); // the chain is shorter than the file
        }
        for s in 0..vol.sec_per_clus {
            if left == 0 {
                break;
            }
            let mut sec = [0u8; SECTOR];
            read(vol.cluster_sector(cluster) + s, &mut sec)?;
            let n = left.min(SECTOR);
            sink(&sec[..n])?;
            left -= n;
        }
        cluster = fat12_get(&fat, cluster);
    }
    Ok(())
}

/// Read a whole file into `out` and return its length. Fails with `TooLarge`,
/// rather than returning part of the file, if it does not fit.
pub unsafe fn read_file(name: &[u8; 11], out: &mut [u8]) -> Result<usize, FsError> {
    let mut len = 0usize;
    read_chunks(name, |chunk| {
        let dst = out.get_mut(len..len + chunk.len()).ok_or(FsError::TooLarge)?;
        dst.copy_from_slice(chunk);
        len += chunk.len();
        Ok(())
    })?;
    Ok(len)
}

/// Create file `name` in the root directory, or replace its contents if it
/// exists. The new data goes to free clusters and the old ones are released
/// last, so a failed write leaves the previous version in place.
pub unsafe fn write_file(name: &[u8; 11], data: &[u8]) -> Result<(), FsError> {
    let vol = Volume::open()?;
    let mut root = vol.load_root()?;

    // Pick the directory entry before touching the disk.
    let (slot, old) = match find_file(&root, name) {
        Ok(i) => (i, first_cluster(&root[i * ENTRY..])),
        Err(FsError::NotFound) => {
            let free = root
                .chunks_exact(ENTRY)
                .position(|e| e[0] == ENTRY_FREE || e[0] == ENTRY_DELETED);
            (free.ok_or(FsError::RootFull)?, 0)
        }
        Err(e) => return Err(e),
    };

    // Find enough free clusters. An empty file has none.
    let mut fat = vol.load_fat()?;
    let cluster_bytes = vol.sec_per_clus as usize * SECTOR;
    let need = data.len().div_ceil(cluster_bytes);
    let chain: Vec<u32> = (2..vol.max_cluster)
        .filter(|&c| fat12_get(&fat, c) == 0)
        .take(need)
        .collect();
    if chain.len() < need {
        return Err(FsError::DiskFull);
    }

    // Write the data, zero-padding the last cluster.
    let mut cbuf = vec![0u8; cluster_bytes];
    for (&cluster, part) in chain.iter().zip(data.chunks(cluster_bytes)) {
        cbuf[..part.len()].copy_from_slice(part);
        cbuf[part.len()..].fill(0);
        for s in 0..vol.sec_per_clus {
            let src = cbuf.as_ptr().add(s as usize * SECTOR);
            if !ata::write_sectors(vol.cluster_sector(cluster) + s, 1, src) {
                return Err(FsError::Io);
            }
        }
    }

    // Link the chain, then point the directory entry at it.
    for (i, &cluster) in chain.iter().enumerate() {
        fat12_set(&mut fat, cluster, chain.get(i + 1).copied().unwrap_or(END_OF_CHAIN));
    }
    vol.store_fat(&fat)?;

    let first = chain.first().copied().unwrap_or(0) as u16;
    let entry = &mut root[slot * ENTRY..(slot + 1) * ENTRY];
    entry.fill(0);
    entry[..11].copy_from_slice(name);
    entry[0x0B] = ATTR_ARCHIVE;
    entry[0x1A..0x1C].copy_from_slice(&first.to_le_bytes());
    entry[0x1C..0x20].copy_from_slice(&(data.len() as u32).to_le_bytes());
    vol.store_root(&root, slot, slot)?;

    if old != 0 {
        vol.free_chain(&mut fat, old);
        vol.store_fat(&fat)?;
    }
    Ok(())
}

/// Delete file `name` from the root directory and free its clusters.
pub unsafe fn remove_file(name: &[u8; 11]) -> Result<(), FsError> {
    let vol = Volume::open()?;
    let mut root = vol.load_root()?;
    let slot = find_file(&root, name)?;
    let first = first_cluster(&root[slot * ENTRY..]);
    let mut fat = vol.load_fat()?;

    // Long-filename fragments sit directly before the entry they belong to.
    let mut start = slot;
    while start > 0 {
        let prev = &root[(start - 1) * ENTRY..start * ENTRY];
        if prev[0] == ENTRY_DELETED || !is_lfn(prev) {
            break;
        }
        start -= 1;
    }
    for i in start..=slot {
        root[i * ENTRY] = ENTRY_DELETED;
    }
    vol.store_root(&root, start, slot)?;

    vol.free_chain(&mut fat, first);
    vol.store_fat(&fat)
}
