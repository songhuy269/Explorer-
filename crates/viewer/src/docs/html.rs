//! What a page of HTML says: its text with headings, lists and tables. Pages come from mails and
//! from programs that export tables, seldom well-formed, so tags are taken one by one.

use super::{Block, Doc, Page};

/// The page's text: by its mark or the encoding it names, else UTF-8 if it is that.
pub(super) fn decode(bytes: &[u8], charset: Option<&str>) -> String {
    if let Some((encoding, _)) = encoding_rs::Encoding::for_bom(bytes) {
        return encoding.decode(bytes).0.into_owned();
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(4_000)]).to_ascii_lowercase();
    let named = charset.map(str::to_owned).or_else(|| {
        let at = head.find("charset=")? + 8;
        let name: String = head[at..]
            .trim_start_matches(['"', '\''])
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            .collect();
        Some(name)
    });
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_owned();
    }
    let encoding = named
        .and_then(|n| encoding_rs::Encoding::for_label(n.trim().as_bytes()))
        .unwrap_or(encoding_rs::WINDOWS_1252);
    let text = encoding.decode(bytes).0;
    if encoding == encoding_rs::WINDOWS_1258 {
        super::rtf::composed(&text)
    } else {
        text.into_owned()
    }
}

/// An attribute's value in a tag.
pub(super) fn attribute<'t>(tag: &'t str, name: &str) -> Option<&'t str> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    loop {
        let at = lower.get(from..)?.find(name)? + from;
        from = at + name.len();
        let before = tag.as_bytes().get(at.wrapping_sub(1));
        let rest = tag[from..].trim_start();
        if !before.is_some_and(u8::is_ascii_whitespace) || !rest.starts_with('=') {
            continue;
        }
        let rest = rest[1..].trim_start();
        return match rest.chars().next()? {
            q @ ('"' | '\'') => rest[1..].split(q).next(),
            _ => rest.split(|c: char| c.is_whitespace() || c == '>').next(),
        };
    }
}

fn entity(name: &str) -> Option<char> {
    if let Some(n) = name.strip_prefix('#') {
        let code = match n.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => n.parse().ok()?,
        };
        // The numbers of Windows' own letters, as browsers read them.
        return match code {
            0x80..=0x9F => Some(super::word::western(code as u8)),
            _ => char::from_u32(code),
        };
    }
    quick_xml::escape::resolve_html5_entity(name).and_then(|t| t.chars().next())
}

/// `text` with its entities as the letters they are, runs of white space as one space.
fn said(text: &str, as_it_is: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        if c == '&'
            && let Some(end) = rest.find(';').filter(|e| *e < 32)
            && let Some(c) = entity(&rest[..end])
        {
            out.push(c);
            rest = &rest[end + 1..];
        } else if c.is_ascii_whitespace() && !as_it_is {
            if !out.ends_with(' ') {
                out.push(' ');
            }
        } else if c != '\r' {
            out.push(c);
        }
    }
    out
}

/// A table being read.
#[derive(Default)]
struct Table {
    rows: Vec<Vec<String>>,
    in_cell: bool,
    span: usize,
}

pub(super) fn page(html: &str) -> Doc {
    let mut page = Page::default();
    put(&mut page, html);
    page.finish()
}

