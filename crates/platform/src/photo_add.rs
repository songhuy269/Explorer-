//! SH: pictures handed to the photo library "Kho Ảnh" from outside its page (the floating box,
//! `windows/photo_box.rs`): what a drop or the clipboard holds, read as the library's own page
//! reads it, and sent to its server on this computer.

use std::fs::File;
use std::io::{Cursor, Error, ErrorKind, Read, Result, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The endings the library keeps pictures under.
const ENDINGS: [&str; 11] = [
    "jpg", "jpeg", "jfif", "png", "webp", "gif", "bmp", "avif", "tif", "tiff", "heic",
];
/// The most pictures taken from one piece of a web page.
const MOST_FROM_PAGE: usize = 60;
/// How long the library may take to fetch a picture from the web.
const ANSWER: Duration = Duration::from_secs(150);

/// Whether `path` has a picture's ending.
pub fn is_picture(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ENDINGS.iter().any(|known| e.eq_ignore_ascii_case(known)))
}

/// One picture for the library: the file, where it can be fetched, or both (the larger is kept).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Picture {
    /// A copy of it on this computer.
    pub file: Option<PathBuf>,
    /// Its bytes, written into the page itself (`data:`) or copied.
    pub data: Vec<u8>,
    /// Addresses to try, the best first.
    pub urls: Vec<String>,
    /// What the page calls it.
    pub title: String,
    /// The page it leads to.
    pub link: String,
    /// The name to keep it under.
    pub name: String,
}

/// The pictures of a drop or a copy: files on this computer, a piece of a web page and a link.
pub fn pictures(files: Vec<PathBuf>, html: &str, link: &str) -> Vec<Picture> {
    let mut on_page = on_page(html);
    let link = if is_web(link) { link.trim() } else { "" };
    let name = |file: &Path| {
        file.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    if files.len() <= 1 && on_page.len() == 1 {
        let mut one = on_page.remove(0);
        if names_original(link) {
            one.urls.insert(0, link.to_owned());
        }
        one.file = files.into_iter().next();
        if one.title.is_empty() {
            one.name = one.file.as_deref().map(name).unwrap_or_default();
        }
        on_page.push(one);
    } else if !files.is_empty() {
        on_page = files
            .into_iter()
            .map(|file| Picture {
                name: name(&file),
                file: Some(file),
                ..Picture::default()
            })
            .collect();
    } else if on_page.is_empty() && !link.is_empty() {
        on_page.push(Picture {
            urls: vec![link.to_owned()],
            link: link.to_owned(),
            ..Picture::default()
        });
    }
    on_page.retain(|p| {
        p.file.is_some() || !p.data.is_empty() || !p.urls.is_empty() || !p.link.is_empty()
    });
    on_page
}

fn is_web(url: &str) -> bool {
    let url = url.trim_start();
    ["http://", "https://"].iter().any(|scheme| {
        url.get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    })
}

/// Whether `url` is a search engine's page of one picture, with the original's address in it.
fn names_original(url: &str) -> bool {
    ["imgurl=http", "img_url=http"]
        .iter()
        .any(|key| url.contains(&format!("?{key}")) || url.contains(&format!("&{key}")))
}

/// The pictures a piece of a web page shows.
fn on_page(html: &str) -> Vec<Picture> {
    let mut found = Vec::new();
    let mut around = String::new();
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        rest = &rest[open + 1..];
        if let Some(comment) = rest.strip_prefix("!--") {
            rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            continue;
        }
        let (tag, attributes, after) = tag(rest);
        rest = after;
        let get = |name: &str| {
            attributes
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.trim().to_owned())
                .unwrap_or_default()
        };
        match tag.as_str() {
            "a" => around = get("href"),
            "/a" => around.clear(),
            "img" => found.push(picture(&around, &get("src"), &get("srcset"), get("alt"))),
            _ => {}
        }
        if found.len() == MOST_FROM_PAGE {
            break;
        }
    }
    found
}

