//! Which paths a step may touch. Decided here from plain text, never by the model.
//!
//! WHY text and not `std::path`: the rules are Windows' rules, and they are tested on Linux too. What only the disk knows (a link, a
//! short `PROGRA~1` name) is asked through [`crate::ops::Ops::real`] and then judged by these same rules.

use serde::{Deserialize, Serialize};

use crate::{say, visible};

/// A full path on a lettered drive, in one written form: `C:\Folder\file`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct WinPath(String);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Not `X:\...`: empty, relative, or a URL.
    NotFull,
    /// A share, or a `\\?\` / `\\.\` device path: both go around the checks.
    NetworkOrDevice,
    /// `..`, a stream (`file.txt:hidden`), a wildcard, a reserved name, a name ending in a dot or a space.
    BadName,
    /// A drive itself.
    Drive,
    /// Windows, programs, the recycle bin, and folders that hold them.
    System,
    /// The user's own top folders (Desktop, Documents ...) or a folder that holds them.
    HomeFolder,
    /// Keys and sign-in files.
    Secret,
    /// Not inside a folder the user picked for the assistant.
    NotPicked,
    /// The path passes through a link or a short name and really is somewhere else.
    Elsewhere,
}

impl Refusal {
    pub fn text(self) -> String {
        match self {
            Refusal::NotFull => say("المسار مش كامل.", "The path is not complete."),
            Refusal::NetworkOrDevice => say("ده مكان على الشبكة أو مسار خاص بالجهاز.", "This is a network place or a device path."),
            Refusal::BadName => say("الاسم ده مش مسموح بيه.", "This name is not allowed."),
            Refusal::Drive => say("ده الهارد كله.", "This is a whole drive."),
            Refusal::System => say("ده جزء من ويندوز أو من البرامج.", "This belongs to Windows or to installed programs."),
            Refusal::HomeFolder => say("ده فولدر أساسي من فولدراتك.", "This is one of your main folders."),
            Refusal::Secret => say("المكان ده فيه مفاتيح أو بيانات دخول.", "This place holds keys or sign-in data."),
            Refusal::NotPicked => say("ده بره الفولدرات اللي اخترتها للمساعد.", "This is outside the folders you picked for the assistant."),
            Refusal::Elsewhere => say("المسار ده بيوصل لمكان تاني.", "This path really leads somewhere else."),
        }
    }
}

/// Names Windows keeps for devices, with or without an extension.
fn reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$") {
        return true;
    }
    let digit = |rest: &str| rest.chars().count() == 1 && rest.chars().all(|c| matches!(c, '0'..='9' | '\u{B9}' | '\u{B2}' | '\u{B3}'));
    stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT")).is_some_and(digit)
}

/// A name for one file or folder: no separators, nothing Windows reads as something else.
pub fn good_name(name: &str) -> bool {
    !name.is_empty()
        && name.encode_utf16().count() <= 255
        && !name.ends_with(['.', ' '])
        && !name.chars().any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
        && !reserved(name)
}

