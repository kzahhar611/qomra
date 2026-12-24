//! Name matching for the searches: case-folded substrings, `*`/`?` globs and `ext:` words. Plain Rust, so the Linux build
//! uses this very file for its own walk (crates/rf-linux/src/search.rs) and both find the same names.

/// Case-folded for matching, through the shared search folding: dotless ı counts as i, the other
/// Turkish letters as their plain ones ("sarki" finds "Şarkı"), and Arabic vocalization, Tatweel
/// and decomposed names fold the way the folder filter folds them, so a name found there is found
/// here too.
pub(crate) fn fold(s: &str) -> Vec<char> {
    rf_core::entry::fold_search_chars(s)
}

/// The text after `exact:`, when the search asks for the very letters.
pub fn exact(pattern: &str) -> Option<&str> {
    let p = pattern.trim();
    p.get(..6).filter(|w| w.eq_ignore_ascii_case("exact:")).map(|_| p[6..].trim())
}

pub(crate) enum Matcher {
    All,
    Substr(Vec<char>),
    Glob(Vec<char>),
    /// `exact:` before the text: the same letters, hamza, ta marbuta and diacritics included; only capitals do not matter.
    Exact(String),
    /// `ext:pdf` words in the text: the extension is one of those, and the name matches what the other words ask.
    Ext(Box<Matcher>, rf_core::namefilter::NameFilter),
}

impl Matcher {
    pub(crate) fn new(pattern: &str) -> Self {
        if rf_core::namefilter::has_ext_word(pattern) {
            let f = rf_core::namefilter::parse(pattern);
            return Matcher::Ext(Box::new(Matcher::new(&f.name)), f);
        }
        if let Some(text) = exact(pattern) {
            return if text.is_empty() { Matcher::All } else { Matcher::Exact(text.to_lowercase()) };
        }
        let p = fold(pattern.trim());
        if p.is_empty() {
            Matcher::All
        } else if p.iter().any(|&c| c == '*' || c == '?') {
            Matcher::Glob(p)
        } else {
            Matcher::Substr(p)
        }
    }

    pub(crate) fn is_match(&self, name: &str) -> bool {
        match self {
            Matcher::All => true,
            Matcher::Substr(p) => {
                let n = fold(name);
                n.len() >= p.len() && n.windows(p.len()).any(|w| w == p.as_slice())
            }
            Matcher::Glob(p) => glob_match(p, &fold(name)),
            Matcher::Exact(t) => name.to_lowercase().contains(t.as_str()),
            Matcher::Ext(m, f) => f.ext_ok(name) && m.is_match(name),
        }
    }
}

/// `*` = any run (including empty), `?` = exactly one char. Iterative with backtracking.
pub(crate) fn glob_match(p: &[char], n: &[char]) -> bool {
    let (mut pi, mut ni) = (0, 0);
    let (mut star, mut mark) = (usize::MAX, 0);
    while ni < n.len() {
        if pi < p.len() && p[pi] == '*' {
            star = pi;
            mark = ni;
            pi += 1;
        } else if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if star != usize::MAX {
            pi = star + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod exact_tests {
    use super::*;

    #[test]
    fn exact_tells_the_arabic_letters_apart_and_the_plain_search_does_not() {
        for (query, name) in [("احمد", "أحمد.docx"), ("مدرسه", "مدرسة.pdf"), ("علي", "على.txt"), ("محمد", "مُحَمَّد.txt")] {
            assert!(Matcher::new(query).is_match(name), "{query}");
            assert!(!Matcher::new(&format!("exact:{query}")).is_match(name), "exact {query}");
        }
        assert!(Matcher::new("exact:أحمد").is_match("تقرير أحمد 2026.docx"));
        assert!(Matcher::new("Exact: REPORT").is_match("my report.pdf"));
        assert!(!Matcher::new("exact:sarki").is_match("Şarkı.mp3"));
    }

    #[test]
    fn exact_goes_with_a_kind_and_is_only_a_word_at_the_start() {
        let m = Matcher::new("exact:أحمد ext:pdf");
        assert!(m.is_match("أحمد.pdf") && !m.is_match("احمد.pdf") && !m.is_match("أحمد.txt"));
        assert_eq!(exact("inexact:a"), None);
        assert_eq!(exact("احمد"), None);
        assert!(matches!(Matcher::new("exact:"), Matcher::All));
    }
}
