//! Fixing text typed with the wrong keyboard layout (SC-95), and the message above the program (SC-96, `toast`). The work itself is
//! `qamra_typing`. Nothing of it runs until the user turns it on, and the text is never kept, written or logged.

#[cfg(windows)]
mod toast;

use std::path::PathBuf;
use std::sync::Mutex;

use gpui_kit::assets::IconName as L;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use qamra_typing::engine::{self, KeysProblem};
use qamra_typing::layout::{self, ID_ARABIC_101, ID_US, Layout};
use qamra_typing::settings::{Action, DEFAULT_KEYS, LanguageKeys, Settings as Prefs};
use rf_core::qamra::tr;

use super::cleaning::parts::{Look, button, card, head, page, row, sub, title, words};
use crate::fluent_menu::{self, Item, Menu, MenuIcon};
use crate::folder_view::FolderView;
use crate::keymap_editor::pretty;
use crate::settings_view::switch;
use crate::theme::{self, Palette};
use crate::qamra::text::{own, para};

// ------------------------------------------------------------ the choices

static PREFS: Mutex<Option<Prefs>> = Mutex::new(None);

fn file() -> Option<PathBuf> {
    crate::settings::app_dir().map(|d| d.join("qamra-typing.json"))
}

fn prefs() -> Prefs {
    let mut p = PREFS.lock().unwrap_or_else(|e| e.into_inner());
    p.get_or_insert_with(|| file().map(|f| Prefs::load(&f)).unwrap_or_default()).clone()
}

/// Whether this process may hold shortcuts (a test copy beside the installed one does not).
fn holds_keys() -> bool {
    crate::quick_search::hotkey_owner()
}

/// Saves what is chosen now and holds its shortcuts. Off the interface thread; calls are done one after the other, and each takes the
/// newest choices, so the last one wins. False when the file could not be written.
fn apply_now(save: bool) -> bool {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let p = prefs();
    let saved = !save
        || file().is_some_and(|f| match p.save(&f) {
            Ok(()) => true,
            Err(e) => {
                log::warn!("typing: the settings were not saved: {e:#}");
                false
            }
        });
    if holds_keys() {
        engine::apply(&p);
    }
    saved
}

/// Called once at startup: the results go to the message window, and the shortcuts are held if the user has turned this on.
pub(crate) fn init(cx: &mut App) {
    if !holds_keys() {
        return;
    }
    #[cfg(windows)]
    toast::init(cx);
    cx.background_spawn(async {
        if prefs().enabled {
            apply_now(false);
        }
    })
    .detach();
}

// ------------------------------------------------------------ names

/// The language a layout types.
fn language(l: &Layout) -> String {
    match l.lang & 0x3FF {
        0x01 => tr("عربي", "Arabic").into(),
        0x09 => tr("إنجليزي", "English").into(),
        _ if l.language.is_empty() => l.name.clone(),
        _ => l.language.clone(),
    }
}

fn layout_name(l: &Layout) -> String {
    match l.id {
        ID_ARABIC_101 => tr("عربي 101", "Arabic 101").into(),
        ID_US => tr("إنجليزي أمريكي", "US English").into(),
        _ => l.name.clone(),
    }
}

fn into_language(l: &Layout) -> String {
    match l.lang & 0x3FF {
        0x01 => tr("حوّل لعربي", "Turn into Arabic").into(),
        0x09 => tr("حوّل لإنجليزي", "Turn into English").into(),
        _ => tr("حوّل لـ {x}", "Turn into {x}").replace("{x}", &language(l)),
    }
}

/// The first letters a language's own shortcut is suggested from.
fn letters(l: &Layout) -> &'static str {
    match l.lang & 0x3FF {
        0x01 => "ara",
        0x09 => "eng",
        0x0C => "fra",
        0x07 => "deu",
        0x0A => "spa",
        0x1F => "tur",
        0x19 => "rus",
        0x10 => "ita",
        _ => "",
    }
}

fn problem_text(p: KeysProblem) -> &'static str {
    match p {
        KeysProblem::Taken => tr("الاختصار ده بيستخدمه برنامج تاني أو Windows. اختار غيره.", "Another app or Windows already uses this shortcut. Choose a different one."),
        KeysProblem::Invalid => tr("الاختصار لازم يكون فيه Ctrl أو Alt أو Win.", "The shortcut needs Ctrl, Alt or Win in it."),
    }
}

