//! Qomra: the colours of the theme chosen in Qomra (a company's, for example), read from one small file that the files window writes.
//! A file that is missing, damaged, from a newer version or hard to read on leaves the program's own theme in place. Chart colours
//! stay as they are: they tell parts of the PC apart.
use serde_json::{Map, Value};
use std::path::PathBuf;

/// More than this is not our file.
const MOST_BYTES: u64 = 16 * 1024;
const VERSION: u64 = 1;
const TONES: [&str; 12] = [
    "window",
    "surface",
    "subtle",
    "line",
    "text",
    "text2",
    "text3",
    "accent",
    "on_accent",
    "marker",
    "selection",
    "danger",
];

type Rgb = [u8; 3];

/// The file: named by the files window that started this program, or in the files window's own data folder.
fn path() -> Option<PathBuf> {
    let named = |name| std::env::var_os(name).filter(|v| !v.is_empty());
    if let Some(file) = named("QAMRA_THEME_FILE") {
        return Some(file.into());
    }
    // A test copy keeps away from the user's real folders.
    if named("ARGUS_TEST_DATA_ROOT").is_some() {
        return None;
    }
    Some(
        PathBuf::from(named("APPDATA")?)
            .join("rustyfiles")
            .join("qamra-theme.json"),
    )
}

