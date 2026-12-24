//! Installed apps (SC-75 to SC-79): the list, what belongs to an app, removing it with its leftovers, and limits on it. What may be
//! touched is decided in `qamra_apps`; this page only shows and asks.

mod say;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui_kit::assets::IconName as L;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use qamra_apps::listing::{self, Filter, Sort};
use qamra_apps::model::{Act, App as Program, Item as Thing, Kind as AppKind, Link, Sure};
use qamra_apps::pc::{self, Details, List, Refused, Removed, Row, Signed, Uninstalled};
use qamra_apps::proxy;
use qamra_apps::store::{self, Limit, LimitKind, Now, Store};
use qamra_apps::trial::{Answer, Trial};
use rf_core::Location;
use rf_win::dock::IconSource;
use rf_core::format::size;
use rf_core::qamra::tr;

use super::cleaning::parts::{Look, button, card, check, head, page, row, sub, words};
use crate::fluent_menu::{self, Item, Menu, MenuIcon};
use crate::folder_view::{FolderEvent, FolderView};
use crate::prompt::{self, Kind};
use crate::settings_view::switch;
use crate::theme::{self, Palette};
use crate::qamra::text::{Para, own, para};

const ROW_H: f32 = 44.;

pub(super) fn view(folder: WeakEntity<FolderView>, window: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|cx| AppsView::new(folder, window, cx)).into()
}

/// Takes every limit back: Qomra is being uninstalled (BRL-24). Windows may ask for the administrator.
pub(crate) fn undo_limits_for_uninstall() {
    let st = store();
    // (nothing set: no question from Windows)
    if st.read().is_ok_and(|n| n.limits.is_empty()) {
        return;
    }
    if let Err(e) = pc::undo_all(&st) {
        log::warn!("uninstall: limits on apps were not all taken back: {e:?}");
    }
}

fn store() -> Store {
    Store::new(crate::settings::local_data_dir().unwrap_or_else(std::env::temp_dir).join("qamra").join("apps"))
}

/// Where an app's own icon may be, the surest first.
fn icon_sources(app: &Program) -> Vec<IconSource> {
    if let Some(family) = app.package.as_ref().map(|p| p.family.as_str()) {
        // (a package's app is named by its manifest: the first one is the one people know)
        let first = rf_win::dock::iconload::package_dir(family)
            .and_then(|d| std::fs::read_to_string(d.join("AppxManifest.xml")).ok())
            .and_then(|xml| first_application(&xml));
        return first.map(|a| IconSource::Packaged(format!("{family}!{a}"))).into_iter().collect();
    }
    let mut out = Vec::new();
    // (a network path is not asked: a server that is away would hold the others up)
    if let Some(f) = app.icon_file().filter(|f| !f.starts_with(r"\\")).map(PathBuf::from).filter(|f| f.is_file()) {
        out.push(IconSource::Resource { file: f.clone(), index: app.icon_index() });
        out.push(IconSource::File(f));
    }
    out
}

/// The id of the first `<Application>` of a package's manifest.
fn first_application(xml: &str) -> Option<String> {
    let tag = xml.split("<Application ").nth(1)?.split('>').next()?;
    let id = tag.split_once(" Id=\"").or_else(|| tag.strip_prefix("Id=\"").map(|r| ("", r)))?.1;
    id.split('"').next().filter(|s| !s.is_empty()).map(str::to_string)
}

fn fill(text: &str, parts: &[(&str, &str)]) -> String {
    parts.iter().fold(text.to_string(), |t, (k, v)| t.replace(k, v))
}

fn apps_count(n: usize) -> String {
    match n {
        1 => tr("برنامج واحد", "1 app").to_string(),
        2 => tr("برنامجين", "2 apps").to_string(),
        n if n <= 10 => fill(tr("{n} برامج", "{n} apps"), &[("{n}", &n.to_string())]),
        n => fill(tr("{n} برنامج", "{n} apps"), &[("{n}", &n.to_string())]),
    }
}

fn items_count(n: usize) -> String {
    match n {
        1 => tr("عنصر واحد", "1 item").to_string(),
        2 => tr("عنصرين", "2 items").to_string(),
        n if n <= 10 => fill(tr("{n} عناصر", "{n} items"), &[("{n}", &n.to_string())]),
        n => fill(tr("{n} عنصر", "{n} items"), &[("{n}", &n.to_string())]),
    }
}

/// How long an internet block lasts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Until {
    Hour,
    Clock,
    Undone,
}

