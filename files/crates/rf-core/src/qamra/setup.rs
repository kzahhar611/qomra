//! The welcome and setup (SC-01 to SC-07): which step comes when, when it opens by itself, and what the look at the PC says. The
//! window that shows it is `rf-app`'s `qamra/setup.rs`.

/// The steps in their order, as the line on top of the window shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    Language,
    Look,
    Check,
    Assistant,
    Connect,
    Ready,
}

impl Step {
    pub const ALL: [Step; 6] = [Step::Language, Step::Look, Step::Check, Step::Assistant, Step::Connect, Step::Ready];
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
            Step::Assistant | Step::Connect | Step::Ready => Step::Ready,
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
        assert_eq!(f.now(), Step::Ready);
        assert_eq!(marks(&f, false), [Done, Done, Done, Done, Skipped, Now]);
        f.back();
        assert_eq!(f.now(), Step::Assistant);
        f.next(true);
        assert_eq!(f.now(), Step::Connect);
        f.next(true);
        assert_eq!(marks(&f, true), [Done, Done, Done, Done, Done, Now]);
        // (went on without finishing the sign-in)
        assert_eq!(f.mark(Step::Connect, false), Skipped);
    }

    #[test]
    fn every_step_can_be_skipped_and_come_back_to() {
        use Mark::*;
        let mut f = Flow::default();
        f.next(false);
        f.skip();
        assert_eq!(marks(&f, false), [Done, Done, Skipped, Skipped, Skipped, Now]);
        f.skip();
        f.back();
        assert_eq!(f.now(), Step::Look);
        assert_eq!(marks(&f, false), [Done, Now, Ahead, Ahead, Ahead, Ahead]);
        f.back();
        f.back();
        assert_eq!(f, Flow::default());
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
