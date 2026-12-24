//! A light and a dark theme from a company's colours, every text readable, in the format the files window reads.

use serde::{Deserialize, Serialize};

use crate::color::{Rgb, WHITE, contrast, readable};
use crate::describe::Role;

/// Where a colour came from: the page says it beside each one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Logo,
    Document,
    /// A page of a PDF, or a slide, from 1.
    DocumentPage(u32),
    Typed,
    Ready,
    /// Not given: made from the main colour.
    Made,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub color: Rgb,
    pub source: Source,
    pub role: Option<Role>,
}

/// What the user decides on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Brand {
    pub main: Rgb,
    pub accent: Rgb,
    pub background: Rgb,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Proposal {
    pub brand: Brand,
    pub sources: [Source; 3],
}

/// The palettes to start from when there is no logo and no code (names on the page).
pub const READY: [Brand; 3] = [
    Brand { main: Rgb(0x1f, 0x6b, 0x4a), accent: Rgb(0xe0, 0xb0, 0x50), background: Rgb(0xf4, 0xf1, 0xe6) },
    Brand { main: Rgb(0x0b, 0x5a, 0x8f), accent: Rgb(0x2f, 0xa8, 0xa0), background: Rgb(0xee, 0xf4, 0xf8) },
    Brand { main: Rgb(0x7a, 0x1f, 0x33), accent: Rgb(0xc9, 0xa0, 0x6a), background: Rgb(0xf7, 0xf1, 0xe9) },
];

/// Main, accent and background out of what was found: what is named for a role first, then the strongest colours in their order.
/// `None`: nothing with a colour in it (white, grey and black alone say nothing about a brand, unless they were named).
pub fn propose(found: &[Candidate]) -> Option<Proposal> {
    let named = |r: Role| found.iter().find(|c| c.role == Some(r));
    let free = |c: &&Candidate| c.role.is_none();
    let main = named(Role::Main).or_else(|| found.iter().filter(free).find(|c| c.color.chroma() >= 0.12))?;
    let accent = named(Role::Accent).or_else(|| found.iter().filter(free).find(|c| c.color.chroma() >= 0.12 && c.color.distance(main.color) > 90.));
    let background = named(Role::Background).or_else(|| found.iter().filter(free).find(|c| c.color.luminance() > 0.75 && c.color != main.color));
    Some(Proposal {
        brand: Brand {
            main: main.color,
            accent: accent.map_or_else(|| made_accent(main.color), |c| c.color),
            background: background.map_or_else(|| made_background(main.color), |c| c.color),
        },
        sources: [main.source, accent.map_or(Source::Made, |c| c.source), background.map_or(Source::Made, |c| c.source)],
    })
}

/// A lighter shade of the main colour: a second hue nobody chose would be an invention.
fn made_accent(main: Rgb) -> Rgb {
    let (h, s, l) = main.hsl();
    Rgb::from_hsl(h, s.min(0.75), if l < 0.45 { l + 0.25 } else { l - 0.2 })
}

fn made_background(main: Rgb) -> Rgb {
    Rgb(0xfb, 0xfb, 0xf9).mix(main, 0.05)
}

/// One mode's colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tones {
    pub window: Rgb,
    pub surface: Rgb,
    pub subtle: Rgb,
    pub line: Rgb,
    pub text: Rgb,
    pub text2: Rgb,
    pub text3: Rgb,
    pub accent: Rgb,
    pub on_accent: Rgb,
    pub marker: Rgb,
    pub selection: Rgb,
    pub danger: Rgb,
}

/// A colour that was changed so that it can be read, or seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fix {
    pub role: Role,
    pub dark_mode: bool,
    pub from: Rgb,
    pub to: Rgb,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Theme {
    pub light: Tones,
    pub dark: Tones,
    pub fixes: Vec<Fix>,
}

const TEXT: f64 = 4.5;
const SHAPE: f64 = 3.;

pub fn build(b: Brand) -> Theme {
    let mut fixes = Vec::new();
    let light = tones(b, false, &mut fixes);
    let dark = tones(b, true, &mut fixes);
    Theme { light, dark, fixes }
}

