//! A small PDF writer for the guide and for a saved capture. Text is drawn as the outlines of its shaped letters: Arabic comes out
//! joined and in order on every reader, and nothing depends on the reader's fonts. The price: text in the PDF cannot be selected.

use std::fmt::Write as _;
use std::io::Write as _;

use resvg::tiny_skia::PathSegment;
use resvg::usvg;

use crate::doc::{Area, Picture};
use crate::file::{jpeg, on_white};

pub struct Pdf {
    objects: Vec<Vec<u8>>,
    pages: Vec<usize>,
    /// The page being drawn: its size, its commands and its pictures.
    page: Option<(f32, f32, String, Vec<usize>)>,
}

const CATALOG: usize = 1;
const PAGES: usize = 2;
const INFO: usize = 3;

fn deflate(data: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(data)?;
    Ok(e.finish()?)
}

/// UTF-16 with its mark, in hex: any language in the title.
fn text(s: &str) -> String {
    s.encode_utf16().fold(String::from("<FEFF"), |mut o, u| {
        let _ = write!(o, "{u:04X}");
        o
    }) + ">"
}

fn n(v: f32) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" { "0".into() } else { s.into() }
}

impl Default for Pdf {
    fn default() -> Pdf {
        Pdf { objects: vec![Vec::new(); 3], pages: Vec::new(), page: None }
    }
}

impl Pdf {
    fn add(&mut self, body: Vec<u8>) -> usize {
        self.objects.push(body);
        self.objects.len()
    }

    fn stream(&mut self, dict: &str, data: &[u8]) -> usize {
        let mut b = format!("<< /Length {} {dict} >>\nstream\n", data.len()).into_bytes();
        b.extend_from_slice(data);
        b.extend_from_slice(b"\nendstream");
        self.add(b)
    }

    /// Begins a page, in points. Places on it are from its top left corner, y down.
    pub fn page(&mut self, w: f32, h: f32) -> anyhow::Result<()> {
        self.end_page()?;
        self.page = Some((w, h, format!("1 0 0 -1 0 {} cm\n", n(h)), Vec::new()));
        Ok(())
    }

    fn end_page(&mut self) -> anyhow::Result<()> {
        let Some((w, h, ops, pictures)) = self.page.take() else { return Ok(()) };
        let content = deflate(ops.as_bytes())?;
        let content = self.stream("/Filter /FlateDecode", &content);
        let names: String = pictures.iter().map(|id| format!("/P{id} {id} 0 R ")).collect();
        let page = format!("<< /Type /Page /Parent {PAGES} 0 R /MediaBox [0 0 {} {}] /Contents {content} 0 R /Resources << /XObject << {names}>> >> >>", n(w), n(h));
        let id = self.add(page.into_bytes());
        self.pages.push(id);
        Ok(())
    }

    /// Draws SVG markup (its units are the page's points): filled and stroked paths, and text as its letters' outlines.
    pub fn svg(&mut self, markup: &str) -> anyhow::Result<()> {
        let Some((w, h, ops, _)) = &mut self.page else { return Ok(()) };
        let tree = crate::render::parse(&format!("<svg xmlns='http://www.w3.org/2000/svg' width='{w}' height='{h}'>{markup}</svg>"))?;
        group(tree.root(), ops);
        Ok(())
    }

    pub fn picture(&mut self, p: &Picture, at: Area) -> anyhow::Result<()> {
        let flat = deflate(&on_white(p))?;
        // (a screen of windows packs well without loss; a photograph does not, and goes in as a JPEG)
        let (data, filter) = if flat.len() > 1_500_000 { (jpeg(p, 88)?, "DCTDecode") } else { (flat, "FlateDecode") };
        let id = self.stream(&format!("/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /{filter}", p.w, p.h), &data);
        if let Some((_, _, ops, pictures)) = &mut self.page {
            pictures.push(id);
            let _ = writeln!(ops, "q {} 0 0 {} {} {} cm /P{id} Do Q", n(at.w), n(-at.h), n(at.x), n(at.bottom()));
        }
        Ok(())
    }

