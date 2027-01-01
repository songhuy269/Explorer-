//! Rich Text Format.

use std::collections::HashMap;

use encoding_rs::Encoding;

use super::{Block, Doc, Page};
use crate::Error;

#[derive(Clone)]
struct State {
    bold: bool,
    italic: bool,
    hidden: bool,
    /// Not text: fonts, colors, pictures, notes of the program's own
    skip: bool,
    fonts: bool,
    styles: bool,
    font: i32,
    /// Letters that stand for a `\u` letter
    spare: usize,
}

/// The encoding of a font's character set.
fn charset(n: i32) -> Option<&'static Encoding> {
    Some(match n {
        0 => encoding_rs::WINDOWS_1252,
        128 => encoding_rs::SHIFT_JIS,
        129 => encoding_rs::EUC_KR,
        134 => encoding_rs::GBK,
        136 => encoding_rs::BIG5,
        161 => encoding_rs::WINDOWS_1253,
        162 => encoding_rs::WINDOWS_1254,
        163 => encoding_rs::WINDOWS_1258,
        177 => encoding_rs::WINDOWS_1255,
        178 => encoding_rs::WINDOWS_1256,
        186 => encoding_rs::WINDOWS_1257,
        204 => encoding_rs::WINDOWS_1251,
        222 => encoding_rs::WINDOWS_874,
        238 => encoding_rs::WINDOWS_1250,
        _ => return None,
    })
}

fn code_page(n: i32) -> Option<&'static Encoding> {
    Encoding::for_label(format!("windows-{n}").as_bytes()).or(match n {
        932 => Some(encoding_rs::SHIFT_JIS),
        936 => Some(encoding_rs::GBK),
        949 => Some(encoding_rs::EUC_KR),
        950 => Some(encoding_rs::BIG5),
        65001 => Some(encoding_rs::UTF_8),
        _ => None,
    })
}

/// What follows `\*` and is text all the same.
const SHOWN: &[&str] = &["shptxt", "nonshppict"];
/// Groups that hold no text of the page.
const HIDDEN: &[&str] = &[
    "colortbl",
    "stylesheet",
    "info",
    "pict",
    "header",
    "headerl",
    "headerr",
    "headerf",
    "footer",
    "footerl",
    "footerr",
    "footerf",
    "listtable",
    "listoverridetable",
    "revtbl",
    "object",
    "themedata",
    "datastore",
    "fldinst",
    "generator",
    "xmlnstbl",
    "pntext",
    "listtext",
    "nonshppict",
];

