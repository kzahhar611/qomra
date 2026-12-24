//! A recording: steps with a picture each, the words made for them, and the changes of the review. No keyboard is ever heard here:
//! a [`Click`] has no field for one.

mod store;
mod words;

pub use store::{Live, Store, Summary};
pub use words::{Click, MouseButton, Role, tidy, title_and_detail};

use serde::{Deserialize, Serialize};

use crate::doc::{Area, COLORS, Object, Shape};
use crate::report::Guide;

/// ready -> recording <-> paused -> review -> exported. A recording found as `Recording` or `Paused` with nobody recording it is what
/// a crash left ([`Summary::recovered`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    Recording,
    Paused,
    Review,
    Exported,
}

impl State {
    pub fn can_become(self, to: State) -> bool {
        use State::*;
        matches!((self, to), (Recording, Paused | Review) | (Paused, Recording | Review) | (Review, Exported | Recording) | (Exported, Review | Exported))
    }
}

/// A step's picture: the file as it was taken, and what the review drew on it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shot {
    pub file: String,
    #[serde(default)]
    pub objects: Vec<Object>,
    #[serde(default)]
    pub crop: Option<Area>,
    #[serde(default)]
    pub inserted: Vec<String>,
}

impl Shot {
    /// A picture with the clicked element framed.
    pub fn marked(file: String, element: Option<Area>) -> Shot {
        let objects = element.map(|at| Object { id: 1, color: COLORS[0], width: 4., shape: Shape::Rect { at: at.grown(4.) } }).into_iter().collect();
        Shot { file, objects, crop: None, inserted: Vec::new() }
    }

    fn files(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.file).chain(&self.inserted)
    }
}

/// Why a step made by a click has no picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoPicture {
    /// It could not be made sure that no password box was in it.
    Unsure,
    /// The program itself blocks capture, or Windows gave no picture.
    Blocked,
    /// The click was looked at too late: a picture would have shown what came after it.
    Late,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub id: u64,
    pub title: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub shot: Option<Shot>,
    #[serde(default)]
    pub no_picture: Option<NoPicture>,
    /// What the words were made of: kept so that a second click can make a double click of it. None for a step written by hand.
    #[serde(default)]
    pub click: Option<Click>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub version: u32,
    pub id: String,
    pub state: State,
    pub arabic: bool,
    /// Unix seconds.
    pub started: u64,
    /// Recorded time, the pauses left out.
    pub millis: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub intro: String,
    pub steps: Vec<Step>,
    next: u64,
}

pub const VERSION: u32 = 1;

impl Session {
    pub fn new(id: String, arabic: bool, started: u64) -> Session {
        Session { version: VERSION, id, state: State::Recording, arabic, started, millis: 0, title: String::new(), intro: String::new(), steps: Vec::new(), next: 1 }
    }

    fn take_id(&mut self) -> u64 {
        let id = self.next;
        self.next += 1;
        id
    }

    /// Changes the state when the change is one there is.
    pub fn become_(&mut self, to: State) -> bool {
        let ok = self.state == to || self.state.can_become(to);
        if ok {
            self.state = to;
        }
        ok
    }

    /// A click as a step. The second click of a double click changes the step of the first (its picture, taken before anything
    /// happened, is the one to keep) and gives false: the picture that came with it is not needed.
    pub fn click(&mut self, click: Click, shot: Option<Shot>, no_picture: Option<NoPicture>) -> bool {
        if let Some(last) = self.steps.last_mut()
            && let Some(first) = last.click.as_mut()
            && first.doubled_by(&click)
        {
            first.double = true;
            (last.title, last.detail) = title_and_detail(first, self.arabic);
            return false;
        }
        let (title, detail) = title_and_detail(&click, self.arabic);
        let id = self.take_id();
        self.steps.push(Step { id, title, detail, shot, no_picture, click: Some(click) });
        true
    }

    fn place(&self, id: u64) -> Option<usize> {
        self.steps.iter().position(|s| s.id == id)
    }

    pub fn step(&self, id: u64) -> Option<&Step> {
        self.steps.iter().find(|s| s.id == id)
    }

    /// The guide with its pictures finished. `progress` is told which step is being drawn. A picture that cannot be read fails the
    /// report: a guide that lost a picture without a word would be sent as whole.
    pub fn guide(&self, store: &Store, mut progress: impl FnMut(usize, usize)) -> anyhow::Result<Guide> {
        use anyhow::Context as _;
        let mut steps = Vec::with_capacity(self.steps.len());
        for (i, s) in self.steps.iter().enumerate() {
            progress(i + 1, self.steps.len());
            let picture = match &s.shot {
                Some(shot) => {
                    let p = crate::render::draw(&store.document(&self.id, shot).with_context(|| format!("step {}", i + 1))?)?;
                    Some(crate::report::StepPicture { png: crate::file::png(&p)?, w: p.w, h: p.h })
                }
                None => None,
            };
            steps.push(crate::report::GuideStep { title: s.title.clone(), detail: s.detail.clone(), picture });
        }
        Ok(Guide { title: self.title.clone(), intro: self.intro.clone(), arabic: self.arabic, steps })
    }
}

