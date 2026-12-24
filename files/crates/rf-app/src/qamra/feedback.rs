//! An idea, a problem or a question for Qomra's makers (SC-97), and where a request stands. What is sent and what an answer means is
//! `qamra_support`. Nothing leaves the PC before the click on Send, everything that leaves is on the page, and nothing of it is logged.

mod net;

use std::sync::atomic::{AtomicU8, Ordering};

use gpui_kit::assets::IconName as L;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use qamra_support::{Answer, Draft, Kind, Outbox, Pc, Refusal, Status, Trouble};
use rf_core::qamra::{Page, arabic, tr};

use super::about::back;
use super::cleaning::fill;
use super::cleaning::parts::{Look, button, card, page, row, sub, title, words};
use super::text::para;
use crate::theme::{self, Palette};

/// The kind the page is asked to open with: its place in `Kind::ALL` plus one, 0 when nobody asked.
static ASKED: AtomicU8 = AtomicU8::new(0);

/// Settings, About: the page with this kind chosen, in a tab of the window that was clicked.
pub(crate) fn open(kind: Kind, window: &Window, cx: &mut App) {
    ASKED.store(Kind::ALL.iter().position(|k| *k == kind).map_or(0, |i| i as u8 + 1), Ordering::Relaxed);
    super::open_tab(Page::Feedback, window, cx);
}

pub(super) fn view(window: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|cx| FeedbackView::new(window, cx)).into()
}

enum Stage {
    Writing,
    Sending,
    Sent(String),
    /// The text is still in its box.
    NotSent(Trouble),
}

/// The small part that follows a request by its number.
enum Follow {
    Nothing,
    BadNumber,
    Asking,
    Found(Answer),
    Missing(String),
    Failed(Trouble),
}

struct FeedbackView {
    kind: Kind,
    stage: Stage,
    text: Entity<TextareaState>,
    email: Entity<InputState>,
    number: Entity<InputState>,
    _typing: [Subscription; 3],
    /// Read once the page is there. Until then no line about the PC is shown, and none is sent.
    pc: Option<Pc>,
    with_pc: bool,
    refused: Option<Refusal>,
    outbox: Outbox,
    copied: bool,
    follow: Follow,
}

fn name(kind: Kind) -> (&'static str, L, &'static str, &'static str) {
    match kind {
        Kind::Idea => ("fb-idea", L::Lightbulb, tr("فكرة", "An idea"), tr("ميزة ناقصاك", "A feature you miss")),
        Kind::Problem => ("fb-problem", L::Bug, tr("مشكلة", "A problem"), tr("حاجة مش شغالة", "Something does not work")),
        Kind::Question => ("fb-question", L::MessageCircle, tr("سؤال", "A question"), tr("عايز تفهم حاجة", "You want to know something")),
    }
}

fn label(kind: Kind) -> &'static str {
    match kind {
        Kind::Idea => tr("فكرتك", "Your idea"),
        Kind::Problem => tr("إيه اللي حصل؟", "What happened?"),
        Kind::Question => tr("سؤالك", "Your question"),
    }
}

/// What went wrong, for a text that is still in its box.
fn not_sent(t: Trouble) -> String {
    match t {
        Trouble::Offline => tr("ما اتبعتش. اتأكد من النت، وكلامك لسه هنا.", "Not sent. Check your connection. Your text is still here.").into(),
        Trouble::Down => tr("ما اتبعتش. السيرفر مش بيرد دلوقتي، وكلامك لسه هنا.", "Not sent. The server is not answering now. Your text is still here.").into(),
        Trouble::Refused => tr("ما اتبعتش. السيرفر ما قبلش الكلام ده، وهو لسه هنا.", "Not sent. The server did not accept this text. It is still here.").into(),
        Trouble::Wait(Some(m)) => {
            fill(tr("ما اتبعتش. بعت كتير. جرّب بعد {m} دقيقة، وكلامك لسه هنا.", "Not sent. That was a lot of requests. Try again in {m} min. Your text is still here."), &[("{m}", &m.to_string())])
        }
        Trouble::Wait(None) => tr("ما اتبعتش. بعت كتير. جرّب بعد شوية، وكلامك لسه هنا.", "Not sent. That was a lot of requests. Try again later. Your text is still here.").into(),
    }
}

