//! The pages Qomra adds to the files window (`Location::Qomra`). Each lives in a module of its own beside this one.

pub(crate) mod about;
mod apps;
mod assistant;
mod cleaning;
pub mod diagnostic;
mod editor;
pub(crate) mod feedback;
mod look;
pub(crate) mod search;
mod routine;
mod setup;
mod setup_parts;
#[cfg(windows)]
pub mod speed_cli;
mod steps;
mod support;
pub(crate) mod text;
mod typing;
mod unlock;
pub(crate) mod update;
pub mod window;

pub(crate) use apps::undo_limits_for_uninstall;
pub use editor::send_to_editor;
pub(crate) use assistant::init_readings;
pub(crate) use look::init as init_look;
pub(crate) use routine::init as init_routine;
pub(crate) use setup::offer as offer_setup;
pub use setup::open as open_setup;
pub(crate) use typing::init as init_typing;
pub use unlock::open_for as unlock_for;

use gpui_kit::assets::IconName as L;
use gpui_kit::component::Icon;
use gpui_kit::*;
use rf_core::qamra::{Page, tr};

use crate::folder_view::FolderView;
use crate::theme::Palette;
use self::text::para;

/// The sidebar's, the tab's and the menu's icon of a page.
pub fn icon(page: Page) -> L {
    match page {
        Page::Assistant => L::Sparkles,
        Page::Apps => L::AppWindow,
        Page::Cleaning => L::Eraser,
        Page::Unlock => L::LockOpen,
        Page::Editor => L::Crop,
        Page::Steps => L::ListChecks,
        Page::Typing => L::Keyboard,
        Page::Look => L::Palette,
        Page::Feedback => L::MessageSquare,
        Page::Support => L::Coffee,
    }
}

/// "Back" points where reading comes from.
pub fn back_icon() -> L {
    if layout_rtl() { L::ArrowRight } else { L::ArrowLeft }
}

pub fn forward_icon() -> L {
    if layout_rtl() { L::ArrowLeft } else { L::ArrowRight }
}

/// The chevron of "further in": a closed branch, a submenu, the next part of a path.
pub fn onward_chevron() -> L {
    if layout_rtl() { L::ChevronLeft } else { L::ChevronRight }
}

/// The page's view. `folder` is the tab that shows it: a page opens places through it (`FolderEvent::OpenInNewTab`).
pub fn view(page: Page, folder: WeakEntity<FolderView>, window: &mut Window, cx: &mut App) -> AnyView {
    match page {
        Page::Assistant => assistant::view(folder, window, cx),
        Page::Apps => apps::view(folder, window, cx),
        Page::Cleaning => cleaning::view(folder, window, cx),
        Page::Unlock => unlock::view(folder, window, cx),
        Page::Editor => editor::view(folder, window, cx),
        Page::Steps => steps::view(folder, window, cx),
        Page::Typing => typing::view(folder, window, cx),
        Page::Look => look::view(folder, window, cx),
        Page::Feedback => feedback::view(window, cx),
        Page::Support => support::view(cx),
    }
}

/// Opens a page in a tab of this files window, from a place that knows only the window (Settings).
pub(crate) fn open_tab(page: Page, window: &Window, cx: &mut App) {
    let here = window.window_handle();
    // (after this window's own update, which another one of it cannot nest in)
    cx.defer(move |cx| crate::workspace::open_tab_in(here, rf_core::history::Location::Qomra(page), cx));
}

/// A button that looks like a link, for the files window's own code.
pub(crate) fn link_button(id: &'static str, label: &'static str, p: &Palette) -> Stateful<Div> {
    cleaning::parts::button(id, label, cleaning::parts::Look::Link, true, p)
}

/// A page whose feature is not in this build. It says so: nothing here looks as if it worked.
struct NotYet(Page);

fn not_yet(page: Page, cx: &mut App) -> AnyView {
    cx.new(|_| NotYet(page)).into()
}

impl Render for NotYet {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        div().size_full().flex().flex_col().items_center().justify_center().gap_2().p_4()
            .child(Icon::new(icon(self.0)).size(px(32.)).text_color(p.text_tertiary))
            .child(div().text_base().font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(para(self.0.title())))
            .child(div().text_sm().text_color(p.text_secondary).child(para(tr("الميزة دي لسه بتتبني، ومش شغالة في نسخة التجربة دي.", "This feature is still being built. It does not work in this test version."))))
    }
}

/// What stands under "Start Qomra with Windows", wherever it is offered.
pub(crate) fn autostart_about() -> &'static str {
    rf_core::qamra::tr(
        "في الخلفية من غير نافذة. بعض برامج الحماية ممكن توقف قمرة لو شغّلته",
        "In the background, without a window. Some antivirus programs may stop Qomra if you turn this on",
    )
}
