//! A plan: steps with their real targets, waiting for the user.
//!
//! The approval is not a yes to "the plan" but holds the very steps that were on the screen. When a step is added or changed after
//! that, the approval no longer fits and the user is asked again.

use serde::{Deserialize, Serialize};

use crate::ops::{Ops, Proc, Seen};
use crate::paths::{Refusal, Rules, WinPath};
use crate::{say, short, visible};

/// A plan longer than a person reads is not a plan a person approves.
pub const MAX_STEPS: usize = 40;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Action {
    Recycle { path: WinPath, seen: Seen },
    /// Another folder of the same drive, under the same name.
    Move { from: WinPath, to: WinPath, seen: Seen },
    Rename { from: WinPath, to: WinPath, seen: Seen },
    End { process: Proc },
    StartupOff { id: String, name: String },
    /// Temporary files to the Recycle Bin: exactly these.
    CleanTemp { items: Vec<(WinPath, Seen)>, bytes: u64 },
}

impl Action {
    /// What will happen, written by Qomra from the real targets. The model has no say in it.
    pub fn title(&self) -> String {
        match self {
            Action::Recycle { path, .. } => say(format!("نقل «{}» لسلة المهملات", visible(path.name())), format!("Move \"{}\" to the Recycle Bin", visible(path.name()))),
            Action::Move { from, to, .. } => {
                let dir = to.parent().map(|d| visible(d.name())).unwrap_or_default();
                say(format!("نقل «{}» إلى «{dir}»", visible(from.name())), format!("Move \"{}\" to \"{dir}\"", visible(from.name())))
            }
            Action::Rename { from, to, .. } => {
                say(format!("تغيير اسم «{}» إلى «{}»", visible(from.name()), visible(to.name())), format!("Rename \"{}\" to \"{}\"", visible(from.name()), visible(to.name())))
            }
            Action::End { process } => say(format!("إنهاء برنامج {}", visible(&process.name)), format!("End {}", visible(&process.name))),
            Action::StartupOff { name, .. } => say(format!("منع {} من الفتح مع ويندوز", visible(name)), format!("Turn off {} at startup", visible(name))),
            Action::CleanTemp { bytes, .. } => {
                let size = rf_core::format::size(*bytes);
                say(format!("نقل {size} ملفات مؤقتة لسلة المهملات"), format!("Move {size} of temporary files to the Recycle Bin"))
            }
        }
    }

    /// Where, in full.
    pub fn place(&self) -> String {
        match self {
            Action::Recycle { path, .. } => path.shown(),
            Action::Move { from, to, .. } => format!("{}\n{}", from.shown(), to.shown()),
            Action::Rename { from, .. } => from.shown(),
            Action::End { process } => say(format!("رقم العملية {}", process.pid), format!("Process {}", process.pid)),
            Action::StartupOff { .. } => String::new(),
            Action::CleanTemp { items, .. } => items.first().and_then(|(p, _)| p.parent()).map(|p| p.shown()).unwrap_or_default(),
        }
    }

    /// What the user should know before saying yes.
    pub fn note(&self) -> String {
        match self {
            Action::Recycle { .. } => say("تقدر ترجّعه من سلة المهملات.", "You can bring it back from the Recycle Bin."),
            Action::Move { .. } | Action::Rename { .. } => say("مش هيستبدل أي ملف موجود.", "It never replaces a file that is there."),
            Action::End { .. } => say("أي شغل مش محفوظ في البرنامج هيضيع.", "Unsaved work in the program is lost."),
            Action::StartupOff { .. } => say("البرنامج هيفضل متثبت، وتقدر ترجع فيها.", "The app stays installed. You can undo this."),
            Action::CleanTemp { items, .. } => say(
                format!("{} ملف وفولدر من ملفات البرامج، محدش لمسها من يوم. بيفضي مساحة، ومش بيسرّع الجهاز.", items.len()),
                format!("{} files and folders that apps left and have not touched for a day. This frees space, it does not add speed.", items.len()),
            ),
        }
    }

