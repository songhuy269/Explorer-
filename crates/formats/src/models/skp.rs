//! SketchUp models (`.skp`, and `.skb` backups): the thumbnail SketchUp stores as a PNG in the
//! file, and the version in the header (`\xFF\xFE\xFF\x0ESketchUp Model` in UTF-16, then
//! `{23.1.340}`). The model itself is not read.

use std::io::{Read, Seek};

use super::{Fact, ModelInfo, Picture, find_png, read_at};

/// The thumbnail sits near the start; this much is searched.
const HEAD: u64 = 8 << 20;

/// The version and thumbnail of a SketchUp model; `None` if it isn't one.
pub fn info<R: Read + Seek>(reader: &mut R, len: u64) -> Option<ModelInfo> {
    let head = read_at(reader, 0, usize::try_from(len.min(HEAD)).ok()?)?;
    let marker: Vec<u8> = "SketchUp Model"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let at = super::find(&head[..head.len().min(256)], &marker)?;
    let mut info = ModelInfo::default();
    if let Some(version) = version(&head[at + marker.len()..]) {
        let major = version.split('.').next().unwrap_or_default();
        // 2013 and later number by the year's last two digits (13 = 2013); 8 and before don't.
        let name = match major.parse::<u32>() {
            Ok(n @ 13..=99) => format!("SketchUp 20{n} ({version})"),
            Ok(_) => format!("SketchUp {major} ({version})"),
            Err(_) => version,
        };
        info.facts.push(Fact::key("sketchup_version", name));
    }
    info.picture = find_png(&head).map(|png| Picture::Encoded(png.to_vec()));
    Some(info)
}

/// The `{major.minor.build}` that follows the marker, within a few dozen bytes.
fn version(after: &[u8]) -> Option<String> {
    let text: String = after
        .get(..after.len().min(96))?
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .map(|u| char::from_u32(u32::from(u)).unwrap_or('\u{fffd}'))
        .collect();
    let open = text.find('{')?;
    let close = open + text[open..].find('}')?;
    let inner = &text[open + 1..close];
    (!inner.is_empty() && inner.chars().all(|c| c.is_ascii_digit() || c == '.'))
        .then(|| inner.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn version_and_thumbnail() {
        let mut file = vec![0xFF, 0xFE, 0xFF, 0x0E];
        file.extend("SketchUp Model".encode_utf16().flat_map(u16::to_le_bytes));
        file.extend([0xFF, 0xFE, 0xFF, 0x0A]);
        file.extend("{23.1.340}".encode_utf16().flat_map(u16::to_le_bytes));
        file.extend_from_slice(&[9; 40]);
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend_from_slice(&0u32.to_be_bytes());
        png.extend_from_slice(b"IEND");
        png.extend_from_slice(&[0; 4]);
        file.extend_from_slice(&png);
        file.extend_from_slice(&[3; 100]);
        let len = file.len() as u64;
        let info = info(&mut Cursor::new(file), len).unwrap();
        assert_eq!(
            info.facts,
            [Fact::key("sketchup_version", "SketchUp 2023 (23.1.340)")]
        );
        assert_eq!(info.picture, Some(Picture::Encoded(png)));
    }

    #[test]
    fn not_sketchup() {
        let file = vec![0u8; 500];
        assert!(info(&mut Cursor::new(file), 500).is_none());
    }
}
