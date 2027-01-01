//! Mails: `.eml` (and web pages saved as `.mht`, the same thing) and Outlook's `.msg`.

use std::io::Cursor;

use arke_formats::models::cfb::Cfb;

use super::{Block, Doc, MAX_FILE, Page, broken, html, utf16};
use crate::Error;

/// A part of a mail: its headers by lowercase name, and its content.
struct Part<'b> {
    headers: Vec<(String, String)>,
    body: &'b [u8],
}

impl Part<'_> {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// A word after the value: `charset=...`.
    fn word(&self, header: &str, name: &str) -> Option<String> {
        let value = self.header(header)?;
        // A long name comes in pieces: `filename*0=`.
        let plain = value.split(';').skip(1).find_map(|p| {
            let (n, v) = p.split_once('=')?;
            let n = n.trim().to_ascii_lowercase();
            (n == name || n == format!("{name}*0") || n == format!("{name}*"))
                .then(|| (n.ends_with('*'), v.trim().trim_matches('"').to_owned()))
        })?;
        Some(if plain.0 {
            // `UTF-8''t%C3%AAn`
            let text = plain.1.rsplit('\'').next().unwrap_or_default();
            percent(text)
        } else {
            words(&plain.1)
        })
    }

    fn content(&self) -> Vec<u8> {
        let how = self
            .header("content-transfer-encoding")
            .unwrap_or_default()
            .to_ascii_lowercase();
        match how.trim() {
            "base64" => base64(self.body),
            "quoted-printable" => quoted(self.body, false),
            _ => self.body.to_vec(),
        }
    }
}

fn percent(text: &str) -> String {
    let mut out = Vec::new();
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| b.get(i + 1..i + 3))
            .flatten()
            .and_then(hex);
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(two: &[u8]) -> Option<u8> {
    u8::from_str_radix(std::str::from_utf8(two).ok()?, 16).ok()
}

fn base64(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut have) = (0_u32, 0);
    for &b in text {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        bits = bits << 6 | u32::from(v);
        have += 6;
        if have >= 8 {
            have -= 8;
            out.push((bits >> have) as u8);
        }
    }
    out
}

fn quoted(text: &[u8], header: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        match text[i] {
            b'=' => {
                if let Some(b) = text.get(i + 1..i + 3).and_then(hex) {
                    out.push(b);
                    i += 3;
                    continue;
                }
                // The line goes on.
                i += 1;
                while text.get(i) == Some(&b'\r') {
                    i += 1;
                }
                if text.get(i) == Some(&b'\n') {
                    i += 1;
                }
                continue;
            }
            b'_' if header => out.push(b' '),
            b => out.push(b),
        }
        i += 1;
    }
    out
}

/// A header's words: `=?utf-8?B?...?=` as what they say.
fn words(value: &str) -> String {
    let mut out = String::new();
    let mut rest = value;
    while let Some(at) = rest.find("=?") {
        let mut parts = rest[at + 2..].splitn(4, '?');
        let (Some(set), Some(how), Some(text), Some(after)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            break;
        };
        let Some(after) = after.strip_prefix('=') else {
            break;
        };
        // White space between two such words is none.
        if !(rest[..at].trim().is_empty() && !out.is_empty()) {
            out.push_str(&rest[..at]);
        }
        let bytes = if how.eq_ignore_ascii_case("b") {
            base64(text.as_bytes())
        } else {
            quoted(text.as_bytes(), true)
        };
        out.push_str(&html::decode(&bytes, Some(set)));
        rest = after;
    }
    out.push_str(rest);
    out
}

fn part(bytes: &[u8]) -> Part<'_> {
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let end = bytes[at..]
            .iter()
            .position(|b| *b == b'\n')
            .map_or(bytes.len(), |e| at + e + 1);
        let line = String::from_utf8_lossy(&bytes[at..end]).into_owned();
        let line = line.trim_end_matches(['\r', '\n']);
        at = end;
        if line.is_empty() {
            break;
        }
        if line.starts_with([' ', '\t']) {
            if let Some((_, value)) = headers.last_mut() {
                value.push(' ');
                value.push_str(line.trim());
            }
        } else if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
        }
        if headers.len() > 2_000 {
            break;
        }
    }
    Part {
        headers,
        body: &bytes[at..],
    }
}

/// What a mail holds: the text worth showing, and the files with it.
#[derive(Default)]
struct Content {
    html: Option<String>,
    plain: Option<String>,
    files: Vec<String>,
}

