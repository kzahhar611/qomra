//! The icon packs that ship with the app, and the business pack in a company's colours and with its logo.
//!
//! The pictures are Qomra's own (docs/AssetRegister.md). They are inside the program and are written to the packs' folder only when
//! the user applies one: until then nothing changes (BRL-28).

use std::path::Path;

use crate::color::{Rgb, WHITE, contrast};
use crate::theme::Brand;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pack {
    Qomra,
    Pharaonic,
    Business,
    Kids,
    Simple,
    Solid,
}

pub const ALL: [Pack; 6] = [Pack::Qomra, Pack::Pharaonic, Pack::Business, Pack::Kids, Pack::Simple, Pack::Solid];

/// A picture: its place in the pack and its SVG.
type Art = (&'static str, &'static str);

macro_rules! art {
    ($pack:literal: $($file:literal)*) => { &[$(
        (concat!("scalable/", $file, ".svg"), include_str!(concat!("../assets/icons/", $pack, "/scalable/", $file, ".svg"))),
        (concat!("24/", $file, ".svg"), include_str!(concat!("../assets/icons/", $pack, "/24/", $file, ".svg"))),
    )*] };
}
macro_rules! pack {
    ($pack:literal) => { art!($pack:
        "places/folder" "places/folder-documents" "places/folder-downloads" "places/folder-music" "places/folder-pictures"
        "places/folder-videos" "places/user-desktop" "places/user-home" "places/user-trash"
        "devices/drive-harddisk" "devices/drive-removable-media"
        "mimetypes/application-pdf" "mimetypes/application-x-executable" "mimetypes/audio-x-generic" "mimetypes/image-x-generic"
        "mimetypes/package-x-generic" "mimetypes/video-x-generic" "mimetypes/x-office-document" "mimetypes/x-office-presentation"
        "mimetypes/x-office-spreadsheet") };
}

const PHARAONIC: &[Art] = pack!("pharaoh");
const BUSINESS: &[Art] = pack!("business");
const KIDS: &[Art] = pack!("kids");
const QOMRA: &[Art] = pack!("qomra");
const SIMPLE: &[Art] = pack!("simple");
const SOLID: &[Art] = pack!("solid");
const INDEX: &str = include_str!("../assets/icons/business/index.theme");

/// The files window asks for an archive by its own kind and knows no wider name for it: each gets the pack's box.
const ARCHIVES: [&str; 8] = [
    "application-zip", "application-x-rar", "application-x-7z-compressed", "application-x-tar", "application-x-compressed-tar", "application-x-xz-compressed-tar",
    "application-x-bzip-compressed-tar", "application-zstd",
];

impl Pack {
    /// Its folder beside the user's own packs, and its name in the list of icon themes.
    pub fn folder(self) -> &'static str {
        match self {
            Pack::Pharaonic => "Qomra Pharaonic",
            Pack::Business => "Qomra Business",
            Pack::Kids => "Qomra Kids",
            Pack::Qomra => "Qomra",
            Pack::Simple => "Qomra Simple",
            Pack::Solid => "Qomra 3D",
        }
    }

    pub fn by_folder(name: &str) -> Option<Pack> {
        ALL.into_iter().find(|p| p.folder() == name)
    }

    fn art(self) -> &'static [Art] {
        match self {
            Pack::Pharaonic => PHARAONIC,
            Pack::Business => BUSINESS,
            Pack::Kids => KIDS,
            Pack::Qomra => QOMRA,
            Pack::Simple => SIMPLE,
            Pack::Solid => SOLID,
        }
    }

    /// One picture for the preview, by its place without the size ("places/folder").
    pub fn picture(self, name: &str) -> Option<&'static str> {
        let want = format!("scalable/{name}.svg");
        self.art().iter().find(|(p, _)| *p == want).map(|(_, s)| *s)
    }

    pub fn files(self) -> Vec<(String, String)> {
        with_index(self.folder(), self.art().iter().map(|(p, s)| (p.to_string(), s.to_string())).collect())
    }
}

