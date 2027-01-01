//! Texts typed with Vietnam's old fonts (`.VnTime`, the TCVN3 code): the letters with marks are
//! stored as other letters, which only those fonts draw as they should. Turned into the letters
//! they stand for.

use super::{Block, Doc};

/// The stored letters and what each stands for.
const TCVN3: &[(char, char)] = &[
    ('µ', 'à'),
    ('¸', 'á'),
    ('¶', 'ả'),
    ('·', 'ã'),
    ('¹', 'ạ'),
    ('¨', 'ă'),
    ('»', 'ằ'),
    ('¾', 'ắ'),
    ('¼', 'ẳ'),
    ('½', 'ẵ'),
    ('Æ', 'ặ'),
    ('©', 'â'),
    ('Ç', 'ầ'),
    ('Ê', 'ấ'),
    ('È', 'ẩ'),
    ('É', 'ẫ'),
    ('Ë', 'ậ'),
    ('®', 'đ'),
    ('Ì', 'è'),
    ('Ð', 'é'),
    ('Î', 'ẻ'),
    ('Ï', 'ẽ'),
    ('Ñ', 'ẹ'),
    ('ª', 'ê'),
    ('Ò', 'ề'),
    ('Õ', 'ế'),
    ('Ó', 'ể'),
    ('Ô', 'ễ'),
    ('Ö', 'ệ'),
    ('×', 'ì'),
    ('Ý', 'í'),
    ('Ø', 'ỉ'),
    ('Ü', 'ĩ'),
    ('Þ', 'ị'),
    ('ß', 'ò'),
    ('ã', 'ó'),
    ('á', 'ỏ'),
    ('â', 'õ'),
    ('ä', 'ọ'),
    ('«', 'ô'),
    ('å', 'ồ'),
    ('è', 'ố'),
    ('æ', 'ổ'),
    ('ç', 'ỗ'),
    ('é', 'ộ'),
    ('¬', 'ơ'),
    ('ê', 'ờ'),
    ('í', 'ớ'),
    ('ë', 'ở'),
    ('ì', 'ỡ'),
    ('î', 'ợ'),
    ('ï', 'ù'),
    ('ó', 'ú'),
    ('ñ', 'ủ'),
    ('ò', 'ũ'),
    ('ô', 'ụ'),
    ('\u{ad}', 'ư'),
    ('õ', 'ừ'),
    ('ø', 'ứ'),
    ('ö', 'ử'),
    ('÷', 'ữ'),
    ('ù', 'ự'),
    ('ú', 'ỳ'),
    ('ý', 'ý'),
    ('û', 'ỷ'),
    ('ü', 'ỹ'),
    ('þ', 'ỵ'),
    ('¡', 'Ă'),
    ('¢', 'Â'),
    ('§', 'Đ'),
    ('£', 'Ê'),
    ('¤', 'Ô'),
    ('¥', 'Ơ'),
    ('¦', 'Ư'),
];

/// A letter only Vietnamese written in Unicode has.
fn is_unicode(c: char) -> bool {
    matches!(
        c,
        '\u{1EA0}'..='\u{1EF9}' | 'ơ' | 'ư' | 'Ơ' | 'Ư' | 'đ' | 'Đ'
    )
}

fn old(c: char) -> Option<char> {
    TCVN3.iter().find(|(from, _)| *from == c).map(|(_, to)| *to)
}

/// The letter an old font keeps `c` under.
pub(crate) fn stored(c: char) -> Option<char> {
    TCVN3.iter().find(|(_, to)| *to == c).map(|(from, _)| *from)
}

/// Turns the document's text into Unicode when its file (`bytes`) names one of the old fonts and
/// nothing in the text is Unicode Vietnamese already.
pub(super) fn restore(doc: &mut Doc, bytes: &[u8]) {
    let names =
        bytes.windows(3).any(|w| w == b".Vn") || bytes.windows(6).any(|w| w == b".\0V\0n\0");
    if !names {
        return;
    }
    let (mut stored, mut unicode) = (0, 0);
    each(doc, &mut |text| {
        for c in text.chars() {
            stored += usize::from(!c.is_ascii() && old(c).is_some());
            unicode += usize::from(is_unicode(c));
        }
    });
    if stored == 0 || unicode > 0 {
        return;
    }
    each(doc, &mut |text| {
        if !text.is_ascii() {
            *text = text.chars().map(|c| old(c).unwrap_or(c)).collect();
        }
    });
}

/// Every text of the document.
fn each(doc: &mut Doc, f: &mut impl FnMut(&mut String)) {
    match doc {
        Doc::Text { blocks, .. } => {
            for block in blocks {
                match block {
                    Block::Heading(_, spans) | Block::Paragraph(spans) | Block::Item(_, spans) => {
                        spans.iter_mut().for_each(|s| f(&mut s.text));
                    }
                    Block::Table(rows) => rows.iter_mut().flatten().for_each(&mut *f),
                    Block::Fact(_, value) => f(value),
                    Block::PageBreak | Block::Image => {}
                }
            }
        }
        Doc::Sheet(sheet) => {
            sheet.rows.iter_mut().flatten().for_each(|c| f(&mut c.text));
        }
        Doc::Slides(slides) => {
            for slide in slides {
                f(&mut slide.title);
                slide.lines.iter_mut().for_each(|(_, line)| f(line));
            }
        }
        Doc::Picture { .. } => {}
    }
}

#[cfg(test)]
mod tests {
    use super::super::Span;
    use super::*;

    fn read(text: &str, file: &[u8]) -> String {
        let mut doc = Doc::Text {
            blocks: vec![Block::Paragraph(vec![Span {
                text: text.into(),
                ..Span::default()
            }])],
            cut: false,
        };
        restore(&mut doc, file);
        let mut out = String::new();
        each(&mut doc, &mut |t| out.push_str(t));
        out
    }

    #[test]
    fn old_fonts_become_unicode() {
        assert_eq!(
            read("Céng hoµ x· héi", b"{\\f1 .VnTime;}"),
            "Cộng hoà xã hội"
        );
        assert_eq!(read("B¶n vÏ kÕt cÊu", b"x.\0V\0n\0T\0"), "Bản vẽ kết cấu");
        // No such font, or Unicode already.
        assert_eq!(read("Céng", b"Times"), "Céng");
        assert_eq!(read("Cộng é", b".VnTime"), "Cộng é");
    }
}
