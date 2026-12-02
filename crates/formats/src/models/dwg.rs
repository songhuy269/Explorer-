//! AutoCAD drawings (`.dwg`, `.dwt`): the format version from the first six bytes, and the
//! preview picture AutoCAD stores when it saves (R13 and later). The header's bytes 13–16 point
//! to an image section: a sentinel, then a list of entries (1 header, 2 BMP, 3 WMF, 6 PNG). The
//! BMP is a bare DIB, wrapped into a BMP file here. WMF previews (very old files) are skipped.

use std::io::{Read, Seek};

use super::{Fact, ModelInfo, Picture, dib_to_bmp, read_at, u32_le};

const SENTINEL: [u8; 16] = [
    0x1F, 0x25, 0x6D, 0x07, 0xD4, 0x36, 0x28, 0x28, 0x9D, 0x57, 0xCA, 0x3F, 0x9D, 0x44, 0x10, 0x2B,
];
/// Preview images are small (a few hundred KB at most).
const IMAGE_MAX: u32 = 8 << 20;

/// The AutoCAD release a format code belongs to.
pub fn release(code: &str) -> Option<&'static str> {
    Some(match code {
        "MC0.0" => "R1.0",
        "AC1.2" => "R1.2",
        "AC1.4" => "R1.4",
        "AC1.50" => "R2.0",
        "AC2.10" => "R2.10",
        "AC1001" => "R2.2",
        "AC1002" => "R2.5",
        "AC1003" => "R2.6",
        "AC1004" => "R9",
        "AC1006" => "R10",
        "AC1009" => "R11/R12",
        "AC1012" => "R13",
        "AC1014" => "R14",
        "AC1015" => "AutoCAD 2000–2002",
        "AC1018" => "AutoCAD 2004–2006",
        "AC1021" => "AutoCAD 2007–2009",
        "AC1024" => "AutoCAD 2010–2012",
        "AC1027" => "AutoCAD 2013–2017",
        "AC1032" => "AutoCAD 2018+",
        _ => return None,
    })
}

/// The version and preview picture of a drawing; `None` if it isn't a DWG file.
pub fn info<R: Read + Seek>(reader: &mut R, len: u64) -> Option<ModelInfo> {
    let head = read_at(reader, 0, 0x20.min(usize::try_from(len).ok()?))?;
    let code: String = head
        .get(..6)?
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| char::from(c))
        .collect();
    if !(code.starts_with("AC") || code.starts_with("MC")) {
        return None;
    }
    let mut info = ModelInfo::default();
    info.facts.push(Fact::key(
        "dwg_version",
        release(&code).map_or_else(|| code.clone(), |r| format!("{r} ({code})")),
    ));
    if code.as_str() >= "AC1012"
        && let Some(address) = u32_le(&head, 0x0D)
    {
        info.picture = preview(reader, u64::from(address), len);
    }
    Some(info)
}

fn preview<R: Read + Seek>(reader: &mut R, address: u64, len: u64) -> Option<Picture> {
    if address == 0 || address + 21 > len {
        return None;
    }
    let head = read_at(reader, address, 21)?;
    if head[..16] != SENTINEL {
        return None;
    }
    let count = usize::from(head[20]);
    let list = read_at(reader, address + 21, count * 9)?;
    let mut bmp = None;
    let mut png = None;
    for e in list.chunks_exact(9) {
        let (code, start, size) = (e[0], u32_le(e, 1)?, u32_le(e, 5)?);
        if size == 0 || size > IMAGE_MAX || u64::from(start) + u64::from(size) > len {
            continue;
        }
        match code {
            2 => bmp = Some((start, size)),
            6 => png = Some((start, size)),
            _ => {}
        }
    }
    if let Some((start, size)) = png {
        let bytes = read_at(reader, u64::from(start), size as usize)?;
        return Some(Picture::Encoded(bytes));
    }
    let (start, size) = bmp?;
    let dib = read_at(reader, u64::from(start), size as usize)?;
    dib_to_bmp(&dib).map(Picture::Encoded)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn dwg_with_bmp() -> (Vec<u8>, Vec<u8>) {
        let mut dib = Vec::new();
        dib.extend_from_slice(&40u32.to_le_bytes());
        dib.extend_from_slice(&2i32.to_le_bytes());
        dib.extend_from_slice(&1i32.to_le_bytes());
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&8u16.to_le_bytes());
        dib.extend_from_slice(&[0; 24]);
        dib.extend(std::iter::repeat_n(0, 256 * 4));
        dib.extend_from_slice(&[1, 2, 0, 0]);
        let mut file = b"AC1032".to_vec();
        file.resize(0x80, 0);
        let address = 0x80u32;
        file[0x0D..0x11].copy_from_slice(&address.to_le_bytes());
        file.extend_from_slice(&SENTINEL);
        file.extend_from_slice(&0u32.to_le_bytes());
        file.push(1);
        let start = file.len() as u32 + 9;
        file.push(2);
        file.extend_from_slice(&start.to_le_bytes());
        file.extend_from_slice(&(dib.len() as u32).to_le_bytes());
        file.extend_from_slice(&dib);
        (file, dib)
    }

    #[test]
    fn version_and_bmp_preview() {
        let (file, dib) = dwg_with_bmp();
        let len = file.len() as u64;
        let info = info(&mut Cursor::new(file), len).unwrap();
        assert_eq!(
            info.facts,
            [Fact::key("dwg_version", "AutoCAD 2018+ (AC1032)")]
        );
        assert_eq!(info.picture, dib_to_bmp(&dib).map(Picture::Encoded));
    }

    #[test]
    fn version_without_preview() {
        let mut file = b"AC1015".to_vec();
        file.resize(64, 0);
        let info = info(&mut Cursor::new(file), 64).unwrap();
        assert!(info.picture.is_none());
        assert_eq!(info.facts[0].value, "AutoCAD 2000–2002 (AC1015)");
    }

    #[test]
    fn not_a_drawing() {
        let file = b"PK\x03\x04 something else entirely....".to_vec();
        let len = file.len() as u64;
        assert!(info(&mut Cursor::new(file), len).is_none());
    }
}