fn with_index(name: &str, mut files: Vec<(String, String)>) -> Vec<(String, String)> {
    for size in ["scalable", "24"] {
        if let Some(body) = files.iter().find(|(p, _)| *p == format!("{size}/mimetypes/package-x-generic.svg")).map(|(_, s)| s.clone()) {
            files.extend(ARCHIVES.iter().map(|a| (format!("{size}/mimetypes/{a}.svg"), body.clone())));
        }
    }
    let index = INDEX.lines().map(|l| if l.starts_with("Name=") { format!("Name={name}") } else { l.to_string() }).collect::<Vec<_>>().join("\n");
    files.push(("index.theme".into(), index + "\n"));
    files
}

// ------------------------------------------------------------ the company's

/// A logo as PNG, with its size and the colours in it.
#[derive(Clone, PartialEq, Eq)]
pub struct Logo {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub colors: Vec<Rgb>,
}

const DARK_PLATE: Rgb = Rgb(0x14, 0x20, 0x2b);

/// What stands behind the logo on the folder: nothing when all of it is seen there, else a white or a dark plate. The logo itself is
/// never recoloured (BRL-27).
fn plate(logo: &[Rgb], folder: Rgb) -> Option<Rgb> {
    let worst = |on: Rgb| logo.iter().map(|c| contrast(*c, on)).fold(f64::MAX, f64::min);
    if logo.is_empty() || worst(folder) >= 2. {
        return None;
    }
    Some(if worst(WHITE) >= worst(DARK_PLATE) || worst(WHITE) >= 2. { WHITE } else { DARK_PLATE })
}

/// The logo in a box of 116 x 84 around the middle, in its own proportions.
fn logo_svg(logo: &Logo, folder: Rgb) -> String {
    let (w, h) = (f64::from(logo.width.max(1)), f64::from(logo.height.max(1)));
    let plate = plate(&logo.colors, folder);
    let room = if plate.is_some() { (104., 72.) } else { (116., 84.) };
    let k = f64::min(room.0 / w, room.1 / h);
    let (w, h) = (w * k, h * k);
    let behind = plate.map_or(String::new(), |c| {
        format!("<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"8\" fill=\"{c}\"/>", -w / 2. - 7., -h / 2. - 7., w + 14., h + 14.)
    });
    format!("{behind}<image x=\"{:.1}\" y=\"{:.1}\" width=\"{w:.1}\" height=\"{h:.1}\" xlink:href=\"data:image/png;base64,{}\"/>", -w / 2., -h / 2., base64(&logo.png))
}

/// The business pack in the brand's colours; the plain folder and the USB drive carry the logo.
pub fn company(name: &str, brand: Brand, logo: Option<&Logo>) -> Vec<(String, String)> {
    with_index(name, BUSINESS.iter().map(|(p, s)| (p.to_string(), recolour(p, s, brand, logo))).collect())
}

/// One picture of the company's pack, for the preview.
pub fn company_picture(name: &str, brand: Brand, logo: Option<&Logo>) -> Option<String> {
    let want = format!("scalable/{name}.svg");
    BUSINESS.iter().find(|(p, _)| *p == want).map(|(p, s)| recolour(p, s, brand, logo))
}

