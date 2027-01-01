//! Pictures of formats neither SH nor Windows shows, and the picture that programs keep in their
//! files of the work in it.

use std::io::{BufReader, Read, Seek};
use std::path::Path;

use image::ImageFormat;

use super::{Doc, broken};
use crate::Error;

/// Where programs keep a picture of the work in a file that is a zip, best first.
const KEPT: &[(&str, &[&str])] = &[
    ("kra", &["mergedimage.png", "preview.png"]),
    ("ora", &["mergedimage.png", "Thumbnails/thumbnail.png"]),
    ("sketch", &["previews/preview.png"]),
    ("procreate", &["QuickLook/Thumbnail.png"]),
    ("fig", &["thumbnail.png"]),
    ("xd", &["preview.png", "thumbnail.png"]),
    (
        "cdr",
        &[
            "previews/page1.png",
            "previews/thumbnail.png",
            "metadata/thumbnails/page1.bmp",
            "metadata/thumbnails/thumbnail.bmp",
        ],
    ),
    ("fcstd", &["thumbnails/Thumbnail.png"]),
    ("f3d", &["thumbnail.png", "Previews/small.png"]),
    ("3dxml", &["Thumbnail.png"]),
    ("dwfx", &["thumbnail.png"]),
    ("pages", &["preview.jpg", "QuickLook/Thumbnail.jpg"]),
    ("numbers", &["preview.jpg", "QuickLook/Thumbnail.jpg"]),
    ("key", &["preview.jpg", "QuickLook/Thumbnail.jpg"]),
    ("cbz", &[]),
];

fn format(ext: &str) -> Option<ImageFormat> {
    Some(match ext {
        "tga" | "icb" | "vda" | "vst" => ImageFormat::Tga,
        "dds" => ImageFormat::Dds,
        "hdr" | "pic" => ImageFormat::Hdr,
        "exr" => ImageFormat::OpenExr,
        "qoi" => ImageFormat::Qoi,
        "pbm" | "pgm" | "ppm" | "pnm" | "pam" => ImageFormat::Pnm,
        "ff" => ImageFormat::Farbfeld,
        _ => return None,
    })
}

pub(super) fn whole(ext: &str) -> bool {
    format(ext).is_some() || matches!(ext, "pcx" | "kra" | "ora")
}

pub(super) fn reads(ext: &str) -> bool {
    format(ext).is_some()
        || KEPT.iter().any(|(e, _)| *e == ext)
        || matches!(ext, "pcx" | "blend" | "sldprt" | "sldasm" | "slddrw")
}

pub(super) fn read(path: &Path, ext: &str, side: u32) -> Result<Doc, Error> {
    let wrong = |e: image::ImageError| Error::Unreadable(e.to_string());
    let mut file = BufReader::new(std::fs::File::open(path)?);
    if let Some(format) = format(ext) {
        let image = image::ImageReader::with_format(file, format)
            .decode()
            .map_err(wrong)?;
        let image = match image {
            // Light without an upper end: brought into what a screen shows.
            image::DynamicImage::ImageRgb32F(_) | image::DynamicImage::ImageRgba32F(_) => {
                toned(&image)
            }
            image => image,
        };
        return Ok(picture(image, side, true));
    }
    match ext {
        "pcx" => {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)?;
            pcx(&bytes, side)
        }
        "blend" => blend(file, side),
        "sldprt" | "sldasm" | "slddrw" => {
            let len = std::fs::metadata(path)?.len();
            let bytes = arke_formats::models::cfb::Cfb::open(&mut file, len)
                .and_then(|mut f| {
                    f.stream("PreviewPNG", 64 << 20)
                        .or_else(|| f.stream("Preview", 64 << 20))
                })
                .ok_or(Error::Nothing)?;
            let start = bytes
                .windows(4)
                .position(|w| w == b"\x89PNG")
                .ok_or(Error::Nothing)?;
            image::load_from_memory(&bytes[start..])
                .map(|i| picture(i, side, false))
                .map_err(wrong)
        }
        _ => kept(file, ext, side),
    }
}

