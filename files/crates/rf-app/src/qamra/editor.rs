//! The screenshot editor's page (SC-70, SC-71): take a picture, or open or paste one; mark it; copy it, save it as a picture or a PDF, or
//! keep a copy whose marks can be changed later. The document and the drawing are in `qamra-capture`.
//!
//! A picture can also be sent here from the notice of any snip ([`send_to_editor`]): that notice may belong to another process (the
//! Dock, `--snip`), so the picture goes through a folder of ours and the page is asked for the way a second start asks for one.

pub(super) mod canvas;

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use gpui_kit::assets::IconName as L;
use gpui_kit::component::input::InputState;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use qamra_capture::doc::{Document, Picture};
use qamra_capture::{file, pdf};
use rf_core::history::Location;
use rf_core::qamra::{Page, arabic, tr};
use rf_win::snip::model::Mode;

use super::cleaning::parts::{Look, button, card, head, page, row, sub, title, words};
use crate::folder_view::{FolderEvent, FolderView};
use crate::prompt;
use crate::theme::{self, Palette};
use crate::qamra::text::para;
use canvas::{Canvas, CanvasEvent, Tool};

/// An edit that was not saved when its page went, for the next time the page opens in this run of the program.
static LEFT: Mutex<Option<Document>> = Mutex::new(None);

fn leave(doc: Document) {
    *LEFT.lock().unwrap_or_else(|p| p.into_inner()) = Some(doc);
}

pub(super) fn view(folder: WeakEntity<FolderView>, window: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|cx| {
        // (a picture sent by a snip's notice brings this window to the front: that is when to look)
        let watch = cx.observe_window_activation(window, |v: &mut EditorView, w, cx| {
            if w.is_window_active() {
                v.look_in_inbox(cx);
            }
        });
        let mut v = EditorView { folder, state: State::Start, mode: Mode::Region, wait: false, taking: false, note: None, waiting: None, _subs: vec![watch] };
        if let Some(doc) = LEFT.lock().unwrap_or_else(|p| p.into_inner()).take() {
            v.edit(doc, false, cx);
            v.note = Some(tr("رجّعنا تعديلك اللي ما اتحفظش.", "Your unsaved edit is back.").into());
        }
        v.look_in_inbox(cx);
        v
    })
    .into()
}

// ---- the inbox

fn inbox() -> Option<PathBuf> {
    crate::settings::local_data_dir().map(|d| d.join("qamra-capture").join("inbox"))
}

/// Puts a snip's picture where the page looks and opens the page. Blocks: for a worker.
pub fn send_to_editor(png: &[u8]) -> anyhow::Result<()> {
    let dir = inbox().ok_or_else(|| anyhow::anyhow!("no data folder"))?;
    file::write_new(&dir, "capture", "png", png)?;
    std::process::Command::new(std::env::current_exe()?).arg(format!("rustyfiles:qamra-{}", Page::Editor.id())).spawn()?;
    Ok(())
}

/// The newest picture of the inbox. All of them are deleted: one is wanted, once.
fn take_from_inbox() -> Option<Picture> {
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(inbox()?)
        .ok()?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "png"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort();
    let newest = files.pop()?;
    let got = std::fs::read(&newest.1).ok().and_then(|b| file::read_picture(&b).ok());
    files.push(newest);
    for (_, f) in files {
        let _ = std::fs::remove_file(f);
    }
    got
}

// ---- pictures from outside

pub(super) enum Opened {
    Picture(Picture),
    Project(Document),
}

fn read(path: &Path) -> anyhow::Result<Opened> {
    anyhow::ensure!(std::fs::metadata(path)?.len() < 1 << 30, "the file is too large");
    let bytes = std::fs::read(path)?;
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case(file::PROJECT_EXT)) { file::read_project(&bytes).map(Opened::Project) } else { file::read_picture(&bytes).map(Opened::Picture) }
}