/// A tag's name in small letters, its attributes, and what follows it; `text` starts after `<`.
fn tag(text: &str) -> (String, Vec<(String, String)>, &str) {
    let end = text
        .find(|c: char| c.is_whitespace() || c == '>')
        .unwrap_or(text.len());
    let name = text[..end].trim_end_matches('/').to_ascii_lowercase();
    let mut rest = &text[end..];
    let mut attributes = Vec::new();
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        if rest.is_empty() {
            return (name, attributes, rest);
        }
        if let Some(after) = rest.strip_prefix('>') {
            return (name, attributes, after);
        }
        // A stray `=` starts a name, so every round takes at least one character.
        let first = rest.chars().next().map_or(1, char::len_utf8);
        let end = rest[first..]
            .find(|c: char| c.is_whitespace() || matches!(c, '=' | '>' | '/'))
            .map_or(rest.len(), |i| i + first);
        let key = rest[..end].to_ascii_lowercase();
        rest = rest[end..].trim_start();
        let mut value = "";
        if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''));
            if let Some(quote) = quote {
                let inside = &after[1..];
                let end = inside.find(quote).unwrap_or(inside.len());
                value = &inside[..end];
                rest = inside.get(end + 1..).unwrap_or("");
            } else {
                let end = after
                    .find(|c: char| c.is_whitespace() || c == '>')
                    .unwrap_or(after.len());
                value = &after[..end];
                rest = &after[end..];
            }
        }
        attributes.push((key, unescaped(value)));
    }
}

/// `&amp;` and the like as the characters they stand for.
fn unescaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let entity = rest
            .find(';')
            .filter(|&end| end <= 10)
            .map(|end| (&rest[1..end], end));
        let stands_for = entity.and_then(|(name, _)| match name {
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "nbsp" => Some(' '),
            _ => {
                let number = name.strip_prefix('#')?;
                match number.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => number.parse().ok(),
                }
                .and_then(char::from_u32)
            }
        });
        if let (Some(c), Some((_, end))) = (stands_for, entity) {
            out.push(c);
            rest = &rest[end + 1..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

/// A picture of a page, from its tag and the link `around` it.
fn picture(around: &str, src: &str, srcset: &str, title: String) -> Picture {
    let mut urls: Vec<String> = Vec::new();
    let leads_to_picture = || {
        let path = around.split(['?', '#']).next().unwrap_or(around);
        is_web(around) && is_picture(Path::new(path))
    };
    if names_original(around) || leads_to_picture() {
        urls.push(around.to_owned());
    }
    // The largest of `address 640w, address 1280w` (addresses hold commas too, without a space).
    let mut largest: Option<(f32, &str)> = None;
    for one in srcset.split(", ") {
        let mut parts = one.split_whitespace();
        let Some(url) = parts.next().filter(|url| is_web(url)) else {
            continue;
        };
        let size = parts
            .next()
            .and_then(|s| s.trim_end_matches(['w', 'x', 'h', ',']).parse().ok())
            .unwrap_or(1.);
        if largest.is_none_or(|(most, _)| size > most) {
            largest = Some((size, url));
        }
    }
    let largest = largest.map(|(_, url)| url);
    for url in largest.into_iter().chain(is_web(src).then_some(src)) {
        if !urls.iter().any(|known| known == url) {
            urls.push(url.to_owned());
        }
    }
    let link = if is_web(around) && !urls.iter().any(|url| url == around) {
        around.to_owned()
    } else {
        String::new()
    };
    Picture {
        data: in_address(src).unwrap_or_default(),
        urls,
        title,
        link,
        ..Picture::default()
    }
}

/// The bytes of a picture written into its address (`data:image/png;base64,...`).
fn in_address(src: &str) -> Option<Vec<u8>> {
    let (kind, data) = src.strip_prefix("data:image/")?.split_once(',')?;
    if !kind.ends_with(";base64") {
        return None;
    }
    let mut out = Vec::with_capacity(data.len() / 4 * 3);
    let (mut held, mut bits) = (0u32, 0u32);
    for b in data.bytes() {
        let six = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b if b.is_ascii_whitespace() => continue,
            _ => return None,
        };
        held = held << 6 | u32::from(six);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
            held &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// What the library did with a picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Added {
    /// It is in the library now.
    New,
    /// It already was.
    Known,
    /// It isn't, for the reason the library gives.
    Refused(String),
    /// This library is from before it took pictures from outside.
    TooOld,
}

/// Sends `picture` to the library answering on `port`, and waits until it has it. Blocking.
///
/// # Errors
/// The library doesn't answer, or the file can't be read.
pub fn add(port: u16, picture: &Picture) -> Result<Added> {
    let meta = serde_json::json!({
        "album": "", "name": picture.name, "title": picture.title, "link": picture.link,
        "urls": picture.urls,
    });
    // Not in any of the text sent; inside a picture it would have to follow a line break too.
    let boundary = "----sh-photo-box-7f3a91c04be2d865";
    let mut head =
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"meta\"\r\n\r\n{meta}\r\n");
    let (body, size): (Box<dyn Read>, u64) = match &picture.file {
        Some(path) => {
            let file = File::open(path)?;
            let size = file.metadata()?.len();
            (Box::new(file.take(size)), size)
        }
        None => (
            Box::new(Cursor::new(&picture.data)),
            picture.data.len() as u64,
        ),
    };
    let has_file = picture.file.is_some() || size > 0;
    if has_file {
        // The name goes in the meta; here only its ending counts.
        let ending = picture
            .file
            .as_deref()
            .and_then(Path::extension)
            .and_then(|e| e.to_str())
            .filter(|e| e.bytes().all(|b| b.is_ascii_alphanumeric()))
            .unwrap_or("png");
        head.push_str(&format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; \
             filename=\"anh.{ending}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
        ));
    }
    let tail = format!("\r\n--{boundary}--\r\n");
    let tail = if has_file { &tail[..] } else { &tail[2..] };
    let length = head.len() as u64 + size + tail.len() as u64;

    let at = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&at, Duration::from_secs(3))?;
    stream.set_read_timeout(Some(ANSWER))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    write!(
        stream,
        "POST /api/library/add HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nX-KhoAnh: 1\r\n\
         Content-Type: multipart/form-data; boundary={boundary}\r\nContent-Length: {length}\r\n\r\n"
    )?;
    let sent = send(&mut stream, &head, body, tail);
    // One that doesn't take it answers without reading it all: the answer says why.
    let mut answer = Vec::new();
    let read = (&mut stream).take(1 << 20).read_to_end(&mut answer);
    if answer.is_empty() {
        sent?;
        read?;
    }
    understood(&answer)
}

