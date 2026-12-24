//! The lines of a file, and where each stands. Read in pieces or up to a limit, so that no file fills the memory.

use std::io::{Cursor, Read, Seek};
use std::path::Path;

use encoding_rs::{CoderResult, UTF_8};
use zip::ZipArchive;
use zip::result::ZipError;

use crate::Needle;
use crate::xml::{self, Bit};

/// Where in a file the words stand. Only what the file itself says: a Word file without page marks has no page here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Line(u64),
    Page(u32),
    Sheet(String),
    Slide(u32),
    /// A file inside the ZIP, and the place in it.
    Inside(String, Option<Box<Place>>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub line: String,
    pub place: Option<Place>,
}

/// Why a file was not read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Unread {
    Password,
    /// Another program holds it.
    InUse,
    NoAccess,
    /// It is in the cloud, and reading it would download it.
    Online,
    /// Larger than what is read.
    TooBig,
    Damaged,
    /// PDF and the old Office formats: only Windows' index reads them.
    Format,
}

const TEXT: &[&str] = &[
    "txt", "text", "md", "markdown", "log", "csv", "tsv", "json", "jsonl", "xml", "yaml", "yml", "toml", "ini", "cfg", "conf", "env", "srt", "vtt", "ics", "vcf", "eml", "tex",
    "sql", "rs", "py", "js", "mjs", "jsx", "ts", "tsx", "css", "scss", "c", "h", "cpp", "hpp", "cc", "cs", "java", "kt", "swift", "go", "rb", "php", "lua", "r", "dart", "vb",
    "ps1", "psm1", "bat", "cmd", "sh", "reg", "gradle", "properties", "svg",
];
const HTML: &[&str] = &["html", "htm", "xhtml"];
const WORD: &[&str] = &["docx", "docm", "dotx"];
const EXCEL: &[&str] = &["xlsx", "xlsm", "xltx"];
const SLIDES: &[&str] = &["pptx", "pptm", "ppsx", "potx"];
const OPEN: &[&str] = &["odt", "ods", "odp", "ott"];
const CLOSED: &[&str] = &["pdf", "doc", "xls", "ppt", "rtf"];

/// The largest text file that is read (in pieces).
const MAX_TEXT: u64 = 256 << 20;
/// The largest part of an office file, and the largest file inside a ZIP, once unpacked.
const MAX_PART: u64 = 48 << 20;
/// How much of one ZIP is unpacked, and how many of its files are looked at.
const MAX_ZIP: u64 = 256 << 20;
const MAX_MEMBERS: usize = 10_000;
/// A line longer than this is searched in parts.
const MAX_LINE: usize = 64 << 10;
const PIECE: usize = 256 << 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    Text,
    Html,
    Word,
    Excel,
    Slides,
    Open,
    Zip,
    Closed,
}

fn format_of(name: &str) -> Option<Format> {
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    let is = |list: &[&str]| list.contains(&ext.as_str());
    Some(match () {
        _ if is(TEXT) => Format::Text,
        _ if is(HTML) => Format::Html,
        _ if is(WORD) => Format::Word,
        _ if is(EXCEL) => Format::Excel,
        _ if is(SLIDES) => Format::Slides,
        _ if is(OPEN) => Format::Open,
        _ if is(CLOSED) => Format::Closed,
        _ if ext == "zip" => Format::Zip,
        _ => return None,
    })
}

/// Whether a file of this name holds words a search looks for (also when they can't be read here: those are told).
pub fn worth_reading(name: &str) -> bool {
    // (Office's own lock files, "~$report.docx")
    !name.starts_with("~$") && format_of(name).is_some()
}

fn io_reason(e: &std::io::Error) -> Unread {
    match e.raw_os_error() {
        // sharing and lock violations
        Some(32 | 33) if cfg!(windows) => Unread::InUse,
        _ if e.kind() == std::io::ErrorKind::PermissionDenied => Unread::NoAccess,
        _ => Unread::Damaged,
    }
}