/// Asks for a picture file (with `projects`, an editable capture too) and reads it.
pub(super) fn pick_picture<V: 'static>(projects: bool, cx: &mut Context<V>, then: impl FnOnce(&mut V, anyhow::Result<Opened>, &mut Context<V>) + 'static) {
    let (tx, rx) = futures::channel::oneshot::channel();
    let title = tr("اختار صورة", "Choose a picture");
    let kind = tr("صور", "Pictures");
    rf_win::sta::run(move |owner| {
        let filter = if projects { "*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.gif;*.qshot" } else { "*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.gif" };
        let _ = tx.send(rf_win::dialogs::pick(owner, title, rf_win::dialogs::Pick::File { filters: &[(kind, filter)] }));
    });
    cx.spawn(async move |this, cx| {
        let Ok(Some(path)) = rx.await else { return };
        let got = cx.background_executor().spawn(async move { read(&path) }).await;
        let _ = this.update(cx, |v, cx| then(v, got, cx));
    })
    .detach();
}

/// The picture on the clipboard, if there is one.
pub(super) fn pasted<V: 'static>(cx: &mut Context<V>, then: impl FnOnce(&mut V, Option<Picture>, &mut Context<V>) + 'static) {
    let (tx, rx) = futures::channel::oneshot::channel();
    rf_win::sta::run_clipboard(move |owner| {
        let _ = tx.send(match rf_win::clipboard::get_content(owner) {
            Ok(Some(rf_win::clipboard::Content::Png(b))) => file::read_picture(&b).ok(),
            Ok(Some(rf_win::clipboard::Content::Rgba { w, h, rgba })) => Picture::new(w, h, rgba),
            _ => None,
        });
    });
    cx.spawn(async move |this, cx| {
        let got = rx.await.ok().flatten();
        let _ = this.update(cx, |v, cx| then(v, got, cx));
    })
    .detach();
}

/// Takes a picture of the screen: this window goes out of the way first and comes back with the answer (`Ok(None)`: cancelled).
pub(super) fn capture<V: 'static>(mode: Mode, wait: bool, window: &mut Window, cx: &mut Context<V>, then: impl FnOnce(&mut V, Result<Option<Picture>, String>, &mut Context<V>) + 'static) {
    let handle = window.window_handle();
    window.minimize_window();
    cx.spawn(async move |this, cx| {
        // (the time the window takes to go)
        cx.background_executor().timer(if wait { Duration::from_secs(3) } else { Duration::from_millis(400) }).await;
        let (tx, rx) = futures::channel::oneshot::channel();
        #[cfg(windows)]
        cx.update(|cx| {
            crate::snip::start_for(
                mode,
                move |r, _| {
                    let _ = tx.send(r);
                },
                cx,
            )
        });
        #[cfg(not(windows))]
        {
            let _ = mode;
            let _: Result<_, Result<Option<std::sync::Arc<Vec<u8>>>, String>> = tx.send(Err("the screen is captured on Windows only".into()));
        }
        let got = match rx.await.unwrap_or_else(|_| Err("the snip gave no answer".into())) {
            Ok(Some(png)) => cx.background_executor().spawn(async move { file::read_picture(&png).map(Some).map_err(|e| e.to_string()) }).await,
            Ok(None) => Ok(None),
            Err(e) => Err(e),
        };
        let _ = handle.update(cx, |_, w, _| w.activate_window());
        let _ = this.update(cx, |v, cx| then(v, got, cx));
    })
    .detach();
}

/// Whether the picture is black from edge to edge: what Windows gives for a window that blocks capture.
fn all_black(p: &Picture) -> bool {
    p.rgba.chunks_exact(4).all(|c| c[0] < 3 && c[1] < 3 && c[2] < 3)
}

// ---- the page

enum State {
    Start,
    /// The program blocks capture itself.
    Blocked,
    Editing(Entity<Canvas>, Subscription),
    Export(Entity<Canvas>, Subscription, Export),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Png,
    Jpg,
    Pdf,
    Editable,
}

struct Export {
    kind: Kind,
    name: Entity<InputState>,
    busy: bool,
    failed: bool,
}

