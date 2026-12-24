//! Does a line hold the words?

use rf_core::entry::fold_search;

/// Longest part of a line that is shown, in letters.
const SHOWN: usize = 160;

pub struct Needle {
    text: String,
    exact: bool,
}

/// Runs of spaces are one space: a line broken over two in the file reads as one here.
fn one_spaced(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Needle {
    /// `None` when there is nothing to look for.
    pub fn new(words: &str, exact: bool) -> Option<Needle> {
        let words = one_spaced(words);
        let text = if exact { words.to_lowercase() } else { fold_search(&words) };
        let text = one_spaced(&text);
        (!text.is_empty()).then_some(Needle { text, exact })
    }

    fn holds(&self, line: &str) -> bool {
        if self.exact { line.to_lowercase().contains(&self.text) } else { fold_search(line).contains(&self.text) }
    }

    /// The line, spaces made single and cut to the part around the words when it is long. `None`: the words are not in it.
    pub fn find(&self, line: &str) -> Option<String> {
        if line.len() < self.text.len() / 4 {
            return None;
        }
        let line = one_spaced(line);
        if !self.holds(&line) {
            return None;
        }
        if line.chars().nth(SHOWN).is_none() {
            return Some(line);
        }
        // folding changes the number of letters, so the place is looked for in overlapping pieces of the line itself
        let chars: Vec<char> = line.chars().collect();
        let step = SHOWN / 2;
        let mut from = 0;
        while from < chars.len() {
            let to = (from + SHOWN).min(chars.len());
            let piece: String = chars[from..to].iter().collect();
            if self.holds(&piece) {
                let (a, b) = (if from > 0 { "…" } else { "" }, if to < chars.len() { "…" } else { "" });
                return Some(format!("{a}{}{b}", piece.trim()));
            }
            from += step;
        }
        // (words longer than half a piece: the start of the line)
        Some(format!("{}…", chars[..SHOWN].iter().collect::<String>().trim()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arabic_is_folded_unless_the_very_letters_are_asked() {
        let n = Needle::new("احمد", false).unwrap();
        assert_eq!(n.find("عقد أَحْمَد  الجديد").as_deref(), Some("عقد أَحْمَد الجديد"));
        let exact = Needle::new("احمد", true).unwrap();
        assert!(exact.find("عقد أحمد").is_none());
        assert!(exact.find("عقد احمد").is_some());
        assert!(Needle::new("SALES", true).unwrap().find("New branch sales rose").is_some());
        assert!(Needle::new("مدرسه", false).unwrap().find("المدرسة").is_some());
    }

    #[test]
    fn nothing_to_look_for() {
        assert!(Needle::new("  ", false).is_none());
        assert!(Needle::new("", true).is_none());
    }

    #[test]
    fn a_long_line_is_cut_around_the_words() {
        let line = format!("{} target of 2026 {}", "word ".repeat(200), "more ".repeat(200));
        let got = Needle::new("target of 2026", false).unwrap().find(&line).unwrap();
        assert!(got.contains("target of 2026") && got.chars().count() <= SHOWN + 2);
        assert!(got.starts_with('…') && got.ends_with('…'));
    }
}
