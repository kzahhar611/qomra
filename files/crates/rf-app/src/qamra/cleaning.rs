//! Freeing space (SC-42). A scan of the known places, a list to review, a question with the count and the size, then the Recycle
//! Bin; the space itself comes back when the bin is emptied, which is a question of its own. What may be touched is decided in
//! `qamra_clean`; this page only shows and asks.

pub(super) mod parts;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use qamra_clean::clean::{Outcome, Report};
use qamra_clean::paths::Refusal;
use qamra_clean::scan::{Group, Item};
use qamra_clean::win::{self, Looked};
use qamra_clean::{clean, scan};
use rf_core::format::size;
use rf_core::qamra::tr;

use self::parts::{Look, button, card, check, head, page, row, sub, title, words};
use crate::bench_view::count;
use crate::folder_view::{FolderEvent, FolderView};
use rf_core::Location;
use crate::prompt::{self, Kind};
use crate::theme::Palette;
use crate::qamra::text::{Para, own, para};

const ROW_H: f32 = 44.;

pub(super) fn view(folder: WeakEntity<FolderView>, _window: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|cx| {
        let mut v = CleaningView::new(folder);
        v.scan(cx);
        v
    })
    .into()
}

/// `text` with `{a}`, `{b}`, `{c}` filled in.
pub(super) fn fill(text: &str, parts: &[(&str, &str)]) -> String {
    parts.iter().fold(text.to_string(), |t, (k, v)| t.replace(k, v))
}