fn take(part: &Part<'_>, found: &mut Content, depth: u8) {
    let kind = part
        .header("content-type")
        .unwrap_or("text/plain")
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if kind.starts_with("multipart/") && depth < 12 {
        let Some(line) = part.word("content-type", "boundary") else {
            return;
        };
        let line = format!("--{line}");
        for piece in pieces(part.body, line.as_bytes()) {
            take(&self::part(piece), found, depth + 1);
        }
        return;
    }
    let name = part
        .word("content-disposition", "filename")
        .or_else(|| part.word("content-type", "name"));
    let attached = part
        .header("content-disposition")
        .is_some_and(|d| d.trim().to_ascii_lowercase().starts_with("attachment"));
    if !attached && matches!(kind.as_str(), "text/html" | "text/plain") {
        let set = part.word("content-type", "charset");
        let text = html::decode(&part.content(), set.as_deref());
        let to = if kind == "text/html" {
            &mut found.html
        } else {
            &mut found.plain
        };
        if to.is_none() {
            *to = Some(text);
            return;
        }
    }
    if let Some(name) = name.filter(|_| found.files.len() < 200) {
        found.files.push(name);
    }
}

/// The parts between lines that are `line`.
fn pieces<'b>(body: &'b [u8], line: &[u8]) -> Vec<&'b [u8]> {
    let mut cuts = Vec::new();
    let mut at = 0;
    while at < body.len() {
        let end = body[at..]
            .iter()
            .position(|b| *b == b'\n')
            .map_or(body.len(), |e| at + e + 1);
        if body[at..end].starts_with(line) {
            cuts.push((at, end));
        }
        at = end;
    }
    cuts.windows(2).map(|w| &body[w[0].1..w[1].0]).collect()
}

/// The mail as a page: who, when, the files, then the text.
fn page(subject: &str, facts: Vec<(&str, String)>, content: Content) -> Doc {
    let mut page = Page::default();
    page.text(subject.trim());
    page.heading(1);
    for (key, value) in facts {
        if !value.trim().is_empty() {
            page.block(Block::Fact(key.into(), value.trim().into()));
        }
    }
    if !content.files.is_empty() {
        page.block(Block::Fact("files".into(), content.files.join("; ")));
    }
    if !page.blocks.is_empty() {
        page.paragraph();
    }
    let html = content.html.filter(|h| !h.trim().is_empty());
    match (html, content.plain) {
        (Some(text), _) => html::put(&mut page, &text),
        (None, Some(text)) => {
            for line in text.lines() {
                page.text(line.trim_end());
                page.paragraph();
            }
        }
        (None, None) => {}
    }
    page.finish()
}

pub(super) fn eml(bytes: &[u8]) -> Result<Doc, Error> {
    let mail = part(bytes);
    if mail.headers.is_empty() {
        return Err(broken("no headers"));
    }
    let mut found = Content::default();
    take(&mail, &mut found, 0);
    let header = |name: &str| mail.header(name).map(words).unwrap_or_default();
    let date = header("date");
    let date = seconds(&date).map_or(date, |s| format!("@{s}"));
    Ok(page(
        &header("subject"),
        vec![
            ("from", header("from")),
            ("to", header("to")),
            ("cc", header("cc")),
            ("date", date),
        ],
        found,
    ))
}

/// `Tue, 5 Jan 2027 09:30:00 +0700` as seconds since 1970.
fn seconds(text: &str) -> Option<i64> {
    let text = text.split_once(',').map_or(text, |(_, t)| t);
    let mut words = text.split_whitespace();
    let day: i64 = words.next()?.parse().ok()?;
    let month = words.next()?.to_ascii_lowercase();
    let months = "janfebmaraprmayjunjulaugsepoctnovdec";
    let month = months.find(month.get(..3)?)? as i64 / 3 + 1;
    let year: i64 = words.next()?.parse().ok()?;
    let year = match year {
        0..50 => year + 2000,
        50..100 => year + 1900,
        _ => year,
    };
    let mut clock = words.next()?.split(':').map(|n| n.parse::<i64>().ok());
    let (h, m) = (clock.next()??, clock.next()??);
    let s = clock.next().flatten().unwrap_or(0);
    let zone = words.next().unwrap_or("+0000");
    let sign = if zone.starts_with('-') { -1 } else { 1 };
    let zone = zone.trim_start_matches(['+', '-']);
    let off = match (zone.get(..2), zone.get(2..4)) {
        (Some(h), Some(m)) => {
            h.parse::<i64>().unwrap_or(0) * 3600 + m.parse::<i64>().unwrap_or(0) * 60
        }
        _ => 0,
    };
    if !(1..=31).contains(&day) || !(1900..3000).contains(&year) {
        return None;
    }
    // Days since 1970 of a date (Howard Hinnant's count).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let of_era = y - era * 400;
    let of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let days = era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468;
    Some(days * 86_400 + h * 3600 + m * 60 + s - sign * off)
}

