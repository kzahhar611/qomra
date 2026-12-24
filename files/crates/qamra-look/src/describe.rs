//! Colours in a text: codes (HEX, RGB, CMYK) and names, in Arabic and English, and which of them is meant as the main one.

use crate::color::Rgb;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Main,
    Accent,
    Background,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mention {
    pub color: Rgb,
    /// The words beside it say what it is for.
    pub role: Option<Role>,
    /// Written as a code, not as a name.
    pub code: bool,
}

/// Colour names and the shade taken for each. A name is a wide word: the page shows the shade and the user changes it.
const NAMES: &[(&str, u32)] = &[
    ("dark blue", 0x1b365d), ("navy blue", 0x14284b), ("navy", 0x14284b), ("sky blue", 0x5bb4e5), ("royal blue", 0x2a52be), ("light blue", 0x8ec7ea), ("blue", 0x1f5fae),
    ("dark green", 0x14532d), ("light green", 0x8fce9b), ("olive", 0x6b7a2a), ("emerald", 0x0f8a5f), ("green", 0x1f7a4d), ("turquoise", 0x1fa7a0), ("teal", 0x0f7285),
    ("burgundy", 0x6d1a36), ("maroon", 0x7b1e2e), ("dark red", 0x8b1a1a), ("red", 0xc0392b), ("coral", 0xff7a59), ("orange", 0xe67e22), ("golden", 0xd9a441), ("gold", 0xd9a441),
    ("yellow", 0xf2c230), ("beige", 0xe8dcc4), ("sand", 0xd8c3a5), ("cream", 0xf7f1e3), ("brown", 0x7a4b2a), ("purple", 0x6a3fa0), ("violet", 0x7f4fc9), ("pink", 0xe07a9f),
    ("magenta", 0xc2308f), ("silver", 0xb8bfc6), ("dark grey", 0x3f474f), ("dark gray", 0x3f474f), ("grey", 0x7d8790), ("gray", 0x7d8790), ("charcoal", 0x2b3138), ("black", 0x14171a), ("white", 0xfcfcfa),
    ("ازرق غامق", 0x1b365d), ("ازرق داكن", 0x1b365d), ("ازرق فاتح", 0x8ec7ea), ("كحلي", 0x14284b), ("سماوي", 0x5bb4e5), ("ازرق", 0x1f5fae), ("زرقاء", 0x1f5fae),
    ("اخضر غامق", 0x14532d), ("اخضر داكن", 0x14532d), ("اخضر فاتح", 0x8fce9b), ("زيتي", 0x6b7a2a), ("زيتوني", 0x6b7a2a), ("زمردي", 0x0f8a5f), ("اخضر", 0x1f7a4d), ("خضراء", 0x1f7a4d),
    ("تركواز", 0x1fa7a0), ("فيروزي", 0x1fa7a0), ("بترولي", 0x0f7285), ("عنابي", 0x6d1a36), ("نبيتي", 0x7b1e2e), ("خمري", 0x7b1e2e), ("احمر", 0xc0392b), ("حمراء", 0xc0392b),
    ("مرجاني", 0xff7a59), ("برتقالي", 0xe67e22), ("ذهبي", 0xd9a441), ("دهبي", 0xd9a441), ("اصفر", 0xf2c230), ("صفراء", 0xf2c230), ("بيج", 0xe8dcc4), ("رملي", 0xd8c3a5), ("كريمي", 0xf7f1e3),
    ("بني", 0x7a4b2a), ("بنفسجي", 0x6a3fa0), ("موف", 0x7f4fc9), ("وردي", 0xe07a9f), ("بمبي", 0xe07a9f), ("فوشيا", 0xc2308f), ("فضي", 0xb8bfc6), ("رمادي غامق", 0x3f474f), ("رمادي", 0x7d8790),
    ("رصاصي", 0x7d8790), ("فحمي", 0x2b3138), ("اسود", 0x14171a), ("سوداء", 0x14171a), ("ابيض", 0xfcfcfa), ("بيضاء", 0xfcfcfa),
];

const ROLES: &[(&str, Role)] = &[
    ("primary", Role::Main), ("main", Role::Main), ("brand color", Role::Main), ("brand colour", Role::Main), ("اساسي", Role::Main), ("رئيسي", Role::Main), ("اساسى", Role::Main), ("رئيسى", Role::Main),
    ("accent", Role::Accent), ("secondary", Role::Accent), ("highlight", Role::Accent), ("مميز", Role::Accent), ("ثانوي", Role::Accent), ("ثانوى", Role::Accent), ("تاني", Role::Accent),
    ("background", Role::Background), ("backdrop", Role::Background), ("خلفية", Role::Background), ("خلفيه", Role::Background), ("ارضية", Role::Background),
];

