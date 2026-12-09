//! The zip container of `forzamp-server backup` / `restore` and the management API's backups
//! (SERVER.md §10, ADMIN_API.md §4.8): stored (uncompressed) entries, CRC-32 checked, with the
//! ZIP64 records when a size or offset needs them, so the archive of a large `game.sqlite` still
//! opens in any unzip tool. The reader accepts what [`Writer`] writes (stored entries); an archive
//! another tool re-compressed is refused with a clear message. No dependency, no `unsafe`.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

const LOCAL: u32 = 0x0403_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const EOCD: u32 = 0x0605_4b50;
const EOCD64: u32 = 0x0606_4b50;
const LOCATOR64: u32 = 0x0706_4b50;
const BIG: u64 = 0xFFFF_FFFF;
/// Entries a restore reads at most (the archive holds a handful).
const MAX_ENTRIES: usize = 1024;
/// 1980-01-01, the DOS date of every entry (the archive's mtimes carry no meaning).
const DOS_DATE: u16 = 0x0021;

const fn table() -> [u32; 256] {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
}
static TABLE: [u32; 256] = table();

/// A running CRC-32 (IEEE, as zip).
#[derive(Clone, Copy)]
pub struct Crc(u32);

impl Default for Crc {
    fn default() -> Self {
        Crc(0xFFFF_FFFF)
    }
}

impl Crc {
    /// Adds `data`.
    pub fn update(&mut self, data: &[u8]) {
        for b in data {
            self.0 = TABLE[((self.0 ^ u32::from(*b)) & 0xFF) as usize] ^ (self.0 >> 8);
        }
    }
    /// The checksum so far.
    pub fn value(&self) -> u32 {
        !self.0
    }
}

struct Entry {
    name: String,
    crc: u32,
    size: u64,
    offset: u64,
}

/// Writes a zip to `W`, one stored entry at a time.
pub struct Writer<W: Write> {
    w: W,
    at: u64,
    entries: Vec<Entry>,
}

fn bad(text: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text.to_owned())
}

impl<W: Write> Writer<W> {
    /// A writer at the start of `w`.
    pub fn new(w: W) -> Self {
        Writer {
            w,
            at: 0,
            entries: Vec::new(),
        }
    }

    fn put(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.w.write_all(bytes)?;
        self.at += bytes.len() as u64;
        Ok(())
    }

    fn header(&mut self, name: &str, crc: u32, size: u64) -> io::Result<()> {
        let z64 = size >= BIG;
        let mut h = Vec::with_capacity(30 + name.len() + 20);
        h.extend_from_slice(&LOCAL.to_le_bytes());
        h.extend_from_slice(&(if z64 { 45u16 } else { 20 }).to_le_bytes());
        h.extend_from_slice(&0x0800u16.to_le_bytes());
        h.extend_from_slice(&0u16.to_le_bytes());
        h.extend_from_slice(&0u16.to_le_bytes());
        h.extend_from_slice(&DOS_DATE.to_le_bytes());
        h.extend_from_slice(&crc.to_le_bytes());
        let small = if z64 { BIG as u32 } else { size as u32 };
        h.extend_from_slice(&small.to_le_bytes());
        h.extend_from_slice(&small.to_le_bytes());
        h.extend_from_slice(&(name.len() as u16).to_le_bytes());
        h.extend_from_slice(&(if z64 { 20u16 } else { 0 }).to_le_bytes());
        h.extend_from_slice(name.as_bytes());
        if z64 {
            h.extend_from_slice(&1u16.to_le_bytes());
            h.extend_from_slice(&16u16.to_le_bytes());
            h.extend_from_slice(&size.to_le_bytes());
            h.extend_from_slice(&size.to_le_bytes());
        }
        self.put(&h)
    }

    /// Adds a small entry from memory.
    pub fn add_bytes(&mut self, name: &str, data: &[u8]) -> io::Result<()> {
        let mut crc = Crc::default();
        crc.update(data);
        let offset = self.at;
        self.header(name, crc.value(), data.len() as u64)?;
        self.put(data)?;
        self.entries.push(Entry {
            name: name.to_owned(),
            crc: crc.value(),
            size: data.len() as u64,
            offset,
        });
        Ok(())
    }