struct EditorView {
    folder: WeakEntity<FolderView>,
    state: State,
    mode: Mode,
    wait: bool,
    taking: bool,
    note: Option<SharedString>,
    /// A picture that came while another was being edited.
    waiting: Option<Picture>,
    _subs: Vec<Subscription>,
}

impl EditorView {
    fn edit(&mut self, doc: Document, saved: bool, cx: &mut Context<Self>) {
        let c = cx.new(|cx| {
            let mut c = Canvas::new(doc, cx);
            c.draft = true;
            if !saved {
                c.never_saved();
            }
            c
        });
        let s = cx.subscribe(&c, |v: &mut Self, _, ev: &CanvasEvent, cx| match ev {
            CanvasEvent::Save => v.ask_export(cx),
        });
        self.note = None;
        self.state = State::Editing(c, s);
        cx.notify();
    }

    fn canvas(&self) -> Option<&Entity<Canvas>> {
        match &self.state {
            State::Editing(c, _) | State::Export(c, ..) => Some(c),
            _ => None,
        }
    }

    fn look_in_inbox(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let Some(p) = cx.background_executor().spawn(async { take_from_inbox() }).await else { return };
            let _ = this.update(cx, |v, cx| {
                if v.canvas().is_some_and(|c| c.read(cx).changed()) {
                    v.waiting = Some(p);
                    cx.notify();
                } else {
                    v.edit(Document::new(p), false, cx);
                }
            });
        })
        .detach();
    }

    fn take(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.taking {
            return;
        }
        self.taking = true;
        self.note = None;
        let mode = self.mode;
        capture(mode, self.wait, window, cx, move |v: &mut Self, got, cx| {
            v.taking = false;
            match got {
                Ok(Some(p)) if mode == Mode::Window && all_black(&p) => v.state = State::Blocked,
                Ok(Some(p)) => v.edit(Document::new(p), false, cx),
                Ok(None) => {}
                Err(e) => {
                    log::warn!("editor: {e}");
                    v.note = Some(tr("ما عرفناش ناخد اللقطة. جرّب تاني.", "The capture did not work. Try again.").into());
                }
            }
            cx.notify();
        });
        cx.notify();
    }

    fn open_file(&mut self, cx: &mut Context<Self>) {
        pick_picture(true, cx, Self::opened);
    }

    fn opened(&mut self, got: anyhow::Result<Opened>, cx: &mut Context<Self>) {
        match got {
            // (a file that is there already: closing it without a change loses nothing)
            Ok(Opened::Picture(p)) => self.edit(Document::new(p), true, cx),
            Ok(Opened::Project(d)) => self.edit(d, true, cx),
            Err(e) => {
                log::warn!("editor: {e:#}");
                self.note = Some(tr("ما عرفناش نفتح الملف ده.", "This file could not be opened.").into());
                cx.notify();
            }
        }
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        pasted(cx, |v: &mut Self, p, cx| match p {
            Some(p) => v.edit(Document::new(p), false, cx),
            None => {
                v.note = Some(tr("مفيش صورة منسوخة.", "There is no copied picture.").into());
                cx.notify();
            }
        });
    }

    /// Runs `then` at once, or after the user said that the unsaved edit may go.
    fn unless_unsaved(&mut self, window: &mut Window, cx: &mut Context<Self>, then: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) {
        let Some(c) = self.canvas().filter(|c| c.read(cx).changed()).cloned() else { return then(self, window, cx) };
        let me = cx.weak_entity();
        prompt::show(
            tr("تسيب اللقطة من غير حفظ؟", "Leave without saving?"),
            Some(tr("التعديلات اللي عملتها هتضيع.", "Your changes will be lost.").into()),
            None,
            vec![
                prompt::Button::new(tr("سيبها", "Leave"), prompt::Kind::Danger, move |_, w, cx| {
                    c.update(cx, |c, _| c.draft = false);
                    let _ = me.update(cx, |v, cx| then(v, w, cx));
                    Ok(())
                }),
                prompt::Button::new(tr("كمّل تعديل", "Keep editing"), prompt::Kind::Primary, |_, _, _| Ok(())),
            ],
            window,
            cx,
        );
    }

    fn start_over(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.state = State::Start;
        self.note = None;
        cx.notify();
    }

    // ---- saving

    fn ask_export(&mut self, cx: &mut Context<Self>) {
        // (an input needs its window)
        let me = cx.weak_entity();
        let Some(window) = cx.active_window() else { return };
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, w, cx| me.update(cx, |v, cx| v.open_export(w, cx)));
        });
    }

    fn open_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let State::Editing(c, _) = &self.state else { return };
        let c = c.clone();
        let t = rf_win::snip::save::local_time();
        let name = format!("{} {:04}-{:02}-{:02} {:02}.{:02}.{:02}", tr("لقطة", "Capture"), t.year, t.month, t.day, t.hour, t.minute, t.second);
        let name = cx.new(|cx| InputState::new(window, cx).default_value(name));
        let sub = cx.subscribe(&c, |_: &mut Self, _, _: &CanvasEvent, _| {});
        self.note = None;
        self.state = State::Export(c, sub, Export { kind: Kind::Png, name, busy: false, failed: false });
        cx.notify();
    }

    fn back_to_picture(&mut self, cx: &mut Context<Self>) {
        let State::Export(c, ..) = &self.state else { return };
        let c = c.clone();
        let s = cx.subscribe(&c, |v: &mut Self, _, ev: &CanvasEvent, cx| match ev {
            CanvasEvent::Save => v.ask_export(cx),
        });
        self.state = State::Editing(c, s);
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let State::Export(c, _, e) = &mut self.state else { return };
        if e.busy {
            return;
        }
        e.busy = true;
        e.failed = false;
        let kind = e.kind;
        let name = file::safe_name(&e.name.read(cx).value(), tr("لقطة", "Capture"));
        let doc = c.read(cx).document().clone();
        let ar = arabic();
        let saved = cx.background_spawn(async move {
            let dir = rf_win::known::KnownFolder::Pictures.path().ok_or_else(|| anyhow::anyhow!("no Pictures folder"))?;
            let finished = || qamra_capture::render::draw(&doc);
            let (ext, bytes) = match kind {
                Kind::Png => ("png", file::png(&finished()?)?),
                Kind::Jpg => ("jpg", file::jpeg(&finished()?, 90)?),
                Kind::Pdf => ("pdf", pdf::one_picture(&finished()?, &name, ar)?),
                Kind::Editable => (file::PROJECT_EXT, file::project(&doc)?),
            };
            anyhow::Ok(file::write_new(&dir, &name, ext, &bytes)?)
        });
        cx.spawn(async move |this, cx| {
            let r = saved.await;
            let _ = this.update(cx, |v, cx| {
                match r {
                    Ok(path) => {
                        if let Some(c) = v.canvas() {
                            c.update(cx, |c, _| c.mark_saved());
                        }
                        v.back_to_picture(cx);
                        v.note = Some(super::cleaning::fill(tr("{f} اتحفظت في الصور.", "{f} was saved in Pictures."), &[("{f}", &path.file_name().unwrap_or_default().to_string_lossy())]).into());
                    }
                    Err(err) => {
                        log::warn!("editor: save: {err:#}");
                        if let State::Export(_, _, e) = &mut v.state {
                            e.busy = false;
                            e.failed = true;
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ---- drawing

    fn tabs(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        tabs(Page::Editor, p, cx.listener(|v: &mut Self, _: &ClickEvent, _, cx| {
            super::window::go(&v.folder, FolderEvent::OpenInFrontTab(Location::Qomra(Page::Steps)), cx);
        }))
    }

    fn start(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let kinds = [
            (Mode::Region, L::SquareDashedMousePointer, tr("جزء من الشاشة", "Part of the screen"), tr("حدده بالماوس", "Select it with the mouse")),
            (Mode::Window, L::AppWindow, tr("نافذة", "A window"), tr("من غير اللي وراها", "Without what is behind it")),
            (Mode::Screen, L::Monitor, tr("الشاشة كلها", "The whole screen"), tr("لو عندك أكتر من شاشة، دوس على اللي عايزها", "With more than one screen, click the one you want")),
        ];
        let cards: Vec<_> = kinds
            .into_iter()
            .enumerate()
            .map(|(i, (m, icon, a, b))| choice(("ed-mode", i), Some(icon), a, b, self.mode == m, p).on_click(cx.listener(move |v, _, _, cx| {
                v.mode = m;
                cx.notify();
            })))
            .collect();
        let free = !self.taking;
        v_flex()
            .gap_4()
            .child(title(tr("عايز تلتقط إيه؟", "What do you want to capture?"), p))
            .child(h_flex().w_full().gap_3().flex_wrap().children(cards))
            .child(
                card(p)
                    .child(words(tr("استنى 3 ثواني قبل الالتقاط", "Wait 3 seconds before capturing"), tr("عشان تفتح قايمة أو تجهز الشاشة", "So you can open a menu or get the screen ready"), p))
                    .child(switch("ed-wait", self.wait, p).on_click(cx.listener(|v, _, _, cx| {
                        v.wait = !v.wait;
                        cx.notify();
                    }))),
            )
            .child(
                row()
                    .child(button("ed-take", if self.taking { tr("مستنيين اللقطة", "Waiting for the capture") } else { tr("التقط", "Capture") }, Look::Primary, free, p).when(free, |d| d.on_click(cx.listener(|v, _, w, cx| v.take(w, cx)))))
                    .child(button("ed-open", tr("افتح صورة", "Open a picture"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.open_file(cx))))
                    .child(button("ed-paste", tr("الصق صورة منسوخة", "Paste a copied picture"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.paste(cx)))),
            )
            .child(sub(tr("ممكن كمان تسحب ملف صورة هنا.", "You can also drop a picture file here."), p))
    }

    fn blocked(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        v_flex()
            .gap_4()
            .child(head(tr("النافذة دي مانعة التصوير", "This window blocks capture"), tr("البرنامج نفسه مانع التصوير، ومش بنتخطى ده.", "The app itself blocks it, and we do not bypass that."), p))
            .child(row().child(button("ed-other", tr("التقط حاجة تانية", "Capture something else"), Look::Primary, true, p).on_click(cx.listener(|v, _, w, cx| v.start_over(w, cx)))))
    }

    fn editing(&self, c: &Entity<Canvas>, p: &Palette, cx: &mut Context<Self>) -> Div {
        v_flex()
            .size_full()
            .p_4()
            .gap_3()
            .children(self.arrived(p, cx))
            .children(self.told(p))
            .child(div().flex_1().min_h_0().w_full().child(c.clone()))
            .child(
                row()
                    .child(button("ed-save", tr("احفظ", "Save"), Look::Primary, true, p).on_click(cx.listener(|v, _, w, cx| v.open_export(w, cx))))
                    .children(Canvas::copy_buttons(c, p, cx))
                    .child(button("ed-new", tr("لقطة جديدة", "New capture"), Look::Link, true, p).on_click(cx.listener(|v, _, w, cx| v.unless_unsaved(w, cx, Self::start_over)))),
            )
    }

    fn told(&self, p: &Palette) -> Option<Div> {
        self.note.clone().map(|n| card(p).child(Icon::new(L::Info).size(px(16.)).text_color(p.text_secondary)).child(div().flex_1().text_sm().child(para(n))))
    }

    fn arrived(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        self.waiting.as_ref()?;
        Some(
            card(p)
                .child(Icon::new(L::Image).size(px(16.)).text_color(p.text_secondary))
                .child(div().flex_1().text_sm().child(para(tr("وصلت لقطة جديدة، ولقطتك دي لسه ما اتحفظتش.", "A new capture arrived, and this one is not saved yet."))))
                .child(button("ed-arrived", tr("افتح الجديدة", "Open the new one"), Look::Plain, true, p).on_click(cx.listener(|v, _, w, cx| {
                    v.unless_unsaved(w, cx, |v, _, cx| {
                        if let Some(p) = v.waiting.take() {
                            v.edit(Document::new(p), false, cx);
                        }
                    })
                }))),
        )
    }

    fn export(&self, c: &Entity<Canvas>, e: &Export, p: &Palette, cx: &mut Context<Self>) -> Div {
        let kinds = [
            (Kind::Png, "PNG", tr("الأوضح للشرح", "Sharpest for guides")),
            (Kind::Jpg, "JPG", tr("حجم أصغر", "Smaller file")),
            (Kind::Pdf, "PDF", tr("للطباعة والإرسال", "For printing and sending")),
            (Kind::Editable, tr("قابلة للتعديل", "Editable"), tr("تفتحها في قمرة وتكمّل عليها", "Open it in Qomra and keep editing")),
        ];
        let cards: Vec<_> = kinds
            .into_iter()
            .enumerate()
            .map(|(i, (k, a, b))| choice(("ed-kind", i), None, a, b, e.kind == k, p).on_click(cx.listener(move |v, _, _, cx| {
                if let State::Export(_, _, e) = &mut v.state {
                    e.kind = k;
                }
                cx.notify();
            })))
            .collect();
        let hides = c.read(cx).document().hides();
        let editable = e.kind == Kind::Editable;
        let free = !e.busy;
        v_flex()
            .gap_4()
            .child(title(tr("احفظ اللقطة", "Save the capture"), p))
            .when(hides && !editable, |d| d.child(sub(tr("الطمس هيبقى نهائي في الصورة اللي هتتحفظ.", "Blurring is permanent in the saved image."), p)))
            .when(hides && editable, |d| {
                d.child(card(p).border_color(p.danger).child(Icon::new(L::TriangleAlert).size(px(18.)).text_color(p.danger)).child(div().flex_1().text_sm().child(para(tr(
                    "النسخة دي فيها الأصل من غير طمس. ما تبعتهاش لحد.",
                    "This copy contains the unblurred original. Don't share it.",
                )))))
            })
            .child(v_flex().gap_1().child(div().text_sm().child(para(tr("الاسم", "Name")))).child(crate::text_menu::input(&e.name)).child(sub(tr("هيتحفظ في الصور", "Saved in Pictures"), p)))
            .child(h_flex().w_full().gap_3().flex_wrap().children(cards))
            .when(e.failed, |d| d.child(div().text_sm().text_color(p.danger).child(para(tr("ما عرفناش نحفظ. لقطتك لسه هنا، جرّب تاني.", "It could not be saved. Your capture is still here, so try again.")))))
            .child(
                row()
                    .child(
                        button("ed-do-save", if !free { tr("بنحفظ", "Saving") } else if editable && hides { tr("احفظ نسخة للتعديل", "Save the editable copy") } else { tr("احفظ", "Save") }, Look::Primary, free, p)
                            .when(free, |d| d.on_click(cx.listener(|v, _, _, cx| v.save(cx)))),
                    )
                    .child(button("ed-back", tr("رجوع", "Back"), Look::Plain, free, p).when(free, |d| d.on_click(cx.listener(|v, _, _, cx| v.back_to_picture(cx))))),
            )
    }
}

/// The two pages of this group as tabs over each start page.
pub(super) fn tabs(here: Page, p: &Palette, other: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Div {
    let mut other = Some(other);
    let mut tab = |page: Page, id: &'static str, label: &'static str| {
        let on = page == here;
        let hover = p.hover;
        div()
            .id(id)
            .px_4()
            .min_h(px(32.))
            .flex()
            .items_center()
            .rounded(theme::RADIUS_SM)
            .text_sm()
            .border_1()
            .border_color(if on { p.selection_border } else { transparent_black() })
            .when(on, |d| d.bg(p.selection).font_weight(FontWeight::SEMIBOLD))
            .child(para(label))
            .when_some((!on).then(|| other.take()).flatten(), |d, go| d.cursor_pointer().tab_index(0).hover(move |s| s.bg(hover)).on_click(go))
    };
    h_flex().gap_1().child(tab(Page::Editor, "cap-tab-editor", tr("اللقطات", "Screenshots"))).child(tab(Page::Steps, "cap-tab-steps", tr("مسجّل الخطوات", "Step recorder")))
}

/// One of a few choices, as a card.
pub(super) fn choice(id: impl Into<ElementId>, icon: Option<L>, a: &'static str, b: &'static str, on: bool, p: &Palette) -> Stateful<Div> {
    let hover = p.tile_hover;
    h_flex()
        .id(id)
        .flex_1()
        .min_w(px(260.))
        .px_4()
        .py_3()
        .gap_3()
        .items_center()
        .rounded(theme::RADIUS_SM)
        .border_1()
        .border_color(if on { p.selection_border } else { p.border })
        .bg(if on { p.selection } else { p.card_bg })
        .cursor_pointer()
        .tab_index(0)
        .when(!on, |d| d.hover(move |s| s.bg(hover)))
        .child(
            div()
                .size(px(18.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_2()
                .border_color(if on { p.accent } else { p.text_tertiary })
                .when(on, |d| d.child(div().size(px(8.)).rounded_full().bg(p.accent))),
        )
        .child(words(a, b, p))
        .children(icon.map(|i| Icon::new(i).size(px(20.)).text_color(p.text_secondary)))
}

/// An on and off switch. The thumb stands at the far end when on: the row is laid out mirrored in Arabic, and the thumb with it.
pub(super) fn switch(id: &'static str, on: bool, p: &Palette) -> Stateful<Div> {
    h_flex()
        .id(id)
        .w(px(40.))
        .h(px(22.))
        .p(px(3.))
        .flex_shrink_0()
        .items_center()
        .rounded_full()
        .border_1()
        .border_color(if on { p.accent } else { p.text_tertiary })
        .when(on, |d| d.bg(p.accent).justify_end())
        .cursor_pointer()
        .tab_index(0)
        .role(Role::Switch)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .child(div().size(px(14.)).rounded_full().bg(if on { p.accent_text } else { p.text_secondary }))
}

impl Render for EditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        let over = p.selection;
        let inner = match &self.state {
            State::Start => page("editor-page", &p, v_flex().child(self.tabs(&p, cx)).children(self.told(&p)).child(self.start(&p, cx))).into_any_element(),
            State::Blocked => page("editor-page", &p, v_flex().child(self.tabs(&p, cx)).child(self.blocked(&p, cx))).into_any_element(),
            State::Editing(c, _) => self.editing(c, &p, cx).into_any_element(),
            State::Export(c, _, e) => page("editor-page", &p, v_flex().child(self.export(c, e, &p, cx))).into_any_element(),
        };
        div()
            .id("editor-drop")
            .size_full()
            .text_color(p.text)
            .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(over))
            .on_drop(cx.listener(|v, paths: &ExternalPaths, _, cx| {
                let Some(path) = paths.paths().first().cloned() else { return };
                // (onto a picture that is being edited: added to it; else opened)
                let into = match &v.state {
                    State::Editing(c, _) => Some(c.clone()),
                    State::Export(..) => return,
                    _ => None,
                };
                cx.spawn(async move |this, cx| {
                    let got = cx.background_executor().spawn(async move { read(&path) }).await;
                    let _ = this.update(cx, |v, cx| match (into, got) {
                        (Some(c), Ok(Opened::Picture(p))) => c.update(cx, |c, cx| c.insert(p, cx)),
                        (Some(_), _) => {
                            v.note = Some(tr("ما عرفناش نفتح الملف ده.", "This file could not be opened.").into());
                            cx.notify();
                        }
                        (None, got) => v.opened(got, cx),
                    });
                })
                .detach();
            }))
            .child(inner)
    }
}

/// For the review of steps: the canvas with the covering tool in hand.
pub(super) fn canvas_to_hide(doc: Document, cx: &mut App) -> Entity<Canvas> {
    cx.new(|cx| {
        let mut c = Canvas::new(doc, cx);
        c.take_tool(Tool::Hide, cx);
        c
    })
}
