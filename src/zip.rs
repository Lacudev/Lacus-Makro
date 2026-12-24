//! Just enough of .zip for backups and bug reports: files stored without compression.
fn crc(data: &[u8]) -> u32 {
    let mut c = !0u32;
    for b in data {
        c ^= *b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB88320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

pub fn pack(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let c = crate::util::local(crate::util::now());
    let time = (c.3 << 11 | c.4 << 5 | c.5 / 2) as u16;
    let date = (((c.0 - 1980).max(0) as u32) << 9 | c.1 << 5 | c.2) as u16;
    let (mut out, mut dir) = (Vec::new(), Vec::new());
    for (name, data) in files {
        let at = out.len() as u32;
        let mut h = Vec::new(); // the part both headers share
        for v in [20u16, 0x0800, 0, time, date] {
            h.extend(v.to_le_bytes());
        }
        for v in [crc(data), data.len() as u32, data.len() as u32] {
            h.extend(v.to_le_bytes());
        }
        h.extend((name.len() as u16).to_le_bytes());
        h.extend([0, 0]);
        out.extend(b"PK\x03\x04");
        out.extend(&h);
        out.extend(name.as_bytes());
        out.extend(data);
        dir.extend(b"PK\x01\x02\x14\x00");
        dir.extend(&h);
        dir.extend([0u8; 10]);
        dir.extend(at.to_le_bytes());
        dir.extend(name.as_bytes());
    }
    let (at, n) = (out.len() as u32, files.len() as u16);
    out.extend(&dir);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend(n.to_le_bytes());
    out.extend(n.to_le_bytes());
    out.extend((dir.len() as u32).to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0, 0]);
    out
}

/// The files of a zip made by `pack`; None if it is damaged or packed another way.
pub fn unpack(z: &[u8]) -> Option<Vec<(String, Vec<u8>)>> {
    let u16_at = |i: usize| Some(u16::from_le_bytes(z.get(i..i + 2)?.try_into().ok()?) as usize);
    let u32_at = |i: usize| Some(u32::from_le_bytes(z.get(i..i + 4)?.try_into().ok()?) as usize);
    let (mut out, mut i) = (Vec::new(), 0);
    while z.get(i..i + 4)? == b"PK\x03\x04" {
        let (how, sum, size, name, extra) = (u16_at(i + 8)?, u32_at(i + 14)?, u32_at(i + 18)?, u16_at(i + 26)?, u16_at(i + 28)?);
        let start = i + 30 + name + extra;
        let data = z.get(start..start + size)?.to_vec();
        if how != 0 || crc(&data) as usize != sum {
            return None;
        }
        out.push((String::from_utf8(z.get(i + 30..i + 30 + name)?.to_vec()).ok()?, data));
        i = start + size;
    }
    // the list of files has to follow, or part of the zip is missing
    [b"PK\x01\x02", b"PK\x05\x06"].iter().any(|m| z[i..].starts_with(*m)).then_some(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn round_trip() {
        let files = vec![("a.json".to_string(), b"{}".to_vec()), ("b.txt".to_string(), vec![7; 3000])];
        let mut z = super::pack(&files);
        assert_eq!(super::unpack(&z).unwrap(), files);
        z[40] ^= 1;
        assert!(super::unpack(&z).is_none());
        assert_eq!(super::crc(b"123456789"), 0xCBF43926);
    }
}
