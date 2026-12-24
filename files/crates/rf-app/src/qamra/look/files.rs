//! Reading what the user gives for a company theme, and writing what is made of it. Everything here runs off the interface thread.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use qamra_look::choice::Choice;
use qamra_look::color::Rgb;
use qamra_look::describe::Role;
use qamra_look::file::{self, Company, LOGO_SIDE};
use qamra_look::pack::{self, Logo};
use qamra_look::theme::{self, Candidate, Source};
use qamra_look::{document, logo};

/// A logo or a document larger than this is not opened.
const MOST_BYTES: u64 = 64 << 20;
/// Pages of a PDF that are looked at: a brand's colours are not first on page 61.
const MOST_PAGES: u32 = 60;

/// How far the reading of a document is, for the page to show, and the way to stop it.
#[derive(Default)]
pub struct Progress {
    pub page: AtomicU32,
    pub of: AtomicU32,
    pub stop: AtomicBool,
}

pub enum Got {
    /// Colours, and the logo when the file is one.
    Colors(Vec<Candidate>, Option<Logo>),
    /// A theme made in Qomra.
    Theme(Company, Option<Logo>),
    /// A theme file that is damaged or is none.
    Damaged,
    Unreadable,
    Stopped,
}

pub fn read(path: &Path, progress: &Progress) -> Got {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let theme_file = ext == file::EXTENSION;
    let size = std::fs::metadata(path).ok().filter(|m| m.is_file()).map(|m| m.len());
    if size.is_none_or(|n| n > if theme_file { file::MOST_BYTES } else { MOST_BYTES }) {
        return if theme_file { Got::Damaged } else { Got::Unreadable };
    }
    match ext.as_str() {
        _ if theme_file => std::fs::read(path).ok().and_then(|b| file::read(&b)).and_then(opened).map_or(Got::Damaged, |(c, l)| Got::Theme(c, l)),
        "svg" => std::fs::read(path).ok().and_then(|b| svg(&b)).map_or(Got::Unreadable, from_logo),
        "png" => std::fs::read(path).ok().and_then(|b| png(&b)).map_or(Got::Unreadable, from_logo),
        "docx" | "pptx" => {
            let Ok(f) = std::fs::File::open(path) else { return Got::Unreadable };
            document::colors(std::io::BufReader::new(f)).map_or(Got::Unreadable, |c| Got::Colors(c, None))
        }
        "pdf" => pdf(path, progress),
        _ => Got::Unreadable,
    }
}

/// The logo of a theme file is decoded before anything is shown: a file whose picture is broken is refused whole.
fn opened(c: Company) -> Option<(Company, Option<Logo>)> {
    let logo = match &c.logo_png {
        Some(b) => Some(png(b)?),
        None => None,
    };
    Some((c, logo))
}

fn from_logo(l: Logo) -> Got {
    let found = l.colors.iter().map(|c| Candidate { color: *c, source: Source::Logo, role: None }).collect();
    Got::Colors(found, Some(l))
}

/// Straight RGBA as a logo: at most [`LOGO_SIDE`] on its longer side, in its own proportions.
fn from_pixels(img: image::RgbaImage) -> Option<Logo> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let img = if w.max(h) > LOGO_SIDE {
        let k = f64::from(LOGO_SIDE) / f64::from(w.max(h));
        let side = |n: u32| ((f64::from(n) * k).round() as u32).clamp(1, LOGO_SIDE);
        image::imageops::resize(&img, side(w), side(h), image::imageops::FilterType::Lanczos3)
    } else {
        img
    };
    let (width, height) = img.dimensions();
    let colors = logo::colors(img.as_raw(), width as usize, 6).into_iter().map(|f| f.color).collect();
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(Logo { png: png.into_inner(), width, height, colors })
}

fn png(bytes: &[u8]) -> Option<Logo> {
    let mut r = image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height, limits.max_alloc) = (Some(12_000), Some(12_000), Some(600 << 20));
    r.limits(limits);
    from_pixels(r.decode().ok()?.into_rgba8())
}

