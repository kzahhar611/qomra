//! The update notice (SC-93): what is new and how large it is, and what the user wants with it. Nothing is downloaded or installed
//! without a click (`installer`).

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use qamra_update::Release;
use rf_core::qamra::{arabic, tr};

use super::cleaning::fill;
use super::cleaning::parts::{Look, button, sub, title};
use super::text::para;
use crate::installer::{self, State};
use crate::settings::Settings;
use crate::theme::{self, Palette};

/// Where the releases are read by a person.
pub const RELEASES: &str = "https://github.com/kzahhar611/qomra/releases";

/// "24": whole megabytes, one at least.
fn mb(bytes: u64) -> String {
    bytes.div_ceil(1 << 20).max(1).to_string()
}

fn named(text: &str, r: &Release) -> String {
    fill(text, &[("{v}", &r.version), ("{now}", installer::VERSION), ("{mb}", &mb(r.size))])
}

/// A copy in a folder of its own is replaced by hand: the setup would install another one beside it.
fn portable() -> bool {
    rf_win::portable::data_dir().is_some()
}

fn open_releases() {
    std::thread::spawn(|| {
        let _ = rf_win::shell::open(std::path::Path::new(RELEASES));
    });
}

fn icon_and(icon: L, ink: Hsla, words: Div) -> Div {
    h_flex().gap_3().items_start().child(Icon::new(icon).size(px(20.)).mt(px(3.)).flex_shrink_0().text_color(ink)).child(words.flex_1().min_w_0())
}

fn told(a: String, b: String, p: &Palette) -> Div {
    v_flex().gap_1().child(title(a, p)).child(sub(b, p))
}

fn notes(r: &Release, max: usize, p: &Palette) -> Option<Div> {
    let lines = r.notes.in_language(arabic());
    (!lines.is_empty()).then(|| {
        v_flex()
            .gap_1()
            .pt_1()
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(para(tr("الجديد", "What is new"))))
            .children(lines.iter().take(max).map(|l| {
                h_flex().gap_2().items_start().text_sm().text_color(p.text_secondary).child(div().flex_shrink_0().child("•")).child(div().flex_1().min_w_0().child(para(l.clone())))
            }))
            .when(lines.len() > max, |d| {
                d.child(button("upd-all-notes", tr("كل الجديد", "All that is new"), Look::Link, true, p).min_h(px(28.)).px_0().justify_start().on_click(|_, _, _| open_releases()))
            })
    })
}

fn bar(part: f32, p: &Palette) -> Div {
    div().w_full().h(px(4.)).rounded_full().bg(p.pressed).child(div().h_full().rounded_full().bg(p.accent).w(relative(part.clamp(0., 1.))))
}

