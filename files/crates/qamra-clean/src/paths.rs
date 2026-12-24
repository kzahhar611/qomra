//! Which paths may be touched at all. Text rules only, so they hold for a path before anything on the disk is asked.
//!
//! A path has to be a full one on a drive letter, written plainly: anything that could mean another place than it says (`..`, a
//! device name, a second stream, a network share, a name Windows would trim) is refused, not repaired.

use std::fmt;
use std::path::Path;

/// Why a path is not touched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Not a plain full path on a drive letter.
    NotPlain,
    /// The drive itself.
    Drive,
    /// Windows' own files, installed programs, or what Windows keeps at the top of a drive.
    System,
    /// A folder that has to stay (the user's own folders, a program's data folder), or one that holds such a folder.
    Kept,
    /// Not inside any of the places being cleaned.
    Outside,
    /// The way to it goes through a link, which could lead anywhere.
    Link,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Refusal::NotPlain => "not a plain full path",
            Refusal::Drive => "a whole drive",
            Refusal::System => "a system place",
            Refusal::Kept => "a folder that has to stay",
            Refusal::Outside => "outside the places being cleaned",
            Refusal::Link => "reached through a link",
        })
    }
}

impl std::error::Error for Refusal {}

/// A full path on a drive letter, in one spelling: `C:\a\b`, no closing backslash but the drive's own.
#[derive(Debug, Clone)]
pub struct WinPath {
    text: String,
    key: String,
}

impl PartialEq for WinPath {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}
impl Eq for WinPath {}

/// Names Windows reads as devices, whatever follows the first dot.
fn device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") {
        return true;
    }
    let mut c = stem.chars();
    let head: String = c.by_ref().take(3).collect();
    let rest: Vec<char> = c.collect();
    matches!(head.as_str(), "COM" | "LPT") && rest.len() == 1 && (rest[0].is_ascii_digit() || matches!(rest[0], '¹' | '²' | '³'))
}

impl WinPath {
    pub fn parse(text: &str) -> Result<WinPath, Refusal> {
        let t = text.strip_prefix(r"\\?\").unwrap_or(text).replace('/', "\\");
        let b = t.as_bytes();
        if b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' || b[2] != b'\\' {
            return Err(Refusal::NotPlain);
        }
        let mut out = format!("{}:\\", (b[0] as char).to_ascii_uppercase());
        let rest = &t[3..];
        let rest = rest.strip_suffix('\\').unwrap_or(rest);
        if !rest.is_empty() {
            for (i, name) in rest.split('\\').enumerate() {
                let bad = name.is_empty()
                    || name.ends_with(['.', ' '])
                    || name.chars().any(|c| c.is_control() || matches!(c, ':' | '"' | '<' | '>' | '|' | '*' | '?'))
                    || device_name(name);
                if bad {
                    return Err(Refusal::NotPlain);
                }
                if i > 0 {
                    out.push('\\');
                }
                out.push_str(name);
            }
        }
        let key = out.chars().flat_map(char::to_lowercase).collect();
        Ok(WinPath { text: out, key })
    }