fn kept(file: impl Read + Seek, ext: &str, side: u32) -> Result<Doc, Error> {
    let mut zip = zip::ZipArchive::new(file).map_err(|e| Error::Unreadable(e.to_string()))?;
    let names = KEPT
        .iter()
        .find(|(e, _)| *e == ext)
        .map_or(&[][..], |(_, n)| n);
    let mut wanted: Vec<String> = names.iter().map(|n| (*n).to_owned()).collect();
    if ext == "cbz" {
        // A comic: its first page.
        let mut pages: Vec<String> = zip
            .file_names()
            .filter_map(|n| n.ok().map(std::borrow::Cow::into_owned))
            .filter(|n| {
                let n = n.to_ascii_lowercase();
                !n.contains("__macosx")
                    && [".jpg", ".jpeg", ".png", ".webp", ".gif"]
                        .iter()
                        .any(|e| n.ends_with(e))
            })
            .collect();
        pages.sort();
        wanted.extend(pages.into_iter().next());
    }
    for name in wanted {
        let Ok(part) = zip.by_name(&name) else {
            continue;
        };
        let mut bytes = Vec::new();
        part.take(256 << 20).read_to_end(&mut bytes)?;
        if let Ok(image) = image::load_from_memory(&bytes) {
            return Ok(picture(image, side, matches!(ext, "kra" | "ora")));
        }
    }
    Err(Error::Nothing)
}

fn picture(image: image::DynamicImage, side: u32, own: bool) -> Doc {
    let size = (image.width(), image.height());
    let side = side.max(16);
    let image = if size.0.max(size.1) > side {
        image.thumbnail(side, side)
    } else {
        image
    };
    let rgba = image.into_rgba8();
    Doc::Picture {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
        own: own.then_some(size),
    }
}

/// Light values as a photo of them: the middle of the picture at a middle gray, the brightest
/// parts eased in.
fn toned(image: &image::DynamicImage) -> image::DynamicImage {
    let light = image.to_rgba32f();
    let of =
        |p: &image::Rgba<f32>| (0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]).clamp(1e-6, 1e6);
    let (sum, count) = light
        .pixels()
        .filter(|p| p[3] > 0.)
        .step_by(7)
        .fold((0_f64, 0_f64), |(s, n), p| {
            (s + f64::from(of(p).ln()), n + 1.)
        });
    let middle = if count > 0. {
        (sum / count).exp()
    } else {
        0.18
    } as f32;
    let scale = (0.18 / middle.max(1e-4)).clamp(0.05, 20.);
    let to_byte = |v: f32| {
        let v = v.max(0.) * scale;
        let v = v * (1. + v / 16.) / (1. + v);
        let v = if v <= 0.003_130_8 {
            12.92 * v
        } else {
            1.055 * v.powf(1. / 2.4) - 0.055
        };
        (v.clamp(0., 1.) * 255. + 0.5) as u8
    };
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_fn(
        light.width(),
        light.height(),
        |x, y| {
            let p = light.get_pixel(x, y);
            let alpha = (p[3].clamp(0., 1.) * 255. + 0.5) as u8;
            image::Rgba([to_byte(p[0]), to_byte(p[1]), to_byte(p[2]), alpha])
        },
    ))
}

