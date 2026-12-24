//! Windows paths as text, so that every decision about them is tested on any system. Nothing here reads the disk.

/// One spelling per local path: lower case, back slashes, no `\\?\` or `\??\`, no quotes, no closing slash (`c:\` keeps its own).
/// `None` for what is no plain local path: a share, a relative path, `..`, a stream (`a.txt:x`), a wildcard, an unexpanded variable.
/// Such a path is never matched and never removed.
pub fn norm(path: &str) -> Option<String> {
    let mut s = path.trim().trim_matches('"').trim().replace('/', "\\");
    for prefix in [r"\\?\", r"\??\", r"\\.\"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.to_string();
        }
    }
    let b = s.as_bytes();
    if b.len() < 2 || !b[0].is_ascii_alphabetic() || b[1] != b':' || (b.len() > 2 && b[2] != b'\\') {
        return None;
    }
    let drive = (b[0] as char).to_ascii_lowercase();
    let mut out = format!("{drive}:");
    for part in s[2..].split('\\').filter(|p| !p.is_empty()) {
        // (Windows drops the dots and spaces at a name's end: a record says "Foo Inc." and the folder is "Foo Inc")
        let part = if part == "." || part == ".." { return None } else { part.trim_end_matches(['.', ' ']) };
        if part.is_empty() || part.chars().any(|c| c.is_control() || matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|' | '%')) {
            return None;
        }
        out.push('\\');
        out.push_str(&part.to_lowercase());
    }
    if out.len() == 2 {
        out.push('\\');
    }
    Some(out)
}

/// Whether `child` lies below `parent` (never the same path). Whole names only: `c:\app2` is not in `c:\app`.
pub fn inside(child: &str, parent: &str) -> bool {
    let (Some(c), Some(p)) = (norm(child), norm(parent)) else { return false };
    let p = p.trim_end_matches('\\');
    c.len() > p.len() + 1 && c.starts_with(p) && c.as_bytes()[p.len()] == b'\\'
}

pub fn same(a: &str, b: &str) -> bool {
    matches!((norm(a), norm(b)), (Some(a), Some(b)) if a == b)
}

pub fn same_or_inside(child: &str, parent: &str) -> bool {
    same(child, parent) || inside(child, parent)
}

/// The names below the drive: 0 for `c:\`, 1 for `c:\games`.
pub fn depth(path: &str) -> usize {
    norm(path).map_or(0, |p| p[2..].split('\\').filter(|s| !s.is_empty()).count())
}

/// The folder a path is in, in the path's own spelling.
pub fn parent(path: &str) -> Option<&str> {
    let p = path.trim_end_matches(['\\', '/']);
    let at = p.rfind(['\\', '/'])?;
    Some(if at == 2 { &p[..3] } else { &p[..at] })
}

pub fn name(path: &str) -> &str {
    let p = path.trim_end_matches(['\\', '/']);
    p.rfind(['\\', '/']).map_or(p, |at| &p[at + 1..])
}

pub fn join(dir: &str, name: &str) -> String {
    format!("{}\\{name}", dir.trim_end_matches(['\\', '/']))
}

pub fn is_exe(path: &str) -> bool {
    path.trim_end().to_ascii_lowercase().ends_with(".exe")
}

/// The program of a command line as services, tasks and uninstall records write it: quoted, or unquoted up to the first `.exe`
/// that ends a name (`C:\Program Files\A b\x.exe -k`). `None` when the line names no `.exe`.
pub fn program_of(command: &str) -> Option<String> {
    let c = command.trim();
    if let Some(rest) = c.strip_prefix('"') {
        let exe = &rest[..rest.find('"')?];
        return is_exe(exe).then(|| exe.trim().to_string());
    }
    let low = c.to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = low[from..].find(".exe") {
        let end = from + at + 4;
        if low[end..].chars().next().is_none_or(|c| c.is_whitespace() || matches!(c, ',' | '"' | '/')) {
            return Some(c[..end].to_string());
        }
        from = end;
    }
    None
}

/// What follows the program in a command line.
pub fn arguments_of(command: &str) -> String {
    let c = command.trim();
    let Some(exe) = program_of(c) else { return String::new() };
    let after = if let Some(rest) = c.strip_prefix('"') { &rest[rest.find('"').map_or(rest.len(), |i| i + 1)..] } else { &c[exe.len()..] };
    after.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_spelling_per_path() {
        assert_eq!(norm(r#""C:\Program Files\App\""#).as_deref(), Some(r"c:\program files\app"));
        assert_eq!(norm(r"\\?\C:/Foo//Bar ").as_deref(), Some(r"c:\foo\bar"));
        assert_eq!(norm(r"\??\C:\x\y.sys").as_deref(), Some(r"c:\x\y.sys"));
        assert_eq!(norm(r"C:\Foo Inc.\App").as_deref(), Some(r"c:\foo inc\app"));
        assert_eq!(norm("c:").as_deref(), Some(r"c:\"));
        assert_eq!(norm(r"C:\").as_deref(), Some(r"c:\"));
        for bad in ["", "app", r"\\server\share\x", r"C:foo", r"C:\a\..\Windows", r"C:\a:stream", r"%ProgramFiles%\x", r"C:\*", r"C:\ \x"] {
            assert_eq!(norm(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_folder_with_a_longer_name_is_another_folder() {
        assert!(inside(r"C:\App\x.exe", r"c:\app\"));
        assert!(!inside(r"C:\App2\x.exe", r"C:\App"));
        assert!(!inside(r"C:\App", r"C:\App"));
        assert!(inside(r"C:\App", r"C:\"));
        assert!(!inside(r"C:\App\..\Windows\x", r"C:\App"));
        assert!(!inside(r"C:\App\x", ""), "an empty record holds nothing");
    }

    #[test]
    fn parts() {
        assert_eq!(parent(r"C:\a\b\"), Some(r"C:\a"));
        assert_eq!(parent(r"C:\a"), Some(r"C:\"));
        assert_eq!(name(r"C:\a\B c\"), "B c");
        assert_eq!((depth(r"C:\"), depth(r"C:\a"), depth(r"C:\a\b")), (0, 1, 2));
    }

    #[test]
    fn programs_of_commands() {
        let p = |s: &str| program_of(s);
        assert_eq!(p(r#""C:\A b\x.exe" -k"#).as_deref(), Some(r"C:\A b\x.exe"));
        assert_eq!(p(r"C:\A b\x.exe -k netsvcs").as_deref(), Some(r"C:\A b\x.exe"));
        assert_eq!(p(r"C:\a.exe.d\x.exe /S").as_deref(), Some(r"C:\a.exe.d\x.exe"));
        assert_eq!(p(r"C:\x\driver.sys"), None);
        assert_eq!(p(r#""C:\x\broken.exe"#), None);
        assert_eq!(arguments_of(r#""C:\A b\x.exe" /S  /q"#), "/S  /q");
        assert_eq!(arguments_of(r"MsiExec.exe /I{AB}"), "/I{AB}");
    }
}
