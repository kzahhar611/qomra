//! Freeing a file (SC-50): which programs hold it, asking them to close, ending one only after a question that names what is lost,
//! and as the last way out Windows deleting the file at the next restart. What Windows itself holds is never closed. Which program
//! may be closed and which file may be deleted is decided in `qamra_clean::lock`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use qamra_clean::clean::Outcome;
use qamra_clean::lock::{Standing, may_delete};
use qamra_clean::paths::{WinPath, is_link};
use qamra_clean::restart::{Ours, Request};
use qamra_clean::win::{self, Elevated, Holder, Holders};
use rf_core::qamra::{Page, tr};

use super::cleaning::parts::{Look, badge, button, card, check, head, page, row, sub, title, words};
use super::cleaning::{fill, name_of, parent_of, shown};
use crate::folder_view::{FolderEvent, FolderView};
use rf_core::Location;
use crate::prompt::{self, Kind};
use crate::theme::{self, Palette};
use crate::qamra::text::{own, para};

/// How long a program is given to close (it may be asking to save).
const PATIENCE: Duration = Duration::from_secs(20);

/// The file the next page that opens is about.
static ASKED: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Opens the page about `path`, from the files' menu.
pub fn open_for(path: PathBuf, cx: &mut Context<FolderView>) {
    *ASKED.lock().unwrap() = Some(path);
    // a page that is open already is the one that comes to the front: it takes the item at its next drawing
    cx.defer(|cx| cx.refresh_windows());
    cx.emit(FolderEvent::OpenInNewTab(Location::Qomra(Page::Unlock)));
}

pub(super) fn view(folder: WeakEntity<FolderView>, _window: &mut Window, cx: &mut App) -> AnyView {
    let asked = ASKED.lock().unwrap().take();
    cx.new(|cx| {
        let mut v = UnlockView {
            folder,
            target: None,
            state: State::Empty,
            waiting: Vec::new(),
            stubborn: HashSet::new(),
            ended: None,
            pending: Vec::new(),
            picked: HashSet::new(),
            note: None,
            busy: false,
            turn: 0,
            watch: None,
        };
        v.read_pending(cx);
        if let Some(p) = asked {
            v.look(p, cx);
        }
        v
    })
    .into()
}

struct Target {
    path: PathBuf,
    is_dir: bool,
    /// Whether this page may delete it.
    deletable: bool,
    /// Whether Windows can be asked to delete it at the next restart (files on this PC's drives).
    at_restart: bool,
}

enum State {
    /// No file chosen.
    Empty,
    Looking,
    Found(Holders),
    /// In the Recycle Bin, with the way back.
    Deleted(Option<PathBuf>),
}

struct UnlockView {
    folder: WeakEntity<FolderView>,
    target: Option<Target>,
    state: State,
    /// Programs asked to close, and since when.
    waiting: Vec<(u32, Instant)>,
    /// Programs that were asked and did not close (or have no window to ask).
    stubborn: HashSet<u32>,
    /// The last program that closed, and whether it was ended.
    ended: Option<(String, bool)>,
    /// Files waiting for the next restart.
    pending: Vec<PathBuf>,
    picked: HashSet<PathBuf>,
    note: Option<String>,
    /// One piece of work at a time: the buttons rest meanwhile.
    busy: bool,
    /// Counts the files looked at: an answer about an earlier one is dropped.
    turn: u64,
    watch: Option<Task<()>>,
}

fn record() -> Option<PathBuf> {
    crate::settings::local_data_dir().map(|d| d.join("qamra-restart.json"))
}

/// Ours that still wait. The record is written anew when some are done.
fn waiting_now() -> Vec<PathBuf> {
    let Some(file) = record() else { return Vec::new() };
    let ours = Ours::load(&file);
    if ours.delete.is_empty() {
        return Vec::new();
    }
    let Ok(pairs) = win::pending() else { return Vec::new() };
    let still = ours.still_waiting(&pairs);
    if still != ours
        && let Err(e) = still.save(&file)
    {
        log::warn!("unlock: the list of files waiting for a restart was not saved: {e}");
    }
    still.delete
}

