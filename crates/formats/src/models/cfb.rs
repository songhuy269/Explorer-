//! A small reader for OLE compound files (Compound File Binary, `[MS-CFB]`), the container of
//! 3ds Max and Revit files (and old Office). Reads only named streams' bytes: the FAT and the
//! directory are loaded, a stream's sectors are read when it is asked for. Read-only, and every
//! chain is bounded so a broken file can't loop.

use std::io::{Read, Seek};

use super::{read_at, u16_le, u32_le, u64_le};

const SIGNATURE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const END_OF_CHAIN: u32 = 0xFFFF_FFFE;
/// Sector numbers above this are markers (free, end of chain, FAT, DIFAT).
const MAX_SECTOR: u32 = 0xFFFF_FFFA;

/// One directory entry.
#[derive(Clone, Debug)]
pub struct DirEntry {
    /// The entry's name
    pub name: String,
    /// 1 storage, 2 stream, 5 root
    pub kind: u8,
    start: u32,
    /// The stream's size in bytes
    pub size: u64,
    /// Where it stands in the directory; the entry it is in; its neighbors and first child
    id: u32,
    parent: u32,
    links: [u32; 3],
}

/// An open compound file.
pub struct Cfb<'r, R> {
    reader: &'r mut R,
    len: u64,
    shift: u32,
    mini_shift: u32,
    cutoff: u64,
    fat: Vec<u32>,
    mini_fat: Vec<u32>,
    entries: Vec<DirEntry>,
    /// Sectors of the mini stream (the root entry's stream)
    mini_stream: Vec<u32>,
}

impl<'r, R: Read + Seek> Cfb<'r, R> {
    /// Open a compound file of `len` bytes; `None` if it isn't one.
    pub fn open(reader: &'r mut R, len: u64) -> Option<Self> {
        let header = read_at(reader, 0, 512)?;
        if header[..8] != SIGNATURE {
            return None;
        }
        let shift = u32::from(u16_le(&header, 0x1E)?);
        let mini_shift = u32::from(u16_le(&header, 0x20)?);
        if !(shift == 9 || shift == 12) || mini_shift != 6 {
            return None;
        }
        let sector_size = 1usize << shift;
        let per_sector = sector_size / 4;
        let fat_sectors = u32_le(&header, 0x2C)? as usize;
        let first_dir = u32_le(&header, 0x30)?;
        let cutoff = u64::from(u32_le(&header, 0x38)?);
        let first_mini_fat = u32_le(&header, 0x3C)?;
        let mini_fat_sectors = u32_le(&header, 0x40)? as usize;
        let mut difat_sector = u32_le(&header, 0x44)?;
        let difat_count = u32_le(&header, 0x48)? as usize;
        let max_sectors = usize::try_from(len >> shift).ok()?.saturating_add(1);
        if fat_sectors > max_sectors {
            return None;
        }
        // Where the FAT's sectors are: 109 in the header, the rest in DIFAT sectors.
        let mut fat_at: Vec<u32> = (0..109)
            .filter_map(|i| u32_le(&header, 0x4C + i * 4))
            .filter(|&s| s <= MAX_SECTOR)
            .collect();
        for _ in 0..difat_count.min(max_sectors) {
            if difat_sector > MAX_SECTOR || fat_at.len() >= fat_sectors {
                break;
            }
            let sector = read_at(reader, (u64::from(difat_sector) + 1) << shift, sector_size)?;
            for i in 0..per_sector - 1 {
                let s = u32_le(&sector, i * 4)?;
                if s <= MAX_SECTOR {
                    fat_at.push(s);
                }
            }
            difat_sector = u32_le(&sector, (per_sector - 1) * 4)?;
        }
        fat_at.truncate(fat_sectors);
        let mut fat = Vec::with_capacity(fat_at.len() * per_sector);
        for s in fat_at {
            let sector = read_at(reader, (u64::from(s) + 1) << shift, sector_size)?;
            fat.extend((0..per_sector).filter_map(|i| u32_le(&sector, i * 4)));
        }
        let mut cfb = Self {
            reader,
            len,
            shift,
            mini_shift,
            cutoff,
            fat,
            mini_fat: Vec::new(),
            entries: Vec::new(),
            mini_stream: Vec::new(),
        };
        let dir = cfb.read_chain(first_dir, None)?;
        for (id, raw) in (0_u32..).zip(dir.chunks_exact(128)) {
            let name_len = usize::from(u16_le(raw, 64)?).min(64);
            let kind = raw[66];
            if kind == 0 {
                continue;
            }
            let name = super::utf16_le(&raw[..name_len]);
            let start = u32_le(raw, 116)?;
            let size = if shift == 9 {
                u64::from(u32_le(raw, 120)?)
            } else {
                u64_le(raw, 120)?
            };
            cfb.entries.push(DirEntry {
                name,
                kind,
                start,
                size,
                id,
                parent: u32::MAX,
                links: [u32_le(raw, 68)?, u32_le(raw, 72)?, u32_le(raw, 76)?],
            });
        }
        cfb.settle();
        if mini_fat_sectors > 0 && first_mini_fat <= MAX_SECTOR {
            let bytes = cfb.read_chain(first_mini_fat, None)?;
            cfb.mini_fat = bytes
                .chunks_exact(4)
                .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect();
        }
        if let Some(root) = cfb.entries.iter().find(|e| e.kind == 5) {
            cfb.mini_stream = Self::chain(&cfb.fat, root.start);
        }
        Some(cfb)
    }