fn svg(bytes: &[u8]) -> Option<Logo> {
    use resvg::{tiny_skia, usvg};
    let mut opt = usvg::Options::default();
    // (a logo from anywhere: it may not open files or addresses of this PC)
    opt.image_href_resolver = usvg::ImageHrefResolver { resolve_data: usvg::ImageHrefResolver::default_data_resolver(), resolve_string: Box::new(|_, _| None) };
    opt.fontdb_mut().load_system_fonts();
    let tree = usvg::Tree::from_data(bytes, &opt).ok()?;
    let k = LOGO_SIDE as f32 / tree.size().width().max(tree.size().height()).max(0.001);
    let side = |n: f32| ((n * k).round() as u32).clamp(1, LOGO_SIDE);
    let mut pix = tiny_skia::Pixmap::new(side(tree.size().width()), side(tree.size().height()))?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(k, k), &mut pix.as_mut());
    let (w, h) = (pix.width(), pix.height());
    let straight = pix.pixels().iter().flat_map(|p| {
        let c = p.demultiply();
        [c.red(), c.green(), c.blue(), c.alpha()]
    });
    let img = image::RgbaImage::from_raw(w, h, straight.collect())?;
    // (nothing drawn: not a logo)
    img.pixels().any(|p| p.0[3] > 0).then_some(img).and_then(from_pixels)
}

#[cfg(windows)]
fn pdf(path: &Path, progress: &Progress) -> Got {
    let Ok(doc) = rf_win::look::pdf::Pdf::open(path, None) else { return Got::Unreadable };
    let pages = doc.page_count().min(MOST_PAGES);
    progress.of.store(pages, Ordering::Relaxed);
    let mut seen: Vec<(Rgb, f64, u32)> = Vec::new();
    let mut drawn = 0;
    for i in 0..pages {
        if progress.stop.load(Ordering::Relaxed) {
            return Got::Stopped;
        }
        progress.page.store(i + 1, Ordering::Relaxed);
        let Ok(mut b) = doc.render(i, 320) else { continue };
        drawn += 1;
        for px in b.data.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        for f in logo::colors(&b.data, b.width as usize, 6) {
            match seen.iter_mut().find(|(c, _, _)| c.distance(f.color) < 40.) {
                Some(s) => s.1 += f.share,
                None => seen.push((f.color, f.share, i + 1)),
            }
        }
    }
    if drawn == 0 {
        return Got::Unreadable;
    }
    seen.sort_by(|a, b| b.1.total_cmp(&a.1));
    Got::Colors(seen.into_iter().take(12).map(|(color, _, page)| Candidate { color, source: Source::DocumentPage(page), role: None }).collect(), None)
}

#[cfg(not(windows))]
fn pdf(_: &Path, _: &Progress) -> Got {
    let _ = (MOST_PAGES, Ordering::Relaxed);
    Got::Unreadable
}

// ------------------------------------------------------------ writing

pub fn choice_file() -> Option<PathBuf> {
    crate::settings::app_dir().map(|d| d.join("qamra-look.json"))
}

pub fn load_choice() -> Choice {
    choice_file().map(|f| Choice::load(&f)).unwrap_or_default()
}

pub fn save_choice(c: &Choice) -> bool {
    choice_file().is_some_and(|f| match c.save(&f) {
        Ok(()) => true,
        Err(e) => {
            log::warn!("look: the way back was not saved: {e:#}");
            false
        }
    })
}

pub fn write_pack(name: &str, files: &[(String, String)]) -> bool {
    let Some(packs) = crate::settings::app_dir().map(|d| d.join("icon-themes")) else { return false };
    match std::fs::create_dir_all(&packs).map_err(Into::into).and_then(|()| pack::write(&packs, name, files)) {
        Ok(()) => true,
        Err(e) => {
            log::warn!("look: the icon pack was not written: {e:#}");
            false
        }
    }
}

