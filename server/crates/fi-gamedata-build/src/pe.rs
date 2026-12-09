//! A minimal PE section reader: the memory-mapped image exactly as `pefile`'s
//! `PE(path, fast_load=True).get_memory_mapped_image()` builds it, and the section table by name.
//! Read-only; a file `pefile` would only warn about is refused when its headers do not fit.

/// The largest executable read.
pub const MAX_FILE: usize = 512 << 20;
/// `pefile.MAX_SECTIONS`.
const MAX_SECTIONS: usize = 0x800;
/// `get_memory_mapped_image`'s default `max_virtual_address`.
const MAX_VA: u64 = 0x1000_0000;

/// A section header.
#[derive(Clone, Debug)]
pub struct Section {
    /// Its name, NULs stripped on the right.
    pub name: String,
    /// `Misc_VirtualSize`.
    pub virtual_size: u32,
    /// `VirtualAddress`.
    pub virtual_address: u32,
    size_of_raw_data: u32,
    pointer_to_raw_data: u32,
}

/// The mapped image and its sections.
pub struct Pe {
    /// `get_memory_mapped_image()`.
    pub image: Vec<u8>,
    /// The sections, sorted by virtual address (stable), as `pe.sections`.
    pub sections: Vec<Section>,
}

fn u16_at(b: &[u8], at: usize) -> Result<u16, String> {
    b.get(at..at + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .ok_or_else(|| "is truncated".into())
}

fn u32_at(b: &[u8], at: usize) -> Result<u32, String> {
    b.get(at..at + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| "is truncated".into())
}

fn adjust_raw(val: u32) -> u32 {
    val & !0x1FF
}

fn adjust_section(val: u32, section_alignment: u32, file_alignment: u32) -> u32 {
    let sa = if section_alignment < 0x1000 {
        file_alignment
    } else {
        section_alignment
    };
    if sa != 0 && !val.is_multiple_of(sa) {
        sa * (val / sa)
    } else {
        val
    }
}

impl Pe {
    /// Parses the executable bytes.
    pub fn parse(data: &[u8]) -> Result<Pe, String> {
        if data.len() > MAX_FILE {
            return Err(format!("is larger than {MAX_FILE} bytes"));
        }
        if !data.starts_with(b"MZ") {
            return Err("is not a PE executable (no MZ header)".into());
        }
        let nt = u32_at(data, 0x3C)? as usize;
        if data.get(nt..nt + 4) != Some(b"PE\0\0") {
            return Err("is not a PE executable (no PE signature)".into());
        }
        let count = usize::from(u16_at(data, nt + 6)?);
        let opt_size = usize::from(u16_at(data, nt + 20)?);
        let opt = nt + 24;
        let magic = u16_at(data, opt)?;
        if magic != 0x20B && magic != 0x10B {
            return Err(format!("has an unknown optional header magic {magic:#x}"));
        }
        let section_alignment = u32_at(data, opt + 32)?;
        let file_alignment = u32_at(data, opt + 36)?;
        let table = opt + opt_size;
        let len = data.len() as u64;
        let mut sections = Vec::new();
        for i in 0..count {
            if i >= MAX_SECTIONS {
                break;
            }
            let at = table + 40 * i;
            let raw = data.get(at..(at + 40).min(data.len())).unwrap_or(&[]);
            if raw.is_empty() || raw.iter().all(|&b| b == 0) && raw.len() == 40 {
                break;
            }
            if raw.len() < 40 {
                return Err("has a truncated section table".into());
            }
            let name_bytes = &raw[..8];
            let end = name_bytes
                .iter()
                .rposition(|&b| b != 0)
                .map_or(0, |p| p + 1);
            let name = std::str::from_utf8(&name_bytes[..end])
                .map_err(|_| "has a section name that is not UTF-8".to_string())?
                .to_string();
            let s = Section {
                name,
                virtual_size: u32_at(raw, 8)?,
                virtual_address: u32_at(raw, 12)?,
                size_of_raw_data: u32_at(raw, 16)?,
                pointer_to_raw_data: u32_at(raw, 20)?,
            };
            let mut errors = 0;
            if u64::from(s.size_of_raw_data) + u64::from(s.pointer_to_raw_data) > len {
                errors += 1;
            }
            if u64::from(adjust_raw(s.pointer_to_raw_data)) > len {
                errors += 1;
            }
            if u64::from(s.virtual_size) > MAX_VA {
                errors += 1;
            }
            if u64::from(adjust_section(
                s.virtual_address,
                section_alignment,
                file_alignment,
            )) > MAX_VA
            {
                errors += 1;
            }
            if file_alignment != 0 && !s.pointer_to_raw_data.is_multiple_of(file_alignment) {
                errors += 1;
            }
            if errors >= 3 {
                break;
            }
            sections.push(s);
        }
        sections.sort_by_key(|s| s.virtual_address);
        let offset = if count > 0 && !sections.is_empty() {
            table + 40 * count
        } else {
            table
        };
        let lowest = sections
            .iter()
            .filter(|s| s.pointer_to_raw_data > 0)
            .map(|s| adjust_raw(s.pointer_to_raw_data) as usize)
            .min();
        let header_end = match lowest {
            Some(l) if l != 0 && l >= offset => l,
            _ => offset,
        };
        let mut image = data[..header_end.min(data.len())].to_vec();
        for s in &sections {
            if s.virtual_size == 0 && s.size_of_raw_data == 0 {
                continue;
            }
            let srd = u64::from(s.size_of_raw_data);
            let prd = u64::from(adjust_raw(s.pointer_to_raw_data));
            let va = u64::from(adjust_section(
                s.virtual_address,
                section_alignment,
                file_alignment,
            ));
            if srd > len || prd > len || srd + prd > len || va >= MAX_VA {
                continue;
            }
            let va = va as usize;
            if va > image.len() {
                image.resize(va, 0);
            } else {
                image.truncate(va);
            }
            // section.get_data()
            let mut start = adjust_raw(s.pointer_to_raw_data) as usize;
            if section_alignment < 0x1000 && s.pointer_to_raw_data == s.virtual_address {
                start = s.virtual_address as usize;
            }
            let end = (start + s.size_of_raw_data as usize)
                .min(s.pointer_to_raw_data as usize + s.size_of_raw_data as usize)
                .min(data.len());
            if start < end {
                image.extend_from_slice(&data[start..end]);
            }
        }
        Ok(Pe { image, sections })
    }

    /// `{name: (VirtualAddress, Misc_VirtualSize)}[name]` (the last section of that name).
    pub fn section(&self, name: &str) -> Result<(usize, usize), String> {
        self.sections
            .iter()
            .rev()
            .find(|s| s.name == name)
            .map(|s| (s.virtual_address as usize, s.virtual_size as usize))
            .ok_or_else(|| format!("has no {name} section"))
    }
}