fn tones(b: Brand, dark: bool, fixes: &mut Vec<Fix>) -> Tones {
    let (h, s, _) = b.main.hsl();
    let bg_lum = b.background.luminance();
    // (a middle background leaves no room for readable text on it: it is brought to a light tint, and a dark one to a deep shade)
    let (window, surface, ink) = if dark {
        let window = if bg_lum < 0.03 { b.background } else { Rgb::from_hsl(h, s.min(0.4), 0.075) };
        (window, window.mix(WHITE, 0.06), Rgb(0xf6, 0xf5, 0xf1))
    } else {
        let (bh, bs, _) = b.background.hsl();
        let window = if bg_lum > 0.8 { b.background } else if bg_lum > 0.1 { Rgb::from_hsl(bh, bs.min(0.6), 0.95) } else { made_background(b.main) };
        if window != b.background && bg_lum > 0.1 {
            fixes.push(Fix { role: Role::Background, dark_mode: false, from: b.background, to: window });
        }
        (window, window.mix(Rgb(0xff, 0xff, 0xfd), 0.75), Rgb::from_hsl(h, s.min(0.45), 0.12))
    };
    let tint = |k: f64| window.mix(if dark { ink } else { b.main }, k);
    let selection = if dark { surface.mix(readable(b.main, &[surface], SHAPE), 0.28) } else { tint(0.14) };
    let on = [window, surface, selection];
    let text = readable(ink, &on, TEXT);
    let accent = readable(b.main, &[surface, window], TEXT);
    // text on a button of the accent: near white or near black, whichever reads better; the accent itself moves when neither does
    let near = [Rgb(0xff, 0xfe, 0xfb), Rgb(0x0c, 0x12, 0x17)];
    let (mut accent, mut on_accent) = (accent, near[0]);
    for _ in 0..40 {
        on_accent = if contrast(near[0], accent) >= contrast(near[1], accent) { near[0] } else { near[1] };
        if contrast(on_accent, accent) >= TEXT {
            break;
        }
        accent = accent.mix(if dark { WHITE } else { Rgb(0, 0, 0) }, 0.04);
    }
    let marker = readable(b.accent, &[surface, window], SHAPE);
    if accent != b.main {
        fixes.push(Fix { role: Role::Main, dark_mode: dark, from: b.main, to: accent });
    }
    if marker != b.accent {
        fixes.push(Fix { role: Role::Accent, dark_mode: dark, from: b.accent, to: marker });
    }
    Tones {
        window,
        surface,
        subtle: tint(if dark { 0.13 } else { 0.07 }),
        line: tint(if dark { 0.18 } else { 0.13 }),
        text,
        text2: readable(text.mix(window, 0.28), &on, TEXT),
        text3: readable(text.mix(window, 0.4), &[window, surface], TEXT),
        accent,
        on_accent,
        marker,
        selection,
        danger: readable(if dark { Rgb(0xee, 0x91, 0x84) } else { Rgb(0xa9, 0x32, 0x26) }, &[window, surface], TEXT),
    }
}

/// Every pair that is read or must be seen, with its contrast and what it needs.
pub fn check(t: &Tones) -> Vec<(&'static str, f64, f64)> {
    [
        ("text on window", t.text, t.window, TEXT),
        ("text on surface", t.text, t.surface, TEXT),
        ("text on selection", t.text, t.selection, TEXT),
        ("second text on window", t.text2, t.window, TEXT),
        ("second text on surface", t.text2, t.surface, TEXT),
        ("second text on selection", t.text2, t.selection, TEXT),
        ("third text on surface", t.text3, t.surface, TEXT),
        ("accent on surface", t.accent, t.surface, TEXT),
        ("text on accent", t.on_accent, t.accent, TEXT),
        ("danger on surface", t.danger, t.surface, TEXT),
        ("marker on surface", t.marker, t.surface, SHAPE),
    ]
    .map(|(name, a, b, need)| (name, contrast(a, b), need))
    .to_vec()
}

pub fn all_readable(t: &Theme) -> bool {
    [&t.light, &t.dark].into_iter().flat_map(check).all(|(_, got, need)| got >= need)
}

/// The theme as the files window reads it (`themes/<name>/theme.toml`), with the font of Qomra's own theme.
pub fn to_toml(t: &Theme) -> String {
    let mut out = String::from("# A company theme made in Qomra.\nfont = \"Readex Pro\"\n");
    for (part, c) in [("dark", &t.dark), ("light", &t.light)] {
        out.push_str(&format!("\n[{part}]\n"));
        let mut put = |keys: &[&str], c: String| keys.iter().for_each(|k| out.push_str(&format!("{k} = \"{c}\"\n")));
        put(&["window_bg", "titlebar_bg", "sidebar_bg"], c.window.to_string());
        put(&["content_bg", "address_bar_bg", "card_bg", "bar_bg", "tile_bg", "tab_active"], c.surface.to_string());
        put(&["tile_hover"], c.subtle.to_string());
        put(&["border", "divider"], c.line.to_string());
        put(&["text"], c.text.to_string());
        put(&["text_secondary"], c.text2.to_string());
        put(&["text_tertiary"], c.text3.to_string());
        put(&["accent"], c.accent.to_string());
        put(&["accent_text"], c.on_accent.to_string());
        // (5 and 9 percent of the text's colour)
        put(&["hover"], format!("{}0d", c.text));
        put(&["pressed"], format!("{}17", c.text));
        put(&["selection"], c.selection.to_string());
        put(&["selection_border"], c.marker.to_string());
        put(&["danger"], c.danger.to_string());
    }
    out
}

/// The folder a company theme is saved in: ASCII, for the list of themes ("company-" and a number of the name's letters, so that an
/// Arabic name gets one too). The same name always gives the same folder: saving again replaces it.
pub fn folder_name(name: &str) -> String {
    let hash = name.trim().chars().flat_map(char::to_lowercase).fold(0xcbf2_9ce4_8422_2325u64, |h, c| (h ^ u64::from(c as u32)).wrapping_mul(0x100_0000_01b3));
    format!("company-{:08x}", (hash ^ (hash >> 32)) as u32)
}

