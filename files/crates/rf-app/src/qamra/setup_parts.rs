//! The pieces the welcome and setup is drawn from, at the sizes and in the tones of its design (SC-01 to SC-08). With a company theme the
//! tones are that theme's own.

use std::sync::Arc;

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::cleaning::parts::Look;
use crate::qamra::text::{Para, para};
use crate::theme::Palette;

/// What the palette has no name for. The pairs are words and the ground under them.
#[derive(Clone, Copy)]
pub struct Tones {
    /// The lines under a title.
    pub ink: Hsla,
    /// Around the title bar and the choices.
    pub line: Hsla,
    /// The line of steps, where nobody was yet.
    pub rail: Hsla,
    /// The icons of the first tasks.
    pub mark: Hsla,
    quiet: Hsla,
    off: (Hsla, Hsla),
    knob: Hsla,
    good: (Hsla, Hsla),
    wait: (Hsla, Hsla),
    warn: (Hsla, Hsla),
}

const ACCENTS: [u32; 2] = [0x8f4e06, 0xf2a33a];

fn near(a: Hsla, b: u32) -> bool {
    let (a, b): (Rgba, Rgba) = (a.into(), rgb(b));
    [(a.r, b.r), (a.g, b.g), (a.b, b.b)].iter().all(|(a, b)| (a - b).abs() < 0.01)
}

pub fn tones(p: &Palette) -> Tones {
    let c = |hex: u32| Hsla::from(rgb(hex));
    if !near(p.accent, ACCENTS[p.dark as usize]) {
        return Tones {
            ink: p.text_secondary,
            line: p.border,
            rail: p.border,
            mark: p.accent,
            quiet: p.border,
            off: (p.text_tertiary, p.border),
            knob: p.text_tertiary,
            good: (p.accent, p.hover),
            wait: (p.text_secondary, p.hover),
            warn: (p.danger, p.hover),
        };
    }
    if p.dark {
        Tones {
            ink: c(0xd6d0c3),
            line: c(0x2c424d),
            rail: c(0x3b4e58),
            mark: c(0xf2a33a),
            quiet: c(0x2c424d),
            off: (c(0x6b7b82), c(0x2c424d)),
            knob: c(0x7f8e93),
            good: (c(0x86c4a1), c(0x0d2719)),
            wait: (c(0xd6d0c3), c(0x223640)),
            warn: (c(0xe3b93f), c(0x2c2000)),
        }
    } else {
        Tones {
            ink: c(0x3b4e58),
            line: c(0xd6d0c3),
            rail: c(0xd6d0c3),
            mark: c(0xc96f0a),
            quiet: c(0xe4dfd3),
            off: (c(0x7f8e93), c(0xd6d0c3)),
            knob: c(0x7f8e93),
            good: (c(0x256b45), c(0xe0f2e7)),
            wait: (c(0x3b4e58), c(0xeeeae0)),
            warn: (c(0x7a5a00), c(0xfaefcb)),
        }
    }
}

/// How something stands: its icon, and the tones of its badge.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum State {
    Good,
    Wait,
    Warn,
    Unknown,
}

impl State {
    fn tones(self, p: &Palette) -> (Hsla, Hsla) {
        let t = tones(p);
        match self {
            State::Good => t.good,
            State::Warn => t.warn,
            State::Wait | State::Unknown => t.wait,
        }
    }

    pub fn icon(self, p: &Palette) -> Div {
        let icon = match self {
            State::Good => L::CircleCheck,
            State::Wait => L::LoaderCircle,
            State::Warn => L::TriangleAlert,
            State::Unknown => L::Minus,
        };
        h_flex().size(px(24.)).flex_shrink_0().justify_center().child(Icon::new(icon).size(px(22.)).text_color(self.tones(p).0))
    }

    pub fn badge(self, text: impl Into<Para>, p: &Palette) -> Div {
        let (ink, ground) = self.tones(p);
        h_flex().flex_shrink_0().h(px(28.)).px_3().rounded(px(16.)).bg(ground).text_size(px(14.)).line_height(px(20.)).font_weight(FontWeight::MEDIUM).text_color(ink).child(para(text))
    }
}

