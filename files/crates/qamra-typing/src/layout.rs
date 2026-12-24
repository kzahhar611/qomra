//! Keyboard layouts as tables: the key and what it types. Text typed on one layout becomes what the same keys type on another.

use std::collections::HashMap;

/// One key with the keys held beside it. `state`: bit 0 Shift, bit 1 AltGr.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub scan: u8,
    pub state: u8,
}

pub const SHIFT: u8 = 1;
pub const ALTGR: u8 = 2;

/// The keys that type characters: the four rows, the extra key of European keyboards, and the space bar (set 1 scan codes).
pub const SCANS: [u8; 49] = [
    0x29, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, 0x0C, 0x0D, // ` 1 .. =
    0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x1B, // q .. ]
    0x1E, 0x1F, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x2B, // a .. ' \
    0x2C, 0x2D, 0x2E, 0x2F, 0x30, 0x31, 0x32, 0x33, 0x34, 0x35, // z .. /
    0x56, 0x39,
];

pub const LANG_ENGLISH_US: u16 = 0x0409;
pub const LANG_ARABIC: u16 = 0x0401;
/// The ids Windows gives the two built-in tables' layouts.
pub const ID_US: u32 = 0x0409_0409;
pub const ID_ARABIC_101: u32 = 0x0401_0401;

#[derive(Clone, Debug)]
pub struct Layout {
    /// The low half of Windows' handle for it: the same on every PC for an ordinary layout.
    pub id: u32,
    pub lang: u16,
    pub name: String,
    /// Its language, as Windows names it for the user.
    pub language: String,
    types: HashMap<Key, String>,
    typed_by: HashMap<String, Key>,
}

impl Layout {
    /// A layout from what each key types. Of two keys that type the same, the plainer one (no Shift, no AltGr) is meant.
    pub fn build(id: u32, lang: u16, name: String, types_what: impl Fn(Key) -> Option<String>) -> Layout {
        let (mut types, mut typed_by) = (HashMap::new(), HashMap::new());
        for state in 0..4 {
            for scan in SCANS {
                let key = Key { scan, state };
                if let Some(s) = types_what(key).filter(|s| !s.is_empty() && !s.chars().any(char::is_control)) {
                    typed_by.entry(s.clone()).or_insert(key);
                    types.insert(key, s);
                }
            }
        }
        Layout { id, lang, name, language: String::new(), types, typed_by }
    }

    /// The key types characters at all (an input method's layout has no table of its own).
    pub fn usable(&self) -> bool {
        self.types.len() > 20
    }

    fn knows(&self, c: char) -> bool {
        self.typed_by.contains_key(c.encode_utf8(&mut [0; 4]) as &str)
    }

    /// The longest piece at the start of `s` that one key press types ("لا" is one key), and that key.
    fn first_key<'a>(&self, s: &'a str) -> Option<(&'a str, Key)> {
        let mut ends: Vec<usize> = s.char_indices().map(|(i, c)| i + c.len_utf8()).take(3).collect();
        while let Some(end) = ends.pop() {
            if let Some(k) = self.typed_by.get(&s[..end]) {
                return Some((&s[..end], *k));
            }
        }
        None
    }

    /// US English, for tests and for the try-it box of a PC without it.
    pub fn us() -> Layout {
        from_rows(ID_US, LANG_ENGLISH_US, "US", US)
    }

    /// Arabic (101), the common one.
    pub fn arabic_101() -> Layout {
        from_rows(ID_ARABIC_101, LANG_ARABIC, "Arabic (101)", ARABIC_101)
    }
}