impl UnlockView {
    fn job<T: Send + 'static>(&mut self, job: impl FnOnce() -> T + Send + 'static, then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static, cx: &mut Context<Self>) {
        self.busy = true;
        let turn = self.turn;
        cx.spawn(async move |this, cx| {
            let out = cx.background_executor().spawn(async move { job() }).await;
            let _ = this.update(cx, |v, cx| {
                if v.turn == turn {
                    v.busy = false;
                    then(v, out, cx);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn read_pending(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let list = cx.background_executor().spawn(async move { waiting_now() }).await;
            let _ = this.update(cx, |v, cx| {
                v.picked.retain(|p| list.contains(p));
                v.pending = list;
                cx.notify();
            });
        })
        .detach();
    }

    /// Looks at another file.
    fn look(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.turn += 1;
        self.waiting.clear();
        self.stubborn.clear();
        self.ended = None;
        self.note = None;
        self.watch = None;
        self.target = None;
        self.state = State::Looking;
        self.job(
            move || {
                // (a link is shown as what it leads to, and that is not deleted for the link's sake)
                let link = std::fs::symlink_metadata(&path).is_ok_and(|m| is_link(&m));
                let path = win::real(&path)?;
                let rules = win::rules();
                let target = Target {
                    is_dir: path.is_dir(),
                    deletable: !link && WinPath::of(&path).is_ok_and(|p| may_delete(&p, &rules)),
                    at_restart: win::deletable(&path),
                    path,
                };
                let holders = win::holders(&target.path);
                Some((target, holders))
            },
            |v, r, _| match r {
                Some((t, h)) => {
                    v.target = Some(t);
                    v.state = State::Found(h);
                }
                None => {
                    v.state = State::Empty;
                    v.note = Some(tr("الملف ده مش موجود، أو مش على قرص في الجهاز ده.", "That file is not there, or it is not on a drive of this PC.").into());
                }
            },
            cx,
        );
    }

    /// Asks again who holds the same file.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.target.as_ref().map(|t| t.path.clone()) else { return };
        self.job(
            move || {
                let there = std::fs::symlink_metadata(&path).is_ok();
                (there, if there { win::holders(&path) } else { Holders::default() })
            },
            |v, (there, h), _| {
                if !there {
                    v.target = None;
                    v.state = State::Empty;
                    v.note = Some(tr("الملف مبقاش موجود.", "The file is not there any more.").into());
                    return;
                }
                v.waiting.retain(|(pid, _)| h.list.iter().any(|x| x.facts.pid == *pid));
                v.state = State::Found(h);
            },
            cx,
        );
    }

    fn ask_to_close(&mut self, h: &Holder, cx: &mut Context<Self>) {
        let (f, pid) = (h.facts.clone(), h.facts.pid);
        self.note = None;
        self.job(
            move || win::ask_to_close(&f),
            move |v, r, cx| match r {
                // (it closed meanwhile, or is another program now)
                None => v.refresh(cx),
                Some(0) => {
                    v.stubborn.insert(pid);
                    v.note = Some(tr("البرنامج ده ملوش نافذة نطلب منها القفل.", "This app has no window to ask.").into());
                }
                Some(_) => {
                    v.waiting.push((pid, Instant::now()));
                    v.wait(cx);
                }
            },
            cx,
        );
    }

    /// Watches the programs that were asked until each closed or its time is up.
    fn wait(&mut self, cx: &mut Context<Self>) {
        if self.watch.is_some() {
            return;
        }
        self.watch = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                let Ok(ask) = this.update(cx, |v, _| {
                    let State::Found(h) = &v.state else { return Vec::new() };
                    h.list.iter().filter(|x| v.waiting.iter().any(|(pid, _)| *pid == x.facts.pid)).map(|x| x.facts.clone()).collect::<Vec<_>>()
                }) else {
                    return;
                };
                let gone: Vec<(u32, String)> =
                    cx.background_executor().spawn(async move { ask.into_iter().filter(|f| !win::running(f)).map(|f| (f.pid, f.name)).collect() }).await;
                let Ok(more) = this.update(cx, |v, cx| {
                    for (pid, name) in &gone {
                        v.waiting.retain(|(p, _)| p != pid);
                        v.ended = Some((name.clone(), false));
                    }
                    let late: Vec<u32> = v.waiting.iter().filter(|(_, at)| at.elapsed() > PATIENCE).map(|(p, _)| *p).collect();
                    v.waiting.retain(|(p, _)| !late.contains(p));
                    let any_late = !late.is_empty();
                    v.stubborn.extend(late);
                    // (a job under way tells its own news; the next look comes with it or with this one)
                    if !gone.is_empty() || any_late {
                        v.refresh(cx);
                    }
                    let more = !v.waiting.is_empty();
                    if !more {
                        v.watch = None;
                    }
                    cx.notify();
                    more
                }) else {
                    return;
                };
                if !more {
                    return;
                }
            }
        }));
    }

    fn ask_and_end(&mut self, h: &Holder, window: &mut Window, cx: &mut Context<Self>) {
        let (f, app) = (h.facts.clone(), shown(&h.facts.name));
        let q = fill(tr("تقفل {app} بالقوة؟", "Force {app} to close?"), &[("{app}", &app)]);
        // (the process id too: two windows of one program have one name)
        let text = fill(tr("أي شغل مش محفوظ في {app} (PID {pid}) هيضيع.", "Any unsaved work in {app} (PID {pid}) will be lost."), &[("{app}", &app), ("{pid}", &f.pid.to_string())]);
        let labels = vec![(tr("اقفله بالقوة", "Force close").into(), Kind::Danger), (tr("رجوع", "Back").into(), Kind::Normal)];
        let rx = prompt::pick_rich_with_default(q, text, None, labels, 1, window, cx);
        let turn = self.turn;
        cx.spawn(async move |this, cx| {
            if rx.await != Ok(0) {
                return;
            }
            let _ = this.update(cx, |v, cx| {
                if v.turn != turn {
                    return;
                }
                let name = f.name.clone();
                v.job(
                    move || win::end(&f),
                    move |v, r, cx| {
                        match r {
                            Ok(()) => v.ended = Some((name, true)),
                            Err(e) => {
                                log::info!("unlock: a program was not ended: {e:#}");
                                v.note = Some(fill(tr("Windows ما قفلش {app}.", "Windows did not close {app}."), &[("{app}", &shown(&name))]));
                            }
                        }
                        v.refresh(cx);
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    fn ask_and_trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.target.as_ref().filter(|t| t.deletable).map(|t| t.path.clone()) else { return };
        let q = fill(tr("تنقل {name} للسلة؟", "Move {name} to the trash?"), &[("{name}", &shown(&name_of(&path)))]);
        let labels = vec![(tr("انقل للسلة", "Move to trash").into(), Kind::Primary), (tr("رجوع", "Back").into(), Kind::Normal)];
        let rx = prompt::pick_rich(q, tr("هتقدر ترجّعه من السلة لحد ما تفضّيها.", "You can restore it from the trash until you empty it.").to_string(), None, labels, window, cx);
        let turn = self.turn;
        cx.spawn(async move |this, cx| {
            if rx.await != Ok(0) {
                return;
            }
            let _ = this.update(cx, |v, cx| {
                if v.turn != turn {
                    return;
                }
                v.job(
                    move || win::trash(&path),
                    |v, out, cx| {
                        let why = match out {
                            Outcome::Moved(to) => {
                                v.state = State::Deleted(to);
                                return;
                            }
                            Outcome::InUse => tr("لسه فيه برنامج بيستخدمه.", "An app still uses it."),
                            Outcome::NoRoomInBin => tr("السلة مش هتاخده من غير مسح نهائي، فسيبناه مكانه.", "The trash can't take it without deleting something for good, so it stayed."),
                            Outcome::Refused(_) => tr("ده مكان محمي أو جواه روابط، فسيبناه مكانه.", "It is a protected place or has links in it, so it stayed."),
                            _ => tr("Windows ما نقلوش.", "Windows did not move it."),
                        };
                        v.note = Some(why.into());
                        v.refresh(cx);
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    fn undo(&mut self, bin: PathBuf, cx: &mut Context<Self>) {
        let Some(path) = self.target.as_ref().map(|t| t.path.clone()) else { return };
        let pair = [(path.clone(), bin)];
        self.job(
            move || win::undo(&pair).0 == 1,
            move |v, back, cx| {
                if back {
                    v.look(path, cx);
                } else {
                    v.note = Some(tr("ما رجعش. هتلاقيه في السلة.", "It could not be put back. It is in the trash.").into());
                }
            },
            cx,
        );
    }

    fn ask_restart_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.target.as_ref().filter(|t| t.deletable && t.at_restart).map(|t| t.path.clone()) else { return };
        let labels = vec![(tr("امسحه عند إعادة التشغيل", "Delete at restart").into(), Kind::Danger), (tr("رجوع", "Back").into(), Kind::Normal)];
        let text = format!(
            "{}\n{} {}",
            shown(&path.display().to_string()),
            tr("مش هيعدّي على السلة. تقدر تلغي قبل ما تعيد التشغيل.", "It won't go to the trash. You can cancel before you restart."),
            tr("Windows هيطلب صلاحية المسؤول.", "Windows will ask for administrator rights.")
        );
        let rx = prompt::pick_rich_with_default(tr("يتمسح نهائي عند إعادة التشغيل؟", "Delete permanently at restart?"), text, None, labels, 1, window, cx);
        let turn = self.turn;
        cx.spawn(async move |this, cx| {
            if rx.await != Ok(0) {
                return;
            }
            let _ = this.update(cx, |v, cx| {
                if v.turn != turn {
                    return;
                }
                v.job(
                    move || {
                        // (noted before it is asked for: what Windows took and Qomra did not note could not be cancelled here)
                        let note = || {
                            record().is_some_and(|file| {
                                let mut ours = Ours::load(&file);
                                ours.add(path.clone());
                                ours.save(&file).is_ok()
                            })
                        };
                        let r = if note() { win::elevated(&Request::Delete(path.clone())) } else { Elevated::Failed };
                        // (again: another tab may have tidied the record while Windows was asking)
                        if r == Elevated::Done && !note() {
                            log::warn!("unlock: a file that waits for a restart is not in the record");
                        }
                        (r, waiting_now())
                    },
                    |v, (r, list), _| {
                        v.pending = list;
                        v.told(r, tr("هيتمسح لما تعيد تشغيل الجهاز.", "It will be deleted when you restart."));
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    fn told(&mut self, r: Elevated, done: &'static str) {
        self.note = Some(
            match r {
                Elevated::Done => done,
                Elevated::Declined => tr("ما اتعملش حاجة: صلاحية المسؤول اترفضت.", "Nothing was done: administrator rights were declined."),
                Elevated::Failed => tr("Windows ما قبلش الطلب، وما اتغيّرش حاجة.", "Windows did not take the request."),
            }
            .into(),
        );
    }

    fn cancel_pending(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.job(
            move || (win::elevated(&Request::Cancel(paths)), waiting_now()),
            |v, (r, list), _| {
                v.picked.retain(|p| list.contains(p));
                v.pending = list;
                v.told(r, tr("اتلغى، والملف هيفضل مكانه.", "Cancelled. The file stays."));
            },
            cx,
        );
    }

    fn pick(&mut self, dir: bool, cx: &mut Context<Self>) {
        let (tx, rx) = futures::channel::oneshot::channel::<Option<PathBuf>>();
        let title = if dir { tr("اختار الفولدر", "Choose the folder") } else { tr("اختار الملف", "Choose the file") };
        rf_win::sta::run(move |owner| {
            let kind = if dir { rf_win::dialogs::Pick::Folder } else { rf_win::dialogs::Pick::FileInUse };
            let _ = tx.send(rf_win::dialogs::pick(owner, title, kind));
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Some(p)) = rx.await {
                let _ = this.update(cx, |v, cx| v.look(p, cx));
            }
        })
        .detach();
    }

    fn show_place(&self, path: &Path, cx: &mut Context<Self>) {
        let Some(dir) = path.parent().map(Path::to_path_buf) else { return };
        let name = name_of(path);
        super::window::go(&self.folder, FolderEvent::OpenInNewTabSelecting(Location::Path(dir), name), cx);
    }

    // ---- drawing

    fn choosers(&self, first: Look, p: &Palette, cx: &mut Context<Self>) -> Div {
        row()
            .child(button("un-file", tr("اختار ملف", "Choose a file"), first, true, p).on_click(cx.listener(|v, _, _, cx| v.pick(false, cx))))
            .child(button("un-dir", tr("اختار فولدر", "Choose a folder"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.pick(true, cx))))
    }

    fn empty(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        v_flex()
            .gap_4()
            .child(head(
                tr("ملف مش راضي يتمسح أو يتنقل؟", "A file that won't delete or move?"),
                tr("نقولك مين فاتحه، ونساعدك تفكّه.", "See which app has it open, and free it."),
                p,
            ))
            .child(
                v_flex().w_full().py_8().gap_3().items_center().rounded(theme::RADIUS_SM).border_1().border_dashed().border_color(p.border).bg(p.card_bg)
                    .child(Icon::new(L::LockOpen).size(px(28.)).text_color(p.text_tertiary))
                    .child(sub(tr("اسحب ملف أو فولدر هنا، أو اختاره.", "Drop a file or a folder here, or choose one."), p))
                    .child(self.choosers(Look::Primary, p, cx)),
            )
    }

    fn holder(&self, h: &Holder, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let pid = h.facts.pid;
        let waiting = self.waiting.iter().any(|(x, _)| *x == pid);
        let stubborn = self.stubborn.contains(&pid);
        let mut what = match h.standing {
            Standing::Protected => tr("ده جزء من Windows، وقفله ممكن يوقّف الجهاز", "This is part of Windows. Closing it could stop your PC").to_string(),
            Standing::Service => tr("خدمة شغالة في الخلفية، ومش بنقفل الخدمات من هنا", "A background service. Services are not closed from here").to_string(),
            Standing::NoAccess => tr("شغال بصلاحيات المسؤول أو لمستخدم تاني، فاقفله من عنده", "It runs with administrator rights or for another user, so close it there").to_string(),
            Standing::Own => tr("قمرة نفسها فاتحاه. اقفل المعاينة أو التبويب اللي فيه الملف", "Qomra itself has it open. Close the preview or the tab that shows it").to_string(),
            Standing::Closable if waiting => tr("لو سألك تحفظ، احفظ شغلك", "If it asks you to save, save your work").to_string(),
            Standing::Closable if stubborn => tr("ممكن يكون فيه شغل مش محفوظ", "It may have unsaved work").to_string(),
            Standing::Closable => h.facts.exe.as_deref().map(shown).unwrap_or_default(),
        };
        if let Some(first) = h.files.first() {
            let more = h.files.len() - 1;
            let names = if more == 0 { shown(&name_of(first)) } else { fill(tr("{f} و{n} غيره", "{f} and {n} more"), &[("{f}", &shown(&name_of(first))), ("{n}", &more.to_string())]) };
            what = format!("{what} · {names}");
        }
        let (state, bad) = match h.standing {
            Standing::Closable if waiting => (tr("مستنيين", "Waiting"), false),
            Standing::Closable if stubborn => (tr("لسه فاتحه", "Still open"), true),
            Standing::Protected => (tr("محمي", "Protected"), false),
            _ => (tr("فاتحه", "Has it open"), false),
        };
        let id = |s: &str| SharedString::from(format!("un-{s}-{pid}"));
        let mut c = card(p)
            .child(Icon::new(if h.standing == Standing::Closable { L::AppWindow } else { L::Shield }).size(px(20.)).text_color(p.text_secondary))
            .child(words(own(shown(&h.facts.name)), what, p))
            .child(badge(state, bad, p));
        if h.standing == Standing::Closable {
            let free = !self.busy;
            if waiting {
                c = c.child(button(id("stop"), tr("بطّل انتظار", "Stop waiting"), Look::Plain, true, p).on_click(cx.listener(move |v, _, _, cx| {
                    v.waiting.retain(|(x, _)| *x != pid);
                    v.stubborn.insert(pid);
                    cx.notify();
                })));
            } else {
                let h1 = h.clone();
                c = c.child(button(id("ask"), if stubborn { tr("اطلب تاني", "Ask again") } else { tr("اطلب قفله", "Ask it to close") }, if stubborn { Look::Plain } else { Look::Primary }, free, p).when(free, |d| {
                    d.on_click(cx.listener(move |v, _, _, cx| v.ask_to_close(&h1, cx)))
                }));
                if stubborn {
                    let h2 = h.clone();
                    c = c.child(button(id("end"), tr("اقفله بالقوة", "Force it to close"), Look::Danger, free, p).when(free, |d| d.on_click(cx.listener(move |v, _, w, cx| v.ask_and_end(&h2, w, cx)))));
                }
            }
        }
        c.into_any_element()
    }

    fn found(&self, t: &Target, h: &Holders, p: &Palette, cx: &mut Context<Self>) -> Div {
        let name = shown(&name_of(&t.path));
        let held = !h.list.is_empty() || h.held_by_unknown;
        let free = !self.busy;
        let only_protected = !h.list.is_empty() && h.list.iter().all(|x| x.standing != Standing::Closable);
        let restart = t.deletable && t.at_restart && held;
        let line = if !held {
            match &self.ended {
                Some((app, false)) => fill(tr("{app} قفل عادي، ومفيش حاجة فاتحاه دلوقتي.", "{app} closed normally, and nothing has it open now."), &[("{app}", &shown(app))]),
                Some((app, true)) => fill(tr("{app} اتقفل بالقوة، ومفيش حاجة فاتحاه دلوقتي.", "{app} was forced to close, and nothing has it open now."), &[("{app}", &shown(app))]),
                None => tr("تقدر تمسحه أو تنقله عادي.", "You can delete or move it as usual.").to_string(),
            }
        } else if h.list.is_empty() {
            tr("فيه حاجة فاتحاه، بس Windows ما قالش مين.", "Something has it open, but Windows did not say what.").to_string()
        } else if !self.waiting.is_empty() {
            tr("طلبنا منه يقفل. لو سألك تحفظ، احفظ شغلك.", "We asked it to close. If it asks you to save, save your work.").to_string()
        } else if only_protected && restart && h.list.iter().any(|x| x.standing == Standing::Protected) {
            tr("Windows نفسه بيستخدمه. الأأمن نمسحه عند إعادة التشغيل.", "Windows itself is using it. Deleting it at restart is the safe way.").to_string()
        } else if h.list.iter().any(|x| self.stubborn.contains(&x.facts.pid)) {
            tr("ما قفلش. ممكن يكون فيه شغل مش محفوظ.", "It did not close. It may have unsaved work.").to_string()
        } else {
            tr("فيه برنامج فاتحه. دي أسهل الحلول بالترتيب.", "An app has it open. Start with the easiest fix.").to_string()
        };
        let head_text = if held { tr("{name} مفتوح في برنامج", "{name} is in use") } else { tr("{name} مش مفتوح في أي برنامج", "Nothing has {name} open") };
        let mut out = v_flex()
            .gap_4()
            .child(head(fill(head_text, &[("{name}", &name)]), line, p))
            .child(sub(own(shown(&parent_of(&t.path))), p));
        if h.partial {
            out = out.child(sub(tr("الفولدر كبير، فالقايمة ممكن تكون ناقصة.", "The folder is large, so this list may not be complete."), p));
        }
        if !h.list.is_empty() {
            out = out.child(v_flex().gap_2().children(h.list.iter().map(|x| self.holder(x, p, cx))));
        }
        let mut actions = row();
        if !held && t.deletable {
            actions = actions.child(button("un-trash", tr("انقله للسلة", "Move it to trash"), Look::Primary, free, p).when(free, |d| d.on_click(cx.listener(|v, _, w, cx| v.ask_and_trash(w, cx)))));
        }
        if held {
            actions = actions.child(button("un-again", tr("جرّب تاني", "Check again"), Look::Plain, free, p).when(free, |d| {
                d.on_click(cx.listener(|v, _, _, cx| {
                    v.note = None;
                    v.refresh(cx);
                }))
            }));
        }
        if restart && !self.pending.contains(&t.path) {
            actions = actions.child(
                button("un-restart", tr("امسحه عند إعادة التشغيل", "Delete at restart"), Look::Plain, free, p).when(free, |d| d.on_click(cx.listener(|v, _, w, cx| v.ask_restart_delete(w, cx)))),
            );
        }
        let path = t.path.clone();
        actions = actions
            .child(button("un-place", tr("افتح مكانه", "Open its location"), Look::Plain, true, p).on_click(cx.listener(move |v, _, _, cx| v.show_place(&path, cx))))
            .child(self.leave(p, cx));
        out = out.child(actions);
        if !t.deletable {
            out = out.child(sub(tr("ده تبع Windows أو البرامج أو فولدر أساسي، فمش بنمسحه من هنا.", "It belongs to Windows or to apps, or it is one of your main folders, so it is not deleted from here."), p));
        } else if held && t.is_dir {
            out = out.child(sub(tr("المسح عند إعادة التشغيل للملفات بس، مش للفولدرات.", "Deleting at restart works for files only, not folders."), p));
        }
        out
    }

    fn leave(&self, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        button("un-leave", tr("سيبه", "Leave it"), Look::Link, true, p).on_click(cx.listener(|v, _, _, cx| {
            v.turn += 1;
            v.busy = false;
            v.waiting.clear();
            v.watch = None;
            v.note = None;
            v.target = None;
            v.state = State::Empty;
            cx.notify();
        }))
    }

    fn deleted(&self, t: &Target, bin: Option<PathBuf>, p: &Palette, cx: &mut Context<Self>) -> Div {
        let line = match &self.ended {
            Some((app, false)) => fill(tr("{app} قفل عادي، والملف راح للسلة.", "{app} closed normally, and the file is in the trash."), &[("{app}", &shown(app))]),
            _ => fill(tr("{name} في السلة.", "{name} is in the trash."), &[("{name}", &shown(&name_of(&t.path)))]),
        };
        let path = t.path.clone();
        let mut actions = row().child(button("un-back", tr("ارجع للملفات", "Back to files"), Look::Primary, true, p).on_click(cx.listener(move |v, _, _, cx| {
            if let Some(d) = path.parent().map(Path::to_path_buf) {
                super::window::go(&v.folder, FolderEvent::OpenInFrontTab(Location::Path(d)), cx);
            }
        })));
        if let Some(b) = bin {
            let free = !self.busy;
            actions = actions.child(button("un-undo", tr("تراجع", "Undo"), Look::Plain, free, p).when(free, |d| d.on_click(cx.listener(move |v, _, _, cx| v.undo(b.clone(), cx)))));
        }
        v_flex().gap_4().child(head(tr("الملف اتمسح", "The file was deleted"), line, p)).child(actions).child(self.choosers(Look::Plain, p, cx))
    }

    fn pending_list(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        if self.pending.is_empty() {
            return v_flex().gap_1().child(title(tr("مفيش حاجة مستنية إعادة التشغيل", "Nothing is waiting for a restart"), p)).child(sub(
                tr("لو ملف ما ينفعش يتفك دلوقتي، هيظهر هنا.", "If a file can't be freed now, it will show here."),
                p,
            ));
        }
        let free = !self.busy;
        let mut list = v_flex().gap_2();
        for (i, path) in self.pending.iter().enumerate() {
            let on = self.picked.contains(path);
            let (a, b) = (path.clone(), path.clone());
            list = list.child(
                card(p)
                    .child(div().id(("un-tick", i)).p_1().cursor_pointer().tab_index(0).child(check(on, p)).on_click(cx.listener(move |v, _, _, cx| {
                        if !v.picked.remove(&a) {
                            v.picked.insert(a.clone());
                        }
                        cx.notify();
                    })))
                    .child(words(
                        own(shown(&name_of(path))),
                        format!("{} · {}", tr("هيتمسح نهائي، من غير ما يعدّي على السلة", "Will be deleted permanently, not through the trash"), shown(&parent_of(path))),
                        p,
                    ))
                    .child(badge(tr("مسح", "Delete"), true, p))
                    .child(button(("un-cancel", i), tr("إلغاء", "Cancel"), Look::Plain, free, p).when(free, |d| d.on_click(cx.listener(move |v, _, _, cx| v.cancel_pending(vec![b.clone()], cx))))),
            );
        }
        let some = free && !self.picked.is_empty();
        v_flex()
            .gap_3()
            .child(head(tr("مستني إعادة التشغيل", "Waiting for a restart"), tr("تقدر تلغي أي واحد قبل ما تعيد تشغيل الجهاز.", "You can cancel any item before you restart."), p))
            .child(list)
            .child(row().child(
                button("un-cancel-picked", tr("إلغاء المتحدد", "Cancel selected"), Look::Plain, some, p)
                    .when(some, |d| d.on_click(cx.listener(|v, _, _, cx| v.cancel_pending(v.picked.iter().cloned().collect(), cx)))),
            ))
    }
}

impl Render for UnlockView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // (never the buttons of the item before under the item just asked about)
        if window.is_window_active()
            && let Some(asked) = { ASKED.lock().unwrap().take() }
        {
            self.look(asked, cx);
        }
        let p = Palette::for_window(window);
        let top = match (&self.state, &self.target) {
            (State::Looking, _) => head(tr("بنشوف مين فاتحه", "Looking for what has it open"), tr("ثواني.", "A few seconds."), &p),
            (State::Found(h), Some(t)) => self.found(t, h, &p, cx),
            (State::Deleted(bin), Some(t)) => self.deleted(t, bin.clone(), &p, cx),
            _ => self.empty(&p, cx),
        };
        let note = self.note.clone().map(|n| card(&p).child(Icon::new(L::Info).size(px(16.)).text_color(p.text_secondary)).child(div().flex_1().text_sm().child(para(n))));
        let over = p.selection;
        let inner = v_flex().children(note).child(top).child(h_flex().w_full().h(px(1.)).bg(p.divider)).child(self.pending_list(&p, cx));
        page("unlock-page", &p, inner)
            .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(over))
            .on_drop(cx.listener(|v, paths: &ExternalPaths, _, cx| {
                if let Some(first) = paths.paths().first() {
                    v.look(first.clone(), cx);
                }
            }))
    }
}
