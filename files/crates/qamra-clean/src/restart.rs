//! What Windows does at the next restart, before any program starts: a list in the registry (`PendingFileRenameOperations`) of pairs
//! (this file, its new name), an empty new name meaning delete. Windows' own updates and installers write there too, so this list is
//! read with care and changed only by taking out exactly the pairs Qomra put in.
//!
//! The list is a run of texts each closed by a zero, with one more zero at the end. An empty text is an ordinary part of it here,
//! which is why no ordinary reader of such lists may be used: it would stop at the first delete and lose the rest.

use std::path::{Path, PathBuf};

use crate::paths::{Rules, WinPath};

/// The first argument of the copy of Qomra started with administrator rights.
pub const ARG: &str = "--qamra-at-restart";

/// One piece of work: the source and the new name as they are stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pair {
    pub from: Vec<u16>,
    pub to: Vec<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Broken;

/// Reads the list. `Broken` when it is not made as it should be: then it is not to be changed.
pub fn parse(value: &[u16]) -> Result<Vec<Pair>, Broken> {
    let mut out = Vec::new();
    let mut at = 0;
    let text = |at: &mut usize| -> Result<Vec<u16>, Broken> {
        let end = value[*at..].iter().position(|&c| c == 0).ok_or(Broken)? + *at;
        let t = value[*at..end].to_vec();
        *at = end + 1;
        Ok(t)
    };
    while at < value.len() {
        let from = text(&mut at)?;
        if from.is_empty() {
            // the closing zero: only zeros may follow
            return if value[at..].iter().all(|&c| c == 0) { Ok(out) } else { Err(Broken) };
        }
        let to = text(&mut at)?;
        out.push(Pair { from, to });
    }
    Ok(out)
}

/// The list as it is stored. `None` for an empty one: then there is no value at all.
pub fn write(pairs: &[Pair]) -> Option<Vec<u16>> {
    if pairs.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for p in pairs {
        out.extend_from_slice(&p.from);
        out.push(0);
        out.extend_from_slice(&p.to);
        out.push(0);
    }
    out.push(0);
    Some(out)
}

