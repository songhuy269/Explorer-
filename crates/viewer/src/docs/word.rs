//! Word's binary documents (`.doc`, Word 6 to 2003), by `[MS-DOC]`: the text by its pieces, and of
//! the formatting what shapes a page: headings, lists, tables, bold and italic.

use std::collections::HashMap;

use super::{Block, Doc, Page, at, broken, compound, u16_at, u32_at};
use crate::Error;

/// What a paragraph's properties say.
#[derive(Clone, Copy, Debug, Default)]
struct Para {
    style: u16,
    table: bool,
    row_end: bool,
    list: bool,
    depth: u8,
}

#[derive(Clone, Copy, Debug, Default)]
struct Letters {
    bold: bool,
    italic: bool,
    hidden: bool,
}

/// Formatting by where in the file it holds: first byte, the byte after the last.
type Runs<T> = Vec<(u32, u32, T)>;

/// The instructions in a property list: code and operand.
fn sprms(mut list: &[u8], mut each: impl FnMut(u16, &[u8])) {
    while let Some(code) = u16_at(list, 0) {
        let rest = &list[2..];
        let (skip, len) = match code >> 13 {
            0 | 1 => (0, 1),
            2 | 4 | 5 => (0, 2),
            3 => (0, 4),
            7 => (0, 3),
            _ if code == 0xD608 => (
                2,
                usize::from(u16_at(rest, 0).unwrap_or(1)).saturating_sub(1),
            ),
            _ => (1, usize::from(rest.first().copied().unwrap_or(0))),
        };
        let Some(operand) = rest.get(skip..skip + len) else {
            return;
        };
        each(code, operand);
        list = &rest[skip + len..];
    }
}

/// The pages of formatting a table in the file points to: for each run the bytes of its
/// properties' place in its page.
fn pages<T>(
    file: &[u8],
    table: &[u8],
    entry: (Option<usize>, Option<usize>),
    step: usize,
    parse: impl Fn(&[u8], usize) -> Option<T>,
) -> Runs<T> {
    let (Some(from), Some(len)) = entry else {
        return Vec::new();
    };
    let Some(plc) = table.get(from..from.saturating_add(len)) else {
        return Vec::new();
    };
    let n = plc.len().saturating_sub(4) / 8;
    let mut runs = Vec::new();
    for i in 0..n {
        let Some(page) = at(plc, (n + 1 + i) * 4).map(|p| (p & 0x3F_FFFF) * 512) else {
            break;
        };
        let Some(page) = file.get(page..page + 512) else {
            continue;
        };
        let count = usize::from(page[511]);
        for r in 0..count {
            let (Some(a), Some(b)) = (u32_at(page, r * 4), u32_at(page, r * 4 + 4)) else {
                break;
            };
            let Some(&place) = page.get((count + 1) * 4 + r * step) else {
                break;
            };
            if place != 0
                && let Some(found) = parse(page, usize::from(place) * 2)
            {
                runs.push((a, b, found));
            }
        }
    }
    runs.sort_by_key(|r| r.0);
    runs
}

fn lookup<T: Copy + Default>(runs: &Runs<T>, place: u32) -> (T, u32) {
    let i = runs.partition_point(|r| r.0 <= place);
    let next = runs.get(i).map_or(u32::MAX, |r| r.0);
    match i.checked_sub(1).map(|i| &runs[i]) {
        Some((_, end, found)) if place < *end => (*found, *end),
        _ => (T::default(), next),
    }
}

fn on(operand: &[u8]) -> bool {
    matches!(operand.first(), Some(1 | 0x81))
}

/// The heading level of each style that is one.
fn headings(table: &[u8], entry: (Option<usize>, Option<usize>)) -> HashMap<u16, u8> {
    let mut found = HashMap::new();
    let (Some(from), Some(len)) = entry else {
        return found;
    };
    let Some(sheet) = table.get(from..from.saturating_add(len)) else {
        return found;
    };
    let Some(head) = u16_at(sheet, 0) else {
        return found;
    };
    let mut pos = 2 + usize::from(head);
    for index in 0..u16_at(sheet, 2).unwrap_or(0) {
        let Some(size) = u16_at(sheet, pos) else {
            break;
        };
        if let Some(kind) = u16_at(sheet, pos + 2).filter(|_| size >= 2) {
            match kind & 0xFFF {
                level @ 1..=9 => found.insert(index, level as u8),
                62 => found.insert(index, 1),
                _ => None,
            };
        }
        pos += 2 + usize::from(size) + usize::from(size % 2);
    }
    found
}