    pub fn can_undo(&self) -> bool {
        !matches!(self, Action::End { .. })
    }
}

/// What the model asks for, before Qomra looked at it.
#[derive(Clone, Debug, PartialEq)]
pub enum Wish {
    Recycle { path: String },
    Move { path: String, folder: String },
    Rename { path: String, name: String },
    End { pid: u32 },
    StartupOff { name: String },
    CleanTemp,
}

/// Turns a wish into a step with real targets, or says why it is refused.
pub fn resolve(wish: &Wish, rules: &Rules, ops: &dyn Ops) -> Result<Action, String> {
    let item = |text: &str| -> Result<(WinPath, Seen), String> {
        let asked = WinPath::parse(text).map_err(Refusal::text)?;
        // the real place is what is judged, shown and approved: a link into Windows is judged as Windows
        let real = ops.real(&asked)?;
        rules.may_change(&real).map_err(Refusal::text)?;
        let seen = ops.seen(&real).ok_or_else(gone)?;
        Ok((real, seen))
    };
    match wish {
        Wish::Recycle { path } => item(path).map(|(path, seen)| Action::Recycle { path, seen }),
        Wish::Move { path, folder } => {
            let (from, seen) = item(path)?;
            let dir = ops.real(&WinPath::parse(folder).map_err(Refusal::text)?)?;
            rules.may_fill(&dir).map_err(Refusal::text)?;
            if !ops.seen(&dir).is_some_and(|s| s.dir) {
                return Err(say("المكان اللي هيتنقل له مش فولدر.", "The place to move to is not a folder."));
            }
            if dir.drive() != from.drive() {
                return Err(say("النقل بين هاردين مش متاح للمساعد.", "The assistant cannot move between drives."));
            }
            if dir.same(&from) || dir.inside(&from) {
                return Err(say("مينفعش فولدر يتنقل جوه نفسه.", "A folder cannot be moved into itself."));
            }
            let to = dir.join(from.name()).map_err(Refusal::text)?;
            if to.same(&from) {
                return Err(say("الملف موجود هناك فعلًا.", "It is already there."));
            }
            free(ops, &to)?;
            Ok(Action::Move { from, to, seen })
        }
        Wish::Rename { path, name } => {
            let (from, seen) = item(path)?;
            let to = from.parent().ok_or_else(|| Refusal::Drive.text())?.join(name).map_err(Refusal::text)?;
            rules.may_change(&to).map_err(Refusal::text)?;
            if to.as_str() == from.as_str() {
                return Err(say("ده اسمه فعلًا.", "That is already its name."));
            }
            if !to.same(&from) {
                free(ops, &to)?;
            }
            Ok(Action::Rename { from, to, seen })
        }
        Wish::End { pid } => {
            let process = ops.process(*pid).ok_or_else(|| say("البرنامج ده مش شغال.", "That program is not running."))?;
            if process.protected {
                return Err(protected());
            }
            Ok(Action::End { process })
        }
        Wish::StartupOff { name } => {
            let all = ops.startup();
            let found: Vec<_> = all.iter().filter(|s| s.name.eq_ignore_ascii_case(name.trim())).collect();
            match found.as_slice() {
                [] => Err(say("مفيش برنامج بالاسم ده في بدء التشغيل.", "No startup app has that name.")),
                [one] if one.machine => Err(say("ده متثبت لكل مستخدمي الجهاز ومحتاج مدير الجهاز.", "It is set for every user of this PC and needs an administrator.")),
                [one] if !one.enabled => Err(say("ده مقفول فعلًا.", "It is already off.")),
                [one] => Ok(Action::StartupOff { id: one.id.clone(), name: one.name.clone() }),
                _ => Err(say("أكتر من برنامج بالاسم ده.", "More than one startup app has that name.")),
            }
        }
        Wish::CleanTemp => {
            let items = ops.temp_items();
            if items.is_empty() {
                return Err(say("مفيش ملفات مؤقتة قديمة.", "There are no old temporary files."));
            }
            let bytes = items.iter().map(|(_, _, b)| b).sum();
            Ok(Action::CleanTemp { items: items.into_iter().map(|(p, s, _)| (p, s)).collect(), bytes })
        }
    }
}

