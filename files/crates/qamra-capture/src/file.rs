//! What a document is saved as: PNG, JPEG, a one-page PDF, and the editable project (`.qshot`), a ZIP of the untouched picture, the
//! inserted ones and a list of the objects. The project HOLDS WHAT IS HIDDEN, uncovered: the page says so before it is written.

use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, bail, ensure};
use image::{ExtendedColorType, ImageEncoder};
use serde::{Deserialize, Serialize};

use crate::doc::{Area, Document, Object, Picture, Shape};
use crate::render::MAX_PIXELS;

pub const PROJECT_EXT: &str = "qshot";

pub fn png(p: &Picture) -> anyhow::Result<Vec<u8>> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let mut out = Vec::new();
    PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Adaptive).write_image(&p.rgba, p.w, p.h, ExtendedColorType::Rgba8)?;
    Ok(out)
}

/// The colours on white, without the see-through part (JPEG has none).
pub fn on_white(p: &Picture) -> Vec<u8> {
    let mut rgb = Vec::with_capacity(p.rgba.len() / 4 * 3);
    for c in p.rgba.chunks_exact(4) {
        let a = u32::from(c[3]);
        rgb.extend(c[..3].iter().map(|v| ((u32::from(*v) * a + 255 * (255 - a) + 127) / 255) as u8));
    }
    rgb
}

pub fn jpeg(p: &Picture, quality: u8) -> anyhow::Result<Vec<u8>> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100)).write_image(&on_white(p), p.w, p.h, ExtendedColorType::Rgb8)?;
    Ok(out)
}

/// Reads a picture file's bytes (PNG, JPEG, WebP, BMP, GIF).
pub fn read_picture(bytes: &[u8]) -> anyhow::Result<Picture> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(30_000);
    limits.max_image_height = Some(30_000);
    limits.max_alloc = Some(MAX_PIXELS * 4);
    reader.limits(limits);
    let img = reader.decode().context("the picture could not be read")?.into_rgba8();
    let (w, h) = img.dimensions();
    Picture::new(w, h, img.into_raw()).context("an empty picture")
}

#[derive(Serialize, Deserialize)]
struct Project {
    version: u32,
    objects: Vec<Object>,
    crop: Option<Area>,
    pictures: usize,
}

const VERSION: u32 = 1;

pub fn project(doc: &Document) -> anyhow::Result<Vec<u8>> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let packed = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    z.start_file("document.json", packed)?;
    z.write_all(&serde_json::to_vec_pretty(&Project { version: VERSION, objects: doc.objects.clone(), crop: doc.crop, pictures: doc.pictures.len() })?)?;
    z.start_file("picture.png", stored)?;
    z.write_all(&png(&doc.base)?)?;
    for (i, p) in doc.pictures.iter().enumerate() {
        z.start_file(format!("inserted-{i}.png"), stored)?;
        z.write_all(&png(p)?)?;
    }
    Ok(z.finish()?.into_inner())
}

pub fn read_project(bytes: &[u8]) -> anyhow::Result<Document> {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes)).context("this is not an editable capture")?;
    let mut entry = |name: &str, max: u64| -> anyhow::Result<Vec<u8>> {
        let mut out = Vec::new();
        z.by_name(name).with_context(|| format!("{name} is missing"))?.take(max + 1).read_to_end(&mut out)?;
        ensure!(out.len() as u64 <= max, "{name} is too large");
        Ok(out)
    };
    let p: Project = serde_json::from_slice(&entry("document.json", 32 << 20)?).context("the list of objects could not be read")?;
    if p.version > VERSION {
        bail!("this capture was made with a newer version");
    }
    ensure!(p.pictures <= 200 && p.objects.len() <= 20_000, "too many objects");
    let base = read_picture(&entry("picture.png", 512 << 20)?)?;
    let pictures = (0..p.pictures).map(|i| read_picture(&entry(&format!("inserted-{i}.png"), 512 << 20)?).map(Arc::new)).collect::<anyhow::Result<Vec<_>>>()?;
    let sane = |o: &Object| {
        let b = o.bounds();
        o.width.is_finite()
            && [b.x, b.y, b.w, b.h].iter().all(|v| v.is_finite() && v.abs() < 1e6)
            && !matches!(&o.shape, Shape::Image { picture, .. } if *picture >= pictures.len())
            && !matches!(&o.shape, Shape::Text { size, .. } if !(1. ..=2000.).contains(size))
    };
    ensure!(p.objects.iter().all(sane), "an object of the capture is broken");
    Ok(Document { base: Arc::new(base), pictures, objects: p.objects, crop: p.crop })
}

