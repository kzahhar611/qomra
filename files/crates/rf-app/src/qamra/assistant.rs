//! The assistant: the chat (SC-80), the plan it proposes (SC-81), the PC check that needs no AI (SC-82), the log with undo (SC-83), and
//! choosing and linking a provider (SC-03, SC-04, SC-92). What may be done, and how, is decided in `qamra_assistant`; this page shows
//! it and carries the user's clicks.

mod chat;
mod check;
mod connect;
mod plan;
mod terminal;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use qamra_assistant::browsers::Browser;
use qamra_assistant::health::{Finding, Part};
use qamra_assistant::journal::{Entry, Journal};
use qamra_assistant::link::Link;
use qamra_assistant::provider::{Provider, Way};
use qamra_assistant::store::{Chat, Settings, Store};
use qamra_assistant::talk::{Event, Trouble};
use qamra_assistant::tools::{Desk, Notice};
use qamra_assistant::upgrade::Advice;
use qamra_assistant::win::{self, Pc, Standing};
use rf_core::qamra::tr;

use super::cleaning::parts::{Look, button};
use crate::folder_view::FolderView;
use crate::theme::Palette;
use crate::qamra::text::para;

fn lock<T: ?Sized>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether the readings of the PC's load are taken (the switch on the check's page).
static READINGS: AtomicBool = AtomicBool::new(false);

/// Starts taking the readings for the advice about the PC's parts, once for the whole program.
pub(crate) fn init_readings() {
    std::thread::spawn(|| {
        let Some(data) = crate::settings::local_data_dir() else { return };
        let store = Store::under(&data);
        READINGS.store(store.settings().watch, Ordering::Relaxed);
        qamra_assistant::watch::run(store.samples(), &READINGS);
    });
}

/// The log is one file, whichever tab writes it.
static JOURNAL: Mutex<Option<Arc<Mutex<Journal>>>> = Mutex::new(None);

pub(super) fn view(folder: WeakEntity<FolderView>, window: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|cx| AssistantView::new(folder, window, cx)).into()
}

/// The next assistant page starts at the PC check.
static AT_CHECK: AtomicBool = AtomicBool::new(false);

pub(super) fn open_check(cx: &mut App) {
    AT_CHECK.store(true, Ordering::Relaxed);
    super::window::open(rf_core::qamra::Page::Assistant, WeakEntity::new_invalid(), cx);
}

/// Linking an account, for the setup (SC-03, SC-04): the same steps, with none of the page around them.
pub(super) fn setup_view(window: &mut Window, cx: &mut App) -> Entity<AssistantView> {
    cx.new(|cx| {
        let mut v = AssistantView::new(WeakEntity::new_invalid(), window, cx);
        v.setup = true;
        v
    })
}

/// For the setup: linking ended, was given up, or the link is gone. [`AssistantView::linked_to`] says which.
pub(super) struct LinkSettled;
impl EventEmitter<LinkSettled> for AssistantView {}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Chat,
    Check,
    Log,
}

/// What stands in the place of the tabs' content.
enum Over {
    Nothing,
    /// "This is what will be received", with the question that waits.
    Preview(String),
    Plan,
    /// Choosing a provider.
    Choose(Option<Provider>),
    /// Getting its client ready and signed in.
    Connect(connect::Connect),
    Manage,
}

/// From the threads to the page.
enum Msg {
    /// From the client; the number says of which link, so that the last words of an old one are not taken for the new one's.
    Client(u64, Event),
    Desk(Notice),
    /// A step of the plan moved.
    Step,
    PlanOver,
    Checking(Part),
    Checked(Vec<Finding>),
}

pub(super) struct AssistantView {
    folder: WeakEntity<FolderView>,
    store: Arc<Store>,
    set: Settings,
    tab: Tab,
    over: Over,
    input: Entity<InputState>,
    _typing: Subscription,
    tx: UnboundedSender<Msg>,
    _listen: Task<()>,

