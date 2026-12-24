//! What an advanced search asks for besides its words (SC-20): inside the files or by name, the very letters, a date, a size.
//!
//! The answers are words of the search text itself (`inside: exact: changed:month size:>100MB kind:document report`), so a tab, its
//! history, a saved session and a saved search all keep them without knowing them. [`Query::parse`] takes them out, [`Query::text`]
//! writes them back, always in the same order. A word that is none of these stays part of what is searched for.

/// How long ago a file changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    Today,
    Week,
    Month,
    Year,
}

impl When {
    pub const ALL: [When; 4] = [When::Today, When::Week, When::Month, When::Year];

    fn word(self) -> &'static str {
        match self {
            When::Today => "today",
            When::Week => "week",
            When::Month => "month",
            When::Year => "year",
        }
    }

    /// The oldest change that still counts. `midnight` is today's, both in milliseconds since 1970.
    pub fn since(self, now: i64, midnight: i64) -> i64 {
        const DAY: i64 = 24 * 3600 * 1000;
        match self {
            When::Today => midnight,
            When::Week => now - 7 * DAY,
            When::Month => now - 30 * DAY,
            When::Year => now - 365 * DAY,
        }
    }
}

const MB: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    Under1Mb,
    To100Mb,
    Over100Mb,
    Over1Gb,
}

impl Size {
    pub const ALL: [Size; 4] = [Size::Under1Mb, Size::To100Mb, Size::Over100Mb, Size::Over1Gb];

    fn word(self) -> &'static str {
        match self {
            Size::Under1Mb => "<1MB",
            Size::To100Mb => "1MB-100MB",
            Size::Over100Mb => ">100MB",
            Size::Over1Gb => ">1GB",
        }
    }

    pub fn holds(self, bytes: u64) -> bool {
        match self {
            Size::Under1Mb => bytes < MB,
            Size::To100Mb => (MB..=100 * MB).contains(&bytes),
            Size::Over100Mb => bytes > 100 * MB,
            Size::Over1Gb => bytes > 1024 * MB,
        }
    }
}

/// The kinds the Type filter offers (`kind:` words, which every search here already understands).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Documents,
    Pictures,
    Videos,
    Audio,
    Archives,
    Programs,
}

impl Kind {
    pub const ALL: [Kind; 6] = [Kind::Documents, Kind::Pictures, Kind::Videos, Kind::Audio, Kind::Archives, Kind::Programs];

    fn word(self) -> &'static str {
        match self {
            Kind::Documents => "document",
            Kind::Pictures => "picture",
            Kind::Videos => "video",
            Kind::Audio => "audio",
            Kind::Archives => "archive",
            Kind::Programs => "program",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    /// What is searched for, without the words below.
    pub words: String,
    /// In what the files say, not in their names.
    pub inside: bool,
    /// The very letters: hamza, ta marbuta and diacritics count.
    pub exact: bool,
    pub when: Option<When>,
    pub size: Option<Size>,
    pub kind: Option<Kind>,
}

/// The rest of `text` after `word`, whatever its capitals.
fn after<'a>(text: &'a str, word: &str) -> Option<&'a str> {
    text.get(..word.len()).filter(|w| w.eq_ignore_ascii_case(word)).map(|_| &text[word.len()..])
}

impl Query {
    pub fn parse(text: &str) -> Query {
        let mut q = Query::default();
        let mut rest = text.trim();
        // the two switches stand first, with or without a space after them
        loop {
            if let Some(r) = after(rest, "inside:") {
                q.inside = true;
                rest = r.trim_start();
            } else if let Some(r) = after(rest, "exact:") {
                q.exact = true;
                rest = r.trim_start();
            } else {
                break;
            }
        }
        let mut words: Vec<&str> = Vec::new();
        for w in rest.split_whitespace() {
            if q.when.is_none()
                && let Some(v) = after(w, "changed:")
                && let Some(x) = When::ALL.into_iter().find(|x| x.word().eq_ignore_ascii_case(v))
            {
                q.when = Some(x);
            } else if q.size.is_none()
                && let Some(v) = after(w, "size:")
                && let Some(x) = Size::ALL.into_iter().find(|x| x.word().eq_ignore_ascii_case(v))
            {
                q.size = Some(x);
            } else if q.kind.is_none()
                && let Some(v) = after(w, "kind:")
                && let Some(x) = Kind::ALL.into_iter().find(|x| x.word().eq_ignore_ascii_case(v))
            {
                q.kind = Some(x);
            } else {
                words.push(w);
            }
        }
        q.words = words.join(" ");
        q
    }

    /// The whole search text again.
    pub fn text(&self) -> String {
        let mut out: Vec<String> = Vec::new();
        if self.inside {
            out.push("inside:".into());
        }
        if self.exact {
            out.push("exact:".into());
        }
        out.extend(self.when.map(|w| format!("changed:{}", w.word())));
        out.extend(self.size.map(|s| format!("size:{}", s.word())));
        out.extend(self.kind.map(|k| format!("kind:{}", k.word())));
        if !self.words.is_empty() {
            out.push(self.words.clone());
        }
        out.join(" ")
    }