pub(super) fn read(bytes: &[u8]) -> Result<Doc, Error> {
    let mut streams = compound(bytes)?;
    let Some(file) = streams.get("WordDocument") else {
        // A newer document under the old name.
        return super::odf::word_package(bytes);
    };
    let magic = u16_at(&file, 0).ok_or_else(|| broken("no header"))?;
    let flags = u16_at(&file, 0x0A).unwrap_or(0);
    if flags & 0x100 != 0 {
        return Err(Error::Protected);
    }
    let version = u16_at(&file, 2).unwrap_or(0);
    if magic != 0xA5EC || version < 0xC1 {
        return Ok(old(&file, version));
    }
    let table = streams
        .get(if flags & 0x200 == 0 {
            "0Table"
        } else {
            "1Table"
        })
        .ok_or_else(|| broken("no table stream"))?;
    let entry = |i: usize| (at(&file, 0x9A + i * 8), at(&file, 0x9E + i * 8));
    let most = u32_at(&file, 0x4C).unwrap_or(0) as usize;
    let paras = pages(&file, &table, entry(13), 13, |page, place| {
        let size = usize::from(*page.get(place)?);
        let (from, size) = if size == 0 {
            (place + 2, usize::from(*page.get(place + 1)?) * 2)
        } else {
            (place + 1, size * 2 - 1)
        };
        let list = page.get(from..(from + size).min(511))?;
        let mut para = Para {
            style: u16_at(list, 0)?,
            ..Para::default()
        };
        sprms(&list[2..], |code, operand| match code {
            0x2416 => para.table = on(operand),
            0x2417 => para.row_end = on(operand),
            0x260A => para.depth = operand.first().copied().unwrap_or(0),
            0x460B => para.list = u16_at(operand, 0).is_some_and(|n| n != 0),
            _ => {}
        });
        Some(para)
    });
    let letters = pages(&file, &table, entry(12), 1, |page, place| {
        let size = usize::from(*page.get(place)?);
        let list = page.get(place + 1..(place + 1 + size).min(511))?;
        let mut l = Letters::default();
        sprms(list, |code, operand| match code {
            0x0835 => l.bold = on(operand),
            0x0836 => l.italic = on(operand),
            0x083C => l.hidden = on(operand),
            _ => {}
        });
        Some(l)
    });
    let styles = headings(&table, entry(1));
    let mut out = Writer::new(styles);
    let pieces = pieces(&table, entry(33)).ok_or_else(|| broken("no pieces"))?;
    let mut left = most;
    for (count, place, narrow) in pieces {
        let count = count.min(left);
        left -= count;
        let step = if narrow { 1 } else { 2 };
        let mut until = 0;
        let mut high = None;
        for i in 0..count {
            let here = place + (i * step) as u32;
            let c = if narrow {
                let Some(&b) = file.get(here as usize) else {
                    break;
                };
                western(b)
            } else {
                let Some(unit) = u16_at(&file, here as usize) else {
                    break;
                };
                match (unit, high.take()) {
                    (0xD800..=0xDBFF, _) => {
                        high = Some(unit);
                        continue;
                    }
                    (_, Some(first)) => char::decode_utf16([first, unit])
                        .next()
                        .and_then(Result::ok)
                        .unwrap_or(char::REPLACEMENT_CHARACTER),
                    (_, None) => char::from_u32(unit.into()).unwrap_or(char::REPLACEMENT_CHARACTER),
                }
            };
            if here >= until {
                let (l, end) = lookup(&letters, here);
                until = end;
                out.look(l);
            }
            out.letter(c, || lookup(&paras, here).0);
        }
        if left == 0 || out.page.cut {
            break;
        }
    }
    Ok(out.finish())
}

