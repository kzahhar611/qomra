//! One guide in four forms with the same content: a web page in one file, Word, PDF, and Markdown with its pictures beside it.

mod docx;
mod html;
mod markdown;
mod paged;

use std::path::{Path, PathBuf};

use crate::file;

/// A guide ready to be written: the pictures are finished (marks drawn, hidden parts destroyed) and nothing else of the recording is
/// in it.
#[derive(Clone, Debug, Default)]
pub struct Guide {
    pub title: String,
    pub intro: String,
    /// The language the report is laid out for; each text still takes its own direction.
    pub arabic: bool,
    pub steps: Vec<GuideStep>,
}

#[derive(Clone, Debug, Default)]
pub struct GuideStep {
    pub title: String,
    pub detail: String,
    pub picture: Option<StepPicture>,
}

#[derive(Clone, Debug)]
pub struct StepPicture {
    pub png: Vec<u8>,
    pub w: u32,
    pub h: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Pdf,
    Word,
    Web,
    Markdown,
}

impl Format {
    pub const ALL: [Format; 4] = [Format::Pdf, Format::Word, Format::Web, Format::Markdown];
}

pub fn html(g: &Guide) -> String {
    html::write(g)
}

pub fn docx(g: &Guide) -> anyhow::Result<Vec<u8>> {
    docx::write(g)
}

pub fn pdf(g: &Guide) -> anyhow::Result<Vec<u8>> {
    paged::write(g)
}

pub fn markdown(g: &Guide, pictures: &str) -> String {
    markdown::write(g, pictures)
}