fn zip_reason(e: &ZipError) -> Unread {
    match e {
        ZipError::Io(e) => io_reason(e),
        ZipError::UnsupportedArchive(m) if *m == ZipError::PASSWORD_REQUIRED => Unread::Password,
        ZipError::InvalidPassword => Unread::Password,
        _ => Unread::Damaged,
    }
}

type Found = Result<Option<Hit>, Unread>;

/// Looks for the first line of the file that holds the words. `Ok(None)`: read, and they are not in it (or stopped).
pub fn look_in(path: &Path, needle: &Needle, stop: &dyn Fn() -> bool) -> Found {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let Some(format) = format_of(&name) else { return Ok(None) };
    if format == Format::Closed {
        return Err(Unread::Format);
    }
    let file = std::fs::File::open(path).map_err(|e| io_reason(&e))?;
    let size = file.metadata().map_err(|e| io_reason(&e))?.len();
    if size == 0 {
        return Ok(None);
    }
    match format {
        Format::Text | Format::Html if size > MAX_TEXT => Err(Unread::TooBig),
        Format::Text | Format::Html => text(file, format == Format::Html, needle, stop),
        _ => in_zip(std::io::BufReader::new(file), format, needle, stop),
    }
}

fn text(mut from: impl Read, html: bool, needle: &Needle, stop: &dyn Fn() -> bool) -> Found {
    let mut raw = vec![0u8; PIECE];
    let mut have = 0;
    // enough to tell the encoding from
    while have < PIECE {
        match from.read(&mut raw[have..]) {
            Ok(0) => break,
            Ok(n) => have += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(io_reason(&e)),
        }
    }
    let (encoding, bom) = rf_core::textload::detect(&raw[..have.min(64 << 10)]);
    // a file named as text that is none
    if encoding == UTF_8 && raw[..have].contains(&0) {
        return Ok(None);
    }
    let mut decoder = encoding.new_decoder_without_bom_handling();
    let (mut line_no, mut held, mut start) = (1u64, String::new(), bom);
    let look = |line: &str, no: u64| {
        let line = if html { std::borrow::Cow::Owned(untagged(line)) } else { std::borrow::Cow::Borrowed(line) };
        needle.find(&line).map(|line| Hit { line, place: Some(Place::Line(no)) })
    };
    loop {
        if stop() {
            return Ok(None);
        }
        let last = have == 0;
        let mut piece = &raw[start.min(have)..have];
        loop {
            held.reserve(decoder.max_utf8_buffer_length(piece.len()).unwrap_or(PIECE * 3));
            let (r, read, _) = decoder.decode_to_string(piece, &mut held, last);
            piece = &piece[read..];
            if r == CoderResult::InputEmpty {
                break;
            }
        }
        let mut from_byte = 0;
        while let Some(n) = held[from_byte..].find('\n') {
            if let Some(hit) = look(&held[from_byte..from_byte + n], line_no) {
                return Ok(Some(hit));
            }
            line_no += 1;
            from_byte += n + 1;
        }
        held.drain(..from_byte);
        if last {
            return Ok(look(&held, line_no));
        }
        if held.len() > MAX_LINE {
            if let Some(hit) = look(&held, line_no) {
                return Ok(Some(hit));
            }
            // the end is kept, so that words over the cut are found
            let mut keep = held.len() - 1024;
            while !held.is_char_boundary(keep) {
                keep += 1;
            }
            held.drain(..keep);
        }
        start = 0;
        have = loop {
            match from.read(&mut raw) {
                Ok(n) => break n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(io_reason(&e)),
            }
        };
    }
}

/// A line of HTML without what stands between `<` and `>`.
fn untagged(line: &str) -> String {
    let mut out = String::new();
    xml::walk(line, |b| {
        if let Bit::Text(t) = b {
            out.push_str(&xml::plain(t));
        }
        true
    });
    out
}

fn in_zip<R: Read + Seek>(mut from: R, format: Format, needle: &Needle, stop: &dyn Fn() -> bool) -> Found {
    // an Office file with a password is no ZIP but Microsoft's older container
    let mut head = [0u8; 8];
    let n = from.read(&mut head).map_err(|e| io_reason(&e))?;
    if n == 8 && head == [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1] && format != Format::Zip {
        return Err(Unread::Password);
    }
    let mut zip = ZipArchive::new(from).map_err(|e| zip_reason(&e))?;
    match format {
        Format::Word => word(&mut zip, needle),
        Format::Excel => excel(&mut zip, needle, stop),
        Format::Slides => slides(&mut zip, needle, stop),
        Format::Open => open_document(&mut zip, needle),
        _ => members(&mut zip, needle, stop),
    }
}

