//! A walk over the tags and the text of an office file's XML. Not a parser: these files are written by programs, and what is wanted
//! of them is their words. Anything odd is passed over, never an error, and nothing is built in memory.

pub enum Bit<'a> {
    /// An opening tag, without its namespace: name and everything written after it. `<a/>` gives an opening and a closing one.
    Open(&'a str, &'a str),
    Close(&'a str),
    Text(&'a str),
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// Calls `each` for every bit until it returns false.
pub fn walk<'a>(xml: &'a str, mut each: impl FnMut(Bit<'a>) -> bool) {
    let mut rest = xml;
    while !rest.is_empty() {
        let Some(at) = rest.find('<') else {
            each(Bit::Text(rest));
            return;
        };
        if at > 0 && !each(Bit::Text(&rest[..at])) {
            return;
        }
        rest = &rest[at..];
        let skip = |start: &str, end: &str| rest.starts_with(start).then(|| rest.find(end).map_or(rest.len(), |e| e + end.len()));
        if let Some(n) = skip("<!--", "-->").or_else(|| skip("<?", "?>")) {
            rest = &rest[n..];
            continue;
        }
        if let Some(body) = rest.strip_prefix("<![CDATA[") {
            let end = body.find("]]>").unwrap_or(body.len());
            if !each(Bit::Text(&body[..end])) {
                return;
            }
            rest = body[end..].strip_prefix("]]>").unwrap_or("");
            continue;
        }
        let Some(end) = rest.find('>') else { return };
        let tag = &rest[1..end];
        rest = &rest[end + 1..];
        let go_on = if let Some(name) = tag.strip_prefix('/') {
            each(Bit::Close(local(name.trim())))
        } else {
            let (tag, closed) = tag.strip_suffix('/').map_or((tag, false), |t| (t, true));
            let (name, attrs) = tag.split_once(|c: char| c.is_whitespace()).unwrap_or((tag, ""));
            let name = local(name);
            each(Bit::Open(name, attrs)) && (!closed || each(Bit::Close(name)))
        };
        if !go_on {
            return;
        }
    }
}

/// An attribute's value; `name` with its namespace when it has one (`r:id`), as written in the file.
pub fn attr(attrs: &str, name: &str) -> Option<String> {
    let mut rest = attrs;
    while let Some(eq) = rest.find('=') {
        let key = rest[..eq].trim();
        let after = rest[eq + 1..].trim_start();
        let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let body = &after[1..];
        let end = body.find(quote)?;
        if key == name || (!name.contains(':') && local(key) == name) {
            return Some(plain(&body[..end]));
        }
        rest = &body[end + 1..];
    }
    None
}

/// The text with its entities read.
pub fn plain(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.char_indices().take(12).find(|(_, c)| *c == ';').map(|(i, _)| i);
        let read = end.and_then(|e| {
            let c = match &rest[1..e] {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => ' ',
                n => {
                    let n = n.strip_prefix('#')?;
                    let v = n.strip_prefix(['x', 'X']).map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok())?;
                    char::from_u32(v)?
                }
            };
            Some((c, e + 1))
        });
        match read {
            Some((c, n)) => {
                out.push(c);
                rest = &rest[n..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_text_and_what_is_passed_over() {
        let mut got = Vec::new();
        walk("<?xml v?><w:p a=\"1\"><!-- <w:t>no</w:t> --><w:t>A &amp; B</w:t><w:br/><![CDATA[<c>]]></w:p>tail", |b| {
            got.push(match b {
                Bit::Open(n, a) => format!("+{n}{}", if a.is_empty() { String::new() } else { format!("[{a}]") }),
                Bit::Close(n) => format!("-{n}"),
                Bit::Text(t) => plain(t),
            });
            true
        });
        assert_eq!(got, ["+p[a=\"1\"]", "+t", "A & B", "-t", "+br", "-br", "<c>", "-p", "tail"]);
    }

    #[test]
    fn broken_input_ends_quietly() {
        for s in ["<", "<a", "a<", "<![CDATA[x", "<!--", "</", "<>", "&", "&#xFFFFFFF;", "&;", "ا&ب"] {
            walk(s, |b| {
                if let Bit::Text(t) = b {
                    let _ = plain(t);
                }
                true
            });
            let _ = (plain(s), attr(s, "a"));
        }
        assert_eq!(plain("&#1605;&#x631;&unknown;"), "مر&unknown;");
    }

    #[test]
    fn attributes() {
        let a = r#"name="ملخص &amp; أرقام" sheetId='1' r:id="rId2""#;
        assert_eq!(attr(a, "name").as_deref(), Some("ملخص & أرقام"));
        assert_eq!(attr(a, "r:id").as_deref(), Some("rId2"));
        assert_eq!(attr(a, "gone"), None);
    }
}
