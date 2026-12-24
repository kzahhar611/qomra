//! The pieces the cleaning and unlock pages are drawn from.

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::qamra::text::{Para, para};
use crate::theme::{self, Palette};

/// How a button looks.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Primary,
    Plain,
    Danger,
    /// Text only.
    Link,
}

pub fn button(id: impl Into<ElementId>, label: impl Into<Para>, look: Look, enabled: bool, p: &Palette) -> Stateful<Div> {
    let (fill, line, ink) = match look {
        Look::Primary => (p.accent, transparent_black(), p.accent_text),
        Look::Plain => (p.hover, p.border, p.text),
        Look::Danger => (transparent_black(), p.danger, p.danger),
        Look::Link => (transparent_black(), transparent_black(), p.accent),
    };
    let label = label.into();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.words())
        .min_h(px(32.))
        .px_4()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(theme::RADIUS_SM)
        .text_sm()
        .bg(fill)
        .border_1()
        .border_color(line)
        .text_color(ink)
        .when(enabled, |d| d.cursor_pointer().tab_index(0))
        .when(enabled && look == Look::Primary, |d| d.hover(|s| p.dialog_primary_hover(s)).active(|s| s.bg(p.dialog_colored_button(p.accent, true))))
        .when(enabled && look != Look::Primary, |d| d.hover(|s| s.bg(p.dialog_button_hover())).active(|s| s.bg(p.dialog_button_pressed())))
        .when(!enabled, |d| d.opacity(0.45))
        .child(para(label))
}

/// The box of a choice. The row around it takes the click.
pub fn check(on: bool, p: &Palette) -> Div {
    div()
        .size(px(18.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .border_1()
        .border_color(if on { p.accent } else { p.text_tertiary })
        .when(on, |d| d.bg(p.accent).child(Icon::new(L::Check).size(px(13.)).text_color(p.accent_text)))
}

pub fn title(text: impl Into<Para>, p: &Palette) -> Div {
    div().text_lg().font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(para(text))
}

pub fn sub(text: impl Into<Para>, p: &Palette) -> Div {
    div().text_sm().text_color(p.text_secondary).child(para(text))
}

/// A title with a line under it.
pub fn head(a: impl Into<Para>, b: impl Into<Para>, p: &Palette) -> Div {
    v_flex().gap_1().child(title(a, p)).child(sub(b, p))
}

pub fn card(p: &Palette) -> Div {
    h_flex().w_full().gap_3().px_4().py_3().items_center().rounded(theme::RADIUS_SM).bg(p.card_bg).border_1().border_color(p.border)
}

/// A name with a line of explanation, taking the room there is.
pub fn words(name: impl Into<Para>, what: impl Into<Para>, p: &Palette) -> Div {
    v_flex()
        .flex_1()
        .min_w_0()
        .gap(px(2.))
        .child(div().text_sm().font_weight(FontWeight::MEDIUM).text_color(p.text).child(para(name)))
        .child(div().text_xs().text_color(p.text_secondary).child(para(what)))
}

pub fn row() -> Div {
    h_flex().gap_2().items_center().flex_wrap()
}

/// A short state beside a name.
pub fn badge(text: &'static str, bad: bool, p: &Palette) -> Div {
    let ink = if bad { p.danger } else { p.text_secondary };
    div().flex_shrink_0().px_2().py(px(2.)).rounded(theme::RADIUS_SM).text_xs().bg(p.hover).border_1().border_color(if bad { p.danger } else { p.border }).text_color(ink).child(para(text))
}

/// The page: everything in one column that scrolls.
pub fn page(id: &'static str, p: &Palette, inner: Div) -> Stateful<Div> {
    div().id(id).size_full().overflow_y_scroll().text_color(p.text).child(inner.w_full().max_w(px(860.)).p_6().gap_4())
}
