//! The message above the program after a press of the shortcut (SC-96): what happened, and the way back. It never takes the keyboard
//! from the program in front. It says nothing of the text itself.

use std::time::{Duration, Instant};

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use qamra_typing::engine;
use qamra_typing::flow::Outcome;
use rf_core::qamra::tr;
use rf_win::dock::layout::Rect;

use super::prefs;
use crate::keymap_editor::pretty;
use crate::theme::Palette;
use crate::qamra::text::para;

const WIDTH: f32 = 480.;
const HEIGHT: f32 = 62.;
const TALL: f32 = 104.;
const FOR: Duration = Duration::from_secs(6);
/// A message with something to read or to press stays longer.
const FOR_ACTION: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Press {
    Undo,
    HowToFix,
}

struct Message {
    text: String,
    under: Option<String>,
    good: bool,
    press: Option<Press>,
}

struct Win {
    handle: WindowHandle<Toast>,
    hwnd: isize,
    at: Instant,
}
impl Global for Win {}

struct Toast(Option<Message>);

pub fn init(cx: &mut App) {
    let (tx, mut rx) = futures::channel::mpsc::unbounded::<Outcome>();
    engine::on_outcome(move |o| {
        let _ = tx.unbounded_send(o);
    });
    cx.spawn(async move |cx| {
        use futures::StreamExt;
        while let Some(o) = rx.next().await {
            cx.update(|cx| show(message(o), cx));
        }
    })
    .detach();
}

fn message(o: Outcome) -> Message {
    let say = |ar: &'static str, en: &'static str| Message { text: tr(ar, en).into(), under: None, good: false, press: None };
    match o {
        Outcome::Fixed { to, clipboard } => {
            let text = match to as u16 & 0x3FF {
                0x01 => tr("النص اتحول لعربي", "Text turned into Arabic").to_string(),
                0x09 => tr("النص اتحول لإنجليزي", "Text turned into English").to_string(),
                _ => tr("النص اتصلح", "Text fixed").to_string(),
            };
            let partly = clipboard == qamra_typing::flow::Clipboard::Partly;
            let under = partly.then(|| tr("اللي كنت ناسخه رجع، بس جزء من تنسيقه ممكن يكون ناقص.", "What you had copied is back, but some of its formatting may be missing.").to_string());
            Message { text, under, good: true, press: Some(Press::Undo) }
        }
        Outcome::Undone => Message { good: true, ..say("النص رجع زي ما كان", "Your original text is back") },
        Outcome::CannotUndo => say("مش قادرين نرجّعه دلوقتي. جرّب Ctrl+Z في البرنامج", "It can't be undone from here now. Try Ctrl+Z in the app"),
        Outcome::NothingSelected => {
            let s = prefs();
            let keys = s.shortcuts().first().map(|(k, _)| pretty(k)).filter(|_| !s.per_language);
            Message {
                under: Some(match keys {
                    Some(k) => tr("حدده واضغط {k}", "Select it, then press {k}").replace("{k}", &format!("\u{2066}{k}\u{2069}")),
                    None => tr("حدده واضغط الاختصار", "Select it, then press the shortcut").into(),
                }),
                ..say("مفيش نص متحدد", "No text selected")
            }
        }
        Outcome::NothingToFix => say("مفيش حاجة تتصلح في النص ده", "There is nothing to fix in this text"),
        Outcome::HasObjects => say("النص زي ما هو. التحديد فيه صورة أو جدول", "Text unchanged. The selection has a picture or an object in it"),
        Outcome::Password => say("خانات الباسورد مش بنلمسها", "Password boxes are left alone"),
        Outcome::Elevated => Message { press: Some(Press::HowToFix), ..say("النص زي ما هو. البرنامج ده شغال كأدمن", "Text unchanged. This app runs as admin") },
        Outcome::Terminal => say("التصحيح مش بيشتغل في الـ Terminal", "Fixing does not work in terminals"),
        Outcome::Excluded => say("البرنامج ده في قايمة المستثنى", "This app is on your excluded list"),
        Outcome::KeysHeld => say("سيب زراير الاختصار وجرّب تاني", "Let go of the shortcut keys and try again"),
        Outcome::ClipboardKept => say("النص زي ما هو. مش هنقدر نرجّع اللي ناسخه", "Text unchanged. What you have copied could not be kept safe"),
        Outcome::NotTaken => say("البرنامج ده ما قبلش النص الجديد", "This app did not take the new text"),
        Outcome::OneLanguage => say("عندك لغة كيبورد واحدة بس", "You have only one keyboard language"),
    }
}