fn not_followed(t: Trouble) -> String {
    match t {
        Trouble::Offline => tr("ما قدرناش نسأل. اتأكد من النت.", "We could not ask. Check your connection.").into(),
        Trouble::Down | Trouble::Refused => tr("السيرفر مش بيرد دلوقتي. جرّب بعد شوية.", "The server is not answering now. Try again later.").into(),
        Trouble::Wait(Some(m)) => fill(tr("سألت كتير. جرّب بعد {m} دقيقة.", "That was a lot of questions. Try again in {m} min."), &[("{m}", &m.to_string())]),
        Trouble::Wait(None) => tr("سألت كتير. جرّب بعد شوية.", "That was a lot of questions. Try again later.").into(),
    }
}

/// Where a request stands, with a line under it.
fn standing(a: &Answer) -> (L, String, String) {
    let number = fill(tr("طلب رقم {n}", "Request {n}"), &[("{n}", &a.number)]);
    match a.status {
        Status::Received => (L::Inbox, tr("وصل", "Received").into(), number),
        Status::Reviewing => (L::Eye, tr("بنراجعه", "We are reviewing it").into(), number),
        Status::Working => (L::Hammer, tr("شغالين عليه", "We are working on it").into(), number),
        Status::Released => {
            let said = match &a.version {
                Some(v) => fill(tr("نزل في إصدار {v}", "Released in version {v}"), &[("{v}", v)]),
                None => tr("نزل في إصدار", "Released").into(),
            };
            (L::CircleCheck, said, number)
        }
        Status::Declined => (L::CircleX, tr("مش هنعمله", "We will not do it").into(), a.reason.clone().unwrap_or(number)),
    }
}

/// A bar that goes along while the server is waited for; it stands still when animations are off.
fn sending_bar(p: &Palette) -> Div {
    let part = div().absolute().top_0().h_full().w(relative(0.3)).rounded_full().bg(p.accent);
    let part = if crate::settings::animations() {
        part.with_animation("fb-bar", Animation::new(std::time::Duration::from_millis(1400)).repeat().with_easing(ease_in_out), |d, t| d.left(relative(t * 1.3 - 0.3))).into_any_element()
    } else {
        part.left(relative(0.35)).into_any_element()
    };
    div().relative().w_full().h(px(8.)).rounded_full().overflow_hidden().bg(p.pressed).child(part)
}

fn field_label(text: &'static str, p: &Palette) -> Div {
    div().text_sm().font_weight(FontWeight::MEDIUM).text_color(p.text).child(para(text))
}

fn wrong(text: &'static str, p: &Palette) -> Div {
    div().text_sm().text_color(p.danger).child(para(text))
}