/// The version's words and buttons in every state that is about one. `quiet` leaves out what only the floating notice offers.
fn body(state: &State, floating: bool, p: &Palette, cx: &App) -> Option<Div> {
    let go = |id: &'static str, look: Look, label: String| {
        button(id, label, look, true, p).on_click(|_, _, cx| {
            if portable() {
                open_releases();
            } else {
                installer::run_and_redraw(cx, installer::download);
            }
        })
    };
    let row = || h_flex().gap_2().items_center().flex_wrap();
    let later = |r: &Release| {
        let v = r.version.clone();
        button("upd-later", tr("فكرني بعدين", "Remind me later"), Look::Plain, true, p).on_click(move |_, window, _| {
            installer::later(&v);
            window.refresh();
        })
    };
    Some(match state {
        State::Available(r) => {
            let v = r.version.clone();
            let download = if portable() { tr("افتح صفحة التحميل", "Open the download page") } else { tr("نزّل التحديث", "Download update") };
            v_flex()
                .gap_3()
                .child(icon_and(L::Download, p.accent, told(named(tr("فيه إصدار جديد: قمرة {v}", "New version: Qomra {v}"), r), named(tr("عندك {now}. حجم التحديث {mb} ميجا.", "You have {now}. The update is {mb} MB."), r), p).children(notes(r, if floating { 4 } else { 12 }, p))))
                .child(row().child(go("upd-get", Look::Primary, download.to_string())).when(floating, |d| {
                    d.child(later(r)).child(button("upd-skip", named(tr("تجاهل {v}", "Skip {v}"), r), Look::Link, true, p).on_click(move |_, window, _| {
                        installer::skip(&v);
                        window.refresh();
                    }))
                }))
        }
        State::Downloading(r, done) => v_flex()
            .gap_3()
            .child(icon_and(L::Download, p.accent, told(named(tr("بننزّل قمرة {v}", "Downloading Qomra {v}"), r), tr("تقدر تكمّل شغلك.", "You can keep working.").into(), p)))
            .child(bar(*done as f32 / r.size.max(1) as f32, p))
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(sub(fill(tr("{a} من {b} ميجا", "{a} of {b} MB"), &[("{a}", &(done >> 20).to_string()), ("{b}", &mb(r.size))]), p))
                    .child(div().flex_1())
                    .child(button("upd-cancel", tr("إلغاء", "Cancel"), Look::Plain, true, p).on_click(|_, _, _| installer::cancel_download())),
            ),
        State::Ready(r) => {
            let busy = installer::operations_run(cx);
            v_flex()
                .gap_3()
                .child(icon_and(
                    L::CircleCheck,
                    p.accent,
                    told(
                        named(tr("قمرة {v} جاهزة للتثبيت", "Qomra {v} is ready to install"), r),
                        tr("قمرة هتقفل وتفتح تاني. العمليات الشغالة لازم تخلص الأول.", "Qomra will close and reopen. Running operations must finish first.").into(),
                        p,
                    ),
                ))
                // (the file's fingerprint is what was checked: the program has no signature yet, and none is claimed)
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .text_sm()
                        .child(Icon::new(L::ShieldCheck).size(px(16.)).flex_shrink_0().text_color(p.accent))
                        .child(div().flex_1().min_w_0().child(para(tr("بصمة الملف سليمة: هو نفس الملف اللي قمرة نشرته", "The file's fingerprint matches the one Qomra published"))))
                        .child(super::cleaning::parts::badge(tr("اتفحص", "Verified"), false, p)),
                )
                .child(
                    row()
                        .child(button("upd-install", tr("ثبّت وأعد فتح قمرة", "Install and reopen"), Look::Primary, !busy, p).when(!busy, |d| d.on_click(|_, _, cx| installer::install(cx))))
                        .when(floating, |d| d.child(later(r))),
                )
        }
        State::Mismatch(r) => v_flex()
            .gap_3()
            .child(icon_and(
                L::TriangleAlert,
                p.danger,
                told(
                    tr("وقفنا التحديث", "We stopped the update").into(),
                    named(tr("بصمة الملف مش مطابقة، فمسحناه. قمرة {now} شغالة عادي.", "The file's fingerprint did not match, so we deleted it. Qomra {now} works as usual."), r),
                    p,
                ),
            ))
            .child(row().child(go("upd-again", Look::Primary, tr("نزّله تاني", "Download again").into())).when(floating, |d| d.child(later(r)))),
        State::NotDone(r, why) => v_flex()
            .gap_3()
            .child(icon_and(L::TriangleAlert, p.danger, told(named(tr("التحديث لقمرة {v} ما كملش", "The update to Qomra {v} did not finish"), r), why.clone(), p)))
            .child(row().child(go("upd-again", Look::Primary, tr("نزّله تاني", "Download again").into())).when(floating, |d| d.child(later(r)))),
        State::Idle | State::Checking | State::NoRelease | State::UpToDate | State::Failed(_) => return None,
    })
}