pub(super) fn msg(bytes: &[u8]) -> Result<Doc, Error> {
    let mut reader = Cursor::new(bytes);
    let len = bytes.len() as u64;
    let mut file = Cfb::open(&mut reader, len).ok_or_else(|| broken("not a mail"))?;
    // The mail's own properties come first under the root; people and files have storages of
    // their own, whose streams have the same names.
    let mut get = |id: &str| -> Option<Vec<u8>> {
        let name = format!("__substg1.0_{id}");
        file.stream_in_root(&name, MAX_FILE)
    };
    let raw_html = get("10130102");
    let mut text = |id: &str| -> Option<String> {
        get(&format!("{id}001F"))
            .map(|b| utf16(&b))
            .or_else(|| get(&format!("{id}001E")).map(|b| html::decode(&b, None)))
            .map(|t| t.trim_end_matches('\0').to_owned())
    };
    let subject = text("0037").unwrap_or_default();
    let who = text("0C1A").unwrap_or_default();
    let address = text("5D01")
        .or_else(|| text("0C1F"))
        .filter(|a| a.contains('@') && !a.starts_with('/') && *a != who);
    let from = match address {
        Some(a) if who.is_empty() => a,
        Some(a) => format!("{who} <{a}>"),
        None => who,
    };
    let (to, cc) = (
        text("0E04").unwrap_or_default(),
        text("0E03").unwrap_or_default(),
    );
    let sent = text("007D")
        .and_then(|h| {
            let mail = part(h.as_bytes());
            seconds(mail.header("date")?)
        })
        .map(|s| format!("@{s}"));
    let plain = text("1000");
    let html = raw_html
        .map(|b| html::decode(&b, None))
        .or_else(|| text("1013"));
    let sent = sent.or_else(|| {
        let list = file.stream_in_root("__properties_version1.0", MAX_FILE)?;
        // Records of 16 bytes after the header's 32: when it was sent, or came.
        let time = |id: u32| {
            list.get(32..)?
                .chunks_exact(16)
                .find(|r| super::u32_at(r, 0) == Some(id))
                .and_then(|r| r[8..16].try_into().ok())
                .map(u64::from_le_bytes)
        };
        let ticks = time(0x0039_0040).or_else(|| time(0x0E06_0040))?;
        let seconds = i64::try_from(ticks / 10_000_000).ok()? - 11_644_473_600;
        Some(format!("@{seconds}"))
    });
    let mut files = Vec::new();
    for storage in file.storages("__attach_version1.0_") {
        let name = ["3707001F", "3704001F", "3707001E", "3704001E", "3001001F"]
            .iter()
            .find_map(|id| {
                let bytes = file.stream_in(storage, &format!("__substg1.0_{id}"), 4_000)?;
                Some(if id.ends_with('F') {
                    utf16(&bytes)
                } else {
                    html::decode(&bytes, None)
                })
            });
        if let Some(name) = name {
            files.push(name.trim_end_matches('\0').to_owned());
        }
    }
    Ok(page(
        &subject,
        vec![
            ("from", from),
            ("to", to),
            ("cc", cc),
            ("date", sent.unwrap_or_default()),
        ],
        Content { html, plain, files },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mail_says_who_when_and_what() {
        let mail = "From: =?utf-8?B?U8ahbg==?= <son@a.vn>\r\nTo: b@c.vn\r\n\
            Subject: =?UTF-8?Q?B=C3=A1o_gi=C3=A1?= =?UTF-8?Q?_th=C3=A9p?=\r\n\
            Date: Fri, 1 Jan 2027 23:05:00 +0700\r\n\
            Content-Type: multipart/mixed; boundary=\"x\"\r\n\r\n--x\r\n\
            Content-Type: text/plain; charset=utf-8\r\n\
            Content-Transfer-Encoding: quoted-printable\r\n\r\nG=E1=BB=ADi anh=\r\n nh=C3=A9\r\n\
            --x\r\nContent-Type: application/pdf\r\n\
            Content-Disposition: attachment; filename*=UTF-8''gi%C3%A1.pdf\r\n\r\nx\r\n--x--\r\n";
        let Ok(Doc::Text { blocks, .. }) = eml(mail.as_bytes()) else {
            panic!("a mail");
        };
        let fact = |k: &str, v: &str| Block::Fact(k.into(), v.into());
        assert!(matches!(&blocks[0], Block::Heading(1, s) if s[0].text == "Báo giá thép"));
        assert_eq!(blocks[1], fact("from", "Sơn <son@a.vn>"));
        assert_eq!(blocks[3], fact("date", "@1798819500"));
        assert_eq!(blocks[4], fact("files", "giá.pdf"));
        assert!(
            matches!(&blocks[6], Block::Paragraph(s) if s[0].text == "Gửi anh nhé"),
            "{blocks:?}"
        );
    }
}