impl FeedbackView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = cx.new(|cx| TextareaState::new(window, cx).auto_grow(6, 14).soft_wrap(true).placeholder(tr("اكتبها بكلامك", "In your own words")));
        let email = cx.new(|cx| InputState::new(window, cx));
        let number = cx.new(|cx| InputState::new(window, cx).placeholder("Q-1042"));
        let typing = [
            cx.subscribe(&text, |v: &mut Self, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    v.edited(cx);
                }
            }),
            cx.subscribe(&email, |v: &mut Self, _, ev: &InputEvent, cx| match ev {
                InputEvent::Change => v.edited(cx),
                InputEvent::PressEnter { .. } => v.send(cx),
                _ => {}
            }),
            cx.subscribe(&number, |v: &mut Self, _, ev: &InputEvent, cx| match ev {
                InputEvent::Change if matches!(v.follow, Follow::BadNumber) => {
                    v.follow = Follow::Nothing;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => v.ask(cx),
                _ => {}
            }),
        ];
        cx.spawn(async move |this, cx| {
            let pc = cx
                .background_executor()
                .spawn(async {
                    Pc {
                        qomra: crate::installer::VERSION.into(),
                        windows: if rf_win::osver::is_win11() { 11 } else { 10 },
                        cores: qamra_support::pc::cores(),
                        memory_gb: qamra_support::pc::memory_gb(),
                    }
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.pc = Some(pc);
                cx.notify();
            });
        })
        .detach();
        FeedbackView {
            kind: Kind::Idea,
            stage: Stage::Writing,
            text,
            email,
            number,
            _typing: typing,
            pc: None,
            with_pc: true,
            refused: None,
            outbox: Outbox::default(),
            copied: false,
            follow: Follow::Nothing,
        }
    }

    /// Something in the form changed: what was said about it does not hold any more.
    fn edited(&mut self, cx: &mut Context<Self>) {
        self.refused = None;
        self.copied = false;
        if matches!(self.stage, Stage::NotSent(_)) {
            self.stage = Stage::Writing;
        }
        cx.notify();
    }

    fn choose(&mut self, kind: Kind, cx: &mut Context<Self>) {
        if self.kind != kind && !matches!(self.stage, Stage::Sending) {
            self.kind = kind;
            self.edited(cx);
        }
    }

    /// The line about the PC, when it goes with the request.
    fn pc_line(&self) -> Option<(String, String)> {
        let pc = self.pc.as_ref().filter(|_| self.kind == Kind::Problem && self.with_pc)?;
        Some((pc.line(arabic()), pc.qomra.clone()))
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        if matches!(self.stage, Stage::Sending | Stage::Sent(_)) {
            return;
        }
        let draft = match Draft::new(self.kind, &self.text.read(cx).value(), &self.email.read(cx).value(), self.pc_line(), arabic()) {
            Ok(d) => d,
            Err(why) => {
                self.refused = Some(why);
                self.stage = Stage::Writing;
                return cx.notify();
            }
        };
        self.refused = None;
        self.copied = false;
        cx.notify();
        let Ok(key) = self.outbox.key(&draft, net::new_key) else {
            self.stage = Stage::NotSent(Trouble::Down);
            return;
        };
        self.stage = Stage::Sending;
        cx.spawn(async move |this, cx| {
            let answer = cx.background_executor().spawn(async move { net::send(draft.json(), &key) }).await;
            let _ = this.update(cx, |v, cx| {
                v.stage = match answer {
                    Ok(number) => {
                        v.outbox.arrived();
                        Stage::Sent(number)
                    }
                    Err(t) => Stage::NotSent(t),
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// An empty form. The email stays: it is the same person.
    fn another(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.text.update(cx, |t, cx| t.set_value("", window, cx));
        self.stage = Stage::Writing;
        self.edited(cx);
    }

    fn ask(&mut self, cx: &mut Context<Self>) {
        if matches!(self.follow, Follow::Asking) {
            return;
        }
        cx.notify();
        let Some(number) = qamra_support::request::number(&self.number.read(cx).value()) else {
            self.follow = Follow::BadNumber;
            return;
        };
        self.follow = Follow::Asking;
        cx.spawn(async move |this, cx| {
            let asked = number.clone();
            let answer = cx.background_executor().spawn(async move { net::status(&asked) }).await;
            let _ = this.update(cx, |v, cx| {
                v.follow = match answer {
                    Ok(Some(a)) => Follow::Found(a),
                    Ok(None) => Follow::Missing(number),
                    Err(t) => Follow::Failed(t),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn copy(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied = true;
        cx.notify();
    }

    fn kinds(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let free = !matches!(self.stage, Stage::Sending);
        h_flex().w_full().gap_4().items_stretch().children(Kind::ALL.map(|kind| {
            let (id, icon, a, b) = name(kind);
            let on = self.kind == kind;
            let radio = div()
                .size(px(18.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_1()
                .border_color(if on { p.accent } else { p.text_tertiary })
                .when(on, |d| d.child(div().size(px(10.)).rounded_full().bg(p.accent)));
            h_flex()
                .id(id)
                .role(Role::RadioButton)
                .aria_label(a)
                .aria_selected(on)
                .flex_1()
                .min_w_0()
                .min_h(px(80.))
                .px_4()
                .py_3()
                .gap_3()
                .items_center()
                .rounded(theme::RADIUS)
                .bg(if on { p.selection } else { p.card_bg })
                .border_1()
                .border_color(if on { p.accent } else { p.border })
                .when(free, |d| d.cursor_pointer().tab_index(0).hover(|s| s.border_color(p.accent)).on_click(cx.listener(move |v, _, _, cx| v.choose(kind, cx))))
                .child(Icon::new(icon).size(px(28.)).flex_shrink_0().text_color(p.text))
                .child(words(a, b, p))
                .child(radio)
        }))
    }

    fn text_field(&self, p: &Palette) -> Div {
        let sending = matches!(self.stage, Stage::Sending);
        let why = match self.refused {
            Some(Refusal::Empty) => Some(tr("اكتب سطر واحد على الأقل عشان نفهم.", "Write at least one line so we can understand.")),
            Some(Refusal::TooLong) => Some(tr("الكلام أطول من 4000 حرف. قصّره شوية.", "The text is longer than 4,000 characters. Shorten it a little.")),
            _ => None,
        };
        v_flex()
            .w_full()
            .gap_2()
            .child(field_label(label(self.kind), p))
            .child(
                div()
                    .w_full()
                    .px_2()
                    .py_2()
                    .rounded(theme::RADIUS_SM)
                    .bg(p.card_bg)
                    .border_1()
                    .border_color(if why.is_some() { p.danger } else { p.border })
                    // (still readable while it is sent, and not changed under it)
                    .child(crate::text_menu::textarea(&self.text).appearance(false).readonly(sending).aria_label(label(self.kind)).w_full()),
            )
            .child(match why {
                Some(w) => wrong(w, p),
                None => sub(tr("من غير باسوردات ولا بيانات خاصة.", "Leave out passwords and private data."), p),
            })
    }

    /// The switch, and under its name the very line that is sent.
    fn pc_row(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let pc = self.pc.as_ref().filter(|_| self.kind == Kind::Problem)?;
        let line = fill(tr("{line}. مفيش حاجة تانية بتتبعت.", "{line}. Nothing else is added."), &[("{line}", &pc.line(arabic()))]);
        let me = cx.weak_entity();
        Some(card(p).child(words(tr("ضيف معلومات الجهاز", "Add PC details"), line, p)).child(crate::settings_view::switch("fb-pc", p, self.with_pc, move |_, cx| {
            let _ = me.update(cx, |v, cx| {
                v.with_pc = !v.with_pc;
                v.edited(cx);
            });
        })))
    }

    fn email_field(&self, p: &Palette) -> Div {
        let bad = self.refused == Some(Refusal::Email);
        let name = tr("إيميلك (اختياري)", "Your email (optional)");
        v_flex()
            .w_full()
            .gap_2()
            .child(field_label(name, p))
            .child(
                div()
                    .w_full()
                    .px_2()
                    .py_1()
                    .rounded(theme::RADIUS_SM)
                    .bg(p.card_bg)
                    .border_1()
                    .border_color(if bad { p.danger } else { p.border })
                    .child(crate::text_menu::input(&self.email).appearance(false).aria_label(name)),
            )
            .child(if bad { wrong(tr("الإيميل ده مش مظبوط. صلّحه أو سيبه فاضي.", "This email is not right. Fix it or leave it empty."), p) } else { sub(tr("عشان نرد عليك بس.", "Only to reply to you."), p) })
    }

    fn arrived(&self, number: &str, p: &Palette, cx: &mut Context<Self>) -> Div {
        let n = number.to_string();
        v_flex()
            .w_full()
            .gap_5()
            .child(
                card(p)
                    .child(Icon::new(L::CircleCheck).size(px(20.)).flex_shrink_0().text_color(p.accent))
                    .child(words(
                        fill(tr("وصلنا. رقم طلبك {n}", "We got it. Your number is {n}"), &[("{n}", number)]),
                        tr("تابعه بالرقم ده من هنا أو من الموقع.", "Follow it with this number, here or on the site."),
                        p,
                    ))
                    .child(super::cleaning::parts::badge(tr("وصل", "Received"), false, p)),
            )
            .child(
                row()
                    .child(
                        button("fb-copy-number", if self.copied { tr("اتنسخ", "Copied") } else { tr("انسخ الرقم", "Copy the number") }, Look::Primary, true, p)
                            .on_click(cx.listener(move |v, _, _, cx| v.copy(n.clone(), cx))),
                    )
                    .child(button("fb-another", tr("ابعت حاجة تانية", "Send another"), Look::Plain, true, p).on_click(cx.listener(|v, _, window, cx| v.another(window, cx)))),
            )
    }

    fn form(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let d = v_flex().w_full().gap_4().child(self.kinds(p, cx)).child(self.text_field(p));
        match &self.stage {
            Stage::Sending => d.child(v_flex().w_full().gap_2().child(field_label(tr("بنبعت", "Sending"), p)).child(sending_bar(p))),
            Stage::NotSent(_) => d.child(
                row()
                    .child(button("fb-again", tr("جرّب تاني", "Try again"), Look::Primary, true, p).on_click(cx.listener(|v, _, _, cx| v.send(cx))))
                    .child(
                        button("fb-copy-text", if self.copied { tr("اتنسخ", "Copied") } else { tr("انسخ الكلام", "Copy the text") }, Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| {
                            let text = v.text.read(cx).value().to_string();
                            v.copy(text, cx);
                        })),
                    ),
            ),
            _ => d
                .children(self.pc_row(p, cx))
                .child(self.email_field(p))
                .child(row().child(button("fb-send", tr("ابعت", "Send"), Look::Primary, true, p).on_click(cx.listener(|v, _, _, cx| v.send(cx))))),
        }
    }

    fn follow_part(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let asking = matches!(self.follow, Follow::Asking);
        let bad = matches!(self.follow, Follow::BadNumber);
        let name = tr("رقم الطلب", "Request number");
        let said = match &self.follow {
            Follow::Nothing | Follow::Asking => None,
            Follow::BadNumber => Some(wrong(tr("الرقم بيبقى زي Q-1042.", "The number looks like Q-1042."), p)),
            Follow::Missing(n) => Some(sub(fill(tr("مفيش طلب برقم {n}.", "There is no request {n}."), &[("{n}", n)]), p)),
            Follow::Failed(t) => Some(div().text_sm().text_color(p.danger).child(para(not_followed(*t)))),
            Follow::Found(a) => {
                let (icon, what, more) = standing(a);
                Some(card(p).child(Icon::new(icon).size(px(20.)).flex_shrink_0().text_color(p.accent)).child(words(what, more, p)))
            }
        };
        v_flex()
            .w_full()
            .gap_3()
            .pt_4()
            .border_t_1()
            .border_color(p.divider)
            .child(field_label(tr("تابع طلب بعته", "Follow a request you sent"), p))
            .child(
                row()
                    .child(
                        div()
                            .w(px(200.))
                            .px_2()
                            .rounded(theme::RADIUS_SM)
                            .bg(p.card_bg)
                            .border_1()
                            .border_color(if bad { p.danger } else { p.border })
                            .child(crate::text_menu::input(&self.number).appearance(false).aria_label(name)),
                    )
                    .child(
                        button("fb-follow", if asking { tr("بنسأل", "Asking") } else { tr("شوف وصل لفين", "See where it is") }, Look::Plain, !asking, p)
                            .when(!asking, |d| d.on_click(cx.listener(|v, _, _, cx| v.ask(cx)))),
                    ),
            )
            .children(said)
    }

    /// The message over the page, at the end of the line of reading.
    fn toast(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let Stage::NotSent(t) = self.stage else { return None };
        let card = h_flex()
            .id("fb-toast")
            .role(Role::Alert)
            .w(px(480.))
            .max_w_full()
            .min_h(px(64.))
            .px_4()
            .py_3()
            .gap_3()
            .items_center()
            .rounded(theme::RADIUS)
            .bg(p.card_bg)
            .border_1()
            .border_color(p.border)
            .shadow_lg()
            .occlude()
            .child(Icon::new(L::CircleAlert).size(px(20.)).flex_shrink_0().text_color(p.danger))
            .child(div().flex_1().min_w_0().text_sm().child(para(not_sent(t))))
            .child(button("fb-toast-again", tr("جرّب تاني", "Try again"), Look::Link, true, p).on_click(cx.listener(|v, _, _, cx| v.send(cx))));
        Some(div().absolute().bottom(px(24.)).left_0().right_0().px_6().flex().justify_end().child(card))
    }
}

impl Render for FeedbackView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // (asked for from Settings while this page may have been open already)
        if !matches!(self.stage, Stage::Sending)
            && let Some(kind) = (ASKED.swap(0, Ordering::Relaxed) as usize).checked_sub(1).and_then(|i| Kind::ALL.get(i).copied())
        {
            if matches!(self.stage, Stage::Sent(_)) {
                self.another(window, cx);
            }
            self.choose(kind, cx);
        }
        let p = Palette::for_window(window);
        let main = match &self.stage {
            Stage::Sent(n) => self.arrived(n, &p, cx),
            _ => self.form(&p, cx),
        };
        let inner = v_flex().child(back(&p)).child(title(Page::Feedback.title(), &p)).child(main).child(self.follow_part(&p, cx));
        // (room to scroll what the message covers into view)
        let inner = if matches!(self.stage, Stage::NotSent(_)) { inner.child(div().h(px(80.)).flex_shrink_0()) } else { inner };
        div().relative().size_full().text_color(p.text).child(page("feedback-page", &p, inner)).children(self.toast(&p, cx))
    }
}