/// The review: a session whose steps are changed, with a way back.
pub struct Review {
    session: Session,
    undo: Vec<Vec<Step>>,
}

impl Review {
    pub fn new(session: Session) -> Review {
        Review { session, undo: Vec::new() }
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    /// The words on top of the report and the state: not steps, so not in Undo.
    pub fn session_mut(&mut self) -> &mut Session {
        &mut self.session
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    fn change<R>(&mut self, f: impl FnOnce(&mut Session) -> R) -> R {
        let before = self.session.steps.clone();
        let r = f(&mut self.session);
        if before != self.session.steps {
            self.undo.push(before);
            if self.undo.len() > 100 {
                self.undo.remove(0);
            }
        }
        r
    }

    pub fn undo(&mut self) -> bool {
        let Some(back) = self.undo.pop() else { return false };
        self.session.steps = back;
        true
    }

    pub fn rename(&mut self, id: u64, title: &str, detail: &str) {
        self.change(|s| {
            if let Some(i) = s.place(id) {
                s.steps[i].title = title.trim().to_string();
                s.steps[i].detail = detail.trim().to_string();
            }
        });
    }

    pub fn set_shot(&mut self, id: u64, shot: Shot) {
        self.change(|s| {
            if let Some(i) = s.place(id) {
                s.steps[i].shot = Some(shot);
                s.steps[i].no_picture = None;
            }
        });
    }

    /// One place up (-1) or down (1); false at the end of the list.
    pub fn nudge(&mut self, id: u64, by: isize) -> bool {
        self.change(|s| {
            let Some(i) = s.place(id) else { return false };
            let Some(to) = i.checked_add_signed(by).filter(|t| *t < s.steps.len()) else { return false };
            s.steps.swap(i, to);
            true
        })
    }

    /// Dropped on another step: it takes that one's place, and the others make room.
    pub fn drop_on(&mut self, id: u64, on: u64) {
        self.change(|s| {
            let (Some(from), Some(to)) = (s.place(id), s.place(on)) else { return };
            let step = s.steps.remove(from);
            s.steps.insert(to, step);
        });
    }

    pub fn delete(&mut self, ids: &[u64]) {
        self.change(|s| s.steps.retain(|x| !ids.contains(&x.id)));
    }

    /// Several steps as one, where the first of them was: the titles and explanations together, and the last picture there is (how
    /// it looked when it was done).
    pub fn merge(&mut self, ids: &[u64]) -> Option<u64> {
        self.change(|s| {
            let parts: Vec<Step> = s.steps.iter().filter(|x| ids.contains(&x.id)).cloned().collect();
            let first = parts.first().filter(|_| parts.len() > 1)?;
            let at = s.place(first.id)?;
            let join = |f: fn(&Step) -> &str, by: &str| {
                let mut seen: Vec<&str> = Vec::new();
                for t in parts.iter().map(f).filter(|t| !t.is_empty()) {
                    if !seen.contains(&t) {
                        seen.push(t);
                    }
                }
                seen.join(by)
            };
            let step = Step {
                id: first.id,
                title: join(|x| &x.title, if s.arabic { "، وبعدين " } else { ", then " }),
                detail: join(|x| &x.detail, "\n"),
                shot: parts.iter().rev().find_map(|x| x.shot.clone()),
                no_picture: None,
                click: None,
            };
            let id = step.id;
            s.steps.retain(|x| !ids.contains(&x.id));
            s.steps.insert(at, step);
            Some(id)
        })
    }

    /// A step written by hand, after `after` or at the end.
    pub fn add(&mut self, after: Option<u64>, title: &str, detail: &str) -> u64 {
        self.change(|s| {
            let id = s.take_id();
            let at = after.and_then(|a| s.place(a)).map_or(s.steps.len(), |i| i + 1);
            s.steps.insert(at, Step { id, title: title.trim().into(), detail: detail.trim().into(), shot: None, no_picture: None, click: None });
            id
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click(name: &str, at: (i32, i32), ms: u64) -> Click {
        Click { name: name.into(), window: "طلب جديد".into(), app: "orders.exe".into(), role: Role::Button, at, ms, ..Default::default() }
    }

    fn review(names: &[&str]) -> Review {
        let mut s = Session::new("r-1".into(), true, 0);
        for (i, n) in names.iter().enumerate() {
            assert!(s.click(click(n, (i as i32 * 100, 0), i as u64 * 5000), Some(Shot::marked(format!("p{i}.png"), None)), None));
        }
        Review::new(s)
    }

    fn titles(r: &Review) -> Vec<&str> {
        r.session().steps.iter().map(|s| s.title.as_str()).collect()
    }

    #[test]
    fn the_second_click_of_a_double_click_is_not_a_step() {
        let mut s = Session::new("r".into(), true, 0);
        assert!(s.click(click("ملف", (10, 10), 1000), None, None));
        assert!(!s.click(click("ملف", (12, 11), 1300), None, None));
        assert_eq!(s.steps.len(), 1);
        assert_eq!(s.steps[0].title, "اضغط مرتين على «ملف»");
        assert!(s.click(click("ملف", (12, 11), 1500), None, None), "a third click is a step of its own");
        assert!(s.click(click("ملف", (12, 11), 9000), None, None), "and so is a late one");
        assert!(s.click(click("ملف", (90, 11), 9100), None, None), "and one elsewhere");
    }

    #[test]
    fn the_states_go_one_way_and_a_crash_can_be_reviewed() {
        use State::*;
        let mut s = Session::new("r".into(), true, 0);
        assert!(!s.become_(Exported), "not without a review");
        assert!(s.become_(Paused) && s.become_(Recording) && s.become_(Review) && s.become_(Exported) && s.become_(Review));
        assert!(!s.become_(Paused));
        assert!(s.become_(Recording), "«Keep recording»");
    }

    #[test]
    fn steps_are_moved_and_the_ends_hold() {
        let mut r = review(&["ا", "ب", "ج"]);
        let ids: Vec<u64> = r.session().steps.iter().map(|s| s.id).collect();
        assert!(!r.nudge(ids[0], -1) && !r.nudge(ids[2], 1));
        assert!(!r.can_undo());
        assert!(r.nudge(ids[2], -1));
        assert_eq!(titles(&r), ["اضغط «ا»", "اضغط «ج»", "اضغط «ب»"]);
        r.undo();
        r.drop_on(ids[0], ids[2]);
        assert_eq!(titles(&r), ["اضغط «ب»", "اضغط «ج»", "اضغط «ا»"]);
        r.drop_on(ids[0], ids[1]);
        assert_eq!(titles(&r), ["اضغط «ا»", "اضغط «ب»", "اضغط «ج»"]);
    }

    #[test]
    fn a_deleted_step_comes_back_with_undo() {
        let mut r = review(&["ا", "ب", "ج"]);
        let before = r.session().steps.clone();
        r.delete(&[before[0].id, before[2].id]);
        assert_eq!(titles(&r), ["اضغط «ب»"]);
        assert!(r.undo());
        assert_eq!(r.session().steps, before);
        assert!(!r.undo());
    }

    #[test]
    fn merged_steps_keep_their_words_and_the_last_picture() {
        let mut r = review(&["ا", "ب", "ج"]);
        let ids: Vec<u64> = r.session().steps.iter().map(|s| s.id).collect();
        assert_eq!(r.merge(&[ids[0]]), None);
        assert_eq!(r.merge(&[ids[2], ids[0]]), Some(ids[0]));
        assert_eq!(titles(&r), ["اضغط «ا»، وبعدين اضغط «ج»", "اضغط «ب»"]);
        let s = &r.session().steps[0];
        assert_eq!(s.shot.as_ref().unwrap().file, "p2.png");
        assert_eq!(s.detail, "في نافذة «طلب جديد»", "said once");
        r.undo();
        assert_eq!(r.session().steps.len(), 3);
    }

    #[test]
    fn an_added_step_stands_after_the_chosen_one() {
        let mut r = review(&["ا", "ب"]);
        let first = r.session().steps[0].id;
        let id = r.add(Some(first), " راجع ", "");
        assert_eq!(titles(&r), ["اضغط «ا»", "راجع", "اضغط «ب»"]);
        r.rename(id, "راجع البيانات", " مع العميل ");
        assert_eq!(r.session().steps[1].detail, "مع العميل");
        r.add(None, "النهاية", "");
        assert_eq!(titles(&r)[3], "النهاية");
    }

    #[test]
    fn the_clicked_element_is_framed_and_the_frame_can_be_changed() {
        let s = Shot::marked("a.png".into(), Some(Area::new(10., 10., 20., 20.)));
        assert_eq!(s.objects[0].bounds(), Area::new(6., 6., 28., 28.));
        assert!(Shot::marked("a.png".into(), None).objects.is_empty());
    }
}
