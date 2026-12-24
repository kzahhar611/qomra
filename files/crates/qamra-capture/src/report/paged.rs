//! The guide laid out on A4 pages for the PDF.

use std::collections::HashMap;
use std::fmt::Write as _;

use super::Guide;
use crate::doc::Area;
use crate::pdf::Pdf;
use crate::render::{FONTS, directed, widths};
use crate::{file, is_rtl, xml};

const W: f32 = 595.28;
const H: f32 = 841.89;
const SIDE: f32 = 50.;
const TOP: f32 = 50.;
const BOTTOM: f32 = 60.;
/// The number's circle and the room after it.
const NUMBER: f32 = 34.;

struct Style {
    size: f32,
    bold: bool,
    color: &'static str,
    line: f32,
}

const TITLE: Style = Style { size: 23., bold: true, color: "#141a1f", line: 1.35 };
const INTRO: Style = Style { size: 11.5, bold: false, color: "#4b555c", line: 1.6 };
const HEAD: Style = Style { size: 14., bold: true, color: "#141a1f", line: 1.45 };
const DETAIL: Style = Style { size: 11., bold: false, color: "#4b555c", line: 1.6 };

/// `text` in lines no wider than `room`. A word alone wider than that is broken where it stops fitting.
fn wrap(text: &str, style: &Style, room: f32) -> Vec<(String, f32)> {
    let mut out = Vec::new();
    let space = {
        let w = widths(&["ن ن", "نن"], style.size, style.bold);
        (w[0] - w[1]).clamp(style.size * 0.15, style.size * 0.6)
    };
    for paragraph in text.lines() {
        let mut words: Vec<String> = paragraph.split_whitespace().map(str::to_string).collect();
        if words.is_empty() {
            continue;
        }
        let unique: Vec<&str> = words.iter().map(String::as_str).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        let known: HashMap<String, f32> = unique.iter().map(|w| w.to_string()).zip(widths(&unique, style.size, style.bold)).collect();
        // (long words cut into pieces that fit, by their mean letter)
        words = words
            .into_iter()
            .flat_map(|w| {
                let wide = known[&w];
                if wide <= room {
                    return vec![w];
                }
                let chars: Vec<char> = w.chars().collect();
                let each = ((chars.len() as f32 * room / wide * 0.85) as usize).max(1);
                chars.chunks(each).map(|c| c.iter().collect()).collect()
            })
            .collect();
        let refs: Vec<&str> = words.iter().map(String::as_str).collect();
        let wide: Vec<f32> = refs.iter().map(|w| known.get(*w).copied()).collect::<Option<Vec<_>>>().unwrap_or_else(|| widths(&refs, style.size, style.bold));
        let (mut line, mut at) = (String::new(), 0.);
        for (w, ww) in words.iter().zip(wide) {
            if !line.is_empty() && at + space + ww > room {
                out.push((std::mem::take(&mut line), at));
                at = 0.;
            }
            if !line.is_empty() {
                line.push(' ');
                at += space;
            }
            line.push_str(w);
            at += ww;
        }
        out.push((line, at));
    }
    // (the lines as they are really set: the sum of the words is a hair off)
    let lines: Vec<&str> = out.iter().map(|(l, _)| l.as_str()).collect();
    if lines.is_empty() {
        return out;
    }
    let real = widths(&lines, style.size, style.bold);
    out.iter().zip(real).map(|((l, _), w)| (l.clone(), w)).collect()
}

struct Pages<'a> {
    pdf: Pdf,
    g: &'a Guide,
    y: f32,
    count: usize,
    marks: String,
}