// ------------------------------------------------------------ the page

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Main,
    Languages,
    Excluded,
}

/// The shortcut being recorded.
struct Recording {
    /// `None`: the one for both ways.
    layout: Option<u32>,
    focus: FocusHandle,
    _keys: Subscription,
    _left: Subscription,
}

struct TypingView {
    part: Part,
    /// `None` until Windows has been asked.
    layouts: Option<Vec<Layout>>,
    problems: Vec<(Action, Option<KeysProblem>)>,
    windows_history: bool,
    unsaved: bool,
    trial: Entity<InputState>,
    recording: Option<Recording>,
    /// Under the shortcut that was being recorded.
    refused: Option<(Option<u32>, &'static str)>,
    running: Vec<(String, String)>,
    _input: Subscription,
}

pub(super) fn view(_folder: WeakEntity<FolderView>, window: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|cx| {
        let trial = cx.new(|cx| InputState::new(window, cx).placeholder(tr("اكتب أو الصق هنا", "Type or paste here")));
        let sub = cx.subscribe_in(&trial, window, |_, _, ev: &InputEvent, _, cx| {
            if let InputEvent::Change = ev {
                cx.notify();
            }
        });
        let v = TypingView {
            part: Part::Main,
            layouts: None,
            problems: Vec::new(),
            windows_history: false,
            unsaved: false,
            trial,
            recording: None,
            refused: None,
            running: Vec::new(),
            _input: sub,
        };
        v.look(cx);
        v
    })
    .into()
}

impl Drop for TypingView {
    fn drop(&mut self) {
        // (a page closed while it recorded gives the shortcuts back)
        if self.recording.take().is_some() && holds_keys() {
            std::thread::spawn(|| engine::recording(false));
        }
    }
}