/// The files of a ZIP, one after the other. A ZIP inside it is not opened.
fn members<R: Read + Seek>(zip: &mut ZipArchive<R>, needle: &Needle, stop: &dyn Fn() -> bool) -> Found {
    let (mut unpacked, mut problem) = (0u64, None);
    for i in 0..zip.len().min(MAX_MEMBERS) {
        if stop() {
            return Ok(None);
        }
        let mut member = match zip.by_index(i) {
            Ok(m) => m,
            Err(e) => {
                problem = problem.or(Some(zip_reason(&e)));
                continue;
            }
        };
        let Ok(name) = member.name().map(|n| n.into_owned()) else { continue };
        let Some(format) = format_of(&name).filter(|f| !matches!(f, Format::Zip | Format::Closed)) else { continue };
        let mut bytes = Vec::new();
        // (the size written in the ZIP can lie: what is really unpacked is counted)
        if let Err(e) = (&mut member).take(MAX_PART + 1).read_to_end(&mut bytes) {
            problem = problem.or(Some(io_reason(&e)));
            continue;
        }
        drop(member);
        unpacked += bytes.len() as u64;
        if bytes.len() as u64 > MAX_PART || unpacked > MAX_ZIP {
            problem = problem.or(Some(Unread::TooBig));
            if unpacked > MAX_ZIP {
                break;
            }
            continue;
        }
        let found = match format {
            Format::Text | Format::Html => text(Cursor::new(bytes), format == Format::Html, needle, stop),
            _ => in_zip(Cursor::new(bytes), format, needle, stop),
        };
        match found {
            Ok(Some(hit)) => return Ok(Some(Hit { line: hit.line, place: Some(Place::Inside(name, hit.place.map(Box::new))) })),
            Ok(None) => {}
            Err(e) => problem = problem.or(Some(e)),
        }
    }
    problem.map_or(Ok(None), Err)
}

/// A part of an office file as text; `None` when the file has no such part.
fn part<R: Read + Seek>(zip: &mut ZipArchive<R>, name: &str) -> Result<Option<String>, Unread> {
    let entry = match zip.by_name(name) {
        Ok(e) => e,
        Err(ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(zip_reason(&e)),
    };
    let mut bytes = Vec::new();
    entry.take(MAX_PART + 1).read_to_end(&mut bytes).map_err(|_| Unread::Damaged)?;
    if bytes.len() as u64 > MAX_PART {
        return Err(Unread::TooBig);
    }
    Ok(Some(String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())))
}

fn word<R: Read + Seek>(zip: &mut ZipArchive<R>, needle: &Needle) -> Found {
    let Some(body) = part(zip, "word/document.xml")? else { return Err(Unread::Damaged) };
    // Word writes where its pages broke when it last saved the file. A file without these marks has one page, or was never laid out:
    // which of the two is not known, so no page is said.
    let paged = body.contains("lastRenderedPageBreak");
    let (mut page, mut line, mut line_page, mut in_text, mut hit) = (1u32, String::new(), 1u32, false, None);
    xml::walk(&body, |b| {
        match b {
            Bit::Open("t", _) => in_text = true,
            Bit::Close("t") => in_text = false,
            Bit::Open("tab" | "br", _) => line.push(' '),
            Bit::Open("lastRenderedPageBreak", _) => {
                page += 1;
                if line.trim().is_empty() {
                    line_page = page;
                }
            }
            Bit::Text(t) if in_text => line.push_str(&xml::plain(t)),
            Bit::Close("p") => {
                hit = needle.find(&line).map(|line| Hit { line, place: paged.then_some(Place::Page(line_page)) });
                line.clear();
                line_page = page;
            }
            _ => {}
        }
        hit.is_none()
    });
    if hit.is_some() {
        return Ok(hit);
    }
    for name in ["word/footnotes.xml", "word/endnotes.xml", "word/header1.xml", "word/footer1.xml"] {
        if let Some(body) = part(zip, name)?
            && let Some(line) = paragraphs(&body, needle)
        {
            return Ok(Some(Hit { line, place: None }));
        }
    }
    Ok(None)
}