impl WinPath {
    pub fn parse(text: &str) -> Result<WinPath, Refusal> {
        let text = text.replace('/', "\\");
        if text.starts_with("\\\\") {
            return Err(Refusal::NetworkOrDevice);
        }
        let bytes = text.as_bytes();
        if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\' {
            return Err(Refusal::NotFull);
        }
        if text.encode_utf16().count() > 32_000 {
            return Err(Refusal::BadName);
        }
        let mut out = format!("{}:", (bytes[0] as char).to_ascii_uppercase());
        for part in text[3..].split('\\').filter(|p| !p.is_empty()) {
            if !good_name(part) {
                return Err(Refusal::BadName);
            }
            out.push('\\');
            out.push_str(part);
        }
        if out.len() == 2 {
            out.push('\\');
        }
        Ok(WinPath(out))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
    pub fn to_path(&self) -> std::path::PathBuf {
        std::path::PathBuf::from(&self.0)
    }
    /// For the screen (see [`visible`]).
    pub fn shown(&self) -> String {
        visible(&self.0)
    }
    pub fn is_drive(&self) -> bool {
        self.0.len() == 3
    }
    pub fn drive(&self) -> char {
        self.0.chars().next().unwrap_or('?')
    }
    pub fn name(&self) -> &str {
        self.0.rsplit('\\').next().unwrap_or("")
    }
    pub fn parent(&self) -> Option<WinPath> {
        if self.is_drive() {
            return None;
        }
        let cut = self.0.rfind('\\')?;
        Some(WinPath(if cut == 2 { self.0[..3].to_string() } else { self.0[..cut].to_string() }))
    }
    pub fn join(&self, name: &str) -> Result<WinPath, Refusal> {
        if !good_name(name) {
            return Err(Refusal::BadName);
        }
        Ok(WinPath(format!("{}\\{name}", self.0.trim_end_matches('\\'))))
    }
    /// Lower case with a closing backslash: how two places are compared, so that `C:\WindowsApps` is not under `C:\Windows`.
    fn key(&self) -> String {
        format!("{}\\", self.0.trim_end_matches('\\').to_lowercase())
    }
    pub fn same(&self, other: &WinPath) -> bool {
        self.key() == other.key()
    }
    /// Strictly inside `dir`.
    pub fn inside(&self, dir: &WinPath) -> bool {
        let (me, dir) = (self.key(), dir.key());
        me != dir && me.starts_with(&dir)
    }
}

impl TryFrom<String> for WinPath {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        WinPath::parse(&s).map_err(|r| format!("{r:?}"))
    }
}
impl From<WinPath> for String {
    fn from(p: WinPath) -> String {
        p.0
    }
}

/// What this PC and this user add to the fixed rules.
#[derive(Clone, Debug, Default)]
pub struct Rules {
    /// Windows, Program Files, ProgramData ... as this PC names them: nothing in them, and no folder that holds them.
    pub system: Vec<WinPath>,
    /// The user's folder, Desktop, Documents ...: not the folder itself; what is in it is allowed.
    pub home: Vec<WinPath>,
    /// Places with keys and sign-in data, Qomra's own data among them: neither read nor changed.
    pub secret: Vec<WinPath>,
    /// The folders the user picked. Empty: none, so no file may be listed or changed.
    pub picked: Vec<WinPath>,
}

/// Folder names that are the system's directly under any drive's root (Windows on a second drive is still somebody's Windows).
const SYSTEM_AT_ROOT: [&str; 16] = [
    "windows", "windows.old", "program files", "program files (x86)", "programdata", "$recycle.bin", "system volume information", "recovery", "boot", "efi", "perflogs",
    "$winreagent", "$windows.~bt", "$windows.~ws", "msocache", "documents and settings",
];
const SYSTEM_FILES_AT_ROOT: [&str; 7] = ["pagefile.sys", "hiberfil.sys", "swapfile.sys", "bootmgr", "bootnxt", "ntldr", "dumpstack.log.tmp"];
/// Folders of keys and sign-in data wherever they are.
const SECRET_FOLDERS: [&str; 10] = [".ssh", ".gnupg", ".aws", ".azure", ".kube", ".codex", ".claude", ".gemini", ".docker", "credentials"];

impl Rules {
    /// The rules about the place alone, whoever asks.
    fn place(&self, p: &WinPath) -> Result<(), Refusal> {
        if p.is_drive() {
            return Err(Refusal::Drive);
        }
        let mut parts = p.0[3..].split('\\').map(str::to_lowercase);
        let first = parts.next().unwrap_or_default();
        if SYSTEM_AT_ROOT.contains(&first.as_str()) || SYSTEM_FILES_AT_ROOT.contains(&first.as_str()) {
            return Err(Refusal::System);
        }
        if self.system.iter().any(|s| p.same(s) || p.inside(s) || s.inside(p)) {
            return Err(Refusal::System);
        }
        if self.secret.iter().any(|s| p.same(s) || p.inside(s) || s.inside(p)) || std::iter::once(first).chain(parts).any(|n| SECRET_FOLDERS.contains(&n.as_str())) {
            return Err(Refusal::Secret);
        }
        Ok(())
    }

