//! The recording that runs now and its bar: a small window above everything that says so, counts, pauses and ends. The recording belongs
//! to the program, not to the page: the page's tab can be closed and the bar stays.

use std::time::Duration;

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::*;
use qamra_capture::recorder::{Options, Recorder};
use qamra_capture::steps::{Session, Store};
use rf_core::desktop::geom::Rect;
use rf_core::qamra::{Page, arabic, tr};

use super::super::cleaning::parts::{Look, button};
use super::counted;
use crate::theme::Palette;
use crate::qamra::text::para;

/// What the page watches.
#[derive(Default)]
pub struct Rec {
    running: Option<Running>,
    /// The bar was asked to end it and the last clicks are being written.
    pub ending: bool,
    /// The recording that has just ended, for the page to open.
    pub finished: Option<String>,
    pub error: Option<String>,
}

impl Global for Rec {}

struct Running {
    recorder: Recorder,
    bar: Option<WindowHandle<Bar>>,
    /// The window it was started from.
    from: AnyWindowHandle,
}

pub struct Now {
    pub steps: usize,
    pub time: String,
    pub paused: bool,
}

pub fn now(cx: &App) -> Option<Now> {
    let r = &cx.try_global::<Rec>()?.running.as_ref()?.recorder;
    let s = r.elapsed().as_secs();
    let time = if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) };
    Some(Now { steps: r.steps(), time, paused: r.paused() })
}

/// Starts recording, or goes on with `resume`. The window goes out of the way; the answer comes when the recorder runs.
pub fn start(store: Store, ignored: Vec<String>, resume: Option<Session>, window: &mut Window, cx: &mut App) -> Task<anyhow::Result<()>> {
    let from = window.window_handle();
    window.minimize_window();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let options = Options { ignored, arabic: arabic(), now };
    cx.spawn(async move |cx| {
        // (first, so that no click is recorded without the sign that it is)
        let bar = cx.update(open_bar);
        let made = match &bar {
            Some(_) => cx.background_executor().spawn(async move { Recorder::start(store, options, resume) }).await,
            None => Err(anyhow::anyhow!("the recorder's bar could not be shown")),
        };
        cx.update(|cx| match made {
            Ok(recorder) => {
                if let Some((_, hwnd)) = &bar {
                    recorder.set_bar(*hwnd);
                }
                let rec = cx.default_global::<Rec>();
                rec.running = Some(Running { recorder, bar: bar.map(|b| b.0), from });
                (rec.error, rec.finished, rec.ending) = (None, None, false);
                Ok(())
            }
            Err(e) => {
                if let Some((h, _)) = bar {
                    let _ = h.update(cx, |_, w, _| w.remove_window());
                }
                let _ = from.update(cx, |_, w, _| w.activate_window());
                Err(e)
            }
        })
    })
}

pub fn pause(on: bool, cx: &mut App) {
    if let Some(r) = &cx.default_global::<Rec>().running {
        r.recorder.pause(on);
    }
}

pub fn finish(cx: &mut App) {
    let rec = cx.default_global::<Rec>();
    let Some(Running { recorder, bar, from }) = rec.running.take() else { return };
    rec.ending = true;
    cx.spawn(async move |cx| {
        let done = cx.background_executor().spawn(async move { recorder.finish() }).await;
        cx.update(|cx| {
            if let Some(h) = bar {
                let _ = h.update(cx, |_, w, _| w.remove_window());
            }
            let rec = cx.default_global::<Rec>();
            rec.ending = false;
            match done {
                Ok(s) => rec.finished = Some(s.id),
                Err(e) => {
                    log::warn!("steps: {e:#}");
                    rec.error = Some(tr("التسجيل وقف فجأة. الخطوات اللي اتحفظت موجودة تحت.", "The recording stopped suddenly. The steps that were saved are below.").into());
                }
            }
            // (the window may have been closed meanwhile: the page is then asked for as a second start asks for one)
            if from.update(cx, |_, w, _| w.activate_window()).is_err()
                && let Ok(exe) = std::env::current_exe()
                && let Err(e) = std::process::Command::new(exe).arg(format!("rustyfiles:qamra-{}", Page::Steps.id())).spawn()
            {
                log::warn!("steps: {e}");
            }
        });
    })
    .detach();
}

const SIZE: (f32, f32) = (460., 64.);

