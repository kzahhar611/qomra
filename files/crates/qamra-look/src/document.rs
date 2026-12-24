//! Colours of a Word or PowerPoint document: the codes written in it, the colours it uses, and its own theme.
//! (A PDF is read by its pages' pictures: `rf_win::look::pdf` and [`crate::logo`].)

use std::collections::HashMap;
use std::io::{Read, Seek};

use crate::color::Rgb;
use crate::describe;
use crate::theme::{Candidate, Source};

/// No part of a document larger than this is read, and no more than this in all: a small file can unfold into a huge one.
const MOST_PART: u64 = 16 << 20;
const MOST_ALL: usize = 96 << 20;

/// Office's own theme colours (2007, 2013 and 2023): a document that never set its colours says nothing about a brand.
const OFFICE: [&str; 18] = [
    "4f81bd", "c0504d", "9bbb59", "8064a2", "4bacc6", "f79646", "4472c4", "ed7d31", "a5a5a5", "ffc000", "5b9bd5", "70ad47", "156082", "e97132", "196b24", "0f9ed5", "a02b93", "4ea72e",
];

#[derive(Debug, PartialEq, Eq)]
pub struct Unreadable;

/// The colours in their order of meaning: written codes, then what the pages use most, then the theme.
pub fn colors(file: impl Read + Seek) -> Result<Vec<Candidate>, Unreadable> {
    let mut zip = zip::ZipArchive::new(file).map_err(|_| Unreadable)?;
    let mut names: Vec<String> = zip.file_names().flatten().map(|n| n.into_owned()).collect();
    names.sort_by_key(|n| (slide_number(n).unwrap_or(0), n.clone()));
    if !names.iter().any(|n| n == "word/document.xml" || n == "ppt/presentation.xml") {
        return Err(Unreadable);
    }
    let mut out: Vec<Candidate> = Vec::new();
    let mut used: HashMap<Rgb, (u32, Source)> = HashMap::new();
    let mut theme = Vec::new();
    let mut read = 0;
    for name in names {
        let slide = slide_number(&name);
        let is_theme = name.contains("/theme/theme") && name.ends_with(".xml");
        if slide.is_none() && !is_theme && name != "word/document.xml" {
            continue;
        }
        let mut body = Vec::new();
        let part = zip.by_name(&name).map_err(|_| Unreadable)?;
        part.take(MOST_PART).read_to_end(&mut body).map_err(|_| Unreadable)?;
        read += body.len();
        if read > MOST_ALL {
            break;
        }
        let xml = String::from_utf8_lossy(&body);
        if is_theme {
            theme.extend(attributes(xml.split("</a:clrScheme>").next().unwrap_or(""), "srgbClr val=\""));
            continue;
        }
        let source = slide.map_or(Source::Document, Source::DocumentPage);
        for m in describe::colors(&plain_text(&xml), 12).into_iter().filter(|m| m.code) {
            if !out.iter().any(|c| c.color == m.color) {
                out.push(Candidate { color: m.color, source, role: m.role });
            }
        }
        for c in ["srgbClr val=\"", "w:color w:val=\"", "w:fill=\""].iter().flat_map(|a| attributes(&xml, a)) {
            used.entry(c).or_insert((0, source)).0 += 1;
        }
    }
    let mut used: Vec<(Rgb, (u32, Source))> = used.into_iter().collect();
    used.sort_by(|a, b| b.1.0.cmp(&a.1.0).then(a.0.cmp(&b.0)));
    let own = |c: &Rgb| !OFFICE.contains(&&c.to_string()[1..]);
    let later = used.into_iter().map(|(c, (_, s))| (c, s)).chain(theme.into_iter().map(|c| (c, Source::Document)));
    for (color, source) in later.filter(|(c, _)| own(c)) {
        if out.len() < 12 && !out.iter().any(|c| c.color == color) {
            out.push(Candidate { color, source, role: None });
        }
    }
    Ok(out)
}

/// "ppt/slides/slide12.xml" is slide 12.
fn slide_number(name: &str) -> Option<u32> {
    name.strip_prefix("ppt/slides/slide")?.strip_suffix(".xml")?.parse().ok()
}

fn attributes(xml: &str, start: &str) -> Vec<Rgb> {
    xml.match_indices(start).filter_map(|(i, s)| Rgb::parse(xml.get(i + s.len()..i + s.len() + 6)?)).collect()
}

/// The words between the tags. A paragraph's end is a line's end; the runs of one word stay together.
fn plain_text(xml: &str) -> String {
    let mut out = String::new();
    let mut rest = xml;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        let Some(end) = rest[at..].find('>') else { return out };
        let tag = &rest[at..at + end];
        if tag.starts_with("</w:p") || tag.starts_with("</a:p") || tag.starts_with("<w:tab") || tag.starts_with("<w:br") {
            out.push('\n');
        }
        rest = &rest[at + end + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::describe::Role;
    use std::io::{Cursor, Write};

    fn office(parts: &[(&str, &str)]) -> Cursor<Vec<u8>> {
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (n, b) in parts {
            z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b.as_bytes()).unwrap();
        }
        let mut c = z.finish().unwrap();
        c.set_position(0);
        c
    }

    #[test]
    fn a_word_brand_guide() {
        let doc = "<w:p><w:r><w:t>اللون الأساسي: #1F</w:t></w:r><w:r><w:t>6B4A</w:t></w:r></w:p><w:p><w:r><w:rPr><w:color w:val=\"C96F0A\"/></w:rPr><w:t>Accent: #E0B050</w:t></w:r></w:p>";
        let theme = "<a:clrScheme><a:srgbClr val=\"4472C4\"/><a:srgbClr val=\"112233\"/></a:clrScheme><a:srgbClr val=\"998877\"/>";
        let got = colors(office(&[("word/document.xml", doc), ("word/theme/theme1.xml", theme)])).unwrap();
        let hex: Vec<String> = got.iter().map(|c| c.color.to_string()).collect();
        assert_eq!(hex, ["#1f6b4a", "#e0b050", "#c96f0a", "#112233"], "written, used, the theme's own; not Office's");
        assert_eq!(got[0].role, Some(Role::Main));
        assert_eq!(got[1].role, Some(Role::Accent));
    }

    #[test]
    fn a_deck_says_the_slide() {
        let s = |c: &str| format!("<a:p><a:solidFill><a:srgbClr val=\"{c}\"/></a:solidFill><a:t>Hello</a:t></a:p>");
        let got = colors(office(&[("ppt/presentation.xml", ""), ("ppt/slides/slide10.xml", &s("0B5A8F")), ("ppt/slides/slide2.xml", &(s("7A1F33") + &s("7A1F33")))])).unwrap();
        assert_eq!(got.iter().map(|c| (c.color.to_string(), c.source)).collect::<Vec<_>>(), [("#7a1f33".into(), Source::DocumentPage(2)), ("#0b5a8f".into(), Source::DocumentPage(10))]);
    }

    #[test]
    fn other_files_are_refused_and_an_empty_one_has_no_colours() {
        assert_eq!(colors(Cursor::new(b"not a zip".to_vec())), Err(Unreadable));
        assert_eq!(colors(office(&[("readme.txt", "#1f6b4a")])), Err(Unreadable));
        assert_eq!(colors(office(&[("word/document.xml", "<w:p/>")])), Ok(vec![]));
    }
}
