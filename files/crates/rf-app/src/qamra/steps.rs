//! The step recorder's page (SC-72 to SC-74): start, review, export. The recording and the files are in `qamra-capture`; the bar that
//! stays on top while it records is in `bar`.

mod bar;
mod review;

use std::path::PathBuf;

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use qamra_capture::steps::{State as Phase, Store, Summary};
use rf_core::history::Location;
use rf_core::qamra::{Page, arabic, tr};
use serde::{Deserialize, Serialize};

use super::cleaning::fill;
use super::cleaning::parts::{Look, badge, button, card, check, head, page, row, sub, title, words};
use super::editor::{switch, tabs};
use crate::folder_view::{FolderEvent, FolderView};
use crate::prompt;
use crate::theme::Palette;
use crate::qamra::text::{own, para};
use bar::Rec;
use review::ReviewView;

fn data() -> Option<PathBuf> {
    crate::settings::local_data_dir().map(|d| d.join("qamra-capture"))
}

fn store() -> Option<Store> {
    data().map(|d| Store::new(d.join("recordings")))
}

/// "3 steps", with the forms Arabic has for one, two, a few and many.
fn counted(n: usize) -> String {
    if !arabic() {
        return if n == 1 { "1 step".into() } else { format!("{n} steps") };
    }
    match n {
        1 => "خطوة واحدة".into(),
        2 => "خطوتين".into(),
        _ if (3..=10).contains(&(n % 100)) => format!("{n} خطوات"),
        _ => format!("{n} خطوة"),
    }
}

/// The programs whose windows are neither recorded nor shown.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Ignored {
    on: bool,
    apps: Vec<Program>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Program {
    name: String,
    exe: String,
}

impl Ignored {
    fn file() -> Option<PathBuf> {
        data().map(|d| d.join("ignored.json"))
    }

