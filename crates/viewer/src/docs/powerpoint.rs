//! PowerPoint's binary presentations (`.ppt`, 97 to 2003), by `[MS-PPT]`: each slide's title and
//! text.

use std::collections::HashMap;

use super::{Doc, Slide, at, broken, compound, u16_at, u32_at, utf16};
use crate::Error;

/// Slides read at most.
const MAX_SLIDES: usize = 600;

/// A record: its instance, kind and content.
struct Record<'b> {
    instance: u16,
    kind: u16,
    data: &'b [u8],
}

fn record(b: &[u8], from: usize) -> Option<Record<'_>> {
    let start = from.checked_add(8)?;
    let len = at(b, from + 4)?;
    Some(Record {
        instance: u16_at(b, from)? >> 4,
        kind: u16_at(b, from + 2)?,
        data: b.get(start..start.checked_add(len)?.min(b.len()))?,
    })
}

fn records(b: &[u8]) -> impl Iterator<Item = Record<'_>> {
    let mut from = 0;
    std::iter::from_fn(move || {
        let r = record(b, from)?;
        from += 8 + r.data.len();
        Some(r)
    })
}

pub(super) fn read(bytes: &[u8]) -> Result<Doc, Error> {
    let mut streams = compound(bytes)?;
    let Some(file) = streams.get("PowerPoint Document") else {
        return super::odf::slides_package(bytes);
    };
    let user = streams
        .get("Current User")
        .ok_or_else(|| broken("no user stream"))?;
    if u32_at(&user, 12) == Some(0xF3D1_C4DF) {
        return Err(Error::Protected);
    }
    // Where each numbered part is now: the newest save's word counts.
    let mut places: HashMap<u32, usize> = HashMap::new();
    let mut edit = at(&user, 16).unwrap_or(0);
    let mut root = None;
    for _ in 0..1_000 {
        let Some(r) = record(&file, edit).filter(|r| r.kind == 4085) else {
            break;
        };
        root = root.or_else(|| u32_at(r.data, 16));
        if let Some(list) = at(r.data, 12).and_then(|p| record(&file, p)) {
            let mut pos = 0;
            while let Some(head) = u32_at(list.data, pos) {
                pos += 4;
                for i in 0..head >> 20 {
                    if let Some(place) = at(list.data, pos) {
                        places.entry((head & 0xF_FFFF) + i).or_insert(place);
                    }
                    pos += 4;
                }
            }
        }
        match at(r.data, 8) {
            Some(before) if before != 0 && before < edit => edit = before,
            _ => break,
        }
    }
    let document = root
        .and_then(|id| places.get(&id))
        .and_then(|&p| record(&file, p))
        .filter(|r| r.kind == 1000)
        .ok_or_else(|| broken("no document"))?;
    let mut slides = Vec::new();
    for list in records(document.data).filter(|r| r.kind == 4080 && r.instance == 0) {
        let mut title_next = false;
        for r in records(list.data) {
            match r.kind {
                1011 => {
                    if slides.len() >= MAX_SLIDES {
                        break;
                    }
                    slides.push((u32_at(r.data, 0).unwrap_or(0), Slide::default()));
                }
                3999 => title_next = is_title(r.data),
                4000 | 4008 => {
                    if let Some((_, slide)) = slides.last_mut() {
                        put(slide, title_next, &text(&r));
                    }
                }
                _ => {}
            }
        }
    }
    let slides = slides
        .into_iter()
        .map(|(id, mut slide)| {
            if let Some(part) = places.get(&id).and_then(|&p| record(&file, p)) {
                shapes(part.data, &mut slide, 0);
            }
            slide
        })
        .collect();
    Ok(Doc::Slides(slides))
}

fn is_title(data: &[u8]) -> bool {
    matches!(u32_at(data, 0), Some(0 | 6))
}

fn text(r: &Record<'_>) -> String {
    if r.kind == 4000 {
        utf16(r.data)
    } else {
        r.data.iter().map(|&b| char::from(b)).collect()
    }
}

fn put(slide: &mut Slide, title: bool, text: &str) {
    let clean = |t: &str| t.replace('\x0B', " ").trim().to_owned();
    if title && slide.title.is_empty() {
        slide.title = clean(&text.replace('\r', " "));
        return;
    }
    for line in text.split('\r').map(clean).filter(|l| !l.is_empty()) {
        // `*` stands for the slide's number or date.
        if line != "*" && slide.lines.len() < 200 {
            slide.lines.push((0, line));
        }
    }
}

/// The text in a slide's own shapes.
fn shapes(data: &[u8], slide: &mut Slide, depth: u8) {
    if depth > 12 {
        return;
    }
    let mut title = false;
    for r in records(data) {
        match r.kind {
            3999 => title = is_title(r.data),
            4000 | 4008 => put(slide, title, &text(&r)),
            // The drawing, its groups and shapes, a shape's text.
            1036 | 0xF002 | 0xF003 | 0xF004 | 0xF00D => shapes(r.data, slide, depth + 1),
            _ => {}
        }
    }
}
