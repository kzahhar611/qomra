//! The colours in use, in one small file that the task manager reads: it is a program of its own. It checks the file again and keeps
//! its own theme when anything in it is not right.

use std::path::Path;

use crate::color::Rgb;
use crate::theme::{Theme, Tones, all_readable};

pub const FILE: &str = "qamra-theme.json";
const VERSION: u32 = 1;

fn tones(t: &Tones) -> serde_json::Value {
    let c = |c: Rgb| serde_json::Value::String(c.to_string().to_lowercase());
    serde_json::json!({
        "window": c(t.window), "surface": c(t.surface), "subtle": c(t.subtle), "line": c(t.line),
        "text": c(t.text), "text2": c(t.text2), "text3": c(t.text3),
        "accent": c(t.accent), "on_accent": c(t.on_accent), "marker": c(t.marker), "selection": c(t.selection), "danger": c(t.danger),
    })
}

/// The file's text, or `None` for colours that could not be read on each other.
pub fn text(t: &Theme) -> Option<String> {
    all_readable(t).then(|| serde_json::json!({ "qamra_theme": VERSION, "light": tones(&t.light), "dark": tones(&t.dark) }).to_string())
}

/// Writes the theme for the task manager. `None`: Qomra's own look, which is built into it, so the file goes.
pub fn put(dir: &Path, t: Option<&Theme>) -> std::io::Result<()> {
    let file = dir.join(FILE);
    let Some(text) = t.and_then(text) else {
        return match std::fs::remove_file(file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    };
    if std::fs::read_to_string(&file).is_ok_and(|now| now == text) {
        return Ok(());
    }
    std::fs::create_dir_all(dir)?;
    // (whole or not at all: the task manager may read at any moment)
    let tmp = file.with_extension("json.new");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::contrast;
    use crate::theme::{Brand, READY, build};

    /// The pairs the task manager checks, a little more loosely than we do: a theme we write is one it takes.
    #[test]
    fn what_is_written_passes_the_task_managers_own_check() {
        let brands = READY.into_iter().chain([
            Brand { main: Rgb(0x1f, 0x6b, 0x4a), accent: Rgb(0xe0, 0xb0, 0x50), background: Rgb(0xf4, 0xf1, 0xe6) },
            Brand { main: Rgb(255, 255, 0), accent: Rgb(255, 0, 255), background: Rgb(0, 0, 0) },
            Brand { main: Rgb(128, 128, 128), accent: Rgb(128, 128, 128), background: Rgb(128, 128, 128) },
        ]);
        for b in brands {
            let t = build(b);
            let text = text(&t).expect("readable");
            assert!(text.len() < 4096);
            for (t, dark) in [(&t.light, false), (&t.dark, true)] {
                let lum = [t.window.luminance(), t.surface.luminance()];
                assert!(lum.iter().all(|l| if dark { *l < 0.1 } else { *l > 0.5 }), "{b:?} {lum:?}");
                for (a, on) in [
                    (t.text, t.window), (t.text, t.surface), (t.text, t.subtle), (t.text, t.selection), (t.text2, t.window), (t.text2, t.surface),
                    (t.text3, t.surface), (t.accent, t.surface), (t.on_accent, t.accent), (t.danger, t.surface),
                ] {
                    assert!(contrast(a, on) >= 4.4, "{b:?} dark {dark}: {a} on {on}");
                }
            }
        }
    }

    #[test]
    fn the_file_is_written_whole_and_goes_with_the_theme() {
        let dir = std::env::temp_dir().join(format!("qamra-shared-{}", std::process::id()));
        put(&dir, None).unwrap();
        let t = build(READY[0]);
        put(&dir, Some(&t)).unwrap();
        put(&dir, Some(&t)).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join(FILE)).unwrap()).unwrap();
        assert_eq!(v["qamra_theme"], 1);
        for mode in ["light", "dark"] {
            let m = v[mode].as_object().unwrap();
            assert_eq!(m.len(), 12);
            assert!(m.values().all(|c| Rgb::parse(c.as_str().unwrap()).is_some()));
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "nothing half written is left");
        put(&dir, None).unwrap();
        assert!(!dir.join(FILE).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