/// The rows of a built-in table in the order of [`SCANS`] without the last two keys: plain, then with Shift.
type Rows = [[&'static str; 47]; 2];

const US: Rows = [
    [
        "`", "1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "-", "=", "q", "w", "e", "r", "t", "y", "u", "i", "o", "p", "[", "]", "a", "s", "d", "f", "g", "h", "j", "k", "l",
        ";", "'", "\\", "z", "x", "c", "v", "b", "n", "m", ",", ".", "/",
    ],
    [
        "~", "!", "@", "#", "$", "%", "^", "&", "*", "(", ")", "_", "+", "Q", "W", "E", "R", "T", "Y", "U", "I", "O", "P", "{", "}", "A", "S", "D", "F", "G", "H", "J", "K", "L",
        ":", "\"", "|", "Z", "X", "C", "V", "B", "N", "M", "<", ">", "?",
    ],
];

const ARABIC_101: Rows = [
    [
        "ذ", "1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "-", "=", "ض", "ص", "ث", "ق", "ف", "غ", "ع", "ه", "خ", "ح", "ج", "د", "ش", "س", "ي", "ب", "ل", "ا", "ت", "ن", "م",
        "ك", "ط", "\\", "ئ", "ء", "ؤ", "ر", "لا", "ى", "ة", "و", "ز", "ظ",
    ],
    [
        "\u{651}", "!", "@", "#", "$", "%", "^", "&", "*", ")", "(", "_", "+", "\u{64E}", "\u{64B}", "\u{64F}", "\u{64C}", "لإ", "إ", "‘", "÷", "×", "؛", "<", ">", "\u{650}",
        "\u{64D}", "]", "[", "لأ", "أ", "ـ", "،", "/", ":", "\"", "|", "~", "\u{652}", "}", "{", "لآ", "آ", "’", ",", ".", "؟",
    ],
];

fn from_rows(id: u32, lang: u16, name: &str, rows: Rows) -> Layout {
    Layout::build(id, lang, name.into(), |k| match (k.scan, k.state) {
        (0x39, 0 | SHIFT) => Some(" ".into()),
        (scan, state @ (0 | SHIFT)) => {
            let at = SCANS.iter().position(|&s| s == scan)?;
            rows[state as usize].get(at).map(|s| s.to_string())
        }
        _ => None,
    })
}

/// A letter, or a mark written on one (the Arabic vowel signs): it tells which language a text is in. Digits, signs and spaces do not.
fn is_letter(c: char) -> bool {
    c.is_alphabetic() || ('\u{64B}'..='\u{65F}').contains(&c) || c == '\u{670}'
}

/// The joined lam-alef characters some programs write, as the two letters the key types.
fn unjoined(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\u{FEF5}' | '\u{FEF6}' => out.push_str("لآ"),
            '\u{FEF7}' | '\u{FEF8}' => out.push_str("لأ"),
            '\u{FEF9}' | '\u{FEFA}' => out.push_str("لإ"),
            '\u{FEFB}' | '\u{FEFC}' => out.push_str("لا"),
            c => out.push(c),
        }
    }
    out
}

/// `text`, typed on `from`, as the same keys type it on `to`. What `from` cannot have typed stays as it is, and so does a word that is
/// already in `to`'s language. Line breaks and tabs stay.
///
/// Capital letters count as typed with Shift. A text of nothing but capitals was typed with Caps Lock.
pub fn convert(text: &str, from: &Layout, to: &Layout) -> String {
    let text = unjoined(text);
    let cased: Vec<char> = text.chars().filter(|c| is_letter(*c) && from.knows(*c) && (c.is_uppercase() || c.is_lowercase())).collect();
    let caps = cased.len() > 1 && cased.iter().all(|c| c.is_uppercase());
    let text = if caps { text.chars().map(|c| if from.knows(c) && c.is_uppercase() { c.to_lowercase().next().unwrap_or(c) } else { c }).collect() } else { text };

    let done = |c: char| is_letter(c) && to.knows(c) && !from.knows(c);
    let open = |c: char| is_letter(c) && from.knows(c);
    // (signs beside a word belong to its language: the comma of an Arabic word in a mixed text is not the letter of the comma's key)
    let mut kept_so_far: Option<bool> = None;
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while !rest.is_empty() {
        let gap = rest.find(|c: char| !c.is_whitespace()).unwrap_or(rest.len());
        out.push_str(&rest[..gap]);
        rest = &rest[gap..];
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let (word, after) = rest.split_at(end);
        rest = after;
        if word.is_empty() {
            continue;
        }
        let first = |s: &str| s.chars().find_map(|c| if done(c) { Some(true) } else if open(c) { Some(false) } else { None });
        let mut keep = first(word).or(kept_so_far).or_else(|| first(rest)).unwrap_or(false);
        let mut w = word;
        while let Some(c) = w.chars().next() {
            if done(c) {
                keep = true;
            } else if open(c) {
                keep = false;
            }
            match from.first_key(w).filter(|_| !keep) {
                Some((piece, key)) => {
                    out.push_str(to.types.get(&key).map_or(piece, |s| s.as_str()));
                    w = &w[piece.len()..];
                }
                None => {
                    out.push(c);
                    w = &w[c.len_utf8()..];
                }
            }
        }
        kept_so_far = Some(keep);
    }
    out
}