/// A button of the setup.
pub fn act(id: impl Into<ElementId>, label: impl Into<Para>, look: Look, on: bool, p: &Palette) -> Stateful<Div> {
    let t = tones(p);
    let label = label.into();
    let (ink, fill) = match look {
        Look::Link if on => (p.accent, transparent_black()),
        Look::Link => (t.off.0, transparent_black()),
        _ if !on => t.off,
        Look::Primary => (p.accent_text, p.accent),
        Look::Plain => (p.text, t.quiet),
        Look::Danger => (p.danger, t.quiet),
    };
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.words())
        .min_h(px(44.))
        .px_4()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .text_size(px(16.))
        .line_height(px(24.))
        .font_weight(FontWeight::SEMIBOLD)
        .bg(fill)
        .text_color(ink)
        .when(on, |d| d.cursor_pointer().tab_index(0))
        .when(on && look == Look::Primary, |d| d.hover(|s| p.dialog_primary_hover(s)).active(|s| s.bg(p.dialog_colored_button(p.accent, true))))
        .when(on && look == Look::Link, |d| d.hover(|s| s.bg(p.hover)))
        .when(on && !matches!(look, Look::Primary | Look::Link), |d| d.hover(|s| s.opacity(0.85)))
        .child(para(label))
}

/// A row of the lists: one thing that is checked, or one that is chosen.
pub fn row(high: f32, side: f32, p: &Palette) -> Div {
    h_flex().w_full().min_h(px(high)).gap_4().px(px(side)).py_3().items_center().rounded(px(8.)).bg(p.card_bg)
}

/// A name with a line under it, taking the room there is.
pub fn said(name: impl Into<Para>, what: impl Into<Para>, p: &Palette) -> Div {
    v_flex()
        .flex_1()
        .min_w_0()
        .gap(px(2.))
        .child(div().text_size(px(16.)).line_height(px(24.)).font_weight(FontWeight::MEDIUM).text_color(p.text).child(para(name)))
        .child(div().text_size(px(14.)).line_height(px(20.)).text_color(tones(p).ink).child(para(what)))
}

/// The switch of a row, with its name for a screen reader. The row around it takes the click too.
pub fn toggle(id: &'static str, name: &'static str, on: bool, known: bool, p: &Palette) -> Stateful<Div> {
    let t = tones(p);
    h_flex()
        .id(id)
        .role(Role::Switch)
        .aria_label(name)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .h(px(44.))
        .px_1()
        .flex_shrink_0()
        .cursor_pointer()
        .tab_index(0)
        .when(!known, |s| s.opacity(0.45))
        .child(
            h_flex()
                .w(px(44.))
                .h(px(24.))
                .px(px(2.))
                .rounded_full()
                .border_2()
                .border_color(if on { p.accent } else { t.knob })
                .bg(if on { p.accent } else { p.card_bg })
                .when(on, |d| d.justify_end())
                .child(div().size(px(16.)).flex_shrink_0().rounded_full().bg(if on { p.card_bg } else { t.knob })),
        )
}

/// Qomra's mark and name for the title bar, `scale` device pixels to one.
pub fn lockup(arabic: bool, dark: bool, scale: f32) -> Option<(f32, Arc<RenderImage>)> {
    let (wide, svg) = if arabic { (103., include_str!("../../assets/qomra-lockup-ar.svg")) } else { (128., include_str!("../../assets/qomra-lockup-en.svg")) };
    let svg = if dark { svg.replace("#13232C", "#F6F3EC").replace("#C96F0A", "#F2A33A") } else { svg.to_string() };
    crate::brand::render_svg_image(&svg, (36. * scale).ceil() as u32).map(|i| (wide, i))
}

#[cfg(test)]
mod tests {
    use gpui_kit::rgb;

    use super::{ACCENTS, lockup, near};

    #[test]
    fn the_name_is_drawn_in_both_languages_and_modes() {
        for arabic in [false, true] {
            for dark in [false, true] {
                assert!(lockup(arabic, dark, 1.5).is_some_and(|(w, _)| w > 100.));
            }
        }
    }

    #[test]
    fn qomras_own_accents_are_known() {
        assert!(near(rgb(0x8f4e06).into(), ACCENTS[0]) && near(rgb(0xf2a33a).into(), ACCENTS[1]) && !near(rgb(0x8f4e06).into(), ACCENTS[1]));
    }
}