/// `name` as a file name Windows takes, without its ending.
pub fn safe_name(name: &str, fallback: &str) -> String {
    let clean: String = name.chars().map(|c| if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}') { ' ' } else { c }).collect();
    let clean: String = clean.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(100).collect();
    let clean = clean.trim_matches([' ', '.']).to_string();
    let stem = clean.split('.').next().unwrap_or_default().to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit());
    if clean.is_empty() || device { fallback.to_string() } else { clean }
}

/// Writes a new file and never over one that is there: `name.ext`, `name (2).ext`, ...
pub fn write_new(dir: &Path, name: &str, ext: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    for n in 1..1000 {
        let path = dir.join(if n == 1 { format!("{name}.{ext}") } else { format!("{name} ({n}).{ext}") });
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                if let Err(e) = f.write_all(bytes).and_then(|()| f.sync_all()) {
                    drop(f);
                    let _ = std::fs::remove_file(&path);
                    return Err(e);
                }
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::doc::{COLORS, Cover, Editor, pt};

    pub struct Scratch(pub PathBuf);
    impl Scratch {
        pub fn new(tag: &str) -> Scratch {
            let p = std::env::temp_dir().join(format!("qamra-capture-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Scratch(p)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn doc() -> Document {
        let mut e = Editor::new(Document::new(Picture::new(60, 40, [9, 99, 199, 255].repeat(2400)).unwrap()));
        e.add(COLORS[1], 3., Shape::Arrow { a: pt(1., 2.), b: pt(30., 20.) });
        e.add(COLORS[1], 3., Shape::Text { at: Area::new(1., 1., 20., 10.), text: "اضغط".into(), size: 9., boxed: true });
        e.add(COLORS[1], 3., Shape::Hide { at: Area::new(10., 10., 20., 10.), cover: Cover::Mosaic, seed: 5 });
        e.add_picture(Picture::new(2, 2, vec![7; 16]).unwrap());
        e.crop_to(Area::new(5., 5., 40., 30.));
        e.doc().clone()
    }

    #[test]
    fn a_project_comes_back_with_every_object() {
        let d = doc();
        assert_eq!(read_project(&project(&d).unwrap()).unwrap(), d);
    }

    #[test]
    fn a_broken_project_is_refused_and_does_not_panic() {
        assert!(read_project(b"PK nothing").is_err());
        let good = project(&doc()).unwrap();
        for cut in [10, good.len() / 2, good.len() - 5] {
            assert!(read_project(&good[..cut]).is_err());
        }
        let mut bad = doc();
        bad.pictures.clear();
        assert!(read_project(&project(&bad).unwrap()).is_err(), "an object of a picture that is not there");
    }

    #[test]
    fn png_and_jpeg_read_back() {
        let p = Picture::new(3, 2, vec![200, 10, 10, 255, 0, 0, 0, 0, 9, 9, 9, 255, 1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255]).unwrap();
        assert_eq!(read_picture(&png(&p).unwrap()).unwrap(), p);
        let j = read_picture(&jpeg(&Picture::new(8, 8, vec![0; 256]).unwrap(), 90).unwrap()).unwrap();
        assert!(j.rgba[0] > 250, "see-through is white in a JPEG");
        assert!(read_picture(b"no picture").is_err());
    }

    #[test]
    fn file_names_are_ones_windows_takes() {
        assert_eq!(safe_name("إزاي تعمل: طلب/جديد?", "x"), "إزاي تعمل طلب جديد");
        assert_eq!(safe_name(" ..", "Guide"), "Guide");
        assert_eq!(safe_name("con", "Guide"), "Guide");
        assert_eq!(safe_name("COM1.txt", "Guide"), "Guide");
        assert_eq!(safe_name("a\u{202E}gpj.exe", "x"), "a gpj.exe");
        assert_eq!(safe_name(&"ا".repeat(500), "x").chars().count(), 100);
    }

    #[test]
    fn a_file_that_is_there_is_never_written_over() {
        let s = Scratch::new("write-new");
        let a = write_new(&s.0, "دليل", "png", b"1").unwrap();
        let b = write_new(&s.0, "دليل", "png", b"2").unwrap();
        assert_eq!(std::fs::read(a).unwrap(), b"1");
        assert_eq!(b.file_name().unwrap().to_str().unwrap(), "دليل (2).png");
    }
}