impl TypingView {
    /// Asks Windows for the keyboard languages and the state of the shortcuts.
    fn look(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let got = cx
                .background_executor()
                .spawn(async move { (engine::installed_layouts(), engine::problems(), engine::windows_keeps_clipboard_history(), running_programs()) })
                .await;
            let _ = this.update(cx, |v, cx| {
                (v.layouts, v.problems, v.windows_history, v.running) = (Some(got.0), got.1, got.2, got.3);
                cx.notify();
            });
        })
        .detach();
    }

    fn change(&mut self, f: impl FnOnce(&mut Prefs), cx: &mut Context<Self>) {
        let mut p = prefs();
        f(&mut p);
        *PREFS.lock().unwrap_or_else(|e| e.into_inner()) = Some(p);
        self.refused = None;
        cx.spawn(async move |this, cx| {
            let (saved, problems) = cx.background_executor().spawn(async move { (apply_now(true), engine::problems()) }).await;
            let _ = this.update(cx, |v, cx| {
                v.unsaved = !saved;
                v.problems = problems;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn installed(&self) -> &[Layout] {
        self.layouts.as_deref().unwrap_or_default()
    }

    fn get(&self, id: u32) -> Option<&Layout> {
        self.installed().iter().find(|l| l.id == id)
    }

    fn pair(&self) -> Option<(&Layout, &Layout)> {
        let ids: Vec<(u32, u16)> = self.installed().iter().map(|l| (l.id, l.lang)).collect();
        let (a, b) = prefs().pair(&ids)?;
        Some((self.get(a)?, self.get(b)?))
    }

    // -------------------------------------------------------- recording a shortcut

    fn record(&mut self, layout: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_recording(cx);
        self.refused = None;
        let focus = cx.focus_handle();
        let me = cx.entity().downgrade();
        let mine = focus.clone();
        let keys = cx.intercept_keystrokes(move |ev, window, cx| {
            if !mine.is_focused(window) {
                return;
            }
            cx.stop_propagation();
            let k = ev.keystroke.clone();
            let _ = me.update(cx, |v, cx| v.recorded(&k, cx));
        });
        let left = cx.on_focus_out(&focus, window, |v: &mut Self, _, _, cx| v.stop_recording(cx));
        window.focus(&focus, cx);
        self.recording = Some(Recording { layout, focus, _keys: keys, _left: left });
        if holds_keys() {
            // (a held shortcut would swallow its own keys)
            cx.background_spawn(async { engine::recording(true) }).detach();
        }
        cx.notify();
    }

    fn stop_recording(&mut self, cx: &mut Context<Self>) {
        if self.recording.take().is_none() {
            return;
        }
        if holds_keys() {
            cx.spawn(async move |this, cx| {
                let problems = cx
                    .background_executor()
                    .spawn(async move {
                        engine::recording(false);
                        engine::problems()
                    })
                    .await;
                let _ = this.update(cx, |v, cx| {
                    v.problems = problems;
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    fn recorded(&mut self, k: &Keystroke, cx: &mut Context<Self>) {
        let Some(layout) = self.recording.as_ref().map(|r| r.layout) else { return };
        if k.key == "escape" && !k.modifiers.modified() {
            return self.stop_recording(cx);
        }
        let Some(keys) = crate::keymap_editor::keys_of(k) else { return };
        if !k.modifiers.control && !k.modifiers.alt && !k.modifiers.platform {
            self.refused = Some((layout, problem_text(KeysProblem::Invalid)));
            cx.notify();
            return;
        }
        // (Ctrl or Alt with one letter is what programs use themselves: Ctrl+C would stop working everywhere)
        let plain = usize::from(k.modifiers.control) + usize::from(k.modifiers.alt) + usize::from(k.modifiers.shift) + usize::from(k.modifiers.platform) < 2;
        if plain && !k.key.starts_with('f') {
            self.refused = Some((layout, tr("ده اختصار البرامج بتستخدمه. زوّد زرار، زي Ctrl+Alt.", "Apps use this one themselves. Add a key, like Ctrl+Alt.")));
            cx.notify();
            return;
        }
        self.recording = None;
        engine_back(cx);
        self.change(
            |p| match layout {
                None => p.keys = keys,
                Some(id) => {
                    if let Some(l) = p.languages.iter_mut().find(|l| l.layout == id) {
                        l.keys = keys;
                    }
                }
            },
            cx,
        );
    }

    /// A shortcut with its button, and under it what is wrong with it.
    fn keys(&self, layout: Option<u32>, keys: &str, enabled: bool, p: &Palette, cx: &mut Context<Self>) -> Div {
        let id = |s: &'static str| ElementId::from((s, layout.unwrap_or(0) as usize));
        let rec = self.recording.as_ref().filter(|r| r.layout == layout);
        h_flex()
            .gap_2()
            .items_center()
            .flex_shrink_0()
            .child(match rec {
                Some(r) => div()
                    .id(id("ty-rec"))
                    .track_focus(&r.focus)
                    .px_3()
                    .py_1()
                    .rounded(theme::RADIUS_SM)
                    .border_1()
                    .border_color(p.accent)
                    .text_sm()
                    .text_color(p.text)
                    .child(para(tr("اضغط الاختصار الجديد", "Press the new shortcut")))
                    .into_any_element(),
                None => chip(pretty(keys), p).into_any_element(),
            })
            .child(match rec {
                Some(_) => button(id("ty-cancel"), tr("إلغاء", "Cancel"), Look::Link, true, p).on_click(cx.listener(|v, _, _, cx| v.stop_recording(cx))),
                None => button(id("ty-change"), tr("غيّره", "Change"), Look::Link, enabled, p).when(enabled, |d| d.on_click(cx.listener(move |v, _, w, cx| v.record(layout, w, cx)))),
            })
    }

    fn keys_note(&self, layout: Option<u32>, action: Action, p: &Palette) -> Option<Div> {
        let refused = self.refused.filter(|(l, _)| *l == layout).map(|(_, t)| t.to_string());
        let same = layout.and_then(|id| prefs().same_keys(id)).and_then(|id| self.get(id)).map(|l| tr("نفس اختصار: {x}.", "The same shortcut as: {x}.").replace("{x}", &into_language(l)));
        let held = || self.problems.iter().find(|(a, _)| *a == action).and_then(|(_, p)| *p).filter(|_| prefs().enabled).map(|k| problem_text(k).to_string());
        refused.or(same).or_else(held).map(|t| div().text_xs().text_color(p.danger).child(para(t)))
    }

    // -------------------------------------------------------- the parts

    fn main(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let s = prefs();
        let Some((a, b)) = self.pair() else {
            return v_flex().gap_4().child(head(
                tr("عندك لغة كيبورد واحدة", "You have one keyboard language"),
                tr("ضيف لغة تانية من إعدادات Windows عشان التصحيح يشتغل.", "Add another language in Windows settings to use this."),
                p,
            )).child(row().child(button("ty-win", tr("افتح إعدادات Windows", "Open Windows settings"), Look::Primary, true, p).on_click(|_, _, cx| {
                cx.background_spawn(async {
                    if let Err(e) = rf_win::shell::open(std::path::Path::new("ms-settings:regionlanguage")) {
                        log::warn!("typing: Windows' language settings did not open: {e:?}");
                    }
                })
                .detach();
            })).child(button("ty-look", tr("شوف تاني", "Check again"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.look(cx)))));
        };
        let this = cx.entity().downgrade();
        let toggle = |id: &'static str, on: bool, f: fn(&mut Prefs)| {
            let me = this.clone();
            switch(id, p, on, move |_, cx| {
                let _ = me.update(cx, |v, cx| v.change(f, cx));
            })
        };
        let between = tr("بين {a} و{b}", "Between {a} and {b}").replace("{a}", &layout_name(a)).replace("{b}", &layout_name(b));
        let shortcut = if s.per_language {
            let all = s.languages.iter().filter(|l| !l.keys.is_empty()).map(|l| chip(pretty(&l.keys), p).into_any_element()).collect::<Vec<_>>();
            card(p).child(words(tr("الاختصار", "Shortcut"), tr("اختصار لكل لغة", "A shortcut per language"), p)).child(h_flex().gap_2().children(all)).child(
                button("ty-open", tr("غيّره", "Change"), Look::Link, true, p).on_click(cx.listener(|v, _, _, cx| v.go(Part::Languages, cx))),
            )
        } else {
            card(p).child(words(tr("الاختصار", "Shortcut"), between, p).children(self.keys_note(None, Action::Swap, p))).child(self.keys(None, &s.keys, true, p, cx))
        };
        let mut out = v_flex()
            .gap_3()
            .child(
                card(p)
                    .child(words(tr("تصحيح لغة الكتابة", "Fix typing language"), tr("حدد النص في أي برنامج واضغط الاختصار", "Select text in any app and press the shortcut"), p))
                    .child(toggle("ty-on", s.enabled, |s| s.enabled = !s.enabled)),
            )
            .child(
                card(p)
                    .child(words(tr("غيّر لغة الكيبورد بعد التصحيح", "Switch the keyboard after fixing"), tr("عشان تكمّل كتابة على طول", "So you can keep typing"), p))
                    .child(toggle("ty-switch", s.switch_keyboard, |s| s.switch_keyboard = !s.switch_keyboard)),
            )
            .child(shortcut)
            .child(self.trial_box(a, b, p, cx));
        let mut more = row().child(button("ty-per", tr("اختصار لكل لغة", "A shortcut per language"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| {
            v.per_language(cx);
            v.go(Part::Languages, cx);
        })));
        if self.installed().len() > 2 && !s.per_language {
            more = more.child(button("ty-pair", tr("اختار اللغتين", "Choose the two languages"), Look::Plain, true, p).on_click(cx.listener(|v, ev: &ClickEvent, w, cx| v.pair_menu(ev.position(), w, cx))));
        }
        more = more.child(button("ty-ex", tr("البرامج المستثناة", "Excluded apps"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.go(Part::Excluded, cx))));
        out = out.child(more);
        let mut notes = vec![tr(
            "النص بيتغير على جهازك بس، ومش بيتحفظ. خانات الباسورد وبرامج الأدمن والـ Terminal مش بنلمسها.",
            "The text is changed on your PC only and is never saved. Password boxes, admin apps and terminals are left alone.",
        )];
        if !holds_keys() {
            notes.push(tr("دي نسخة تجربة جنب النسخة الأساسية، فالاختصار مش شغال فيها.", "This is a test copy beside the installed app, so the shortcut does not work in it."));
        } else if s.enabled && !cx.global::<crate::settings::Settings>().run_in_background {
            notes.push(tr("قمرة بتقفل خالص مع آخر نافذة، والاختصار بيقف معاها. تقدر تخليها شغالة في الخلفية من الإعدادات.", "Qomra closes with its last window, and the shortcut stops with it. You can let it run in the background from Settings."));
        }
        if self.windows_history {
            notes.push(tr(
                "سجل الحافظة في Windows (Win+V) شغال. فيه برامج مش بتدي النص غير بالنسخ، فالنص اللي حددته فيها ممكن يظهر في السجل.",
                "Windows clipboard history (Win+V) is on. Some apps only hand over text by copying it, so text you select in them may appear in that history.",
            ));
        }
        out.children(notes.into_iter().map(|n| div().text_xs().text_color(p.text_secondary).child(para(n))))
    }

    fn trial_box(&self, a: &Layout, b: &Layout, p: &Palette, cx: &mut Context<Self>) -> Div {
        let text = self.trial.read(cx).value().to_string();
        let mut out = v_flex()
            .w_full()
            .gap_2()
            .px_4()
            .py_3()
            .rounded(theme::RADIUS_SM)
            .bg(p.card_bg)
            .border_1()
            .border_color(p.border)
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(para(tr("جرّب هنا", "Try it here"))))
            .child(crate::prompt::text_box(&self.trial, false, None, p.border, p));
        if !text.trim().is_empty() {
            let (from, to) = if layout::typed_on_first(&text, a, b, None) { (a, b) } else { (b, a) };
            let fixed = layout::convert(&text, from, to);
            if fixed == text {
                out = out.child(sub(tr("مفيش حاجة تتصلح في النص ده.", "There is nothing to fix in this text."), p));
            } else {
                out = out
                    .child(sub(tr("كتبتها والكيبورد {x}", "Typed with the keyboard on {x}").replace("{x}", &language(from)), p))
                    .child(div().text_size(px(20.)).font_weight(FontWeight::BOLD).child(own(fixed)))
                    .child(sub(tr("النتيجة: نفس الزراير بالـ{x}", "Result: the same keys in {x}").replace("{x}", &language(to)), p));
            }
        }
        out
    }

    fn go(&mut self, part: Part, cx: &mut Context<Self>) {
        self.stop_recording(cx);
        self.refused = None;
        self.part = part;
        cx.notify();
    }

    fn back(&self, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        h_flex()
            .id("ty-back")
            .gap_2()
            .items_center()
            .cursor_pointer()
            .tab_index(0)
            .text_sm()
            .text_color(p.accent)
            .child(Icon::new(super::back_icon()).size(px(16.)).text_color(p.accent))
            .child(para(tr("ارجع للغة الكتابة", "Back to typing language")))
            .on_click(cx.listener(|v, _, _, cx| v.go(Part::Main, cx)))
    }

    /// Turns to a shortcut per language: the pair's two, each with suggested keys, the first time.
    fn per_language(&mut self, cx: &mut Context<Self>) {
        let pair = self.pair().map(|(a, b)| [(a.id, letters(a)), (b.id, letters(b))]);
        let here: Vec<u32> = self.installed().iter().map(|l| l.id).collect();
        self.change(
            |p| {
                p.per_language = true;
                p.languages.retain(|l| here.contains(&l.layout));
                if p.languages.is_empty() {
                    for (layout, iso) in pair.into_iter().flatten() {
                        let keys = p.suggest_keys(iso);
                        p.languages.push(LanguageKeys { layout, keys });
                    }
                }
            },
            cx,
        );
    }

    fn languages(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let s = prefs();
        let mut list = v_flex().gap_2();
        for l in &s.languages {
            let Some(layout) = self.get(l.layout) else { continue };
            let id = l.layout;
            list = list.child(
                card(p)
                    .child(words(into_language(layout), layout_name(layout), p).children(self.keys_note(Some(id), Action::Into(id), p)))
                    .child(self.keys(Some(id), &l.keys, true, p, cx))
                    .when(s.languages.len() > 1, |d| {
                        d.child(
                            div()
                                .id(("ty-drop", id as usize))
                                .size(px(28.))
                                .flex()
                                .flex_shrink_0()
                                .items_center()
                                .justify_center()
                                .rounded(theme::RADIUS_SM)
                                .cursor_pointer()
                                .tab_index(0)
                                .hover(|s| s.bg(p.hover))
                                .tooltip(|w, cx| gpui_kit::component::tooltip::Tooltip::new(tr("شيل اللغة", "Remove this language")).build(w, cx))
                                .child(Icon::new(L::X).size(px(14.)).text_color(p.text_secondary))
                                .on_click(cx.listener(move |v, _, _, cx| v.change(|p| p.languages.retain(|l| l.layout != id), cx))),
                        )
                    }),
            );
        }
        let free = self.installed().iter().any(|l| !s.languages.iter().any(|k| k.layout == l.id));
        v_flex()
            .gap_4()
            .child(self.back(p, cx))
            .child(title(tr("اختصار لكل لغة", "A shortcut per language"), p))
            .child(list)
            .child(
                row()
                    .child(button("ty-add", tr("ضيف لغة", "Add a language"), Look::Plain, free, p).when(free, |d| d.on_click(cx.listener(|v, ev: &ClickEvent, w, cx| v.add_menu(ev.position(), w, cx)))))
                    .child(button("ty-one", tr("استخدم اختصار واحد للغتين", "Use one shortcut for both"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| {
                        v.change(
                            |p| {
                                p.per_language = false;
                                if p.keys.is_empty() {
                                    p.keys = DEFAULT_KEYS.into();
                                }
                            },
                            cx,
                        );
                        v.go(Part::Main, cx);
                    }))),
            )
            .when(!free, |d| d.child(sub(tr("كل لغات الكيبورد اللي في Windows موجودة هنا.", "Every keyboard language in Windows is already here."), p)))
    }

    fn add_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let have = prefs().languages;
        let me = cx.entity().downgrade();
        let items = self
            .installed()
            .iter()
            .filter(|l| !have.iter().any(|k| k.layout == l.id))
            .map(|l| {
                let (id, iso, me) = (l.id, letters(l), me.clone());
                Item::action(format!("{} · {}", language(l), layout_name(l)), MenuIcon::Lucide(L::Keyboard), move |_, cx| {
                    let _ = me.update(cx, |v, cx| {
                        v.change(
                            |p| {
                                let keys = p.suggest_keys(iso);
                                p.languages.push(LanguageKeys { layout: id, keys });
                            },
                            cx,
                        )
                    });
                })
            })
            .collect();
        fluent_menu::show(Menu { quick: Vec::new(), items }, at, window, cx);
    }

    fn pair_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        let now = self.pair().map(|(a, b)| (a.id, b.id));
        let all = self.installed();
        let mut items = Vec::new();
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                let (x, y, me) = (a.id, b.id, me.clone());
                items.push(
                    Item::action(format!("{} – {}", layout_name(a), layout_name(b)), MenuIcon::None, move |_, cx| {
                        let _ = me.update(cx, |v, cx| v.change(|p| p.pair = Some((x, y)), cx));
                    })
                    .checked(now == Some((x, y)) || now == Some((y, x))),
                );
            }
        }
        fluent_menu::show(Menu { quick: Vec::new(), items }, at, window, cx);
    }

    fn excluded(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let s = prefs();
        let add = button("ty-ex-add", tr("ضيف برنامج", "Add an app"), if s.excluded.is_empty() { Look::Primary } else { Look::Plain }, true, p)
            .on_click(cx.listener(|v, ev: &ClickEvent, w, cx| v.exclude_menu(ev.position(), w, cx)));
        let out = v_flex().gap_4().child(self.back(p, cx));
        if s.excluded.is_empty() {
            return out
                .child(head(
                    tr("التصحيح شغال في كل البرامج", "Fixing works in every app"),
                    tr("لو برنامج بيستخدم نفس الاختصار، ضيفه هنا.", "If an app uses the same shortcut, add it here."),
                    p,
                ))
                .child(row().child(add));
        }
        out.child(head(tr("برامج مستثناة", "Excluded apps"), tr("الاختصار مش هيشتغل جواها.", "The shortcut won't work inside them."), p))
            .child(v_flex().gap_2().children(s.excluded.iter().enumerate().map(|(i, e)| {
                let exe = e.exe.clone();
                card(p)
                    .child(Icon::new(L::AppWindow).size(px(18.)).text_color(p.text_secondary))
                    .child(words(own(e.name.clone()), format!("{} · {}", tr("إنت ضفته", "You added it"), e.exe), p))
                    .child(button(("ty-ex-del", i), tr("شيله من القايمة", "Remove from list"), Look::Plain, true, p).on_click(cx.listener(move |v, _, _, cx| {
                        let exe = exe.clone();
                        v.change(move |p| p.excluded.retain(|e| e.exe != exe), cx)
                    })))
            })))
            .child(row().child(add))
    }

    /// The programs with a window now, and a way to any other.
    fn exclude_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let s = prefs();
        let me = cx.entity().downgrade();
        let mut items: Vec<Item> = self
            .running
            .iter()
            .filter(|(_, exe)| !s.is_excluded(exe))
            .take(14)
            .map(|(name, exe)| {
                let (n, e, me) = (name.clone(), exe.clone(), me.clone());
                Item::action(name.clone(), MenuIcon::Lucide(L::AppWindow), move |_, cx| {
                    let (n, e) = (n.clone(), e.clone());
                    let _ = me.update(cx, |v, cx| v.change(move |p| { p.exclude(&n, &e); }, cx));
                })
            })
            .collect();
        if !items.is_empty() {
            items.push(Item::Separator);
        }
        let me2 = me.clone();
        items.push(Item::action(tr("اختار ملف البرنامج", "Choose the app's file"), MenuIcon::Lucide(L::FolderOpen), move |_, cx| {
            let _ = me2.update(cx, |_, cx| pick_program(cx));
        }));
        fluent_menu::show(Menu { quick: Vec::new(), items }, at, window, cx);
        self.look(cx);
    }
}

fn engine_back(cx: &mut App) {
    if holds_keys() {
        cx.background_spawn(async { engine::recording(false) }).detach();
    }
}

fn chip(keys: String, p: &Palette) -> Div {
    div().flex_shrink_0().px_3().py_1().rounded(theme::RADIUS_SM).bg(p.hover).border_1().border_color(p.border).text_sm().text_color(p.text).child(keys)
}

/// Name and file name of the programs that have a window, by name; not this one.
fn running_programs() -> Vec<(String, String)> {
    #[cfg(windows)]
    {
        let me = std::process::id();
        let mut out: Vec<(String, String)> = Vec::new();
        for t in rf_win::tasklist::tasks().into_iter().filter(|t| t.pid != me) {
            if let Some(e) = t.exe.as_ref().and_then(|e| program(e))
                && !out.iter().any(|(_, exe)| *exe == e.1)
            {
                out.push(e);
            }
        }
        out.sort_by_key(|(n, _)| n.to_lowercase());
        out
    }
    #[cfg(not(windows))]
    Vec::new()
}

fn program(path: &std::path::Path) -> Option<(String, String)> {
    let exe = path.file_name()?.to_string_lossy().to_lowercase();
    Some((path.file_stem()?.to_string_lossy().into_owned(), exe))
}

fn pick_program(cx: &mut Context<TypingView>) {
    #[cfg(windows)]
    {
        let (tx, rx) = futures::channel::oneshot::channel();
        rf_win::sta::run(move |owner| {
            use rf_win::dialogs::{Pick, pick};
            let _ = tx.send(pick(owner, tr("اختار ملف البرنامج", "Choose the app's file"), Pick::File { filters: &[(tr("البرامج", "Apps"), "*.exe")] }));
        });
        cx.spawn(async move |this, cx| {
            let Ok(Some(path)) = rx.await else { return };
            let Some((name, exe)) = program(&path) else { return };
            let _ = this.update(cx, |v, cx| v.change(move |p| { p.exclude(&name, &exe); }, cx));
        })
        .detach();
    }
    #[cfg(not(windows))]
    let _ = cx;
}

impl Render for TypingView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        let inner = match self.part {
            _ if self.layouts.is_none() => v_flex().child(sub(tr("بنشوف لغات الكيبورد عندك", "Reading your keyboard languages"), &p)),
            Part::Main => self.main(&p, cx),
            Part::Languages => self.languages(&p, cx),
            Part::Excluded => self.excluded(&p, cx),
        };
        let unsaved = self.unsaved.then(|| div().text_sm().text_color(p.danger).child(para(tr("مقدرناش نحفظ الاختيارات. هتفضل لحد ما تقفل قمرة.", "Your choices could not be saved. They last until you close Qomra."))));
        page("typing-page", &p, v_flex().children(unsaved).child(inner))
    }
}