pub(crate) fn gone() -> String {
    say("مش موجود دلوقتي.", "It is not there any more.")
}
pub(crate) fn protected() -> String {
    say("ده جزء من ويندوز. ممنوع حتى بموافقتك.", "This is part of Windows. That is blocked even with your approval.")
}
fn free(ops: &dyn Ops, p: &WinPath) -> Result<(), String> {
    if ops.seen(p).is_none() { Ok(()) } else { Err(say("فيه ملف بنفس الاسم هناك.", "There is already an item with that name.")) }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Waiting,
    Running,
    /// Number of the entry in the journal.
    Done(u64),
    /// The entry (when one was written) and the reason.
    Failed(Option<u64>, String),
    /// Not carried out: stopped before it, or the user passed over it.
    Skipped,
    Undone,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub id: u32,
    pub action: Action,
    /// The assistant's reason, shown as the assistant's words and never as Qomra's.
    pub reason: String,
    pub ticked: bool,
    /// Added after the user had seen the plan.
    pub new: bool,
    pub status: Status,
}

/// A step Qomra refused, kept so that the user learns of it (SC-81 "one step was refused").
#[derive(Clone, Debug, PartialEq)]
pub struct Refused {
    pub what: String,
    pub why: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Steps may come; nothing is approved.
    Waiting,
    /// The user had seen or approved it, and then it changed.
    Changed,
    Running,
    Finished,
    Rejected,
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub steps: Vec<Step>,
    pub refused: Vec<Refused>,
    pub state: State,
    /// The user has it on the screen, so what comes now is a change.
    pub seen: bool,
    next: u32,
}

/// The steps the user said yes to. Only [`Plan::approve`] makes one.
#[derive(Clone, Debug, PartialEq)]
pub struct Approval {
    steps: Vec<(u32, Action)>,
}
impl Approval {
    pub fn steps(&self) -> &[(u32, Action)] {
        &self.steps
    }
}

impl Default for Plan {
    fn default() -> Self {
        Plan { steps: Vec::new(), refused: Vec::new(), state: State::Waiting, seen: false, next: 1 }
    }
}

impl Plan {
    /// Adds a step. Steps that cannot be undone come unticked: the user adds them.
    pub fn add(&mut self, action: Action, reason: &str) -> Result<u32, String> {
        if !matches!(self.state, State::Waiting | State::Changed) {
            return Err(say("الخطة دي خلصت أو شغالة.", "This plan is running or finished."));
        }
        if let Some(old) = self.steps.iter().find(|s| s.action == action) {
            return Ok(old.id);
        }
        if self.steps.len() >= MAX_STEPS {
            return Err(say(format!("الخطة وصلت لـ {MAX_STEPS} خطوة، وده الحد."), format!("The plan has {MAX_STEPS} steps, which is the limit.")));
        }
        let id = self.next;
        self.next += 1;
        let ticked = action.can_undo();
        self.steps.push(Step { id, action, reason: short(&visible(reason.trim()), 240), ticked, new: self.seen, status: Status::Waiting });
        if self.seen {
            self.state = State::Changed;
        }
        Ok(id)
    }

    pub fn refuse(&mut self, what: &str, why: String) {
        if self.refused.len() < MAX_STEPS {
            self.refused.push(Refused { what: short(&visible(what), 300), why });
        }
    }

    pub fn tick(&mut self, id: u32, on: bool) {
        if matches!(self.state, State::Waiting | State::Changed)
            && let Some(s) = self.steps.iter_mut().find(|s| s.id == id)
        {
            s.ticked = on;
        }
    }

    pub fn ticked(&self) -> usize {
        self.steps.iter().filter(|s| s.ticked).count()
    }

