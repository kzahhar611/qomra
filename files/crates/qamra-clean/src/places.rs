//! The places a scan looks in: a short list of folders known to hold only what programs make again. Nothing is searched for by name
//! across the disk, and a folder that is not there is left out.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::paths::is_link;
use crate::scan::{Group, Place, Take};

/// Temporary files younger than this stay: a program that is still at work may want them.
pub const TEMP_AGE: Duration = Duration::from_secs(24 * 3600);

/// Browsers built on Chromium, with their data under the local application data folder.
const CHROMIUM: [(&str, &[&str]); 7] = [
    ("Google Chrome", &["Google", "Chrome", "User Data"]),
    ("Microsoft Edge", &["Microsoft", "Edge", "User Data"]),
    ("Brave", &["BraveSoftware", "Brave-Browser", "User Data"]),
    ("Vivaldi", &["Vivaldi", "User Data"]),
    ("Chromium", &["Chromium", "User Data"]),
    ("Opera", &["Opera Software", "Opera Stable"]),
    ("Opera GX", &["Opera Software", "Opera GX Stable"]),
];

/// The caches of a Chromium profile that hold only copies of what sites sent. Not `Service Worker`, `IndexedDB` or `Local Storage`:
/// sites keep a user's own work there.
const CHROMIUM_CACHES: [&str; 3] = ["Cache", "Code Cache", "GPUCache"];

const GRAPHICS: [&[&str]; 4] = [&["D3DSCache"], &["NVIDIA", "DXCache"], &["NVIDIA", "GLCache"], &["AMD", "DxCache"]];

const REPORTS: [&[&str]; 2] = [&["CrashDumps"], &["Microsoft", "Windows", "WER", "ReportArchive"]];

fn below(dir: &Path, names: &[&str]) -> PathBuf {
    names.iter().fold(dir.to_path_buf(), |p, n| p.join(n))
}

fn real_dir(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && !is_link(&m))
}

/// Whether a folder in a Chromium browser's data is a user's profile.
fn is_profile(name: &str) -> bool {
    name == "Default" || name == "Guest Profile" || name.strip_prefix("Profile ").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn sub_dirs(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| real_dir(p)).collect();
    v.sort();
    v
}

/// The places under `local` (the local application data folder) and the temporary folders `temps`, those that are there.
/// `temps` have been checked already ([`crate::paths::temp_allowed`]).
pub fn known(local: &Path, temps: &[PathBuf]) -> Vec<Place> {
    let mut out: Vec<Place> = Vec::new();
    let items = |group, path: PathBuf, root: &Path| Place { group, path, root: root.to_path_buf(), take: Take::ItemsOlderThan(TEMP_AGE), owner: None };
    for t in temps.iter().filter(|t| real_dir(t)) {
        if !out.iter().any(|p| p.path == *t) {
            out.push(items(Group::AppTemp, t.clone(), t));
        }
    }
    let mut whole = |path: PathBuf, owner| {
        if real_dir(&path) {
            out.push(Place { group: Group::BrowserCache, path, root: local.to_path_buf(), take: Take::Whole, owner: Some(owner) });
        }
    };
    for (owner, names) in CHROMIUM {
        let data = below(local, names);
        // (Opera keeps its first profile in the folder itself)
        let own = owner.starts_with("Opera").then(|| data.clone());
        let profiles = sub_dirs(&data).into_iter().filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(is_profile));
        for profile in own.into_iter().chain(profiles) {
            for c in CHROMIUM_CACHES {
                whole(profile.join(c), owner);
            }
        }
    }
    for profile in sub_dirs(&below(local, &["Mozilla", "Firefox", "Profiles"])) {
        whole(profile.join("cache2"), "Firefox");
    }
    for (group, list) in [(Group::GraphicsCache, &GRAPHICS[..]), (Group::CrashReports, &REPORTS[..])] {
        for path in list.iter().map(|names| below(local, names)).filter(|p| real_dir(p)) {
            out.push(items(group, path, local));
        }
    }
    out
}

/// The folder an item of this place must lie in, for [`crate::paths::Rules::roots`].
pub fn allowed_in(place: &Place) -> Option<&Path> {
    match place.take {
        Take::Whole => place.path.parent(),
        Take::ItemsOlderThan(_) => Some(&place.path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::tests::Tree;

    #[test]
    fn only_the_caches_of_real_profiles() {
        let t = Tree::new("places");
        for f in [
            "local/Google/Chrome/User Data/Default/Cache/Cache_Data/data_0",
            "local/Google/Chrome/User Data/Default/Service Worker/CacheStorage/x",
            "local/Google/Chrome/User Data/Default/IndexedDB/x",
            "local/Google/Chrome/User Data/Default/History",
            "local/Google/Chrome/User Data/Profile 2/Code Cache/js/x",
            "local/Google/Chrome/User Data/Profile x/Cache/x",
            "local/Google/Chrome/User Data/System Profile/Cache/x",
            "local/Opera Software/Opera Stable/Cache/x",
            "local/Mozilla/Firefox/Profiles/ab.default/cache2/entries/x",
            "local/Mozilla/Firefox/Profiles/ab.default/places.sqlite",
            "local/CrashDumps/app.dmp",
            "local/SomeApp/Cache/x",
            "local/Temp/x",
        ] {
            t.file(f, 5, 9);
        }
        let local = t.at("local");
        let places = known(&local, &[local.join("Temp"), local.join("Temp"), local.join("Missing")]);
        let mut got: Vec<String> = places.iter().map(|p| p.path.strip_prefix(&local).unwrap().to_string_lossy().replace('\\', "/")).collect();
        got.sort();
        assert_eq!(
            got,
            [
                "CrashDumps",
                "Google/Chrome/User Data/Default/Cache",
                "Google/Chrome/User Data/Profile 2/Code Cache",
                "Mozilla/Firefox/Profiles/ab.default/cache2",
                "Opera Software/Opera Stable/Cache",
                "Temp",
            ]
        );
        for p in &places {
            let base = allowed_in(p).unwrap();
            assert!(p.path.starts_with(base) && p.path.starts_with(&p.root));
            assert_eq!(p.take == Take::Whole, p.group == Group::BrowserCache);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_cache_that_is_a_link_is_not_a_place() {
        let t = Tree::new("placelink");
        t.file("precious/x", 5, 9);
        t.file("local/Google/Chrome/User Data/Default/History", 5, 9);
        std::os::unix::fs::symlink(t.at("precious"), t.at("local/Google/Chrome/User Data/Default/Cache")).unwrap();
        assert!(known(&t.at("local"), &[]).is_empty());
    }
}
