//! The welcome and setup (SC-01 to SC-08): which step comes when, when it opens by itself, and what the look at the PC says. The
//! window that shows it is `rf-app`'s `qamra/setup.rs`.

/// The steps in their order, as the line on top of the window shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    Language,
    Look,
    Check,
    Assistant,
    Connect,
    Defaults,
    Ready,
}

impl Step {
    pub const ALL: [Step; 7] = [Step::Language, Step::Look, Step::Check, Step::Assistant, Step::Connect, Step::Defaults, Step::Ready];
}

/// How a step is drawn on the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Done,
    Now,
    Ahead,
    Skipped,
}

/// Where the user is, and the way they came.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flow {
    now: Step,
    way: Vec<Step>,
}

impl Default for Flow {
    fn default() -> Self {
        Flow { now: Step::Language, way: Vec::new() }
    }
}

impl Flow {
    pub fn now(&self) -> Step {
        self.now
    }

    pub fn go(&mut self, to: Step) {
        if to != self.now {
            self.way.push(self.now);
            self.now = to;
        }
    }

    /// "Continue". `assistant`: a provider was chosen, or one is linked. Without one there is nothing to connect.
    pub fn next(&mut self, assistant: bool) {
        let to = match self.now {
            Step::Language => Step::Look,
            Step::Look => Step::Check,
            Step::Check => Step::Assistant,
            Step::Assistant if assistant => Step::Connect,
            Step::Assistant | Step::Connect => Step::Defaults,
            Step::Defaults | Step::Ready => Step::Ready,
        };
        self.go(to);
    }

    /// "Skip setup": the rest is left as it is.
    pub fn skip(&mut self) {
        self.go(Step::Ready);
    }

    pub fn can_go_back(&self) -> bool {
        !self.way.is_empty()
    }

    pub fn back(&mut self) {
        if let Some(to) = self.way.pop() {
            self.now = to;
        }
    }

    /// `linked`: an assistant is linked. A step that was passed by is skipped, not done.
    pub fn mark(&self, s: Step, linked: bool) -> Mark {
        if s == self.now {
            Mark::Now
        } else if s > self.now {
            Mark::Ahead
        } else if !self.way.contains(&s) || (s == Step::Connect && !linked) {
            Mark::Skipped
        } else {
            Mark::Done
        }
    }
}

/// Whether the setup opens by itself. `asked` is `QAMRA_SETUP`: "1" opens it, "0" never does. Otherwise it opens once, and never on a
/// build machine.
pub fn opens(asked: Option<&str>, seen: bool, build_machine: bool) -> bool {
    match asked.map(str::trim) {
        Some("1") => true,
        Some("0") => false,
        _ => !seen && !build_machine,
    }
}

/// Windows 10 22H2.
pub const OLDEST_BUILD: u32 = 19045;
/// Below this the disk is called short of room: what Qomra keeps for itself, and room for an assistant's program.
pub const ROOM: u64 = 1 << 30;

/// What one of the four looks says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Said {
    #[default]
    Checking,
    Good,
    /// Something to do about it. Qomra works without.
    Attention,
    /// Windows gave no answer.
    Unknown,
}

pub fn windows(build: u32) -> Said {
    match build {
        0 => Said::Unknown,
        b if b < OLDEST_BUILD => Said::Attention,
        _ => Said::Good,
    }
}

pub fn room(free: Option<u64>) -> Said {
    match free {
        None => Said::Unknown,
        Some(f) if f < ROOM => Said::Attention,
        Some(_) => Said::Good,
    }
}

/// `reached`: whether the PC is on the internet; `None` when Windows does not say.
pub fn internet(reached: Option<bool>) -> Said {
    reached.map_or(Said::Unknown, |r| if r { Said::Good } else { Said::Attention })
}

pub fn parts(all_there: bool) -> Said {
    if all_there { Said::Good } else { Said::Attention }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Looked {
    pub windows: Said,
    pub room: Said,
    pub internet: Said,
    pub parts: Said,
}

/// What stands on top of the four.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Checking,
    /// Windows is older than Qomra works on: the only one that stops the setup.
    TooOld,
    Good,
    /// Everything but the internet.
    Offline,
    /// Something else wants a hand, or could not be read.
    Partial,
}