/// The path a stored source names, when it is a plain one on a drive.
pub fn source(p: &Pair) -> Option<WinPath> {
    let s = String::from_utf16(&p.from).ok()?;
    WinPath::parse(s.strip_prefix(r"\??\")?).ok()
}

/// Whether the pair deletes exactly `path`.
fn deletes(p: &Pair, path: &WinPath) -> bool {
    p.to.is_empty() && source(p).as_ref() == Some(path)
}

/// Whether `path` waits to be deleted.
pub fn waits(pairs: &[Pair], path: &WinPath) -> bool {
    pairs.iter().any(|p| deletes(p, path))
}

/// The list without the deletes of `paths`, everything else as it was and in its order. `None` when nothing was there to take out.
pub fn without(pairs: &[Pair], paths: &[WinPath]) -> Option<Vec<Pair>> {
    let left: Vec<Pair> = pairs.iter().filter(|p| !paths.iter().any(|x| deletes(p, x))).cloned().collect();
    (left.len() < pairs.len()).then_some(left)
}

/// Whether some work at the next restart reads or writes `path` or something in it: such an item must not be cleaned away.
pub fn wanted(pairs: &[Pair], path: &WinPath) -> bool {
    pairs.iter().any(|p| {
        let to = String::from_utf16(&p.to).ok().and_then(|s| WinPath::parse(s.trim_start_matches('!').strip_prefix(r"\??\")?).ok());
        [source(p), to].into_iter().flatten().any(|x| x == *path || x.inside(path))
    })
}

/// What the elevated copy is asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Delete(PathBuf),
    Cancel(Vec<PathBuf>),
}

/// The request as arguments after [`ARG`].
pub fn arguments(r: &Request) -> Vec<String> {
    let text = |p: &Path| p.to_string_lossy().into_owned();
    match r {
        Request::Delete(p) => vec!["delete".into(), text(p)],
        Request::Cancel(ps) => std::iter::once("cancel".to_string()).chain(ps.iter().map(|p| text(p))).collect(),
    }
}

/// The command line of the elevated copy. `None` when a path is not a plain one: it is then not passed at all. A plain path has no
/// quote in it and does not end with a backslash, so a pair of quotes around it is enough.
pub fn command_line(r: &Request) -> Option<String> {
    let mut line = String::from(ARG);
    for (i, a) in arguments(r).into_iter().enumerate() {
        if i == 0 {
            line.push(' ');
            line.push_str(&a);
            continue;
        }
        let p = WinPath::parse(&a).ok().filter(|p| !p.is_drive())?;
        line.push_str(&format!(" \"{}\"", p.as_str()));
    }
    (arguments(r).len() > 1).then_some(line)
}

/// Reads the arguments back in the elevated copy, which believes nothing it is given: a plain path, not a drive, not a system place.
pub fn read_arguments(args: &[String], rules: &Rules) -> Option<Request> {
    let paths = args.get(1..)?.iter().map(|a| WinPath::parse(a).ok().filter(|p| crate::lock::may_delete(p, rules))).collect::<Option<Vec<_>>>()?;
    let path = |p: &WinPath| PathBuf::from(p.as_str());
    match (args[0].as_str(), &paths[..]) {
        ("delete", [one]) => Some(Request::Delete(path(one))),
        ("cancel", [_, ..]) => Some(Request::Cancel(paths.iter().map(path).collect())),
        _ => None,
    }
}

/// The files Qomra asked Windows to delete, kept beside its settings: Windows' list does not say who added what.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Ours {
    pub delete: Vec<PathBuf>,
}

impl Ours {
    pub fn load(file: &Path) -> Ours {
        std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let new = file.with_extension("new");
        std::fs::write(&new, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&new, file)
    }

    pub fn add(&mut self, path: PathBuf) {
        if !self.delete.contains(&path) {
            self.delete.push(path);
        }
    }

    /// Those still waiting. The others were done at a restart, or taken out by someone else.
    pub fn still_waiting(&self, pairs: &[Pair]) -> Ours {
        Ours { delete: self.delete.iter().filter(|p| WinPath::of(p).is_ok_and(|p| waits(pairs, &p))).cloned().collect() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    /// `|` for a zero.
    fn value(s: &str) -> Vec<u16> {
        u(s).into_iter().map(|c| if c == b'|' as u16 { 0 } else { c }).collect()
    }

    fn w(s: &str) -> WinPath {
        WinPath::parse(s).unwrap()
    }

    const LIST: &str = r"\??\C:\Windows\Temp\upd.dll||\??\C:\new.dll|!\??\C:\Windows\System32\old.dll|\??\C:\Users\Mona\تقرير يناير.docx||\??\D:\a.tmp|||";

    #[test]
    fn a_list_with_deletes_in_the_middle_is_read_whole_and_written_back_the_same() {
        let v = value(LIST);
        let pairs = parse(&v).unwrap();
        assert_eq!(pairs.len(), 4);
        assert_eq!(pairs[1].to, u(r"!\??\C:\Windows\System32\old.dll"));
        assert_eq!(write(&pairs).unwrap(), v);
        assert_eq!(parse(&[]).unwrap(), []);
        assert_eq!(parse(&[0]).unwrap(), []);
        assert_eq!(parse(&[0, 0]).unwrap(), []);
        assert_eq!(write(&[]), None);
    }

    #[test]
    fn a_broken_list_is_not_touched() {
        for s in [r"\??\C:\a", r"\??\C:\a|", r"\??\C:\a|\??\C:\b", r"|\??\C:\a||", r"\??\C:\a|||\??\C:\b||"] {
            assert_eq!(parse(&value(s)), Err(Broken), "{s}");
        }
    }

    #[test]
    fn only_the_exact_delete_is_taken_out() {
        let pairs = parse(&value(LIST)).unwrap();
        let left = without(&pairs, &[w(r"c:\users\mona\تقرير يناير.docx")]).unwrap();
        assert_eq!(left, [pairs[0].clone(), pairs[1].clone(), pairs[3].clone()]);
        // a rename of that file is not a delete of it, a folder above it is not it, and a missing one changes nothing
        for s in [r"C:\new.dll", r"C:\Users\Mona", r"C:\Users\Mona\other.docx"] {
            assert_eq!(without(&pairs, &[w(s)]), None, "{s}");
        }
        assert!(waits(&pairs, &w(r"D:\a.tmp")));
        assert!(!waits(&pairs, &w(r"C:\new.dll")));
    }

    #[test]
    fn what_an_installer_still_needs_is_kept() {
        let pairs = parse(&value(r"\??\C:\T\setup\new.dll|!\??\C:\P\old.dll||")).unwrap();
        for s in [r"C:\T\setup\new.dll", r"C:\T\setup", r"C:\P"] {
            assert!(wanted(&pairs, &w(s)), "{s}");
        }
        assert!(!wanted(&pairs, &w(r"C:\T\setup2")));
    }

    #[test]
    fn the_elevated_copy_takes_plain_paths_outside_windows_only() {
        let rules = Rules { system: vec![w(r"C:\Windows")], ..Rules::default() };
        let go = |a: &[&str]| read_arguments(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &rules);
        assert_eq!(go(&["delete", r"D:\a b.txt"]), Some(Request::Delete(PathBuf::from(r"D:\a b.txt"))));
        assert_eq!(go(&["cancel", r"D:\a", r"D:\b"]), Some(Request::Cancel(vec![PathBuf::from(r"D:\a"), PathBuf::from(r"D:\b")])));
        for bad in [
            &[][..], &["delete"], &["cancel"], &["delete", r"D:\a", r"D:\b"], &["format", r"D:\a"], &["delete", r"D:\"], &["delete", r"C:\Windows\a.dll"],
            &["delete", r"D:\x\..\..\Windows\a"], &["delete", r"\\server\s\a"], &["cancel", r"D:\a", r"C:\Windows\a"], &["delete", "a.txt"],
        ] {
            assert_eq!(go(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_command_line_carries_plain_paths_only() {
        let del = |s: &str| command_line(&Request::Delete(PathBuf::from(s)));
        assert_eq!(del(r"C:\My Files\a.txt").as_deref(), Some(r#"--qamra-at-restart delete "C:\My Files\a.txt""#));
        for s in ["C:\\a\" delete \"C:\\b", r"C:\", "", r"C:\a\..\b", r"C:\a:b"] {
            assert_eq!(del(s), None, "{s}");
        }
        assert_eq!(command_line(&Request::Cancel(vec![])), None);
        assert_eq!(command_line(&Request::Cancel(vec![r"C:\a".into(), r"D:\b c".into()])).as_deref(), Some(r#"--qamra-at-restart cancel "C:\a" "D:\b c""#));
    }

    #[test]
    fn our_record_forgets_what_was_done() {
        let t = crate::scan::tests::Tree::new("ours");
        let file = t.at("data/restart.json");
        assert_eq!(Ours::load(&file), Ours::default());
        let mut o = Ours::default();
        o.add(PathBuf::from(r"D:\a.tmp"));
        o.add(PathBuf::from(r"D:\a.tmp"));
        o.add(PathBuf::from(r"D:\done.tmp"));
        assert_eq!(o.delete.len(), 2);
        o.save(&file).unwrap();
        assert_eq!(Ours::load(&file), o);
        assert_eq!(o.still_waiting(&parse(&value(LIST)).unwrap()).delete, [PathBuf::from(r"D:\a.tmp")]);
        std::fs::write(&file, b"not json").unwrap();
        assert_eq!(Ours::load(&file), Ours::default());
    }
}
