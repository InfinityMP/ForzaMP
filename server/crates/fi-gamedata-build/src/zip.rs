//! A bounded reader of one member of a zip archive (the game's stringtable zips): the central
//! directory, stored or deflated members, CRC-32 checked, as Python's `zipfile.ZipFile.read`.

/// The largest member inflated.
pub const MAX_MEMBER: usize = 16 << 20;

/// The bytes of member `name` of the archive `zip` (the last central-directory entry of that
/// name, as `zipfile` resolves it); `Err` says why not.
pub fn read_member(zip: &[u8], name: &str) -> Result<Vec<u8>, String> {
    let u16_at = |at: usize| -> Result<usize, String> {
        zip.get(at..at + 2)
            .map(|b| usize::from(u16::from_le_bytes([b[0], b[1]])))
            .ok_or_else(|| "is truncated".to_string())
    };
    let u32_at = |at: usize| -> Result<u32, String> {
        zip.get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .ok_or_else(|| "is truncated".to_string())
    };
    // The end-of-central-directory record: within the last 64 KiB + 22 bytes.
    let lowest = zip.len().saturating_sub(22 + 0xFFFF);
    let eocd = (lowest..=zip.len().saturating_sub(22))
        .rev()
        .find(|&i| zip[i..].starts_with(b"PK\x05\x06"))
        .ok_or("is not a zip archive")?;
    let entries = u16_at(eocd + 10)?;
    let cd_size = u32_at(eocd + 12)? as usize;
    let cd_at = u32_at(eocd + 16)? as usize;
    if entries == 0xFFFF || cd_at == 0xFFFF_FFFF {
        return Err("is a ZIP64 archive".into());
    }
    if cd_at.checked_add(cd_size).is_none_or(|end| end > eocd) {
        return Err("has a central directory outside it".into());
    }
    let mut at = cd_at;
    let mut found = None;
    for _ in 0..entries {
        if u32_at(at)? != 0x0201_4B50 {
            return Err("has a bad central directory".into());
        }
        let flags = u16_at(at + 8)?;
        let method = u16_at(at + 10)?;
        let crc = u32_at(at + 16)?;
        let packed = u32_at(at + 20)? as usize;
        let size = u32_at(at + 24)? as usize;
        let nlen = u16_at(at + 28)?;
        let xlen = u16_at(at + 30)?;
        let clen = u16_at(at + 32)?;
        let local = u32_at(at + 42)? as usize;
        let raw = zip.get(at + 46..at + 46 + nlen).ok_or("is truncated")?;
        if raw == name.as_bytes() {
            found = Some((flags, method, crc, packed, size, local));
        }
        at += 46 + nlen + xlen + clen;
    }
    let (flags, method, crc, packed, size, local) =
        found.ok_or_else(|| format!("has no member {name}"))?;
    if flags & 1 != 0 {
        return Err(format!("{name} is encrypted"));
    }
    if size > MAX_MEMBER {
        return Err(format!("{name} is larger than {MAX_MEMBER} bytes"));
    }
    if u32_at(local)? != 0x0403_4B50 {
        return Err(format!("{name} has a bad local header"));
    }
    let data_at = local + 30 + u16_at(local + 26)? + u16_at(local + 28)?;
    let data = zip.get(data_at..data_at + packed).ok_or("is truncated")?;
    let out = match method {
        0 => data.to_vec(),
        8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, MAX_MEMBER)
            .map_err(|_| format!("{name} does not inflate"))?,
        m => return Err(format!("{name} uses compression method {m}")),
    };
    if out.len() != size || crc32(&out) != crc {
        return Err(format!("{name} fails its CRC-32"));
    }
    Ok(out)
}

/// CRC-32 (IEEE), bitwise.
pub fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, slot) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
        *slot = c;
    }
    let mut crc = !0u32;
    for &b in data {
        crc = table[((crc ^ u32::from(b)) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}
