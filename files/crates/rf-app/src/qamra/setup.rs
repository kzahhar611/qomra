//! The welcome and setup (SC-01 to SC-08), in a window of its own, once on the first start and again from Settings. Every step can be
//! skipped, and going through without choosing anything changes nothing. The icons and the company theme are the look page's own
//! ([`super::look`]), linking an account is the assistant's ([`super::assistant`]).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use qamra_assistant::provider::{Provider, Way};
use rf_core::qamra::setup::{Flow, Looked, Mark, Part, Parts, Said, Step, Verdict, opens};
use rf_core::qamra::{Page, setup, tr};
use rf_core::steps;

use super::cleaning::parts::{Look, check, title};
use super::setup_parts::{State, act, row as line_row, said, toggle, tones};
use super::{assistant, look, window as tool_window};
use crate::i18n::Lang;
use crate::settings::{self, Settings, ThemePref};
use crate::theme::Palette;
use crate::qamra::text::{Para, para};

/// There once the setup has been shown.
fn seen_file() -> Option<PathBuf> {
    settings::app_dir().map(|d| d.join("qamra-setup-seen"))
}

/// Whether the setup will open by itself and never did before. (Reads a file: for the start of the program.)
pub(super) fn first_time() -> bool {
    let seen = seen_file().is_none_or(|f| f.exists());
    !seen && opens(std::env::var("QAMRA_SETUP").ok().as_deref(), seen, std::env::var_os("GITHUB_ACTIONS").is_some())
}

/// Called with every files window that opens: shows the setup when this is the first start.
pub(crate) fn offer(cx: &mut App) {
    static ASKED: AtomicBool = AtomicBool::new(false);
    if ASKED.swap(true, Ordering::Relaxed) || crate::background::one_shot() {
        return;
    }
    let asked = std::env::var("QAMRA_SETUP").ok();
    let build_machine = std::env::var_os("GITHUB_ACTIONS").is_some();
    cx.spawn(async move |cx| {
        // (without a place to remember it in, it would come back with every start)
        let seen = cx.background_executor().spawn(async { seen_file().is_none_or(|f| f.exists()) }).await;
        if opens(asked.as_deref(), seen, build_machine) {
            cx.update(open);
        }
    })
    .detach();
}

/// Opens the setup, or brings it to the front: also from Settings.
pub fn open(cx: &mut App) {
    std::thread::spawn(|| {
        let Some(f) = seen_file() else { return };
        if let Err(e) = f.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&f, "")) {
            log::warn!("setup: could not remember that it was shown: {e}");
        }
    });
    crate::themes::prepare_heading_font(cx);
    tool_window::open_as(
        tool_window::Kind::Setup,
        size(px(1200.), px(800.)),
        |_, cx| {
            cx.new(|cx| SetupView {
                flow: Flow::default(),
                scroll: ScrollHandle::new(),
                look: None,
                assistant: None,
                wanted: None,
                looked: Looked::default(),
                asked: 0,
                defaults: Defaults::default(),
                asking: None,
                ask_focus: cx.focus_handle(),
            })
            .into()
        },
        cx,
    );
}

struct SetupView {
    flow: Flow,
    scroll: ScrollHandle,
    /// Made with its step: their texts are in the language chosen before.
    look: Option<(Entity<look::LookView>, Subscription)>,
    assistant: Option<(Entity<assistant::AssistantView>, Subscription)>,
    /// The provider picked in SC-03; not linked yet.
    wanted: Option<Provider>,
    looked: Looked,
    /// Counts the looks at the PC: an answer to an older one is dropped.
    asked: u64,
    defaults: Defaults,
    /// The question before the task manager's service is installed, over the "Defaults" step.
    asking: Option<Asking>,
    ask_focus: FocusHandle,
}

/// Which of the question's two buttons Enter presses, and whether the keyboard moved there (then it has a ring).
#[derive(Clone, Copy, Default)]
struct Asking {
    without: bool,
    ring: bool,
}

/// The "Defaults" step (SC-08). Nothing changes before "Continue".
#[derive(Default)]
struct Defaults {
    /// What the switches stand at; `None` until it is known what is on.
    wanted: Option<Parts>,
    now: Parts,
    /// What "Continue" set out to do, with what became of each; empty while choosing.
    doing: Vec<(Part, bool, Fate)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fate {
    Waiting,
    Done,
    Declined,
    Failed,
}

impl Defaults {
    fn busy(&self) -> bool {
        self.doing.iter().any(|(_, _, f)| *f == Fate::Waiting)
    }
}

/// There once "Continue" was pressed on the "Defaults" step.
fn defaults_file() -> Option<PathBuf> {
    settings::app_dir().map(|d| d.join("qamra-setup-defaults"))
}

/// Starts Qomra with Windows, or no longer: whether it does now. Not for the interface thread.
fn start_with_windows(on: bool) -> bool {
    match std::env::current_exe().map(|e| rf_win::package::launch_path(&e)) {
        Ok(exe) => {
            if let Err(e) = rf_win::dialogs::set_start_with_windows(&exe, on) {
                log::warn!("setup, start with Windows: {e}");
            }
        }
        Err(e) => log::warn!("setup, start with Windows: {e}"),
    }
    rf_win::dialogs::starts_with_windows()
}

/// What each part is called.
fn part_name(part: Part) -> &'static str {
    match part {
        Part::Files => tr("افتح الفولدرات في قمرة بدل Windows", "Open folders in Qomra instead of File Explorer"),
        Part::Tasks => tr("افتح مدير مهام قمرة بدل بتاع Windows", "Open Qomra's task manager instead of Windows'"),
        Part::Sensors => tr("اقرا حرارة المعالج واستهلاكه", "Read processor temperature and power"),
        Part::Admin => tr("شغّل مدير المهام دايمًا بصلاحيات المسؤول", "Always run the task manager as administrator"),
        Part::Autostart => tr("ابدأ قمرة مع Windows", "Start Qomra with Windows"),
    }
}

/// The line under it while choosing.
fn part_about(part: Part) -> &'static str {
    match part {
        Part::Files => tr(
            "مع Win+E، طول ما قمرة شغالة. «هذا الكمبيوتر» وسلة المهملات يفضلوا في Windows",
            "Includes Win+E, while Qomra is running. This PC and the Recycle Bin stay in Windows",
        ),
        Part::Tasks => tr(
            "مع Ctrl+Shift+Esc، طول ما قمرة شغالة. مش محتاج موافقة المسؤول",
            "With Ctrl+Shift+Esc, while Qomra is running. Needs no administrator approval",
        ),
        Part::Sensors => tr(
            "محتاج خدمة قمرة وبرنامج التشغيل PawnIO. بعض برامج الحماية ممكن توقف قمرة لو شغّلته",
            "Needs Qomra's service and the PawnIO driver. Some antivirus programs may stop Qomra if you turn this on",
        ),
        Part::Admin => tr("عشان يوصل للبرامج اللي Windows بيحميها", "So it can manage programs Windows protects"),
        Part::Autostart => super::autostart_about(),
    }
}