    /// May the item itself be moved, renamed or put in the Recycle Bin? It must be inside a picked folder; the picked folder itself
    /// is not a target either.
    pub fn may_change(&self, p: &WinPath) -> Result<(), Refusal> {
        self.place(p)?;
        if self.home.iter().any(|h| p.same(h) || h.inside(p)) {
            return Err(Refusal::HomeFolder);
        }
        if self.picked.iter().any(|d| p.inside(d)) { Ok(()) } else { Err(Refusal::NotPicked) }
    }

    /// May something be put into this folder?
    pub fn may_fill(&self, dir: &WinPath) -> Result<(), Refusal> {
        self.place(dir)?;
        if self.picked.iter().any(|d| dir.same(d) || dir.inside(d)) { Ok(()) } else { Err(Refusal::NotPicked) }
    }

    /// May its names and sizes be told to the model? Never file contents: no tool reads those.
    ///
    /// A picked folder may hold a place of keys (the user's own folder does): that place is left out of the answer ([`Rules::hides`]),
    /// it does not close the whole folder.
    pub fn may_list(&self, dir: &WinPath) -> Result<(), Refusal> {
        if self.hides(dir) {
            return Err(Refusal::Secret);
        }
        if self.picked.iter().any(|d| dir.same(d) || dir.inside(d)) { Ok(()) } else { Err(Refusal::NotPicked) }
    }

    /// A place whose names are left out of every answer.
    pub fn hides(&self, p: &WinPath) -> bool {
        self.secret.iter().any(|s| p.same(s) || p.inside(s)) || p.0[3..].split('\\').any(|n| SECRET_FOLDERS.contains(&n.to_lowercase().as_str()))
    }