    desk: Arc<Desk>,
    link: Arc<Mutex<Option<Link>>>,
    /// Counts the links made.
    turn: u64,
    chat: Chat,
    /// The answer that is coming in.
    answer: Option<String>,
    /// What the assistant reads right now.
    reading: Option<&'static str>,
    trouble: Option<Trouble>,
    /// A question that was not answered: sent again only by a click.
    kept: Option<String>,
    /// The client's own screen, open in this page: its chat (Claude Code), or its sign-in.
    terminal: Option<Entity<terminal::Terminal>>,
    _screen: Option<Subscription>,
    /// It is being opened.
    opening: bool,
    bottom: ScrollHandle,

    /// Steps are being carried out.
    running: bool,
    one_by_one: bool,
    stop_steps: Arc<AtomicBool>,

    checking: Option<Part>,
    found: Option<Vec<Finding>>,
    stop_check: Arc<AtomicBool>,
    /// Which part of the PC would help most.
    advice: Option<Advice>,
    /// The open browsers and their memory, read again while the check is in front. `None` until the first reading.
    browsers: Option<Vec<Browser>>,
    _watch_browsers: Option<Task<()>>,
    /// The address that was just copied.
    copied: Option<&'static str>,

    journal: Arc<Mutex<Journal>>,
    /// The log as last read, to draw while an undo holds it.
    log: Vec<Entry>,
    /// A line under the title: what a click led to.
    note: Option<String>,

    /// Shown by the setup.
    setup: bool,
    /// The setup's click was the yes to installing the client that is missing.
    install_at_once: bool,
}