/// How many letters of `text` only `a` types, and only `b`.
fn letters_of(text: &str, a: &Layout, b: &Layout) -> (usize, usize) {
    let text = unjoined(text);
    text.chars().filter(|c| is_letter(*c)).fold((0, 0), |(x, y), c| match (a.knows(c), b.knows(c)) {
        (true, false) => (x + 1, y),
        (false, true) => (x, y + 1),
        _ => (x, y),
    })
}

/// One shortcut for two layouts: whether the text was typed on `a`. When the letters do not say it (two Latin layouts, or no
/// letters), it was typed on the layout that is on now.
pub fn typed_on_first(text: &str, a: &Layout, b: &Layout, current: Option<u32>) -> bool {
    let (x, y) = letters_of(text, a, b);
    if x != y { x > y } else { current != Some(b.id) }
}

/// A shortcut for one language: the layout among `all` the text was most likely typed on.
pub fn source_for<'a>(text: &str, to: &Layout, all: &'a [Layout], current: Option<u32>) -> Option<&'a Layout> {
    all.iter().filter(|l| l.id != to.id).max_by_key(|l| {
        let (x, _) = letters_of(text, l, to);
        // (max_by_key takes the last of equals: the one in use, then the user's order)
        (x, current == Some(l.id), std::cmp::Reverse(all.iter().position(|o| o.id == l.id)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to_ar(s: &str) -> String {
        convert(s, &Layout::us(), &Layout::arabic_101())
    }
    fn to_en(s: &str) -> String {
        convert(s, &Layout::arabic_101(), &Layout::us())
    }

    #[test]
    fn real_sentences_typed_with_the_keyboard_on_english() {
        for (typed, meant) in [
            ("hgsghl ugd;l", "السلام عليكم"),
            ("hgsghl ugd;l ,vplm hggi ,fv;hji", "السلام عليكم ورحمة الله وبركاته"),
            ("lvpfh", "مرحبا"),
            ("lsgsg", "مسلسل"),
            ("wfhp hgodv", "صباح الخير"),
            ("a;vh gd;l ugn hgjuh,k", "شكرا ليكم على التعاون"),
            ("hgh[jlhu f;vm hgshum 10", "الاجتماع بكرة الساعة 10"),
        ] {
            assert_eq!(to_ar(typed), meant);
            // ("لا" is one key as well as two: the way back may name the other one, which types the same)
            assert_eq!(to_ar(&to_en(meant)), meant, "and back");
            assert_eq!(to_en(meant), typed.replace("gh", "b"));
        }
    }

    #[test]
    fn real_sentences_typed_with_the_keyboard_on_arabic() {
        for (typed, meant) in [
            ("اثممخ صخقمي", "hello world"),
            ("حمثشسث سثىي ةث فاث قثحخقف", "please send me the report"),
            ("فاشىن غخع", "thank you"),
            ("صث صهمم ةثثف شف 10:30 فخةخققخص", "we will meet at 10:30 tomorrow"),
        ] {
            assert_eq!(to_en(typed), meant);
            assert_eq!(to_ar(meant), typed, "and back");
        }
    }

    #[test]
    fn shift_letters_and_vowel_signs() {
        assert_eq!(to_ar("Hpl]"), "أحمد");
        assert_eq!(to_ar("Ysghl"), "إسلام");
        assert_eq!(to_ar("Nlkm"), "آمنة");
        assert_eq!(to_ar("lEpQl~Q]R"), "م\u{64F}ح\u{64E}م\u{651}\u{64E}د\u{64C}");
        assert_eq!(to_en("م\u{64F}ح\u{64E}م\u{651}\u{64E}د\u{64C}"), "lEpQl~Q]R");
        assert_eq!(to_ar("QWERASX"), to_ar("qwerasx"), "a text of capitals only was typed with Caps Lock");
        assert_eq!(to_ar("HGSGHL UGD;L"), "السلام عليكم");
        assert_eq!(to_ar("H"), "أ", "one capital is Shift");
    }

    #[test]
    fn lam_alef_is_one_key() {
        assert_eq!(to_ar("b"), "لا");
        assert_eq!(to_ar("G"), "لأ");
        assert_eq!(to_ar("T"), "لإ");
        assert_eq!(to_ar("B"), "لآ");
        assert_eq!(to_ar("gh"), "لا");
        assert_eq!(to_en("لا"), "b", "the key, not the two letters");
        assert_eq!(to_en("\u{FEFB}"), "b", "joined in one character");
        assert_eq!(to_ar("hgHk"), "الأن");
        assert_eq!(to_en("لال"), "bg");
    }

    #[test]
    fn digits_signs_spaces_and_lines() {
        assert_eq!(to_ar("1234567890 - = ! @ # $ %"), "1234567890 - = ! @ # $ %");
        assert_eq!(to_ar("(lvpfh)"), ")مرحبا(", "the brackets' keys are the other way round on an Arabic keyboard");
        assert_eq!(to_ar(";dt hgphg?"), "كيف الحال؟");
        assert_eq!(to_ar("kulK a;vh>"), "نعم، شكرا.");
        assert_eq!(to_ar("hgs'v hgH,g\r\n\r\n\thgehkd  "), "السطر الأول\r\n\r\n\tالثاني  ");
        assert_eq!(to_en("كيف الحال؟"), ";dt hgphg?");
        assert_eq!(to_ar(""), "");
    }

    #[test]
    fn only_the_part_in_the_wrong_language_changes() {
        assert_eq!(to_ar("مرحبا, hgsghl ugd;l"), "مرحبا, السلام عليكم", "the comma belongs to the word before it");
        assert_eq!(to_en("hello اثممخ, ok"), "hello hello< ok", "that sign is Shift with the comma key on an Arabic keyboard");
        assert_eq!(to_ar("مرحبا"), "مرحبا");
        assert_eq!(to_ar("日本 lvpfh 🙂"), "日本 مرحبا 🙂", "what the keyboard cannot type stays");
    }

    #[test]
    fn the_direction_comes_from_the_letters() {
        let (us, ar) = (Layout::us(), Layout::arabic_101());
        assert!(typed_on_first("hgsghl", &us, &ar, Some(ID_ARABIC_101)));
        assert!(!typed_on_first("اثممخ", &us, &ar, Some(ID_US)));
        assert!(!typed_on_first("123", &us, &ar, Some(ID_ARABIC_101)), "no letters: the layout that is on");
        assert!(typed_on_first("123", &us, &ar, None));
        let all = [us, ar.clone()];
        assert_eq!(source_for("hgsghl", &ar, &all, None).map(|l| l.id), Some(ID_US));
        assert!(source_for("x", &ar, &all[1..], None).is_none());
    }

    #[test]
    fn two_latin_layouts() {
        // German: y and z change places
        let us = Layout::us();
        let german = Layout::build(0x0407_0407, 0x0407, "German".into(), |k| {
            let s = us.types.get(&k)?.clone();
            Some(match s.as_str() { "y" => "z".into(), "z" => "y".into(), "Y" => "Z".into(), "Z" => "Y".into(), _ => s })
        });
        assert_eq!(convert("Yeit", &us, &german), "Zeit");
        assert_eq!(source_for("yeit", &german, &[us.clone(), Layout::arabic_101(), german.clone()], Some(ID_US)).map(|l| l.id), Some(ID_US));
    }

    #[test]
    fn every_key_of_the_tables_comes_back() {
        let (us, ar) = (Layout::us(), Layout::arabic_101());
        for (from, to) in [(&us, &ar), (&ar, &us)] {
            for (key, s) in &from.types {
                if from.typed_by[s] == *key && s != " " {
                    let there = to.types[key].clone();
                    assert_eq!(to.typed_by[&there].scan, key.scan, "{s} -> {there}");
                }
            }
        }
        assert_eq!(us.types.len(), 96);
        assert_eq!(ar.types.len(), 96);
    }
}