    /// Adds the file at `path` (a private staging copy that does not change meanwhile).
    pub fn add_file(&mut self, name: &str, path: &Path) -> io::Result<()> {
        let mut f = File::open(path)?;
        let mut crc = Crc::default();
        let mut size = 0u64;
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            crc.update(&buf[..n]);
            size += n as u64;
        }
        f.seek(SeekFrom::Start(0))?;
        let offset = self.at;
        self.header(name, crc.value(), size)?;
        let mut copied = 0u64;
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            self.put(&buf[..n])?;
            copied += n as u64;
        }
        if copied != size {
            return Err(bad("a file changed while it was archived"));
        }
        self.entries.push(Entry {
            name: name.to_owned(),
            crc: crc.value(),
            size,
            offset,
        });
        Ok(())
    }

    /// Writes the central directory and returns the inner writer.
    pub fn finish(mut self) -> io::Result<W> {
        let cd_start = self.at;
        let entries = std::mem::take(&mut self.entries);
        for e in &entries {
            let z_size = e.size >= BIG;
            let z_off = e.offset >= BIG;
            let mut extra = Vec::new();
            if z_size || z_off {
                let mut body = Vec::new();
                if z_size {
                    body.extend_from_slice(&e.size.to_le_bytes());
                    body.extend_from_slice(&e.size.to_le_bytes());
                }
                if z_off {
                    body.extend_from_slice(&e.offset.to_le_bytes());
                }
                extra.extend_from_slice(&1u16.to_le_bytes());
                extra.extend_from_slice(&(body.len() as u16).to_le_bytes());
                extra.extend_from_slice(&body);
            }
            let mut h = Vec::with_capacity(46 + e.name.len() + extra.len());
            h.extend_from_slice(&CENTRAL.to_le_bytes());
            // Made by: Unix, 4.5 / needs 4.5 (ZIP64) or 2.0.
            h.extend_from_slice(&0x032Du16.to_le_bytes());
            let need = if z_size || z_off { 45u16 } else { 20 };
            h.extend_from_slice(&need.to_le_bytes());
            h.extend_from_slice(&0x0800u16.to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes());
            h.extend_from_slice(&DOS_DATE.to_le_bytes());
            h.extend_from_slice(&e.crc.to_le_bytes());
            let s32 = if z_size { BIG as u32 } else { e.size as u32 };
            h.extend_from_slice(&s32.to_le_bytes());
            h.extend_from_slice(&s32.to_le_bytes());
            h.extend_from_slice(&(e.name.len() as u16).to_le_bytes());
            h.extend_from_slice(&(extra.len() as u16).to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes());
            h.extend_from_slice(&(0o100_600u32 << 16).to_le_bytes());
            let o32 = if z_off { BIG as u32 } else { e.offset as u32 };
            h.extend_from_slice(&o32.to_le_bytes());
            h.extend_from_slice(e.name.as_bytes());
            h.extend_from_slice(&extra);
            self.put(&h)?;
        }
        let cd_size = self.at - cd_start;
        let count = entries.len() as u64;
        let z64 = cd_start >= BIG || cd_size >= BIG || count >= 0xFFFF;
        if z64 {
            let at = self.at;
            let mut r = Vec::new();
            r.extend_from_slice(&EOCD64.to_le_bytes());
            r.extend_from_slice(&44u64.to_le_bytes());
            r.extend_from_slice(&45u16.to_le_bytes());
            r.extend_from_slice(&45u16.to_le_bytes());
            r.extend_from_slice(&0u32.to_le_bytes());
            r.extend_from_slice(&0u32.to_le_bytes());
            r.extend_from_slice(&count.to_le_bytes());
            r.extend_from_slice(&count.to_le_bytes());
            r.extend_from_slice(&cd_size.to_le_bytes());
            r.extend_from_slice(&cd_start.to_le_bytes());
            r.extend_from_slice(&LOCATOR64.to_le_bytes());
            r.extend_from_slice(&0u32.to_le_bytes());
            r.extend_from_slice(&at.to_le_bytes());
            r.extend_from_slice(&1u32.to_le_bytes());
            self.put(&r)?;
        }
        let mut r = Vec::new();
        r.extend_from_slice(&EOCD.to_le_bytes());
        r.extend_from_slice(&0u16.to_le_bytes());
        r.extend_from_slice(&0u16.to_le_bytes());
        let c16 = count.min(0xFFFF) as u16;
        r.extend_from_slice(&c16.to_le_bytes());
        r.extend_from_slice(&c16.to_le_bytes());
        r.extend_from_slice(&(cd_size.min(BIG) as u32).to_le_bytes());
        r.extend_from_slice(&(cd_start.min(BIG) as u32).to_le_bytes());
        r.extend_from_slice(&0u16.to_le_bytes());
        self.put(&r)?;
        self.w.flush()?;
        Ok(self.w)
    }
}

/// One entry of an archive being read.
#[derive(Clone, Debug)]
pub struct ZipEntry {
    /// The stored name.
    pub name: String,
    /// The stored (= real) size.
    pub size: u64,
    crc: u32,
    offset: u64,
}