fn pcx(b: &[u8], side: u32) -> Result<Doc, Error> {
    let word = |at| super::u16_at(b, at).map(u32::from);
    let short = || broken("a short picture");
    if b.first() != Some(&10) {
        return Err(broken("not a picture"));
    }
    let (bits, planes) = (b[3], usize::from(*b.get(65).ok_or_else(short)?));
    let side_of = |from, to| Some((word(to)?.checked_sub(word(from)?)? + 1) as usize);
    let (w, h) = (
        side_of(4, 8).ok_or_else(short)?,
        side_of(6, 10).ok_or_else(short)?,
    );
    let stride = word(66).ok_or_else(short)? as usize;
    if w * h > 200_000_000 || stride * planes == 0 || (bits, planes) == (0, 0) {
        return Err(broken("sizes that can't be"));
    }
    let mut data = Vec::with_capacity(stride * planes * h);
    let mut at = 128;
    while data.len() < stride * planes * h {
        let Some(&v) = b.get(at) else {
            break;
        };
        at += 1;
        if v >= 0xC0 {
            let Some(&again) = b.get(at) else {
                break;
            };
            at += 1;
            data.extend(std::iter::repeat_n(again, usize::from(v & 0x3F)));
        } else {
            data.push(v);
        }
    }
    data.resize(stride * planes * h, 0);
    let palette = b
        .len()
        .checked_sub(769)
        .filter(|&p| b[p] == 12)
        .map(|p| &b[p + 1..]);
    let image = image::RgbaImage::from_fn(w as u32, h as u32, |x, y| {
        let (x, y) = (x as usize, y as usize);
        let line = &data[y * stride * planes..];
        let of = |plane: usize| line.get(plane * stride + x).copied().unwrap_or(0);
        let look = |table: &[u8], i: usize| {
            let c = table.get(i * 3..i * 3 + 3).unwrap_or(&[0; 3]);
            image::Rgba([c[0], c[1], c[2], 255])
        };
        match (bits, planes, palette) {
            (8, 3 | 4, _) => image::Rgba([of(0), of(1), of(2), 255]),
            (8, 1, Some(palette)) => look(palette, usize::from(of(0))),
            (8, ..) => image::Rgba([of(0), of(0), of(0), 255]),
            _ => {
                let bits = usize::from(bits.clamp(1, 4));
                let index = (0..planes).fold(0, |i, plane| {
                    let byte = line
                        .get(plane * stride + x * bits / 8)
                        .copied()
                        .unwrap_or(0);
                    let part = usize::from(byte) >> (8 - bits - x * bits % 8) & ((1 << bits) - 1);
                    i | part << (plane * bits)
                });
                if bits * planes == 1 {
                    let v = if index == 0 { 0 } else { 255 };
                    image::Rgba([v, v, v, 255])
                } else {
                    look(&b[16..64], index)
                }
            }
        }
    });
    Ok(picture(image.into(), side, true))
}

/// Blender keeps a small picture of the scene at the file's start.
fn blend(mut file: impl Read, side: u32) -> Result<Doc, Error> {
    let mut head = vec![0; 4];
    file.read_exact(&mut head)?;
    let mut rest: Box<dyn Read> = match head[..] {
        [0x1F, 0x8B, ..] => Box::new(flate2::read::GzDecoder::new(
            std::io::Cursor::new(head.clone()).chain(file),
        )),
        [0x28, 0xB5, 0x2F, 0xFD] => Box::new(
            ruzstd::decoding::StreamingDecoder::new(std::io::Cursor::new(head.clone()).chain(file))
                .map_err(|e| Error::Unreadable(e.to_string()))?,
        ),
        _ => Box::new(std::io::Cursor::new(head.clone()).chain(file)),
    };
    let mut head = [0; 12];
    rest.read_exact(&mut head)?;
    if &head[..7] != b"BLENDER" {
        return Err(broken("not a scene"));
    }
    // `-` eight-byte places, `_` four; from 5.0 on the header is longer (`BLENDER17-01v0500`).
    let long = head[7].is_ascii_digit();
    let pointer = if head[7] == b'_' { 4 } else { 8 };
    if long {
        let mut more = [0; 5];
        rest.read_exact(&mut more)?;
    }
    for _ in 0..40 {
        let (code, len) = if long {
            let mut b = [0; 32];
            rest.read_exact(&mut b)?;
            (
                [b[0], b[1], b[2], b[3]],
                u64::from_le_bytes(b[16..24].try_into().unwrap_or_default()),
            )
        } else {
            let mut b = vec![0; 16 + pointer];
            rest.read_exact(&mut b)?;
            (
                [b[0], b[1], b[2], b[3]],
                u64::from(super::u32_at(&b, 4).unwrap_or(0)),
            )
        };
        if &code == b"TEST" {
            let mut data = Vec::new();
            rest.take(len.min(64 << 20)).read_to_end(&mut data)?;
            let (Some(w), Some(h)) = (super::u32_at(&data, 0), super::u32_at(&data, 4)) else {
                break;
            };
            let pixels = data.split_off(8.min(data.len()));
            let image = image::RgbaImage::from_raw(w, h, pixels).ok_or(Error::Nothing)?;
            let image = image::imageops::flip_vertical(&image);
            return Ok(picture(image.into(), side, false));
        }
        if matches!(&code, b"ENDB" | b"DNA1") || len > 64 << 20 {
            break;
        }
        std::io::copy(&mut (&mut rest).take(len), &mut std::io::sink())?;
    }
    Err(Error::Nothing)
}
