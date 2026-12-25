//! Qomra's tools in windows of their own: one window per tool, titled "قمرة - <tool>" (owner, 2026-12-23). The window stays when the
//! files window closes. What a tool shows in a folder opens in the files window that is there, or in a new one.

use std::collections::HashMap;

use gpui_kit::component::{Icon, TitleBar, h_flex, v_flex};
use gpui_kit::*;
use rf_core::history::Location;
use rf_core::qamra::{Page, tr};

use crate::folder_view::{FolderEvent, FolderView};
use crate::theme::{self, Palette};
use crate::qamra::text::para;

/// "قمرة - البرامج", on the taskbar, in Alt+Tab and in the window's own bar.
pub fn title(name: &str) -> String {
    format!("{} - {name}", tr("قمرة", "Qomra"))
}

/// The window of a tool, or of the welcome and setup.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Tool(Page),
    Setup,
}

impl Kind {
    fn title(self) -> &'static str {
        match self {
            Kind::Tool(page) => page.title(),
            Kind::Setup => tr("الإعداد", "Setup"),
        }
    }

    /// `None`: Qomra's own mark.
    fn icon(self) -> Option<gpui_kit::assets::IconName> {
        match self {
            Kind::Tool(page) => Some(super::icon(page)),
            Kind::Setup => None,
        }
    }
}

#[derive(Default)]
struct Open(HashMap<Kind, AnyWindowHandle>);
impl Global for Open {}

/// Whether a tool's window is open: the program goes on for it after the last files window closed.
pub fn any_open(cx: &App) -> bool {
    let open = cx.windows();
    cx.try_global::<Open>().is_some_and(|o| o.0.values().any(|h| open.iter().any(|w| w.window_id() == h.window_id())))
}

struct ToolWindow {
    kind: Kind,
    view: AnyView,
    glass: crate::glass_watch::WindowGlass,
    frame_dark: Option<bool>,
    titled: String,
    /// The name in the setup's title bar, and what it was drawn for.
    lockup: Option<((bool, bool, u32), Option<(f32, std::sync::Arc<RenderImage>)>)>,
}

/// Whether the tool shows in a window rather than in a tab of the files window: its window is open already, or it is the recorder.
pub fn belongs_in_window(page: Page, cx: &App) -> bool {
    let open = cx.windows();
    page == Page::Steps || cx.try_global::<Open>().and_then(|o| o.0.get(&Kind::Tool(page))).is_some_and(|h| open.iter().any(|w| w.window_id() == h.window_id()))
}

/// Opens the tool's window, or brings the one that is open to the front.
pub fn open(page: Page, folder: WeakEntity<FolderView>, cx: &mut App) {
    open_as(Kind::Tool(page), size(px(1040.), px(720.)), move |window, cx| super::view(page, folder, window, cx), cx);
}

/// The window of `kind` with `view` in it, or the one that is open.
pub fn open_as(kind: Kind, wanted: Size<Pixels>, view: impl FnOnce(&mut Window, &mut App) -> AnyView + 'static, cx: &mut App) {
    // (deferred: the ask comes from inside a window's own update, and that window cannot be reached from there)
    cx.defer(move |cx| {
        if let Some(h) = cx.try_global::<Open>().and_then(|o| o.0.get(&kind).copied())
            && h.update(cx, |_, window, _| window.activate_window()).is_ok()
        {
            return;
        }
        // (not larger than the screen it opens on)
        let wanted = cx.primary_display().map_or(wanted, |d| wanted.min(&d.visible_bounds().size));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, wanted, cx)),
            window_min_size: Some(size(px(640.), px(440.))),
            window_background: theme::cleartype_material(WindowBackgroundAppearance::MicaBackdrop),
            ..TitleBar::window_options()
        };
        let opened = crate::look::window::open_root_window_now(options, cx, move |window, cx| {
            // over a files window with glass, the glass must not bend this window's picture
            crate::glass::keep_out_of_capture(crate::look::window::hwnd_of(window));
            let view = view(window, cx);
            cx.new(|_| ToolWindow { kind, view, glass: Default::default(), frame_dark: None, titled: String::new(), lockup: None })
        });
        match opened {
            Ok((h, _)) => {
                cx.default_global::<Open>().0.insert(kind, h);
                let _ = h.update(cx, |_, window, _| window.activate_window());
            }
            Err(e) => log::error!("qamra: the window \"{}\" did not open: {e:#}", kind.title()),
        }
    });
}