/// The first paragraph with the words, of any part whose text stands in `t` within `p` (Word and PowerPoint alike).
fn paragraphs(body: &str, needle: &Needle) -> Option<String> {
    let (mut line, mut in_text, mut hit) = (String::new(), false, None);
    xml::walk(body, |b| {
        match b {
            Bit::Open("t", _) => in_text = true,
            Bit::Close("t") => in_text = false,
            Bit::Open("tab" | "br", _) => line.push(' '),
            Bit::Text(t) if in_text => line.push_str(&xml::plain(t)),
            Bit::Close("p") => {
                hit = needle.find(&line);
                line.clear();
            }
            _ => {}
        }
        hit.is_none()
    });
    hit
}

/// What the relation ids of a part point to, as names in the ZIP (`xl/worksheets/sheet1.xml`).
fn relations<R: Read + Seek>(zip: &mut ZipArchive<R>, folder: &str, of: &str) -> Result<Vec<(String, String)>, Unread> {
    let Some(rels) = part(zip, &format!("{folder}/_rels/{of}.rels"))? else { return Ok(Vec::new()) };
    let mut out = Vec::new();
    xml::walk(&rels, |b| {
        if let Bit::Open("Relationship", a) = b
            && let (Some(id), Some(target)) = (xml::attr(a, "Id"), xml::attr(a, "Target"))
        {
            let target = target.strip_prefix('/').map_or_else(|| format!("{folder}/{target}"), str::to_string);
            out.push((id, target));
        }
        true
    });
    Ok(out)
}

fn slides<R: Read + Seek>(zip: &mut ZipArchive<R>, needle: &Needle, stop: &dyn Fn() -> bool) -> Found {
    let Some(deck) = part(zip, "ppt/presentation.xml")? else { return Err(Unread::Damaged) };
    let rels = relations(zip, "ppt", "presentation.xml")?;
    // the slides in the order they are shown, which their file names do not tell
    let mut order = Vec::new();
    xml::walk(&deck, |b| {
        if let Bit::Open("sldId", a) = b
            && let Some(id) = xml::attr(a, "r:id")
            && let Some((_, target)) = rels.iter().find(|(i, _)| *i == id)
        {
            order.push(target.clone());
        }
        true
    });
    for (i, name) in order.iter().enumerate() {
        if stop() {
            return Ok(None);
        }
        if let Some(body) = part(zip, name)?
            && let Some(line) = paragraphs(&body, needle)
        {
            return Ok(Some(Hit { line, place: Some(Place::Slide(i as u32 + 1)) }));
        }
    }
    Ok(None)
}

