//! Buy me a coffee (SC-98): how to support Qomra, for whoever looks for it. The page opens only by a click, nothing else in Qomra asks
//! for money or knows whether anybody gave any (BRL-31), and the page itself calls no server.

use std::sync::{Arc, OnceLock};

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use rf_core::qamra::{Page, tr};

use super::about::{back, open_web};
use super::cleaning::parts::{Look, button, head, page, row, sub, title};
use super::text::para;
use crate::theme::{self, Palette};

const INSTAPAY: &str = "https://ipn.eg/S/kzahharbm/instapay/3qA3Xq";
const ADDRESS: &str = "kzahharbm@instapay";
const SPONSORS: &str = "https://github.com/sponsors/kzahhar611";

/// InstaPay's own picture, as it gave it: 745 by 974.
fn qr() -> Arc<Image> {
    static QR: OnceLock<Arc<Image>> = OnceLock::new();
    QR.get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Png, include_bytes!("../../assets/instapay-qr.png").to_vec()))).clone()
}

pub(super) fn view(cx: &mut App) -> AnyView {
    cx.new(|_| SupportView { copied: false }).into()
}

struct SupportView {
    copied: bool,
}

fn frame(p: &Palette) -> Div {
    div().w_full().max_w(px(680.)).p_8().rounded(theme::RADIUS).bg(p.card_bg).border_1().border_color(p.border)
}

impl SupportView {
    fn instapay(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let how = v_flex()
            .flex_1()
            .min_w(px(260.))
            .gap_4()
            .child(head(tr("من مصر: InstaPay", "From Egypt: InstaPay"), tr("افتح اللينك من موبايلك، أو صوّر الـ QR من تطبيق InstaPay.", "Open the link on your phone, or scan the QR in the InstaPay app."), p))
            .child(
                v_flex()
                    .gap_1()
                    .child(sub(tr("حوّل للعنوان ده بس", "Send only to this address"), p))
                    .child(div().font_weight(FontWeight::MEDIUM).text_color(p.text).child(para(ADDRESS))),
            )
            .child(
                row()
                    .child(button("sp-open", tr("افتح InstaPay", "Open InstaPay"), Look::Primary, true, p).on_click(|_, _, _| open_web(INSTAPAY.into())))
                    .child(button("sp-copy", if self.copied { tr("اتنسخ", "Copied") } else { tr("انسخ العنوان", "Copy address") }, Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(ADDRESS.into()));
                        v.copied = true;
                        cx.notify();
                    }))),
            );
        // (white around it in dark mode too: a camera needs the picture as it is)
        let picture = div()
            .id("sp-qr")
            .role(Role::Image)
            .aria_label(tr("كود QR للتحويل على InstaPay", "QR code for sending with InstaPay"))
            .flex_shrink_0()
            .child(img(qr()).w(px(240.)).h(px(240. * 974. / 745.)));
        frame(p).child(h_flex().w_full().gap_8().items_center().flex_wrap().child(how).child(picture))
    }
}

impl Render for SupportView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        let abroad = frame(&p).child(
            v_flex()
                .gap_4()
                .child(head(
                    tr("من بره مصر", "From outside Egypt"),
                    tr("ادفع بالكارت من GitHub Sponsors، مرة واحدة أو كل شهر.", "Pay by card through GitHub Sponsors, once or every month."),
                    &p,
                ))
                .child(row().child(button("sp-sponsors", tr("ادعم من GitHub Sponsors", "Support on GitHub Sponsors"), Look::Primary, true, &p).on_click(|_, _, _| open_web(SPONSORS.into())))),
        );
        let inner = v_flex()
            .child(back(&p))
            .child(title(Page::Support.title(), &p))
            .child(head(
                tr("قمرة مجانية ومفتوحة المصدر، وهتفضل كده", "Qomra is free and open source, and it stays that way"),
                tr(
                    "لو فادتك وحابب تساعد، دعمك بيغطي مصاريف التطوير والاستضافة. اختياري بالكامل، وكل المميزات متاحة للكل.",
                    "If it helped you, your support covers development and hosting. It is optional, and every feature is open to everyone.",
                ),
                &p,
            ))
            .child(self.instapay(&p, cx))
            .child(abroad);
        page("support-page", &p, inner)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_qr_is_the_picture_instapay_gave() {
        let png = include_bytes!("../../assets/instapay-qr.png");
        // the size the page keeps to: width and height stand at bytes 16 and 20 of a PNG
        assert_eq!((&png[16..20], &png[20..24]), (&745u32.to_be_bytes()[..], &974u32.to_be_bytes()[..]));
    }
}