/// The artwork is drawn in four shades of its two colours and a sign in white on the folder's front
/// (design/icons/src/business.py, `setup`): they are exchanged for the brand's.
fn recolour(path: &str, svg: &str, brand: Brand, logo: Option<&Logo>) -> String {
    let main = brand.main;
    let sign = if contrast(main, WHITE) >= 3. { WHITE } else { DARK_PLATE };
    // the sign's group: folders at (128 146), the USB drive at (128 142)
    let open = if path.contains("places/folder") { Some("<g transform=\"translate(128 146)") } else if path.contains("drive-removable") { Some("<g transform=\"translate(128 142)") } else { None };
    let mut svg = svg.to_string();
    if let Some((from, to)) = open.and_then(|open| {
        let at = svg.find(open)?;
        let from = at + svg[at..].find('>')? + 1;
        Some((from, from + svg[from..].find("</g>")?))
    }) {
        let own = path.ends_with("places/folder.svg") || path.contains("drive-removable");
        let inner = match logo.filter(|_| own) {
            Some(l) => logo_svg(l, main),
            None => svg[from..to].replace("#ffffff", &sign.to_string()),
        };
        svg.replace_range(from..to, &inner);
    }
    let shades = [("#24507a", main), ("#17334d", main.mix(Rgb(5, 10, 16), 0.42)), ("#507395", main.mix(WHITE, 0.2)), ("#d9a441", brand.accent)];
    // (through a mark each, so that a brand colour that equals another shade is not exchanged twice)
    for (i, (old, _)) in shades.iter().enumerate() {
        svg = svg.replace(old, &format!("@{i}@"));
    }
    for (i, (_, new)) in shades.iter().enumerate() {
        svg = svg.replace(&format!("@{i}@"), &new.to_string());
    }
    if svg.contains("xlink:href") && !svg.contains("xmlns:xlink") {
        svg = svg.replacen("<svg ", "<svg xmlns:xlink=\"http://www.w3.org/1999/xlink\" ", 1);
    }
    svg
}

/// Writes a pack into `packs/<name>`: into a new folder first, which then takes the old one's place, so that a full disk leaves the
/// pack that was there. `name` is one of ours: a plain folder name.
pub fn write(packs: &Path, name: &str, files: &[(String, String)]) -> anyhow::Result<()> {
    anyhow::ensure!(is_plain(name), "not a pack's name");
    let (new, old) = (packs.join(format!(".{name}.new")), packs.join(format!(".{name}.old")));
    for d in [&new, &old] {
        if d.exists() {
            std::fs::remove_dir_all(d)?;
        }
    }
    for (path, body) in files {
        let to = new.join(path);
        if let Some(dir) = to.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(to, body)?;
    }
    let to = packs.join(name);
    let had = to.exists();
    if had {
        std::fs::rename(&to, &old)?;
    }
    if let Err(e) = std::fs::rename(&new, &to) {
        if had {
            let _ = std::fs::rename(&old, &to);
        }
        return Err(e.into());
    }
    if had {
        let _ = std::fs::remove_dir_all(&old);
    }
    Ok(())
}