fn excel<R: Read + Seek>(zip: &mut ZipArchive<R>, needle: &Needle, stop: &dyn Fn() -> bool) -> Found {
    let Some(book) = part(zip, "xl/workbook.xml")? else { return Err(Unread::Damaged) };
    let rels = relations(zip, "xl", "workbook.xml")?;
    let mut sheets = Vec::new();
    xml::walk(&book, |b| {
        if let Bit::Open("sheet", a) = b
            && let (Some(name), Some(id)) = (xml::attr(a, "name"), xml::attr(a, "r:id"))
            && let Some((_, target)) = rels.iter().find(|(i, _)| *i == id)
        {
            sheets.push((name, target.clone()));
        }
        true
    });
    // the texts of the cells stand together in one part, and the cells name them by number
    let mut texts: Vec<String> = Vec::new();
    if let Some(shared) = part(zip, "xl/sharedStrings.xml")? {
        let (mut one, mut in_text, mut phonetic) = (String::new(), false, false);
        xml::walk(&shared, |b| {
            match b {
                Bit::Open("rPh", _) => phonetic = true,
                Bit::Close("rPh") => phonetic = false,
                Bit::Open("t", _) => in_text = true,
                Bit::Close("t") => in_text = false,
                Bit::Text(t) if in_text && !phonetic => one.push_str(&xml::plain(t)),
                Bit::Close("si") => texts.push(std::mem::take(&mut one)),
                _ => {}
            }
            true
        });
    }
    for (name, target) in sheets {
        if stop() {
            return Ok(None);
        }
        let Some(body) = part(zip, &target)? else { continue };
        let (mut row, mut value, mut shared, mut in_value, mut hit) = (String::new(), String::new(), false, false, None);
        xml::walk(&body, |b| {
            match b {
                Bit::Open("c", a) => {
                    shared = xml::attr(a, "t").as_deref() == Some("s");
                    value.clear();
                }
                Bit::Open("v" | "t", _) => in_value = true,
                Bit::Close("v" | "t") => in_value = false,
                Bit::Text(t) if in_value => value.push_str(&xml::plain(t)),
                Bit::Close("c") if !value.is_empty() => {
                    let cell = if shared { value.trim().parse::<usize>().ok().and_then(|i| texts.get(i)).map_or("", |s| s.as_str()) } else { value.as_str() };
                    if !row.is_empty() {
                        row.push(' ');
                    }
                    row.push_str(cell);
                }
                Bit::Close("row") => {
                    hit = needle.find(&row);
                    row.clear();
                }
                _ => {}
            }
            hit.is_none()
        });
        if let Some(line) = hit {
            return Ok(Some(Hit { line, place: Some(Place::Sheet(name)) }));
        }
    }
    Ok(None)
}