impl Looked {
    pub fn verdict(&self) -> Verdict {
        let all = [self.windows, self.room, self.internet, self.parts];
        if self.windows == Said::Attention {
            Verdict::TooOld
        } else if all.contains(&Said::Checking) {
            Verdict::Checking
        } else if [self.windows, self.room, self.parts].iter().any(|s| *s != Said::Good) {
            Verdict::Partial
        } else {
            match self.internet {
                Said::Attention => Verdict::Offline,
                Said::Unknown => Verdict::Partial,
                _ => Verdict::Good,
            }
        }
    }
}

/// What the "Defaults" step (SC-08) turns on and off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// Folders open in Qomra while it runs.
    Files,
    /// Ctrl+Shift+Esc opens Qomra's task manager while Qomra runs.
    Tasks,
    Sensors,
    Admin,
    /// Qomra starts with Windows, in the background.
    Autostart,
}

impl Part {
    pub const ALL: [Part; 5] = [Part::Files, Part::Tasks, Part::Sensors, Part::Admin, Part::Autostart];

    /// Whether Windows asks for an administrator before it.
    pub fn asks(self) -> bool {
        self.told().is_some()
    }

    /// The name the task manager's `--qomra-setup` knows it by, and its bit in the answer. The rest is
    /// this program's own, and needs no administrator.
    fn told(self) -> Option<(&'static str, i32)> {
        match self {
            Part::Files | Part::Tasks | Part::Autostart => None,
            Part::Sensors => Some(("sensors", 2)),
            Part::Admin => Some(("admin", 4)),
        }
    }
}

/// One for each of [`Part::ALL`].
pub type Parts = [bool; 5];

/// What the switches stand at before anyone touched them. The first time folders and the task manager are offered on, beside what
/// is on already; later the step shows what is. The start with Windows is not: an antivirus stopped Qomra for it (2026-12-25).
pub fn offered(first_time: bool, now: Parts) -> Parts {
    let mut p = now;
    if first_time {
        p[Part::Files as usize] = true;
        p[Part::Tasks as usize] = true;
    }
    p
}

/// What "Continue" has to do: only what is not so already.
pub fn changes(wanted: Parts, now: Parts) -> Vec<(Part, bool)> {
    Part::ALL.into_iter().filter(|p| wanted[*p as usize] != now[*p as usize]).map(|p| (p, wanted[p as usize])).collect()
}

/// The task manager's part of the changes, as its `--qomra-setup` takes them.
pub fn arguments(changes: &[(Part, bool)]) -> Vec<String> {
    changes.iter().filter_map(|(p, on)| p.told().map(|(name, _)| format!("{}{name}", if *on { '+' } else { '-' }))).collect()
}