fn u16_at(b: &[u8], i: usize) -> io::Result<u16> {
    b.get(i..i + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .ok_or_else(|| bad("the archive is damaged"))
}
fn u32_at(b: &[u8], i: usize) -> io::Result<u32> {
    b.get(i..i + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| bad("the archive is damaged"))
}
fn u64_at(b: &[u8], i: usize) -> io::Result<u64> {
    b.get(i..i + 8)
        .map(|s| u64::from_le_bytes(s.try_into().unwrap_or([0; 8])))
        .ok_or_else(|| bad("the archive is damaged"))
}

/// Reads a zip's entries and extracts them one by one.
pub struct Reader {
    f: File,
    /// The entries, in archive order.
    pub entries: Vec<ZipEntry>,
}

impl Reader {
    /// Opens `path` and reads its central directory.
    pub fn open(path: &Path) -> io::Result<Reader> {
        let mut f = File::open(path)?;
        let len = f.metadata()?.len();
        let tail = len.min(22 + 65_535 + 20);
        f.seek(SeekFrom::Start(len - tail))?;
        let mut buf = vec![0u8; tail as usize];
        f.read_exact(&mut buf)?;
        let pos = (0..buf.len().saturating_sub(21))
            .rev()
            .find(|&i| u32_at(&buf, i).ok() == Some(EOCD))
            .ok_or_else(|| bad("this is not a zip archive"))?;
        let mut count = u64::from(u16_at(&buf, pos + 10)?);
        let mut cd_size = u64::from(u32_at(&buf, pos + 12)?);
        let mut cd_off = u64::from(u32_at(&buf, pos + 16)?);
        if pos >= 20 && u32_at(&buf, pos - 20)? == LOCATOR64 {
            let at = u64_at(&buf, pos - 20 + 8)?;
            let mut z = [0u8; 56];
            f.seek(SeekFrom::Start(at))?;
            f.read_exact(&mut z)?;
            if u32_at(&z, 0)? != EOCD64 {
                return Err(bad("the archive is damaged"));
            }
            count = u64_at(&z, 32)?;
            cd_size = u64_at(&z, 40)?;
            cd_off = u64_at(&z, 48)?;
        }
        if count as usize > MAX_ENTRIES || cd_off.checked_add(cd_size).is_none_or(|e| e > len) {
            return Err(bad("the archive is damaged or not a server backup"));
        }
        f.seek(SeekFrom::Start(cd_off))?;
        let mut cd = vec![0u8; cd_size as usize];
        f.read_exact(&mut cd)?;
        let mut entries = Vec::new();
        let mut i = 0usize;
        for _ in 0..count {
            if u32_at(&cd, i)? != CENTRAL {
                return Err(bad("the archive is damaged"));
            }
            let flags = u16_at(&cd, i + 8)?;
            let method = u16_at(&cd, i + 10)?;
            let crc = u32_at(&cd, i + 16)?;
            let mut size = u64::from(u32_at(&cd, i + 24)?);
            let csize = u64::from(u32_at(&cd, i + 20)?);
            let nl = u16_at(&cd, i + 28)? as usize;
            let el = u16_at(&cd, i + 30)? as usize;
            let cl = u16_at(&cd, i + 32)? as usize;
            let mut offset = u64::from(u32_at(&cd, i + 42)?);
            let name = cd
                .get(i + 46..i + 46 + nl)
                .and_then(|n| std::str::from_utf8(n).ok())
                .ok_or_else(|| bad("an entry name is not text"))?
                .to_owned();
            if flags & 1 != 0 {
                return Err(bad("an encrypted archive is not a server backup"));
            }
            if method != 0 {
                return Err(bad(
                    "the archive was compressed by another tool: restore reads the archive exactly as backup wrote it",
                ));
            }
            let extra = cd
                .get(i + 46 + nl..i + 46 + nl + el)
                .ok_or_else(|| bad("the archive is damaged"))?;
            let mut x = 0usize;
            while x + 4 <= extra.len() {
                let id = u16_at(extra, x)?;
                let sz = u16_at(extra, x + 2)? as usize;
                if id == 1 {
                    let mut p = x + 4;
                    if size == BIG {
                        size = u64_at(extra, p)?;
                        p += 8;
                        if csize == BIG {
                            p += 8;
                        }
                    }
                    if offset == BIG {
                        offset = u64_at(extra, p)?;
                    }
                }
                x += 4 + sz;
            }
            entries.push(ZipEntry {
                name,
                size,
                crc,
                offset,
            });
            i += 46 + nl + el + cl;
        }
        Ok(Reader { f, entries })
    }

    /// Copies `entry` to `out`, checking its CRC-32 and size.
    pub fn extract(&mut self, entry: &ZipEntry, out: &mut impl Write) -> io::Result<()> {
        self.f.seek(SeekFrom::Start(entry.offset))?;
        let mut h = [0u8; 30];
        self.f.read_exact(&mut h)?;
        if u32_at(&h, 0)? != LOCAL {
            return Err(bad("the archive is damaged"));
        }
        let skip = u64::from(u16_at(&h, 26)?) + u64::from(u16_at(&h, 28)?);
        self.f.seek(SeekFrom::Current(skip as i64))?;
        let mut crc = Crc::default();
        let mut left = entry.size;
        let mut buf = vec![0u8; 256 * 1024];
        while left > 0 {
            let n = buf.len().min(left as usize);
            self.f.read_exact(&mut buf[..n])?;
            crc.update(&buf[..n]);
            out.write_all(&buf[..n])?;
            left -= n as u64;
        }
        if crc.value() != entry.crc {
            return Err(bad("an entry fails its checksum: the archive is damaged"));
        }
        Ok(())
    }
}