impl AssistantView {
    fn new(folder: WeakEntity<FolderView>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let data = crate::settings::local_data_dir().unwrap_or_else(std::env::temp_dir);
        let store = Arc::new(Store::under(&data));
        let (set, chat) = (store.settings(), store.chat());
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("اكتب طلبك هنا", "Type your request")));
        let typing = cx.subscribe_in(&input, window, |v: &mut Self, _, ev: &InputEvent, window, cx| match ev {
            InputEvent::PressEnter { .. } => v.send_typed(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        let (tx, mut rx) = unbounded::<Msg>();
        let listen = cx.spawn(async move |this, cx| {
            while let Some(first) = rx.next().await {
                let ok = this.update(cx, |v, cx| {
                    v.hear(first, cx);
                    // (an answer comes in many small pieces: all that are here make one drawing)
                    while let Ok(m) = rx.try_recv() {
                        v.hear(m, cx);
                    }
                    cx.notify();
                });
                if ok.is_err() {
                    break;
                }
            }
        });
        let pc = Arc::new(Pc::default());
        let told = tx.clone();
        let desk = Arc::new(Desk {
            ops: pc.clone(),
            reader: pc,
            // (the PC's own rules are read off this thread: until then nothing is picked, so nothing is allowed)
            rules: Mutex::default(),
            allow: Mutex::new(set.allow),
            plan: Mutex::default(),
            stop: Arc::default(),
            notice: Box::new(move |n| drop(told.unbounded_send(Msg::Desk(n)))),
        });
        let journal = JOURNAL.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(|| Arc::new(Mutex::new(Journal::open(&store.journal_file())))).clone();
        let mut v = AssistantView {
            folder,
            store,
            set,
            tab: if AT_CHECK.swap(false, Ordering::Relaxed) { Tab::Check } else { Tab::Chat },
            over: Over::Nothing,
            input,
            _typing: typing,
            tx,
            _listen: listen,
            desk,
            link: Arc::default(),
            turn: 0,
            chat,
            answer: None,
            reading: None,
            trouble: None,
            kept: None,
            terminal: None,
            _screen: None,
            opening: false,
            bottom: ScrollHandle::new(),
            running: false,
            one_by_one: false,
            stop_steps: Arc::default(),
            checking: None,
            found: None,
            stop_check: Arc::default(),
            advice: None,
            browsers: None,
            _watch_browsers: None,
            copied: None,
            journal,
            log: Vec::new(),
            note: None,
            setup: false,
            install_at_once: false,
        };
        v.bottom.scroll_to_bottom();
        v.apply_rules(cx);
        v.read_advice(cx);
        if v.tab == Tab::Check {
            v.watch_browsers(cx);
        }
        v
    }

    fn data(&self) -> PathBuf {
        self.store.dir.clone()
    }

    /// Gives the tools the folders and the permissions chosen now.
    fn apply_rules(&self, cx: &mut Context<Self>) {
        *lock(&self.desk.allow) = self.set.allow;
        let (desk, picked, data) = (self.desk.clone(), self.set.picked.clone(), self.data());
        // taken back at once, given only when the rules are there
        lock(&desk.rules).picked.retain(|p| picked.contains(p));
        cx.background_spawn(async move { *lock(&desk.rules) = win::rules(picked, &data) }).detach();
    }

    fn save(&mut self) {
        if let Err(e) = self.store.save_settings(&self.set) {
            log::warn!("assistant: the settings were not saved: {e}");
            self.note = Some(tr("مقدرناش نحفظ الاختيار.", "We could not save your choice.").into());
        }
    }

    fn busy(&self) -> bool {
        self.answer.is_some()
    }

    fn hear(&mut self, m: Msg, cx: &mut Context<Self>) {
        match m {
            Msg::Client(turn, e) if turn == self.turn => self.hear_client(e, cx),
            Msg::Client(..) | Msg::Step => {}
            Msg::Desk(Notice::Reading(what)) => self.reading = Some(what),
            Msg::Desk(Notice::PlanGrew) => {}
            Msg::PlanOver => {
                self.running = false;
                lock(&self.desk.plan).finish_if_done();
            }
            Msg::Checking(p) => {
                if self.checking.is_some() {
                    self.checking = Some(p);
                }
            }
            Msg::Checked(f) => {
                if self.checking.take().is_some() {
                    self.found = Some(f);
                }
            }
        }
    }

    /// Ends the client and forgets the link to it. The next question makes a new one.
    fn drop_link(&mut self, cx: &mut Context<Self>) {
        self.turn += 1;
        self.close_screen();
        let slot = std::mem::take(&mut self.link);
        cx.background_spawn(async move { drop(lock(&slot).take()) }).detach();
    }

    /// Work with the link, off this thread: looking at the client reads a big program, and starting it takes a moment. The link is made
    /// first when there is none.
    fn with_link<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(&mut Link) -> Result<T, Trouble> + Send + 'static,
        then: impl FnOnce(&mut Self, Result<T, Trouble>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some((provider, way)) = self.target() else { return };
        let (slot, desk, homes, tx, turn) = (self.link.clone(), self.desk.clone(), self.store.homes(), self.tx.clone(), self.turn);
        cx.spawn(async move |this, cx| {
            let out = cx
                .background_spawn(async move {
                    let mut slot = lock(&slot);
                    if slot.is_none() {
                        let exe = match win::standing(provider) {
                            Standing::There { signed_in: Some(false), .. } if way == Way::Account => return Err(Trouble::SignIn),
                            Standing::There { exe, .. } => exe,
                            Standing::Old(..) => return Err(Trouble::OldClient),
                            Standing::Missing | Standing::NotTheirs(_) => {
                                return Err(Trouble::Other(qamra_assistant::say(format!("{} مش متثبت على الجهاز.", provider.client()), format!("{} is not installed.", provider.client()))));
                            }
                        };
                        let made = Link::new(provider, way, &exe, homes, desk, move |e| drop(tx.unbounded_send(Msg::Client(turn, e))));
                        *slot = Some(made.map_err(|e| Trouble::Other(e.to_string()))?);
                    }
                    match slot.as_mut() {
                        Some(l) => work(l),
                        None => Err(Trouble::NoTools),
                    }
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                if v.turn == turn {
                    then(v, out, cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The provider that is linked, or the one being linked.
    fn target(&self) -> Option<(Provider, Way)> {
        match &self.over {
            Over::Connect(c) => Some((c.provider, c.way)),
            _ => self.set.linked,
        }
    }

    fn go(&mut self, over: Over, cx: &mut Context<Self>) {
        self.over = over;
        self.note = None;
        if matches!(self.over, Over::Nothing) {
            cx.emit(LinkSettled);
        }
        cx.notify();
    }

    fn tabs(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let one = |id: &'static str, tab: Tab, label: &'static str, cx: &mut Context<Self>| {
            let on = self.tab == tab;
            div()
                .id(id)
                .px_3()
                .min_h(px(44.))
                .flex()
                .items_center()
                .cursor_pointer()
                .tab_index(0)
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(if on { p.accent } else { p.text })
                .border_b_2()
                .border_color(if on { p.accent } else { transparent_black() })
                .hover(|s| s.bg(p.hover))
                .child(para(label))
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.tab = tab;
                    v._watch_browsers = None;
                    if tab == Tab::Check {
                        v.read_advice(cx);
                        v.watch_browsers(cx);
                    }
                    v.go(Over::Nothing, cx);
                }))
        };
        h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(p.divider)
            .child(
                h_flex()
                    .child(one("as-chat", Tab::Chat, tr("المحادثة", "Chat"), cx))
                    .child(one("as-check", Tab::Check, tr("فحص الجهاز", "PC check"), cx))
                    .child(one("as-log", Tab::Log, tr("السجل", "Log"), cx)),
            )
            .child(
                button("as-manage", if self.set.linked.is_some() { tr("إعدادات المساعد", "Assistant settings") } else { tr("اربط حسابك", "Link your account") }, Look::Link, true, p).on_click(
                    cx.listener(|v, _, _, cx| {
                        let over = if v.set.linked.is_some() { Over::Manage } else { Over::Choose(None) };
                        v.go(over, cx);
                    }),
                ),
            )
    }
}

impl Drop for AssistantView {
    fn drop(&mut self) {
        self.desk.stop.store(true, Ordering::Relaxed);
        self.stop_check.store(true, Ordering::Relaxed);
        // (steps that run go to their end and into the log: stopping them half way because a tab closed would leave a half-done plan)
        let slot = std::mem::take(&mut self.link);
        std::thread::spawn(move || drop(lock(&slot).take()));
    }
}

impl Render for AssistantView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        // taken out for the drawing, which wants the page as a whole
        let over = std::mem::replace(&mut self.over, Over::Nothing);
        let inner = match &over {
            Over::Nothing => match self.tab {
                Tab::Chat if self.terminal.is_some() => {
                    let side = self.screen_side(&p, cx);
                    self.beside(side, &p, window, cx)
                }
                Tab::Chat => self.chat_tab(&p, cx),
                Tab::Check => self.check_tab(&p, cx),
                Tab::Log => self.log_tab(&p, cx),
            },
            Over::Preview(q) => self.preview(q, &p, cx),
            // the client's screen stays beside its plan
            Over::Plan if self.tab == Tab::Chat && self.terminal.is_some() => {
                let plan = self.plan_page(&p, cx);
                self.beside(plan, &p, window, cx)
            }
            Over::Plan => self.plan_page(&p, cx),
            Over::Choose(at) => self.choose(*at, &p, cx),
            Over::Connect(c) => self.connect_page(c, &p, cx),
            Over::Manage => self.manage(&p, cx),
        };
        self.over = over;
        if self.setup {
            return div().w_full().text_color(p.text).children(matches!(self.over, Over::Connect(_)).then_some(inner)).into_any_element();
        }
        v_flex()
            .size_full()
            .text_color(p.text)
            .child(div().w_full().px_6().pt_2().child(self.tabs(&p, cx)))
            .when_some(self.note.clone(), |d, n| d.child(div().px_6().pt_3().text_sm().text_color(p.text_secondary).child(para(n))))
            .child(inner)
            .into_any_element()
    }
}