/// Small letters, Arabic without vowel signs, one form of alef, and Latin digits.
fn fold(text: &str) -> Vec<char> {
    text.chars()
        .filter(|c| !('\u{64B}'..='\u{652}').contains(c) && *c != 'ـ' && !matches!(*c, '\u{200E}' | '\u{200F}' | '\u{2066}'..='\u{2069}'))
        .map(|c| match c {
            'أ' | 'إ' | 'آ' => 'ا',
            '٠'..='٩' => char::from(b'0' + (c as u32 - '٠' as u32) as u8),
            '٪' => '%',
            '٫' => '.',
            '،' | '؛' => ',',
            c => c.to_lowercase().next().unwrap_or(c),
        })
        .collect()
}

fn starts(t: &[char], at: usize, w: &str) -> Option<usize> {
    let n = w.chars().count();
    (t.len() >= at + n && t[at..at + n].iter().copied().eq(w.chars())).then_some(at + n)
}

/// Up to `n` numbers from `at`: digits with a dot, set apart by blanks, commas, slashes, a percent sign, a bracket, or the channel's letter.
fn numbers(t: &[char], mut at: usize, n: usize, letters: &str) -> Option<(Vec<f64>, usize)> {
    let mut out = Vec::new();
    while out.len() < n {
        let mut skipped = 0;
        while at < t.len() && !t[at].is_ascii_digit() {
            if !(t[at].is_whitespace() || ",/%():=-;|".contains(t[at]) || letters.contains(t[at])) || skipped > 6 {
                return None;
            }
            at += 1;
            skipped += 1;
        }
        let from = at;
        while at < t.len() && (t[at].is_ascii_digit() || (t[at] == '.' && t.get(at + 1).is_some_and(char::is_ascii_digit))) {
            at += 1;
        }
        out.push(t[from..at].iter().collect::<String>().parse().ok()?);
        if at >= t.len() && out.len() < n {
            return None;
        }
    }
    Some((out, at))
}