/// The file's bytes, or nothing when there is none.
pub(super) fn read() -> Option<Vec<u8>> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    std::fs::File::open(path()?)
        .ok()?
        .take(MOST_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

/// `built_in` with the file's colours in it, or `None` when the file is not one to use.
pub(super) fn merged(built_in: &Value, bytes: &[u8]) -> Option<Value> {
    if bytes.len() as u64 > MOST_BYTES {
        return None;
    }
    let file: Value = serde_json::from_slice(bytes).ok()?;
    if file["qamra_theme"].as_u64() != Some(VERSION) {
        return None;
    }
    let mut design = built_in.clone();
    for mode in ["light", "dark"] {
        let tones = tones(file[mode].as_object()?, mode == "dark")?;
        let into = design[mode].as_object_mut()?;
        for (token, color) in tones {
            into.insert(token.into(), Value::String(color));
        }
    }
    Some(design)
}

fn hex(text: &str) -> Option<Rgb> {
    let digits = text.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(digits, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

fn luminance(c: Rgb) -> f64 {
    let [r, g, b] = c.map(|v| {
        let v = f64::from(v) / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// One mode's tokens, or `None` when a colour is missing or text could not be read on it.
fn tones(from: &Map<String, Value>, dark: bool) -> Option<Vec<(&'static str, String)>> {
    let mut colors = [[0; 3]; TONES.len()];
    for (color, name) in colors.iter_mut().zip(TONES) {
        *color = hex(from.get(name)?.as_str()?)?;
    }
    let [
        window,
        surface,
        subtle,
        line,
        text,
        text2,
        text3,
        accent,
        on_accent,
        _marker,
        selection,
        danger,
    ] = colors;
    let light_enough = luminance(window) > 0.5 && luminance(surface) > 0.5;
    let dark_enough = luminance(window) < 0.1 && luminance(surface) < 0.1;
    let read = [
        (text, window),
        (text, surface),
        (text, subtle),
        (text, selection),
        (text2, window),
        (text2, surface),
        (text3, surface),
        (accent, surface),
        (on_accent, accent),
        (danger, surface),
    ];
    if !(if dark { dark_enough } else { light_enough })
        || read.iter().any(|(a, b)| contrast(*a, *b) < 4.4)
    {
        return None;
    }
    let solid = |[r, g, b]: Rgb| format!("#{r:02x}{g:02x}{b:02x}");
    let veil = |strength: &str| format!("rgb({} {} {} / {strength})", text[0], text[1], text[2]);
    // The line, a step nearer to the text.
    let strong: Rgb =
        std::array::from_fn(|i| ((u16::from(line[i]) * 7 + u16::from(text[i])) / 8) as u8);
    let on_danger = [[0xff, 0xfd, 0xf8], [0x0b, 0x15, 0x1b]]
        .into_iter()
        .max_by(|a, b| contrast(*a, danger).total_cmp(&contrast(*b, danger)))?;
    Some(vec![
        ("accent", solid(accent)),
        ("on-accent", solid(on_accent)),
        ("ink", solid(text)),
        ("ink-2", solid(text2)),
        ("ink-3", solid(text3)),
        ("window-bg", solid(window)),
        ("monitor-floor", solid(window)),
        ("layer", solid(surface)),
        ("layer-strong", solid(surface)),
        ("control", solid(surface)),
        ("flyout", solid(surface)),
        ("tip", solid(surface)),
        ("control-hover", solid(subtle)),
        ("control-checked", solid(selection)),
        ("hover", veil("0.05")),
        ("hover-strong", veil("0.08")),
        ("press", veil("0.09")),
        ("stroke", solid(line)),
        ("stroke-strong", solid(strong)),
        ("danger", solid(danger)),
        ("on-danger", solid(on_danger)),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn built_in() -> Value {
        serde_json::from_str(include_str!("../../../resources/theme.json")).unwrap()
    }

    /// What the files window writes for a green company.
    const FILE: &str = r##"{"qamra_theme":1,
        "light":{"window":"#f4f1e6","surface":"#fcfcf7","subtle":"#e5e8db","line":"#d8dfd2","text":"#112a1f","text2":"#465a4f",
            "text3":"#5a6b61","accent":"#1f6b4a","on_accent":"#fffefb","marker":"#a87c22","selection":"#d6decf","danger":"#a93226"},
        "dark":{"window":"#0b1b14","surface":"#1a2922","subtle":"#294037","line":"#35473f","text":"#f6f5f1","text2":"#b4bab5",
            "text3":"#98a29c","accent":"#5fae8b","on_accent":"#0c1217","marker":"#e0b050","selection":"#2b4c3d","danger":"#ee9184"}}"##;

    #[test]
    fn a_companys_colours_take_the_place_of_the_built_in_ones() {
        let own = built_in();
        let design = merged(&own, FILE.as_bytes()).expect("a good file");
        assert_eq!(design["light"]["accent"], "#1f6b4a");
        assert_eq!(design["dark"]["window-bg"], "#0b1b14");
        assert_eq!(design["light"]["hover"], "rgb(17 42 31 / 0.05)");
        assert_eq!(design["dark"]["on-danger"], "#0b151b");
        // Charts, sizes and everything else stay.
        for key in ["cpu", "mem", "heat-rgb", "scrim", "t-med"] {
            assert_eq!(design["light"][key], own["light"][key]);
        }
        assert_eq!(design["layout"], own["layout"]);
        // Only tokens that exist, and each in a form the program reads.
        for mode in ["light", "dark"] {
            let (new, old) = (
                design[mode].as_object().unwrap(),
                own[mode].as_object().unwrap(),
            );
            assert_eq!(new.len(), old.len());
            for (key, color) in new.iter().filter(|(k, v)| old[*k] != **v) {
                assert!(!key.is_empty());
                crate::frontend::theme::parse_color(color.as_str().unwrap());
            }
        }
    }

    #[test]
    fn anything_else_leaves_the_built_in_theme() {
        let own = built_in();
        let bad = |from: &str, to: &str| {
            assert!(FILE.contains(from));
            assert!(
                merged(&own, FILE.replacen(from, to, 1).as_bytes()).is_none(),
                "{from} -> {to}"
            );
        };
        bad("\"qamra_theme\":1", "\"qamra_theme\":2");
        bad("\"accent\":\"#1f6b4a\",", "");
        bad("#1f6b4a", "red");
        bad("#1f6b4a", "#1f6b4");
        bad("#1f6b4a", "#+f6b4a");
        // Text that could not be read, and a light theme that is dark.
        bad("\"text\":\"#112a1f\"", "\"text\":\"#e0e0e0\"");
        bad("\"window\":\"#f4f1e6\"", "\"window\":\"#0b1b14\"");
        bad("\"dark\"", "\"night\"");
        for junk in ["", "{}", "[]", "nonsense"] {
            assert!(merged(&own, junk.as_bytes()).is_none());
        }
        let long = format!("{FILE}{}", " ".repeat(MOST_BYTES as usize));
        assert!(merged(&own, long.as_bytes()).is_none());
    }
}