/// What is about to be installed, what an antivirus may do then, and the way back.
fn service_text() -> &'static str {
    tr(
        "هيتثبّت على جهازك:\n· خدمة قمرة: شغالة في الخلفية وبتبدأ مع Windows، وبتخلّي البرامج اللي على حسابك تتحكم في عمليات وخدمات Windows من غير ما تطلب موافقة كل مرة.\n· برنامج التشغيل PawnIO: بيقرا حساسات المعالج.\n\nبعض برامج الحماية ممكن توقف قمرة وقت التثبيت. لو ده حصل، سيب الاختيار ده مقفول.\n\nعشان تشيلهم بعدين: الخدمة من الأذونات في إعدادات مدير المهام، وبرنامج PawnIO من التطبيقات في إعدادات Windows.",
        "This will be installed on your PC:\n· Qomra's service: runs in the background, starts with Windows, and lets programs on your account control Windows processes and services without asking each time.\n· The PawnIO driver: reads the processor's sensors.\n\nSome antivirus programs may stop Qomra during the install. If that happens, leave this option off.\n\nTo remove them later: the service from Permissions in the task manager's settings, and PawnIO from Apps in Windows Settings.",
    )
}

fn shade(down: f32, blur: f32, spread: f32, color: Hsla) -> BoxShadow {
    BoxShadow { color, offset: point(px(0.), px(down)), blur_radius: px(blur), spread_radius: px(spread), inset: false }
}

/// The line under it once "Continue" was pressed.
fn part_fate(part: Part, on: bool, fate: Fate) -> &'static str {
    match (fate, part) {
        (Fate::Waiting, _) if !part.asks() => tr("بنجهّزه", "Setting it up"),
        (Fate::Waiting, _) => tr("مستنيين موافقتك في نافذة Windows", "Waiting for your approval in the Windows prompt"),
        (Fate::Done, _) if !on => tr("رجع زي ما كان", "Back to how it was"),
        (Fate::Done, Part::Files) => tr("بقت بتفتح في قمرة", "They now open in Qomra"),
        (Fate::Done, Part::Tasks) => tr("بقى مدير مهام قمرة هو اللي بيفتح", "Qomra's task manager now opens"),
        (Fate::Done, Part::Sensors) => tr("بقت بتظهر في مدير المهام", "Now shown in the task manager"),
        (Fate::Done, Part::Admin) => tr("من المرة الجاية اللي يفتح فيها", "From the next time it opens"),
        (Fate::Done, Part::Autostart) => tr("من المرة الجاية اللي تدخل فيها على Windows", "From your next sign-in"),
        (Fate::Declined, Part::Admin) if on => tr("الموافقة اترفضت، فمدير المهام هيفضل شغال بصلاحياتك العادية", "Approval was declined, so the task manager keeps running with your normal rights"),
        (Fate::Declined, _) => tr("الموافقة اترفضت، ففضل زي ما كان", "Approval was declined, so it stayed as it was"),
        (Fate::Failed, _) => tr("Windows ما كمّلهاش، ففضل زي ما كان", "Windows could not finish it, so it stayed as it was"),
    }
}

fn step_name(s: Step) -> &'static str {
    match s {
        Step::Language => tr("اللغة", "Language"),
        Step::Look => tr("الشكل", "Look"),
        Step::Check => tr("فحص الجهاز", "PC check"),
        Step::Assistant => tr("المساعد", "Assistant"),
        Step::Connect => tr("الربط", "Connect"),
        Step::Defaults => tr("الافتراضي", "Defaults"),
        Step::Ready => tr("جاهز", "Ready"),
    }
}

/// A page of Windows' own settings.
fn windows_settings(page: &'static str) {
    std::thread::spawn(move || {
        if let Err(e) = rf_win::shell::open(std::path::Path::new(page)) {
            log::warn!("setup: {page} did not open: {e}");
        }
    });
}

/// Windows' build and the free bytes of the disk that holds Qomra's data.
#[cfg(windows)]
fn of_windows() -> (u32, Option<u64>) {
    let disk = settings::app_dir().and_then(|d| d.ancestors().last().map(PathBuf::from));
    let free = disk.and_then(|d| rf_win::volume::volume_info(&d).ok()).filter(|v| v.total > 0).map(|v| v.free);
    (rf_win::osver::build(), free)
}
#[cfg(not(windows))]
fn of_windows() -> (u32, Option<u64>) {
    (0, None)
}

/// Whether the PC is on the internet, as Windows knows it. Nothing is sent.
#[cfg(windows)]
fn online() -> Option<bool> {
    use rf_win::sysstatus::network::{Reach, read_once};
    let n = read_once();
    n.available.then_some(n.reach == Reach::Internet)
}
#[cfg(not(windows))]
fn online() -> Option<bool> {
    None
}

/// Closes the window once what follows it is open: the program ends with its last window.
fn close(window: &mut Window, cx: &mut App, first: impl FnOnce(&mut App) + 'static) {
    let me = window.window_handle();
    cx.defer(move |cx| {
        first(cx);
        let _ = me.update(cx, |_, window, _| window.remove_window());
    });
}

#[cfg(windows)]
fn dock_can_run() -> bool {
    rf_win::taskbar_hide::guard_next_to_exe().is_file()
}
#[cfg(not(windows))]
fn dock_can_run() -> bool {
    false
}

impl SetupView {
    fn linked(&self, cx: &App) -> Option<(Provider, Way)> {
        self.assistant.as_ref().and_then(|(a, _)| a.read(cx).linked_to())
    }

