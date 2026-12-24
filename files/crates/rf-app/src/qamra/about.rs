//! About Qomra (SC-94): the version, the licence, the source of exactly this version, whom it is built on, and every licence.

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::*;
use rf_core::qamra::tr;

use super::cleaning::fill;
use super::cleaning::parts::{Look, button, sub, title, words};
use super::text::para;
use crate::installer::VERSION;
use crate::theme::{self, Palette};

/// The texts themselves are in the program, so they are there without a network and in every copy.
struct Text {
    name: &'static str,
    what: &'static str,
    text: &'static str,
}

const TEXTS: [Text; 6] = [
    Text {
        name: "Qomra and Argus",
        what: "AGPL-3.0 licence",
        text: include_str!("../../licenses/AGPL-3.0.txt"),
    },
    Text { name: "rustyfiles", what: "MIT licence", text: include_str!("../../licenses/rustyfiles-MIT.txt") },
    Text {
        name: "alacritty_terminal and vte",
        what: "The screen of the Claude conversation. Apache-2.0 and MIT",
        text: include_str!("../../licenses/terminal.txt"),
    },
    Text { name: "Fonts", what: "SIL Open Font License 1.1", text: include_str!("../../licenses/fonts.txt") },
    Text {
        name: "Libraries of the files window and the tools",
        what: "Every library with its full licence",
        text: include_str!("../../licenses/THIRD-PARTY-NOTICES.txt"),
    },
    Text {
        name: "Libraries of the task manager",
        what: "Every library with its full licence",
        text: include_str!("../../licenses/Argus-THIRD-PARTY-NOTICES.txt"),
    },
];

/// Every text in one file, after a list of what is in it and whom Qomra is built on.
fn all() -> String {
    let mut out = String::from(
        "Qomra: open source licences\r\n\r\nQomra is built on:\r\n\
        - rustyfiles, the base of the file manager (MIT): https://github.com/gelenmedya/rustyfiles\r\n\
        - Argus, the base of the task manager (AGPL-3.0-or-later): https://github.com/Ray-lea/Argus\r\n\
        - alacritty_terminal and vte, the screen of the Claude conversation (Apache-2.0, MIT): https://github.com/alacritty/alacritty\r\n\
        - Icons8, icons in the file manager: https://icons8.com\r\n\r\nIn this file:\r\n",
    );
    for (i, t) in TEXTS.iter().enumerate() {
        out.push_str(&format!("{}. {}: {}\r\n", i + 1, t.name, t.what));
    }
    for (i, t) in TEXTS.iter().enumerate() {
        out.push_str(&format!("\r\n\r\n{}\r\n{}. {}\r\n{}\r\n\r\n", "=".repeat(78), i + 1, t.name, "=".repeat(78)));
        out.push_str(t.text);
    }
    out
}

/// Writes the texts into Qomra's own folder and opens them in the program for text files.
fn read() {
    std::thread::spawn(|| {
        let Some(dir) = crate::settings::local_data_dir().map(|d| d.join("licenses")) else { return };
        let file = dir.join("Qomra-licences.txt");
        if let Err(e) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&file, all())) {
            log::warn!("about: the licences could not be written: {e}");
            return;
        }
        rf_win::shell::ensure_com();
        if let Err(e) = rf_win::shell::open(&file) {
            log::warn!("about: the licences could not be opened: {e:#}");
        }
    });
}

pub(super) fn open_web(url: String) {
    std::thread::spawn(move || {
        let _ = rf_win::shell::open(std::path::Path::new(&url));
    });
}

