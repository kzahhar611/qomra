//! The published fingerprint, and the file that must have it.

use std::io::Read;

use sha2::{Digest, Sha256};

pub type Fingerprint = [u8; 32];

/// The fingerprint of `file` in the text of a `.sha256` file: 64 hexadecimal digits, alone or before the file's name.
pub fn published(text: &str, file: &str) -> Option<Fingerprint> {
    text.lines().take(50).find_map(|line| {
        let line = line.trim().trim_start_matches('\u{FEFF}');
        let (hex, name) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let name = name.trim().trim_start_matches('*');
        if !name.is_empty() && name.rsplit(['/', '\\']).next() != Some(file) {
            return None;
        }
        if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let mut out = [0u8; 32];
        for (o, pair) in out.iter_mut().zip(hex.as_bytes().chunks_exact(2)) {
            *o = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
        }
        Some(out)
    })
}

/// The fingerprint of what is read to its end.
pub fn of(mut from: impl Read) -> std::io::Result<Fingerprint> {
    let mut h = Sha256::new();
    std::io::copy(&mut from, &mut h)?;
    Ok(h.finalize().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    // of the three letters "abc"
    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn the_file_must_be_the_published_one() {
        let want = published(ABC, "Qomra.exe").unwrap();
        assert_eq!(of(&b"abc"[..]).unwrap(), want);
        assert_ne!(of(&b"abd"[..]).unwrap(), want);
        assert_ne!(of(&b""[..]).unwrap(), want);
    }

    #[test]
    fn the_forms_a_fingerprint_is_written_in() {
        let n = "Qomra.exe";
        for t in [format!("{ABC}\n"), format!("{} *Qomra.exe\r\n", ABC.to_uppercase()), format!("{ABC}  out/Qomra.exe"), format!("\u{FEFF}{ABC}"), format!("{}  Other.exe\n{ABC}  Qomra.exe", "0".repeat(64))] {
            assert_eq!(published(&t, n), published(ABC, n), "{t}");
        }
        for t in ["", "abc", &ABC[..63], &format!("{ABC}0"), &format!("{ABC}  Other.exe"), &"g".repeat(64), "<html>404</html>"] {
            assert_eq!(published(t, n), None, "{t}");
        }
    }
}