    /// What the searches by name read: the words, `exact:` and the kind.
    pub fn name_pattern(&self) -> String {
        Query { inside: false, when: None, size: None, ..self.clone() }.text()
    }

    /// Any filter of the bar is on.
    pub fn filtered(&self) -> bool {
        self.when.is_some() || self.size.is_some() || self.kind.is_some()
    }

    pub fn without_filters(&self) -> Query {
        Query { when: None, size: None, kind: None, ..self.clone() }
    }

    /// Something was asked beyond the words.
    pub fn is_plain(&self) -> bool {
        !self.inside && !self.exact && !self.filtered()
    }

    /// Whether an item passes the date and the size. A folder has no size of its own, so a size leaves folders out.
    pub fn accepts(&self, is_dir: bool, bytes: u64, modified_ms: i64, now: i64, midnight: i64) -> bool {
        self.when.is_none_or(|w| modified_ms >= w.since(now, midnight)) && self.size.is_none_or(|s| !is_dir && s.holds(bytes))
    }
}

/// What a tab and the search box show of a search: the words the user typed, or the whole text when there are only filters.
pub fn shown(text: &str) -> String {
    let q = Query::parse(text);
    if q.words.is_empty() { text.trim().to_string() } else { q.words }
}

/// New words typed while a search is open: the filters and switches of the open search stay, unless the new text brings its own.
pub fn retyped(open: &str, typed: &str) -> String {
    let new = Query::parse(typed);
    if !new.is_plain() {
        return typed.trim().to_string();
    }
    Query { words: new.words, ..Query::parse(open) }.text()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_come_back_as_they_were_asked() {
        let q = Query::parse("inside: exact: changed:month size:>100MB kind:document تقرير المبيعات");
        assert_eq!(q.words, "تقرير المبيعات");
        assert!(q.inside && q.exact);
        assert_eq!((q.when, q.size, q.kind), (Some(When::Month), Some(Size::Over100Mb), Some(Kind::Documents)));
        assert_eq!(Query::parse(&q.text()), q);
        assert_eq!(q.name_pattern(), "exact: kind:document تقرير المبيعات");
    }

    #[test]
    fn every_filter_survives_the_text() {
        for when in When::ALL.map(Some).into_iter().chain([None]) {
            for size in Size::ALL.map(Some).into_iter().chain([None]) {
                for kind in Kind::ALL.map(Some).into_iter().chain([None]) {
                    let q = Query { words: "a b".into(), when, size, kind, ..Default::default() };
                    assert_eq!(Query::parse(&q.text()), q);
                }
            }
        }
    }

    #[test]
    fn other_texts_stay_whole() {
        for t in ["report", "size:big", "changed:never", "kind:nothing", "C:\\a b", "*.txt", "ext:pdf a", "size:>10MB", "أ"] {
            let q = Query::parse(t);
            assert!(q.is_plain(), "{t}");
            assert_eq!((q.words.as_str(), q.text().as_str()), (t, t));
        }
        // a cut in the middle of a letter must not panic
        assert_eq!(Query::parse("ااااا").words, "ااااا");
        // the words between are not changed
        assert_eq!(Query::parse("EXACT:أحمد").words, "أحمد");
    }

    #[test]
    fn dates_and_sizes() {
        const DAY: i64 = 24 * 3600 * 1000;
        let (now, midnight) = (100 * DAY + 5000, 100 * DAY);
        let q = |t: &str| Query::parse(t);
        assert!(q("changed:today").accepts(true, 0, midnight, now, midnight));
        assert!(!q("changed:today").accepts(true, 0, midnight - 1, now, midnight));
        assert!(q("changed:week").accepts(false, 0, now - 7 * DAY, now, midnight));
        assert!(!q("changed:week").accepts(false, 0, now - 7 * DAY - 1, now, midnight));
        assert!(q("size:<1MB").accepts(false, 0, 0, now, midnight));
        assert!(!q("size:<1MB").accepts(true, 0, 0, now, midnight), "a folder has no size of its own");
        assert!(q("size:1MB-100MB").accepts(false, MB, 0, now, midnight) && !q("size:1MB-100MB").accepts(false, MB - 1, 0, now, midnight));
        assert!(q("size:>1GB").accepts(false, 2048 * MB, 0, now, midnight) && !q("size:>1GB").accepts(false, 1024 * MB, 0, now, midnight));
        assert!(q("x").accepts(true, 0, 0, now, midnight));
    }

    #[test]
    fn what_is_shown_and_retyped() {
        assert_eq!(shown("inside: changed:week sales"), "sales");
        assert_eq!(shown("changed:week"), "changed:week");
        assert_eq!(retyped("inside: kind:document sales", "plan"), "inside: kind:document plan");
        assert_eq!(retyped("inside: sales", "exact: plan"), "exact: plan");
        assert_eq!(retyped("sales", "plan"), "plan");
    }
}