#[derive(Clone, PartialEq, Eq)]
enum Step {
    List,
    Limits,
    Details,
    Controls,
    BlockFor,
    Proxy,
    Plan,
    /// The app's own uninstaller is open.
    Uninstalling,
    /// Something short runs; what it is.
    Busy(&'static str),
    Review,
    /// The uninstaller ended and the app is still there, or there was nothing to start.
    NotRemoved(Uninstalled),
    Done,
}

struct AppsView {
    folder: WeakEntity<FolderView>,
    step: Step,
    list: Option<Arc<List>>,
    signed: HashMap<String, Option<Signed>>,
    search: Entity<InputState>,
    filter: Filter,
    sort: (Sort, bool),
    /// The apps' own icons, as they come. `None`: it has none that can be read.
    icons: HashMap<String, Option<Arc<RenderImage>>>,
    drawing: Option<Task<()>>,
    rows_at: UniformListScrollHandle,
    picked: HashSet<String>,
    app: Option<Row>,
    details: Option<Details>,
    limits: Vec<(Limit, Now)>,
    /// Why the limits could not be read.
    limits_error: Option<Refused>,
    /// The review: what was found, what is ticked, and whether the app's own uninstaller ran before.
    left: Vec<Link>,
    ticked: HashSet<usize>,
    after_uninstaller: bool,
    removed: Removed,
    until: Until,
    clock: Entity<InputState>,
    proxy_kind: proxy::Kind,
    host: Entity<InputState>,
    port: Entity<InputState>,
    note: Option<String>,
    stop: Arc<AtomicBool>,
    work: Option<Task<()>>,
    limits_work: Option<Task<()>>,
    /// Apps that were just turned off and come back by themselves unless the user confirms, with the task that counts down.
    trial: Option<(Trial, Vec<String>)>,
    trial_work: Option<Task<()>>,
    /// Apart from `work`: another button must not leave the details half read.
    details_work: Option<Task<()>>,
    signing: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl Drop for AppsView {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl AppsView {
    fn new(folder: WeakEntity<FolderView>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(tr("ابحث في البرامج", "Search apps")));
        let clock = cx.new(|cx| InputState::new(window, cx).placeholder("18:00"));
        let host = cx.new(|cx| InputState::new(window, cx).placeholder("127.0.0.1"));
        let port = cx.new(|cx| InputState::new(window, cx).placeholder("1080"));
        let mut subs = vec![cx.subscribe(&search, |v: &mut Self, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                v.to_top();
                cx.notify();
            }
        })];
        for i in [&clock, &host, &port] {
            subs.push(cx.subscribe(i, |v: &mut Self, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    v.note = None;
                    cx.notify();
                }
            }));
        }
        let mut v = Self {
            folder,
            step: Step::List,
            list: None,
            signed: HashMap::new(),
            search,
            filter: Filter::default(),
            sort: (Sort::Name, true),
            icons: HashMap::new(),
            drawing: None,
            rows_at: UniformListScrollHandle::new(),
            picked: HashSet::new(),
            app: None,
            details: None,
            limits: Vec::new(),
            limits_error: None,
            left: Vec::new(),
            ticked: HashSet::new(),
            after_uninstaller: false,
            removed: Removed::default(),
            until: Until::Hour,
            clock,
            proxy_kind: proxy::Kind::Socks5,
            host,
            port,
            note: None,
            stop: Default::default(),
            work: None,
            limits_work: None,
            trial: None,
            trial_work: None,
            details_work: None,
            signing: None,
            _subs: subs,
        };
        v.reload(cx);
        v
    }

    /// Stops what ran before, and gives the new work its own stop.
    fn fresh(&mut self) -> Arc<AtomicBool> {
        self.stop.store(true, Ordering::Relaxed);
        self.stop = Default::default();
        self.stop.clone()
    }

    fn run<T: Send + 'static>(&mut self, job: impl FnOnce() -> T + Send + 'static, then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static, cx: &mut Context<Self>) {
        self.work = Some(cx.spawn(async move |this, cx| {
            let out = cx.background_executor().spawn(async move { job() }).await;
            let _ = this.update(cx, |v, cx| {
                then(v, out, cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    // ---- what is read

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.list = None;
        self.picked.clear();
        self.run(|| pc::list(&store()), |v, r, cx| match r {
            Ok(l) => {
                v.list = Some(Arc::new(l));
                v.read_signatures(cx);
                v.read_icons(cx);
            }
            Err(e) => {
                v.list = Some(Arc::default());
                v.note = Some(say::refused(e));
            }
        }, cx);
        self.reload_limits(cx);
    }

    fn reload_limits(&mut self, cx: &mut Context<Self>) {
        self.limits_work = Some(cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async { pc::limits(&store()) }).await;
            let _ = this.update(cx, |v, cx| {
                match r {
                    Ok(l) => {
                        (v.limits, v.limits_error) = (l, None);
                        v.find_trial(cx);
                    }
                    Err(e) => v.limits_error = Some(e),
                }
                cx.notify();
            });
        }));
    }

    /// Looks at each app's signature, one after another, while the list is already on the screen.
    fn read_signatures(&mut self, cx: &mut Context<Self>) {
        let Some(list) = self.list.clone() else { return };
        self.signing = Some(cx.spawn(async move |this, cx| {
            for r in list.rows.iter().filter(|r| !r.app.hidden) {
                let app = r.app.clone();
                let id = app.id.clone();
                let s = cx.background_executor().spawn(async move { pc::signed(&app) }).await;
                if this.update(cx, |v, cx| {
                    v.signed.insert(id, s);
                    cx.notify();
                }).is_err() {
                    return;
                }
            }
        }));
    }

    /// The list starts at its top again: another search, filter or order.
    fn to_top(&self) {
        self.rows_at.scroll_to_item(0, ScrollStrategy::Top);
    }

    fn read_icons(&mut self, cx: &mut Context<Self>) {
        let Some(list) = self.list.clone() else { return };
        self.drawing = Some(cx.spawn(async move |this, cx| {
            for r in list.rows.iter().filter(|r| !r.app.hidden) {
                let app = r.app.clone();
                let id = app.id.clone();
                // (64 px: sharp up to a display at 300%)
                let icon = cx.background_executor().spawn(async move { crate::dock::icons::one(&icon_sources(&app), 64) }).await;
                if this.update(cx, |v, cx| {
                    v.icons.insert(id, icon.and_then(crate::dock::icons::to_image));
                    cx.notify();
                }).is_err() {
                    return;
                }
            }
        }));
    }

    fn apps(&self) -> Vec<Program> {
        self.list.as_ref().map(|l| l.apps()).unwrap_or_default()
    }

    fn open(&mut self, r: Row, cx: &mut Context<Self>) {
        let stop = self.fresh();
        let (app, all) = (r.app.clone(), self.apps());
        self.app = Some(r);
        self.details = None;
        self.note = None;
        self.step = Step::Details;
        self.details_work = Some(cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { pc::details(&app, &all, &stop) }).await;
            let _ = this.update(cx, |v, cx| {
                v.details = Some(r.unwrap_or_else(|e| Details { limits: Some(e), ..Default::default() }));
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn go(&mut self, to: Step, cx: &mut Context<Self>) {
        self.note = None;
        self.step = to;
        cx.notify();
    }

    fn to_list(&mut self, again: bool, cx: &mut Context<Self>) {
        self.fresh();
        self.app = None;
        self.details = None;
        self.go(Step::List, cx);
        if again {
            self.reload(cx);
        }
    }

    fn show_place(&self, path: &str, cx: &mut Context<Self>) {
        let p = PathBuf::from(path);
        super::window::go(&self.folder, FolderEvent::OpenInNewTab(Location::Path(p)), cx);
    }

    fn add_folder(&mut self, cx: &mut Context<Self>) {
        let (tx, rx) = futures::channel::oneshot::channel::<Option<PathBuf>>();
        let title = tr("اختار فولدر البرنامج", "Choose the app's folder");
        rf_win::sta::run(move |owner| {
            let _ = tx.send(rf_win::dialogs::pick(owner, title, rf_win::dialogs::Pick::Folder));
        });
        cx.spawn(async move |this, cx| {
            let Ok(Some(p)) = rx.await else { return };
            let _ = this.update(cx, |v, cx| {
                v.run(move || pc::add_folder(&p.to_string_lossy(), &store()), |v, r, cx| match r {
                    Ok(()) => v.reload(cx),
                    Err(Refused::FolderNotCertain) => v.note = Some(tr("الفولدر ده فيه حاجات تانية أو تبع Windows. اختار فولدر البرنامج نفسه.", "That folder holds other things or belongs to Windows. Choose the app's own folder.").into()),
                    Err(e) => v.note = Some(say::refused(e)),
                }, cx);
            });
        })
        .detach();
    }

    // ---- limits

    fn limit_of(&self, id: &str, off: bool) -> Option<&(Limit, Now)> {
        self.limits.iter().find(|(l, n)| l.app_id == id && l.is_off() == off && *n != Now::Ended)
    }

    fn ask_turn_off(&mut self, apps: Vec<Program>, window: &mut Window, cx: &mut Context<Self>) {
        let (title, text) = match &apps[..] {
            [] => return,
            [a] => (
                fill(tr("تعطّل {X}؟", "Turn off {X}?"), &[("{X}", &a.name)]),
                tr("هيتقفل ومش هيفتح لحد ما ترجّعه. ملفاته مش هتتمسح. احفظ شغلك فيه الأول.", "It will close and won't open until you turn it back on. Its files stay. Save your work in it first."),
            ),
            many => (
                fill(tr("تعطّل {n}؟", "Turn off {n}?"), &[("{n}", &apps_count(many.len()))]),
                tr("هيتقفلوا ومش هيفتحوا لحد ما ترجّعهم. ملفاتهم مش هتتمسح. Windows ممكن يسألك عن كل واحد.", "They will close and won't open until you turn them back on. Their files stay. Windows may ask about each one."),
            ),
        };
        let labels = vec![(tr("عطّله", "Turn off").into(), Kind::Primary), (tr("رجوع", "Back").into(), Kind::Normal)];
        let rx = prompt::pick_rich(title, text.into(), None, labels, window, cx);
        cx.spawn(async move |this, cx| {
            if rx.await == Ok(0) {
                let _ = this.update(cx, |v, cx| v.turn_off(apps, cx));
            }
        })
        .detach();
    }

    fn turn_off(&mut self, apps: Vec<Program>, cx: &mut Context<Self>) {
        let all = self.apps();
        let back = self.step.clone();
        self.step = Step::Busy(tr("بنقفله ونعطّله", "Closing it and turning it off"));
        self.note = None;
        self.run(
            move || pc::turn_off(&apps, &all, &store()),
            move |v, off, cx| {
                v.step = back;
                v.picked.clear();
                let asked = off.trial.is_some();
                if let Some(t) = off.trial {
                    let names = off.apps.iter().filter(|(_, r)| matches!(r, Ok(()) | Err(Refused::Partly(_)))).map(|(n, _)| n.clone()).collect();
                    v.start_trial(t, names, cx);
                }
                let done = off.apps;
                let many = done.len() > 1;
                let bad: Vec<String> = done.into_iter().filter_map(|(n, r)| r.err().map(|e| if many { format!("{n}: {}", say::refused(e)) } else { say::refused(e) })).collect();
                // (the question above the page says the rest)
                v.note = if bad.is_empty() && asked { None } else { Some(if bad.is_empty() { tr("اتعطّل. هتلاقيه في «البرامج اللي عليها قيود».", "Turned off. You will find it under \"Apps with limits\".").into() } else { bad.join("\n") }) };
                v.reload_limits(cx);
            },
            cx,
        );
    }

    /// A question that was open when this page was closed.
    fn find_trial(&mut self, cx: &mut Context<Self>) {
        if self.trial.is_some() || self.trial_work.is_some() || matches!(self.step, Step::Busy(_)) {
            return;
        }
        let now = store::now_secs();
        // (further away than the user's time: it is still being set, perhaps in another tab)
        let Some(t) = self.limits.iter().find_map(|(l, _)| l.on_trial(now).filter(|t| t.by <= now + qamra_apps::trial::CONFIRM_SECS)).cloned() else { return };
        let names = self.limits.iter().filter(|(l, _)| l.trial.as_ref() == Some(&t)).map(|(l, _)| l.app_name.clone()).collect();
        self.start_trial(t, names, cx);
    }

    fn start_trial(&mut self, t: Trial, names: Vec<String>, cx: &mut Context<Self>) {
        let by = t.by;
        self.trial = Some((t, names));
        self.trial_work = Some(cx.spawn(async move |this, cx| {
            while store::now_secs() < by {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |v, cx| v.answer(Answer::Undo, true, cx));
        }));
        cx.notify();
    }

    /// "Keep it off", "Undo now", or no answer in time (`late`).
    fn answer(&mut self, a: Answer, late: bool, cx: &mut Context<Self>) {
        let Some((t, names)) = self.trial.take() else { return };
        self.note = Some(if a == Answer::Keep { tr("بنثبّت التعطيل...", "Keeping it off...") } else { tr("بنرجّعه زي ما كان...", "Putting it back as it was...") }.into());
        self.trial_work = Some(cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { pc::answer(&t.id, a, &store()) }).await;
            let _ = this.update(cx, |v, cx| {
                let x = names.join(tr("، ", ", "));
                v.note = Some(fill(match (r, a, late) {
                    (Ok(()), Answer::Keep, _) => tr("{X}: متعطل لحد ما ترجّعه من «البرامج اللي عليها قيود».", "{X}: off until you turn it back on under \"Apps with limits\"."),
                    (Ok(()), _, true) => tr("{X}: رجع زي ما كان، لأنك ما أكدتش في الوقت.", "{X}: back as it was, because you did not confirm in time."),
                    (Ok(()), ..) => tr("{X}: رجع زي ما كان.", "{X}: back as it was."),
                    (Err(_), Answer::Keep, _) => tr("{X}: ما قدرناش نثبّت التعطيل، فممكن يرجع لوحده بعد شوية. لو رجع، عطّله تاني.", "{X}: this could not be confirmed, so it may come back by itself shortly. If it does, turn it off again."),
                    (Err(_), ..) => tr("{X}: لسه ما رجعش كله. Windows هيجرب يرجّعه خلال دقيقة، وتقدر ترجّعه من «البرامج اللي عليها قيود».", "{X}: not all of it is back yet. Windows will try within a minute, and you can turn it on under \"Apps with limits\"."),
                }, &[("{X}", &x)]));
                v.trial_work = None;
                v.reload_limits(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The question, above whatever the page shows.
    fn trial_bar(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let (t, names) = self.trial.as_ref()?;
        let left = (t.by - store::now_secs()).clamp(0, qamra_apps::trial::CONFIRM_SECS);
        let what = fill(tr("{X} اتعطّل. لو ما رديتش، هيرجع زي ما كان بعد {n} ث.", "{X} is off. Without an answer it goes back as it was in {n} s."), &[("{X}", &names.join(tr("، ", ", "))), ("{n}", &left.to_string())]);
        Some(div().w_full().px_6().pt_4().child(
            card(p).max_w(px(860.)).border_color(p.accent).child(Icon::new(L::Power).size(px(18.)).text_color(p.accent)).child(words(tr("كل حاجة لسه شغالة؟", "Is everything still working?"), what, p))
                .child(button("apps-trial-undo", tr("رجّعه دلوقتي", "Undo now"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.answer(Answer::Undo, false, cx))))
                .child(button("apps-trial-keep", tr("سيبه متعطل", "Keep it off"), Look::Primary, true, p).on_click(cx.listener(|v, _, _, cx| v.answer(Answer::Keep, false, cx)))),
        ))
    }

    fn block(&mut self, cx: &mut Context<Self>) {
        let Some(app) = self.app.as_ref().map(|r| r.app.clone()) else { return };
        let until = match self.until {
            Until::Undone => None,
            Until::Hour => Some(store::now_secs() + 3600),
            Until::Clock => match store::clock(&self.clock.read(cx).value()) {
                Some(at) => Some(store::now_secs() + store::seconds_until(at, pc::clock_now())),
                None => {
                    self.note = Some(tr("اكتب الوقت بالساعة والدقيقة، زي 18:00.", "Write the time as hours and minutes, such as 18:00.").into());
                    cx.notify();
                    return;
                }
            },
        };
        let all = self.apps();
        self.step = Step::Busy(tr("بنقطع عنه النت", "Blocking its internet"));
        self.run(
            move || pc::block(&app, &all, until, &store()),
            |v, r, cx| {
                v.step = Step::Controls;
                v.note = Some(match r {
                    Ok(()) => tr("النت اتقطع عنه. هتلاقيه في «البرامج اللي عليها قيود».", "Its internet is blocked. You will find it under \"Apps with limits\".").into(),
                    Err(e) => say::refused(e),
                });
                v.reload_limits(cx);
            },
            cx,
        );
    }

    fn undo(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let back = self.step.clone();
        // (`pc::undo` answers an open question about one of them itself)
        if self.limits.iter().any(|(l, _)| ids.contains(&l.id) && self.trial.as_ref().is_some_and(|(t, _)| l.trial.as_ref() == Some(t))) {
            self.trial = None;
            self.trial_work = None;
        }
        self.step = Step::Busy(tr("بنرجّعه زي ما كان", "Putting it back as it was"));
        self.note = None;
        self.run(
            move || pc::undo(&ids, &store()),
            |v, r, cx| {
                v.step = back;
                v.note = r.err().map(say::refused);
                v.reload_limits(cx);
            },
            cx,
        );
    }

    // ---- proxy

    fn read_proxy(&mut self, cx: &mut Context<Self>) -> Option<proxy::Proxy> {
        match proxy::parse(self.proxy_kind, &self.host.read(cx).value(), &self.port.read(cx).value()) {
            Ok(p) => Some(p),
            Err(b) => {
                self.note = Some(say::proxy_bad(b).into());
                cx.notify();
                None
            }
        }
    }

    fn test_proxy(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.read_proxy(cx) else { return };
        self.note = Some(tr("بنجرّب البروكسي...", "Testing the proxy...").into());
        self.run(move || proxy::test(&p, Duration::from_secs(8)), |v, r, _| {
            v.note = Some(match r {
                Ok(()) => tr("البروكسي بيرد.", "The proxy answers.").into(),
                Err(f) => say::proxy_failed(f).into(),
            });
        }, cx);
    }

    fn open_through(&mut self, exe: String, cx: &mut Context<Self>) {
        let Some(p) = self.read_proxy(cx) else { return };
        self.run(move || pc::open_through(&exe, &p), |v, r, _| {
            v.note = Some(match r {
                Ok(()) => tr("اتفتح بالبروكسي. لما تقفله وتفتحه عادي هيرجع من غيره.", "Opened through the proxy. When you close it and open it the usual way, it runs without it.").into(),
                Err(Refused::StillOpen) => tr("المتصفح مفتوح أصلا، فمش هياخد البروكسي. اقفل كل نوافذه وجرّب تاني.", "The browser is already open, so it would not take the proxy. Close all its windows and try again.").into(),
                Err(e) => say::refused(e),
            });
        }, cx);
    }

    // ---- removing

    fn uninstall(&mut self, cx: &mut Context<Self>) {
        let Some(app) = self.app.as_ref().map(|r| r.app.clone()) else { return };
        let stop = self.fresh();
        self.step = Step::Uninstalling;
        self.note = None;
        self.run(
            move || pc::uninstall(&app, &stop),
            |v, r, cx| match r {
                Ok(Uninstalled::Removed) => v.look_for_leftovers(true, cx),
                Ok(Uninstalled::StoppedWaiting) => {
                    v.step = Step::Details;
                    v.note = Some(tr("بطّلنا نستنى. نافذة الـ uninstaller لسه مفتوحة.", "We stopped waiting. The uninstaller's window is still open.").into());
                }
                Ok(Uninstalled::Declined) => {
                    v.step = Step::Plan;
                    v.note = Some(say::refused(Refused::Declined));
                }
                Ok(o) => v.step = Step::NotRemoved(o),
                Err(e) => {
                    v.step = Step::NotRemoved(Uninstalled::StillThere);
                    v.note = Some(say::refused(e));
                }
            },
            cx,
        );
    }

    /// Reads the PC again and lists what belongs to the app now.
    fn look_for_leftovers(&mut self, after_uninstaller: bool, cx: &mut Context<Self>) {
        let Some(app) = self.app.as_ref().map(|r| r.app.clone()) else { return };
        let stop = self.fresh();
        self.after_uninstaller = after_uninstaller;
        self.step = Step::Busy(tr("بندوّر على اللي فضل", "Looking for what is left"));
        self.note = None;
        self.run(
            move || {
                let l = pc::list(&store())?;
                pc::details(&app, &l.apps(), &stop).map(|d| (l, d))
            },
            |v, r, cx| match r {
                Ok((l, d)) => {
                    v.list = Some(Arc::new(l));
                    v.left = d.links;
                    v.ticked = v.left.iter().enumerate().filter(|(_, l)| l.ticked()).map(|(i, _)| i).collect();
                    if v.left.iter().any(|l| l.act() != Act::Nothing) {
                        v.step = Step::Review;
                    } else if v.after_uninstaller {
                        v.finish(Removed::default(), cx);
                    } else {
                        v.step = Step::Details;
                        v.note = Some(tr("ما لقيناش حاجة نقدر نشيلها.", "We found nothing we can remove.").into());
                    }
                }
                Err(e) => {
                    v.step = Step::Details;
                    v.note = Some(say::refused(e));
                }
            },
            cx,
        );
    }

    fn ask_and_remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked: Vec<Link> = self.left.iter().enumerate().filter(|(i, l)| self.ticked.contains(i) && l.act() != Act::Nothing).map(|(_, l)| l.clone()).collect();
        let Some(name) = self.app.as_ref().map(|r| r.app.name.clone()).filter(|_| !picked.is_empty()) else { return };
        let unsure = picked.iter().filter(|l| l.sure != Sure::Certain).count();
        let mut text = tr("الملفات هتروح للسلة، ومفاتيح الـ registry هناخد منها نسخة الأول، واللي بيشتغل لوحده هيتعطّل.", "Files go to the trash, registry keys are backed up first, and what starts by itself is switched off.").to_string();
        if unsure > 0 {
            text = format!("{text} {}", fill(tr("منهم {n} مش مؤكد إنها بتاعته.", "{n} of them may not belong to it."), &[("{n}", &items_count(unsure))]));
        }
        let title = fill(tr("تشيل {n} من {X}؟", "Remove {n} of {X}?"), &[("{n}", &items_count(picked.len())), ("{X}", &name)]);
        let labels = vec![(tr("شيلهم", "Remove").into(), Kind::Danger), (tr("رجوع", "Back").into(), Kind::Normal)];
        let rx = prompt::pick_rich_with_default(title, text, None, labels, 1, window, cx);
        cx.spawn(async move |this, cx| {
            if rx.await == Ok(0) {
                let _ = this.update(cx, |v, cx| v.remove(picked, cx));
            }
        })
        .detach();
    }

    fn remove(&mut self, picked: Vec<Link>, cx: &mut Context<Self>) {
        let Some(app) = self.app.as_ref().map(|r| r.app.clone()) else { return };
        self.step = Step::Busy(tr("بننقل البقايا للسلة", "Moving the leftovers to the trash"));
        self.note = None;
        self.run(
            move || pc::remove(&app, &picked, &store()),
            |v, r, cx| match r {
                Ok(done) => v.finish(done, cx),
                Err(e) => {
                    v.step = Step::Review;
                    v.note = Some(say::refused(e));
                }
            },
            cx,
        );
    }

    fn finish(&mut self, done: Removed, cx: &mut Context<Self>) {
        self.removed = done;
        self.step = Step::Done;
        cx.notify();
    }

    fn restore(&mut self, id: String, cx: &mut Context<Self>) {
        let back = self.step.clone();
        self.step = Step::Busy(tr("بنرجّع البقايا مكانها", "Putting the leftovers back"));
        self.note = None;
        self.run(
            move || pc::restore(&id, &store()),
            move |v, r, _| {
                v.step = back;
                v.note = Some(match r {
                    Ok(0) => {
                        v.removed.id = None;
                        tr("البقايا رجعت مكانها. البرنامج نفسه لو اتشال، محتاج يتثبّت تاني.", "The leftovers are back in place. If the app itself was removed, it has to be installed again.").into()
                    }
                    Ok(n) => fill(tr("{n} ما رجعتش: ممكن السلة اتفضّت أو المكان بقى مشغول.", "{n} could not be put back: the trash may have been emptied, or the place is taken."), &[("{n}", &items_count(n))]),
                    Err(e) => say::refused(e),
                });
            },
            cx,
        );
    }

    fn page_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        let act = |label: String, icon, f: fn(&mut Self, &mut Context<Self>)| {
            let me = me.clone();
            Item::action(label, MenuIcon::Lucide(icon), move |_, cx| {
                let _ = me.update(cx, |v, cx| f(v, cx));
            })
        };
        let mut items = vec![
            act(tr("ضيف فولدر", "Add a folder").into(), L::FolderPlus, |v, cx| v.add_folder(cx)),
            act(tr("اقرا القايمة تاني", "Read the list again").into(), L::RefreshCw, |v, cx| {
                v.note = None;
                v.reload(cx);
            }),
        ];
        // (a small local file: read when the menu opens)
        let removals = store().read().map(|n| n.removals).unwrap_or_default();
        if !removals.is_empty() {
            items.push(Item::Separator);
        }
        for r in removals.into_iter().rev().take(5) {
            let me = me.clone();
            items.push(Item::action(fill(tr("رجّع بقايا {X}", "Restore leftovers of {X}"), &[("{X}", &r.app_name)]), MenuIcon::Lucide(L::Undo2), move |_, cx| {
                let id = r.id.clone();
                let _ = me.update(cx, |v, cx| v.restore(id, cx));
            }));
        }
        fluent_menu::show(Menu { quick: Vec::new(), items }, window.mouse_position(), window, cx);
    }

    fn row_menu(&mut self, r: Row, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        let act = |label: &'static str, icon, f: fn(&mut Self, Row, &mut Window, &mut Context<Self>)| {
            let (me, r) = (me.clone(), r.clone());
            Item::action(label, MenuIcon::Lucide(icon), move |window, cx| {
                let _ = me.update(cx, |v, cx| f(v, r.clone(), window, cx));
            })
        };
        let free = r.protected.is_none();
        let mut items = vec![act(tr("التفاصيل", "Details"), L::Info, |v, r, _, cx| v.open(r, cx))];
        if r.app.location.is_some() {
            items.push(act(tr("افتح فولدره", "Open its folder"), L::FolderOpen, |v, r, _, cx| v.show_place(r.app.location.as_deref().unwrap_or_default(), cx)));
        }
        items.push(Item::Separator);
        items.push(act(tr("عطّله", "Turn off"), L::Power, |v, r, w, cx| v.ask_turn_off(vec![r.app], w, cx)).enabled(free && r.app.kind != AppKind::Store));
        items.push(act(tr("شيله", "Remove"), L::Trash, |v, r, _, cx| v.plan(r, cx)).enabled(free));
        fluent_menu::show(Menu { quick: Vec::new(), items }, window.mouse_position(), window, cx);
    }

    fn plan(&mut self, r: Row, cx: &mut Context<Self>) {
        self.open(r, cx);
        self.step = Step::Plan;
    }

    // ---- drawing

    fn note(&self, p: &Palette) -> Option<AnyElement> {
        self.note.clone().map(|n| card(p).child(Icon::new(L::Info).size(px(16.)).text_color(p.accent)).child(div().flex_1().min_w_0().text_sm().text_color(p.text).child(para(n))).into_any_element())
    }

    fn back(&self, id: &'static str, label: &'static str, p: &Palette, f: impl Fn(&mut Self, &mut Context<Self>) + 'static, cx: &mut Context<Self>) -> AnyElement {
        h_flex().id(id).gap_1().items_center().min_h(px(28.)).text_sm().text_color(p.accent).cursor_pointer().tab_index(0)
            .child(Icon::new(super::back_icon()).size(px(14.)))
            .child(para(label))
            .on_click(cx.listener(move |v, _, _, cx| f(v, cx)))
            .into_any_element()
    }

    fn to_app(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        self.back("apps-to-app", tr("ارجع للبرنامج", "Back to the app"), p, |v, cx| v.go(Step::Details, cx), cx)
    }

    fn chip(&self, id: &'static str, label: String, on: bool, p: &Palette) -> Stateful<Div> {
        h_flex().id(id).gap_1().min_h(px(28.)).px_3().items_center().rounded_full().border_1().text_xs().cursor_pointer().tab_index(0)
            .border_color(if on { p.accent } else { p.border })
            .text_color(if on { p.accent } else { p.text })
            .hover(|s| s.bg(p.hover))
            .when(on, |d| d.child(Icon::new(L::Check).size(px(12.))))
            .child(para(label))
    }

    fn list_page(&mut self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let list = self.list.clone();
        let rows: &[Row] = list.as_ref().map_or(&[], |l| &l.rows);
        let query = self.search.read(cx).value().to_string();
        let shown = listing::arrange(rows, &query, self.filter, self.sort, &self.signed);
        let active = self.limits.iter().filter(|(_, n)| *n != Now::Ended).count();
        let kinds = |v: &Self, id, label: &str, kind| v.chip(id, label.into(), v.filter.kind == Some(kind), p).on_click(cx.listener(move |v, _, _, cx| {
            v.filter.kind = if v.filter.kind == Some(kind) { None } else { Some(kind) };
            v.to_top();
            cx.notify();
        }));
        let top = h_flex().w_full().gap_3().items_center()
            .child(super::cleaning::parts::title(tr("البرامج", "Apps"), p).flex_1())
            .child(div().w(px(280.)).child(crate::text_menu::input(&self.search).prefix(Icon::new(L::Search).size(px(14.)).text_color(p.text_tertiary)).cleanable(true)))
            .child(self.icon_button("apps-menu", L::Ellipsis, tr("المزيد", "More"), p).on_click(cx.listener(|v, _, w, cx| v.page_menu(w, cx))));
        let chips = row()
            .child(kinds(self, "apps-desktop", tr("برامج سطح المكتب", "Desktop apps"), AppKind::Desktop))
            .child(kinds(self, "apps-store", tr("من Store", "From Store"), AppKind::Store))
            .child(self.chip("apps-unsigned", tr("من غير توقيع", "Not signed").into(), self.filter.unsigned, p).on_click(cx.listener(|v, _, _, cx| {
                v.filter.unsigned = !v.filter.unsigned;
                v.to_top();
                cx.notify();
            })))
            .child(button("apps-limits", if active > 0 { fill(tr("البرامج اللي عليها قيود ({n})", "Apps with limits ({n})"), &[("{n}", &active.to_string())]) } else { tr("البرامج اللي عليها قيود", "Apps with limits").into() }, Look::Link, true, p).on_click(cx.listener(|v, _, _, cx| {
                v.go(Step::Limits, cx);
                v.reload_limits(cx);
            })));
        let mut out = v_flex().size_full().p_6().gap_3().child(top).child(chips).children(self.note(p));
        if self.list.is_none() {
            return out.child(head(tr("بنقرا قايمة البرامج", "Reading the list of apps"), tr("بنجمعها من سجلات Windows وStore.", "From Windows' records and the Store."), p));
        }
        if !self.picked.is_empty() {
            let picked: Vec<Row> = rows.iter().filter(|r| self.picked.contains(&r.app.id)).cloned().collect();
            let bytes: u64 = picked.iter().filter_map(|r| r.app.size).sum();
            let n = picked.len();
            let label = match n {
                1 => fill(tr("متحدد برنامج واحد، {X}", "1 app selected, {X}"), &[("{X}", &size(bytes))]),
                _ => fill(tr("متحدد {n}، {X}", "{n} selected, {X}"), &[("{n}", &apps_count(n)), ("{X}", &size(bytes))]),
            };
            let one = picked.first().cloned().filter(|_| n == 1);
            let can_off = picked.iter().all(|r| r.app.kind != AppKind::Store);
            let off: Vec<Program> = picked.into_iter().map(|r| r.app).collect();
            out = out.child(card(p).child(div().flex_1().text_sm().child(para(label)))
                .child(button("apps-off", tr("عطّله", "Turn off"), Look::Plain, can_off, p).when(can_off, |d| d.on_click(cx.listener(move |v, _, w, cx| v.ask_turn_off(off.clone(), w, cx)))).when(!can_off, |d| tip(d, tr("Windows مش بيسمح بتعطيل برامج Store من هنا.", "Windows does not let Store apps be turned off from here."))))
                .child(button("apps-remove", tr("شيله", "Remove"), Look::Danger, one.is_some(), p)
                    .when(one.is_none(), |d| tip(d, tr("الإزالة برنامج برنامج، لأن كل واحد ليه الـ uninstaller بتاعه.", "Apps are removed one at a time, because each has its own uninstaller.")))
                    .when_some(one, |d, r| d.on_click(cx.listener(move |v, _, _, cx| v.plan(r.clone(), cx)))))
                .child(button("apps-clear", tr("الغي التحديد", "Clear selection"), Look::Link, true, p).on_click(cx.listener(|v, _, _, cx| {
                    v.picked.clear();
                    cx.notify();
                }))));
        }
        if shown.is_empty() {
            let t = if query.trim().is_empty() { tr("مفيش برامج بالفلتر ده", "No apps match these filters").to_string() } else { fill(tr("مفيش نتيجة لـ «{X}»", "No match for \"{X}\""), &[("{X}", query.trim())]) };
            return out.child(head(t, tr("راجع الاسم. لو البرنامج من غير تثبيت، ضيف الفولدر بتاعه من زرار «ضيف فولدر».", "Check the name. If it runs without installing, use Add a folder."), p)).child(
                row().child(button("apps-search-clear", tr("امسح البحث", "Clear the search"), Look::Plain, true, p).on_click(cx.listener(|v, _, w, cx| {
                    v.search.update(cx, |s, cx| s.set_value("", w, cx));
                    v.filter = Filter::default();
                    cx.notify();
                }))).child(button("apps-add", tr("ضيف فولدر", "Add a folder"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.add_folder(cx)))),
            );
        }
        let total = shown.len();
        let sortable = |v: &Self, id: &'static str, label: &'static str, by: Sort| {
            let (now, up) = v.sort;
            h_flex().id(id).gap_1().items_center().cursor_pointer().tab_index(0).child(para(label))
                .child(Icon::new(match (now == by, up) { (false, _) => L::ChevronsUpDown, (_, true) => L::ChevronUp, _ => L::ChevronDown }).size(px(12.)))
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.sort = if v.sort.0 == by { (by, !v.sort.1) } else { (by, by == Sort::Name) };
                    v.to_top();
                    cx.notify();
                }))
        };
        let header = h_flex().w_full().h(px(36.)).px_3().gap_3().items_center().text_xs().text_color(p.text_secondary).border_b_1().border_color(p.border)
            .child(div().w(px(18.)).flex_shrink_0())
            .child(div().flex_1().min_w_0().child(sortable(self, "apps-by-name", tr("الاسم", "Name"), Sort::Name)))
            // (in a narrow tab the publisher gives way, so that the names stay readable)
            .child(div().w(relative(0.23)).max_w(px(240.)).flex_shrink_0().child(para(tr("الناشر والتوقيع", "Publisher"))))
            .child(div().w(px(84.)).flex_shrink_0().child(sortable(self, "apps-by-size", tr("الحجم", "Size"), Sort::Size)))
            .child(div().w(px(92.)).flex_shrink_0().child(sortable(self, "apps-by-date", tr("اتثبت", "Installed"), Sort::Installed)))
            .child(div().w(px(28.)).flex_shrink_0());
        // every app in one list: only the rows in sight are drawn
        let body = uniform_list("apps-rows", total, cx.processor(move |v, range: std::ops::Range<usize>, window, cx| {
            let p = Palette::for_window(window);
            let Some(list) = v.list.clone() else { return Vec::new() };
            range.filter_map(|n| shown.get(n)).filter_map(|&i| Some(v.app_row(i, list.rows.get(i)?, &p, cx))).collect::<Vec<_>>()
        }))
        .track_scroll(&self.rows_at)
        .w_full()
        .flex_1()
        .min_h_0();
        out.child(v_flex().w_full().flex_1().min_h_0().child(header).child(body))
            .child(div().w_full().text_xs().text_color(p.text_secondary).child(para(apps_count(total))))
    }

    fn app_row(&self, i: usize, r: &Row, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let (id, on) = (r.app.id.clone(), self.picked.contains(&r.app.id));
        let publisher = match r.protected {
            Some(w) => say::protected_short(w).to_string(),
            None => {
                let s = say::signed(self.signed.get(&r.app.id).copied());
                match (r.app.publisher.is_empty(), s.is_empty()) {
                    (false, false) => format!("{}{}{s}", r.app.publisher, tr("، ", ", ")),
                    (false, true) => r.app.publisher.clone(),
                    (true, _) => s.to_string(),
                }
            }
        };
        let first = if r.protected.is_some() {
            div().w(px(18.)).flex_shrink_0().child(Icon::new(L::Lock).size(px(14.)).text_color(p.text_tertiary)).into_any_element()
        } else {
            check(on, p).id(("apps-tick", i)).cursor_pointer().tab_index(0).on_click(cx.listener(move |v, _, _, cx| {
                cx.stop_propagation();
                if !v.picked.remove(&id) {
                    v.picked.insert(id.clone());
                }
                cx.notify();
            })).into_any_element()
        };
        let limited = self.limits.iter().any(|(l, n)| l.app_id == r.app.id && *n != Now::Ended);
        let (open, menu) = (r.clone(), r.clone());
        h_flex().id(("apps-row", i)).w_full().h(px(ROW_H)).flex_shrink_0().px_3().gap_3().items_center().text_sm().border_b_1().border_color(p.divider).cursor_pointer().tab_index(0)
            .hover(|s| s.bg(p.hover))
            .when(on, |d| d.bg(p.selection))
            .child(first)
            .child(h_flex().flex_1().min_w_0().gap_2().items_center()
                .child(match self.icons.get(&r.app.id).cloned().flatten() {
                    Some(picture) => img(picture).size(px(24.)).flex_shrink_0().into_any_element(),
                    None => h_flex().size(px(24.)).flex_shrink_0().items_center().justify_center().child(Icon::new(match r.app.kind { AppKind::Desktop => L::AppWindow, AppKind::Store => L::Package, AppKind::Portable => L::Folder }).size(px(18.)).text_color(p.accent)).into_any_element(),
                })
                .child(cell(own(r.app.name.clone())).flex_1())
                .when(limited, |d| d.child(super::cleaning::parts::badge(tr("عليه قيد", "Limited"), false, p))))
            .child(cell(publisher).w(relative(0.23)).max_w(px(240.)).flex_shrink_0().text_color(p.text_secondary))
            .child(cell(r.app.size.map(size).unwrap_or_default()).w(px(84.)).flex_shrink_0())
            .child(cell(r.app.installed.map(|s| rf_core::format::date(s * 1000)).unwrap_or_default()).w(px(92.)).flex_shrink_0().text_color(p.text_secondary))
            .child(self.icon_button(("apps-more", i), L::Ellipsis, tr("المزيد", "More"), p).on_click(cx.listener(move |v, _, w, cx| {
                cx.stop_propagation();
                v.row_menu(menu.clone(), w, cx);
            })))
            .on_click(cx.listener(move |v, _, _, cx| v.open(open.clone(), cx)))
            .into_any_element()
    }

    fn icon_button(&self, id: impl Into<ElementId>, icon: L, label: &'static str, p: &Palette) -> Stateful<Div> {
        let d = div().id(id).size(px(28.)).flex().flex_shrink_0().items_center().justify_center().rounded(theme::RADIUS_SM).cursor_pointer().tab_index(0).hover(|s| s.bg(p.hover)).child(Icon::new(icon).size(px(16.)).text_color(p.text_secondary));
        tip(d, label)
    }

    fn details_page(&self, r: &Row, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut out = v_flex().child(self.back("apps-back", tr("ارجع للبرامج", "Back to apps"), p, |v, cx| v.to_list(false, cx), cx));
        let mut facts: Vec<String> = Vec::new();
        if !r.app.version.is_empty() {
            facts.push(fill(tr("الإصدار {v}", "Version {v}"), &[("{v}", &r.app.version)]));
        }
        if let Some(s) = r.app.size {
            facts.push(fill(tr("حجمه {X}", "{X}"), &[("{X}", &size(s))]));
        }
        if !r.app.publisher.is_empty() {
            facts.push(r.app.publisher.clone());
        }
        let plan = r.clone();
        out = out.child(h_flex().w_full().gap_3().items_start().child(head(own(r.app.name.clone()), facts.join(tr("، ", ", ")), p).flex_1().min_w_0()).when(r.protected.is_none(), |d| {
            d.child(button("apps-plan", tr("شيل البرنامج", "Remove app"), Look::Danger, true, p).on_click(cx.listener(move |v, _, _, cx| {
                v.app = Some(plan.clone());
                v.go(Step::Plan, cx);
            })))
        }));
        out = out.children(self.note(p));
        if let Some(w) = r.protected {
            let (a, b) = say::protected(w);
            out = out.child(card(p).child(Icon::new(L::ShieldCheck).size(px(18.)).text_color(p.accent)).child(words(a, b, p)).child(super::cleaning::parts::badge(tr("محمي", "Protected"), false, p)));
        } else {
            let id = &r.app.id;
            let (off, offline) = (self.limit_of(id, true).map(|l| l.0.id.clone()), self.limit_of(id, false).map(|l| l.0.id.clone()));
            let can = self.details.as_ref().is_some_and(|d| d.limits.is_none());
            let app = r.app.clone();
            out = out.child(row()
                .child(match off {
                    Some(l) => button("apps-on", tr("رجّعه", "Turn on"), Look::Plain, true, p).on_click(cx.listener(move |v, _, _, cx| v.undo(vec![l.clone()], cx))),
                    None => button("apps-turn-off", tr("عطّله", "Turn off"), Look::Plain, can, p).when(can, |d| d.on_click(cx.listener(move |v, _, w, cx| v.ask_turn_off(vec![app.clone()], w, cx)))),
                })
                .child(match offline {
                    Some(l) => button("apps-online", tr("رجّع النت", "Unblock"), Look::Plain, true, p).on_click(cx.listener(move |v, _, _, cx| v.undo(vec![l.clone()], cx))),
                    None => button("apps-offline", tr("اقطع عنه النت", "Block its internet"), Look::Plain, can, p).when(can, |d| d.on_click(cx.listener(|v, _, _, cx| v.go(Step::BlockFor, cx)))),
                })
                .child(button("apps-controls", tr("تحكم أكتر", "More controls"), Look::Link, true, p).on_click(cx.listener(|v, _, _, cx| v.go(Step::Controls, cx)))));
            if r.app.kind == AppKind::Store {
                out = out.child(sub(tr("برامج Store بيتحكم فيها Windows: تقدر تشيلها من هنا، بس مش تعطّلها أو تقطع عنها النت.", "Windows controls Store apps: you can remove them here, but not turn them off or block their internet."), p));
            } else if let Some(why) = self.details.as_ref().and_then(|d| d.limits) {
                out = out.child(sub(say::refused(why), p));
            }
        }
        let Some(d) = &self.details else {
            return out.child(sub(tr("بندوّر على فولدراته ومفاتيحه وخدماته...", "Looking for its folders, registry keys and services..."), p));
        };
        if d.links.is_empty() {
            return out.child(sub(tr("ما لقيناش حاجة مرتبطة بالبرنامج.", "Nothing linked to this app was found."), p));
        }
        let mut list = v_flex().w_full().gap_2();
        for (i, l) in d.links.iter().enumerate() {
            let what = match l.size {
                Some(b) => format!("{}{}{}{}{}", say::kind(l), tr("، ", ", "), say::why(l.why), tr("، ", ", "), size(b)),
                None => format!("{}{}{}", say::kind(l), tr("، ", ", "), say::why(l.why)),
            };
            let place = l.place();
            let mut c = card(p).id(("apps-link", i)).child(Icon::new(thing_icon(l)).size(px(18.)).text_color(p.accent)).child(words(l.name(), what, p).overflow_hidden()).child(super::cleaning::parts::badge(say::sure(l.sure), false, p));
            c = tip(c, place.clone());
            if matches!(l.item, Thing::Folder(_)) {
                c = c.child(button(("apps-show", i), tr("افتحه", "Open it"), Look::Link, true, p).on_click(cx.listener(move |v, _, _, cx| v.show_place(&place, cx))));
            }
            list = list.child(c);
        }
        out.child(list)
    }

    fn controls_page(&self, r: &Row, p: &Palette, cx: &mut Context<Self>) -> Div {
        let (off, offline) = (self.limit_of(&r.app.id, true).cloned(), self.limit_of(&r.app.id, false).cloned());
        let can = r.protected.is_none() && self.details.as_ref().is_some_and(|d| d.limits.is_none());
        let me = cx.entity().downgrade();
        let on = off.is_none();
        let app = r.app.clone();
        let power = card(p)
            .child(words(if on { tr("البرنامج شغال", "The app is on") } else { tr("البرنامج متعطل", "The app is off") }, tr("اقفله من هنا عشان ما يفتحش ولا يشتغل في الخلفية", "Turn it off so it can't open or run in the background"), p))
            .when(can || !on, |d| d.child(switch("apps-sw-on", p, on, {
                let me = me.clone();
                move |w, cx| {
                    let (off, app) = (off.clone(), app.clone());
                    let _ = me.update(cx, |v, cx| match off {
                        Some((l, _)) => v.undo(vec![l.id], cx),
                        None => v.ask_turn_off(vec![app], w, cx),
                    });
                }
            })));
        let online = offline.is_none();
        let net = card(p)
            .child(words(tr("النت", "Internet"), if online { tr("مش مقطوع من قمرة. اقفله عشان تقطع النت عن البرنامج ده بس.", "Not blocked by Qomra. Turn off to block this app only.") } else { tr("مقطوع عن البرنامج ده بس", "Blocked for this app only") }, p))
            .when(can || !online, |d| d.child(switch("apps-sw-net", p, online, move |_, cx| {
                let offline = offline.clone();
                let _ = me.update(cx, |v, cx| match offline {
                    Some((l, _)) => v.undo(vec![l.id], cx),
                    None => v.go(Step::BlockFor, cx),
                });
            })));
        let browser = self.details.as_ref().and_then(|d| d.main.clone()).filter(|m| proxy::takes_proxy(m));
        let through = card(p).child(words(
            tr("بروكسي خاص بيه", "Its own proxy"),
            if browser.is_some() { tr("افتح المتصفح ده بس ببروكسي", "Open only this browser through a proxy") } else { tr("مش متاح للبرنامج ده: محتاج إضافة شبكة، ومش في الإصدار ده. شغال مع متصفحات Chromium بس.", "Not available for this app: it needs a network add-on, which is not in this version. It works with Chromium browsers only.") },
            p,
        )).when(browser.is_some(), |d| d.child(button("apps-proxy", tr("ظبّطه", "Set up"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.go(Step::Proxy, cx)))));
        let time = card(p).child(words(tr("تاريخ ووقت خاص بيه", "Its own date and time"), tr("مش متاح في الإصدار ده: Windows مالوش طريقة لده من غير ما ندخّل كود جوه البرنامج.", "Not available in this version: Windows has no way to do it without putting code inside the app."), p));
        v_flex().child(self.to_app(p, cx)).child(head(fill(tr("التحكم في {X}", "Controls for {X}"), &[("{X}", &r.app.name)]), tr("كل قيد تقدر ترجّعه في أي وقت.", "You can undo each limit at any time."), p)).children(self.note(p))
            .when_some(self.details.as_ref().and_then(|d| d.limits).filter(|_| r.app.kind != AppKind::Store), |d, w| d.child(sub(say::refused(w), p)))
            .when(r.app.kind == AppKind::Store, |d| d.child(sub(tr("برامج Store بيتحكم فيها Windows، فالقيود مش متاحة ليها.", "Windows controls Store apps, so limits are not available for them."), p)))
            .child(v_flex().gap_2().child(power).child(net).child(through).child(time))
    }

    fn choice(&self, id: &'static str, on: bool, a: &'static str, b: &'static str, p: &Palette) -> Stateful<Div> {
        card(p).id(id).cursor_pointer().tab_index(0).hover(|s| s.bg(p.hover)).when(on, |d| d.border_color(p.accent))
            .child(div().size(px(18.)).flex_shrink_0().rounded_full().border_1().border_color(if on { p.accent } else { p.text_tertiary }).flex().items_center().justify_center().when(on, |d| d.child(div().size(px(10.)).rounded_full().bg(p.accent))))
            .child(words(a, b, p))
    }

    fn block_page(&self, r: &Row, p: &Palette, cx: &mut Context<Self>) -> Div {
        let back = self.to_app(p, cx);
        let one = |id, u: Until, a, b| self.choice(id, self.until == u, a, b, p).on_click(cx.listener(move |v, _, _, cx| {
            v.until = u;
            v.note = None;
            cx.notify();
        }));
        v_flex().child(back)
            .child(head(tr("تقطع النت لحد إمتى؟", "Block the internet for how long?"), fill(tr("{X} بس. باقي الجهاز متصل.", "Only {X}. The rest of your PC stays online."), &[("{X}", &r.app.name)]), p))
            .children(self.note(p))
            .child(v_flex().gap_2()
                .child(one("apps-hour", Until::Hour, tr("ساعة واحدة", "1 hour"), tr("هيرجع لوحده", "It comes back by itself")))
                .child(one("apps-clock", Until::Clock, tr("لحد وقت تحدده", "Until a time you choose"), tr("هيرجع لوحده أول ما الساعة تيجي", "It comes back by itself at that time")).when(self.until == Until::Clock, |d| d.child(div().w(px(100.)).child(crate::text_menu::input(&self.clock)))))
                .child(one("apps-undone", Until::Undone, tr("لحد ما ترجّعه", "Until you undo it"), tr("هتلاقيه في «البرامج اللي عليها قيود»", "You will find it under \"Apps with limits\""))))
            .child(sub(tr("Windows هيسألك مرة عشان قمرة تضيف القاعدة في جدار الحماية.", "Windows will ask you once so Qomra can add the firewall rule."), p))
            .child(row().child(button("apps-block", tr("اقطع النت", "Block internet"), Look::Primary, true, p).on_click(cx.listener(|v, _, _, cx| v.block(cx)))).child(button("apps-block-back", tr("رجوع", "Back"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.go(Step::Controls, cx)))))
    }

    fn proxy_page(&self, r: &Row, p: &Palette, cx: &mut Context<Self>) -> Div {
        let Some(exe) = self.details.as_ref().and_then(|d| d.main.clone()) else { return v_flex().child(self.to_app(p, cx)) };
        let back = self.to_app(p, cx);
        let kind = |id, k, a, b| self.choice(id, self.proxy_kind == k, a, b, p).on_click(cx.listener(move |v, _, _, cx| {
            v.proxy_kind = k;
            v.note = None;
            cx.notify();
        }));
        v_flex().child(back)
            .child(head(fill(tr("افتح {X} ببروكسي", "Open {X} through a proxy"), &[("{X}", &r.app.name)]), tr("للمرة دي بس، من غير ما يأثر على باقي الجهاز. المتصفح لازم يكون مقفول الأول.", "For this time only, without changing the rest of your PC. The browser must be closed first."), p))
            .children(self.note(p))
            .child(v_flex().gap_2().child(kind("apps-socks", proxy::Kind::Socks5, "SOCKS5", tr("الأشهر في برامج البروكسي", "The usual one of proxy programs"))).child(kind("apps-http", proxy::Kind::Http, "HTTP", tr("للمتصفحات", "For browsers"))))
            .child(card(p).child(words(tr("العنوان", "Address"), tr("اسم أو رقم، من غير http://", "A name or a number, without http://"), p)).child(div().w(px(240.)).child(crate::text_menu::input(&self.host))))
            .child(card(p).child(words(tr("البورت", "Port"), tr("رقم من 1 لـ 65535", "A number from 1 to 65535"), p)).child(div().w(px(100.)).child(crate::text_menu::input(&self.port))))
            .child(row()
                .child(button("apps-proxy-open", tr("افتحه بالبروكسي", "Open through the proxy"), Look::Primary, true, p).on_click(cx.listener(move |v, _, _, cx| v.open_through(exe.clone(), cx))))
                .child(button("apps-proxy-test", tr("جرّب البروكسي", "Test the proxy"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.test_proxy(cx)))))
    }

    fn plan_page(&self, r: &Row, p: &Palette, cx: &mut Context<Self>) -> Div {
        let own = r.app.has_uninstaller();
        let store_app = r.app.kind == AppKind::Store;
        let undo = tr("بيرجع", "Can be undone");
        let line = |a: &'static str, b: &'static str, tag: &'static str, bad| card(p).child(words(a, b, p)).child(super::cleaning::parts::badge(tag, bad, p));
        let mut list = v_flex().gap_2();
        if store_app {
            list = list.child(line(tr("1. Windows يشيل البرنامج", "1. Windows removes the app"), tr("البرنامج نفسه مش بيرجع. لو احتجته، ثبّته تاني من Store.", "The app itself can't be restored. Install it again from the Store if you need it."), tr("نهائي", "Permanent"), true));
        } else if own {
            list = list.child(line(tr("1. نشغّل الـ uninstaller الأصلي", "1. Run the original uninstaller"), tr("البرنامج نفسه مش بيرجع. لو احتجته، ثبّته تاني.", "The app itself can't be restored. Reinstall it if you need it."), tr("نهائي", "Permanent"), true));
        } else {
            list = list.child(line(tr("البرنامج مالوش uninstaller", "This app has no uninstaller"), tr("قمرة تقدر تشيله: الملفات للسلة، ونسخة من الـ registry", "Qomra can remove it: files go to the trash, with a registry backup"), tr("ناقص", "Missing"), false));
        }
        let (two, three) = if own { (tr("2. ندوّر على اللي فضل", "2. Look for what is left"), tr("3. ناخد نسخة من الـ registry", "3. Back up the registry")) } else { (tr("1. نجمع اللي تبع البرنامج", "1. Gather what belongs to the app"), tr("2. ناخد نسخة من الـ registry", "2. Back up the registry")) };
        list = list.child(line(two, tr("وتراجعه قبل أي نقل للسلة", "You review it before anything goes to the trash"), undo, false)).child(line(three, tr("عشان ترجّع المفاتيح اللي هتتشال", "So the removed keys can be restored"), undo, false));
        v_flex().child(self.to_app(p, cx))
            .child(head(fill(tr("خطة إزالة {X}", "Plan to remove {X}"), &[("{X}", &r.app.name)]), tr("مفيش حاجة هتتغير غير لما توافق.", "Nothing changes until you approve."), p))
            .children(self.note(p))
            .child(list)
            .child(row()
                .child(button("apps-go", if own { tr("وافق وشيله", "Approve and remove") } else { tr("راجع اللي هيتشال", "Review what will go") }, if own { Look::Danger } else { Look::Primary }, true, p).on_click(cx.listener(move |v, _, _, cx| if own { v.uninstall(cx) } else { v.look_for_leftovers(false, cx) })))
                .child(button("apps-plan-back", tr("رجوع", "Back"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.go(Step::Details, cx)))))
    }

    fn uninstalling_page(&self, r: &Row, p: &Palette, cx: &mut Context<Self>) -> Div {
        if r.app.kind == AppKind::Store {
            return v_flex().child(head(fill(tr("Windows بيشيل {X}", "Windows is removing {X}"), &[("{X}", &r.app.name)]), tr("غالبا بيخلص في ثواني.", "This usually takes seconds."), p));
        }
        v_flex()
            .child(head(tr("كمّل خطواته في نافذته", "Follow the steps in its window"), tr("مش بنعرف فاضل قد إيه، لأن ده برنامج الشركة نفسها. لو بطّلت تستنى، هيفضل مفتوح.", "We can't tell how long is left, because this is the maker's own tool. If you stop waiting, it stays open."), p))
            .child(row().child(button("apps-stop", tr("بطّل تستنى", "Stop waiting"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| {
                v.stop.store(true, Ordering::Relaxed);
                cx.notify();
            }))))
    }

    fn not_removed_page(&self, how: Uninstalled, p: &Palette, cx: &mut Context<Self>) -> Div {
        let missing = how == Uninstalled::Missing;
        let (a, b) = if missing {
            (tr("ملف الـ uninstaller مش موجود", "The uninstaller's file is gone"), tr("قمرة تقدر تشيله: الملفات للسلة، ونسخة من الـ registry", "Qomra can remove it: files go to the trash, with a registry backup"))
        } else {
            (tr("الـ uninstaller ما كملش", "The uninstaller did not finish"), tr("ممكن يكون شال جزء. لو البرنامج لسه مفتوح، اقفله الأول.", "It may have removed some parts. If the app is still open, close it first."))
        };
        // (what a Store package left is Windows' to clean up)
        let store_app = self.app.as_ref().is_some_and(|r| r.app.kind == AppKind::Store);
        v_flex().child(head(a, b, p)).children(self.note(p)).child(row()
            .when(!missing, |d| d.child(button("apps-again", tr("جرّب تاني", "Try again"), Look::Primary, true, p).on_click(cx.listener(|v, _, _, cx| v.uninstall(cx)))))
            .when(!store_app, |d| d.child(button("apps-ours", tr("راجع اللي هيتشال", "Review what will go"), if missing { Look::Primary } else { Look::Plain }, true, p).on_click(cx.listener(|v, _, _, cx| v.look_for_leftovers(false, cx)))))
            .child(button("apps-leave", tr("سيبه", "Leave it"), Look::Link, true, p).on_click(cx.listener(|v, _, _, cx| v.to_list(true, cx)))))
    }

    fn review_page(&self, r: &Row, p: &Palette, cx: &mut Context<Self>) -> Div {
        let bytes: u64 = self.left.iter().filter(|l| l.act() != Act::Nothing).filter_map(|l| l.size).sum();
        let n = self.left.iter().filter(|l| l.act() != Act::Nothing).count();
        let title = if self.after_uninstaller { fill(tr("فضل {n}، {X}", "{n} left, {X}"), &[("{n}", &items_count(n)), ("{X}", &size(bytes))]) } else { fill(tr("{n} تبع {A}، {X}", "{n} of {A}, {X}"), &[("{n}", &items_count(n)), ("{A}", &r.app.name), ("{X}", &size(bytes))]) };
        let header = h_flex().w_full().h(px(36.)).px_3().gap_3().items_center().text_xs().text_color(p.text_secondary).border_b_1().border_color(p.border)
            .child(div().w(px(18.)).flex_shrink_0())
            .child(div().flex_1().child(para(tr("الاسم", "Name"))))
            .child(div().w(px(90.)).child(para(tr("الثقة", "Confidence"))))
            .child(div().w(px(90.)).child(para(tr("الحجم", "Size"))))
            .child(div().w(px(150.)).child(para(tr("النوع", "Type"))));
        let mut body = v_flex().w_full().child(header);
        for (i, l) in self.left.iter().enumerate() {
            let can = l.act() != Act::Nothing;
            let on = self.ticked.contains(&i);
            let d = h_flex().id(("apps-left", i)).w_full().min_h(px(ROW_H)).py_1().px_3().gap_3().items_center().text_sm().border_b_1().border_color(p.divider)
                .child(if can { check(on, p) } else { div().w(px(18.)).flex_shrink_0().child(Icon::new(L::Lock).size(px(14.)).text_color(p.text_tertiary)) })
                .child(words(l.name(), say::why(l.why), p).overflow_hidden())
                .child(cell(say::sure(l.sure)).w(px(90.)))
                .child(cell(l.size.map(size).unwrap_or_default()).w(px(90.)))
                .child(cell(say::kind(l)).w(px(150.)).text_color(p.text_secondary))
                .when(can, |d| d.cursor_pointer().tab_index(0).hover(|s| s.bg(p.hover)).on_click(cx.listener(move |v, _, _, cx| {
                    if !v.ticked.remove(&i) {
                        v.ticked.insert(i);
                    }
                    cx.notify();
                })));
            body = body.child(tip(d, l.place()));
        }
        let k = self.ticked.len();
        v_flex()
            .child(head(title, tr("المؤكد بس متحدد. الملفات بتروح للسلة، ومفاتيح الـ registry بناخد منها نسخة الأول.", "Only certain items are selected. Files go to the trash, and registry keys are backed up first."), p))
            .children(self.note(p))
            .child(body)
            .child(row()
                .child(button("apps-remove-left", fill(tr("شيل المتحدد ({n})", "Remove selected ({n})"), &[("{n}", &k.to_string())]), Look::Danger, k > 0, p).when(k > 0, |d| d.on_click(cx.listener(|v, _, w, cx| v.ask_and_remove(w, cx)))))
                .child(button("apps-keep", tr("سيب كله", "Keep all"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| if v.after_uninstaller { v.finish(Removed::default(), cx) } else { v.to_list(true, cx) }))))
    }

    fn done_page(&self, r: &Row, p: &Palette, cx: &mut Context<Self>) -> Div {
        let d = &self.removed;
        let what = if d.bytes > 0 { fill(tr("هيفضى {X} بعد تفريغ السلة.", "This frees {X} once the trash is emptied."), &[("{X}", &size(d.bytes))]) } else { r.app.name.clone() };
        let title = if self.after_uninstaller { tr("البرنامج اتشال", "The app was removed") } else if d.left.is_empty() { tr("اللي حددته اتشال", "What you selected was removed") } else { tr("اتشال جزء", "Part of it was removed") };
        let mut out = v_flex().child(head(title, what, p)).children(self.note(p));
        if let Some(id) = d.id.clone() {
            out = out.child(card(p).child(Icon::new(L::Trash).size(px(18.)).text_color(p.accent)).child(words(tr("البقايا في السلة", "Leftovers are in the trash"), tr("ونسخة الـ registry محفوظة", "The registry backup is kept"), p))
                .child(button("apps-restore", tr("رجّعهم", "Restore"), Look::Plain, true, p).on_click(cx.listener(move |v, _, _, cx| v.restore(id.clone(), cx)))));
        }
        if d.declined {
            out = out.child(sub(say::refused(Refused::Declined), p));
        }
        if !d.left.is_empty() {
            let mut names = d.left.iter().take(8).cloned().collect::<Vec<_>>().join(tr("، ", ", "));
            if d.left.len() > 8 {
                names.push('…');
            }
            out = out.child(card(p).child(words(fill(tr("لسه مكانها: {n}", "Still there: {n}"), &[("{n}", &items_count(d.left.len()))]), names, p)));
        }
        out.child(row().child(button("apps-done", tr("ارجع للبرامج", "Back to apps"), Look::Primary, true, p).on_click(cx.listener(|v, _, _, cx| v.to_list(true, cx)))))
    }

    fn limits_page(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let out = v_flex().child(self.back("apps-limits-back", tr("ارجع للبرامج", "Back to apps"), p, |v, cx| v.to_list(false, cx), cx));
        if let Some(e) = self.limits_error {
            return out.child(head(tr("ما قدرناش نقرا القيود", "The limits could not be read"), say::refused(e), p)).child(row().child(button("apps-limits-again", tr("جرّب تاني", "Try again"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.reload_limits(cx)))));
        }
        if self.limits.is_empty() {
            return out.child(head(tr("مفيش أي قيود", "No active limits"), tr("كل برامجك شغالة بشكل طبيعي.", "All your apps work normally."), p)).children(self.note(p)).child(row().child(button("apps-see", tr("شوف البرامج", "See your apps"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.to_list(false, cx)))));
        }
        let mut list = v_flex().gap_2();
        for (i, (l, now)) in self.limits.iter().enumerate() {
            let when = |s: i64| rf_core::format::datetime(s * 1000);
            let mut what = match &l.kind {
                LimitKind::Off { .. } => fill(tr("متعطل من {t}", "Turned off since {t}"), &[("{t}", &when(l.since))]),
                LimitKind::Offline { until: Some(t), .. } => fill(tr("النت متقطع عنه لحد {t}", "Internet blocked until {t}"), &[("{t}", &when(*t))]),
                LimitKind::Offline { .. } => tr("النت متقطع عنه لحد ما ترجّعه", "Internet blocked until you undo it").into(),
            };
            match now {
                Now::Active => {}
                Now::Ended => what = tr("القيد ده مش شغال دلوقتي: البرنامج اتغير أو حد شاله.", "This limit no longer holds: the app changed, or something removed it.").into(),
                Now::Review { new } => what = format!("{what}. {}", fill(tr("البرنامج اتحدّث و{n} ملف مش داخل في القيد. رجّعه واعمله تاني.", "The app was updated and {n} of its programs are not covered. Undo it and set it again."), &[("{n}", &new.len().to_string())])),
            }
            let id = l.id.clone();
            list = list.child(card(p).child(Icon::new(if l.is_off() { L::Power } else { L::WifiOff }).size(px(18.)).text_color(p.accent)).child(words(own(l.app_name.clone()), what, p))
                .child(super::cleaning::parts::badge(match (now, l.is_off()) { (Now::Active, true) => tr("متعطل", "Off"), (Now::Active, _) => tr("من غير نت", "Offline"), _ => tr("محتاج مراجعة", "Check it") }, *now != Now::Active, p))
                .child(button(("apps-undo", i), if l.is_off() { tr("رجّعه", "Turn on") } else { tr("رجّع النت", "Unblock") }, Look::Plain, true, p).on_click(cx.listener(move |v, _, _, cx| v.undo(vec![id.clone()], cx)))));
        }
        let mut names: Vec<&str> = self.limits.iter().map(|(l, _)| if l.app_id.is_empty() { l.id.as_str() } else { l.app_id.as_str() }).collect();
        names.sort_unstable();
        names.dedup();
        let all: Vec<String> = self.limits.iter().map(|(l, _)| l.id.clone()).collect();
        out.child(head(fill(tr("{n} عليها قيود", "{n} with limits"), &[("{n}", &apps_count(names.len()))]), tr("كل اللي غيّرته في البرامج موجود هنا.", "Everything you changed about your apps is here."), p)).children(self.note(p)).child(list)
            .child(row().child(button("apps-undo-all", tr("الغي كل القيود", "Undo all limits"), Look::Plain, true, p).on_click(cx.listener(move |v, _, _, cx| v.undo(all.clone(), cx)))))
    }
}

fn thing_icon(l: &Link) -> L {
    match &l.item {
        Thing::Folder(_) => L::Folder,
        Thing::Key(_) => L::KeyRound,
        Thing::Shortcut(_) => L::Link,
        Thing::Startup(_) => L::Power,
        Thing::Service(_) => L::Settings,
        Thing::Task(_) => L::Clock,
        Thing::Rule(_) => L::Shield,
    }
}

fn cell(text: impl Into<Para>) -> Div {
    div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(para(text))
}

fn tip(d: Stateful<Div>, text: impl Into<SharedString>) -> Stateful<Div> {
    let text = text.into();
    d.tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(w, cx))
}

impl Render for AppsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        // (while something is being changed the buttons would wait behind it)
        let bar = if matches!(self.step, Step::Busy(_)) { None } else { self.trial_bar(&p, cx) };
        let under = |bar: Option<Div>, body: AnyElement| v_flex().size_full().text_color(p.text).children(bar.map(|b| b.flex_shrink_0())).child(div().w_full().flex_1().min_h_0().child(body)).into_any_element();
        if self.step == Step::List {
            let body = div().size_full().child(self.list_page(&p, cx)).into_any_element();
            return under(bar, body);
        }
        let app = self.app.clone();
        let inner = match (self.step.clone(), &app) {
            (Step::Limits, _) => self.limits_page(&p, cx),
            (Step::Busy(what), _) => v_flex().child(head(what, tr("ثواني...", "One moment..."), &p)),
            (Step::Details, Some(r)) => self.details_page(r, &p, cx),
            (Step::Controls, Some(r)) => self.controls_page(r, &p, cx),
            (Step::BlockFor, Some(r)) => self.block_page(r, &p, cx),
            (Step::Proxy, Some(r)) => self.proxy_page(r, &p, cx),
            (Step::Plan, Some(r)) => self.plan_page(r, &p, cx),
            (Step::Uninstalling, Some(r)) => self.uninstalling_page(r, &p, cx),
            (Step::NotRemoved(how), _) => self.not_removed_page(how, &p, cx),
            (Step::Review, Some(r)) => self.review_page(r, &p, cx),
            (Step::Done, Some(r)) => self.done_page(r, &p, cx),
            _ => v_flex(),
        };
        under(bar, page("apps-page", &p, inner).into_any_element())
    }
}