/// Writes the guide into `dir` under its title (never over a file that is there) and gives the file to open. Markdown goes into a
/// folder of its own, with its pictures.
pub fn export(g: &Guide, format: Format, dir: &Path, name: &str) -> anyhow::Result<PathBuf> {
    let name = file::safe_name(name, if g.arabic { "دليل" } else { "Guide" });
    Ok(match format {
        Format::Pdf => file::write_new(dir, &name, "pdf", &pdf(g)?)?,
        Format::Word => file::write_new(dir, &name, "docx", &docx(g)?)?,
        Format::Web => file::write_new(dir, &name, "html", html(g).as_bytes())?,
        Format::Markdown => {
            std::fs::create_dir_all(dir)?;
            let folder = (1..1000)
                .map(|n| dir.join(if n == 1 { name.clone() } else { format!("{name} ({n})") }))
                .find_map(|p| match std::fs::create_dir(&p) {
                    Ok(()) => Some(Ok(p)),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => None,
                    Err(e) => Some(Err(e)),
                })
                .unwrap_or_else(|| Err(std::io::ErrorKind::AlreadyExists.into()))?;
            for (i, s) in g.steps.iter().enumerate() {
                if let Some(p) = &s.picture {
                    let _ = file::write_new(&folder.join("images"), &markdown::picture_name(i), "png", &p.png)?;
                }
            }
            file::write_new(&folder, &name, "md", markdown(g, "images").as_bytes())?
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{Area, COLORS, Color, Cover, Document, Editor, Picture, Shape, pt};
    use crate::file::tests::Scratch;
    use crate::render::{draw, measure};

    /// A made-up order form, drawn here, marked as the recorder marks a click.
    fn step(arabic: bool, title: &str, detail: &str, on: Area) -> GuideStep {
        let (w, h) = (960u32, 540u32);
        let mut e = Editor::new(Document::new(Picture::new(w, h, [0xF6, 0xF3, 0xEC, 255].repeat((w * h) as usize)).unwrap()));
        let text = |e: &mut Editor, t: &str, y: f32, size: f32, boxed| {
            let (tw, th) = measure(t, size, boxed);
            let x = if arabic { 880. - tw } else { 80. };
            e.add(Color(0x141A1F), 2., Shape::Text { at: Area::new(x, y, tw, th), text: t.into(), size, boxed });
        };
        let words = if arabic { ["طلب جديد", "العميل", "شركة المثال", "حفظ"] } else { ["New order", "Customer", "Example Co.", "Save"] };
        text(&mut e, words[0], 40., 34., false);
        text(&mut e, words[1], 130., 20., false);
        text(&mut e, words[2], 170., 22., true);
        text(&mut e, words[3], 300., 24., true);
        e.add(Color(0x141A1F), 2., Shape::Hide { at: Area::new(80., 420., 260., 40.), cover: Cover::Mosaic, seed: 3 });
        e.add(COLORS[0], 5., Shape::Rect { at: on });
        e.add(COLORS[0], 5., Shape::Marker { at: pt(on.x, on.y), r: 18. });
        let p = draw(e.doc()).unwrap();
        GuideStep { title: title.into(), detail: detail.into(), picture: Some(StepPicture { png: file::png(&p).unwrap(), w: p.w, h: p.h }) }
    }

    pub fn sample(arabic: bool) -> Guide {
        if arabic {
            Guide {
                title: "إزاي تعمل طلب جديد".into(),
                intro: "للموظفين الجداد. الدليل ده بيشرح خطوات عمل طلب في برنامج Orders من أول فتح الشاشة لحد الحفظ.".into(),
                arabic,
                steps: vec![
                    step(true, "افتح «طلب جديد»", "من الشاشة الرئيسية", Area::new(730., 30., 170., 70.)),
                    step(true, "اختار العميل", "في نافذة «طلب جديد» وراجع إن الاسم مطابق للفاتورة، واتأكد من رقم الـ PO قبل ما تكمّل للخطوة اللي بعدها", Area::new(700., 160., 200., 70.)),
                    GuideStep { title: "راجع البيانات مع العميل".into(), detail: "خطوة مكتوبة من غير صورة".into(), picture: None },
                    step(true, "اضغط «حفظ»", "في نافذة «طلب جديد»", Area::new(790., 290., 110., 70.)),
                ],
            }
        } else {
            Guide {
                title: "How to create a new order".into(),
                intro: "For new staff.".into(),
                arabic,
                steps: vec![
                    step(false, "Open \"New order\"", "From the main screen", Area::new(60., 30., 220., 70.)),
                    step(false, "Choose the customer", "In the \"New order\" window", Area::new(60., 160., 200., 70.)),
                    step(false, "Click \"Save\"", "In the \"New order\" window", Area::new(60., 290., 130., 70.)),
                ],
            }
        }
    }

    /// The sample report, to be looked at: `QAMRA_SAMPLE_DIR=<folder>` keeps it, else it goes with the test.
    #[test]
    fn the_same_guide_comes_out_in_every_form() {
        let scratch = Scratch::new("report");
        let keep = std::env::var_os("QAMRA_SAMPLE_DIR").map(PathBuf::from);
        let dir = keep.as_deref().unwrap_or(&scratch.0);
        for arabic in [true, false] {
            let g = sample(arabic);
            for f in Format::ALL {
                let path = export(&g, f, dir, &g.title).unwrap();
                let bytes = std::fs::read(&path).unwrap();
                match f {
                    Format::Pdf => {
                        crate::pdf::tests::check(&bytes);
                        let s = String::from_utf8_lossy(&bytes);
                        assert_eq!(s.matches("/Subtype /Image").count(), 3);
                    }
                    Format::Word => {
                        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
                        assert!((0..z.len()).filter(|i| z.by_index(*i).unwrap().name().unwrap().starts_with("word/media/")).count() == 3);
                    }
                    Format::Web => assert_eq!(String::from_utf8(bytes).unwrap().matches("data:image/png;base64,").count(), 3),
                    Format::Markdown => {
                        let text = String::from_utf8(bytes).unwrap();
                        assert_eq!(text.matches("](images/").count(), 3);
                        assert_eq!(std::fs::read_dir(path.parent().unwrap().join("images")).unwrap().count(), 3);
                        assert_ne!(path.parent().unwrap(), dir, "a folder of its own");
                    }
                }
            }
        }
        // the same name again is a second file, not the first one written over
        let again = export(&sample(false), Format::Web, dir, "How to create a new order").unwrap();
        assert!(again.to_string_lossy().ends_with("(2).html"));
    }

    #[test]
    fn a_hostile_title_stays_text_everywhere() {
        let bad = "<script>alert(1)</script> [x](javascript:1) & \u{0}";
        let g = Guide { title: bad.into(), intro: bad.into(), arabic: false, steps: vec![GuideStep { title: bad.into(), detail: bad.into(), picture: None }] };
        assert!(!html(&g).contains("<script"));
        let md = markdown(&g, "images");
        assert!(!md.contains("<script") && !md.contains("[x](") , "{md}");
        assert!(docx(&g).is_ok() && pdf(&g).is_ok());
    }

    #[test]
    fn a_guide_without_steps_is_still_a_file() {
        let g = Guide { title: "x".into(), ..Default::default() };
        assert!(html(&g).contains("<h1") && docx(&g).is_ok() && pdf(&g).is_ok());
    }

    #[test]
    fn a_long_guide_runs_over_pages_and_a_long_word_is_broken() {
        let mut g = sample(true);
        g.steps[0].detail = "ا".repeat(2000);
        g.steps[1].detail = "كلمة ".repeat(900);
        let bytes = pdf(&g).unwrap();
        let pages = String::from_utf8_lossy(&bytes).matches("/Type /Page ").count();
        assert!((4..20).contains(&pages), "{pages}");
    }
}