/// The card at the bottom of the files window. Not in an Open / Save dialog, and not for a version that was skipped or put off.
pub fn notice(p: &Palette, picker: bool, cx: &App) -> Option<AnyElement> {
    if picker {
        return None;
    }
    let state = installer::state();
    let version = match &state {
        State::Available(r) | State::Downloading(r, _) | State::Ready(r) | State::Mismatch(r) | State::NotDone(r, _) => r.version.clone(),
        _ => return None,
    };
    // (a running download is shown whatever was said before)
    if !matches!(state, State::Downloading(..)) && !installer::may_tell(&version) {
        return None;
    }
    let inner = body(&state, true, p, cx)?;
    let card = inner
        .id("update-notice")
        .w(px(440.))
        .max_w_full()
        .p_4()
        .text_color(p.text)
        .rounded(theme::RADIUS)
        .bg(p.card_bg)
        .border_1()
        .border_color(p.border)
        .shadow_lg()
        // the pointer on the card is not on the row under it
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
    let card = if crate::settings::animations() {
        let in_ = Animation::new(std::time::Duration::from_millis(260)).with_easing(ease_out_quint());
        card.with_animation(ElementId::Name(format!("update-in-{version}").into()), in_, |el, t| el.opacity(t).mb(px(-12. * (1. - t)))).into_any_element()
    } else {
        card.into_any_element()
    };
    // (at the end of the line of reading, clear of the list's names)
    Some(div().absolute().bottom(px(44.)).left_0().right_0().px_4().flex().justify_end().child(card).into_any_element())
}

/// "النهارده 3:42", or the day.
fn when(ms: i64) -> Option<String> {
    use chrono::TimeZone as _;
    let t = chrono::Local.timestamp_millis_opt(ms).single().filter(|_| ms > 0)?;
    let clock = t.format("%-I:%M").to_string();
    Some(if t.date_naive() == chrono::Local::now().date_naive() {
        fill(tr("آخر فحص النهارده {t}.", "Last checked today at {t}."), &[("{t}", &clock)])
    } else {
        fill(tr("آخر فحص {d}.", "Last checked on {d}."), &[("{d}", &t.format("%Y-%m-%d").to_string())])
    })
}

/// Settings, About: the state of updates and the daily question.
pub fn cards(p: &Palette, cx: &App) -> Vec<AnyElement> {
    let state = installer::state();
    let frame = || v_flex().w_full().p_4().gap_3().rounded(theme::RADIUS).bg(p.hover).border_1().border_color(p.border).text_color(p.text);
    let inner = body(&state, false, p, cx).unwrap_or_else(|| {
        let last = when(installer::memory().answered_ms).unwrap_or_default();
        let now = fill(tr("قمرة {v}.", "Qomra {v}."), &[("{v}", installer::VERSION)]);
        let (icon, a, b) = match &state {
            State::Checking => (L::RefreshCw, tr("بنشوف لو فيه إصدار جديد", "Looking for a new version"), now),
            State::UpToDate => (L::CircleCheck, tr("عندك آخر إصدار", "You have the latest version"), format!("{now} {last}")),
            State::NoRelease => (L::CircleCheck, tr("لسه مفيش إصدار منشور", "No release yet"), format!("{now} {last}")),
            State::Failed(why) => (L::TriangleAlert, tr("ما قدرناش نفحص التحديثات", "We could not check for updates"), why.clone()),
            _ => (L::RefreshCw, tr("التحديثات", "Updates"), format!("{now} {last}")),
        };
        let checking = matches!(state, State::Checking);
        h_flex()
            .gap_3()
            .items_center()
            .child(icon_and(icon, p.text_secondary, told(a.into(), b, p)).flex_1().min_w_0())
            .child(button("upd-check", tr("افحص دلوقتي", "Check now"), Look::Plain, !checking, p).when(!checking, |d| d.on_click(|_, _, cx| installer::run_and_redraw(cx, installer::check))))
    });
    let on = cx.global::<Settings>().auto_update;
    vec![
        frame().child(inner).into_any_element(),
        crate::settings_view::card(
            p,
            L::Clock,
            tr("افحص التحديثات مرة كل يوم", "Check for updates once a day"),
            Some(tr("هنعرّفك بس. مفيش حاجة بتتثبت لوحدها.", "We only tell you. Nothing installs by itself.")),
            crate::settings_view::sw("auto-upd", p, on, |s, v| s.auto_update = v),
        ),
    ]
}

/// The download at the top of the Status Center.
pub fn row(p: &Palette, cx: &App) -> Option<AnyElement> {
    let state = installer::state();
    if !matches!(state, State::Downloading(..) | State::Ready(_)) {
        return None;
    }
    let inner = body(&state, false, p, cx)?;
    Some(div().mx_1().mb_1().px_3().py_2p5().rounded(theme::RADIUS_SM).bg(p.selection).border_1().border_color(p.accent).child(inner).into_any_element())
}
