//! A company theme as one file: a name, three colours and the logo as a picture. No code, no paths, nothing to run.

use serde::{Deserialize, Serialize};

use crate::pack::{base64, from_base64};
use crate::theme::{Brand, Codes, clean_name};

pub const EXTENSION: &str = "qamratheme";
/// A file larger than this is not read.
pub const MOST_BYTES: u64 = 4 << 20;
/// The longest side of a logo.
pub const LOGO_SIDE: u32 = 512;
const VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Company {
    pub name: String,
    pub brand: Brand,
    pub logo_png: Option<Vec<u8>>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    qamra_theme: u32,
    name: String,
    colors: Codes,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    logo_png: Option<String>,
}

pub fn write(c: &Company) -> String {
    let w = Written { qamra_theme: VERSION, name: c.name.clone(), colors: c.brand.into(), logo_png: c.logo_png.as_deref().map(base64) };
    serde_json::to_string_pretty(&w).unwrap_or_default()
}

/// The file's theme, or `None` for a file that is damaged, has something else in it, or was made by a newer version. The caller
/// still decodes the logo and refuses the file when that fails.
pub fn read(bytes: &[u8]) -> Option<Company> {
    if bytes.len() as u64 > MOST_BYTES {
        return None;
    }
    let w: Written = serde_json::from_slice(bytes).ok()?;
    if w.qamra_theme != VERSION {
        return None;
    }
    let logo_png = match w.logo_png {
        Some(s) => Some(from_base64(&s).filter(|b| png_size(b).is_some_and(|(w, h)| (1..=LOGO_SIDE).contains(&w) && (1..=LOGO_SIDE).contains(&h)))?),
        None => None,
    };
    Some(Company { name: clean_name(&w.name)?, brand: w.colors.brand()?, logo_png })
}

/// The size a PNG says it has.
pub fn png_size(b: &[u8]) -> Option<(u32, u32)> {
    if !b.starts_with(b"\x89PNG\r\n\x1a\n") || b.get(12..16)? != b"IHDR" {
        return None;
    }
    let n = |at: usize| Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?));
    Some((n(16)?, n(20)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::READY;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend(w.to_be_bytes());
        b.extend(h.to_be_bytes());
        b
    }

    #[test]
    fn there_and_back() {
        for logo_png in [None, Some(png(120, 40))] {
            let c = Company { name: "شركة النور".into(), brand: READY[2], logo_png };
            assert_eq!(read(write(&c).as_bytes()), Some(c));
        }
    }

    #[test]
    fn a_damaged_or_foreign_file_is_refused() {
        let good = write(&Company { name: "Acme".into(), brand: READY[0], logo_png: Some(png(10, 10)) });
        assert!(read(&good.as_bytes()[..good.len() / 2]).is_none(), "cut short");
        for (from, to) in [
            ("\"qamra_theme\": 1", "\"qamra_theme\": 2"),
            ("#1f6b4a", "red"),
            ("Acme", "  "),
            ("Acme", "a\\nb"),
            ("\"name\"", "\"script\": \"x\", \"name\""),
            ("iVBOR", "iVBO*"),
            ("iVBOR", "AAAAR"),
        ] {
            assert!(good.contains(from), "{from}");
            assert!(read(good.replace(from, to).as_bytes()).is_none(), "{from} -> {to}");
        }
        let big = write(&Company { name: "Acme".into(), brand: READY[0], logo_png: Some(png(99_999, 10)) });
        assert!(read(big.as_bytes()).is_none(), "a picture that would fill the memory");
        assert!(read(&vec![b' '; MOST_BYTES as usize + 1]).is_none());
        assert!(read(b"").is_none());
    }
}