/// Its icon pack's folder. (No dash: the files window takes "name-dark" for a variant of "name".)
pub fn pack_name(name: &str) -> String {
    folder_name(name).replace("company-", "Qomra Company ")
}

/// A name for the theme, or `None`: 1 to 60 characters, no control characters or line breaks.
pub fn clean_name(name: &str) -> Option<String> {
    let n = name.trim();
    let hidden = |c: char| c.is_control() || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}');
    (!n.is_empty() && n.chars().count() <= 60 && !n.chars().any(hidden)).then(|| n.to_string())
}

/// A brand's colours in a saved file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Codes {
    pub main: String,
    pub accent: String,
    pub background: String,
}

impl From<Brand> for Codes {
    fn from(b: Brand) -> Codes {
        Codes { main: b.main.to_string(), accent: b.accent.to_string(), background: b.background.to_string() }
    }
}

impl Codes {
    pub fn brand(&self) -> Option<Brand> {
        Some(Brand { main: Rgb::parse(&self.main)?, accent: Rgb::parse(&self.accent)?, background: Rgb::parse(&self.background)? })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(hex: &str, role: Option<Role>) -> Candidate {
        Candidate { color: Rgb::parse(hex).unwrap(), source: Source::Logo, role }
    }

    #[test]
    fn every_theme_is_readable_whatever_the_colours() {
        let steps = [0u8, 60, 128, 200, 255];
        let mut n = 0;
        for r in steps {
            for g in steps {
                for b in steps {
                    for (accent, background) in [(Rgb(b, r, g), WHITE), (Rgb(255, 255, 0), Rgb(g, b, r)), (Rgb(r, g, b), Rgb(r, g, b))] {
                        let brand = Brand { main: Rgb(r, g, b), accent, background };
                        let t = build(brand);
                        for (mode, tones) in [("light", &t.light), ("dark", &t.dark)] {
                            for (pair, got, need) in check(tones) {
                                assert!(got >= need, "{brand:?} {mode}: {pair} is {got:.2}, needs {need}");
                            }
                        }
                        assert!(t.light.window.luminance() > t.dark.window.luminance());
                        n += 1;
                    }
                }
            }
        }
        assert_eq!(n, 375);
        assert!(READY.iter().all(|b| all_readable(&build(*b))));
    }

    #[test]
    fn a_change_of_a_brand_colour_is_told() {
        let t = build(READY[0]);
        assert_eq!(t.light.accent, READY[0].main, "a readable main colour is used as it is");
        assert_eq!(t.light.window, READY[0].background);
        let gold = t.fixes.iter().find(|f| f.role == Role::Accent && !f.dark_mode).expect("the gold is too light for a light surface");
        assert_eq!((gold.from, gold.to), (READY[0].accent, t.light.marker));
        assert!(gold.to.luminance() < gold.from.luminance());
        assert!(t.fixes.iter().any(|f| f.role == Role::Main && f.dark_mode));
    }

    #[test]
    fn three_colours_out_of_what_was_found() {
        let p = propose(&[c("#1f6b4a", None), c("#22704d", None), c("#e0b050", None), c("#f4efe4", None)]).unwrap();
        assert_eq!([p.brand.main, p.brand.accent, p.brand.background].map(|c| c.to_string()), ["#1f6b4a", "#e0b050", "#f4efe4"]);
        let p = propose(&[c("#e0b050", Some(Role::Accent)), c("#111111", Some(Role::Main))]).unwrap();
        assert_eq!(p.brand.main.to_string(), "#111111", "named: also a black");
        let p = propose(&[c("#1f6b4a", None)]).unwrap();
        assert_eq!(p.sources, [Source::Logo, Source::Made, Source::Made]);
        assert_eq!(propose(&[c("#ffffff", None), c("#222222", None)]), None, "no clear colours");
        assert_eq!(propose(&[]), None);
    }

    #[test]
    fn the_file_has_every_key_in_both_modes() {
        let toml = to_toml(&build(READY[1]));
        let (dark, light) = toml.split_once("[light]").unwrap();
        for key in ["window_bg", "content_bg", "address_bar_bg", "text", "text_secondary", "text_tertiary", "accent", "accent_text", "hover", "selection", "selection_border", "danger"] {
            let line = format!("\n{key} = \"#");
            assert!(dark.contains(&line) && light.contains(&line), "{key}");
        }
        assert!(light.contains("accent = \"#0b5a8f\""));
    }

    #[test]
    fn names() {
        assert_eq!(folder_name("شركة النور"), folder_name(" شركة النور "));
        assert_ne!(folder_name("شركة النور"), folder_name("شركة الأمل"));
        assert!(folder_name("a/../b").bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
        assert_eq!(clean_name("  Acme  "), Some("Acme".into()));
        assert_eq!(clean_name("a\nb"), None);
        assert_eq!(clean_name("\u{202E}gnp"), None);
        assert_eq!(clean_name(&"x".repeat(61)), None);
        assert_eq!(clean_name("  "), None);
    }
}
