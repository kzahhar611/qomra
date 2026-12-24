//! The document to pixels. The editor's preview and every saved picture are drawn by [`draw`], so what is seen is what is saved.
//!
//! WHAT IS HIDDEN IS GONE. A hidden part is not a layer over the picture: its pixels, and those of everything drawn under it, are
//! replaced ([`hide`]) before the picture is encoded. The flat cover takes its colour from the pixels AROUND the part, never from it.
//! The mosaic is not the usual one (whose small squares can be matched against known letters): its squares are at least half as big
//! as the part is high, their colours are coarse, and their places are mixed.

use std::fmt::Write as _;
use std::sync::{Arc, OnceLock};

use resvg::tiny_skia::{FilterQuality, Pixmap, PixmapPaint, PremultipliedColorU8, Transform};
use resvg::usvg;

use crate::doc::{Area, Cover, Document, HIGHLIGHT, Object, Picture, Pt, Shape};
use crate::{is_rtl, xml};

/// Segoe UI has Arabic and Latin letters of one design; the others stand in for it where it is not.
pub const FONTS: &str = "'Segoe UI', Tahoma, Arial, 'DejaVu Sans', sans-serif";

/// The system's fonts, read once (some hundred milliseconds: call it from a worker first).
pub fn fonts() -> Arc<usvg::fontdb::Database> {
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut db = usvg::fontdb::Database::new();
            db.load_system_fonts();
            db.set_sans_serif_family(if cfg!(windows) { "Segoe UI" } else { "DejaVu Sans" });
            Arc::new(db)
        })
        .clone()
}

pub(crate) fn parse(svg: &str) -> anyhow::Result<usvg::Tree> {
    let options = usvg::Options { fontdb: fonts(), ..Default::default() };
    Ok(usvg::Tree::from_str(svg, &options)?)
}

