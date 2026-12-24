//! App, publisher and folder names, reduced to what can be compared.
//!
//! A wrong match here would send another app's data to the Recycle Bin, so everything errs towards "no match": names are compared
//! whole, short and common names never match by themselves, and signs that tell apps apart (`Notepad++`, `C#`) are kept.

/// Letters and digits of a name, lower case, with `+` and `#`: "7-Zip" is "7zip", "Notepad++" stays apart from "Notepad".
pub fn raw(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric() || matches!(c, '+' | '#')).flat_map(char::to_lowercase).collect()
}

fn is_version(t: &str) -> bool {
    let t = t.trim_start_matches(['v', 'V']);
    !t.is_empty() && t.chars().next().is_some_and(|c| c.is_ascii_digit()) && t.chars().all(|c| c.is_ascii_digit() || c == '.')
}

fn is_arch(t: &str) -> bool {
    matches!(t.to_ascii_lowercase().as_str(), "x64" | "x86" | "amd64" | "arm64" | "win32" | "win64" | "64-bit" | "32-bit" | "64bit" | "32bit" | "version" | "-")
}

/// A name without what follows it: brackets ("(x64 en-US)"), the version and the architecture at its end.
fn trimmed(name: &str) -> String {
    let mut out = String::new();
    let mut deep = 0u32;
    for c in name.chars() {
        match c {
            '(' | '[' => deep += 1,
            ')' | ']' => deep = deep.saturating_sub(1),
            c if deep == 0 => out.push(c),
            _ => {}
        }
    }
    let mut words: Vec<&str> = out.split_whitespace().collect();
    while words.len() > 1 && words.last().is_some_and(|w| is_version(w) || is_arch(w)) {
        words.pop();
    }
    words.join(" ")
}

/// An app's name for comparing: "Mozilla Firefox 131.0 (x64 en-US)" is "mozillafirefox".
pub fn key(name: &str) -> String {
    raw(&trimmed(name))
}

/// A publisher's name without the company's legal form: "Spotify AB" is "spotify".
pub fn publisher(name: &str) -> String {
    const LEGAL: &[&str] = &[
        "inc", "incorporated", "llc", "ltd", "limited", "co", "corp", "corporation", "company", "gmbh", "ag", "ab", "sa", "sas", "srl", "sarl", "bv", "oy", "as", "pty", "plc", "kg", "kft",
        "oü", "aps", "spa", "the",
    ];
    let mut words: Vec<String> = name.split(|c: char| c.is_whitespace() || c == ',').map(raw).filter(|w| !w.is_empty()).collect();
    while words.len() > 1 && words.last().is_some_and(|w| LEGAL.contains(&w.as_str())) {
        words.pop();
    }
    words.concat()
}

/// The app's key without its publisher in front: "Google Chrome" by Google is "chrome". `None` when nothing is taken off or left.
pub fn without_publisher(key: &str, publisher: &str) -> Option<String> {
    if publisher.is_empty() {
        return None;
    }
    key.strip_prefix(publisher).filter(|r| !r.is_empty()).map(str::to_string)
}

/// Names that many apps use for their folders and keys, and names that belong to Windows: none says whose a folder is.
pub fn generic(key: &str) -> bool {
    const COMMON: &[&str] = &[
        "app", "apps", "application", "applications", "appdata", "assistant", "audio", "backup", "backups", "beta", "bin", "browser", "cache", "caches", "chat", "client", "common", "commonfiles",
        "config", "crashdumps", "crashreports", "data", "database", "default", "desktop", "dev", "docs", "documents", "download", "downloader", "downloads", "drivers", "editor", "explorer", "files",
        "fonts", "game", "games", "google", "helper", "home", "images", "install", "installer", "intel", "java", "launcher", "lib", "local", "logs", "mail", "main", "manager", "media", "microsoft",
        "music", "network", "notes", "office", "packages", "photos", "pictures", "player", "plugins", "portable", "profiles", "program", "programfiles", "programs", "projects", "public", "roaming",
        "runtime", "saves", "savedgames", "sdk", "server", "service", "services", "settings", "setup", "shared", "software", "steamapps", "store", "studio", "support", "system", "system32", "temp",
        "templates", "test", "themes", "tmp", "tool", "tools", "uninstall", "uninstaller", "unins000", "update", "updater", "updates", "user", "users", "utilities", "video", "videos", "viewer",
        "windows", "work", "workspace",
    ];
    COMMON.contains(&key) || key.chars().all(|c| c.is_ascii_digit())
}

/// A name that can say by itself whose a folder is: long enough, and not one that many apps share.
pub fn distinctive(key: &str) -> bool {
    key.chars().count() >= 4 && !generic(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_and_architectures_are_not_the_name() {
        assert_eq!(key("Mozilla Firefox 131.0 (x64 en-US)"), "mozillafirefox");
        assert_eq!(key("7-Zip 23.01 (x64)"), "7zip");
        assert_eq!(key("Python 3.12.1 (64-bit)"), "python");
        assert_eq!(key("Foo version 2.1 x64"), "foo");
        assert_eq!(key("2048"), "2048", "a name that is a number stays");
        assert_eq!(key("Office 2016"), "office");
        assert_eq!(key("محرر الصور 4.2"), "محررالصور");
    }

    #[test]
    fn signs_that_tell_apps_apart_stay() {
        assert_ne!(key("Notepad++ (64-bit x64)"), key("Notepad"));
        assert_eq!(key("Notepad++ (64-bit x64)"), "notepad++");
    }

    #[test]
    fn publishers_lose_their_legal_form_only() {
        assert_eq!(publisher("Spotify AB"), "spotify");
        assert_eq!(publisher("Google LLC"), "google");
        assert_eq!(publisher("Foo Software Co., Ltd."), "foosoftware");
        assert_eq!(publisher("AB"), "ab", "never emptied");
        assert_eq!(without_publisher("googlechrome", "google").as_deref(), Some("chrome"));
        assert_eq!(without_publisher("spotify", "spotify"), None);
        assert_eq!(without_publisher("spotify", ""), None);
    }

    #[test]
    fn short_and_common_names_say_nothing() {
        for n in ["", "vlc", "app", "game", "update", "microsoft", "2048", "photos", "java", "windows", "workspace"] {
            assert!(!distinctive(n), "{n}");
        }
        for n in ["obsidian", "7zip", "notepad++"] {
            assert!(distinctive(n), "{n}");
        }
    }

    #[test]
    fn names_every_installer_uses_are_common() {
        for n in ["app", "workspace", "microsoft", "setup", "unins000"] {
            assert!(generic(n), "{n}");
        }
    }
}