    pub fn of(path: &Path) -> Result<WinPath, Refusal> {
        WinPath::parse(path.to_str().ok_or(Refusal::NotPlain)?)
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn is_drive(&self) -> bool {
        self.key.len() == 3
    }

    /// Below `dir`, not `dir` itself.
    pub fn inside(&self, dir: &WinPath) -> bool {
        match self.key.strip_prefix(&dir.key) {
            Some(rest) if dir.is_drive() => !rest.is_empty(),
            Some(rest) => rest.starts_with('\\'),
            None => false,
        }
    }

    /// The names under the drive, lower case.
    fn names(&self) -> impl Iterator<Item = &str> {
        self.key[3..].split('\\').filter(|n| !n.is_empty())
    }

    /// The last name, lower case.
    pub fn name(&self) -> &str {
        self.names().last().unwrap_or("")
    }
}

/// What Windows keeps at the top of any drive, by name: true for the item and for everything in it. The real Windows folder may have
/// another name; [`Rules::system`] carries it.
fn top_is_system(p: &WinPath) -> bool {
    let mut names = p.names();
    let Some(top) = names.next() else { return false };
    let alone = names.next().is_none();
    let folders = [
        "windows", "windows.old", "$recycle.bin", "system volume information", "recovery", "boot", "efi", "$windows.~bt", "$windows.~ws",
        "$winreagent", "$sysreset", "program files", "program files (x86)", "program files (arm)", "programdata", "config.msi", "msocache", "perflogs",
        "documents and settings",
    ];
    let files = ["pagefile.sys", "hiberfil.sys", "swapfile.sys", "bootmgr", "bootnxt", "bootsect.bak", "autoexec.bat", "config.sys", "ntldr", "ntdetect.com", "boot.ini"];
    folders.contains(&top) || (alone && (files.contains(&top) || top.starts_with("dumpstack.log")))
}

/// Where a piece of work may touch things.
#[derive(Debug, Clone, Default)]
pub struct Rules {
    /// Only what lies inside one of these.
    pub roots: Vec<WinPath>,
    /// Nothing in these, and not these themselves.
    pub system: Vec<WinPath>,
    /// These folders stay, and so does any folder that holds one. What is in them may go, when a root allows it.
    pub kept: Vec<WinPath>,
}

impl Rules {
    /// Whether `path` belongs to Windows or to installed programs.
    pub fn is_system(&self, path: &WinPath) -> bool {
        top_is_system(path) || self.system.iter().any(|s| path == s || path.inside(s))
    }

    /// `path` is one that may go to the Recycle Bin: a plain path, inside a root, not a system place, not a folder that stays.
    pub fn check(&self, path: &Path) -> Result<WinPath, Refusal> {
        let p = WinPath::of(path)?;
        if p.is_drive() {
            return Err(Refusal::Drive);
        }
        // (a folder that holds a system place goes with it)
        if self.is_system(&p) || self.system.iter().any(|s| s.inside(&p)) {
            return Err(Refusal::System);
        }
        if self.kept.iter().chain(&self.roots).any(|k| *k == p || k.inside(&p)) {
            return Err(Refusal::Kept);
        }
        if !self.roots.iter().any(|r| p.inside(r)) {
            return Err(Refusal::Outside);
        }
        Ok(p)
    }