/// Carries out what a tool asks of the files window.
pub fn go(folder: &WeakEntity<FolderView>, to: FolderEvent, cx: &mut App) {
    let (loc, select) = match to {
        // from a tab: another tab beside it; from a tool's own window, or with that files window gone: a window
        FolderEvent::OpenInNewTab(Location::Qomra(page)) | FolderEvent::OpenInFrontTab(Location::Qomra(page)) => {
            let in_tab = folder.upgrade().is_some_and(|f| matches!(f.read(cx).location(), Location::Qomra(_)));
            if !in_tab || belongs_in_window(page, cx) {
                return open(page, folder.clone(), cx);
            }
            let _ = folder.update(cx, |_, cx| cx.emit(FolderEvent::OpenInFrontTab(Location::Qomra(page))));
            return;
        }
        FolderEvent::OpenInNewTab(l) | FolderEvent::OpenInFrontTab(l) => (l, None),
        FolderEvent::OpenInNewTabSelecting(l, name) => (l, Some(name)),
        other => {
            let _ = folder.update(cx, |_, cx| cx.emit(other));
            return;
        }
    };
    let from = folder.upgrade().map(|f| f.entity_id());
    cx.defer(move |cx| crate::workspace::open_in_files_window(from, loc, select, cx));
}

impl Render for ToolWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        // (the interface's language can change while the window is open)
        let title = title(self.kind.title());
        if self.titled != title {
            window.set_window_title(&title);
            self.titled = title.clone();
        }
        if self.frame_dark != Some(p.dark) {
            self.frame_dark = Some(p.dark);
            let h = crate::look::window::hwnd_of(window);
            if h != 0 {
                rf_win::window::set_dark_mode(h, p.dark);
                rf_win::app_icon::mark_tool_window(h);
            }
        }
        self.glass.sync(theme::window_glass(), p.dark, theme::cleartype_material(WindowBackgroundAppearance::MicaBackdrop), window, cx, |w: &mut ToolWindow| &mut w.glass);
        // (the setup has a page of its own tone and Qomra's name in a higher bar, as it was designed)
        let setup = self.kind == Kind::Setup;
        let named = setup.then(|| {
            let of = (tr("ar", "en") == "ar", p.dark, (window.scale_factor() * 100.) as u32);
            if self.lockup.as_ref().is_none_or(|(k, _)| *k != of) {
                self.lockup = Some((of, super::setup_parts::lockup(of.0, of.1, window.scale_factor())));
            }
            self.lockup.as_ref().and_then(|(_, i)| i.clone())
        });
        if let Some(Some((wide, name))) = named {
            return v_flex()
                .relative()
                .size_full()
                .bg(p.window_bg)
                .text_color(p.text)
                .child(
                    TitleBar::new().h(px(48.)).bg(p.card_bg).border_color(super::setup_parts::tones(&p).line).child(
                        div().id("setup-name").role(Role::Image).aria_label(title).px_1().flex_shrink_0().child(img(name).w(px(wide)).h(px(36.))),
                    ),
                )
                .child(div().flex_1().min_h_0().child(self.view.clone()))
                .children(crate::fluent_menu::current(window, cx))
                .children(crate::prompt::current(window, cx));
        }
        v_flex()
            .relative()
            .size_full()
            .bg(p.content_bg)
            .text_color(p.text)
            .child(
                TitleBar::new().h(theme::TITLEBAR_H).bg(p.titlebar_bg).border_color(transparent_black()).child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child(match self.kind.icon() {
                            Some(i) => Icon::new(i).size(px(14.)).text_color(p.accent).into_any_element(),
                            None => img(super::about::mark()).size(px(16.)).into_any_element(),
                        })
                        .child(para(title)),
                ),
            )
            .child(div().flex_1().min_h_0().child(self.view.clone()))
            .children(crate::fluent_menu::current(window, cx))
            .children(crate::prompt::current(window, cx))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_tool_is_named_after_qamra() {
        let t = super::title("X");
        assert!(t == "Qomra - X" || t == "قمرة - X", "{t}");
    }
}