    pub fn finish(mut self, title: &str, arabic: bool) -> anyhow::Result<Vec<u8>> {
        self.end_page()?;
        let lang = if arabic { "ar" } else { "en" };
        let direction = if arabic { " /ViewerPreferences << /Direction /R2L /DisplayDocTitle true >>" } else { " /ViewerPreferences << /DisplayDocTitle true >>" };
        self.objects[CATALOG - 1] = format!("<< /Type /Catalog /Pages {PAGES} 0 R /Lang ({lang}){direction} >>").into_bytes();
        let kids: String = self.pages.iter().map(|p| format!("{p} 0 R ")).collect();
        self.objects[PAGES - 1] = format!("<< /Type /Pages /Kids [{kids}] /Count {} >>", self.pages.len()).into_bytes();
        self.objects[INFO - 1] = format!("<< /Title {} /Producer (Qomra) >>", text(title)).into_bytes();
        let mut out = b"%PDF-1.5\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let mut places = Vec::new();
        for (i, o) in self.objects.iter().enumerate() {
            places.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(o);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref = out.len();
        let count = self.objects.len() + 1;
        out.extend_from_slice(format!("xref\n0 {count}\n0000000000 65535 f \n").as_bytes());
        for p in places {
            out.extend_from_slice(format!("{p:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(format!("trailer\n<< /Size {count} /Root {CATALOG} 0 R /Info {INFO} 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes());
        Ok(out)
    }
}

fn group(g: &usvg::Group, out: &mut String) {
    for node in g.children() {
        match node {
            usvg::Node::Group(g) => group(g, out),
            usvg::Node::Text(t) => group(t.flattened(), out),
            usvg::Node::Path(p) => path(p, out),
            usvg::Node::Image(_) => {}
        }
    }
}

fn path(p: &usvg::Path, out: &mut String) {
    let solid = |paint: &usvg::Paint| match paint {
        usvg::Paint::Color(c) => Some(format!("{} {} {}", n(f32::from(c.red) / 255.), n(f32::from(c.green) / 255.), n(f32::from(c.blue) / 255.))),
        _ => None,
    };
    let fill = p.fill().and_then(|f| Some((solid(f.paint())?, f.rule())));
    let stroke = p.stroke().and_then(|s| Some((solid(s.paint())?, s.width().get())));
    if !p.is_visible() || fill.is_none() && stroke.is_none() {
        return;
    }
    let t = p.abs_transform();
    let _ = write!(out, "q {} {} {} {} {} {} cm ", six(t.sx), six(t.ky), six(t.kx), six(t.sy), n(t.tx), n(t.ty));
    if let Some((c, _)) = &fill {
        let _ = write!(out, "{c} rg ");
    }
    if let Some((c, w)) = &stroke {
        let _ = write!(out, "{c} RG {} w 1 J 1 j ", n(*w));
    }
    let mut last = (0f32, 0f32);
    for s in p.data().segments() {
        match s {
            PathSegment::MoveTo(a) => {
                let _ = write!(out, "{} {} m ", n(a.x), n(a.y));
                last = (a.x, a.y);
            }
            PathSegment::LineTo(a) => {
                let _ = write!(out, "{} {} l ", n(a.x), n(a.y));
                last = (a.x, a.y);
            }
            PathSegment::QuadTo(c, a) => {
                // (PDF has cubic curves only)
                let third = |from: f32, c: f32| from + (c - from) * 2. / 3.;
                let _ = write!(out, "{} {} {} {} {} {} c ", n(third(last.0, c.x)), n(third(last.1, c.y)), n(third(a.x, c.x)), n(third(a.y, c.y)), n(a.x), n(a.y));
                last = (a.x, a.y);
            }
            PathSegment::CubicTo(c, d, a) => {
                let _ = write!(out, "{} {} {} {} {} {} c ", n(c.x), n(c.y), n(d.x), n(d.y), n(a.x), n(a.y));
                last = (a.x, a.y);
            }
            PathSegment::Close => out.push_str("h "),
        }
    }
    let even = matches!(fill, Some((_, usvg::FillRule::EvenOdd)));
    out.push_str(match (fill.is_some(), stroke.is_some(), even) {
        (true, true, false) => "B Q\n",
        (true, true, true) => "B* Q\n",
        (true, false, false) => "f Q\n",
        (true, false, true) => "f* Q\n",
        _ => "S Q\n",
    });
}

/// A scale can be a hundredth of a unit (a letter's outline is in the font's units): more decimals than a place.
fn six(v: f32) -> String {
    let s = format!("{v:.7}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" { "0".into() } else { s.into() }
}

/// A capture as a PDF of one page: the picture's own shape, no larger than A4's long side.
pub fn one_picture(p: &Picture, title: &str, arabic: bool) -> anyhow::Result<Vec<u8>> {
    let k = (841.89 / p.w.max(p.h) as f32).min(0.75);
    let (w, h) = (p.w as f32 * k, p.h as f32 * k);
    let mut pdf = Pdf::default();
    pdf.page(w, h)?;
    pdf.picture(p, Area::new(0., 0., w, h))?;
    pdf.finish(title, arabic)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Every object is where the table says it is.
    pub fn check(pdf: &[u8]) -> usize {
        assert!(pdf.starts_with(b"%PDF-1.5") && pdf.ends_with(b"%%EOF\n"));
        let tail = String::from_utf8_lossy(&pdf[pdf.len() - 60..]).into_owned();
        let xref: usize = tail.split("startxref\n").nth(1).unwrap().lines().next().unwrap().parse().unwrap();
        let table = String::from_utf8_lossy(&pdf[xref..]).into_owned();
        let count: usize = table.lines().nth(1).unwrap().split(' ').nth(1).unwrap().parse().unwrap();
        for i in 1..count {
            let at: usize = table.lines().nth(2 + i).unwrap()[..10].parse().unwrap();
            assert!(pdf[at..].starts_with(format!("{i} 0 obj\n").as_bytes()), "object {i}");
        }
        count - 1
    }

    #[test]
    fn a_page_of_text_and_a_picture_is_a_whole_file() {
        let mut p = Pdf::default();
        p.page(300., 200.).unwrap();
        p.svg("<text x='10' y='50' font-size='20' font-family='DejaVu Sans, Segoe UI'>احفظ</text><rect x='1' y='1' width='9' height='9' fill='red' stroke='#000'/>").unwrap();
        p.picture(&Picture::new(2, 2, vec![9; 16]).unwrap(), Area::new(10., 60., 50., 50.)).unwrap();
        p.page(300., 200.).unwrap();
        let bytes = p.finish("دليل", true).unwrap();
        assert!(check(&bytes) >= 8);
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("/Count 2") && s.contains("/Lang (ar)") && s.contains("<FEFF062F06440064A".get(..12).unwrap()));
    }

    #[test]
    fn a_capture_is_one_page_of_its_own_shape() {
        let bytes = one_picture(&Picture::new(400, 100, vec![255; 160_000]).unwrap(), "x", false).unwrap();
        check(&bytes);
        assert!(String::from_utf8_lossy(&bytes).contains("/MediaBox [0 0 300 75]"));
    }
}