    /// Gets ready what the step shows.
    fn arrive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll.set_offset(point(px(0.), px(0.)));
        match self.flow.now() {
            Step::Look if self.look.is_none() => {
                let v = look::setup_view(window, cx);
                let sub = cx.observe(&v, |_, _, cx| cx.notify());
                self.look = Some((v, sub));
            }
            Step::Check if self.asked == 0 => self.look_at_pc(cx),
            // (Ready says whether one is linked, also after "Skip setup")
            Step::Assistant | Step::Connect | Step::Ready if self.assistant.is_none() => {
                let v = assistant::setup_view(window, cx);
                let sub = cx.subscribe(&v, |v: &mut SetupView, a, _: &assistant::LinkSettled, cx| {
                    if a.read(cx).linked_to().is_some() {
                        v.wanted = None;
                    } else if v.flow.now() == Step::Connect {
                        v.flow.back();
                    }
                    cx.notify();
                });
                self.assistant = Some((v, sub));
            }
            Step::Defaults => self.look_at_defaults(cx),
            _ => {}
        }
        cx.notify();
    }

    /// Learns what is on already. The switches wait for it: one that stands wrong would change what nobody asked to change.
    fn look_at_defaults(&mut self, cx: &mut Context<Self>) {
        self.defaults = Defaults::default();
        let (files, tasks) = { let s = cx.global::<Settings>(); (s.catch_explorer_windows, s.qomra_task_key) };
        cx.spawn(async move |this, cx| {
            let (first_time, now) = cx
                .background_executor()
                .spawn(async move {
                    let mut now = crate::qamra_tasks::set_up(&[]).map_or(Parts::default(), |(on, _)| on);
                    now[Part::Files as usize] = files;
                    now[Part::Tasks as usize] = tasks;
                    now[Part::Autostart as usize] = rf_win::dialogs::starts_with_windows();
                    (defaults_file().is_none_or(|f| !f.exists()), now)
                })
                .await;
            let _ = this.update(cx, |v: &mut SetupView, cx| {
                v.defaults.now = now;
                v.defaults.wanted = Some(setup::offered(first_time && !steps::DIAGNOSTIC, now));
                cx.notify();
            });
        })
        .detach();
    }

    /// "Continue" on the choices: what installs the task manager's service is asked about first, also where Windows itself would not ask
    /// (Qomra runs as administrator).
    fn go_on_with_defaults(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wanted) = self.defaults.wanted else { return };
        let todo = setup::changes(wanted, self.defaults.now);
        if todo.contains(&(Part::Sensors, true)) {
            self.asking = Some(Asking::default());
            window.focus(&self.ask_focus, cx);
            cx.notify();
        } else if todo.is_empty() {
            self.next(window, cx);
        } else {
            self.set_defaults(false, window, cx);
        }
    }

    /// The answer to that question. Without the service the other choices are still carried out.
    fn answer_service(&mut self, install: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking.take().is_none() {
            return;
        }
        if install {
            return self.set_defaults(false, window, cx);
        }
        if let Some(w) = &mut self.defaults.wanted {
            w[Part::Sensors as usize] = false;
        }
        self.go_on_with_defaults(window, cx);
    }

    /// "Continue" and "Try again" on the "Defaults" step.
    fn set_defaults(&mut self, again: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wanted) = self.defaults.wanted else { return };
        if self.defaults.busy() {
            return;
        }
        let todo = setup::changes(wanted, self.defaults.now);
        if again {
            for d in self.defaults.doing.iter_mut().filter(|d| d.2 != Fate::Done) {
                d.2 = Fate::Waiting;
            }
        } else {
            self.defaults.doing = todo.iter().map(|(p, on)| (*p, *on, Fate::Waiting)).collect();
        }
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .spawn(async {
                    if let Some(f) = defaults_file() {
                        if let Err(e) = std::fs::write(&f, "") {
                            log::warn!("setup: could not remember the choice of defaults: {e}");
                        }
                    }
                })
                .await;
            for (part, on) in todo.iter().copied().filter(|(p, _)| !p.asks()) {
                log::info!(target: steps::TARGET, "setup: {part:?} is about to be turned {}", if on { "on" } else { "off" });
                let is = match part {
                    Part::Autostart => cx.background_executor().spawn(async move { start_with_windows(on) }).await,
                    _ => on,
                };
                let _ = this.update(cx, |v: &mut SetupView, cx| {
                    settings::update(cx, |s| {
                        match part {
                            Part::Files => s.catch_explorer_windows = on,
                            Part::Tasks => s.qomra_task_key = on,
                            _ => {}
                        }
                        // (all three work only while Qomra runs, also with its window closed)
                        s.run_in_background |= on;
                    });
                    v.settle(part, is, Fate::Failed);
                    cx.notify();
                });
                log::info!(target: steps::TARGET, "setup: {part:?} was dealt with");
                if steps::DIAGNOSTIC {
                    cx.background_executor().timer(steps::APART).await;
                }
            }
            let words = setup::arguments(&todo);
            if !words.is_empty() {
                let answer = cx.background_executor().spawn(async move { crate::qamra_tasks::set_up(&words) }).await;
                let _ = this.update(cx, |v, cx| {
                    for (part, _) in todo.iter().filter(|(p, _)| p.asks()) {
                        let was = v.defaults.now[*part as usize];
                        let (is, not) = match answer {
                            Some((on, declined)) => (on[*part as usize], if declined { Fate::Declined } else { Fate::Failed }),
                            None => (was, Fate::Failed),
                        };
                        v.settle(*part, is, not);
                    }
                    cx.notify();
                });
            }
            let _ = this.update_in(cx, |v, window, cx| {
                if v.flow.now() == Step::Defaults && v.defaults.doing.iter().all(|d| d.2 == Fate::Done) {
                    v.next(window, cx);
                }
            });
        })
        .detach();
    }

    /// `is`: whether the part is on now. `not`: what to say when that is not what was asked for.
    fn settle(&mut self, part: Part, is: bool, not: Fate) {
        self.defaults.now[part as usize] = is;
        if let Some(d) = self.defaults.doing.iter_mut().find(|d| d.0 == part) {
            d.2 = if d.1 == is { Fate::Done } else { not };
        }
    }

    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let assistant = self.linked(cx).is_some() || self.wanted.is_some();
        self.flow.next(assistant);
        self.arrive(window, cx);
    }

    fn leave_to(&mut self, step: Option<Step>, window: &mut Window, cx: &mut Context<Self>) {
        // the step first: giving up the link tells this view, which would go back by itself
        match step {
            Some(s) => self.flow.go(s),
            None => {
                self.flow.back();
                // (nothing was linked there: the choice is the step to go back to)
                if self.flow.now() == Step::Connect && self.linked(cx).is_none() {
                    self.flow.back();
                }
            }
        }
        if let Some((a, _)) = &self.assistant {
            a.update(cx, |a, cx| a.give_up_linking(cx));
        }
        self.arrive(window, cx);
    }

    fn set_language(&mut self, lang: Lang, cx: &mut Context<Self>) {
        settings::update(cx, |s| s.language = lang);
        self.look = None;
        self.assistant = None;
        cx.notify();
    }

    fn look_at_pc(&mut self, cx: &mut Context<Self>) {
        self.asked += 1;
        let asked = self.asked;
        self.looked = Looked::default();
        cx.spawn(async move |this, cx| {
            let ((build, free), there) = cx.background_executor().spawn(async { (of_windows(), crate::qamra_tasks::program().is_some()) }).await;
            let go_on = this.update(cx, |v: &mut SetupView, cx| {
                if v.asked == asked {
                    v.looked.windows = setup::windows(build);
                    v.looked.room = setup::room(free);
                    v.looked.parts = setup::parts(there);
                    cx.notify();
                }
            });
            if go_on.is_err() {
                return;
            }
            let reached = cx.background_executor().spawn(async { online() }).await;
            let _ = this.update(cx, |v, cx| {
                if v.asked == asked {
                    v.looked.internet = setup::internet(reached);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn connect(&mut self, way: Way, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(who), Some((a, _))) = (self.wanted, &self.assistant) else { return };
        a.clone().update(cx, |a, cx| a.link_from_setup(who, way, cx));
        self.next(window, cx);
    }

    /// Ends the setup and opens a tool.
    fn first_task(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        match page {
            Page::Assistant => assistant::open_check(cx),
            page => tool_window::open(page, WeakEntity::new_invalid(), cx),
        }
        close(window, cx, |_| {});
    }

    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        close(window, cx, |cx| {
            if !crate::workspace::any_main_window(cx) {
                crate::open_main_window_made(None, None, None, cx);
            }
        });
    }

    // -------------------------------------------------------------------------------------------- drawing

    fn line(&self, wide: Pixels, p: &Palette, cx: &App) -> Div {
        let t = tones(p);
        let linked = self.linked(cx).is_some();
        // (one line where there is room for it: a step that was skipped has longer words, and the lines between give way)
        let mut row = h_flex().w_full().when(wide < px(1008.), |d| d.flex_wrap()).items_center().gap_3();
        for (i, s) in Step::ALL.into_iter().enumerate() {
            let mark = self.flow.mark(s, linked);
            let filled = matches!(mark, Mark::Done | Mark::Now);
            let dot = div()
                .size(px(28.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_1()
                .border_color(if filled { p.accent } else { t.rail })
                .text_size(px(14.))
                .line_height(px(20.))
                .font_weight(FontWeight::MEDIUM)
                .map(|d| if filled { d.bg(p.accent).text_color(p.accent_text) } else { d.bg(p.card_bg).text_color(t.ink) })
                .map(|d| match mark {
                    Mark::Done => d.child(Icon::new(L::Check).size(px(16.)).text_color(p.accent_text)),
                    Mark::Skipped => d.child(Icon::new(L::Minus).size(px(16.)).text_color(t.ink)),
                    _ => d.child((i + 1).to_string()),
                });
            let name = step_name(s);
            let label = if mark == Mark::Skipped { format!("{name}: {}", tr("اتخطى", "skipped")) } else { name.to_string() };
            if i > 0 {
                row = row.child(div().w(px(24.)).min_w(px(8.)).h(px(2.)).bg(if s <= self.flow.now() { p.accent } else { t.rail }));
            }
            row = row.child(
                h_flex().flex_shrink_0().gap_2().items_center().child(dot).child(
                    div()
                        .text_size(px(14.))
                        .line_height(px(20.))
                        .when(mark == Mark::Now, |d| d.font_weight(FontWeight::MEDIUM))
                        .text_color(if mark == Mark::Now { p.text } else { t.ink })
                        .child(para(label)),
                ),
            );
        }
        row
    }

    fn heading(a: impl Into<Para>, b: impl Into<Para>, p: &Palette) -> Div {
        v_flex()
            .gap_2()
            .child(div().text_size(px(30.)).line_height(px(40.)).font_weight(FontWeight::SEMIBOLD).when_some(crate::themes::heading_font(), |d, f| d.font_family(f)).text_color(p.text).child(para(a)))
            .child(div().text_size(px(16.)).line_height(px(24.)).text_color(tones(p).ink).child(para(b)))
    }

    /// A card of which one is chosen.
    #[allow(clippy::too_many_arguments)]
    fn choice(&self, id: &'static str, wide: f32, name: &'static str, about: &'static str, on: bool, p: &Palette, cx: &mut Context<Self>, run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> AnyElement {
        h_flex()
            .id(id)
            .w(px(wide))
            .max_w_full()
            .min_h(px(80.))
            .gap_4()
            .p_4()
            .items_center()
            .rounded(px(12.))
            .bg(if on { p.selection } else { p.card_bg })
            // (the same room either way: choosing moves nothing)
            .border_2()
            .border_color(if on { p.accent } else { tones(p).line })
            .cursor_pointer()
            .tab_index(0)
            .hover(|s| s.border_color(p.accent))
            .on_click(cx.listener(move |v, _, w, cx| run(v, w, cx)))
            .child(said(name, about, p))
            .child(
                div()
                    .size(px(20.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_2()
                    .bg(p.card_bg)
                    .border_color(if on { p.accent } else { p.text_tertiary })
                    .when(on, |d| d.child(div().size(px(10.)).rounded_full().bg(p.accent))),
            )
            .into_any_element()
    }

    fn language(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let now = cx.global::<Settings>().language.resolve();
        let arabic = Lang::from_code("ar");
        v_flex()
            .gap(px(28.))
            .child(Self::heading(
                tr("أهلًا بيك في قمرة", "Welcome to Qomra"),
                tr("ملفاتك وجهازك ولقطاتك من مكان واحد. اختار لغتك ونبدأ.", "Your files, your PC and your screenshots in one place. Pick a language to start."),
                p,
            ))
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap_4()
                    .child(self.choice("su-ar", 472., "العربية", tr("من اليمين للشمال", "Right to left"), now == arabic, p, cx, move |v, _, cx| v.set_language(arabic, cx)))
                    .child(self.choice("su-en", 472., "English", tr("من الشمال لليمين", "Left to right"), now == Lang::En, p, cx, |v, _, cx| v.set_language(Lang::En, cx))),
            )
    }

    fn look_step(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let Some((look, _)) = &self.look else { return v_flex() };
        let (gallery, look) = (look.read(cx).at_gallery(), look.clone());
        let now = cx.global::<Settings>().theme;
        let mut modes = h_flex().w_full().flex_wrap().gap_4();
        for (id, mode, name, about) in [
            ("su-system", ThemePref::System, tr("حسب Windows", "Match Windows"), tr("يتغير مع جهازك", "Changes with your PC")),
            ("su-light", ThemePref::Light, tr("فاتح", "Light"), tr("خلفية فاتحة", "Light background")),
            ("su-dark", ThemePref::Dark, tr("غامق", "Dark"), tr("خلفية غامقة", "Dark background")),
        ] {
            modes = modes.child(self.choice(id, 304., name, about, now == mode, p, cx, move |_, _, cx| {
                settings::update(cx, |s| s.theme = mode);
                cx.notify();
            }));
        }
        v_flex()
            .gap(px(28.))
            // (a preview and the company theme have their own headings)
            .when(gallery, |d| {
                d.child(Self::heading(
                    tr("تحب شكل قمرة يبقى إزاي؟", "How should Qomra look?"),
                    tr("مفيش حاجة هتتغير غير لو اخترت. وتقدر ترجع في أي وقت.", "Nothing changes unless you choose. You can go back any time."),
                    p,
                ))
                .child(v_flex().gap_4().child(title(tr("الألوان", "Mode"), p)).child(modes))
            })
            .child(look)
            // (the Dock needs the small program that brings Windows' taskbar back if the Dock ever stops: without it, no such choice)
            .when(gallery && dock_can_run(), |d| d.child(self.dock_choice(p, cx)))
    }

    /// The Dock, off unless it is chosen: it takes the place of Windows' own taskbar, so the card says so before the choice.
    fn dock_choice(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let on = cx.global::<Settings>().dock_enabled;
        let mut rows = h_flex().w_full().flex_wrap().gap_4();
        for (id, dock, name, about) in [
            ("su-taskbar", false, tr("شريط مهام Windows", "Windows taskbar"), tr("كل حاجة زي ما هي", "Everything stays as it is")),
            (
                "su-dock",
                true,
                tr("Dock قمرة", "Qomra Dock"),
                tr("بيظهر مكان شريط المهام، ومعاه مركز التحكم والإشعارات", "Shows in place of the taskbar, with a control center and notifications"),
            ),
        ] {
            rows = rows.child(self.choice(id, 464., name, about, on == dock, p, cx, move |_, _, cx| {
                settings::update(cx, |s| s.dock_enabled = dock);
                cx.notify();
            }));
        }
        v_flex()
            .gap_4()
            .child(title(tr("شريط المهام", "Taskbar"), p))
            .child(rows)
            .child(div().text_sm().text_color(p.text_secondary).child(para(tr(
                "الـ Dock بياخد كمان زر Windows وAlt+Tab. تقدر تقفله في أي وقت من إعدادات الـ Dock.",
                "The Dock also takes over the Windows key and Alt+Tab. You can turn it off any time in Dock settings.",
            ))))
    }

    fn check_step(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let l = self.looked;
        let verdict = l.verdict();
        let (a, b) = match verdict {
            Verdict::Checking => (tr("جهازك جاهز؟", "Is your PC ready?"), tr("بنشوف 4 حاجات، ومفيش حاجة بتتغير في جهازك.", "We check four things. Nothing on your PC changes.")),
            Verdict::Good => (tr("جهازك جاهز", "Your PC is ready"), tr("كل حاجة تمام.", "Everything looks good.")),
            Verdict::Offline => (
                tr("تقدر تكمّل من غير نت", "You can go on offline"),
                tr("المساعد بس هو اللي محتاج نت، وتقدر تربطه بعدين.", "Only the assistant needs the internet. You can connect it later."),
            ),
            Verdict::TooOld => (
                tr("\u{200f}Windows محتاج تحديث", "Windows needs an update"),
                tr("قمرة بتشتغل على Windows 10 إصدار 22H2 أو أحدث.", "Qomra works on Windows 10 version 22H2 or newer."),
            ),
            Verdict::Partial => (tr("تقدر تكمّل", "You can go on"), tr("فيه حاجة محتاجة تبص عليها، وتقدر ترجع لها بعدين.", "Something below needs a look. You can come back to it later.")),
        };
        let unknown = tr("Windows ما ردش علينا في دي", "Windows gave no answer to this");
        let row = |name: &'static str, found: Said, [checking, good, attention]: [&'static str; 3], fix: Option<AnyElement>| {
            let (text, state, word) = match found {
                Said::Checking => (checking, State::Wait, tr("بنفحص", "Checking")),
                Said::Good => (good, State::Good, tr("تمام", "Good")),
                Said::Attention => (attention, State::Warn, tr("محتاج انتباه", "Needs attention")),
                Said::Unknown => (unknown, State::Unknown, tr("مش متاح", "Not available")),
            };
            line_row(72., 16., p)
                .child(state.icon(p))
                .child(said(name, text, p))
                .child(state.badge(word, p))
                .children(fix.filter(|_| found == Said::Attention))
        };
        let fix = |id: &'static str, label: &'static str, page: &'static str| Some(act(id, label, Look::Plain, true, p).on_click(move |_, _, _| windows_settings(page)).into_any_element());
        let free_up = act("su-clean", tr("فضّي مساحة", "Free up space"), Look::Plain, true, p)
            .on_click(cx.listener(|_, _, _, cx| tool_window::open(Page::Cleaning, WeakEntity::new_invalid(), cx)))
            .into_any_element();
        v_flex().gap(px(28.)).child(Self::heading(a, b, p)).child(
            v_flex()
                .w_full()
                .gap_3()
                .child(row(
                    tr("إصدار Windows", "Windows version"),
                    l.windows,
                    [tr("بنشوف الإصدار", "Reading the version"), tr("الإصدار مناسب لقمرة", "This version works with Qomra"), tr("الإصدار أقدم من المطلوب", "This version is too old")],
                    fix("su-updates", tr("افتح التحديثات", "Open updates"), "ms-settings:windowsupdate"),
                ))
                .child(row(
                    tr("المساحة الفاضية", "Free space"),
                    l.room,
                    [
                        tr("بنشوف المساحة", "Reading the free space"),
                        tr("فيه مساحة كفاية", "There is enough room"),
                        tr("فاضي أقل من 1 جيجا. قمرة هتشتغل، والمساعد محتاج أكتر", "Less than 1 GB is free. Qomra works; the assistant needs more"),
                    ],
                    Some(free_up),
                ))
                .child(row(
                    tr("الإنترنت", "Internet"),
                    l.internet,
                    [tr("بنتأكد من الاتصال", "Checking the connection"), tr("متصل", "Connected"), tr("مفيش اتصال دلوقتي", "No connection right now")],
                    fix("su-net", tr("إعدادات الشبكة", "Network settings"), "ms-settings:network-status"),
                ))
                .child(row(
                    tr("المكونات", "Components"),
                    l.parts,
                    [
                        tr("بنشوف الموجود عندك", "Looking at what you have"),
                        tr("كل المطلوب موجود", "Everything needed is installed"),
                        tr("مدير المهام مش موجود. هيفتح بداله بتاع Windows. ثبّت قمرة تاني عشان يرجع", "The task manager is missing. Windows' own opens instead. Install Qomra again to bring it back"),
                    ],
                    None,
                )),
        )
    }

    /// The provider that stands chosen: what was picked here, or the one that is linked.
    fn chosen(&self, cx: &App) -> Option<Provider> {
        self.wanted.or_else(|| self.linked(cx).map(|l| l.0))
    }

    fn assistant_step(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let chosen = self.chosen(cx);
        let linked = self.linked(cx).map(|l| l.0);
        let mut cards = h_flex().w_full().flex_wrap().gap_4();
        for (id, who, name, about) in [
            ("su-chatgpt", Provider::ChatGpt, "ChatGPT", tr("بباقة ChatGPT بتاعتك", "With your ChatGPT plan")),
            ("su-claude", Provider::Claude, "Claude", tr("محتاج باقة Pro أو أعلى", "Needs a Pro plan or higher")),
            ("su-gemini", Provider::Gemini, "Gemini", tr("بحساب Google، من سن 18 سنة", "Google account, 18 or older")),
        ] {
            cards = cards.child(self.choice(id, 472., name, about, chosen == Some(who), p, cx, move |v, _, cx| {
                // (the one that is linked already has nothing left to do)
                v.wanted = (v.linked(cx).map(|l| l.0) != Some(who)).then_some(who);
                cx.notify();
            }));
        }
        // with one linked, "none" would have to unlink it: that is asked for in the next step
        if linked.is_none() {
            cards = cards.child(self.choice("su-none", 472., tr("من غير مساعد دلوقتي", "No assistant for now"), tr("كل أدوات قمرة هتشتغل عادي", "Every Qomra tool still works"), chosen.is_none(), p, cx, |v, _, cx| {
                v.wanted = None;
                cx.notify();
            }));
        }
        let adult = self.assistant.as_ref().is_some_and(|(a, _)| a.read(cx).adult());
        v_flex()
            .gap(px(28.))
            .child(Self::heading(
                tr("تحب مساعد ذكي جوه قمرة؟", "Want an AI assistant inside Qomra?"),
                tr("اختياري. وأي تغيير في جهازك بيستنى موافقتك.", "Optional. Every change on your PC waits for your approval."),
                p,
            ))
            .child(cards)
            .when(self.wanted == Some(Provider::Gemini), |d| {
                d.child(
                    h_flex()
                        .id("su-adult")
                        .gap_2()
                        .items_center()
                        .min_h(px(44.))
                        .cursor_pointer()
                        .tab_index(0)
                        .child(check(adult, p))
                        .child(div().text_sm().child(para(tr("عندي 18 سنة أو أكتر", "I am 18 or older"))))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            if let Some((a, _)) = &v.assistant {
                                a.clone().update(cx, |a, cx| a.set_adult(!adult, cx));
                            }
                            cx.notify();
                        })),
                )
            })
            .children(self.wanted.map(|who| {
                div().text_size(px(16.)).line_height(px(24.)).text_color(tones(p).ink).child(para(
                    tr(
                        "هننزّل {x} من المصدر الرسمي، بمثبّت {y} نفسه في نافذة قدامك. لو موجود عندك، مش هننزّل حاجة.",
                        "We download {x} from the official source, with {y}'s own installer in a window you can see. If you have it, nothing is downloaded.",
                    )
                    .replace("{x}", who.client())
                    .replace("{y}", who.company()),
                ))
            }))
    }

    fn connect_step(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let Some((a, _)) = &self.assistant else { return v_flex() };
        if a.read(cx).linking() {
            // (its page has room around it: this window has its own)
            return v_flex().mx(px(-24.)).child(a.clone());
        }
        let Some((who, way)) = a.read(cx).linked_to() else { return v_flex() };
        let a = a.clone();
        let about = match way {
            Way::Account => tr("بيستخدم باقة {x} بتاعتك", "Using your {x} plan").replace("{x}", who.name()),
            Way::Key => tr("مربوط بـ API key، والتكلفة على حسابك عند {x}", "Connected with an API key, billed to your {x} account").replace("{x}", who.company()),
        };
        v_flex()
            .gap(px(28.))
            .child(Self::heading(tr("المساعد اتربط", "Your assistant is connected"), tr("بيقترح بس، وإنت اللي بتوافق.", "It only suggests. You approve."), p))
            .child(
                line_row(72., 16., p).child(State::Good.icon(p)).child(said(who.name(), about, p)).child(State::Good.badge(tr("تمام", "Good"), p)),
            )
            .child(
                h_flex().child(
                    act("su-unlink", tr("افصل الحساب", "Disconnect"), Look::Plain, true, p).on_click(move |_, window, cx| a.update(cx, |a, cx| a.ask_unlink(true, window, cx))),
                ),
            )
    }

    fn defaults_step(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let d = &self.defaults;
        if !d.doing.is_empty() {
            let mut rows = v_flex().w_full().gap_3();
            for (part, on, fate) in d.doing.iter().copied() {
                let (state, word) = match fate {
                    Fate::Waiting if !part.asks() => (State::Wait, tr("شغالين", "Working")),
                    Fate::Waiting => (State::Wait, tr("مستنيك", "Waiting")),
                    Fate::Done => (State::Good, tr("تمام", "Good")),
                    Fate::Declined | Fate::Failed => (State::Warn, tr("ما اتعملش", "Not done")),
                };
                let not = matches!(fate, Fate::Declined | Fate::Failed);
                rows = rows.child(
                    line_row(72., 16., p)
                        .child(state.icon(p))
                        .child(said(part_name(part), part_fate(part, on, fate), p))
                        .child(state.badge(word, p))
                        .when(not, |r| {
                            r.child(
                                act(("su-retry", part as usize), tr("جرّب تاني", "Try again"), Look::Plain, !d.busy(), p)
                                    .on_click(cx.listener(|v, _, w, cx| v.set_defaults(true, w, cx))),
                            )
                        }),
                );
            }
            let asks = d.doing.iter().any(|(part, _, _)| part.asks());
            let (a, b) = if d.busy() && !asks {
                (tr("بنجهّز اختياراتك", "Setting up your choices"), "")
            } else if d.busy() {
                (tr("بنجهّز اختياراتك", "Setting up your choices"), tr("وافق في نافذة Windows لما تظهر.", "Approve in the Windows prompt when it appears."))
            } else {
                (
                    tr("تقدر تكمّل من غيرها", "You can go on without it"),
                    tr("اللي ما اتعملش فضل زي ما كان، وتلاقيه بعدين في الإعدادات.", "What was not done stays as it was. You can find it later in Settings."),
                )
            };
            return v_flex().gap(px(28.)).child(Self::heading(a, b, p)).child(rows);
        }
        let group = |name: &'static str| v_flex().w_full().gap_2().child(div().text_size(px(14.)).line_height(px(20.)).font_weight(FontWeight::MEDIUM).text_color(p.text).child(para(name)));
        let mut instead = group(tr("قمرة بدل Windows", "Qomra instead of Windows"));
        let mut tasks = group(tr("مدير المهام", "Task manager"));
        let on = d.wanted.unwrap_or_default();
        let known = d.wanted.is_some();
        for (part, id, switch_id) in [
            (Part::Files, "su-d-files", "su-ds-files"),
            (Part::Tasks, "su-d-tasks", "su-ds-tasks"),
            (Part::Autostart, "su-d-auto", "su-ds-auto"),
            (Part::Sensors, "su-d-sensors", "su-ds-sensors"),
            (Part::Admin, "su-d-admin", "su-ds-admin"),
        ] {
            let flip = move |v: &mut SetupView, cx: &mut Context<Self>| {
                if let Some(w) = &mut v.defaults.wanted {
                    w[part as usize] = !w[part as usize];
                    cx.notify();
                }
            };
            let one = line_row(70., 20., p)
                .id(id)
                .when(known, |r| r.cursor_pointer().on_click(cx.listener(move |v, _, _, cx| flip(v, cx))))
                .child(said(part_name(part), part_about(part), p))
                .child(toggle(switch_id, part_name(part), on[part as usize], known, p).on_click(cx.listener(move |v, _, _, cx| {
                    // (the row would turn it back)
                    cx.stop_propagation();
                    flip(v, cx);
                })));
            if part.asks() { tasks = tasks.child(one) } else { instead = instead.child(one) }
        }
        v_flex()
            .gap_6()
            .child(Self::heading(
                tr("خلّي قمرة هي الأساسية على جهازك", "Make Qomra the default on your PC"),
                tr(
                    "مفيش حاجة بتتغير قبل ما تدوس كمّل. Windows هيطلب موافقتك على آخر اختيارين بس.",
                    "Nothing changes until you press Continue. Windows asks for approval only for the last two.",
                ),
                p,
            ))
            .child(instead)
            .child(tasks)
    }

    fn ready(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let linked = self.linked(cx).is_some();
        let mut cards = h_flex().w_full().flex_wrap().items_stretch().gap_6();
        for (id, icon, name, about, label, page) in [
            ("su-scan", L::HardDrive, tr("القرص مليان بإيه؟", "What fills your disk?"), tr("شوف أكبر الفولدرات والملفات المكررة.", "See the biggest folders and duplicate files."), tr("افحص المساحة", "Scan storage"), Page::Cleaning),
            ("su-pc", L::Activity, tr("إيه اللي مبطّأ الجهاز؟", "What slows your PC?"), tr("راجع البرامج اللي بتفتح مع Windows.", "Review apps that start with Windows."), tr("افحص الجهاز", "Check the PC"), Page::Assistant),
            ("su-apps", L::AppWindow, tr("برامج مش محتاجها؟", "Apps you do not need?"), tr("شيلها ومعاها الملفات اللي بتسيبها.", "Remove them and the files they leave."), tr("راجع البرامج", "Review apps"), Page::Apps),
        ] {
            cards = cards.child(
                v_flex()
                    .w(px(304.))
                    .gap_4()
                    .p_6()
                    .rounded(px(12.))
                    .bg(p.card_bg)
                    .border_1()
                    .border_color(tones(p).line)
                    .child(Icon::new(icon).size(px(32.)).text_color(tones(p).mark))
                    .child(div().text_size(px(20.)).line_height(px(28.)).font_weight(FontWeight::MEDIUM).text_color(p.text).child(para(name)))
                    .child(div().flex_1().text_size(px(14.)).line_height(px(20.)).text_color(tones(p).ink).child(para(about)))
                    .child(h_flex().child(act(id, label, Look::Plain, true, p).on_click(cx.listener(move |v, _, w, cx| v.first_task(page, w, cx))))),
            );
        }
        v_flex()
            .gap(px(28.))
            .child(Self::heading(
                tr("قمرة جاهزة. تبدأ بإيه؟", "Qomra is ready. Where to first?"),
                if linked { tr("المساعد معاك في أي صفحة.", "Your assistant is on every page.") } else { tr("المساعد مش مربوط. تقدر تربطه من الإعدادات.", "No assistant connected. You can connect one from Settings.") },
                p,
            ))
            .child(cards)
    }

    /// The question before the task manager's service is installed (SC-08). Escape goes back to the choices.
    fn service_question(&self, ask: Asking, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let title = tr("تثبّت خدمة قمرة عشان تقرا الحرارة؟", "Install Qomra's service to read the temperature?");
        let button = |id: &'static str, label: &'static str, look: Look, install: bool, cx: &mut Context<Self>| {
            act(id, label, look, true, p)
                // (a shadow takes no room: the button does not move)
                .when(ask.ring && ask.without != install, |d| d.shadow(vec![shade(0., 0., 2., p.text)]))
                .on_click(cx.listener(move |v, _, w, cx| v.answer_service(install, w, cx)))
        };
        let card = v_flex()
            .id("su-ask-card")
            .role(Role::AlertDialog)
            .aria_label(title)
            .w(px(520.))
            .max_w_full()
            .max_h_full()
            .p_8()
            .gap_4()
            .rounded(px(16.))
            .bg(p.card_bg)
            .shadow(vec![shade(24., 64., 0., Hsla { a: 0.24, ..rgb(0x0b151b).into() })])
            .child(div().flex_shrink_0().text_size(px(20.)).line_height(px(28.)).font_weight(FontWeight::SEMIBOLD).when_some(crate::themes::heading_font(), |d, f| d.font_family(f)).text_color(p.text).child(para(title)))
            .child(div().id("su-ask-body").min_h_0().overflow_y_scroll().text_size(px(16.)).line_height(px(24.)).text_color(tones(p).ink).child(para(service_text())))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .flex_wrap()
                    .gap_3()
                    .child(button("su-ask-yes", tr("ثبّت وكمّل", "Install and continue"), Look::Primary, true, cx))
                    .child(button("su-ask-no", tr("كمّل من غيرها", "Continue without it"), Look::Plain, false, cx)),
            );
        div()
            .id("su-ask")
            .absolute()
            .inset_0()
            .p_6()
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .bg(Hsla { a: 0.6, ..rgb(0x0c141a).into() })
            .track_focus(&self.ask_focus)
            .key_context(crate::actions::DIALOG_CTX)
            .on_action(cx.listener(|v, _: &crate::actions::DialogNext, _, cx| v.other_answer(cx)))
            .on_action(cx.listener(|v, _: &crate::actions::DialogPrev, _, cx| v.other_answer(cx)))
            .on_key_down(cx.listener(|v, e: &KeyDownEvent, w, cx| {
                match e.keystroke.key.as_str() {
                    "escape" => {
                        v.asking = None;
                        cx.notify();
                    }
                    "left" | "right" | "up" | "down" => v.other_answer(cx),
                    // (not a held Enter: the press on "Continue" must not answer)
                    "enter" | "space" if !e.is_held => {
                        if let Some(a) = v.asking {
                            v.answer_service(!a.without, w, cx);
                        }
                    }
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(card)
    }

    fn other_answer(&mut self, cx: &mut Context<Self>) {
        if let Some(a) = &mut self.asking {
            *a = Asking { without: !a.without, ring: true };
            cx.notify();
        }
    }

    /// The buttons at the bottom: the way on first.
    fn actions(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let step = self.flow.now();
        let big = |id: &'static str, label: &'static str, look: Look, on: bool| act(id, label, look, on, p);
        let go_on = |label: &'static str, cx: &mut Context<Self>| big("su-next", label, Look::Primary, true).on_click(cx.listener(|v, _, w, cx| v.next(w, cx)));
        let again = |label: &'static str, look: Look, cx: &mut Context<Self>| big("su-again", label, look, true).on_click(cx.listener(|v, _, _, cx| v.look_at_pc(cx)));
        let carry_on = tr("كمّل", "Continue");
        let mut row = h_flex().w_full().flex_wrap().gap_3().items_center();
        let mut skip = true;
        let mut back = self.flow.can_go_back();
        match step {
            Step::Look => {
                // while a company theme is being made, its own buttons lead
                if self.look.as_ref().is_none_or(|(l, _)| l.read(cx).at_gallery() || l.read(cx).at_saved()) {
                    row = row.child(go_on(carry_on, cx));
                } else {
                    back = false;
                }
            }
            Step::Check => match self.looked.verdict() {
                Verdict::TooOld => {
                    row = row.child(again(tr("افحص تاني", "Check again"), Look::Primary, cx));
                    skip = false;
                }
                Verdict::Offline | Verdict::Partial => row = row.child(go_on(carry_on, cx)).child(again(tr("جرّب تاني", "Try again"), Look::Plain, cx)),
                Verdict::Checking | Verdict::Good => row = row.child(go_on(carry_on, cx)),
            },
            Step::Assistant => match self.wanted {
                Some(who) => {
                    let on = who != Provider::Gemini || self.assistant.as_ref().is_some_and(|(a, _)| a.read(cx).adult());
                    row = row.child(big("su-get", tr("نزّل وكمّل", "Download and continue"), Look::Primary, on).when(on, |d| d.on_click(cx.listener(|v, _, w, cx| v.connect(Way::Account, w, cx)))));
                }
                None => row = row.child(go_on(carry_on, cx)),
            },
            Step::Connect if self.assistant.as_ref().is_some_and(|(a, _)| a.read(cx).linking()) => {
                skip = false;
                row = row.child(big("su-without", tr("كمّل من غير مساعد", "Continue without the assistant"), Look::Plain, true).on_click(cx.listener(|v, _, w, cx| {
                    v.wanted = None;
                    v.leave_to(Some(Step::Defaults), w, cx);
                })));
            }
            Step::Defaults if self.defaults.doing.is_empty() => {
                let on = self.defaults.wanted.is_some();
                row = row.child(big("su-next", carry_on, Look::Primary, on).when(on, |d| {
                    d.on_click(cx.listener(|v, e: &ClickEvent, w, cx| {
                        // (the second press of a double click on the step before is no choice)
                        if e.click_count() > 1 {
                            return;
                        }
                        v.go_on_with_defaults(w, cx);
                    }))
                }));
            }
            Step::Defaults => {
                skip = false;
                back = false;
                let on = !self.defaults.busy();
                row = row
                    .child(big("su-next", carry_on, Look::Primary, on).when(on, |d| d.on_click(cx.listener(|v, _, w, cx| v.next(w, cx)))))
                    // (back to the choices)
                    .child(big("su-back", tr("رجوع", "Back"), Look::Plain, on).when(on, |d| d.on_click(cx.listener(|v, _, w, cx| v.arrive(w, cx)))));
            }
            Step::Ready => {
                skip = false;
                row = row.child(big("su-open", tr("افتح قمرة", "Open Qomra"), Look::Primary, true).on_click(cx.listener(|v, _, w, cx| v.finish(w, cx))));
            }
            _ => row = row.child(go_on(carry_on, cx)),
        }
        row.when(back, |d| d.child(big("su-back", tr("رجوع", "Back"), Look::Plain, true).on_click(cx.listener(|v, _, w, cx| v.leave_to(None, w, cx)))))
            .when(step == Step::Assistant && self.wanted.is_some(), |d| {
                let on = self.wanted != Some(Provider::Gemini) || self.assistant.as_ref().is_some_and(|(a, _)| a.read(cx).adult());
                d.child(big("su-key", tr("عندي API key", "I have an API key"), Look::Link, on).when(on, |d| d.on_click(cx.listener(|v, _, w, cx| v.connect(Way::Key, w, cx)))))
            })
            .when(skip, |d| {
                d.child(big("su-skip", tr("تخطّى الإعداد", "Skip setup"), Look::Link, true).on_click(cx.listener(|v, _, w, cx| {
                    v.wanted = None;
                    v.flow.skip();
                    v.arrive(w, cx);
                })))
            })
            .when(step == Step::Check && self.looked.verdict() == Verdict::TooOld, |d| {
                d.child(big("su-quit", tr("اقفل قمرة", "Close Qomra"), Look::Link, true).on_click(|_, _, cx| crate::quit_when_idle(cx)))
            })
    }
}

impl Render for SetupView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        let inner = match self.flow.now() {
            Step::Language => self.language(&p, cx),
            Step::Look => self.look_step(&p, cx),
            Step::Check => self.check_step(&p, cx),
            Step::Assistant => self.assistant_step(&p, cx),
            Step::Connect => self.connect_step(&p, cx),
            Step::Defaults => self.defaults_step(&p, cx),
            Step::Ready => self.ready(&p, cx),
        };
        // (the choices of the defaults fill the window)
        let full = self.flow.now() == Step::Defaults && self.defaults.doing.is_empty();
        let column = || div().w_full().max_w(px(1008.)).mx_auto().px_6();
        let question = self.asking.filter(|_| full).map(|a| self.service_question(a, &p, cx));
        v_flex()
            .relative()
            .size_full()
            .text_color(p.text)
            .child(column().pt(px(36.)).pb(if full { px(12.) } else { px(16.) }).child(self.line(window.viewport_size().width, &p, cx)))
            .child(div().id("su-body").flex_1().min_h_0().w_full().overflow_y_scroll().track_scroll(&self.scroll)
                // (12 of the room above is inside: the marks over Arabic letters stand higher than their line and were cut off)
                .child(column().pt_3().pb_6().child(inner)))
            .child(column().pt_4().pb(if full { px(20.) } else { px(32.) }).child(self.actions(&p, cx)))
            .children(question)
    }
}