fn theme_dir(id: &str) -> Option<PathBuf> {
    crate::themes_market::valid_id(id).then(|| crate::themes::dir().map(|d| d.join(id))).flatten()
}

fn source_file(id: &str) -> Option<PathBuf> {
    theme_dir(id).map(|d| d.join(format!("theme.{}", file::EXTENSION)))
}

/// Writes a company theme: its colours and its icons, and beside them the file it can be opened, changed and exported from.
pub fn save_company(c: &Company, logo: Option<&Logo>) -> Option<String> {
    let id = theme::folder_name(&c.name);
    let dir = theme_dir(&id)?;
    let put = || -> std::io::Result<()> {
        std::fs::create_dir_all(&dir)?;
        for (name, body) in [("theme.toml", theme::to_toml(&theme::build(c.brand))), (&*format!("theme.{}", file::EXTENSION), file::write(c))] {
            let tmp = dir.join(format!("{name}.new"));
            std::fs::write(&tmp, body)?;
            std::fs::rename(&tmp, dir.join(name))?;
        }
        Ok(())
    };
    if let Err(e) = put() {
        log::warn!("look: the company theme was not written: {e}");
        return None;
    }
    let name = theme::pack_name(&c.name);
    write_pack(&name, &pack::company(&name, c.brand, logo)).then_some(id)
}

pub fn load_company(id: &str) -> Option<(Company, Option<Logo>)> {
    std::fs::read(source_file(id)?).ok().and_then(|b| file::read(&b)).and_then(opened)
}

pub fn export(c: &Company, to: &Path) -> bool {
    std::fs::write(to, file::write(c)).inspect_err(|e| log::warn!("look: the theme was not exported: {e}")).is_ok()
}

// ------------------------------------------------------------ pictures for the previews

pub type Picture = Arc<gpui_kit::RenderImage>;

/// The six kinds a preview shows: the place in a pack, and what the files window asks a pack for.
pub const SHOWN: [(&str, &[&str]); 6] = [
    ("places/folder", &["folder"]),
    ("places/folder-documents", &["folder-documents", "folder"]),
    ("places/folder-pictures", &["folder-pictures", "folder"]),
    ("mimetypes/x-office-document", &["x-office-document"]),
    ("mimetypes/x-office-spreadsheet", &["x-office-spreadsheet"]),
    ("mimetypes/package-x-generic", &["application-zip", "package-x-generic"]),
];

pub fn drawn(svg: &str, px: u32) -> Option<Picture> {
    crate::icon_theme::raster_svg_bytes(svg.as_bytes(), px)
}

/// The same six as they look now: the pack in use, else Windows' own pictures.
pub fn now(pack: Option<String>, px: u32) -> Vec<Option<Picture>> {
    use rf_win::known::KnownFolder;
    use rf_win::thumbs::{Kind, get_image, stand_in};
    SHOWN
        .iter()
        .enumerate()
        .map(|(i, (_, names))| {
            if let Some(got) = pack.as_ref().and_then(|p| crate::icon_theme::image_for_names(p, names, px)) {
                return Some(got);
            }
            let path = match i {
                0 => stand_in(true, ""),
                1 => KnownFolder::Documents.path()?,
                2 => KnownFolder::Pictures.path()?,
                3 => stand_in(false, "docx"),
                4 => stand_in(false, "xlsx"),
                _ => stand_in(false, "zip"),
            };
            get_image(&path, px, Kind::Icon).ok().and_then(|b| crate::image_cache::to_render_image(&b))
        })
        .collect()
}

/// The role's words, for the notes about a colour that was changed.
pub fn role_name(r: Role) -> &'static str {
    use rf_core::qamra::tr;
    match r {
        Role::Main => tr("الأساسي", "main"),
        Role::Accent => tr("المميز", "accent"),
        Role::Background => tr("الخلفية", "background"),
    }
}
