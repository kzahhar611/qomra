use std::fmt::Write as _;

use super::Guide;

pub fn picture_name(step: usize) -> String {
    format!("step-{:02}", step + 1)
}

/// `text` as Markdown that shows it as it is: the signs with a meaning lose it, and one line stays one line.
fn plain(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\n' | '\r' | '\t' => out.push(' '),
            '<' => out.push_str("&lt;"),
            '&' => out.push_str("&amp;"),
            '\\' | '`' | '*' | '_' | '[' | ']' | '#' | '|' | '~' | '!' | '>' => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn write(g: &Guide, pictures: &str) -> String {
    let mut out = String::new();
    if g.arabic {
        // (Markdown has no direction of its own; GitHub and most readers take this one)
        out.push_str("<div dir=\"rtl\">\n\n");
    }
    let _ = writeln!(out, "# {}\n", plain(&g.title));
    let paragraphs = |out: &mut String, text: &str| {
        for l in text.lines().map(plain).filter(|l| !l.is_empty()) {
            let _ = writeln!(out, "{l}\n");
        }
    };
    paragraphs(&mut out, &g.intro);
    for (i, s) in g.steps.iter().enumerate() {
        let _ = writeln!(out, "## {}. {}\n", i + 1, plain(&s.title));
        paragraphs(&mut out, &s.detail);
        if s.picture.is_some() {
            let _ = writeln!(out, "![{}]({pictures}/{}.png)\n", plain(&s.title), picture_name(i));
        }
    }
    if g.arabic {
        out.push_str("</div>\n");
    }
    out
}