fn open_bar(cx: &mut App) -> Option<(WindowHandle<Bar>, isize)> {
    let monitors = rf_win::desktop::monitors::list();
    let at = rf_win::snip::place::cursor().unwrap_or_default();
    let on = |r: &Rect| at.0 >= r.left && at.0 < r.right && at.1 >= r.top && at.1 < r.bottom;
    let m = monitors.iter().find(|m| on(&m.rect)).or(monitors.first())?;
    let scale = m.dpi as f32 / 96.;
    let (w, h) = ((SIZE.0 * scale) as i32, (SIZE.1 * scale) as i32);
    let (left, top) = ((m.work.left + m.work.right - w) / 2, m.work.bottom - h - (16. * scale) as i32);
    let rect = Rect { left, top, right: left + w, bottom: top + h };
    let display = cx.displays().into_iter().find(|d| {
        let b = d.bounds();
        crate::shell::cover::is_same_display((f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height)), m)
    });
    let (x, y, lw, lh) = crate::shell::cover::logical_bounds(rect, scale);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(x), px(y)), size(px(lw), px(lh))))),
        display_id: display.map(|d| d.id()),
        titlebar: None,
        focus: false,
        show: false,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Opaque,
        ..Default::default()
    };
    let handle = cx.open_window_sync(options, |_, cx| cx.new(|cx| Bar::new(rect, cx))).inspect_err(|e| log::warn!("steps: the bar: {e:#}")).ok()?;
    let hwnd = handle.update(cx, |_, w, _| crate::look::window::hwnd_of(w)).ok()?;
    // (from the message loop: the snip's notice is shown the same way)
    cx.spawn(async move |_| {
        rf_win::snip::place::prepare_small(hwnd);
        crate::glass::keep_out_of_capture(hwnd);
        if !rf_win::snip::place::place_small(hwnd, rect) {
            log::warn!("steps: Windows refused to place the bar");
        }
    })
    .detach();
    Some((handle, hwnd))
}

struct Bar {
    rect: Rect,
    /// Where the pointer and the bar were when it was taken by its handle.
    held: Option<((i32, i32), Rect)>,
    failed: bool,
    _tick: Task<()>,
}

impl Bar {
    fn new(rect: Rect, cx: &mut Context<Self>) -> Bar {
        let tick = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(300)).await;
                let alive = this.update(cx, |v: &mut Bar, cx| {
                    // (touched, so that the page counts with it)
                    let rec = cx.default_global::<Rec>();
                    if let Some(e) = rec.running.as_ref().and_then(|r| r.recorder.take_error()) {
                        log::warn!("steps: {e}");
                        v.failed = true;
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        Bar { rect, held: None, failed: false, _tick: tick }
    }
}

impl Render for Bar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        let now = now(cx);
        let ending = cx.try_global::<Rec>().is_some_and(|r| r.ending);
        let paused = now.as_ref().is_some_and(|n| n.paused);
        let running = now.is_some();
        let (a, b) = match &now {
            _ if self.failed => (tr("ما عرفناش نحفظ خطوة", "A step could not be saved"), tr("ممكن المساحة خلصت. الخطوات اللي قبلها محفوظة.", "The disk may be full. The steps before it are saved.").to_string()),
            Some(n) => (if n.paused { tr("التسجيل واقف مؤقتًا", "Recording is paused") } else { tr("بنسجّل خطواتك", "Recording your steps") }, format!("{} {} {}", counted(n.steps), tr("في", "in"), n.time)),
            None if ending => (tr("بنحفظ الخطوات", "Saving the steps"), String::new()),
            None => (tr("بنبدأ التسجيل", "Starting"), String::new()),
        };
        let ink = if paused || !running { p.text_secondary } else { p.danger };
        h_flex()
            .size_full()
            .px_3()
            .gap_3()
            .items_center()
            .bg(p.content_bg)
            .text_color(p.text)
            .border_2()
            .border_color(ink)
            .child(
                div()
                    .id("rec-move")
                    .cursor_grab()
                    .child(Icon::new(L::GripVertical).size(px(16.)).text_color(p.text_tertiary))
                    .on_mouse_down(MouseButton::Left, cx.listener(|v, _, _, _| v.held = rf_win::snip::place::cursor().map(|c| (c, v.rect)))),
            )
            .on_mouse_move(cx.listener(|v, ev: &MouseMoveEvent, window, _| {
                if ev.pressed_button != Some(MouseButton::Left) {
                    v.held = None;
                }
                let (Some((from, r)), Some(at)) = (v.held, rf_win::snip::place::cursor()) else { return };
                let (dx, dy) = (at.0 - from.0, at.1 - from.1);
                v.rect = Rect { left: r.left + dx, top: r.top + dy, right: r.right + dx, bottom: r.bottom + dy };
                rf_win::snip::place::place_small(crate::look::window::hwnd_of(window), v.rect);
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|v, _, _, _| v.held = None))
            .child(Icon::new(if paused { L::Pause } else { L::CircleDot }).size(px(18.)).text_color(ink))
            .child(v_flex().flex_1().min_w_0().child(div().text_sm().font_weight(FontWeight::SEMIBOLD).truncate().child(para(a))).child(div().text_xs().text_color(p.text_secondary).truncate().child(para(b))))
            .children(running.then(|| {
                let label = if paused { tr("كمّل", "Resume") } else { tr("وقّف مؤقتًا", "Pause") };
                button("rec-pause", label, Look::Plain, true, &p).on_click(cx.listener(move |_, _, _, cx| {
                    pause(!paused, cx);
                    cx.notify();
                }))
            }))
            .children(running.then(|| button("rec-finish", tr("خلّص", "Finish"), Look::Primary, true, &p).on_click(|_, _, cx| finish(cx))))
    }
}
