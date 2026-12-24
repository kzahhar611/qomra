//! What each open browser takes of the memory, and where its own memory saver is.
//!
//! A browser is many processes with one name: one for itself, one or more for its pages, its add-ons and the graphics. They share
//! memory, so adding their working sets counts the shared part again and again. What is added here is the private working set, the
//! number Windows' own Task Manager shows. Nothing is read from inside a browser: no pages, no addresses, no settings.

use crate::say;

/// A process as Windows lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proc {
    pub name: String,
    pub memory: u64,
}

struct Known {
    exe: &'static str,
    name: &'static str,
    /// The page of its memory setting. Only the ones their makers document.
    page: Option<&'static str>,
    /// Its own task manager opens with Shift+Esc.
    tasks: bool,
}
const fn chromium(exe: &'static str, name: &'static str, page: Option<&'static str>) -> Known {
    Known { exe, name, page, tasks: true }
}
/// `msedgewebview2.exe` is not here: it belongs to the programs that show pages with it, not to Edge.
const KNOWN: [Known; 6] = [
    chromium("chrome.exe", "Google Chrome", Some("chrome://settings/performance")),
    chromium("msedge.exe", "Microsoft Edge", Some("edge://settings/system")),
    Known { exe: "firefox.exe", name: "Mozilla Firefox", page: Some("about:unloads"), tasks: false },
    chromium("brave.exe", "Brave", None),
    chromium("opera.exe", "Opera", None),
    chromium("vivaldi.exe", "Vivaldi", None),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Browser {
    pub name: &'static str,
    pub memory: u64,
    pub processes: usize,
    /// To paste into its address bar: browsers do not let another program open their settings.
    pub page: Option<&'static str>,
    pub tasks: bool,
    /// Of this PC's memory.
    pub percent: u8,
}

/// The browsers that are open, the one that takes the most first.
pub fn read(all: &[Proc], total: u64) -> Vec<Browser> {
    let mut out: Vec<Browser> = KNOWN
        .iter()
        .filter_map(|k| {
            let (n, memory) = all.iter().filter(|p| p.name.eq_ignore_ascii_case(k.exe)).fold((0, 0u64), |(n, m), p| (n + 1, m.saturating_add(p.memory)));
            (n > 0).then(|| Browser { name: k.name, memory, processes: n, page: k.page, tasks: k.tasks, percent: (memory as f64 * 100. / total.max(1) as f64).round().min(100.) as u8 })
        })
        .collect();
    out.sort_by_key(|b| std::cmp::Reverse(b.memory));
    out
}

/// From this share of the memory on, the memory saver is worth a look. Below it a full browser is only a browser at work.
const LARGE: u8 = 10;

impl Browser {
    pub fn large(&self) -> bool {
        self.percent >= LARGE
    }
    pub fn title(&self) -> String {
        let (n, size) = (self.name, rf_core::format::size(self.memory));
        say(format!("{n} واخد {size}"), format!("{n} uses {size}"))
    }
    pub fn proof(&self) -> String {
        let (n, p) = (self.processes, self.percent);
        let ar = match n {
            1 => "عملية واحدة".to_string(),
            2 => "عمليتين".to_string(),
            3..=10 => format!("{n} عمليات"),
            _ => format!("{n} عملية"),
        };
        let share = if p == 0 { say("أقل من 1%", "less than 1%") } else { format!("{p}%") };
        say(format!("{share} من ذاكرة الجهاز، في {ar}."), format!("{share} of this PC's memory, in {n} {}.", if n == 1 { "process" } else { "processes" }))
    }
    /// What to do about it. We do not know whether the saver is on already, and say so.
    pub fn advice(&self) -> Option<String> {
        if !self.large() {
            return None;
        }
        let mut t = match self.page {
            Some("about:unloads") => say("انسخ العنوان والصقه في Firefox: هيوريك التابات وتقدر تفضّي اللي مش بتستخدمه.", "Copy the address and paste it into Firefox: it lists the tabs, and you can unload the ones you do not use."),
            Some(_) => say("لو موفّر الذاكرة أو تنويم التابات مقفول، شغّله: انسخ العنوان والصقه في شريط عنوان المتصفح.", "If its memory saver or sleeping tabs is off, turn it on: copy the address and paste it into the browser's address bar."),
            None => say("دوّر في إعداداته على موفّر الذاكرة أو تنويم التابات.", "Look in its settings for a memory saver or sleeping tabs."),
        };
        if self.tasks {
            t += &say(" ولو عايز تعرف أنهي تاب السبب، دوس Shift+Esc جوه المتصفح.", " To see which tab is the cause, press Shift+Esc inside the browser.");
        }
        Some(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const GB: u64 = 1 << 30;
    fn p(name: &str, memory: u64) -> Proc {
        Proc { name: name.into(), memory }
    }

    #[test]
    fn the_processes_of_a_browser_are_one_line_and_the_biggest_is_first() {
        let b = read(&[p("firefox.exe", GB), p("chrome.exe", GB), p("CHROME.EXE", GB), p("notepad.exe", 9 * GB), p("chrome.exe", GB / 2)], 16 * GB);
        assert_eq!(b.iter().map(|b| (b.name, b.processes, b.memory, b.percent)).collect::<Vec<_>>(), [("Google Chrome", 3, 5 * GB / 2, 16), ("Mozilla Firefox", 1, GB, 6)]);
    }
    #[test]
    fn a_program_that_shows_pages_is_not_edge() {
        assert_eq!(read(&[p("msedgewebview2.exe", 4 * GB)], 16 * GB), []);
    }
    #[test]
    fn advice_only_for_a_large_share() {
        let b = read(&[p("chrome.exe", 4 * GB), p("msedge.exe", GB)], 16 * GB);
        assert!(b[0].advice().unwrap().contains("Shift+Esc"));
        assert_eq!(b[1].advice(), None);
        let f = read(&[p("firefox.exe", 4 * GB)], 16 * GB);
        assert!(!f[0].advice().unwrap().contains("Shift+Esc"), "Firefox has no such key");
    }
    #[test]
    fn a_page_is_named_only_where_the_maker_documents_it() {
        let b = read(&[p("brave.exe", 4 * GB)], 16 * GB);
        assert_eq!(b[0].page, None);
        assert!(b[0].advice().is_some());
    }
    #[test]
    fn a_total_that_was_not_read_does_not_break_it() {
        assert_eq!(read(&[p("chrome.exe", GB)], 0)[0].percent, 100);
        assert_eq!(read(&[], 0), []);
    }
}