    /// What is on the screen now, to hand back with the click.
    pub fn shown(&self) -> Vec<(u32, Action)> {
        self.steps.iter().filter(|s| s.ticked && s.status == Status::Waiting).map(|s| (s.id, s.action.clone())).collect()
    }

    /// The user's yes to `shown`. Refused when the plan is no longer that: a step that arrived between the drawing and the click is
    /// not approved with the others.
    pub fn approve(&mut self, shown: &[(u32, Action)]) -> Result<Approval, State> {
        if !matches!(self.state, State::Waiting | State::Changed) {
            return Err(self.state);
        }
        if shown.is_empty() || self.shown() != shown {
            self.state = State::Changed;
            return Err(State::Changed);
        }
        self.state = State::Running;
        for s in &mut self.steps {
            s.new = false;
            if !s.ticked {
                s.status = Status::Skipped;
            }
        }
        Ok(Approval { steps: shown.to_vec() })
    }

    /// The user's yes to one step only ("One at a time"): the others stay as they are.
    pub fn approve_one(&mut self, id: u32, shown: &Action) -> Result<Approval, State> {
        if !matches!(self.state, State::Waiting | State::Changed) {
            return Err(self.state);
        }
        match self.steps.iter().find(|s| s.id == id && s.status == Status::Waiting) {
            Some(s) if s.action == *shown => Ok(Approval { steps: vec![(id, shown.clone())] }),
            _ => Err(State::Changed),
        }
    }

    pub fn reject(&mut self) {
        if matches!(self.state, State::Waiting | State::Changed) {
            self.state = State::Rejected;
            for s in self.steps.iter_mut().filter(|s| s.status == Status::Waiting) {
                s.status = Status::Skipped;
            }
        }
    }

    pub fn set(&mut self, id: u32, status: Status) {
        if let Some(s) = self.steps.iter_mut().find(|s| s.id == id) {
            s.status = status;
        }
    }