pub(super) fn read(bytes: &[u8]) -> Result<Doc, Error> {
    let mut page = Page::default();
    let mut state = State {
        bold: false,
        italic: false,
        hidden: false,
        skip: false,
        fonts: false,
        styles: false,
        font: 0,
        spare: 1,
    };
    let mut stack = Vec::new();
    let mut base = encoding_rs::WINDOWS_1252;
    let mut fonts: HashMap<i32, &'static Encoding> = HashMap::new();
    let mut raw: Vec<u8> = Vec::new();
    let mut spare = 0_usize;
    let mut starred = false;
    let (mut in_table, mut list, mut level) = (false, false, None::<u8>);
    // Heading levels by style number.
    let mut styles: HashMap<i32, u8> = HashMap::new();
    let mut style = 0;
    let mut row: Vec<String> = Vec::new();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut high = None;
    let mut i = 0;
    macro_rules! flush {
        () => {
            if !raw.is_empty() {
                let from = fonts.get(&state.font).copied().unwrap_or(base);
                let (text, _, _) = from.decode(&raw);
                let text = if from == encoding_rs::WINDOWS_1258 {
                    composed(&text)
                } else {
                    text.into_owned()
                };
                if !state.skip && !state.hidden {
                    (page.bold, page.italic) = (state.bold, state.italic);
                    page.text(&text);
                }
                raw.clear();
            }
        };
    }
    macro_rules! say {
        ($text:expr) => {
            flush!();
            if !state.skip && !state.hidden {
                (page.bold, page.italic) = (state.bold, state.italic);
                page.text($text);
            }
        };
    }
    while i < bytes.len() && !page.cut {
        let b = bytes[i];
        i += 1;
        match b {
            b'{' => {
                flush!();
                stack.push(state.clone());
                starred = false;
            }
            b'}' => {
                flush!();
                let Some(before) = stack.pop() else {
                    break;
                };
                state = before;
            }
            b'\r' | b'\n' => {}
            b'\\' => {
                let Some(&next) = bytes.get(i) else {
                    break;
                };
                if !next.is_ascii_alphabetic() {
                    i += 1;
                    match next {
                        b'\'' => {
                            let hex = bytes
                                .get(i..i + 2)
                                .and_then(|h| std::str::from_utf8(h).ok())
                                .and_then(|h| u8::from_str_radix(h, 16).ok());
                            i += 2;
                            if spare > 0 {
                                spare -= 1;
                            } else if let Some(b) = hex {
                                raw.push(b);
                            }
                        }
                        b'*' => starred = true,
                        b'~' => {
                            say!("\u{a0}");
                        }
                        b'_' => {
                            say!("-");
                        }
                        b'\\' | b'{' | b'}' => raw.push(next),
                        b'\r' | b'\n' => {
                            flush!();
                            page.paragraph();
                        }
                        _ => {}
                    }
                    continue;
                }
                let start = i;
                while bytes.get(i).is_some_and(u8::is_ascii_alphabetic) {
                    i += 1;
                }
                let word = std::str::from_utf8(&bytes[start..i]).unwrap_or_default();
                let digits = i;
                if bytes.get(i) == Some(&b'-') {
                    i += 1;
                }
                while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                    i += 1;
                }
                let value: Option<i32> = std::str::from_utf8(&bytes[digits..i])
                    .ok()
                    .and_then(|n| n.parse().ok());
                if bytes.get(i) == Some(&b' ') {
                    i += 1;
                }
                if word == "pict" && !state.skip && row.is_empty() && page.spans.is_empty() {
                    page.block(Block::Image);
                }
                if (starred && !SHOWN.contains(&word)) || HIDDEN.contains(&word) {
                    flush!();
                    state.skip = true;
                }
                starred = false;
                if word == "stylesheet" {
                    state.styles = true;
                }
                let set = value != Some(0);
                match word {
                    "bin" => i += usize::try_from(value.unwrap_or(0)).unwrap_or(0),
                    "ansicpg" => base = value.and_then(code_page).unwrap_or(base),
                    "fonttbl" => {
                        state.skip = true;
                        state.fonts = true;
                    }
                    "f" => {
                        flush!();
                        state.font = value.unwrap_or(0);
                    }
                    "fcharset" if state.fonts => {
                        if let Some(e) = value.and_then(charset) {
                            fonts.insert(state.font, e);
                        }
                    }
                    "b" => {
                        flush!();
                        state.bold = set;
                    }
                    "i" => {
                        flush!();
                        state.italic = set;
                    }
                    "v" => {
                        flush!();
                        state.hidden = set;
                    }
                    "plain" => {
                        flush!();
                        (state.bold, state.italic, state.hidden) = (false, false, false);
                    }
                    "uc" => state.spare = usize::try_from(value.unwrap_or(1)).unwrap_or(1),
                    "u" => {
                        flush!();
                        let unit = value.unwrap_or(0) as u16;
                        if (0xD800..0xDC00).contains(&unit) {
                            high = Some(unit);
                        } else {
                            let units = high.take().into_iter().chain([unit]);
                            let text: String = char::decode_utf16(units)
                                .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                                .collect();
                            say!(&text);
                        }
                        spare = state.spare;
                    }
                    "pard" => (in_table, list, level) = (false, false, None),
                    "intbl" => in_table = true,
                    "ls" => list = true,
                    "s" => {
                        style = value.unwrap_or(0);
                        if !state.styles {
                            level = styles.get(&style).copied();
                        }
                    }
                    "outlinelevel" => {
                        // 9 is body text.
                        level = value.filter(|n| (0..9).contains(n)).map(|n| n as u8 + 1);
                        if let Some(level) = level.filter(|_| state.styles) {
                            styles.insert(style, level);
                        }
                    }
                    _ if state.skip => {}
                    "par" | "sect" | "page" => {
                        flush!();
                        if in_table {
                            page.text("\n");
                        } else {
                            end_table(&mut page, &mut rows);
                            match level {
                                Some(level) => page.heading(level),
                                None if list => page.item(0),
                                None => page.paragraph(),
                            }
                        }
                        if word == "page" {
                            page.block(Block::PageBreak);
                        }
                    }
                    "cell" => {
                        flush!();
                        let text = page.plain();
                        row.push(text);
                    }
                    "row" => {
                        flush!();
                        rows.push(std::mem::take(&mut row));
                    }
                    "line" => {
                        say!("\n");
                    }
                    "tab" => {
                        say!("\t");
                    }
                    "emdash" => {
                        say!("—");
                    }
                    "endash" => {
                        say!("–");
                    }
                    "lquote" => {
                        say!("‘");
                    }
                    "rquote" => {
                        say!("’");
                    }
                    "ldblquote" => {
                        say!("“");
                    }
                    "rdblquote" => {
                        say!("”");
                    }
                    "bullet" => {
                        say!("•");
                    }
                    _ => {}
                }
            }
            _ if spare > 0 => spare -= 1,
            _ => raw.push(b),
        }
    }
    flush!();
    end_table(&mut page, &mut rows);
    Ok(page.finish())
}