/// Every colour the text names, in its order; the same colour once. At most `most`.
pub fn colors(text: &str, most: usize) -> Vec<Mention> {
    let t = fold(text);
    let mut out: Vec<Mention> = Vec::new();
    let mut role: Option<(Role, usize)> = None;
    let mut at = 0;
    while at < t.len() && out.len() < most {
        let word_start = at == 0 || !t[at - 1].is_alphanumeric();
        let mut found = None;
        if t[at] == '#' {
            let n = t[at + 1..].iter().take_while(|c| c.is_ascii_hexdigit()).count();
            let hex: String = t[at + 1..at + 1 + n].iter().collect();
            // (#RRGGBBAA of design tools: the colour without its transparency)
            found = Rgb::parse(if n == 8 { &hex[..6] } else { &hex }).map(|c| (c, at + 1 + n, true));
        } else if word_start {
            if let Some((v, end)) = starts(&t, at, "rgba").or_else(|| starts(&t, at, "rgb")).and_then(|e| numbers(&t, e, 3, "rgb"))
                && v.iter().all(|v| *v <= 255.)
            {
                found = Some((Rgb(v[0].round() as u8, v[1].round() as u8, v[2].round() as u8), end, true));
            } else if let Some((v, end)) = starts(&t, at, "cmyk").and_then(|e| numbers(&t, e, 4, "cmyk"))
                && v.iter().all(|v| *v <= 100.)
            {
                found = Some((Rgb::from_cmyk(v[0], v[1], v[2], v[3]), end, true));
            } else if t[at].is_ascii_hexdigit() {
                // six signs without '#': a code only when it is a word of its own with a digit in it ("1f6b4a", not "facade")
                let n = t[at..].iter().take_while(|c| c.is_alphanumeric()).count();
                let w: String = t[at..at + n].iter().collect();
                let after_hex = t[..at].iter().rev().skip_while(|c| !c.is_alphanumeric()).take(3).collect::<String>() == "xeh";
                if n == 6 && w.bytes().all(|b| b.is_ascii_hexdigit()) && (after_hex || (w.bytes().any(|b| b.is_ascii_digit()) && w.bytes().any(|b| b.is_ascii_alphabetic()))) {
                    found = Rgb::parse(&w).map(|c| (c, at + n, true));
                }
            }
            if found.is_none() {
                // ("ال", "و", "ب" and "ل" are written on the word itself)
                let bare = ["وال", "بال", "ال", "لل", "و", "ب", ""].iter().find_map(|p| {
                    let from = starts(&t, at, p)?;
                    NAMES.iter().filter_map(|(w, c)| starts(&t, from, w).filter(|e| t.get(*e).is_none_or(|c| !c.is_alphabetic())).map(|e| (*c, e))).max_by_key(|(_, e)| *e)
                });
                found = bare.map(|(c, e)| (Rgb((c >> 16) as u8, (c >> 8) as u8, c as u8), e, false));
            }
            if found.is_none() {
                for p in ["وال", "ال", "لل", ""] {
                    if let Some((r, e)) = starts(&t, at, p).and_then(|from| ROLES.iter().find_map(|(w, r)| starts(&t, from, w).map(|e| (*r, e)))) {
                        // "#1f6b4a (primary)": the word after a colour that has none belongs to it, unless a colour follows it at once
                        let next_is_color = t[e..].iter().find(|c| !c.is_whitespace()).is_some_and(|c| matches!(c, ':' | '=' | '#'));
                        match out.last_mut() {
                            Some(m) if m.role.is_none() && !next_is_color && role.is_none() && t[..at].iter().rev().take_while(|c| !c.is_alphanumeric()).all(|c| *c != '\n' && *c != ',') => m.role = Some(r),
                            _ => role = Some((r, e)),
                        }
                        at = e;
                        break;
                    }
                }
            }
        }
        match found {
            Some((color, end, code)) => {
                // (the word counts for the first colour after it, when that is near)
                let r = role.take().filter(|(_, e)| at - e < 40).map(|(r, _)| r);
                match out.iter_mut().find(|m| m.color == color) {
                    Some(m) => m.role = m.role.or(r),
                    None => out.push(Mention { color, role: r, code }),
                }
                at = end.max(at + 1);
            }
            None => at += 1,
        }
    }
    // a text with codes says what it means: a name beside them ("the green #1f6b4a") only repeats one
    if out.iter().any(|m| m.code) {
        out.retain(|m| m.code);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hexes(s: &str) -> Vec<String> {
        colors(s, 20).iter().map(|m| m.color.to_string()).collect()
    }

    #[test]
    fn codes_in_every_form() {
        assert_eq!(hexes("Green #1F6B4A, gold #E0B050 and #FFF."), ["#1f6b4a", "#e0b050", "#ffffff"]);
        assert_eq!(hexes("rgb(31, 107, 74) then RGB: 224 / 176 / 80"), ["#1f6b4a", "#e0b050"]);
        assert_eq!(hexes("R:31"), Vec::<String>::new());
        assert_eq!(hexes("RGB R31 G107 B74"), ["#1f6b4a"]);
        assert_eq!(hexes("CMYK 100 0 0 0"), ["#00ffff"]);
        assert_eq!(hexes("C M Y K: none, cmyk(0%, 100%, 100%, 0%)"), ["#ff0000"]);
        assert_eq!(hexes("HEX 1f6b4a, code 123456"), ["#1f6b4a"], "a bare number is not a colour");
        assert_eq!(hexes("hex: 123456"), ["#123456"]);
        assert_eq!(hexes("#1f6b4aff"), ["#1f6b4a"]);
        assert_eq!(hexes("rgb(300, 1, 1) #12 #zzz the facade"), Vec::<String>::new());
    }

    #[test]
    fn arabic_text_and_digits() {
        assert_eq!(hexes("اللون الأساسي ‎#1F6B4A‎ والمميز ‎#E0B050‎"), ["#1f6b4a", "#e0b050"]);
        assert_eq!(hexes("rgb(٣١، ١٠٧، ٧٤)"), ["#1f6b4a"]);
        assert_eq!(hexes("شركتنا كحلي ودهبي"), ["#14284b", "#d9a441"]);
        assert_eq!(hexes("الأزرق الغامق مع الأبيض"), ["#1f5fae", "#fcfcfa"]);
        assert_eq!(hexes("أخضرَ غامق وبيج"), ["#14532d", "#e8dcc4"]);
    }

    #[test]
    fn names_are_whole_words_and_the_longest_wins() {
        assert_eq!(hexes("dark blue with gold"), ["#1b365d", "#d9a441"]);
        assert_eq!(hexes("a reduced credit, goldsmith, بنيان"), Vec::<String>::new());
        assert_eq!(hexes("our green is #1f6b4a"), ["#1f6b4a"], "the code says which green");
    }

    #[test]
    fn the_words_beside_a_colour_give_its_role() {
        let m = colors("Primary: #1f6b4a\nAccent: #e0b050\nBackground: #f4efe4", 9);
        assert_eq!(m.iter().map(|m| m.role).collect::<Vec<_>>(), [Some(Role::Main), Some(Role::Accent), Some(Role::Background)]);
        let m = colors("خلفية بيج، والأساسي عنابي", 9);
        assert_eq!(m.iter().map(|m| m.role).collect::<Vec<_>>(), [Some(Role::Background), Some(Role::Main)]);
        let m = colors("#1f6b4a (primary), #e0b050 (accent)", 9);
        assert_eq!(m.iter().map(|m| m.role).collect::<Vec<_>>(), [Some(Role::Main), Some(Role::Accent)]);
        assert_eq!(colors("#1f6b4a", 9)[0].role, None);
    }

    #[test]
    fn the_same_colour_is_listed_once_and_the_list_ends() {
        assert_eq!(hexes("#1f6b4a #1F6B4A 1f6b4a"), ["#1f6b4a"]);
        assert_eq!(colors(&(0..99).map(|i| format!("#0000{i:02} ")).collect::<String>(), 8).len(), 8);
        assert!(colors("", 8).is_empty());
    }
}