impl Pages<'_> {
    fn flush(&mut self) -> anyhow::Result<()> {
        self.pdf.svg(&self.marks)?;
        self.marks.clear();
        Ok(())
    }

    fn new_page(&mut self) -> anyhow::Result<()> {
        self.flush()?;
        self.pdf.page(W, H)?;
        self.count += 1;
        self.y = TOP;
        let _ = write!(self.marks, "<text x='{}' y='{}' text-anchor='middle' font-family=\"{FONTS}\" font-size='9' fill='#4b555c'>{}</text>", W / 2., H - 30., self.count);
        Ok(())
    }

    fn need(&mut self, h: f32) -> anyhow::Result<()> {
        if self.y + h > H - BOTTOM && self.y > TOP {
            self.new_page()?;
        }
        Ok(())
    }

    /// Lines at the side their text reads from, inside the column that begins `inset` from the guide's own side.
    fn text(&mut self, text: &str, lines: &[(String, f32)], style: &Style, inset: f32) -> anyhow::Result<()> {
        let rtl = is_rtl(text);
        let (left, right) = if self.g.arabic { (SIDE, W - SIDE - inset) } else { (SIDE + inset, W - SIDE) };
        for (l, w) in lines {
            let h = style.size * style.line;
            self.need(h)?;
            let x = if rtl { right - w } else { left };
            let _ = write!(
                self.marks,
                "<text x='{x}' y='{}' font-family=\"{FONTS}\" font-size='{}' font-weight='{}' fill='{}' xml:space='preserve'>{}</text>",
                self.y + h * 0.5 + style.size * 0.35,
                style.size,
                if style.bold { 700 } else { 400 },
                style.color,
                xml(&directed(l))
            );
            self.y += h;
        }
        Ok(())
    }
}

pub fn write(g: &Guide) -> anyhow::Result<Vec<u8>> {
    let room = W - SIDE * 2.;
    let mut p = Pages { pdf: Pdf::default(), g, y: 0., count: 0, marks: String::new() };
    p.new_page()?;
    p.text(&g.title, &wrap(&g.title, &TITLE, room), &TITLE, 0.)?;
    p.y += 4.;
    if !g.intro.trim().is_empty() {
        p.text(&g.intro, &wrap(&g.intro, &INTRO, room), &INTRO, 0.)?;
    }
    p.y += 18.;
    for (i, s) in g.steps.iter().enumerate() {
        let head = wrap(&s.title, &HEAD, room - NUMBER);
        let detail = wrap(&s.detail, &DETAIL, room - NUMBER);
        let fits = s.picture.as_ref().map(|x| {
            // (never larger than it was on the screen at 96 dots to the inch, nor than half a page)
            let k = (room / x.w as f32).min(H * 0.46 / x.h as f32).min(0.75);
            (x.w as f32 * k, x.h as f32 * k)
        });
        let words = head.len().min(3) as f32 * HEAD.size * HEAD.line + detail.len().min(4) as f32 * DETAIL.size * DETAIL.line;
        // a step begins where it and its picture fit
        p.need(words + fits.map_or(0., |f| f.1 + 14.))?;
        let cx = if g.arabic { W - SIDE - 12. } else { SIDE + 12. };
        let label = (i + 1).to_string();
        let size = if label.len() > 2 { 9. } else { 12. };
        let mid = p.y + HEAD.size * HEAD.line / 2.;
        let _ = write!(p.marks, "<circle cx='{cx}' cy='{mid}' r='12' fill='#8a4b08'/><text x='{cx}' y='{}' text-anchor='middle' font-family=\"{FONTS}\" font-weight='700' font-size='{size}' fill='#fffefa'>{label}</text>", mid + size * 0.35);
        p.text(&s.title, &head, &HEAD, NUMBER)?;
        p.text(&s.detail, &detail, &DETAIL, NUMBER)?;
        if let (Some((w, h)), Some(x)) = (fits, &s.picture) {
            p.y += 8.;
            p.need(h)?;
            let left = if g.arabic { W - SIDE - w } else { SIDE };
            p.pdf.picture(&file::read_picture(&x.png)?, Area::new(left, p.y, w, h))?;
            let _ = write!(p.marks, "<rect x='{left}' y='{}' width='{w}' height='{h}' fill='none' stroke='#d9d2c3' stroke-width='0.75'/>", p.y);
            p.y += h;
        }
        p.y += 24.;
    }
    p.flush()?;
    p.pdf.finish(&g.title, g.arabic)
}