/// Adds what `html` says to `page`.
pub(super) fn put(page: &mut Page, html: &str) {
    let mut rest = html;
    let (mut bold, mut italic, mut pre) = (0_i32, 0_i32, 0_i32);
    let mut lists = 0_u8;
    let mut item = false;
    let mut tables: Vec<Table> = Vec::new();
    while !rest.is_empty() && !page.cut {
        let Some(at) = rest.find('<') else {
            write(page, rest, pre > 0, (bold, italic));
            break;
        };
        write(page, &rest[..at], pre > 0, (bold, italic));
        rest = &rest[at..];
        if rest.starts_with("<!--") {
            rest = rest.find("-->").map_or("", |e| &rest[e + 3..]);
            continue;
        }
        let Some(end) = rest.find('>') else {
            break;
        };
        let tag = &rest[1..end];
        rest = &rest[end + 1..];
        let closing = tag.starts_with('/');
        let name = tag
            .trim_start_matches('/')
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let turn = if closing { -1 } else { 1 };
        // In a table's cell everything is one text.
        let in_cell = tables.last().is_some_and(|t| t.in_cell);
        match name.as_str() {
            "script" | "style" | "title" | "head" if !closing => {
                if name == "head" {
                    continue;
                }
                let mark = format!("</{name}");
                let at = (0..rest.len()).find(|&i| {
                    rest.as_bytes()[i] == b'<'
                        && rest
                            .as_bytes()
                            .get(i..i + mark.len())
                            .is_some_and(|b| b.eq_ignore_ascii_case(mark.as_bytes()))
                });
                rest = at.map_or("", |i| &rest[i..]);
            }
            "b" | "strong" => bold = (bold + turn).max(0),
            "i" | "em" | "cite" => italic = (italic + turn).max(0),
            "pre" => {
                if !in_cell {
                    page.end();
                }
                pre = (pre + turn).max(0);
            }
            "br" => page.text("\n"),
            "ul" | "ol" => {
                close(page, in_cell, item, lists);
                item = false;
                lists = if closing {
                    lists.saturating_sub(1)
                } else {
                    lists.saturating_add(1)
                };
            }
            "li" => {
                close(page, in_cell, item, lists);
                item = !closing;
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if !in_cell => {
                if closing {
                    page.heading(name.as_bytes()[1] - b'0');
                } else {
                    page.end();
                }
            }
            "p" | "div" | "blockquote" | "section" | "article" | "address" | "dt" | "dd" | "hr"
            | "form" | "body" | "html" | "center" => close(page, in_cell, item, lists),
            "table" => {
                if closing {
                    if let Some(mut table) = tables.pop() {
                        cell(page, &mut table);
                        let laid_out = table.rows.iter().all(|r| r.len() <= 1);
                        if let Some(outer) = tables.last_mut().filter(|t| t.in_cell) {
                            // A table in a cell: its texts belong to the cell.
                            let _ = outer;
                            for row in table.rows {
                                page.text(&row.join("  "));
                                page.text("\n");
                            }
                        } else if laid_out {
                            // One column: a frame around text, not a table.
                            for text in table.rows.into_iter().flatten() {
                                for line in text.split('\n') {
                                    page.text(line);
                                    page.end();
                                }
                            }
                        } else {
                            page.table(table.rows);
                        }
                    }
                } else {
                    if !in_cell {
                        page.end();
                    }
                    if tables.len() > 30 {
                        break;
                    }
                    tables.push(Table::default());
                }
            }
            "tr" => {
                if let Some(table) = tables.last_mut() {
                    cell(page, table);
                    if !closing {
                        table.rows.push(Vec::new());
                    }
                }
            }
            "td" | "th" => {
                if let Some(table) = tables.last_mut() {
                    cell(page, table);
                    if !closing {
                        if table.rows.is_empty() {
                            table.rows.push(Vec::new());
                        }
                        table.in_cell = true;
                        table.span = attribute(tag, "colspan")
                            .and_then(|n| n.trim().parse().ok())
                            .unwrap_or(1);
                    }
                }
            }
            "img" if !in_cell => {
                // Not the unseen dot that tells who sent a mail it was read.
                let tiny = |side| attribute(tag, side).is_some_and(|v| v == "1" || v == "0");
                if !tiny("width") && !tiny("height") && page.spans.is_empty() {
                    page.block(Block::Image);
                }
            }
            _ => {}
        }
    }
    while let Some(mut table) = tables.pop() {
        cell(page, &mut table);
        page.table(table.rows);
    }
    close(page, false, item, lists);
}

fn write(page: &mut Page, text: &str, pre: bool, (bold, italic): (i32, i32)) {
    if text.is_empty() {
        return;
    }
    let text = said(text, pre);
    let fresh = page
        .spans
        .last()
        .is_none_or(|s| s.text.ends_with([' ', '\n']));
    let text = if fresh && !pre {
        text.trim_start_matches(' ')
    } else {
        &text
    };
    (page.bold, page.italic) = (bold > 0, italic > 0);
    page.text(text);
}

/// Ends the paragraph before a block.
fn close(page: &mut Page, in_cell: bool, item: bool, lists: u8) {
    if in_cell {
        if page.spans.last().is_some_and(|s| !s.text.ends_with('\n')) {
            page.text("\n");
        }
    } else if item {
        page.item(lists.saturating_sub(1));
    } else {
        page.end();
    }
}

fn cell(page: &mut Page, table: &mut Table) {
    if !table.in_cell {
        page.spans.clear();
        return;
    }
    table.in_cell = false;
    let text = page.plain();
    if let Some(row) = table.rows.last_mut()
        && row.len() < 200
    {
        row.push(text);
        for _ in 1..table.span.min(60) {
            row.push(String::new());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_says_its_text() {
        let doc = page(
            "<html><head><title>x</title><style>p{}</style></head><body><h1>T&ecirc;n</h1>\
             <p>Một <b>hai</b>\n ba<br>bốn</p><ul><li>x<li>y</ul>\
             <table><tr><td>1<td colspan=2>2</tr><tr><td>3</td><td>4</td></table></body>",
        );
        let Doc::Text { blocks, .. } = doc else {
            panic!("text");
        };
        let text = |spans: &[super::super::Span]| -> String {
            spans.iter().map(|s| s.text.as_str()).collect()
        };
        assert!(matches!(&blocks[0], Block::Heading(1, s) if text(s) == "Tên"));
        assert!(matches!(&blocks[1], Block::Paragraph(s) if text(s) == "Một hai ba\nbốn"));
        assert!(matches!(&blocks[2], Block::Item(0, s) if text(s) == "x"));
        assert!(
            matches!(&blocks[4], Block::Table(r) if r[0] == ["1", "2", ""] && r[1] == ["3", "4"]),
            "{blocks:?}"
        );
    }
}