    /// Whether `dir` may be a root at all: a scan never starts on a drive, in a system place or on a folder above one.
    pub fn root_allowed(&self, dir: &WinPath) -> Result<(), Refusal> {
        if dir.is_drive() {
            return Err(Refusal::Drive);
        }
        if self.is_system(dir) || self.system.iter().any(|s| s.inside(dir)) {
            return Err(Refusal::System);
        }
        Ok(())
    }
}

/// Whether `dir` (what TEMP says) may be cleaned as a folder of temporary files. TEMP is only a variable: a wrong one must not get a
/// folder of real work emptied, so the folder has to be called Temp or Tmp as well.
pub fn temp_allowed(dir: &WinPath, rules: &Rules) -> bool {
    matches!(dir.name(), "temp" | "tmp") && rules.root_allowed(dir).is_ok() && !rules.kept.iter().any(|k| k == dir || k.inside(dir))
}

/// Whether a link lies between `root` and `path` (`path` counted, `root` not), or `path` is not under `root` at all.
pub fn through_link(root: &Path, path: &Path) -> bool {
    let Ok(rest) = path.strip_prefix(root) else { return true };
    let mut at = root.to_path_buf();
    for name in rest.components() {
        if !matches!(name, std::path::Component::Normal(_)) {
            return true;
        }
        at.push(name);
        match std::fs::symlink_metadata(&at) {
            Ok(m) if !is_link(&m) => {}
            _ => return true,
        }
    }
    false
}

/// A symbolic link, a junction, or on Windows anything else marked as leading elsewhere.
pub fn is_link(m: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        m.file_type().is_symlink() || m.file_attributes() & REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    m.file_type().is_symlink()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> WinPath {
        WinPath::parse(s).unwrap_or_else(|e| panic!("{s}: {e}"))
    }

    fn rules() -> Rules {
        Rules {
            roots: vec![w(r"C:\Users\Mona\AppData\Local\Temp"), w(r"C:\Users\Mona\Downloads"), w(r"D:\Work\Temp")],
            system: vec![w(r"C:\Windows"), w(r"E:\WinNT")],
            kept: vec![w(r"C:\Users\Mona"), w(r"C:\Users\Mona\AppData\Local"), w(r"C:\Users\Mona\Downloads\Keep\Inner")],
        }
    }

    fn check(s: &str) -> Result<(), Refusal> {
        rules().check(Path::new(s)).map(|_| ())
    }

    #[test]
    fn one_spelling_for_one_place() {
        for s in [r"c:\users\mona\a.txt", r"C:\Users\Mona\A.TXT", r"\\?\C:\Users\Mona\a.txt", "C:/Users/Mona/a.txt"] {
            assert_eq!(w(s), w(r"C:\Users\Mona\a.txt"), "{s}");
        }
        assert_eq!(w(r"C:\Users\"), w(r"C:\Users"));
        assert_eq!(w(r"\\?\c:\Users\Mona").as_str(), r"C:\Users\Mona");
        assert!(w(r"C:\").is_drive());
        assert_eq!(w(r"C:\ملفات\تقرير يناير.docx").name(), "تقرير يناير.docx");
    }

    #[test]
    fn a_path_that_may_mean_another_place_is_refused() {
        for s in [
            "", "C:", "C:a", r"C:a\b", "a.txt", r"\Windows", r"..\a", r"C:\a\..\Windows", r"C:\a\.\b", r"C:\a\\b", r"C:\a\b\\", r"\\server\share\a",
            r"\\?\UNC\server\share\a", r"\\.\C:\a", r"\\?\Volume{0}\a", r"\\?\\C:\a", r"\??\C:\a", r"C:\a.", r"C:\a \b", r"C:\a...\b", r"C:\a:stream",
            r"C:\a\b::$DATA", r"C:\a*", r"C:\a?", "C:\\a\nb", "C:\\a\0", "C:\\a\"b", r"C:\nul", r"C:\a\NUL.txt", r"C:\com1", r"C:\Com9.log", r"C:\lpt¹", r"C:\aux ",
            r"1:\a", "é:\\a", "/home/a", r"C:\a|b",
        ] {
            assert_eq!(WinPath::parse(s).err(), Some(Refusal::NotPlain), "{s:?}");
        }
        // names that only look like a device
        for s in [r"C:\console", r"C:\com10", r"C:\com", r"C:\nullable.txt", r"C:\.git", r"C:\a..b"] {
            assert!(WinPath::parse(s).is_ok(), "{s}");
        }
    }

    #[test]
    fn inside_is_by_whole_names() {
        assert!(w(r"C:\a\b").inside(&w(r"C:\a")));
        assert!(w(r"C:\A\b").inside(&w(r"c:\a\")));
        assert!(!w(r"C:\ab").inside(&w(r"C:\a")));
        assert!(!w(r"C:\a").inside(&w(r"C:\a")));
        assert!(!w(r"D:\a\b").inside(&w(r"C:\a")));
        assert!(w(r"C:\a").inside(&w(r"C:\")));
        assert!(!w(r"C:\").inside(&w(r"C:\")));
    }

    #[test]
    fn only_items_inside_a_root_go() {
        assert_eq!(check(r"C:\Users\Mona\AppData\Local\Temp\a.tmp"), Ok(()));
        assert_eq!(check(r"c:\users\mona\appdata\local\temp\deep\er\a.tmp"), Ok(()));
        assert_eq!(check(r"D:\Work\Temp\x"), Ok(()));
        assert_eq!(check(r"C:\Users\Mona\AppData\Local\Temp2\a.tmp"), Err(Refusal::Outside));
        assert_eq!(check(r"C:\Users\Mona\Documents\a.docx"), Err(Refusal::Outside));
        assert_eq!(check(r"D:\Work\a.docx"), Err(Refusal::Outside));
        assert_eq!(check(r"C:\Users\Mona\AppData\Local\Temp\..\a"), Err(Refusal::NotPlain));
    }

    #[test]
    fn the_places_themselves_and_what_holds_them_stay() {
        assert_eq!(check(r"C:\Users\Mona\AppData\Local\Temp"), Err(Refusal::Kept), "a root is not its own item");
        assert_eq!(check(r"C:\Users\Mona\AppData\Local"), Err(Refusal::Kept));
        assert_eq!(check(r"C:\Users\Mona\AppData"), Err(Refusal::Kept), "it holds a kept folder");
        assert_eq!(check(r"C:\Users"), Err(Refusal::Kept));
        assert_eq!(check(r"C:\Users\Mona\Downloads\Keep"), Err(Refusal::Kept), "inside a root, but it holds a kept folder");
        assert_eq!(check(r"C:\Users\Mona\Downloads\Keep\Other"), Ok(()));
        assert_eq!(check(r"D:\Work"), Err(Refusal::Kept));
        assert_eq!(check(r"C:\"), Err(Refusal::Drive));
    }

    #[test]
    fn windows_and_programs_are_never_touched_whatever_the_roots_say() {
        let mut r = rules();
        r.roots = ["C", "D", "E"].iter().map(|d| w(&format!("{d}:\\"))).collect();
        r.kept.clear();
        for s in [
            r"C:\Windows", r"C:\WINDOWS\Temp\a.tmp", r"C:\Windows\System32\kernel32.dll", r"D:\Windows\a", r"E:\WinNT\system32", r"C:\Program Files\A\a.exe",
            r"C:\Program Files (x86)", r"C:\ProgramData\a", r"C:\$Recycle.Bin\S-1-5\$R1", r"C:\System Volume Information\x", r"C:\pagefile.sys", r"C:\hiberfil.sys",
            r"C:\bootmgr", r"C:\Recovery\x", r"C:\Windows.old\Users", r"C:\DumpStack.log.tmp",
        ] {
            assert_eq!(r.check(Path::new(s)).err(), Some(Refusal::System), "{s}");
        }
        // the same words elsewhere are ordinary names
        for s in [r"C:\Work\Windows\a", r"C:\Work\pagefile.sys", r"C:\WindowsApps2", r"D:\bootmgr2"] {
            assert!(r.check(Path::new(s)).is_ok(), "{s}");
        }
        r.system = vec![w(r"C:\Odd\Win")];
        assert_eq!(r.check(Path::new(r"C:\Odd")).err(), Some(Refusal::System), "it holds the Windows folder");
    }

    #[test]
    fn a_wrong_temp_variable_empties_nothing() {
        let r = rules();
        for s in [r"C:\Users\Mona\AppData\Local\Temp", r"D:\Temp", r"D:\x\TMP"] {
            assert!(temp_allowed(&w(s), &r), "{s}");
        }
        for s in [r"C:\", r"C:\Windows\Temp", r"C:\Users\Mona", r"C:\Users\Mona\Documents", r"C:\Users\Mona\AppData\Local", r"C:\Program Files\Temp"] {
            assert!(!temp_allowed(&w(s), &r), "{s}");
        }
        let holds = Rules { kept: vec![w(r"D:\Temp\Mona")], ..Rules::default() };
        assert!(!temp_allowed(&w(r"D:\Temp"), &holds), "a user's folder lies in it");
    }

    #[test]
    fn a_scan_does_not_start_on_a_drive_or_in_windows() {
        let r = rules();
        assert_eq!(r.root_allowed(&w(r"D:\")), Err(Refusal::Drive));
        assert_eq!(r.root_allowed(&w(r"C:\Windows\Temp")), Err(Refusal::System));
        assert_eq!(r.root_allowed(&w(r"C:\Users\Mona\Videos")), Ok(()));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_on_the_way_is_seen() {
        let t = crate::scan::tests::Tree::new("links");
        t.file("root/real/a.txt", 3, 100);
        t.file("other/b.txt", 3, 100);
        std::os::unix::fs::symlink(t.at("other"), t.at("root/way")).unwrap();
        let root = t.at("root");
        assert!(!through_link(&root, &t.at("root/real/a.txt")));
        assert!(through_link(&root, &t.at("root/way/b.txt")));
        assert!(through_link(&root, &t.at("root/way")));
        assert!(through_link(&root, &t.at("other/b.txt")), "not under it");
        assert!(through_link(&root, &t.at("root/missing")));
        assert!(through_link(&root, &root.join("real").join("..").join("way")));
    }
}
