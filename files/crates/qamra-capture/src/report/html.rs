use std::fmt::Write as _;

use base64::Engine as _;

use super::Guide;
use crate::{is_rtl, xml};

const STYLE: &str = "\
:root{color-scheme:light dark;--page:#f6f3ec;--card:#fffefa;--ink:#141a1f;--soft:#4b555c;--line:#d9d2c3;--mark:#8a4b08;--on:#fffefa}\
@media(prefers-color-scheme:dark){:root{--page:#14191d;--card:#1d2429;--ink:#f4f1ea;--soft:#b5bcc1;--line:#38434a;--mark:#e9a55a;--on:#14191d}}\
*{box-sizing:border-box}\
body{margin:0;background:var(--page);color:var(--ink);font:17px/1.65 'Segoe UI',Tahoma,Arial,sans-serif}\
main{max-width:860px;margin:0 auto;padding:48px 20px 80px}\
h1{font-size:32px;line-height:1.3;margin:0 0 8px;text-wrap:balance}\
.intro{color:var(--soft);margin:0 0 32px;white-space:pre-line}\
ol{list-style:none;margin:0;padding:0}\
li{background:var(--card);border:1px solid var(--line);border-radius:12px;padding:20px;margin:0 0 20px}\
h2{font-size:20px;line-height:1.4;margin:0;display:flex;gap:12px;align-items:flex-start}\
h2 b{flex:none;min-width:30px;height:30px;padding:0 6px;border-radius:15px;background:var(--mark);color:var(--on);font-size:16px;line-height:30px;text-align:center}\
li p{margin:6px 0 0;color:var(--soft);white-space:pre-line}\
img{display:block;max-width:100%;height:auto;margin:16px 0 0;border:1px solid var(--line);border-radius:8px}\
@media print{:root{--page:#fff;--card:#fff;--ink:#000;--soft:#333;--line:#bbb;--mark:#333;--on:#fff}main{max-width:none;padding:0}li{break-inside:avoid;border:0;padding:0 0 12px}}";

fn dir(text: &str, arabic: bool) -> &'static str {
    // (a text without a letter of its own, a number, reads the page's way)
    if is_rtl(text) || arabic && !text.chars().any(char::is_alphabetic) { "rtl" } else { "ltr" }
}

/// One file: the style and the pictures are inside it, and it asks the network for nothing.
pub fn write(g: &Guide) -> String {
    let (lang, way) = if g.arabic { ("ar", "rtl") } else { ("en", "ltr") };
    let title = xml(&g.title);
    let mut out = format!(
        "<!DOCTYPE html>\n<html lang=\"{lang}\" dir=\"{way}\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; img-src data:; style-src 'unsafe-inline'\">\n<title>{title}</title>\n<style>{STYLE}</style>\n</head>\n<body>\n<main>\n<h1 dir=\"{}\">{title}</h1>\n",
        dir(&g.title, g.arabic)
    );
    if !g.intro.trim().is_empty() {
        let _ = writeln!(out, "<p class=\"intro\" dir=\"{}\">{}</p>", dir(&g.intro, g.arabic), xml(g.intro.trim()));
    }
    out.push_str("<ol>\n");
    for (i, s) in g.steps.iter().enumerate() {
        let _ = write!(out, "<li>\n<h2><b>{}</b><span dir=\"{}\">{}</span></h2>\n", i + 1, dir(&s.title, g.arabic), xml(&s.title));
        if !s.detail.trim().is_empty() {
            let _ = writeln!(out, "<p dir=\"{}\">{}</p>", dir(&s.detail, g.arabic), xml(s.detail.trim()));
        }
        if let Some(p) = &s.picture {
            let _ = writeln!(out, "<img alt=\"{}\" width=\"{}\" height=\"{}\" src=\"data:image/png;base64,{}\">", xml(&s.title), p.w, p.h, base64::engine::general_purpose::STANDARD.encode(&p.png));
        }
        out.push_str("</li>\n");
    }
    out.push_str("</ol>\n</main>\n</body>\n</html>\n");
    out
}