    /// Notes of every entry which one it is in.
    fn settle(&mut self) {
        let place: std::collections::HashMap<u32, usize> = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| (e.id, i))
            .collect();
        let owners: Vec<(u32, u32)> = self
            .entries
            .iter()
            .filter(|e| e.kind != 2)
            .map(|e| (e.id, e.links[2]))
            .collect();
        for (owner, child) in owners {
            let mut next = vec![child];
            while let Some(id) = next.pop() {
                let Some(entry) = place.get(&id).and_then(|&i| self.entries.get_mut(i)) else {
                    continue;
                };
                if entry.parent != u32::MAX {
                    continue;
                }
                entry.parent = owner;
                next.extend([entry.links[0], entry.links[1]]);
            }
        }
    }

    /// The storages whose name begins with `name`, for [`Self::stream_in`].
    pub fn storages(&self, name: &str) -> Vec<u32> {
        let mut found: Vec<&DirEntry> = self
            .entries
            .iter()
            .filter(|e| e.kind == 1 && e.name.starts_with(name))
            .collect();
        found.sort_by(|a, b| a.name.cmp(&b.name));
        found.iter().map(|e| e.id).collect()
    }

    /// Like [`Self::stream`], of the streams in one storage.
    pub fn stream_in(&mut self, storage: u32, name: &str, max: u64) -> Option<Vec<u8>> {
        let entry = self
            .entries
            .iter()
            .find(|e| e.kind == 2 && e.parent == storage && e.name == name)?
            .clone();
        self.read_stream(&entry, max)
    }

    /// Like [`Self::stream`], of the streams in no storage.
    pub fn stream_in_root(&mut self, name: &str, max: u64) -> Option<Vec<u8>> {
        let root = self.entries.iter().find(|e| e.kind == 5)?.id;
        self.stream_in(root, name, max)
    }

    /// The directory's entries (all storages and streams, in no particular tree order).
    pub fn entries(&self) -> &[DirEntry] {
        &self.entries
    }

    /// A stream's bytes, by name (the first with that name), up to `max` bytes.
    pub fn stream(&mut self, name: &str, max: u64) -> Option<Vec<u8>> {
        let entry = self
            .entries
            .iter()
            .find(|e| e.kind == 2 && e.name == name)?
            .clone();
        self.read_stream(&entry, max)
    }

    fn read_stream(&mut self, entry: &DirEntry, max: u64) -> Option<Vec<u8>> {
        let size = entry.size.min(max);
        if entry.size < self.cutoff {
            self.read_mini(entry.start, size)
        } else {
            let mut bytes = self.read_chain(entry.start, Some(size))?;
            bytes.truncate(usize::try_from(size).ok()?);
            Some(bytes)
        }
    }

    /// The sectors of a chain in `table`, bounded by the table's length.
    fn chain(table: &[u32], start: u32) -> Vec<u32> {
        let mut out = Vec::new();
        let mut s = start;
        while s <= MAX_SECTOR && out.len() <= table.len() {
            out.push(s);
            match table.get(s as usize) {
                Some(&next) if next != END_OF_CHAIN => s = next,
                _ => break,
            }
        }
        out
    }

    /// The bytes of a regular chain, stopping after `limit` bytes.
    fn read_chain(&mut self, start: u32, limit: Option<u64>) -> Option<Vec<u8>> {
        let sector_size = 1usize << self.shift;
        let mut out = Vec::new();
        for s in Self::chain(&self.fat, start) {
            if limit.is_some_and(|l| out.len() as u64 >= l) {
                break;
            }
            let offset = (u64::from(s) + 1) << self.shift;
            if offset >= self.len {
                break;
            }
            out.extend(read_at(self.reader, offset, sector_size)?);
        }
        Some(out)
    }

    fn read_mini(&mut self, start: u32, size: u64) -> Option<Vec<u8>> {
        let mini = 1u64 << self.mini_shift;
        let per_sector = 1u64 << (self.shift - self.mini_shift);
        let mut out = Vec::new();
        for m in Self::chain(&self.mini_fat, start) {
            if out.len() as u64 >= size {
                break;
            }
            let m = u64::from(m);
            let host = *self
                .mini_stream
                .get(usize::try_from(m / per_sector).ok()?)?;
            let offset = ((u64::from(host) + 1) << self.shift) + (m % per_sector) * mini;
            out.extend(read_at(self.reader, offset, usize::try_from(mini).ok()?)?);
        }
        out.truncate(usize::try_from(size).ok()?);
        Some(out)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Cursor;

    /// A compound file (version 3, 512-byte sectors) holding `streams` at the top level. Streams
    /// under 4096 bytes go in the mini stream, the others in regular sectors, as real writers do.
    #[expect(
        clippy::too_many_lines,
        reason = "a whole file laid out in order reads best in one place"
    )]
    pub(crate) fn build(streams: &[(&str, &[u8])]) -> Vec<u8> {
        const SS: usize = 512;
        let mut sectors: Vec<Vec<u8>> = Vec::new();
        let mut fat: Vec<u32> = Vec::new();
        let put = |data: &[u8], sectors: &mut Vec<Vec<u8>>, fat: &mut Vec<u32>| -> u32 {
            let start = sectors.len() as u32;
            let n = data.len().div_ceil(SS).max(1);
            for i in 0..n {
                let mut s = data
                    .get(i * SS..((i + 1) * SS).min(data.len()))
                    .unwrap_or(&[])
                    .to_vec();
                s.resize(SS, 0);
                sectors.push(s);
                fat.push(if i + 1 == n {
                    END_OF_CHAIN
                } else {
                    start + i as u32 + 1
                });
            }
            start
        };
        // Mini stream and mini FAT.
        let mut mini = Vec::new();
        let mut mini_fat: Vec<u32> = Vec::new();
        let mut starts = Vec::new();
        for (_, data) in streams {
            if data.len() < 4096 {
                let start = (mini.len() / 64) as u32;
                let n = data.len().div_ceil(64).max(1);
                for i in 0..n {
                    mini_fat.push(if i + 1 == n {
                        END_OF_CHAIN
                    } else {
                        start + i as u32 + 1
                    });
                }
                mini.extend_from_slice(data);
                mini.resize(mini.len().div_ceil(64).max(start as usize + n) * 64, 0);
                starts.push(start);
            } else {
                starts.push(put(data, &mut sectors, &mut fat));
            }
        }
        let mini_start = put(&mini, &mut sectors, &mut fat);
        let mini_fat_bytes: Vec<u8> = mini_fat.iter().flat_map(|v| v.to_le_bytes()).collect();
        let mini_fat_start = put(&mini_fat_bytes, &mut sectors, &mut fat);
        // Directory: root then the streams.
        let entry = |name: &str, kind: u8, start: u32, size: u32, child: u32, right: u32| {
            let mut e = vec![0u8; 128];
            let mut units: Vec<u16> = name.encode_utf16().collect();
            units.push(0);
            for (i, u) in units.iter().enumerate() {
                e[i * 2..i * 2 + 2].copy_from_slice(&u.to_le_bytes());
            }
            e[64..66].copy_from_slice(&((units.len() * 2) as u16).to_le_bytes());
            e[66] = kind;
            e[68..72].copy_from_slice(&u32::MAX.to_le_bytes());
            e[72..76].copy_from_slice(&right.to_le_bytes());
            e[76..80].copy_from_slice(&child.to_le_bytes());
            e[116..120].copy_from_slice(&start.to_le_bytes());
            e[120..124].copy_from_slice(&size.to_le_bytes());
            e
        };
        let mut dir = entry("Root Entry", 5, mini_start, mini.len() as u32, 1, u32::MAX);
        for (i, ((name, data), start)) in streams.iter().zip(&starts).enumerate() {
            let right = if i + 2 <= streams.len() {
                i as u32 + 2
            } else {
                u32::MAX
            };
            dir.extend(entry(name, 2, *start, data.len() as u32, u32::MAX, right));
        }
        let dir_start = put(&dir, &mut sectors, &mut fat);
        // The FAT itself, in sectors marked 0xFFFFFFFD.
        let fat_sectors = (fat.len() + 1).div_ceil(128 - 1);
        let fat_start = sectors.len() as u32;
        for _ in 0..fat_sectors {
            fat.push(0xFFFF_FFFD);
            sectors.push(vec![0; SS]);
        }
        fat.resize(fat_sectors * 128, 0xFFFF_FFFF);
        for (i, chunk) in fat.chunks(128).enumerate() {
            let bytes: Vec<u8> = chunk.iter().flat_map(|v| v.to_le_bytes()).collect();
            sectors[fat_start as usize + i] = bytes;
        }
        let mut header = vec![0u8; 512];
        header[..8].copy_from_slice(&SIGNATURE);
        header[0x18..0x1A].copy_from_slice(&0x3Eu16.to_le_bytes());
        header[0x1A..0x1C].copy_from_slice(&3u16.to_le_bytes());
        header[0x1C..0x1E].copy_from_slice(&0xFFFEu16.to_le_bytes());
        header[0x1E..0x20].copy_from_slice(&9u16.to_le_bytes());
        header[0x20..0x22].copy_from_slice(&6u16.to_le_bytes());
        header[0x2C..0x30].copy_from_slice(&(fat_sectors as u32).to_le_bytes());
        header[0x30..0x34].copy_from_slice(&dir_start.to_le_bytes());
        header[0x38..0x3C].copy_from_slice(&4096u32.to_le_bytes());
        header[0x3C..0x40].copy_from_slice(&mini_fat_start.to_le_bytes());
        header[0x40..0x44].copy_from_slice(&1u32.to_le_bytes());
        header[0x44..0x48].copy_from_slice(&END_OF_CHAIN.to_le_bytes());
        for i in 0..109 {
            let v = if i < fat_sectors {
                fat_start + i as u32
            } else {
                u32::MAX
            };
            header[0x4C + i * 4..0x50 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        let mut out = header;
        for s in sectors {
            out.extend(s);
        }
        out
    }

    #[test]
    fn reads_mini_and_regular_streams() {
        let small = b"hello compound".to_vec();
        let big: Vec<u8> = (0..10_000u32).map(|i| (i % 251) as u8).collect();
        let file = build(&[("Small", &small), ("Big", &big)]);
        let len = file.len() as u64;
        let mut cur = Cursor::new(file);
        let mut cfb = Cfb::open(&mut cur, len).unwrap();
        assert_eq!(cfb.stream("Small", u64::MAX).unwrap(), small);
        assert_eq!(cfb.stream("Big", u64::MAX).unwrap(), big);
        assert_eq!(cfb.stream("Big", 100).unwrap(), big[..100]);
        assert!(cfb.stream("Missing", u64::MAX).is_none());
    }

    #[test]
    fn other_files_are_not_compound() {
        let mut cur = Cursor::new(vec![0u8; 1024]);
        assert!(Cfb::open(&mut cur, 1024).is_none());
    }
}
