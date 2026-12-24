//! What is known about an installed app and about the things that may belong to it. Plain data: nothing here asks Windows.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Hive {
    User,
    Machine,
}

/// Which half of a 64-bit Windows' registry: the 64-bit one, or the one 32-bit programs see.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum View {
    Native,
    Wow32,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct KeyRef {
    pub hive: Hive,
    pub view: View,
    /// Below the hive: `Software\Vendor\App`.
    pub path: String,
}

impl KeyRef {
    pub fn new(hive: Hive, view: View, path: impl Into<String>) -> Self {
        Self { hive, view, path: path.into() }
    }

    /// As people know it: `HKLM\SOFTWARE\WOW6432Node\Vendor\App`.
    pub fn shown(&self) -> String {
        format!("{}\\{}", if self.hive == Hive::User { "HKCU" } else { "HKLM" }, self.full())
    }

    /// The path as a 64-bit program sees it, which is what a `.reg` file needs.
    pub fn full(&self) -> String {
        if self.view == View::Wow32
            && let Some((first, rest)) = self.path.split_once('\\')
            && first.eq_ignore_ascii_case("software")
        {
            return format!("{first}\\WOW6432Node\\{rest}");
        }
        self.path.clone()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    /// An uninstall entry in the registry.
    Desktop,
    /// A Store package of this user.
    Store,
    /// A folder the user added: a program that runs without installing.
    Portable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Package {
    pub full_name: String,
    pub family: String,
    /// Windows' own package, or one it does not let go.
    pub system: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct App {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    pub version: String,
    pub publisher: String,
    /// The folder the install record names, as written.
    pub location: Option<String>,
    /// The maker's uninstall command, as written.
    pub uninstall: Option<String>,
    /// The product code when Windows Installer put it there.
    pub msi: Option<String>,
    /// The record's icon: a program or icon file, often the app's own program.
    pub icon: Option<String>,
    /// Bytes. From the record (an estimate of its installer) or measured.
    pub size: Option<u64>,
    /// Seconds since 1970.
    pub installed: Option<i64>,
    pub key: Option<KeyRef>,
    /// Windows' own list does not show it (a part of another app). It still counts when asking who else uses a folder.
    pub hidden: bool,
    /// The record says it cannot be removed.
    pub no_remove: bool,
    pub package: Option<Package>,
}

impl App {
    /// An empty desktop app with a name, for building one up.
    pub fn named(name: &str, publisher: &str) -> Self {
        Self {
            id: format!("test|{name}"),
            kind: Kind::Desktop,
            name: name.into(),
            version: String::new(),
            publisher: publisher.into(),
            location: None,
            uninstall: None,
            msi: None,
            icon: None,
            size: None,
            installed: None,
            key: None,
            hidden: false,
            no_remove: false,
            package: None,
        }
    }

    /// The program the uninstall command starts.
    pub fn uninstaller(&self) -> Option<String> {
        self.uninstall.as_deref().and_then(crate::winpath::program_of)
    }

    /// The file the record's icon comes from (`C:\x\app.exe,0`).
    pub fn icon_file(&self) -> Option<String> {
        let i = self.icon.as_deref()?.trim();
        let cut = match i.rsplit_once(',') {
            Some((file, n)) if n.trim().trim_start_matches('-').chars().all(|c| c.is_ascii_digit()) => file,
            _ => i,
        };
        Some(cut.trim().trim_matches('"').to_string()).filter(|s| !s.is_empty())
    }

    /// Which icon in [`Self::icon_file`] the record means (`,3`, or `,-101` for one by its number).
    pub fn icon_index(&self) -> i32 {
        self.icon.as_deref().and_then(|i| i.trim().rsplit_once(',')).and_then(|(_, n)| n.trim().parse().ok()).unwrap_or(0)
    }

    /// Whether the maker gave a way to remove it.
    pub fn has_uninstaller(&self) -> bool {
        self.msi.is_some() || self.uninstall.as_deref().is_some_and(|u| !u.trim().is_empty()) || self.package.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Service {
    pub name: String,
    pub title: String,
    /// The command it runs, as written.
    pub image: String,
    /// 2 automatic, 3 by hand, 4 off (0 and 1: drivers started with Windows).
    pub start: u32,
    pub driver: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Task {
    /// `\Vendor\Task name`.
    pub path: String,
    pub program: String,
    pub enabled: bool,
}

/// A start-up entry Windows keeps a switch for (`StartupApproved`), the one Task Manager flips.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Startup {
    pub name: String,
    pub program: String,
    pub enabled: bool,
    /// Where its switch is. `None`: this kind has none (RunOnce, a policy).
    pub switch: Option<KeyRef>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Shortcut {
    pub path: String,
    pub target: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rule {
    pub name: String,
    pub program: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Item {
    Folder(String),
    Key(KeyRef),
    Shortcut(Shortcut),
    Startup(Startup),
    Service(Service),
    Task(Task),
    Rule(Rule),
}

/// How sure we are that something belongs to the app (FR-1803).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Sure {
    Certain,
    Possible,
    /// Other apps use it too: never removed here.
    Shared,
}

/// Why something is linked to the app. The page writes it out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Why {
    InstallRecord,
    AddedByYou,
    UninstallerPlace,
    PackageRecord,
    NameAndPublisher,
    /// The folder's name alone.
    NameOnly,
    /// The record names the folder, but the folder's name says nothing of the app.
    RecordOnly,
    PublisherFolder,
    UsedByOthers,
    /// In Documents, Pictures...: may be the user's own work.
    YourFolders,
    RunsFromFolder,
    PointsToFolder,
    UninstallEntry,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub item: Item,
    pub sure: Sure,
    pub why: Why,
    /// Bytes, when measured.
    pub size: Option<u64>,
}

/// What removing a leftover does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Recycle,
    BackupAndDelete,
    /// Kept in place and switched off: Windows can be told to switch it on again.
    SwitchOff,
    /// Only shown.
    Nothing,
}

impl Link {
    pub fn act(&self) -> Act {
        match &self.item {
            _ if self.sure == Sure::Shared => Act::Nothing,
            Item::Folder(_) | Item::Shortcut(_) => Act::Recycle,
            Item::Key(_) => Act::BackupAndDelete,
            Item::Startup(s) if s.switch.is_some() && s.enabled => Act::SwitchOff,
            Item::Service(s) if !s.driver && s.start != 4 => Act::SwitchOff,
            Item::Task(t) if t.enabled => Act::SwitchOff,
            _ => Act::Nothing,
        }
    }

    /// Ticked when the review opens: certain items only (BRL-23).
    pub fn ticked(&self) -> bool {
        self.sure == Sure::Certain && self.act() != Act::Nothing
    }

    pub fn name(&self) -> String {
        match &self.item {
            Item::Folder(p) => crate::winpath::name(p).to_string(),
            Item::Key(k) => k.shown(),
            Item::Shortcut(s) => crate::winpath::name(&s.path).to_string(),
            Item::Startup(s) => s.name.clone(),
            Item::Service(s) => if s.title.is_empty() { s.name.clone() } else { s.title.clone() },
            Item::Task(t) => crate::winpath::name(&t.path).to_string(),
            Item::Rule(r) => r.name.clone(),
        }
    }

    /// The whole place of it, for a tooltip.
    pub fn place(&self) -> String {
        match &self.item {
            Item::Folder(p) => p.clone(),
            Item::Key(k) => k.shown(),
            Item::Shortcut(s) => s.path.clone(),
            Item::Startup(s) => s.program.clone(),
            Item::Service(s) => s.image.clone(),
            Item::Task(t) => format!("{} ({})", t.path, t.program),
            Item::Rule(r) => r.program.clone(),
        }
    }
}

/// What Windows runs and points to, read once for a scan.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub services: Vec<Service>,
    pub tasks: Vec<Task>,
    pub startup: Vec<Startup>,
    pub shortcuts: Vec<Shortcut>,
    /// `App Paths` entries: the key and the program it names.
    pub app_paths: Vec<(KeyRef, String)>,
    pub rules: Vec<Rule>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_icon_record_names_its_file() {
        let mut a = App::named("x", "");
        a.icon = Some(r#""C:\a, b\x.exe",-101"#.into());
        assert_eq!(a.icon_file().as_deref(), Some(r"C:\a, b\x.exe"));
        assert_eq!(a.icon_index(), -101);
        a.icon = Some(r"C:\a, b\x.ico".into());
        assert_eq!(a.icon_index(), 0);
        assert_eq!(a.icon_file().as_deref(), Some(r"C:\a, b\x.ico"));
    }

    #[test]
    fn a_32_bit_key_is_written_where_it_is() {
        assert_eq!(KeyRef::new(Hive::Machine, View::Wow32, r"SOFTWARE\Foo").shown(), r"HKLM\SOFTWARE\WOW6432Node\Foo");
        assert_eq!(KeyRef::new(Hive::User, View::Native, r"Software\Foo").shown(), r"HKCU\Software\Foo");
    }

    #[test]
    fn only_certain_things_are_ticked_and_shared_ones_cannot_be_removed() {
        let l = |sure| Link { item: Item::Folder(r"C:\x".into()), sure, why: Why::NameOnly, size: None };
        assert!(l(Sure::Certain).ticked());
        assert!(!l(Sure::Possible).ticked());
        assert_eq!(l(Sure::Possible).act(), Act::Recycle);
        assert_eq!(l(Sure::Shared).act(), Act::Nothing);
        let driver = Link { item: Item::Service(Service { name: "d".into(), title: String::new(), image: r"C:\x\d.sys".into(), start: 3, driver: true }), sure: Sure::Certain, why: Why::RunsFromFolder, size: None };
        assert_eq!(driver.act(), Act::Nothing, "drivers are never touched");
    }
}