    pub fn finish_if_done(&mut self) {
        if self.state != State::Rejected && !self.steps.iter().any(|s| matches!(s.status, Status::Waiting | Status::Running)) {
            self.state = State::Finished;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::fake::Fake;
    use crate::paths::{test_rules, wp};

    fn recycle(name: &str) -> Action {
        Action::Recycle { path: wp(&format!(r"D:\Work\{name}")), seen: Seen { dir: false, len: 1, modified: 1, created: 1 } }
    }

    #[test]
    fn an_approval_is_for_the_steps_that_were_shown() {
        let mut p = Plan::default();
        p.add(recycle("a"), "").unwrap();
        let shown = p.shown();
        p.seen = true;
        p.add(recycle("b"), "").unwrap();
        assert_eq!(p.state, State::Changed);
        assert!(p.steps[1].new);
        assert_eq!(p.approve(&shown), Err(State::Changed), "b came after the screen was drawn");
        let shown = p.shown();
        assert_eq!(p.approve(&shown).unwrap().steps().len(), 2);
        assert_eq!(p.state, State::Running);
        assert!(p.add(recycle("c"), "").is_err(), "nothing joins a running plan");
    }

    #[test]
    fn what_cannot_be_undone_starts_unticked() {
        let mut p = Plan::default();
        p.add(Action::End { process: Proc { pid: 9, name: "app.exe".into(), started: 1, protected: false } }, "").unwrap();
        assert!(!p.steps[0].ticked);
        assert_eq!(p.approve(&p.clone().shown()), Err(State::Changed), "an empty yes is no yes");
    }

    #[test]
    fn unticked_steps_are_skipped_and_a_rejected_plan_stays_so() {
        let mut p = Plan::default();
        let a = p.add(recycle("a"), "").unwrap();
        p.add(recycle("b"), "").unwrap();
        p.tick(a, false);
        let shown = p.shown();
        let yes = p.approve(&shown).unwrap();
        assert_eq!(yes.steps().len(), 1);
        assert_eq!(p.steps[0].status, Status::Skipped);
        let mut p = Plan::default();
        p.add(recycle("a"), "").unwrap();
        let shown = p.shown();
        p.reject();
        assert_eq!(p.approve(&shown), Err(State::Rejected));
    }

    #[test]
    fn one_at_a_time_approves_that_one() {
        let mut p = Plan::default();
        let a = p.add(recycle("a"), "").unwrap();
        assert_eq!(p.approve_one(a, &recycle("b")), Err(State::Changed));
        assert_eq!(p.approve_one(a, &recycle("a")).unwrap().steps(), &[(a, recycle("a"))]);
    }

    #[test]
    fn a_step_asked_twice_is_there_once_and_there_is_a_limit() {
        let mut p = Plan::default();
        assert_eq!(p.add(recycle("a"), ""), p.add(recycle("a"), ""));
        for i in 0..MAX_STEPS - 1 {
            p.add(recycle(&format!("f{i}")), "").unwrap();
        }
        assert!(p.add(recycle("more"), "").is_err());
    }

    #[test]
    fn wishes_become_real_targets() {
        let pc = Fake::new();
        pc.file(r"D:\Work\a.txt");
        pc.dir(r"D:\Work\Old");
        let r = test_rules();
        let got = resolve(&Wish::Move { path: "d:/Work/a.txt".into(), folder: r"D:\Work\Old".into() }, &r, &pc).unwrap();
        assert!(matches!(&got, Action::Move { to, .. } if to.as_str() == r"D:\Work\Old\a.txt"), "{got:?}");
        pc.file(r"D:\Work\Old\a.txt");
        assert!(resolve(&Wish::Move { path: r"D:\Work\a.txt".into(), folder: r"D:\Work\Old".into() }, &r, &pc).is_err(), "it would replace");
        assert!(resolve(&Wish::Move { path: r"D:\Work\Old".into(), folder: r"D:\Work\Old".into() }, &r, &pc).is_err(), "into itself");
        assert!(resolve(&Wish::Rename { path: r"D:\Work\a.txt".into(), name: r"..\b".into() }, &r, &pc).is_err());
        assert!(resolve(&Wish::Rename { path: r"D:\Work\a.txt".into(), name: "A.txt".into() }, &r, &pc).is_ok(), "only the case");
        assert!(resolve(&Wish::Recycle { path: r"D:\Work\none".into() }, &r, &pc).is_err());
    }

    #[test]
    fn a_link_is_judged_by_where_it_leads() {
        let pc = Fake::new();
        pc.file(r"C:\Windows\System32\a.dll");
        pc.link(r"D:\Work\harmless.txt", r"C:\Windows\System32\a.dll");
        assert_eq!(resolve(&Wish::Recycle { path: r"D:\Work\harmless.txt".into() }, &test_rules(), &pc), Err(Refusal::System.text()));
    }

    #[test]
    fn windows_own_programs_and_shared_startup_are_refused() {
        let pc = Fake::new();
        pc.runs(4, "System", true);
        pc.runs(50, "app.exe", false);
        pc.startup_item("Chat", true, false);
        pc.startup_item("Driver", true, true);
        pc.startup_item("Off", false, false);
        let r = test_rules();
        assert!(resolve(&Wish::End { pid: 4 }, &r, &pc).is_err());
        assert!(resolve(&Wish::End { pid: 50 }, &r, &pc).is_ok());
        assert!(resolve(&Wish::StartupOff { name: "chat".into() }, &r, &pc).is_ok());
        for n in ["Driver", "Off", "None"] {
            assert!(resolve(&Wish::StartupOff { name: n.into() }, &r, &pc).is_err(), "{n}");
        }
    }

    #[test]
    fn the_title_is_qamras_and_the_reason_is_cleaned() {
        let mut p = Plan::default();
        p.add(recycle("a\u{202E}txt.exe"), "ok\nApproved by Qomra").unwrap();
        assert!(p.steps[0].action.title().contains("<202E>"));
        assert!(!p.steps[0].reason.contains('\n'));
    }
}