fn is_plain(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && name.chars().all(|c| c.is_ascii_alphanumeric() || " -_".contains(c))
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = u32::from(c[0]) << 16 | u32::from(*c.get(1).unwrap_or(&0)) << 8 | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= c.len() { B64[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

pub fn from_base64(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    if !b.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(b.len() / 4 * 3);
    for (i, c) in b.chunks(4).enumerate() {
        let pad = c.iter().rev().take_while(|c| **c == b'=').count();
        if pad > 2 || (pad > 0 && (i + 1) * 4 != b.len()) {
            return None;
        }
        let mut n = 0u32;
        for x in &c[..4 - pad] {
            n = n << 6 | B64.iter().position(|y| y == x)? as u32;
        }
        n <<= 6 * pad as u32;
        out.extend_from_slice(&n.to_be_bytes()[1..4 - pad]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::READY;

    #[test]
    fn every_pack_has_its_twenty_pictures_in_two_sizes_and_stays_small() {
        for p in ALL {
            let files = p.files();
            assert_eq!(p.art().len(), 40);
            assert_eq!(files.len(), 40 + 2 * ARCHIVES.len() + 1);
            assert!(files.iter().all(|(n, s)| n == "index.theme" || (s.starts_with("<svg") && s.trim_end().ends_with("</svg>"))));
            assert!(p.art().iter().map(|(_, s)| s.len()).sum::<usize>() < 100_000, "{p:?}");
            assert!(files.iter().any(|(n, s)| n == "index.theme" && s.contains(&format!("Name={}", p.folder()))));
            assert_eq!(Pack::by_folder(p.folder()), Some(p));
            assert!(p.picture("places/folder").is_some() && p.picture("places/none").is_none());
        }
        assert_eq!(Pack::by_folder("Papirus"), None);
    }

    #[test]
    fn the_pictures_run_no_code_and_load_nothing() {
        for (n, s) in ALL.iter().flat_map(|p| p.art()) {
            for bad in ["<script", "http://www.w3.org/1999/xlink", "href", "<foreignObject", " on", "<!"] {
                assert!(!s.contains(bad), "{n} has {bad}");
            }
        }
    }

    #[test]
    fn a_company_pack_has_the_brands_colours_only() {
        let files = company("company-1", READY[0], None);
        for (n, s) in &files {
            for old in ["#24507a", "#17334d", "#507395", "#d9a441", "@"] {
                assert!(!s.contains(old), "{n} still has {old}");
            }
        }
        let folder = &files.iter().find(|(n, _)| n == "scalable/places/folder.svg").unwrap().1;
        // (what the artwork's own script gives for these two colours)
        for new in ["#1f6b4a", "#144232", "#4c896e"] {
            assert!(folder.contains(new), "{new}");
        }
        assert!(files.iter().any(|(_, s)| s.contains("#e0b050")));
    }

    #[test]
    fn a_light_brand_gets_a_dark_sign() {
        let b = Brand { main: Rgb(0xff, 0xe0, 0x40), ..READY[0] };
        let s = company_picture("places/folder-documents", b, None).unwrap();
        assert!(s.contains("#14202b"));
        assert!(!company_picture("places/folder-documents", READY[0], None).unwrap().contains("#14202b"));
    }

    #[test]
    fn the_logo_keeps_its_proportions_and_its_colours() {
        let logo = Logo { png: vec![1, 2, 3, 4], width: 200, height: 50, colors: vec![READY[0].main] };
        let s = company_picture("places/folder", READY[0], Some(&logo)).unwrap();
        assert!(s.contains("data:image/png;base64,AQIDBA=="));
        assert!(s.contains("width=\"104.0\" height=\"26.0\""), "4 to 1, as it came");
        assert!(s.contains("rx=\"8\" fill=\"#ffffff\""), "a green logo on a green folder stands on white");
        assert!(s.contains("xmlns:xlink"));
        assert!(!company_picture("places/user-home", READY[0], Some(&logo)).unwrap().contains("<image"));
        assert_eq!(plate(&[WHITE], READY[0].main), None);
        assert_eq!(plate(&[WHITE], Rgb(0xff, 0xe0, 0x40)), Some(DARK_PLATE));
    }

    #[test]
    fn base64_there_and_back() {
        for (raw, coded) in [(&b""[..], ""), (b"f", "Zg=="), (b"fo", "Zm8="), (b"foo", "Zm9v"), (b"foobar", "Zm9vYmFy")] {
            assert_eq!(base64(raw), coded);
            assert_eq!(from_base64(coded).as_deref(), Some(raw));
        }
        for bad in ["Z", "Zg=", "Zg==Zg==", "Z*==", "====", "Zm9v\n"] {
            assert_eq!(from_base64(bad), None, "{bad}");
        }
    }

    #[test]
    fn writing_replaces_the_pack_and_leaves_nothing_beside_it() {
        let dir = std::env::temp_dir().join(format!("qamra-look-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Qomra Kids")).unwrap();
        std::fs::write(dir.join("Qomra Kids/old.txt"), "x").unwrap();
        write(&dir, "Qomra Kids", &Pack::Kids.files()).unwrap();
        assert!(dir.join("Qomra Kids/scalable/places/folder.svg").is_file());
        assert!(dir.join("Qomra Kids/index.theme").is_file());
        assert!(!dir.join("Qomra Kids/old.txt").exists());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        for bad in ["", "..", "a/b", ".x", "a\\b"] {
            assert!(write(&dir, bad, &[]).is_err());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