/// "About Qomra" with an arrow, on top of the pages that are opened from there.
pub(super) fn back(p: &Palette) -> AnyElement {
    let name = tr("عن قمرة", "About Qomra");
    let link = h_flex()
        .id("back-to-about")
        .role(Role::Button)
        .aria_label(name)
        .tab_index(0)
        .min_h(px(44.))
        .px_2()
        .gap_3()
        .items_center()
        .rounded(theme::RADIUS_SM)
        .cursor_pointer()
        .hover(|s| s.bg(p.hover))
        .child(Icon::new(super::back_icon()).size(px(18.)).flex_shrink_0().text_color(p.text))
        .child(div().text_sm().font_weight(FontWeight::MEDIUM).text_color(p.accent).child(para(name)))
        .on_click(|_, _, cx| {
            // (after this window's own update: Settings may be a tab of it)
            cx.defer(|cx| {
                crate::settings_view::open_page(crate::settings_view::Page::About, cx);
                crate::workspace::show_settings(cx);
            });
        });
    h_flex().w_full().child(link).into_any_element()
}

fn line(p: &Palette) -> Div {
    h_flex().w_full().gap_3().px_4().py_3().items_center().rounded(theme::RADIUS).bg(p.hover).border_1().border_color(p.border)
}

/// Qomra's app mark, read once.
pub(super) fn mark() -> std::sync::Arc<Image> {
    static MARK: std::sync::OnceLock<std::sync::Arc<Image>> = std::sync::OnceLock::new();
    MARK.get_or_init(|| std::sync::Arc::new(Image::from_bytes(ImageFormat::Svg, crate::brand::SMALL_LOGO.as_bytes().to_vec()))).clone()
}

/// Its name, version and licence.
pub fn head(p: &Palette) -> AnyElement {
    h_flex()
        .gap_4()
        .px_1()
        .pt_2()
        .pb_3()
        .items_center()
        .child(img(mark()).size(px(40.)).flex_shrink_0())
        .child(
            v_flex()
                .gap_1()
                .min_w_0()
                .child(title(fill(tr("قمرة {v}", "Qomra {v}"), &[("{v}", VERSION)]), p))
                .child(sub(tr("مجانية ومفتوحة المصدر برخصة AGPL-3.0.", "Free and open source under AGPL-3.0."), p)),
        )
        .into_any_element()
}

/// The code this copy was built from: the release's tag, which the build takes its version from.
pub fn source(p: &Palette) -> AnyElement {
    line(p)
        .child(Icon::new(L::Code).size(px(18.)).flex_shrink_0().text_color(p.text_secondary))
        .child(words(tr("كود الإصدار ده", "Source of this version"), tr("نفس الكود اللي اتبنت منه النسخة اللي عندك", "The exact code your copy was built from"), p))
        .child(button("about-source", tr("افتح الكود", "Open the source"), Look::Plain, true, p).on_click(|_, _, _| open_web(format!("{}/tree/v{VERSION}", crate::installer::REPO))))
        .into_any_element()
}

/// The last line of the page: whom Qomra is built on, and every licence, one press away.
pub fn licences(p: &Palette) -> AnyElement {
    h_flex()
        .w_full()
        .px_1()
        .pt_4()
        .gap_2()
        .items_center()
        .justify_between()
        .child(sub(tr("مبنية على rustyfiles وArgus وأيقونات Icons8 ومكتبات تانية مفتوحة.", "Built on rustyfiles, Argus, Icons8 icons and other open libraries."), p))
        .child(button("about-licences", tr("تراخيص المصادر المفتوحة", "Open source licences"), Look::Link, true, p).on_click(|_, _, _| read()))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // (the interface library has a `test` of its own, and `super::*` brings it in)
    use core::prelude::v1::test;

    #[test]
    fn every_text_is_there() {
        for t in &TEXTS {
            assert!(t.text.len() > 500, "{}", t.name);
        }
        assert!(TEXTS[0].text.contains("GNU AFFERO GENERAL PUBLIC LICENSE"));
        let all = all();
        for must in ["gelenmedya/rustyfiles", "Ray-lea/Argus", "icons8.com", "GNU AFFERO GENERAL PUBLIC LICENSE", "Permission is hereby granted"] {
            assert!(all.contains(must), "{must}");
        }
        assert!(TEXTS[2].text.contains("alacritty_terminal") && TEXTS[2].text.contains("Apache License"));
    }
}