fn send(
    stream: &mut TcpStream,
    head: &str,
    mut body: Box<dyn Read + '_>,
    tail: &str,
) -> Result<()> {
    stream.write_all(head.as_bytes())?;
    std::io::copy(&mut body, stream)?;
    stream.write_all(tail.as_bytes())?;
    stream.flush()
}

fn understood(answer: &[u8]) -> Result<Added> {
    let text = String::from_utf8_lossy(answer);
    let odd = || Error::new(ErrorKind::InvalidData, "not the photo library's answer");
    let (head, body) = text.split_once("\r\n\r\n").ok_or_else(odd)?;
    let status = head.split(' ').nth(1).ok_or_else(odd)?;
    if matches!(status, "404" | "405") {
        return Ok(Added::TooOld);
    }
    let said: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    if status != "200" {
        let why = said["error"].as_str().unwrap_or(status);
        return Ok(Added::Refused(why.to_owned()));
    }
    if !said["file"].is_string() {
        return Err(odd());
    }
    Ok(if said["dup"].as_bool() == Some(true) {
        Added::Known
    } else {
        Added::New
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photo_add_reads_a_picture_dragged_from_a_page() {
        let html = "<html><body><!--StartFragment--><a href=\"https://site.vn/bai?a=1&amp;b=2\">\
            <IMG alt='Hoa &quot;sen&quot;' src=\"https://i.vn/nho.jpg?x=1&amp;y=2\" \
            srcset=\"https://i.vn/s,1.jpg 300w, https://i.vn/l.jpg 1200w, https://i.vn/m.jpg 600w\"/>\
            </a><!--EndFragment--></body></html>";
        let got = pictures(
            vec![PathBuf::from("/t/hoa.jpg")],
            html,
            "https://site.vn/bai",
        );
        assert_eq!(
            got,
            [Picture {
                file: Some("/t/hoa.jpg".into()),
                urls: vec![
                    "https://i.vn/l.jpg".into(),
                    "https://i.vn/nho.jpg?x=1&y=2".into()
                ],
                title: "Hoa \"sen\"".into(),
                link: "https://site.vn/bai?a=1&b=2".into(),
                ..Picture::default()
            }]
        );
    }

    #[test]
    fn photo_add_prefers_the_original_a_search_names() {
        let search = "https://www.google.com/imgres?q=a&imgurl=https%3A%2F%2Fa.vn%2Fgoc.jpg";
        let link = "https://www.google.com/imgres?imgurl=http%3A%2F%2Fa.vn%2Fgoc.jpg";
        assert!(!names_original("https://a.vn/?q=imgurl"));
        let html = format!("<a href='{search}'><img src=https://t.vn/x></a>");
        assert_eq!(on_page(&html)[0].urls, [search, "https://t.vn/x"]);
        let got = pictures(vec![], "<img src='https://t.vn/x'>", link);
        assert_eq!(got[0].urls, [link, "https://t.vn/x"]);
    }

    #[test]
    fn photo_add_takes_files_links_and_written_in_pictures() {
        let files = vec![PathBuf::from("/a/1.png"), PathBuf::from("/a/2.png")];
        let got = pictures(files, "<img src='https://t.vn/x'>", "");
        assert_eq!(got.len(), 2);
        assert_eq!(got[1].name, "2.png");
        let got = pictures(vec![], "", "https://a.vn/tam.jpg");
        assert_eq!(got[0].urls, ["https://a.vn/tam.jpg"]);
        assert!(pictures(vec![], "<b>chữ</b>", "javascript:1").is_empty());
        assert!(pictures(vec![], "<img src='blob:https://chatgpt.com/1'>", "").is_empty());
        let got = pictures(vec![], "<img src='data:image/png;base64,iVBORw0K'>", "");
        assert_eq!(got[0].data, b"\x89PNG\r\n");
        // Broken pages end too.
        for odd in [
            "<",
            "<img",
            "<img src=",
            "<img src='é",
            "<a = = >",
            "<!--",
            "&#x110000;<é",
        ] {
            let _ = on_page(odd);
            let _ = unescaped(odd);
        }
        assert!(is_picture(Path::new("a/B.JPG")));
        assert!(!is_picture(Path::new("a/jpg")));
    }

    #[test]
    fn photo_add_understands_the_answers() {
        let say = |status: &str, body: &str| {
            understood(format!("HTTP/1.0 {status}\r\nA: b\r\n\r\n{body}").as_bytes())
        };
        assert_eq!(
            say("200 OK", "{\"file\":\"a.jpg\",\"size\":1}").unwrap(),
            Added::New
        );
        let known = say("200 OK", "{\"file\":\"a.jpg\",\"dup\":true}");
        assert_eq!(known.unwrap(), Added::Known);
        let no = say("502 Bad Gateway", "{\"error\":\"không\"}");
        assert_eq!(no.unwrap(), Added::Refused("không".into()));
        assert_eq!(say("404 Not Found", "x").unwrap(), Added::TooOld);
        assert!(say("200 OK", "<html>").is_err());
    }

    /// Against a real photo library: `SH_PHOTOS_PORT`, with `SH_PHOTOS_FILE` a picture new to it.
    #[test]
    #[ignore = "needs a photo library running"]
    fn photo_add_to_a_real_library() {
        let env = |name| std::env::var(name).unwrap();
        let port = env("SH_PHOTOS_PORT").parse().unwrap();
        let file = PathBuf::from(env("SH_PHOTOS_FILE"));
        let mut one = pictures(vec![file], "", "").remove(0);
        assert_eq!(add(port, &one).unwrap(), Added::New);
        assert_eq!(add(port, &one).unwrap(), Added::Known);
        one.data = std::fs::read(one.file.take().unwrap()).unwrap();
        assert_eq!(add(port, &one).unwrap(), Added::Known);
        one.data = b"no picture, only words".to_vec();
        assert!(matches!(add(port, &one).unwrap(), Added::Refused(_)));
    }
}