fn show(m: Message, cx: &mut App) {
    // above the taskbar of the screen the program is on
    let front = rf_win::window::rect_of(rf_win::window::foreground()).unwrap_or([0; 4]);
    let Some((scale, work)) = rf_win::cliphist::caret::monitor_at((front[0] + front[2]) / 2, (front[1] + front[3]) / 2) else { return };
    let tall = if m.under.is_some() { TALL.min(HEIGHT + 22.) } else { HEIGHT };
    let (w, h) = ((WIDTH * scale).round() as i32, (tall * scale).round() as i32);
    let gap = (16. * scale).round() as i32;
    let rect = Rect::from_xywh(work.0 + (work.2 - work.0 - w) / 2, work.3 - h - gap, w, h);
    let Some((handle, hwnd)) = window(rect, scale, cx) else { return };
    let stay = if m.press.is_some() || m.under.is_some() { FOR_ACTION } else { FOR };
    let _ = handle.update(cx, |v, _, cx| {
        v.0 = Some(m);
        cx.notify();
    });
    if !rf_win::dock::panel::show_at(hwnd, rect) {
        return;
    }
    let at = Instant::now();
    cx.set_global(Win { handle, hwnd, at });
    cx.spawn(async move |cx| {
        cx.background_executor().timer(stay).await;
        cx.update(|cx| {
            // (a newer message has its own time)
            if cx.try_global::<Win>().is_some_and(|w| w.at == at) {
                close(cx);
            }
        });
    })
    .detach();
}

fn window(near: Rect, scale: f32, cx: &mut App) -> Option<(WindowHandle<Toast>, isize)> {
    if let Some(w) = cx.try_global::<Win>() {
        return Some((w.handle, w.hwnd));
    }
    let handle = crate::dock::popup_win::open_hidden((WIDTH, HEIGHT), None, near, scale, close, |_, _| Toast(None), cx)?;
    let hwnd = handle.update(cx, |_, window, _| crate::look::window::hwnd_of(window)).ok()?;
    if hwnd == 0 {
        return None;
    }
    // (a click on it leaves the keyboard with the program: Undo goes there)
    rf_win::cliphist::make_no_activate(hwnd);
    Some((handle, hwnd))
}

fn close(cx: &mut App) {
    let Some((handle, hwnd)) = cx.try_global::<Win>().map(|w| (w.handle, w.hwnd)) else { return };
    rf_win::dock::panel::hide(hwnd);
    let _ = handle.update(cx, |v, _, cx| {
        v.0 = None;
        cx.notify();
    });
}

fn press(what: Press, cx: &mut App) {
    match what {
        Press::Undo => {
            close(cx);
            cx.background_spawn(async { engine::undo() }).detach();
        }
        Press::HowToFix => show(
            Message {
                text: tr("شغّل البرنامج ده من غير أدمن", "Open that app without admin rights").into(),
                under: Some(tr("Windows مش بيسمح لبرنامج عادي يكتب في برنامج أدمن.", "Windows does not let a normal app type into an admin one.").into()),
                good: false,
                press: None,
            },
            cx,
        ),
    }
}

impl Render for Toast {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        let Some(m) = &self.0 else { return div().size_full().into_any_element() };
        let (icon, ink) = if m.good { (L::Check, p.accent) } else { (L::Info, p.text_secondary) };
        h_flex()
            .id("typing-toast")
            .size_full()
            .px_4()
            .gap_3()
            .items_center()
            .rounded(px(10.))
            .bg(p.card_bg.opacity(1.))
            .border_1()
            .border_color(p.border)
            .text_color(p.text)
            .child(Icon::new(icon).size(px(18.)).flex_shrink_0().text_color(ink))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(para(m.text.clone())))
                    .children(m.under.clone().map(|u| div().text_xs().text_color(p.text_secondary).child(para(u)))),
            )
            .when_some(m.press, |d, what| {
                d.child(
                    div()
                        .id("typing-toast-press")
                        .flex_shrink_0()
                        .min_h(px(32.))
                        .px_3()
                        .flex()
                        .items_center()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|s| s.bg(p.hover))
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.accent)
                        .child(para(match what {
                            Press::Undo => tr("تراجع", "Undo"),
                            Press::HowToFix => tr("شوف الحل", "How to fix"),
                        }))
                        .on_click(move |_, _, cx| cx.defer(move |cx| press(what, cx))),
                )
            })
            .into_any_element()
    }
}