/// The exit code of `--qomra-setup`: what is on now, and whether Windows' question was answered with no. `None` when it is no answer
/// (an older task manager, or one that stopped).
pub fn answer(code: i32) -> Option<(Parts, bool)> {
    // (above Windows' own small error codes, which the same program ends with when it refuses: 50, 87)
    if !(256..288).contains(&code) {
        return None;
    }
    let mut on = Parts::default();
    for p in Part::ALL {
        on[p as usize] = p.told().is_some_and(|(_, bit)| code & bit != 0);
    }
    Some((on, code & 16 != 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marks(f: &Flow, linked: bool) -> Vec<Mark> {
        Step::ALL.into_iter().map(|s| f.mark(s, linked)).collect()
    }

    #[test]
    fn without_an_assistant_there_is_nothing_to_connect() {
        use Mark::*;
        let mut f = Flow::default();
        assert!(!f.can_go_back());
        for _ in 0..4 {
            f.next(false);
        }
        assert_eq!(f.now(), Step::Defaults);
        assert_eq!(marks(&f, false), [Done, Done, Done, Done, Skipped, Now, Ahead]);
        f.back();
        assert_eq!(f.now(), Step::Assistant);
        f.next(true);
        assert_eq!(f.now(), Step::Connect);
        f.next(true);
        assert_eq!(marks(&f, true), [Done, Done, Done, Done, Done, Now, Ahead]);
        f.next(true);
        assert_eq!(marks(&f, true), [Done, Done, Done, Done, Done, Done, Now]);
        // (went on without finishing the sign-in)
        assert_eq!(f.mark(Step::Connect, false), Skipped);
    }

    #[test]
    fn every_step_can_be_skipped_and_come_back_to() {
        use Mark::*;
        let mut f = Flow::default();
        f.next(false);
        f.skip();
        assert_eq!(marks(&f, false), [Done, Done, Skipped, Skipped, Skipped, Skipped, Now]);
        f.skip();
        f.back();
        assert_eq!(f.now(), Step::Look);
        assert_eq!(marks(&f, false), [Done, Now, Ahead, Ahead, Ahead, Ahead, Ahead]);
        f.back();
        f.back();
        assert_eq!(f, Flow::default());
    }

    #[test]
    fn continue_changes_only_what_is_not_so_already() {
        let first = offered(true, Parts::default());
        assert_eq!(first, [true, true, false, false, false], "the start with Windows waits to be chosen");
        assert!(offered(true, [false, false, false, false, true])[Part::Autostart as usize], "and stays on where it is on");
        assert_eq!(changes(first, Parts::default()), [(Part::Files, true), (Part::Tasks, true)]);
        assert!(arguments(&changes(first, Parts::default())).is_empty(), "what is offered on asks for no administrator");
        assert_eq!(changes(first, first), []);
        assert_eq!(offered(false, Parts::default()), Parts::default(), "someone who turned them off is not asked again");
        let c = changes([true, false, true, false, true], [false, true, false, false, false]);
        assert_eq!(arguments(&c), ["+sensors"]);
        assert!(arguments(&[(Part::Files, true)]).is_empty());
    }

    #[test]
    fn the_task_managers_answer_is_read() {
        assert_eq!(answer(256), Some((Parts::default(), false)));
        assert_eq!(answer(256 + 1 + 4 + 8), Some(([false, false, false, true, false], false)));
        assert_eq!(answer(256 + 2 + 16), Some(([false, false, true, false, false], true)));
        for not in [0, 1, 50, 87, 255, 288, -1073741819] {
            assert_eq!(answer(not), None);
        }
    }

    #[test]
    fn it_opens_by_itself_once_and_never_on_a_build_machine() {
        assert!(opens(None, false, false));
        assert!(!opens(None, true, false), "seen");
        assert!(!opens(None, false, true), "a build machine");
        assert!(opens(Some("1"), true, true), "asked for");
        assert!(!opens(Some("0"), false, false), "asked not to");
        assert!(opens(Some(""), false, false));
    }

    #[test]
    fn the_verdict_follows_the_four_looks() {
        let good = Looked { windows: windows(26100), room: room(Some(80 << 30)), internet: internet(Some(true)), parts: parts(true) };
        assert_eq!(Looked::default().verdict(), Verdict::Checking);
        assert_eq!(good.verdict(), Verdict::Good);
        assert_eq!(Looked { internet: internet(Some(false)), ..good }.verdict(), Verdict::Offline);
        assert_eq!(Looked { internet: Said::Checking, ..good }.verdict(), Verdict::Checking);
        assert_eq!(Looked { internet: internet(None), ..good }.verdict(), Verdict::Partial);
        assert_eq!(Looked { room: room(Some(200 << 20)), ..good }.verdict(), Verdict::Partial);
        assert_eq!(Looked { parts: parts(false), internet: internet(Some(false)), ..good }.verdict(), Verdict::Partial);
        // (said at once, also while the rest is still being looked at)
        assert_eq!(Looked { windows: windows(19044), ..Looked::default() }.verdict(), Verdict::TooOld);
        assert_eq!(windows(19045), Said::Good);
        assert_eq!(windows(0), Said::Unknown);
    }
}