    fn load() -> Ignored {
        Self::file().and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    fn save(&self) -> anyhow::Result<()> {
        let f = Self::file().ok_or_else(|| anyhow::anyhow!("no data folder"))?;
        std::fs::create_dir_all(f.parent().expect("a file of ours is in a folder"))?;
        Ok(std::fs::write(f, serde_json::to_vec(self)?)?)
    }

    fn programs(&self) -> Vec<String> {
        if self.on { self.apps.iter().map(|a| a.exe.clone()).collect() } else { Vec::new() }
    }
}

/// The programs that have a window, by name; not this one.
fn programs() -> Vec<Program> {
    #[cfg(windows)]
    {
        let me = std::process::id();
        let mut out: Vec<Program> = Vec::new();
        for t in rf_win::tasklist::tasks().into_iter().filter(|t| t.pid != me) {
            let Some(e) = t.exe.as_ref() else { continue };
            let (Some(name), Some(exe)) = (e.file_stem(), e.file_name()) else { continue };
            let a = Program { name: name.to_string_lossy().into_owned(), exe: exe.to_string_lossy().to_lowercase() };
            if !out.iter().any(|o| o.exe == a.exe) {
                out.push(a);
            }
        }
        out.sort_by_key(|a| a.name.to_lowercase());
        out
    }
    #[cfg(not(windows))]
    Vec::new()
}

pub(super) fn view(folder: WeakEntity<FolderView>, _: &mut Window, cx: &mut App) -> AnyView {
    cx.default_global::<Rec>();
    cx.new(|cx| {
        cx.observe_global::<Rec>(|v: &mut StepsView, cx| {
            v.look_at_recorder(cx);
            cx.notify();
        })
        .detach();
        let mut v = StepsView { folder, review: None, list: Vec::new(), read: false, ignored: Ignored::default(), choosing: None, starting: false, note: None };
        cx.spawn(async move |this, cx| {
            let i = cx.background_executor().spawn(async { Ignored::load() }).await;
            let _ = this.update(cx, |v: &mut StepsView, cx| {
                v.ignored = i;
                cx.notify();
            });
        })
        .detach();
        v.refresh(cx);
        v.look_at_recorder(cx);
        v
    })
    .into()
}

pub(super) struct StepsView {
    folder: WeakEntity<FolderView>,
    review: Option<Entity<ReviewView>>,
    list: Vec<Summary>,
    /// The list was read once.
    read: bool,
    ignored: Ignored,
    /// The programs to choose from, while they are being chosen.
    choosing: Option<Vec<Program>>,
    starting: bool,
    note: Option<SharedString>,
}

impl StepsView {
    fn refresh(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let l = cx.background_executor().spawn(async { store().map(|s| s.list()).unwrap_or_default() }).await;
            let _ = this.update(cx, |v, cx| {
                (v.list, v.read) = (l, true);
                cx.notify();
            });
        })
        .detach();
    }

    fn look_at_recorder(&mut self, cx: &mut Context<Self>) {
        // (looked at first: writing to a global tells its observers, and this is one)
        if cx.global::<Rec>().finished.is_none() && cx.global::<Rec>().error.is_none() {
            return;
        }
        let rec = cx.global_mut::<Rec>();
        let (done, error) = (rec.finished.take(), rec.error.take());
        if let Some(e) = error {
            self.note = Some(e.into());
            self.refresh(cx);
        }
        if let Some(id) = done {
            self.open(id, cx);
        }
    }

    fn open(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(store) = store() else { return };
        self.note = None;
        cx.spawn(async move |this, cx| {
            let s = store.clone();
            let got = cx
                .background_executor()
                .spawn(async move {
                    // (held for a moment: a recording that runs in another window of the program is not opened)
                    let _live = s.go_live(&id)?.ok_or_else(|| anyhow::anyhow!("it is being recorded"))?;
                    let mut session = s.load(&id)?;
                    session.become_(Phase::Review);
                    s.save(&session)?;
                    s.sweep(&session)?;
                    anyhow::Ok(session)
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                match got {
                    Ok(session) => {
                        let me = cx.weak_entity();
                        v.review = Some(cx.new(|cx| ReviewView::new(store, session, me, cx)));
                    }
                    Err(e) => {
                        log::warn!("steps: open: {e:#}");
                        v.note = Some(tr("ما عرفناش نفتح التسجيل ده.", "This recording could not be opened.").into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The review was left, or its recording deleted.
    fn back(&mut self, cx: &mut Context<Self>) {
        self.review = None;
        self.refresh(cx);
        cx.notify();
    }

    fn start(&mut self, resume: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(store) = store().filter(|_| !self.starting) else { return };
        self.starting = true;
        self.note = None;
        // (read here, a few kilobytes: the window goes away in this same turn)
        let resume = match resume.map(|id| store.load(&id)).transpose() {
            Ok(r) => r,
            Err(e) => {
                log::warn!("steps: resume: {e:#}");
                self.starting = false;
                self.note = Some(tr("ما عرفناش نفتح التسجيل ده.", "This recording could not be opened.").into());
                return cx.notify();
            }
        };
        let started = bar::start(store, self.ignored.programs(), resume, window, cx);
        cx.spawn(async move |this, cx| {
            let r = started.await;
            let _ = this.update(cx, |v, cx| {
                v.starting = false;
                v.review = None;
                if let Err(e) = r {
                    log::warn!("steps: start: {e:#}");
                    v.note = Some(tr("التسجيل ما بدأش. مفيش حاجة اتسجلت.", "The recording did not start. Nothing was recorded.").into());
                }
                v.refresh(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn delete(&mut self, s: &Summary, window: &mut Window, cx: &mut Context<Self>) {
        let (me, id) = (cx.weak_entity(), s.id.clone());
        prompt::show(
            tr("تمسح التسجيل ده؟", "Delete this recording?"),
            Some(fill(tr("{n} ولقطاتهم هيتمسحوا نهائي من الجهاز. الأدلة اللي صدّرتها مش هتتأثر.", "{n} and their pictures will be deleted from this device for good. Guides you exported stay."), &[("{n}", &counted(s.steps))])),
            None,
            vec![
                prompt::Button::new(tr("امسح نهائي", "Delete for good"), prompt::Kind::Danger, move |_, _, cx| {
                    let id = id.clone();
                    let _ = me.update(cx, |_, cx| discard(id, cx));
                    Ok(())
                }),
                prompt::Button::new(tr("رجوع", "Back"), prompt::Kind::Normal, |_, _, _| Ok(())),
            ],
            window,
            cx,
        );
    }

    fn change_ignored(&mut self, f: impl FnOnce(&mut Ignored), cx: &mut Context<Self>) {
        f(&mut self.ignored);
        let i = self.ignored.clone();
        cx.background_spawn(async move {
            if let Err(e) = i.save() {
                log::warn!("steps: the ignored programs: {e:#}");
            }
        })
        .detach();
        cx.notify();
    }

    fn choose(&mut self, cx: &mut Context<Self>) {
        if self.choosing.take().is_some() {
            return cx.notify();
        }
        cx.spawn(async move |this, cx| {
            let mut all = cx.background_executor().spawn(async { programs() }).await;
            let _ = this.update(cx, |v, cx| {
                for a in &v.ignored.apps {
                    if !all.iter().any(|x| x.exe == a.exe) {
                        all.push(a.clone());
                    }
                }
                v.choosing = Some(all);
                cx.notify();
            });
        })
        .detach();
    }

    // ---- drawing

    fn ignoring(&self, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let names = self.ignored.apps.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(if arabic() { "، " } else { ", " });
        let what = if names.is_empty() { tr("لسه ما اخترتش برامج", "No apps chosen yet").to_string() } else { names };
        let on = self.ignored.on;
        let mut out = vec![
            card(p)
                .child(words(tr("تجاهل برامج معينة", "Ignore chosen apps"), what, p))
                .child(switch("st-ignore", on, p).on_click(cx.listener(move |v, _, _, cx| {
                    v.change_ignored(|i| i.on = !on, cx);
                    if !on && v.ignored.apps.is_empty() && v.choosing.is_none() {
                        v.choose(cx);
                    }
                })))
                .into_any_element(),
        ];
        if let Some(all) = &self.choosing {
            let rows = all.iter().enumerate().map(|(i, a)| {
                let chosen = self.ignored.apps.contains(a);
                let app = a.clone();
                h_flex()
                    .id(("st-app", i))
                    .gap_3()
                    .px_4()
                    .min_h(px(36.))
                    .items_center()
                    .cursor_pointer()
                    .tab_index(0)
                    .child(check(chosen, p))
                    .child(div().flex_1().text_sm().child(own(a.name.clone())))
                    .child(div().text_xs().text_color(p.text_secondary).child(own(a.exe.clone())))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        let app = app.clone();
                        v.change_ignored(
                            move |i| {
                                if chosen {
                                    i.apps.retain(|x| *x != app);
                                } else {
                                    i.apps.push(app);
                                    i.on = true;
                                }
                            },
                            cx,
                        );
                    }))
            });
            let rows: Vec<_> = rows.collect();
            let empty = rows.is_empty();
            out.push(
                v_flex()
                    .py_1()
                    .border_1()
                    .border_color(p.border)
                    .rounded(crate::theme::RADIUS_SM)
                    .children(rows)
                    .when(empty, |d| d.child(div().p_4().text_sm().text_color(p.text_secondary).child(para(tr("مفيش برامج مفتوحة دلوقتي.", "No other apps are open now.")))))
                    .into_any_element(),
            );
        }
        out
    }

    fn recording(&self, now: bar::Now, p: &Palette) -> Div {
        let paused = now.paused;
        v_flex()
            .gap_4()
            .child(head(if paused { tr("التسجيل واقف مؤقتًا", "Recording is paused") } else { tr("بنسجّل خطواتك", "Recording your steps") }, format!("{} {} {}", counted(now.steps), tr("في", "in"), now.time), p))
            .child(
                row()
                    .child(button("st-finish", tr("خلّص", "Finish"), Look::Primary, true, p).on_click(|_, _, cx| bar::finish(cx)))
                    .child(button("st-pause", if paused { tr("كمّل", "Resume") } else { tr("وقّف مؤقتًا", "Pause") }, Look::Plain, true, p).on_click(move |_, _, cx| bar::pause(!paused, cx))),
            )
    }

    fn recovered(&self, s: &Summary, p: &Palette, cx: &mut Context<Self>) -> Div {
        let (again, open) = (s.id.clone(), s.id.clone());
        let s = s.clone();
        v_flex()
            .gap_3()
            .child(
                card(p)
                    .child(Icon::new(L::RotateCcw).size(px(18.)).text_color(p.accent))
                    .child(words(tr("رجّعنا آخر تسجيل", "We recovered your last recording"), fill(tr("البرنامج اتقفل فجأة، بس {n} محفوظة", "The app closed suddenly, but {n} are saved"), &[("{n}", &counted(s.steps))]), p))
                    .child(badge(tr("محفوظ", "Saved"), false, p)),
            )
            .child(
                row()
                    .child(button("st-review", tr("راجع الخطوات", "Review the steps"), Look::Primary, true, p).on_click(cx.listener(move |v, _, _, cx| v.open(open.clone(), cx))))
                    .child(button("st-again", tr("كمّل التسجيل", "Keep recording"), Look::Plain, !self.starting, p).on_click(cx.listener(move |v, _, w, cx| v.start(Some(again.clone()), w, cx))))
                    .child(button("st-drop", tr("امسح", "Delete"), Look::Danger, true, p).on_click(cx.listener(move |v, _, w, cx| v.delete(&s, w, cx)))),
            )
    }

    fn saved(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let rows: Vec<_> = self
            .list
            .iter()
            .filter(|s| !s.live && !s.recovered)
            .enumerate()
            .map(|(i, s)| {
                let name = [&s.title, &s.first_step].into_iter().find(|t| !t.is_empty()).cloned().unwrap_or_else(|| tr("تسجيل من غير خطوات", "A recording with no steps").into());
                let (id, s2) = (s.id.clone(), s.clone());
                card(p)
                    .child(words(name, format!("{} · {}", counted(s.steps), rf_core::format::datetime(s.started as i64 * 1000)), p))
                    .child(button(("st-open", i), tr("افتح", "Open"), Look::Plain, true, p).on_click(cx.listener(move |v, _, _, cx| v.open(id.clone(), cx))))
                    .child(button(("st-del", i), tr("امسح", "Delete"), Look::Danger, true, p).on_click(cx.listener(move |v, _, w, cx| v.delete(&s2, w, cx))))
            })
            .collect();
        (!rows.is_empty()).then(|| {
            v_flex()
                .gap_2()
                .child(title(tr("تسجيلاتك", "Your recordings"), p))
                .child(sub(tr("على الجهاز ده بس. مسح التسجيل بيمسح لقطاته معاه.", "On this device only. Deleting a recording deletes its pictures."), p))
                .children(rows)
        })
    }

    fn start_page(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let free = !self.starting;
        v_flex()
            .gap_4()
            .child(tabs(
                Page::Steps,
                p,
                cx.listener(|v, _: &ClickEvent, _, cx| {
                    super::window::go(&v.folder, FolderEvent::OpenInFrontTab(Location::Qomra(Page::Editor)), cx);
                }),
            ))
            .children(self.note.clone().map(|n| card(p).child(Icon::new(L::Info).size(px(16.)).text_color(p.text_secondary)).child(div().flex_1().text_sm().child(para(n)))))
            .children(self.list.iter().find(|s| s.recovered).map(|s| self.recovered(s, p, cx)))
            .child(head(tr("اعملها مرة، وخد الدليل", "Do it once, get the guide"), tr("كل ضغطة بتتحول لخطوة بلقطة ووصف.", "Each click becomes a step with a picture and a description."), p))
            .child(
                card(p)
                    .child(Icon::new(L::Shield).size(px(18.)).text_color(p.accent))
                    .child(words(tr("خانات الباسورد متغطية دايمًا", "Password fields are always covered"), tr("ومش بنسجّل حروف الكيبورد. ده مش بيتقفل.", "And we never record what you type. This can't be turned off."), p))
                    .child(badge(tr("محمية", "Protected"), false, p)),
            )
            .children(self.ignoring(p, cx))
            .child(
                row()
                    .child(
                        button("st-start", if free { tr("ابدأ التسجيل", "Start recording") } else { tr("بنبدأ التسجيل", "Starting") }, Look::Primary, free, p)
                            .when(free, |d| d.on_click(cx.listener(|v, _, w, cx| v.start(None, w, cx)))),
                    )
                    .child(button("st-choose", if self.choosing.is_some() { tr("تمام", "Done") } else { tr("اختار البرامج المتجاهلة", "Choose ignored apps") }, Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.choose(cx)))),
            )
            .child(sub(
                tr(
                    "النافذة دي هتنزل تحت، وهيفضل شريط صغير ظاهر فوق كل حاجة طول التسجيل. البرامج اللي شغالة كمسؤول مش بتتسجل.",
                    "This window steps aside, and a small bar stays on top of everything while recording. Apps running as administrator are not recorded.",
                ),
                p,
            ))
            .children(self.saved(p, cx))
    }
}

/// Deletes a recording with its raw pictures, and reads the list again.
fn discard(id: String, cx: &mut Context<StepsView>) {
    cx.spawn(async move |this, cx| {
        let gone = cx.background_executor().spawn(async move { store().ok_or_else(|| anyhow::anyhow!("no data folder"))?.delete(&id) }).await;
        let _ = this.update(cx, |v, cx| {
            if let Err(e) = gone {
                log::warn!("steps: delete: {e:#}");
                v.note = Some(tr("ما عرفناش نمسح التسجيل. جرّب تاني.", "The recording could not be deleted. Try again.").into());
            }
            v.back(cx);
        });
    })
    .detach();
}

impl Render for StepsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        let inner = if let Some(now) = bar::now(cx) {
            page("steps-page", &p, v_flex().child(self.recording(now, &p))).into_any_element()
        } else if cx.global::<Rec>().ending || !self.read {
            page("steps-page", &p, v_flex().child(sub(tr("لحظة واحدة", "One moment"), &p))).into_any_element()
        } else if let Some(r) = &self.review {
            r.clone().into_any_element()
        } else {
            page("steps-page", &p, v_flex().child(self.start_page(&p, cx))).into_any_element()
        };
        div().size_full().text_color(p.text).child(inner)
    }
}