/// `line` with the marks that lay it out right to left when it is (usvg takes every line for a left-to-right one).
pub(crate) fn directed(line: &str) -> String {
    // (a mark of the text's own could take ours apart: they have no shape, so nothing is lost)
    let clean: String = line.chars().filter(|c| !matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')).collect();
    if is_rtl(&clean) { format!("\u{202B}{clean}\u{202C}") } else { clean }
}

/// The widths of single lines at one size and weight.
pub(crate) fn widths(lines: &[&str], size: f32, bold: bool) -> Vec<f32> {
    let mut svg = String::from("<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10' xml:space='preserve'>");
    for (i, l) in lines.iter().enumerate() {
        let _ = write!(
            svg,
            "<text id='t{i}' x='0' y='0' font-family=\"{FONTS}\" font-size='{size}' font-weight='{}' xml:space='preserve'>{}</text>",
            if bold { 700 } else { 400 },
            xml(&directed(l))
        );
    }
    svg.push_str("</svg>");
    let Ok(tree) = parse(&svg) else { return lines.iter().map(|l| l.chars().count() as f32 * size * 0.6).collect() };
    (0..lines.len()).map(|i| tree.node_by_id(&format!("t{i}")).map_or(0., |n| n.bounding_box().width())).collect()
}

const LINE: f32 = 1.4;

fn padding(size: f32, boxed: bool) -> (f32, f32) {
    if boxed { (size * 0.6, size * 0.35) } else { (0., 0.) }
}

fn lines_of(text: &str) -> Vec<&str> {
    text.lines().map(str::trim_end).collect()
}

/// The size of the box a text needs.
pub fn measure(text: &str, size: f32, boxed: bool) -> (f32, f32) {
    let lines = lines_of(text);
    let (px, py) = padding(size, boxed);
    let widest = widths(&lines, size, true).into_iter().fold(size * 0.5, f32::max);
    (widest + px * 2., lines.len().max(1) as f32 * size * LINE + py * 2.)
}

fn path_of(points: &[Pt]) -> String {
    let mut d = String::new();
    match points {
        [] => {}
        [p] => {
            let _ = write!(d, "M{} {}h0.01", p.x, p.y);
        }
        [first, rest @ ..] => {
            // (through the middles between the points: a hand's stroke without corners)
            let _ = write!(d, "M{} {}", first.x, first.y);
            for w in rest.windows(2) {
                let _ = write!(d, "Q{} {} {} {}", w[0].x, w[0].y, (w[0].x + w[1].x) / 2., (w[0].y + w[1].y) / 2.);
            }
            if let Some(last) = rest.last() {
                let _ = write!(d, "L{} {}", last.x, last.y);
            }
        }
    }
    d
}

/// The two ends of an arrow's head.
fn arrow_head(a: Pt, b: Pt, width: f32) -> (Pt, Pt) {
    let len = (b.x - a.x).hypot(b.y - a.y);
    let side = (width * 4.).max(10.).min(len * 0.6);
    let angle = (b.y - a.y).atan2(b.x - a.x);
    let end = |t: f32| Pt { x: b.x - side * (angle + t).cos(), y: b.y - side * (angle + t).sin() };
    (end(0.6), end(-0.6))
}

/// One object as SVG (not a hidden part and not a picture: those are pixels).
fn svg_of(doc: &Document, o: &Object, out: &mut String) {
    let (c, w) = (o.color.css(), o.width);
    let stroke = format!("fill='none' stroke='{c}' stroke-width='{w}' stroke-linecap='round' stroke-linejoin='round'");
    let _ = match &o.shape {
        Shape::Line { a, b } => write!(out, "<path d='M{} {}L{} {}' {stroke}/>", a.x, a.y, b.x, b.y),
        Shape::Arrow { a, b } => {
            let (p, q) = arrow_head(*a, *b, w);
            write!(out, "<path d='M{} {}L{} {}M{} {}L{} {}L{} {}' {stroke}/>", a.x, a.y, b.x, b.y, p.x, p.y, b.x, b.y, q.x, q.y)
        }
        Shape::Rect { at } => write!(out, "<rect x='{}' y='{}' width='{}' height='{}' rx='{}' {stroke}/>", at.x, at.y, at.w, at.h, (w * 1.5).min(at.w.min(at.h) / 2.)),
        Shape::Ellipse { at } => {
            let m = at.center();
            write!(out, "<ellipse cx='{}' cy='{}' rx='{}' ry='{}' {stroke}/>", m.x, m.y, at.w / 2., at.h / 2.)
        }
        Shape::Pen { points } => write!(out, "<path d='{}' {stroke}/>", path_of(points)),
        Shape::Highlighter { points } => {
            write!(out, "<path d='{}' fill='none' stroke='{c}' stroke-opacity='0.35' stroke-width='{}' stroke-linecap='round' stroke-linejoin='round'/>", path_of(points), w * HIGHLIGHT)
        }
        Shape::Marker { at, r } => {
            let n = doc.number(o.id).to_string();
            let size = r * if n.len() > 2 { 0.85 } else { 1.15 };
            write!(
                out,
                "<circle cx='{}' cy='{}' r='{r}' fill='{c}'/><text x='{}' y='{}' text-anchor='middle' font-family=\"{FONTS}\" font-weight='700' font-size='{size}' fill='{}'>{n}</text>",
                at.x,
                at.y,
                at.x,
                at.y + size * 0.36,
                o.color.ink().css()
            )
        }
        Shape::Text { at, text, size, boxed } => {
            let (px, py) = padding(*size, *boxed);
            if *boxed {
                let _ = write!(out, "<rect x='{}' y='{}' width='{}' height='{}' rx='{}' fill='#fffefa' stroke='{c}' stroke-width='{}'/>", at.x, at.y, at.w, at.h, size * 0.4, (size / 14.).max(1.));
            }
            let lines = lines_of(text);
            let wide = widths(&lines, *size, true);
            for (i, (l, lw)) in lines.iter().zip(wide).enumerate() {
                let x = if is_rtl(text) { at.right() - px - lw } else { at.x + px };
                let y = at.y + py + size * LINE * (i as f32 + 0.5) + size * 0.35;
                let _ = write!(
                    out,
                    "<text x='{x}' y='{y}' font-family=\"{FONTS}\" font-weight='700' font-size='{size}' fill='{}' xml:space='preserve'>{}</text>",
                    if *boxed { "#141a1f".into() } else { c.clone() },
                    xml(&directed(l))
                );
            }
            Ok(())
        }
        Shape::Hide { .. } | Shape::Image { .. } => Ok(()),
    };
}

fn to_pixmap(p: &Picture) -> Option<Pixmap> {
    let mut m = Pixmap::new(p.w, p.h)?;
    for (px, s) in m.pixels_mut().iter_mut().zip(p.rgba.chunks_exact(4)) {
        *px = resvg::tiny_skia::ColorU8::from_rgba(s[0], s[1], s[2], s[3]).premultiply();
    }
    Some(m)
}

fn to_picture(m: Pixmap) -> Picture {
    let (w, h) = (m.width(), m.height());
    let mut rgba = Vec::with_capacity(w as usize * h as usize * 4);
    for p in m.pixels() {
        let c = p.demultiply();
        rgba.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    Picture { w, h, rgba }
}

/// A picture made smaller, each pixel the mean of the ones it stands for.
pub fn shrunk(p: &Picture, w: u32, h: u32) -> Picture {
    let (w, h) = (w.max(1), h.max(1));
    let Some(src) = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(p.w, p.h, p.rgba.as_slice()) else { return p.clone() };
    let small = image::imageops::thumbnail(&src, w, h);
    Picture { w, h, rgba: small.into_raw() }
}

/// Replaces the pixels of a part. `x`, `y`, `w`, `h` are inside the picture.
fn hide(m: &mut Pixmap, (x, y, w, h): (u32, u32, u32, u32), cover: Cover, seed: u64) {
    let (mw, mh) = (m.width(), m.height());
    let px = m.pixels_mut();
    let at = |x: u32, y: u32| (y * mw + x) as usize;
    let mean = |px: &[PremultipliedColorU8], it: &mut dyn Iterator<Item = (u32, u32)>| -> Option<[u32; 3]> {
        let (mut s, mut n) = ([0u64; 3], 0u64);
        for (x, y) in it {
            let c = px[at(x, y)];
            // (see-through parts count as the white they are shown on)
            let white = 255 - u64::from(c.alpha());
            for (s, v) in s.iter_mut().zip([c.red(), c.green(), c.blue()]) {
                *s += u64::from(v) + white;
            }
            n += 1;
        }
        (n > 0).then(|| s.map(|s| (s / n) as u32))
    };
    let opaque = |c: [u32; 3]| {
        let c = c.map(|v| v.min(255) as u8);
        PremultipliedColorU8::from_rgba(c[0], c[1], c[2], 255).expect("an opaque colour")
    };
    match cover {
        Cover::Solid => {
            let (l, t, r, b) = (x.checked_sub(1), y.checked_sub(1), x + w, y + h);
            let mut ring = (x..x + w)
                .flat_map(|i| [t.map(|t| (i, t)), (b < mh).then_some((i, b))])
                .chain((y..y + h).flat_map(|j| [l.map(|l| (l, j)), (r < mw).then_some((r, j))]))
                .flatten();
            let around = mean(px, &mut ring).unwrap_or([214, 206, 192]);
            // a shade off what is around it: a cover that cannot be told from the page would look as if nothing had been there
            let light = around.iter().sum::<u32>() > 330;
            let shade = opaque(around.map(|v| if light { v * 84 / 100 } else { v + (255 - v) * 22 / 100 }));
            for j in y..y + h {
                px[at(x, j)..at(x, j) + w as usize].fill(shade);
            }
        }
        Cover::Mosaic => {
            let cell = (w.min(h) as f32 / 2.).max(6.);
            let (cols, rows) = (((w as f32 / cell).round() as u32).max(1), ((h as f32 / cell).round() as u32).max(1));
            let edge = |i: u32, n: u32, len: u32| (u64::from(i) * u64::from(len) / u64::from(n)) as u32;
            let mut colours = Vec::with_capacity((cols * rows) as usize);
            for r in 0..rows {
                for c in 0..cols {
                    let (x0, x1, y0, y1) = (x + edge(c, cols, w), x + edge(c + 1, cols, w), y + edge(r, rows, h), y + edge(r + 1, rows, h));
                    let mut inside = (y0..y1).flat_map(|j| (x0..x1).map(move |i| (i, j)));
                    colours.push(mean(px, &mut inside).unwrap_or([200; 3]).map(|v| v / 16 * 16 + 8));
                }
            }
            // (Fisher and Yates' shuffle on a small generator: only that the places are lost matters)
            let mut s = seed | 1;
            for i in (1..colours.len()).rev() {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                colours.swap(i, (s % (i as u64 + 1)) as usize);
            }
            for r in 0..rows {
                for c in 0..cols {
                    let (x0, x1, y0, y1) = (x + edge(c, cols, w), x + edge(c + 1, cols, w), y + edge(r, rows, h), y + edge(r + 1, rows, h));
                    let colour = opaque(colours[(r * cols + c) as usize]);
                    for j in y0..y1 {
                        px[at(x0, j)..at(x0, j) + (x1 - x0) as usize].fill(colour);
                    }
                }
            }
        }
    }
}

/// Pictures larger than this are refused: a broken file must not take the machine's memory.
pub const MAX_PIXELS: u64 = 120_000_000;

/// Draws documents, keeping the last one's picture at the last size (a drag draws the same picture many times).
#[derive(Default)]
pub struct Renderer {
    base: Option<(Arc<Picture>, (u32, u32), Pixmap)>,
}

impl Renderer {
    /// The kept part of `doc` at `scale` (1: every pixel; never larger). `whole`: with the cut-off part too, for the crop tool.
    pub fn draw(&mut self, doc: &Document, scale: f32, whole: bool) -> anyhow::Result<Picture> {
        let scale = if scale.is_finite() { scale.clamp(0.02, 1.) } else { 1. };
        let size = (((doc.base.w as f32 * scale).round() as u32).max(1), ((doc.base.h as f32 * scale).round() as u32).max(1));
        anyhow::ensure!(u64::from(size.0) * u64::from(size.1) <= MAX_PIXELS, "the picture is too large");
        if !self.base.as_ref().is_some_and(|(p, s, _)| Arc::ptr_eq(p, &doc.base) && *s == size) {
            let map = if size == (doc.base.w, doc.base.h) { to_pixmap(&doc.base) } else { to_pixmap(&shrunk(&doc.base, size.0, size.1)) };
            self.base = Some((doc.base.clone(), size, map.ok_or_else(|| anyhow::anyhow!("an empty picture"))?));
        }
        let mut m = self.base.as_ref().map(|b| b.2.clone()).expect("just made");
        let mut svg = String::new();
        for o in &doc.objects {
            match &o.shape {
                Shape::Hide { at, cover, seed } => {
                    // (everything below it first: a text drawn under a cover is covered too)
                    flush(&mut svg, &mut m, scale)?;
                    let scaled = Area::new(at.x * scale, at.y * scale, at.w * scale, at.h * scale);
                    if let Some(p) = scaled.pixels(m.width(), m.height()) {
                        hide(&mut m, p, *cover, *seed);
                    }
                }
                Shape::Image { at, picture } => {
                    flush(&mut svg, &mut m, scale)?;
                    let Some(p) = doc.pictures.get(*picture) else { continue };
                    let (w, h) = (at.w * scale, at.h * scale);
                    // (much smaller than it is: shrunk first, or its lines would break up)
                    let small = (w * 2. < p.w as f32).then(|| shrunk(p, w.ceil() as u32, h.ceil() as u32));
                    let p = small.as_ref().unwrap_or(p);
                    if let Some(src) = to_pixmap(p) {
                        let t = Transform::from_row(w / p.w as f32, 0., 0., h / p.h as f32, at.x * scale, at.y * scale);
                        m.draw_pixmap(0, 0, src.as_ref(), &PixmapPaint { quality: FilterQuality::Bilinear, ..Default::default() }, t, None);
                    }
                }
                _ => svg_of(doc, o, &mut svg),
            }
        }
        flush(&mut svg, &mut m, scale)?;
        let v = doc.view();
        if !whole && v != doc.base.area() {
            let r = Area::new(v.x * scale, v.y * scale, v.w * scale, v.h * scale);
            let (x, y) = ((r.x.round() as u32).min(m.width() - 1), (r.y.round() as u32).min(m.height() - 1));
            let (w, h) = ((r.w.round() as u32).clamp(1, m.width() - x), (r.h.round() as u32).clamp(1, m.height() - y));
            let mut cut = Pixmap::new(w, h).ok_or_else(|| anyhow::anyhow!("an empty crop"))?;
            for j in 0..h {
                let from = ((y + j) * m.width() + x) as usize;
                let to = (j * w) as usize;
                cut.pixels_mut()[to..to + w as usize].copy_from_slice(&m.pixels()[from..from + w as usize]);
            }
            m = cut;
        }
        Ok(to_picture(m))
    }
}

fn flush(svg: &mut String, m: &mut Pixmap, scale: f32) -> anyhow::Result<()> {
    if svg.is_empty() {
        return Ok(());
    }
    let (w, h) = (m.width() as f32 / scale, m.height() as f32 / scale);
    let tree = parse(&format!("<svg xmlns='http://www.w3.org/2000/svg' width='{w}' height='{h}'>{svg}</svg>"))?;
    resvg::render(&tree, Transform::from_scale(scale, scale), &mut m.as_mut());
    svg.clear();
    Ok(())
}

/// The finished picture, every pixel of it.
pub fn draw(doc: &Document) -> anyhow::Result<Picture> {
    Renderer::default().draw(doc, 1., false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{COLORS, Color, Editor, pt};

    /// A white page with black stripes from x 40 to 80, y 40 to 60: "the secret".
    fn page() -> Picture {
        let mut p = Picture::new(200, 100, vec![255; 200 * 100 * 4]).unwrap();
        for y in 40..60 {
            for x in (40..80).filter(|x| x % 4 < 2) {
                let i = (y * 200 + x) * 4;
                p.rgba[i..i + 3].fill(0);
            }
        }
        p
    }

    fn pixel(p: &Picture, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * p.w + x) * 4) as usize;
        p.rgba[i..i + 4].try_into().unwrap()
    }

    fn with(shapes: Vec<Shape>) -> Picture {
        let mut e = Editor::new(Document::new(page()));
        for s in shapes {
            e.add(COLORS[0], 4., s);
        }
        draw(e.doc()).unwrap()
    }

    #[test]
    fn a_picture_with_nothing_on_it_comes_out_as_it_was() {
        assert_eq!(draw(&Document::new(page())).unwrap(), page());
        // a see-through one too (what premultiplying can keep of it)
        let clear = Picture::new(2, 1, vec![10, 20, 30, 0, 200, 100, 50, 255]).unwrap();
        assert_eq!(pixel(&draw(&Document::new(clear)).unwrap(), 1, 0), [200, 100, 50, 255]);
    }

    #[test]
    fn shapes_are_drawn_where_they_are_and_in_their_colour() {
        let red = [0xA3, 0x2A, 0x22, 255];
        let p = with(vec![Shape::Line { a: pt(10., 10.), b: pt(190., 10.) }, Shape::Rect { at: Area::new(100., 20., 60., 40.) }]);
        assert_eq!(pixel(&p, 100, 10), red);
        assert_eq!(pixel(&p, 100, 40), red, "the frame's side");
        assert_eq!(pixel(&p, 130, 40), [255; 4], "its middle is the picture");
        let p = with(vec![Shape::Highlighter { points: vec![pt(100., 80.), pt(150., 80.)] }]);
        let h = pixel(&p, 120, 80);
        assert!(h[0] > 200 && h[1] > 150 && h[1] < 255, "the page shows through: {h:?}");
        let p = with(vec![Shape::Arrow { a: pt(20., 80.), b: pt(180., 80.) }]);
        assert_eq!(pixel(&p, 100, 80), red);
        assert_ne!(pixel(&p, 172, 86), [255; 4], "the head");
    }

    #[test]
    fn a_flat_cover_says_nothing_of_what_was_under_it() {
        let hide = |cover| Shape::Hide { at: Area::new(36.4, 36.4, 48., 27.), cover, seed: 77 };
        let covered = with(vec![hide(Cover::Solid)]);
        // the same page without the secret gives the same picture to the last bit
        let mut blank = page();
        blank.rgba.fill(255);
        let mut e = Editor::new(Document::new(blank));
        e.add(COLORS[0], 4., hide(Cover::Solid));
        assert_eq!(covered, draw(e.doc()).unwrap());
        assert_ne!(pixel(&covered, 50, 50), [255; 4], "and it is seen that something is covered");
    }

    #[test]
    fn a_mosaic_has_no_line_of_the_secret_left() {
        let p = with(vec![Shape::Hide { at: Area::new(36., 36., 48., 28.), cover: Cover::Mosaic, seed: 9 }]);
        for y in 36..64u32 {
            let mut turns = 0;
            for x in 37..84u32 {
                turns += u32::from(pixel(&p, x, y) != pixel(&p, x - 1, y));
            }
            assert!(turns <= 4, "row {y} has {turns} edges");
        }
        assert_eq!(pixel(&p, 35, 50), [255; 4]);
    }

    #[test]
    fn a_cover_takes_what_was_drawn_under_it_and_not_what_is_over_it() {
        let hide = Shape::Hide { at: Area::new(90., 10., 60., 30.), cover: Cover::Solid, seed: 1 };
        let line = Shape::Line { a: pt(90., 25.), b: pt(150., 25.) };
        let under = with(vec![line.clone(), hide.clone()]);
        assert_eq!(pixel(&under, 120, 25), pixel(&under, 120, 15));
        let over = with(vec![hide, line]);
        assert_eq!(pixel(&over, 120, 25), [0xA3, 0x2A, 0x22, 255]);
    }

    #[test]
    fn the_crop_is_cut_to_the_pixel_and_the_crop_tool_sees_the_rest() {
        let mut e = Editor::new(Document::new(page()));
        assert!(e.crop_to(Area::new(40., 40., 41., 20.)));
        let p = draw(e.doc()).unwrap();
        assert_eq!((p.w, p.h), (41, 20));
        assert_eq!(pixel(&p, 0, 0), [0, 0, 0, 255]);
        assert_eq!(pixel(&p, 37, 0), [0, 0, 0, 255]);
        assert_eq!(pixel(&p, 2, 0), [255; 4]);
        assert_eq!(Renderer::default().draw(e.doc(), 1., true).unwrap().w, 200);
        assert_eq!(Renderer::default().draw(e.doc(), 0.5, false).unwrap().w, 21);
    }

    #[test]
    fn an_arabic_line_and_a_mixed_one_are_measured_and_drawn_inside_their_box() {
        for text in ["اضغط هنا بعد المراجعة", "اضغط Save بعد المراجعة", "Click here", "سطر\nوسطر تاني أطول"] {
            let (w, h) = measure(text, 20., true);
            assert!(w > 40. && w < 400., "{text}: {w}");
            let mut e = Editor::new(Document::new(Picture::new(500, 200, vec![0; 500 * 200 * 4].iter().map(|_: &u8| 255).collect()).unwrap()));
            e.add(Color(0x1D5FA8), 4., Shape::Text { at: Area::new(50., 50., w, h), text: text.into(), size: 20., boxed: false });
            let p = draw(e.doc()).unwrap();
            let mut ink = 0;
            for y in 0..p.h {
                for x in 0..p.w {
                    if pixel(&p, x, y) != [255; 4] {
                        ink += 1;
                        assert!(x as f32 >= 48. && x as f32 <= 52. + w && y as f32 >= 48. && y as f32 <= 52. + h, "{text}: ink at {x},{y} outside {w}x{h}");
                    }
                }
            }
            assert!(ink > 200, "{text}: {ink}");
        }
    }

    #[test]
    fn letters_are_joined_and_run_to_the_left() {
        // joined letters are narrower than the same letters apart, and the first word of a mixed line stands at the right
        let w = widths(&["بببب", "ب ب ب ب"], 20., false);
        assert!(w[0] < w[1]);
        let ends = |text: &str| {
            let svg = format!("<svg xmlns='http://www.w3.org/2000/svg' width='400' height='50'><text id='t' x='0' y='30' font-family=\"{FONTS}\" font-size='20'>{}</text></svg>", directed(text));
            let tree = parse(&svg).unwrap();
            let usvg::Node::Text(t) = tree.node_by_id("t").unwrap() else { panic!() };
            let glyphs: Vec<(String, f32)> = t.layouted().iter().flat_map(|s| s.positioned_glyphs.iter()).map(|g| (g.text.clone(), g.transform().tx)).collect();
            glyphs
        };
        let g = ends("اضغط Save الان");
        let x = |s: &str| g.iter().find(|(t, _)| t.contains(s)).unwrap().1;
        assert!(x("ض") > x("S"), "the first word is to the right of the Latin one: {g:?}");
        assert!(x("S") < x("v"), "the Latin word itself reads left to right");
        assert!(x("ن") < x("S"));
    }

    #[test]
    fn a_text_with_markup_is_text() {
        let (w, h) = measure("<b>&'\"</b>", 16., false);
        let p = with(vec![Shape::Text { at: Area::new(5., 5., w, h), text: "<b>&'\"</b>".into(), size: 16., boxed: false }]);
        assert_eq!(p.w, 200);
    }

    #[test]
    fn an_inserted_picture_is_drawn_in_its_place() {
        let mut e = Editor::new(Document::new(page()));
        e.add_picture(Picture::new(600, 300, [0, 0, 255, 255].repeat(600 * 300)).unwrap());
        let p = draw(e.doc()).unwrap();
        assert_eq!(pixel(&p, 100, 50), [0, 0, 255, 255]);
        assert_eq!(pixel(&p, 10, 50), [255; 4]);
    }
}