fn open_document<R: Read + Seek>(zip: &mut ZipArchive<R>, needle: &Needle) -> Found {
    if part(zip, "META-INF/manifest.xml")?.is_some_and(|m| m.contains("encryption-data")) {
        return Err(Unread::Password);
    }
    let Some(body) = part(zip, "content.xml")? else { return Err(Unread::Damaged) };
    let (mut line, mut depth, mut slide, mut sheet, mut hit) = (String::new(), 0u32, 0u32, None::<String>, None);
    xml::walk(&body, |b| {
        match b {
            Bit::Open("page", _) => slide += 1,
            Bit::Open("table", a) => sheet = xml::attr(a, "table:name"),
            Bit::Close("table") => sheet = None,
            Bit::Open("p" | "h", _) => depth += 1,
            Bit::Open("s" | "tab" | "line-break", _) => line.push(' '),
            Bit::Text(t) if depth > 0 => line.push_str(&xml::plain(t)),
            Bit::Close("p" | "h") => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    // (a table in a text document has a name too, but no sheet to go to)
                    let place = if slide > 0 { Some(Place::Slide(slide)) } else { sheet.clone().filter(|_| body.contains("<office:spreadsheet")).map(Place::Sheet) };
                    hit = needle.find(&line).map(|line| Hit { line, place });
                    line.clear();
                }
            }
            _ => {}
        }
        hit.is_none()
    });
    Ok(hit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::path::PathBuf;

    struct Folder(PathBuf);

    impl Folder {
        fn new(tag: &str) -> Folder {
            let d = std::env::temp_dir().join(format!("qamra-search-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Folder(d)
        }

        fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let p = self.0.join(name);
            std::fs::write(&p, bytes).unwrap();
            p
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn zipped(parts: &[(&str, &[u8])]) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, body) in parts {
            z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(body).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    fn find(p: &Path, words: &str) -> Found {
        look_in(p, &Needle::new(words, false).unwrap(), &|| false)
    }

    fn docx() -> Vec<u8> {
        zipped(&[(
            "word/document.xml",
            "<w:document><w:body><w:p><w:r><w:t>المقدمة</w:t></w:r></w:p><w:p><w:r><w:lastRenderedPageBreak/><w:t>زادت </w:t></w:r><w:r><w:t>المبيعات في الفرع</w:t></w:r></w:p></w:body></w:document>".as_bytes(),
        )])
    }

    fn pptx() -> Vec<u8> {
        zipped(&[
            ("ppt/presentation.xml", br#"<p:presentation><p:sldIdLst><p:sldId id="256" r:id="rId9"/><p:sldId id="257" r:id="rId3"/></p:sldIdLst></p:presentation>"#),
            ("ppt/_rels/presentation.xml.rels", br#"<Relationships><Relationship Id="rId3" Target="slides/slide1.xml"/><Relationship Id="rId9" Target="/ppt/slides/slide2.xml"/></Relationships>"#),
            ("ppt/slides/slide1.xml", b"<p:sld><a:p><a:r><a:t>Sales target for 2026</a:t></a:r></a:p></p:sld>"),
            ("ppt/slides/slide2.xml", b"<p:sld><a:p><a:r><a:t>Welcome</a:t></a:r></a:p></p:sld>"),
        ])
    }

    #[test]
    fn a_line_of_text_with_its_number() {
        let d = Folder::new("text");
        let p = d.file("a.txt", "one\r\ntwo\r\nإجمالي المبيعات للربع الأول\r\n".as_bytes());
        assert_eq!(find(&p, "اجمالى المبيعات").unwrap(), Some(Hit { line: "إجمالي المبيعات للربع الأول".into(), place: Some(Place::Line(3)) }));
        assert_eq!(find(&p, "nothing").unwrap(), None);
        // the last line has no end
        assert_eq!(find(&d.file("b.txt", b"x\nlast words"), "last").unwrap().unwrap().place, Some(Place::Line(2)));
        // UTF-16, as Notepad wrote it
        let wide: Vec<u8> = [0xFF, 0xFE].into_iter().chain("سطر\nالمبيعات".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        assert_eq!(find(&d.file("c.txt", &wide), "المبيعات").unwrap().unwrap().place, Some(Place::Line(2)));
        // tags are no words
        let h = d.file("d.html", b"<p class='sales'>None</p>\n<p>Our <b>sal</b>es</p>");
        assert_eq!(find(&h, "sales").unwrap(), Some(Hit { line: "Our sales".into(), place: Some(Place::Line(2)) }));
        assert_eq!(find(&d.file("e.txt", b"\0\x01sales"), "sales").unwrap(), None, "not a text");
        assert_eq!(find(&d.file("f.txt", b""), "sales").unwrap(), None);
    }

    #[test]
    fn words_over_the_pieces_of_a_big_file() {
        let d = Folder::new("big");
        // one line longer than a piece, the words exactly over its end
        let mut s = "ا".repeat(PIECE / 2 - 5);
        s.push_str(" المبيعات زادت");
        s.push_str(&"ب".repeat(PIECE));
        assert!(find(&d.file("one.txt", s.as_bytes()), "المبيعات زادت").unwrap().unwrap().line.contains("المبيعات زادت"));
        let mut s = "a line\n".repeat(200_000);
        s.push_str("the end");
        assert_eq!(find(&d.file("many.log", s.as_bytes()), "the end").unwrap().unwrap().place, Some(Place::Line(200_001)));
    }

    #[test]
    fn word_says_its_page_only_when_the_file_does() {
        let d = Folder::new("word");
        assert_eq!(find(&d.file("a.docx", &docx()), "المبيعات").unwrap(), Some(Hit { line: "زادت المبيعات في الفرع".into(), place: Some(Place::Page(2)) }));
        let plain = zipped(&[("word/document.xml", b"<w:document><w:p><w:r><w:t>sales</w:t></w:r></w:p></w:document>")]);
        assert_eq!(find(&d.file("b.docx", &plain), "sales").unwrap(), Some(Hit { line: "sales".into(), place: None }));
    }

    #[test]
    fn a_slide_is_counted_in_the_order_shown() {
        let d = Folder::new("slides");
        assert_eq!(find(&d.file("a.pptx", &pptx()), "sales target").unwrap().unwrap().place, Some(Place::Slide(2)));
    }

    #[test]
    fn a_sheet_by_its_name() {
        let d = Folder::new("sheet");
        let x = zipped(&[
            ("xl/workbook.xml", "<workbook><sheets><sheet name=\"بيانات\" sheetId=\"1\" r:id=\"rId1\"/><sheet name=\"ملخص\" sheetId=\"2\" r:id=\"rId2\"/></sheets></workbook>".as_bytes()),
            ("xl/_rels/workbook.xml.rels", br#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Target="worksheets/sheet2.xml"/></Relationships>"#),
            ("xl/sharedStrings.xml", "<sst><si><t>س</t></si><si><r><t>إجمالي </t></r><r><t>المبيعات</t></r></si></sst>".as_bytes()),
            ("xl/worksheets/sheet1.xml", br#"<worksheet><sheetData><row><c t="s"><v>0</v></c></row></sheetData></worksheet>"#),
            ("xl/worksheets/sheet2.xml", br#"<worksheet><sheetData><row><c t="s"><v>1</v></c><c><v>4200</v></c><c t="s"><v>99</v></c></row><row><c t="inlineStr"><is><t>inline</t></is></c></row></sheetData></worksheet>"#),
        ]);
        let p = d.file("a.xlsx", &x);
        assert_eq!(find(&p, "المبيعات 4200").unwrap(), Some(Hit { line: "إجمالي المبيعات 4200".into(), place: Some(Place::Sheet("ملخص".into())) }));
        assert!(find(&p, "inline").unwrap().is_some());
    }

    #[test]
    fn open_document_files() {
        let d = Folder::new("odf");
        let body = b"<office:document-content><office:spreadsheet><table:table table:name=\"Sum\"><text:p>first <text:span>quarter</text:span></text:p></table:table></office:spreadsheet></office:document-content>";
        assert_eq!(find(&d.file("a.ods", &zipped(&[("content.xml", body)])), "first quarter").unwrap(), Some(Hit { line: "first quarter".into(), place: Some(Place::Sheet("Sum".into())) }));
        let locked = zipped(&[("META-INF/manifest.xml", b"<manifest:encryption-data/>"), ("content.xml", b"\x01")]);
        assert_eq!(find(&d.file("b.odt", &locked), "x"), Err(Unread::Password));
    }

    #[test]
    fn inside_a_zip_with_the_name_of_the_file_in_it() {
        let d = Folder::new("zip");
        let z = zipped(&[("notes/readme.txt", b"hello"), ("deck.pptx", &pptx()), ("inner.zip", &zipped(&[("a.txt", b"secret words")]))]);
        let p = d.file("old.zip", &z);
        assert_eq!(find(&p, "sales").unwrap().unwrap().place, Some(Place::Inside("deck.pptx".into(), Some(Box::new(Place::Slide(2))))));
        assert_eq!(find(&p, "secret words").unwrap(), None);
    }

    #[test]
    fn what_can_not_be_read_says_why() {
        let d = Folder::new("unread");
        assert_eq!(find(&d.file("a.docx", b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1 locked"), "x"), Err(Unread::Password));
        assert_eq!(find(&d.file("b.xlsx", b"not a zip at all"), "x"), Err(Unread::Damaged));
        assert_eq!(find(&d.file("c.pdf", b"%PDF-1.7"), "x"), Err(Unread::Format));
        assert_eq!(find(&d.file("d.docx", &zipped(&[("other.xml", b"")])), "x"), Err(Unread::Damaged));
        assert!(worth_reading("تقرير.DOCX") && worth_reading("a.pdf"));
        assert!(!worth_reading("a.exe") && !worth_reading("README") && !worth_reading("~$a.docx"));
        assert_eq!(find(&d.file("g.exe", b"MZ"), "x"), Ok(None));
    }

    #[test]
    fn a_part_that_unpacks_to_too_much_is_left() {
        let d = Folder::new("bomb");
        let huge = vec![b' '; MAX_PART as usize + 10];
        let p = d.file("a.docx", &zipped(&[("word/document.xml", &huge)]));
        assert!(std::fs::metadata(&p).unwrap().len() < 1 << 20);
        assert_eq!(find(&p, "x"), Err(Unread::TooBig));
    }

    #[test]
    fn a_stop_is_heard() {
        let d = Folder::new("stop");
        let p = d.file("a.txt", b"sales");
        assert_eq!(look_in(&p, &Needle::new("sales", false).unwrap(), &|| true), Ok(None));
    }
}