/// The text's pieces: letters, place in the file, one byte a letter.
fn pieces(table: &[u8], entry: (Option<usize>, Option<usize>)) -> Option<Vec<(usize, u32, bool)>> {
    let (from, len) = (entry.0?, entry.1?);
    let mut clx = table.get(from..from.checked_add(len)?)?;
    while clx.first() == Some(&1) {
        clx = clx.get(3 + usize::from(u16_at(clx, 1)?)..)?;
    }
    if clx.first() != Some(&2) {
        return None;
    }
    let plc = clx.get(5..)?;
    let plc = &plc[..plc.len().min(at(clx, 1)?)];
    let n = plc.len().checked_sub(4)? / 12;
    (0..n)
        .map(|i| {
            let count = at(plc, i * 4 + 4)?.checked_sub(at(plc, i * 4)?)?;
            let place = u32_at(plc, (n + 1) * 4 + i * 8 + 2)?;
            let narrow = place & 0x4000_0000 != 0;
            let place = place & 0x3FFF_FFFF;
            Some((count, if narrow { place / 2 } else { place }, narrow))
        })
        .collect()
}

/// Word 6 and 95: the text in one run.
fn old(file: &[u8], version: u16) -> Doc {
    let (from, to) = (at(file, 0x18).unwrap_or(0), at(file, 0x1C).unwrap_or(0));
    let mut out = Writer::new(HashMap::new());
    let text = file.get(from..to.min(file.len())).unwrap_or_default();
    let count = at(file, if version < 0xC1 { 0x34 } else { 0x4C }).unwrap_or(text.len());
    for &b in &text[..count.min(text.len())] {
        out.letter(western(b), Para::default);
    }
    out.finish()
}

/// A letter of Windows' western code page.
pub(super) fn western(b: u8) -> char {
    let (text, _, _) = encoding_rs::WINDOWS_1252.decode(std::slice::from_ref(&b));
    text.chars().next().unwrap_or(' ')
}

/// Puts the letters in blocks.
struct Writer {
    page: Page,
    styles: HashMap<u16, u8>,
    hidden: bool,
    /// Fields open: whether their result has begun (what is shown)
    fields: Vec<bool>,
    row: Vec<String>,
    rows: Vec<Vec<String>>,
}

impl Writer {
    fn new(styles: HashMap<u16, u8>) -> Self {
        Self {
            page: Page::default(),
            styles,
            hidden: false,
            fields: Vec::new(),
            row: Vec::new(),
            rows: Vec::new(),
        }
    }

    fn look(&mut self, l: Letters) {
        self.page.bold = l.bold;
        self.page.italic = l.italic;
        self.hidden = l.hidden;
    }

    fn letter(&mut self, c: char, para: impl Fn() -> Para) {
        match c {
            '\x13' => self.fields.push(false),
            '\x14' => {
                if let Some(f) = self.fields.last_mut() {
                    *f = true;
                }
            }
            '\x15' => {
                self.fields.pop();
            }
            '\r' | '\x07' | '\x0C' => {
                let para = para();
                if c == '\x07' {
                    if para.row_end || (self.row.is_empty() && self.page.spans.is_empty()) {
                        self.page.spans.clear();
                        self.rows.push(std::mem::take(&mut self.row));
                    } else {
                        let text = self.page.plain();
                        self.row.push(text);
                    }
                    return;
                }
                if para.table {
                    self.page.text("\n");
                    return;
                }
                self.end_table();
                if let Some(&level) = self.styles.get(&para.style) {
                    self.page.heading(level);
                } else if para.list {
                    self.page.item(para.depth);
                } else {
                    self.page.paragraph();
                }
                if c == '\x0C' {
                    self.page.block(Block::PageBreak);
                }
            }
            _ if self.hidden || self.fields.contains(&false) => {}
            '\x0B' => self.page.text("\n"),
            '\x1E' => self.page.text("-"),
            '\x01' | '\x08' => {
                if self.row.is_empty() && self.page.spans.is_empty() {
                    self.page.block(Block::Image);
                }
            }
            '\t' => self.page.text("\t"),
            c if c < ' ' || c == '\u{FFFF}' => {}
            c => self.page.text(c.encode_utf8(&mut [0; 4])),
        }
    }

    fn end_table(&mut self) {
        if !self.rows.is_empty() {
            let spans = std::mem::take(&mut self.page.spans);
            self.page.table(std::mem::take(&mut self.rows));
            self.page.spans = spans;
        }
    }

    fn finish(mut self) -> Doc {
        self.end_table();
        self.page.finish()
    }
}