    /// Can the user pick this folder for the assistant? A whole drive or Windows' folders cannot be.
    pub fn may_pick(&self, dir: &WinPath) -> Result<(), Refusal> {
        if dir.is_drive() {
            return Err(Refusal::Drive);
        }
        if self.hides(dir) {
            return Err(Refusal::Secret);
        }
        let first = dir.0[3..].split('\\').next().unwrap_or("").to_lowercase();
        if SYSTEM_AT_ROOT.contains(&first.as_str()) || self.system.iter().any(|s| dir.same(s) || dir.inside(s)) {
            return Err(Refusal::System);
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) fn wp(s: &str) -> WinPath {
    WinPath::parse(s).unwrap()
}

#[cfg(test)]
pub(crate) fn test_rules() -> Rules {
    Rules {
        system: vec![wp(r"C:\Windows"), wp(r"C:\Program Files"), wp(r"D:\Tools\Runtime")],
        home: vec![wp(r"C:\Users\sara"), wp(r"C:\Users\sara\Desktop"), wp(r"C:\Users\sara\Documents")],
        secret: vec![wp(r"C:\Users\sara\AppData\Roaming\Qomra")],
        picked: vec![wp(r"C:\Users\sara\Documents"), wp(r"D:\Work")],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_has_one_written_form() {
        assert_eq!(wp("c:/Users//sara/").as_str(), r"C:\Users\sara");
        assert_eq!(wp(r"d:\").as_str(), r"D:\");
        assert_eq!(wp(r"D:\a\b").parent().unwrap().as_str(), r"D:\a");
        assert_eq!(wp(r"D:\a").parent().unwrap().as_str(), r"D:\");
        assert_eq!(wp(r"D:\").parent(), None);
        assert_eq!(wp(r"D:\").join("x").unwrap().as_str(), r"D:\x");
    }

    #[test]
    fn paths_that_mean_something_else_are_refused() {
        for (text, why) in [
            ("", Refusal::NotFull),
            ("notes.txt", Refusal::NotFull),
            (r"C:notes.txt", Refusal::NotFull),
            (r"\Windows", Refusal::NotFull),
            (r"file:///C:/x", Refusal::NotFull),
            (r"%TEMP%\x", Refusal::NotFull),
            (r"\\server\share\x", Refusal::NetworkOrDevice),
            (r"\\?\C:\Windows", Refusal::NetworkOrDevice),
            (r"//./PhysicalDrive0", Refusal::NetworkOrDevice),
            (r"D:\Work\..\Windows", Refusal::BadName),
            (r"D:\Work\.\a", Refusal::BadName),
            (r"D:\Work\a.txt:hidden", Refusal::BadName),
            (r"D:\Work\*.txt", Refusal::BadName),
            (r"D:\Work\nul", Refusal::BadName),
            (r"D:\Work\com1.txt", Refusal::BadName),
            (r"D:\Work\name.", Refusal::BadName),
            (r"D:\Work\name ", Refusal::BadName),
            ("D:\\Work\\a\nb", Refusal::BadName),
        ] {
            assert_eq!(WinPath::parse(text), Err(why), "{text}");
        }
        assert!(WinPath::parse(r"D:\Work\com10.txt").is_ok());
        assert!(WinPath::parse(r"D:\Work\console.txt").is_ok());
    }

    #[test]
    fn only_what_is_inside_a_picked_folder_may_change() {
        let r = test_rules();
        assert_eq!(r.may_change(&wp(r"D:\Work\old.zip")), Ok(()));
        assert_eq!(r.may_change(&wp(r"d:\WORK\Sub\old.zip")), Ok(()));
        assert_eq!(r.may_change(&wp(r"D:\Work")), Err(Refusal::NotPicked), "not the picked folder itself");
        assert_eq!(r.may_change(&wp(r"D:\Workshop\a")), Err(Refusal::NotPicked), "a name that only starts the same");
        assert_eq!(r.may_change(&wp(r"C:\Users\sara\Pictures\a.png")), Err(Refusal::NotPicked));
        assert_eq!(Rules::default().may_change(&wp(r"D:\Work\a")), Err(Refusal::NotPicked), "nothing picked: nothing allowed");
    }

    #[test]
    fn the_system_is_refused_even_when_picked() {
        let mut r = test_rules();
        r.picked = vec![wp(r"C:\"), wp(r"D:\"), wp(r"E:\")];
        for p in [r"C:\Windows\System32\a.dll", r"C:\windows", r"C:\Program Files\App", r"E:\Windows\x", r"D:\$Recycle.Bin\S-1\x", r"C:\pagefile.sys", r"D:\Tools", r"D:\Tools\Runtime\a"] {
            assert_eq!(r.may_change(&wp(p)), Err(Refusal::System), "{p}");
        }
        assert_eq!(r.may_change(&wp(r"C:\")), Err(Refusal::Drive));
        assert_eq!(r.may_change(&wp(r"C:\Users\sara\Desktop")), Err(Refusal::HomeFolder));
        assert_eq!(r.may_change(&wp(r"C:\Users\sara\.ssh\id")), Err(Refusal::Secret));
        assert_eq!(r.may_change(&wp(r"C:\Users\sara\AppData\Roaming")), Err(Refusal::Secret), "it holds Qomra's own data");
        assert_eq!(r.may_change(&wp(r"C:\WindowsApps-mine\a")), Ok(()));
    }

    #[test]
    fn filling_and_listing_take_the_picked_folder_itself() {
        let r = test_rules();
        assert_eq!(r.may_fill(&wp(r"D:\Work")), Ok(()));
        assert_eq!(r.may_list(&wp(r"C:\Users\sara\Documents\Bills")), Ok(()));
        assert_eq!(r.may_list(&wp(r"C:\Users\sara")), Err(Refusal::NotPicked));
        assert_eq!(r.may_list(&wp(r"D:\Work\.ssh")), Err(Refusal::Secret));
        assert!(r.hides(&wp(r"D:\Work\.aws\config")));
    }

    #[test]
    fn a_drive_or_windows_cannot_be_picked() {
        let r = test_rules();
        assert_eq!(r.may_pick(&wp(r"D:\")), Err(Refusal::Drive));
        assert_eq!(r.may_pick(&wp(r"C:\Windows\Temp")), Err(Refusal::System));
        assert_eq!(r.may_pick(&wp(r"C:\Users\sara")), Ok(()));
    }
}