fn files(n: u64) -> String {
    match n {
        1 => tr("ملف واحد", "1 file").to_string(),
        n => fill(tr("{n} ملف", "{n} files"), &[("{n}", &count(n))]),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SortBy {
    Name,
    Size,
    Used,
}

#[derive(Clone, PartialEq, Eq)]
enum Step {
    Scanning,
    Choose,
    Review,
    /// One group's items.
    Files(Group),
    /// Large files; searching for them while `large` is empty.
    Large,
    Moving,
    Moved,
    /// What stayed after a clean.
    Stayed,
    Emptying,
    /// The bin was emptied: what left it, and what the drive gained.
    Freed { bytes: u64, gained: Option<u64> },
}

/// What came of the last clean.
struct Last {
    report: Report,
    /// The bin's bytes before it: how much of the bin is not from here.
    bin_before: Option<u64>,
}

struct CleaningView {
    folder: WeakEntity<FolderView>,
    step: Step,
    found: Arc<Looked>,
    ticked: HashSet<usize>,
    large: Option<Arc<Looked>>,
    large_ticked: HashSet<usize>,
    /// The large files as they are shown.
    order: Vec<usize>,
    sort: (SortBy, bool),
    /// The folder the large files were looked for in, when the user picked one.
    large_in: Option<PathBuf>,
    bin: Option<(u64, u64)>,
    last: Option<Last>,
    note: Option<String>,
    /// The look every three months: its switch and what it found last.
    routine: super::routine::State,
    cancel: Arc<AtomicBool>,
    seen: Arc<scan::Progress>,
    moving: Arc<clean::Progress>,
    moving_total: (u64, u64),
    scroll: UniformListScrollHandle,
    work: Option<Task<()>>,
    /// Redraws while something runs.
    pulse: Option<Task<()>>,
}

impl Drop for CleaningView {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl CleaningView {
    fn new(folder: WeakEntity<FolderView>) -> Self {
        Self {
            folder,
            step: Step::Scanning,
            found: Default::default(),
            ticked: HashSet::new(),
            large: None,
            large_ticked: HashSet::new(),
            order: Vec::new(),
            sort: (SortBy::Size, false),
            large_in: None,
            bin: None,
            last: None,
            note: None,
            routine: super::routine::read(),
            cancel: Default::default(),
            seen: Default::default(),
            moving: Default::default(),
            moving_total: (0, 0),
            scroll: UniformListScrollHandle::new(),
            work: None,
            pulse: None,
        }
    }

    /// Stops what ran before, and gives the new work its own stop.
    fn fresh(&mut self) -> Arc<AtomicBool> {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Default::default();
        self.cancel.clone()
    }

    /// Runs `job` off this thread and `then` with what it gave.
    fn run<T: Send + 'static>(&mut self, job: impl FnOnce() -> T + Send + 'static, then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static, cx: &mut Context<Self>) {
        self.work = Some(cx.spawn(async move |this, cx| {
            let out = cx.background_executor().spawn(async move { job() }).await;
            let _ = this.update(cx, |v, cx| {
                v.pulse = None;
                then(v, out, cx);
                cx.notify();
            });
        }));
        self.pulse = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn scan(&mut self, cx: &mut Context<Self>) {
        let cancel = self.fresh();
        self.seen = Default::default();
        let seen = self.seen.clone();
        self.step = Step::Scanning;
        self.last = None;
        self.run(
            move || (win::scan_caches(&cancel, &seen), win::bin_holds()),
            |v, (found, bin), _| {
                v.ticked = found.scan.items.iter().enumerate().filter(|(_, i)| i.group.ticked_at_first()).map(|(n, _)| n).collect();
                v.found = Arc::new(found);
                v.bin = bin;
                v.step = Step::Choose;
            },
            cx,
        );
    }

    fn look_for_large(&mut self, only: Option<PathBuf>, cx: &mut Context<Self>) {
        let cancel = self.fresh();
        self.seen = Default::default();
        let seen = self.seen.clone();
        self.step = Step::Large;
        self.large = None;
        self.large_ticked.clear();
        self.note = None;
        self.large_in = only.clone();
        self.run(
            move || win::scan_large(only.as_deref(), &cancel, &seen),
            |v, r, _| {
                if r.is_err() {
                    v.large_in = None;
                    v.note = Some(tr("المكان ده مش بندوّر فيه: ده تبع Windows أو البرامج، أو القرص كله.", "Qomra does not look there: it belongs to Windows or to apps, or it is a whole drive.").into());
                }
                v.large = Some(Arc::new(r.unwrap_or_default()));
                v.sort_large();
            },
            cx,
        );
    }

    fn sort_large(&mut self) {
        let Some(l) = &self.large else { return };
        let items = &l.scan.items;
        let (by, up) = self.sort;
        self.order = (0..items.len()).collect();
        self.order.sort_by(|&a, &b| {
            let (a, b) = (&items[a], &items[b]);
            let o = match by {
                SortBy::Name => name_of(&a.path).to_lowercase().cmp(&name_of(&b.path).to_lowercase()),
                SortBy::Size => a.size.bytes.cmp(&b.size.bytes),
                SortBy::Used => a.size.newest.cmp(&b.size.newest),
            };
            if up { o } else { o.reverse() }
        });
    }

    /// (items, files, bytes) ticked among the caches.
    fn chosen(&self) -> (u64, u64, u64) {
        self.ticked.iter().filter_map(|&i| self.found.scan.items.get(i)).fold((0, 0, 0), |(n, f, b), i| (n + 1, f + i.size.files, b + i.size.bytes))
    }

    fn of_group(&self, g: Group) -> impl Iterator<Item = (usize, &Item)> {
        self.found.scan.items.iter().enumerate().filter(move |(_, i)| i.group == g)
    }

    fn toggle_group(&mut self, g: Group) {
        let all: Vec<usize> = self.of_group(g).map(|(i, _)| i).collect();
        if all.iter().any(|i| self.ticked.contains(i)) {
            all.iter().for_each(|i| {
                self.ticked.remove(i);
            });
        } else {
            self.ticked.extend(all);
        }
    }

    /// Asks, then moves the ticked items to the bin.
    fn ask_and_move(&mut self, large: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (from, ticks) = if large { (self.large.clone().unwrap_or_default(), &self.large_ticked) } else { (self.found.clone(), &self.ticked) };
        let mut at: Vec<usize> = ticks.iter().copied().collect();
        at.sort_unstable();
        let items: Vec<Item> = at.iter().filter_map(|&i| from.scan.items.get(i).cloned()).collect();
        if items.is_empty() {
            return;
        }
        let (n, bytes) = items.iter().fold((0, 0), |(n, b), i| (n + i.size.files, b + i.size.bytes));
        let q = fill(tr("تنقل {X} للسلة؟", "Move {X} to the trash?"), &[("{X}", &size(bytes))]);
        let text = format!("{}. {}", files(n), tr("هتقدر ترجّعها من السلة لحد ما تفضّيها.", "You can restore them from the trash until you empty it."));
        let labels = vec![(tr("انقل للسلة", "Move to trash").into(), Kind::Primary), (tr("رجوع", "Back").into(), Kind::Normal)];
        let rx = prompt::pick_rich(q, text, None, labels, window, cx);
        cx.spawn(async move |this, cx| {
            if rx.await == Ok(0) {
                let _ = this.update(cx, |v, cx| v.move_items(from, items, cx));
            }
        })
        .detach();
    }

    fn move_items(&mut self, from: Arc<Looked>, items: Vec<Item>, cx: &mut Context<Self>) {
        let cancel = self.fresh();
        self.moving = Default::default();
        let moving = self.moving.clone();
        self.moving_total = (items.len() as u64, items.iter().map(|i| i.size.bytes).sum());
        self.step = Step::Moving;
        self.note = None;
        self.run(
            move || {
                let before = win::bin_holds().map(|b| b.1);
                let report = win::run(&items, &from.rules, &cancel, &moving);
                (report, before, win::bin_holds())
            },
            |v, (report, bin_before, bin), _| {
                log::info!("clean: {} item(s) moved, {} stayed", report.count(|o| matches!(o, Outcome::Moved(_))), report.stayed().count());
                v.bin = bin;
                v.last = Some(Last { report, bin_before });
                v.ticked.clear();
                v.large_ticked.clear();
                v.step = Step::Moved;
            },
            cx,
        );
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        let Some(last) = self.last.take() else { return };
        let pairs = last.report.undo();
        self.step = Step::Scanning;
        self.run(
            move || win::undo(&pairs),
            |v, (back, left), cx| {
                let mut t = fill(tr("رجّعنا {n} لمكانها.", "{n} put back in place."), &[("{n}", &count(back as u64))]);
                if left > 0 {
                    t = format!("{t} {}", fill(tr("{n} ما رجعتش، وممكن تلاقيها في السلة.", "{n} could not be put back; look in the trash."), &[("{n}", &count(left as u64))]));
                }
                v.scan(cx);
                v.note = Some(t);
            },
            cx,
        );
    }

    fn ask_and_empty(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((n, bytes)) = self.bin else { return };
        let older = self.last.as_ref().and_then(|l| l.bin_before).filter(|b| *b > 0);
        let text = match older {
            Some(o) => fill(
                tr("فيها {t}، منهم {o} كانوا فيها قبل التنظيف. مش هترجع.", "It holds {t}, {o} of it from before cleaning. You can't get it back."),
                &[("{t}", &size(bytes)), ("{o}", &size(o.min(bytes)))],
            ),
            None => fill(tr("فيها {t}، {n} عنصر. مش هترجع.", "It holds {t} in {n} items. You can't get it back."), &[("{t}", &size(bytes)), ("{n}", &count(n))]),
        };
        let labels = vec![(tr("فضّي السلة", "Empty the trash").into(), Kind::Danger), (tr("رجوع", "Back").into(), Kind::Normal)];
        let rx = prompt::pick_rich_with_default(tr("تفضّي السلة نهائي؟", "Empty the trash for good?"), text, None, labels, 1, window, cx);
        cx.spawn(async move |this, cx| {
            if rx.await == Ok(0) {
                let _ = this.update(cx, |v, cx| v.empty(cx));
            }
        })
        .detach();
    }

    fn empty(&mut self, cx: &mut Context<Self>) {
        self.step = Step::Emptying;
        self.note = None;
        self.run(
            || {
                let free = win::free_on_system_drive();
                let r = win::empty_bin();
                let gained = free.zip(win::free_on_system_drive()).map(|(a, b)| b.saturating_sub(a));
                (r, gained, win::bin_holds())
            },
            |v, (r, gained, bin), _| {
                v.bin = bin;
                match r {
                    Ok(bytes) => {
                        // (what was in the bin cannot be put back any more)
                        if let Some(l) = &mut v.last {
                            l.report.items.retain(|d| !matches!(d.outcome, Outcome::Moved(_)));
                        }
                        v.step = Step::Freed { bytes, gained };
                    }
                    Err(e) => {
                        log::warn!("clean: the bin was not emptied: {e:#}");
                        v.note = Some(tr("السلة ما اتفضّتش.", "The trash was not emptied.").into());
                        v.step = if v.last.is_some() { Step::Moved } else { Step::Choose };
                    }
                }
            },
            cx,
        );
    }

    fn pick_large_folder(&mut self, cx: &mut Context<Self>) {
        let (tx, rx) = futures::channel::oneshot::channel::<Option<PathBuf>>();
        let title = tr("اختار الفولدر", "Choose the folder");
        rf_win::sta::run(move |owner| {
            let _ = tx.send(rf_win::dialogs::pick(owner, title, rf_win::dialogs::Pick::Folder));
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Some(p)) = rx.await {
                let _ = this.update(cx, |v, cx| v.look_for_large(Some(p), cx));
            }
        })
        .detach();
    }

    fn go(&self, to: FolderEvent, cx: &mut Context<Self>) {
        super::window::go(&self.folder, to, cx);
    }

    // ---- drawing

    fn back(&self, id: &'static str, label: &'static str, to: Step, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        h_flex()
            .id(id)
            .gap_1()
            .items_center()
            .min_h(px(28.))
            .text_sm()
            .text_color(p.accent)
            .cursor_pointer()
            .tab_index(0)
            .child(Icon::new(super::back_icon()).size(px(14.)))
            .child(para(label))
            .on_click(cx.listener(move |v, _, _, cx| {
                v.step = to.clone();
                cx.notify();
            }))
            .into_any_element()
    }

    fn busy(&self, a: &'static str, b: String, p: &Palette, cx: &mut Context<Self>) -> Div {
        v_flex().gap_4().child(head(a, b, p)).child(row().child(button("clean-stop", tr("وقّف", "Stop"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| {
            v.cancel.store(true, Ordering::Relaxed);
            cx.notify();
        }))))
    }

    fn looked_at(&self) -> String {
        fill(tr("بصّينا على {n}، {X}.", "Looked at {n}, {X}."), &[("{n}", &files(self.seen.files.load(Ordering::Relaxed))), ("{X}", &size(self.seen.bytes.load(Ordering::Relaxed)))])
    }

    fn choose(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let (_, _, bytes) = self.chosen();
        let total: u64 = self.found.scan.items.iter().map(|i| i.size.bytes).sum();
        let again = button("clean-again", tr("افحص تاني", "Scan again"), Look::Link, true, p).on_click(cx.listener(|v, _, _, cx| {
            v.note = None;
            v.scan(cx);
        }));
        let mut out = v_flex();
        if self.found.scan.items.is_empty() {
            let t = if self.found.scan.cancelled {
                head(tr("الفحص وقف", "The scan was stopped"), tr("افحص تاني لما تحب.", "Scan again when you like."), p)
            } else {
                head(tr("الجهاز نضيف", "Nothing to clean"), tr("مفيش ملفات مؤقتة تستاهل المسح دلوقتي.", "There are no temporary files worth removing right now."), p)
            };
            out = out.child(t).child(row().child(self.large_button(Look::Primary, p, cx)).child(again));
        } else {
            out = out.child(
                h_flex().w_full().items_start().gap_3()
                    .child(
                        head(
                            fill(tr("{X} ممكن تروح للسلة", "{X} can go to the trash"), &[("{X}", &size(total))]),
                            tr("هتراجع القايمة قبل أي نقل، وتقدر ترجّعها من السلة.", "You review the list before anything moves, and can restore from the trash."),
                            p,
                        )
                        .flex_1(),
                    )
                    .child(again),
            );
            if self.found.scan.cancelled {
                out = out.child(sub(tr("الفحص وقف قبل ما يخلص، فالقايمة ناقصة.", "The scan was stopped before the end, so this list is not complete."), p));
            }
            let mut list = v_flex().gap_2();
            for g in Group::CACHES {
                let (n, b) = self.found.scan.total(g);
                if n == 0 {
                    continue;
                }
                list = list.child(self.group_row(g, b, p, cx));
            }
            out = out.child(list).child(
                row()
                    .child(
                        button("clean-review", fill(tr("راجع المختار ({X})", "Review selected ({X})"), &[("{X}", &size(bytes))]), Look::Primary, !self.ticked.is_empty(), p)
                            .when(!self.ticked.is_empty(), |d| {
                                d.on_click(cx.listener(|v, _, _, cx| {
                                    v.step = Step::Review;
                                    cx.notify();
                                }))
                            }),
                    )
                    .child(self.large_button(Look::Plain, p, cx)),
            );
        }
        let left = self.found.scan.left;
        if left.recent + left.links + left.unread > 0 {
            out = out.child(sub(
                fill(
                    tr(
                        "سيبنا مكانهم: {a} اتغيّر من أقل من يوم أو مستني إعادة التشغيل، {b} فيه روابط أو ملفات نظام، {c} ما قدرناش نقراه.",
                        "Left alone: {a} changed in the last day or waiting for a restart, {b} with links or system files, {c} that could not be read.",
                    ),
                    &[("{a}", &count(left.recent)), ("{b}", &count(left.links)), ("{c}", &count(left.unread))],
                ),
                p,
            ));
        }
        // --- for good, each by itself
        let mut perm = v_flex().gap_2().child(title(tr("مسح نهائي، كل واحد لوحده", "Permanent, one at a time"), p));
        perm = perm.child(
            card(p)
                .child(words(
                    tr("بواقي تحديثات Windows", "Windows update leftovers"),
                    tr("Windows هو اللي بيمسحها من الإعدادات. مش هتقدر ترجع للتحديث القديم.", "Windows removes them itself, in Settings. You can't go back to the old update."),
                    p,
                ))
                .child(button("clean-updates", tr("افتح الإعدادات", "Open Settings"), Look::Plain, true, p).on_click(|_, _, _| crate::dock::panel_parts::open_uri("ms-settings:storagesense"))),
        );
        if let Some((n, b)) = self.bin.filter(|b| b.0 > 0) {
            perm = perm.child(
                card(p)
                    .child(words(tr("سلة المهملات", "Trash"), format!("{} · {}", tr("اللي فيها مش هيرجع", "What is in it won't come back"), fill(tr("{n} عنصر", "{n} items"), &[("{n}", &count(n))])), p))
                    .child(div().text_sm().child(para(size(b))))
                    .child(button("clean-empty", tr("فضّيها", "Empty it"), Look::Danger, true, p).on_click(cx.listener(|v, _, w, cx| v.ask_and_empty(w, cx)))),
            );
        }
        out.child(perm).child(self.routine_card(p, cx))
    }

    fn routine_card(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let on = self.routine.on;
        let me = cx.entity().downgrade();
        let what = match &self.routine.last {
            None => tr("بيدوّر على الملفات المكررة وقمرة شغالة والجهاز فاضي، وبيقرا بس. لسه ما اشتغلش أول مرة.", "Looks for duplicate files while Qomra runs and the PC is idle. It only reads. It has not run yet.").to_string(),
            Some(f) => fill(
                tr("آخر مرة {d}: المكرر واخد {X}، وفولدر المستخدم {Y}. بيقرا بس، وبينبهك لو فيه حاجة تستاهل.", "Last time {d}: duplicates take {X}, your user folder {Y}. It only reads, and tells you when something is worth it."),
                &[("{d}", &rf_core::format::date(f.at as i64)), ("{X}", &size(f.wasted)), ("{Y}", &size(f.home))],
            ),
        };
        card(p).child(words(tr("فحص تلقائي كل 3 شهور", "Automatic check every 3 months"), what, p)).child(crate::settings_view::switch("clean-routine", p, on, move |_, cx| {
            let _ = me.update(cx, |v, cx| {
                match super::routine::set_on(!on) {
                    Ok(()) => v.routine = super::routine::read(),
                    Err(e) => {
                        log::warn!("routine look: the switch was not saved: {e}");
                        v.note = Some(tr("مقدرناش نحفظ الاختيار.", "We could not save your choice.").into());
                    }
                }
                cx.notify();
            });
        }))
    }

    fn large_button(&self, look: Look, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        button("clean-large", tr("ملفات كبيرة مش بتستخدمها", "Large files you don't use"), look, true, p).on_click(cx.listener(|v, _, _, cx| v.look_for_large(None, cx)))
    }

    fn group_row(&self, g: Group, bytes: u64, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let on = self.of_group(g).any(|(i, _)| self.ticked.contains(&i));
        let (name, what) = about(g);
        card(p)
            .id(SharedString::from(format!("clean-g-{g:?}")))
            .cursor_pointer()
            .tab_index(0)
            .when(on, |d| d.bg(p.selection))
            .hover(|s| s.border_color(p.accent))
            .child(check(on, p))
            .child(words(name, what, p))
            .child(div().text_sm().flex_shrink_0().child(para(size(bytes))))
            .on_click(cx.listener(move |v, _, _, cx| {
                v.toggle_group(g);
                cx.notify();
            }))
    }

    fn review(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let (n, _, bytes) = self.chosen();
        let mut list = v_flex().gap_2();
        for g in Group::CACHES {
            let picked = self.of_group(g).filter(|(i, _)| self.ticked.contains(i)).fold((0u64, 0u64), |(f, b), (_, i)| (f + i.size.files, b + i.size.bytes));
            if self.of_group(g).next().is_none() {
                continue;
            }
            let on = self.of_group(g).any(|(i, _)| self.ticked.contains(&i));
            list = list.child(
                card(p)
                    .when(on, |d| d.bg(p.selection))
                    .child(div().id(SharedString::from(format!("clean-r-{g:?}"))).p_1().cursor_pointer().tab_index(0).child(check(on, p)).on_click(cx.listener(move |v, _, _, cx| {
                        v.toggle_group(g);
                        cx.notify();
                    })))
                    .child(words(about(g).0, files(picked.0), p))
                    .child(div().text_sm().flex_shrink_0().child(para(size(picked.1))))
                    .child(button(SharedString::from(format!("clean-see-{g:?}")), tr("شوف الملفات", "See files"), Look::Link, true, p).on_click(cx.listener(move |v, _, _, cx| {
                        v.step = Step::Files(g);
                        v.scroll = UniformListScrollHandle::new();
                        cx.notify();
                    }))),
            );
        }
        v_flex()
            .child(self.back("clean-back", tr("ارجع للاختيار", "Back to choosing"), Step::Choose, p, cx))
            .child(head(
                fill(tr("هتنقل {X} للسلة", "{X} will move to the trash"), &[("{X}", &size(bytes))]),
                tr("شيل العلامة عن أي حاجة عايز تسيبها.", "Clear the tick on anything you want to keep."),
                p,
            ))
            .child(list)
            .child(
                row()
                    .child(
                        button("clean-move", tr("انقل للسلة", "Move to trash"), Look::Primary, n > 0, p)
                            .when(n > 0, |d| d.on_click(cx.listener(|v, _, w, cx| v.ask_and_move(false, w, cx)))),
                    )
                    .child(button("clean-cancel", tr("رجوع", "Back"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| {
                        v.step = Step::Choose;
                        cx.notify();
                    }))),
            )
    }

    /// One group's items, each with its own tick.
    fn group_files(&self, g: Group, p: &Palette, cx: &mut Context<Self>) -> Div {
        let at: Vec<usize> = self.of_group(g).map(|(i, _)| i).collect();
        let pal = *p;
        let list = uniform_list(
            "clean-files",
            at.len(),
            cx.processor(move |v, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|n| {
                        let i = *at.get(n)?;
                        let item = v.found.scan.items.get(i)?;
                        let on = v.ticked.contains(&i);
                        let place = item.owner.map_or_else(|| shown(&parent_of(&item.path)), str::to_string);
                        Some(
                            line(("clean-file", i), &pal)
                                .cursor_pointer()
                                .tab_index(0)
                                .child(check(on, &pal))
                                .child(cell(own(shown(&name_of(&item.path)))).flex_1())
                                .child(cell(own(place)).w(px(220.)).text_color(pal.text_secondary))
                                .child(cell(files(item.size.files)).w(px(90.)).text_color(pal.text_secondary))
                                .child(cell(size(item.size.bytes)).w(px(80.)))
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    if !v.ticked.remove(&i) {
                                        v.ticked.insert(i);
                                    }
                                    cx.notify();
                                }))
                                .into_any_element(),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .flex_1()
        .min_h_0();
        v_flex()
            .size_full()
            .p_6()
            .gap_3()
            .child(self.back("clean-files-back", tr("ارجع للمراجعة", "Back to the review"), Step::Review, p, cx))
            .child(head(about(g).0, tr("شيل العلامة عن أي حاجة عايز تسيبها.", "Clear the tick on anything you want to keep."), p))
            .child(list)
    }

    fn moved(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let Some(last) = &self.last else { return v_flex() };
        let r = &last.report;
        let (a, b) = (r.moved_bytes(), r.asked_bytes());
        let stayed = r.stayed().count();
        let held = r.count(|o| *o == Outcome::InUse);
        let rest = match (stayed, held) {
            (0, _) => "",
            (s, h) if s == h => tr("الباقي برامج شغالة بتستخدمه. ", "Running apps are using the rest. "),
            _ => tr("الباقي فضل مكانه، وكل واحد مكتوب سببه. ", "The rest stayed, each with its reason. "),
        };
        let none = r.count(|o| matches!(o, Outcome::Moved(_))) == 0;
        let after = if none { "" } else { tr("المساحة هتفضى فعلًا بعد تفريغ السلة.", "The space is freed only after you empty the trash.") };
        let mut buttons = row();
        if !none && self.bin.is_some_and(|b| b.0 > 0) {
            buttons = buttons
                .child(button("clean-empty2", tr("فضّي السلة", "Empty the trash"), Look::Danger, true, p).on_click(cx.listener(|v, _, w, cx| v.ask_and_empty(w, cx))))
                .child(button("clean-open-bin", tr("افتح السلة", "Open the trash"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.go(FolderEvent::OpenInFrontTab(Location::RecycleBin), cx))));
        }
        if stayed > 0 {
            buttons = buttons.child(self.stayed_button(p, cx));
        }
        buttons = buttons.child(button("clean-done", tr("ارجع للتنظيف", "Back to cleaning"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.scan(cx))));
        let mut out = v_flex()
            .child(head(fill(tr("اتنقل {a} من {b} للسلة", "Moved {a} of {b} to the trash"), &[("{a}", &size(a)), ("{b}", &size(b))]), format!("{rest}{after}"), p))
            .child(buttons);
        if !r.undo().is_empty() {
            out = out.child(
                card(p)
                    .child(Icon::new(L::Trash).size(px(16.)).text_color(p.text_secondary))
                    .child(div().flex_1().text_sm().child(para(fill(tr("{X} في السلة", "{X} is in the trash"), &[("{X}", &size(a))]))))
                    .child(button("clean-undo", tr("تراجع", "Undo"), Look::Link, true, p).on_click(cx.listener(|v, _, _, cx| v.undo(cx)))),
            );
        }
        out
    }

    fn stayed_button(&self, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        button("clean-stayed", tr("شوف اللي فضل", "See what stayed"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| {
            v.step = Step::Stayed;
            v.scroll = UniformListScrollHandle::new();
            cx.notify();
        }))
    }

    fn stayed(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let rows: Vec<(String, String, u64, &'static str)> =
            self.last.iter().flat_map(|l| l.report.stayed()).map(|d| (shown(&name_of(&d.path)), shown(&parent_of(&d.path)), d.bytes, why(&d.outcome))).collect();
        let pal = *p;
        let list = uniform_list("clean-left", rows.len(), move |range, _, _| {
            range
                .filter_map(|n| {
                    let (name, place, bytes, why) = rows.get(n)?;
                    Some(
                        line(("clean-left-row", n), &pal)
                            .child(words(own(name.clone()), own(place.clone()), &pal).overflow_hidden())
                            .child(cell(*why).w(px(260.)).text_color(pal.text_secondary))
                            .child(cell(size(*bytes)).w(px(80.)))
                            .into_any_element(),
                    )
                })
                .collect::<Vec<_>>()
        })
        .track_scroll(&self.scroll)
        .flex_1()
        .min_h_0();
        v_flex()
            .size_full()
            .p_6()
            .gap_3()
            .child(self.back("clean-left-back", tr("ارجع للنتيجة", "Back to the result"), Step::Moved, p, cx))
            .child(title(tr("اللي فضل مكانه", "What stayed"), p))
            .child(list)
    }

    fn freed(&self, bytes: u64, gained: Option<u64>, p: &Palette, cx: &mut Context<Self>) -> Div {
        let stayed = self.last.as_ref().map_or(0, |l| l.report.stayed().count());
        let mut line = gained.map(|g| fill(tr("المساحة الفاضية على قرص Windows زادت {X}.", "Free space on the Windows drive grew by {X}."), &[("{X}", &size(g))])).unwrap_or_default();
        if stayed > 0 {
            line = format!("{line} {}", fill(tr("{n} فضلت مكانها.", "{n} stayed."), &[("{n}", &count(stayed as u64))]));
        }
        let mut buttons = row().child(button("clean-done2", tr("ارجع للتنظيف", "Back to cleaning"), Look::Primary, true, p).on_click(cx.listener(|v, _, _, cx| v.scan(cx))));
        if stayed > 0 {
            buttons = buttons.child(self.stayed_button(p, cx));
        }
        v_flex().child(head(fill(tr("{X} خرجت من السلة", "{X} left the trash"), &[("{X}", &size(bytes))]), line, p)).child(buttons)
    }

    fn large_files(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let back = self.back("clean-large-back", tr("ارجع للتنظيف", "Back to cleaning"), Step::Choose, p, cx);
        let top = head(
            tr("ملفات كبيرة بقالك كتير ما فتحتهاش", "Large files you have not opened in a long time"),
            tr("تاريخ آخر استخدام في Windows مش دقيق دايمًا، فراجع كل ملف بنفسك.", "Windows is not always exact about last use, so check each file yourself."),
            p,
        );
        let Some(l) = &self.large else {
            return v_flex().size_full().p_6().gap_4().child(self.busy(tr("بندوّر على الملفات الكبيرة", "Looking for large files"), self.looked_at(), p, cx));
        };
        let place = match &self.large_in {
            Some(d) => fill(tr("في {d}: أكبر من 500 ميجا وما اتستخدمتش من 180 يوم.", "In {d}: over 500 MB and not used for 180 days."), &[("{d}", &shown(&d.display().to_string()))]),
            None => tr("في التنزيلات والفيديو والمستندات وسطح المكتب والصور والموسيقى: أكبر من 500 ميجا وما اتستخدمتش من 180 يوم.", "In Downloads, Videos, Documents, Desktop, Pictures and Music: over 500 MB and not used for 180 days.").to_string(),
        };
        let other = button("clean-large-pick", tr("دوّر في فولدر تاني", "Look in another folder"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.pick_large_folder(cx)));
        let out = v_flex().size_full().p_6().gap_3().child(back).child(top).child(sub(place, p)).children(self.note_line(p));
        if self.order.is_empty() {
            let t = if l.scan.cancelled { tr("البحث وقف.", "The search was stopped.") } else { tr("مفيش ملفات بالشكل ده هنا.", "There are no such files here.") };
            return out.child(div().text_sm().child(para(t))).child(row().child(other));
        }
        let all = self.large_ticked.len() == self.order.len();
        let sorter = |id: &'static str, label: &'static str, by: SortBy| {
            let (now, up) = self.sort;
            h_flex().id(id).gap_1().items_center().cursor_pointer().tab_index(0).child(para(label))
                .when(now == by, |d| d.child(Icon::new(if up { L::ChevronUp } else { L::ChevronDown }).size(px(12.))))
                .on_click(cx.listener(move |v, _, _, cx| {
                    let (now, up) = v.sort;
                    v.sort = (by, now == by && !up);
                    v.sort_large();
                    cx.notify();
                }))
        };
        let header = h_flex().w_full().px_3().gap_3().h(px(32.)).items_center().text_xs().text_color(p.text_secondary).border_b_1().border_color(p.divider)
            .child(div().id("clean-large-all").cursor_pointer().tab_index(0).child(check(all, p)).on_click(cx.listener(move |v, _, _, cx| {
                v.large_ticked = if all { HashSet::new() } else { v.order.iter().copied().collect() };
                cx.notify();
            })))
            .child(sorter("clean-by-name", tr("الاسم", "Name"), SortBy::Name).flex_1())
            .child(div().w(px(200.)).child(para(tr("المكان", "Place"))))
            .child(sorter("clean-by-size", tr("الحجم", "Size"), SortBy::Size).w(px(80.)))
            .child(sorter("clean-by-used", tr("آخر استخدام", "Last used"), SortBy::Used).w(px(120.)))
            .child(div().w(px(28.)));
        let pal = *p;
        let list = uniform_list(
            "clean-large-list",
            self.order.len(),
            cx.processor(move |v, range: std::ops::Range<usize>, _, cx| {
                let Some(l) = v.large.clone() else { return Vec::new() };
                range
                    .filter_map(|n| {
                        let i = *v.order.get(n)?;
                        let item = l.scan.items.get(i)?;
                        let path = item.path.clone();
                        Some(
                            line(("clean-big", i), &pal)
                                .cursor_pointer()
                                .tab_index(0)
                                .child(check(v.large_ticked.contains(&i), &pal))
                                .child(cell(own(shown(&name_of(&path)))).flex_1())
                                .child(cell(own(shown(&parent_of(&path)))).w(px(200.)).text_color(pal.text_secondary))
                                .child(cell(size(item.size.bytes)).w(px(80.)))
                                .child(cell(rf_core::format::date(millis(item.size.newest))).w(px(120.)).text_color(pal.text_secondary))
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    if !v.large_ticked.remove(&i) {
                                        v.large_ticked.insert(i);
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    div().id(("clean-big-open", i)).size(px(28.)).flex().items_center().justify_center().rounded(crate::theme::RADIUS_SM).tab_index(0).hover(|s| s.bg(pal.hover))
                                        .tooltip(|w, cx| gpui_kit::component::tooltip::Tooltip::new(tr("افتح مكانه", "Open its location")).build(w, cx))
                                        .child(Icon::new(L::FolderOpen).size(px(15.)).text_color(pal.text_secondary))
                                        .on_click(cx.listener(move |v, _, _, cx| {
                                            cx.stop_propagation();
                                            if let Some(d) = path.parent() {
                                                v.go(FolderEvent::OpenInNewTabSelecting(Location::Path(d.to_path_buf()), name_of(&path)), cx);
                                            }
                                        })),
                                )
                                .into_any_element(),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .flex_1()
        .min_h_0();
        let n = self.large_ticked.len();
        let bytes: u64 = self.large_ticked.iter().filter_map(|&i| l.scan.items.get(i)).map(|i| i.size.bytes).sum();
        let label = match n {
            0 => tr("اختار ملفات الأول", "Choose files first").to_string(),
            1 => fill(tr("انقل ملف للسلة ({X})", "Move 1 file to trash ({X})"), &[("{X}", &size(bytes))]),
            n => fill(tr("انقل {n} ملف للسلة ({X})", "Move {n} files to trash ({X})"), &[("{n}", &count(n as u64)), ("{X}", &size(bytes))]),
        };
        out.child(header)
            .child(list)
            .child(row().child(button("clean-large-move", label, Look::Primary, n > 0, p).when(n > 0, |d| d.on_click(cx.listener(|v, _, w, cx| v.ask_and_move(true, w, cx))))).child(other))
    }

    fn note_line(&self, p: &Palette) -> Option<Div> {
        self.note.clone().map(|n| card(p).child(Icon::new(L::Info).size(px(16.)).text_color(p.text_secondary)).child(div().flex_1().text_sm().child(para(n))))
    }
}

impl Render for CleaningView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        let inner = match self.step.clone() {
            Step::Files(g) => return self.group_files(g, &p, cx).into_any_element(),
            Step::Stayed => return self.stayed(&p, cx).into_any_element(),
            Step::Large => return self.large_files(&p, cx).into_any_element(),
            Step::Scanning => self.busy(tr("بنشوف إيه اللي ممكن يتنضف", "Looking for what can be cleaned"), self.looked_at(), &p, cx),
            Step::Choose => self.choose(&p, cx),
            Step::Review => self.review(&p, cx),
            Step::Moving => {
                let (n, bytes) = self.moving_total;
                let line = fill(
                    tr("{a} من {n} عنصر، {x} من {X}.", "{a} of {n} items, {x} of {X}."),
                    &[("{a}", &count(self.moving.items.load(Ordering::Relaxed))), ("{n}", &count(n)), ("{x}", &size(self.moving.bytes.load(Ordering::Relaxed))), ("{X}", &size(bytes))],
                );
                self.busy(tr("بننقل للسلة", "Moving to the trash"), line, &p, cx)
            }
            Step::Emptying => v_flex().child(head(tr("بنفضّي السلة", "Emptying the trash"), tr("استنى لحد ما نخلص.", "Wait until it is done."), &p)),
            Step::Moved => self.moved(&p, cx),
            Step::Freed { bytes, gained } => self.freed(bytes, gained, &p, cx),
        };
        page("clean-page", &p, v_flex().children(self.note_line(&p)).child(inner.gap_4())).into_any_element()
    }
}

/// The name of a group and what its files are.
fn about(g: Group) -> (&'static str, &'static str) {
    match g {
        Group::AppTemp => (tr("ملفات مؤقتة للبرامج", "App temporary files"), tr("البرامج بتعملها وتقدر تعمل غيرها", "Apps make these and can make new ones")),
        Group::BrowserCache => (tr("كاش المتصفح", "Browser cache"), tr("المواقع هتفتح أبطأ أول مرة بس", "Sites open slower the first time only")),
        Group::GraphicsCache => (tr("كاش كارت الشاشة", "Graphics cache"), tr("آمن، والألعاب والبرامج هتجهّزه تاني أول مرة تفتح", "Safe; games and apps prepare it again the next time they open")),
        Group::CrashReports => (tr("تقارير أعطال البرامج", "App crash reports"), tr("آمن، إلا لو بتبعتها للدعم الفني", "Safe, unless you still need to send them to support")),
        Group::Large => (tr("ملفات كبيرة", "Large files"), ""),
    }
}

fn why(o: &Outcome) -> &'static str {
    match o {
        Outcome::InUse => tr("برنامج شغال بيستخدمه", "A running app is using it"),
        Outcome::Changed => tr("اتغيّر بعد الفحص", "It changed after the scan"),
        Outcome::Refused(Refusal::Link) => tr("الوصول ليه عن طريق رابط", "It is reached through a link"),
        Outcome::Refused(_) => tr("مكان محمي", "A protected place"),
        Outcome::NoRoomInBin => tr("السلة مش هتاخده من غير مسح نهائي", "The trash can't take it without deleting something for good"),
        Outcome::Stopped => tr("وقّفت قبل دوره", "Stopped before its turn"),
        Outcome::Failed => tr("Windows ما نقلوش", "Windows did not move it"),
        Outcome::Moved(_) | Outcome::Gone => "",
    }
}

pub(super) fn name_of(p: &Path) -> String {
    p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// A name or a path as it is drawn inside a line of the other direction.
pub(super) fn shown(text: &str) -> String {
    crate::rtl::display_text(text)
}

pub(super) fn parent_of(p: &Path) -> String {
    p.parent().map(|d| d.display().to_string()).unwrap_or_default()
}

fn millis(t: SystemTime) -> i64 {
    t.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn line(id: impl Into<ElementId>, p: &Palette) -> Stateful<Div> {
    h_flex().id(id).w_full().h(px(ROW_H)).px_3().gap_3().items_center().text_sm().border_b_1().border_color(p.divider).hover(|s| s.bg(p.hover))
}

fn cell(text: impl Into<Para>) -> Div {
    div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(para(text))
}