fn end_table(page: &mut Page, rows: &mut Vec<Vec<String>>) {
    if !rows.is_empty() {
        let spans = std::mem::take(&mut page.spans);
        page.table(std::mem::take(rows));
        page.spans = spans;
    }
}

/// Windows' Vietnamese code page writes a tone after its letter: both as the one letter they are.
pub(super) fn composed(text: &str) -> String {
    /// A letter and what it is with a grave, hook, tilde, acute and dot below.
    const TONES: &[&str] = &[
        "aàảãáạ",
        "ăằẳẵắặ",
        "âầẩẫấậ",
        "eèẻẽéẹ",
        "êềểễếệ",
        "iìỉĩíị",
        "oòỏõóọ",
        "ôồổỗốộ",
        "ơờởỡớợ",
        "uùủũúụ",
        "ưừửữứự",
        "yỳỷỹýỵ",
        "AÀẢÃÁẠ",
        "ĂẰẲẴẮẶ",
        "ÂẦẨẪẤẬ",
        "EÈẺẼÉẸ",
        "ÊỀỂỄẾỆ",
        "IÌỈĨÍỊ",
        "OÒỎÕÓỌ",
        "ÔỒỔỖỐỘ",
        "ƠỜỞỠỚỢ",
        "UÙỦŨÚỤ",
        "ƯỪỬỮỨỰ",
        "YỲỶỸÝỴ",
    ];
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let tone = match c {
            '\u{300}' => 1,
            '\u{309}' => 2,
            '\u{303}' => 3,
            '\u{301}' => 4,
            '\u{323}' => 5,
            _ => {
                out.push(c);
                continue;
            }
        };
        let with = out.chars().next_back().and_then(|last| {
            TONES
                .iter()
                .find(|t| t.starts_with(last))
                .and_then(|t| t.chars().nth(tone))
        });
        match with {
            Some(with) => {
                out.pop();
                out.push(with);
            }
            None => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_tables_and_letters_come_out() {
        let doc = read(
            br"{\rtf1\ansi\ansicpg1252{\fonttbl{\f0 Arial;}{\f1\fcharset163 Times;}}
{\*\generator x;}\f0 Hi \b bold\b0\par \u7879?n {\f1 a\'ec}\par
\trowd\intbl A\cell B\cell\row\pard end\par}",
        )
        .unwrap();
        let Doc::Text { blocks, .. } = doc else {
            panic!("text");
        };
        assert_eq!(blocks.len(), 4, "{blocks:?}");
        let Block::Paragraph(first) = &blocks[0] else {
            panic!("{blocks:?}");
        };
        assert_eq!((first[0].text.as_str(), first[0].bold), ("Hi ", false));
        assert_eq!((first[1].text.as_str(), first[1].bold), ("bold", true));
        let Block::Paragraph(second) = &blocks[1] else {
            panic!("{blocks:?}");
        };
        assert_eq!(second[0].text, "ện á");
        assert_eq!(blocks[2], Block::Table(vec![vec!["A".into(), "B".into()]]));
    }
}
