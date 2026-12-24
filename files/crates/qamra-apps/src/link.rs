//! Which folders, keys, services, tasks, start-up entries, shortcuts and firewall rules belong to an app, and how sure that is.
//!
//! The rule of the whole file: what is `Certain` is ticked for removal, so it needs two witnesses (a record that names the place and
//! a name that fits, or the app's and its publisher's name together) and no other installed app that could own the same thing.

use crate::guard::{self, Roots};
use crate::model::*;
use crate::names;
use crate::winpath::{self, depth, inside, join, name, norm, parent, same, same_or_inside};

/// The questions a scan asks the PC. The real one never follows links out of a folder.
pub trait Look {
    /// The names of the folders in a folder.
    fn dirs(&self, path: &str) -> Vec<String>;
    fn is_dir(&self, path: &str) -> bool;
    fn subkeys(&self, key: &KeyRef) -> Vec<String>;
    fn has_key(&self, key: &KeyRef) -> bool;
}

struct Names {
    /// Whole names that mean this app: with and without version, and without the publisher in front.
    keys: Vec<String>,
    publisher: String,
}

fn names_of(app: &App) -> Names {
    let key = names::key(&app.name);
    let raw = names::raw(&app.name);
    let publisher = names::publisher(&app.publisher);
    let mut keys = vec![key.clone()];
    keys.extend(names::without_publisher(&key, &publisher));
    keys.push(raw);
    keys.retain(|k| !k.is_empty());
    keys.dedup();
    Names { keys, publisher }
}

/// Two records of one installed product (a setup and the package inside it), rather than two apps.
fn same_product(a: &App, b: &App) -> bool {
    a.id == b.id
        || (names::raw(&a.name) == names::raw(&b.name)
            && a.version == b.version
            && a.publisher.eq_ignore_ascii_case(&b.publisher)
            && match (&a.location, &b.location) {
                (Some(x), Some(y)) => same(x, y),
                _ => true,
            })
}

fn others<'a>(app: &'a App, all: &'a [App]) -> impl Iterator<Item = &'a App> + Clone {
    all.iter().filter(move |o| !same_product(app, o))
}

/// Whether another installed app could own a folder or key called `folder`: one of the same name (another version, the 32-bit
/// copy), or one of the same publisher whose name begins alike ("Chrome" and "Chrome Beta").
fn another_owner(folder: &str, app: &Names, rest: &[Names]) -> bool {
    rest.iter().any(|o| {
        o.keys.iter().any(|k| k == folder)
            || (!app.publisher.is_empty() && o.publisher == app.publisher && o.keys.iter().any(|k| k.starts_with(folder) || (k.chars().count() >= 3 && folder.starts_with(k.as_str()))))
    })
}

/// What a folder's (or key's) name alone says. `under_publisher`: it lies in the publisher's own folder.
fn by_name(folder: &str, under_publisher: bool, app: &Names, rest: &[Names]) -> Option<(Sure, Why)> {
    let f = names::raw(folder);
    if !app.keys.contains(&f) {
        return None;
    }
    if under_publisher {
        if another_owner(&f, app, rest) {
            return Some((Sure::Shared, Why::UsedByOthers));
        }
        // ("Foo\Update", "Foo\7": the name says too little even there)
        let clear = !names::generic(&f) && f.chars().count() >= 3;
        return Some(if clear { (Sure::Certain, Why::NameAndPublisher) } else { (Sure::Possible, Why::NameOnly) });
    }
    if !names::distinctive(&f) {
        return None;
    }
    Some(if another_owner(&f, app, rest) { (Sure::Shared, Why::UsedByOthers) } else { (Sure::Possible, Why::NameOnly) })
}

/// The app's own folder and how sure that is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claim {
    pub path: String,
    pub sure: Sure,
    pub why: Why,
}

/// The app's folder from its install record.
///
/// Records lie: some name Program Files, a drive, the publisher's folder or the folder with all the games. Only a folder whose name
/// fits the app, or one directly in a programs folder that holds the app's own uninstaller, is certain; and never one that another
/// app is installed in.
pub fn folder_of(app: &App, all: &[App], roots: &Roots) -> Option<Claim> {
    let me = names_of(app);
    let used_by_another = |dir: &str| {
        others(app, all).any(|o| {
            let place = o.location.clone().filter(|l| norm(l).is_some()).or_else(|| o.uninstaller().or(o.icon_file()).and_then(|p| parent(&p).map(str::to_string)));
            place.is_some_and(|p| same_or_inside(&p, dir))
        })
    };
    let fits = |dir: &str| me.keys.contains(&names::raw(name(dir)));
    let claim = |path: &str, sure, why| Some(Claim { path: path.trim_end_matches(['\\', '/']).to_string(), sure, why });

    if app.kind == Kind::Store {
        // (Windows owns the package's folder: shown, never touched by us)
        return app.location.as_deref().filter(|l| norm(l).is_some()).and_then(|l| claim(l, Sure::Shared, Why::PackageRecord));
    }
    if let Some(l) = app.location.as_deref().map(|l| l.trim().trim_matches('"')).filter(|l| norm(l).is_some()) {
        if roots.forbidden(l) {
            return None;
        }
        if used_by_another(l) {
            return claim(l, Sure::Shared, Why::UsedByOthers);
        }
        if app.kind == Kind::Portable {
            return claim(l, Sure::Certain, Why::AddedByYou);
        }
        if fits(l) {
            return claim(l, Sure::Certain, Why::InstallRecord);
        }
        let folder = names::raw(name(l));
        if !me.publisher.is_empty() && folder == me.publisher {
            return claim(l, Sure::Shared, Why::PublisherFolder);
        }
        let alike = names::distinctive(&folder) && me.keys.iter().any(|k| k.starts_with(&folder) || (names::distinctive(k) && folder.starts_with(k.as_str())));
        let in_programs = parent(l).is_some_and(|p| roots.program_files.iter().any(|f| same(f, p)) || same(p, &join(&roots.local, "Programs")));
        let holds_uninstaller = app.uninstaller().is_some_and(|u| inside(&u, l));
        let sure = if alike || (in_programs && holds_uninstaller && !names::generic(&folder)) { Sure::Certain } else { Sure::Possible };
        return claim(l, sure, if sure == Sure::Certain { Why::InstallRecord } else { Why::RecordOnly });
    }
    // no folder in the record: where its uninstaller or its icon lies, only when the folder has exactly the app's name
    for file in app.uninstaller().into_iter().chain(app.icon_file()) {
        let mut dir = parent(&file);
        for _ in 0..3 {
            let Some(d) = dir.filter(|d| norm(d).is_some() && depth(d) > 0) else { break };
            if fits(d) && !roots.forbidden(d) {
                return if used_by_another(d) { claim(d, Sure::Shared, Why::UsedByOthers) } else { claim(d, Sure::Certain, Why::UninstallerPlace) };
            }
            dir = parent(d);
        }
    }
    None
}

/// Everything linked to the app, the surest first. What Windows closes to us (`guard`) is left out, except what is only shown.
pub fn links(app: &App, all: &[App], roots: &Roots, facts: &Facts, look: &dyn Look) -> Vec<Link> {
    let me = names_of(app);
    let rest: Vec<Names> = others(app, all).map(names_of).collect();
    let mut out: Vec<Link> = Vec::new();
    let mut push = |item: Item, sure: Sure, why: Why| {
        if !out.iter().any(|l| l.item == item) {
            out.push(Link { item, sure, why, size: None });
        }
    };

    let own = folder_of(app, all, roots);
    if let Some(c) = &own
        && look.is_dir(&c.path)
    {
        push(Item::Folder(c.path.clone()), c.sure, c.why);
    }
    if let Some(p) = &app.package {
        let data = join(&join(&roots.local, "Packages"), &p.family);
        if look.is_dir(&data) {
            // (Windows removes it with the package)
            push(Item::Folder(data), Sure::Shared, Why::PackageRecord);
        }
        return out;
    }

    // folders with data. One inside the app's own folder goes with it.
    let covered = |p: &str| own.as_ref().is_some_and(|c| c.sure != Sure::Shared && same_or_inside(p, &c.path));
    let mut folder = |path: String, sure: Sure, why: Why| {
        if !covered(&path) && !roots.forbidden(&path) && !roots.qamra.iter().any(|q| same_or_inside(q, &path)) {
            // (another app is installed in it: `%LocalAppData%\Foo\OtherApp`)
            let taken = others(app, all).any(|o| o.location.as_deref().is_some_and(|l| same_or_inside(l, &path)));
            let (sure, why) = if taken { (Sure::Shared, Why::UsedByOthers) } else { (sure, why) };
            push(Item::Folder(path), sure, why);
        }
    };
    if app.kind == Kind::Desktop {
        for root in roots.data().into_iter().filter(|r| norm(r).is_some()) {
            for d in look.dirs(root) {
                let path = join(root, &d);
                if let Some((sure, why)) = by_name(&d, false, &me, &rest) {
                    folder(path.clone(), sure, why);
                }
                if !me.publisher.is_empty() && names::publisher(&d) == me.publisher && me.publisher != "microsoft" {
                    for sub in look.dirs(&path) {
                        if let Some((sure, why)) = by_name(&sub, true, &me, &rest) {
                            folder(join(&path, &sub), sure, why);
                        }
                    }
                }
            }
        }
        for root in &roots.user_content {
            for d in look.dirs(root) {
                if let Some((sure, _)) = by_name(&d, false, &me, &rest) {
                    folder(join(root, &d), sure.max(Sure::Possible), Why::YourFolders);
                }
            }
        }
    }

    // the registry: its uninstall entry, `Software\Publisher\App`, `Software\App`
    let mut key = |k: KeyRef, sure: Sure, why: Why| {
        if guard::may_change_key(&k) {
            push(Item::Key(k), sure, why);
        }
    };
    if let Some(k) = app.key.as_ref().filter(|k| look.has_key(k)) {
        key(k.clone(), Sure::Certain, Why::UninstallEntry);
    }
    if app.kind == Kind::Desktop {
        for (hive, view) in [(Hive::User, View::Native), (Hive::Machine, View::Native), (Hive::Machine, View::Wow32)] {
            let root = KeyRef::new(hive, view, "Software");
            for k in look.subkeys(&root) {
                let path = join("Software", &k);
                let here = KeyRef::new(hive, view, path.clone());
                if let Some((sure, why)) = by_name(&k, false, &me, &rest) {
                    // (a key that holds other products' keys as well is not only this app's)
                    key(here.clone(), sure, why);
                }
                if !me.publisher.is_empty() && names::publisher(&k) == me.publisher {
                    for sub in look.subkeys(&here) {
                        if let Some((sure, why)) = by_name(&sub, true, &me, &rest) {
                            key(KeyRef::new(hive, view, join(&path, &sub)), sure, why);
                        }
                    }
                }
            }
        }
    }

    // what runs a program of the app's folder, or points to one
    if let Some(c) = own.as_ref().filter(|c| c.sure != Sure::Shared) {
        let mine = |p: &str| inside(p, &c.path);
        for (k, program) in &facts.app_paths {
            if mine(program) {
                key(k.clone(), c.sure, Why::PointsToFolder);
            }
        }
        for s in &facts.startup {
            if mine(&s.program) {
                push(Item::Startup(s.clone()), c.sure, Why::RunsFromFolder);
            }
        }
        for s in &facts.services {
            let program = winpath::program_of(&s.image).or_else(|| s.driver.then(|| s.image.clone()));
            if program.is_some_and(|p| mine(&p)) {
                push(Item::Service(s.clone()), c.sure, Why::RunsFromFolder);
            }
        }
        for t in &facts.tasks {
            if mine(&t.program) && guard::may_switch_task(&t.path) {
                push(Item::Task(t.clone()), c.sure, Why::RunsFromFolder);
            }
        }
        for s in &facts.shortcuts {
            if mine(&s.target) && roots.may_recycle_shortcut(&s.path) {
                push(Item::Shortcut(s.clone()), c.sure, Why::PointsToFolder);
            }
        }
        for r in &facts.rules {
            if mine(&r.program) {
                push(Item::Rule(r.clone()), c.sure, Why::PointsToFolder);
            }
        }
    }
    // (stable: within one confidence the order above stays)
    out.sort_by_key(|l| l.sure);
    // a key or folder inside another one of the list goes with it, unless the outer one is less sure
    let folders: Vec<(String, Sure)> = out.iter().filter_map(|l| if let Item::Folder(p) = &l.item { Some((p.clone(), l.sure)) } else { None }).collect();
    out.retain(|l| if let Item::Folder(p) = &l.item { !folders.iter().any(|(o, s)| *s == l.sure && inside(p, o)) } else { true });
    out
}

/// The programs a limit on the app covers. Only when its folder is certain, so that no other app is hit (SEC-13); `keep` (its
/// uninstaller) is left out when the app is turned off, so it can still be removed.
pub fn limited_programs(app: &App, claim: Option<&Claim>, programs: &[String], roots: &Roots, keep_uninstaller: bool) -> Vec<String> {
    let Some(c) = claim.filter(|c| c.sure == Sure::Certain) else { return Vec::new() };
    let uninstaller = app.uninstaller().filter(|_| keep_uninstaller);
    let is_uninstaller = |p: &str| {
        uninstaller.as_deref().is_some_and(|u| same(u, p)) || (keep_uninstaller && { let n = names::raw(name(p).trim_end_matches(".exe")); n.starts_with("unins") || n == "uninst" })
    };
    programs.iter().filter(|p| inside(p, &c.path) && roots.may_limit(p) && !is_uninstaller(p)).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guard::tests::roots;
    use std::collections::HashMap;

    #[derive(Default)]
    struct Pc {
        dirs: Vec<&'static str>,
        keys: Vec<(Hive, View, &'static str)>,
    }

    fn children(all: impl Iterator<Item = String>, of: &str) -> Vec<String> {
        let mut seen: HashMap<String, String> = HashMap::new();
        for p in all {
            let (lp, lo) = (p.to_lowercase(), of.to_lowercase() + "\\");
            if lp.starts_with(&lo) {
                let n = p[lo.len()..].split('\\').next().unwrap().to_string();
                seen.insert(n.to_lowercase(), n);
            }
        }
        let mut v: Vec<String> = seen.into_values().collect();
        v.sort();
        v
    }

    impl Look for Pc {
        fn dirs(&self, path: &str) -> Vec<String> {
            children(self.dirs.iter().map(|s| s.to_string()), path)
        }
        fn is_dir(&self, path: &str) -> bool {
            self.dirs.iter().any(|d| same_or_inside(d, path))
        }
        fn subkeys(&self, key: &KeyRef) -> Vec<String> {
            children(self.keys.iter().filter(|(h, v, _)| *h == key.hive && *v == key.view).map(|k| k.2.to_string()), &key.path)
        }
        fn has_key(&self, key: &KeyRef) -> bool {
            self.keys.iter().any(|k| k.0 == key.hive && k.1 == key.view && k.2.eq_ignore_ascii_case(&key.path))
        }
    }

    fn app(name: &str, publisher: &str, location: &str) -> App {
        let mut a = App::named(name, publisher);
        a.location = Some(location.to_string()).filter(|l| !l.is_empty());
        a
    }

    fn sure_of(a: &App, all: &[App]) -> Option<Sure> {
        folder_of(a, all, &roots()).map(|c| c.sure)
    }

    fn found(a: &App, all: &[App], pc: &Pc) -> Vec<(String, Sure)> {
        links(a, all, &roots(), &Facts::default(), pc).into_iter().map(|l| (l.place(), l.sure)).collect()
    }

    #[test]
    fn a_record_that_names_a_shared_place_claims_nothing() {
        for l in [r"C:\Program Files", r"C:\Program Files\", r"C:\", "D:", r"C:\Windows\System32", r"C:\Users\Sara", r"C:\Users\Sara\AppData\Local", r"C:\ProgramData", r"C:\Program Files\Common Files\Foo", r"\\nas\apps\Foo", "", "Foo", r"C:\Program Files\Foo\..", r"D:\Docs"] {
            assert_eq!(sure_of(&app("Foo Editor", "Foo", l), &[]), None, "{l}");
        }
    }

    #[test]
    fn a_folder_with_the_apps_name_is_certain() {
        assert_eq!(sure_of(&app("Old photo editor 4.2", "", r"C:\Program Files\Old photo editor"), &[]), Some(Sure::Certain));
        assert_eq!(sure_of(&app("Mozilla Firefox (x64 en-US)", "Mozilla", r"C:\Program Files\Mozilla Firefox\"), &[]), Some(Sure::Certain));
        assert_eq!(sure_of(&app("Obsidian", "Obsidian", r"C:\Users\Sara\AppData\Local\Programs\Obsidian"), &[]), Some(Sure::Certain));
    }

    #[test]
    fn a_folder_that_holds_all_the_games_is_not_one_games() {
        let mut a = app("Space Farm", "Tiny Studio", r"D:\Games");
        a.uninstall = Some(r"D:\Games\unins000.exe".into());
        assert_eq!(sure_of(&a, &[]), Some(Sure::Possible), "ticked only when the folder's name fits");
        let b = app("Other Game", "Big Studio", r"D:\Games\Other Game");
        assert_eq!(sure_of(&a, &[a.clone(), b]), Some(Sure::Shared));
    }

    #[test]
    fn a_publishers_folder_is_shared() {
        assert_eq!(sure_of(&app("Photo Magic", "Adobe Inc.", r"C:\Program Files\Adobe"), &[]), Some(Sure::Shared));
        let reader = app("Reader", "Foxit", r"C:\Program Files\Foxit\Reader");
        let suite = app("Foxit", "Foxit", r"C:\Program Files\Foxit");
        assert_eq!(sure_of(&suite, &[suite.clone(), reader.clone()]), Some(Sure::Shared), "its name fits, and another app lives in it");
        assert_eq!(sure_of(&reader, &[suite, reader.clone()]), Some(Sure::Certain));
    }

    #[test]
    fn two_apps_in_one_folder_share_it() {
        let a = app("Alpha Tool", "Acme", r"C:\Program Files\Alpha Tool");
        let mut b = app("Beta Tool", "Acme", "");
        b.uninstall = Some(r#""C:\Program Files\Alpha Tool\beta\uninst.exe""#.into());
        assert_eq!(sure_of(&a, &[a.clone(), b]), Some(Sure::Shared), "the other one is known by its uninstaller only");
    }

    #[test]
    fn two_records_of_one_product_are_not_two_apps() {
        let mut a = app("Alpha Tool", "Acme", r"C:\Program Files\Alpha Tool");
        a.version = "1.0".into();
        let mut part = a.clone();
        part.id = "msi".into();
        part.location = None;
        part.hidden = true;
        part.icon = Some(r"C:\Program Files\Alpha Tool\a.exe".into());
        assert_eq!(sure_of(&a, &[a.clone(), part]), Some(Sure::Certain));
    }

    #[test]
    fn without_a_record_only_an_exact_name_counts() {
        let mut a = app("Alpha Tool", "Acme", "");
        a.uninstall = Some(r"C:\Program Files\Alpha Tool\uninstall\uninst.exe /S".into());
        assert_eq!(folder_of(&a, &[], &roots()), Some(Claim { path: r"C:\Program Files\Alpha Tool".into(), sure: Sure::Certain, why: Why::UninstallerPlace }));
        // a game removed by its store's program: that folder is the store's
        let mut game = app("Steamy Kitchen", "K", "");
        game.uninstall = Some(r#""C:\Program Files (x86)\Steam\steam.exe" steam://uninstall/1"#.into());
        assert_eq!(folder_of(&game, &[], &roots()), None);
        // an uninstaller cached by Windows says nothing
        let mut msi = app("Installer", "K", "");
        msi.icon = Some(r"C:\Windows\Installer\{1}\icon.exe".into());
        assert_eq!(folder_of(&msi, &[], &roots()), None);
    }

    #[test]
    fn data_needs_the_name_and_the_publisher() {
        let a = app("Alpha Tool", "Acme Ltd", r"C:\Program Files\Alpha Tool");
        let pc = Pc {
            dirs: vec![
                r"C:\Program Files\Alpha Tool",
                r"C:\Users\Sara\AppData\Roaming\Acme\Alpha Tool",
                r"C:\Users\Sara\AppData\Roaming\Acme\Beta Tool",
                r"C:\Users\Sara\AppData\Local\Alpha Tool",
                r"C:\Users\Sara\AppData\Local\Alpha Tool 2",
                r"D:\Docs\Alpha Tool",
            ],
            keys: vec![(Hive::User, View::Native, r"Software\Acme\Alpha Tool"), (Hive::Machine, View::Wow32, r"Software\Acme\Beta Tool"), (Hive::User, View::Native, r"Software\Alpha Tool")],
        };
        let got = found(&a, std::slice::from_ref(&a), &pc);
        let has = |p: &str, s: Sure| got.iter().any(|g| g.0 == p && g.1 == s);
        assert!(has(r"C:\Program Files\Alpha Tool", Sure::Certain));
        assert!(has(r"C:\Users\Sara\AppData\Roaming\Acme\Alpha Tool", Sure::Certain));
        assert!(has(r"C:\Users\Sara\AppData\Local\Alpha Tool", Sure::Possible), "a name alone");
        assert!(has(r"D:\Docs\Alpha Tool", Sure::Possible), "may be the user's own work");
        assert!(has(r"HKCU\Software\Acme\Alpha Tool", Sure::Certain));
        assert!(has(r"HKCU\Software\Alpha Tool", Sure::Possible));
        assert_eq!(got.len(), 6, "not the publisher's folder, nor its other app, nor a longer name: {got:?}");
    }

    #[test]
    fn data_two_apps_could_own_is_shared() {
        let stable = app("Google Chrome", "Google LLC", r"C:\Program Files\Google\Chrome");
        let pc = Pc { dirs: vec![r"C:\Users\Sara\AppData\Local\Google\Chrome"], keys: vec![(Hive::User, View::Native, r"Software\Google\Chrome")] };
        assert!(found(&stable, std::slice::from_ref(&stable), &pc).iter().all(|f| f.1 == Sure::Certain));
        let beta = app("Google Chrome Beta", "Google LLC", r"C:\Program Files\Google\Chrome Beta");
        let got = found(&stable, &[stable.clone(), beta], &pc);
        assert!(got.len() == 2 && got.iter().all(|f| f.1 == Sure::Shared), "{got:?}");
        // the same app twice, 32 and 64 bit: one data folder for both
        let a = app("7-Zip 23.01 (x64)", "Igor", r"C:\Program Files\7-Zip");
        let mut b = app("7-Zip 23.01", "Igor", r"C:\Program Files (x86)\7-Zip");
        b.id = "b".into();
        let pc = Pc { dirs: vec![r"C:\Users\Sara\AppData\Roaming\7-Zip"], keys: vec![] };
        assert_eq!(found(&a, &[a.clone(), b], &pc), vec![(r"C:\Users\Sara\AppData\Roaming\7-Zip".to_string(), Sure::Shared)]);
    }

    #[test]
    fn versions_side_by_side_share_their_data() {
        let a = app("Python 3.11.4 (64-bit)", "Python Software Foundation", r"C:\Users\Sara\AppData\Local\Programs\Python\Python311");
        let b = app("Python 3.12.1 (64-bit)", "Python Software Foundation", r"C:\Users\Sara\AppData\Local\Programs\Python\Python312");
        let all = [a.clone(), b];
        let pc = Pc { dirs: vec![r"C:\Users\Sara\AppData\Roaming\Python"], keys: vec![(Hive::User, View::Native, r"Software\Python")] };
        let got = found(&a, &all, &pc);
        assert!(got.len() == 2 && got.iter().all(|f| f.1 == Sure::Shared), "{got:?}");
    }

    #[test]
    fn short_and_common_names_match_nothing_by_themselves() {
        let pc = Pc {
            dirs: vec![r"C:\Users\Sara\AppData\Local\Update", r"C:\Users\Sara\AppData\Local\Go", r"C:\Users\Sara\AppData\Roaming\Games", r"C:\ProgramData\Vendor\Update"],
            keys: vec![(Hive::User, View::Native, r"Software\Go"), (Hive::Machine, View::Native, r"Software\Update")],
        };
        for n in ["Go", "Games", "Update"] {
            assert_eq!(found(&app(n, "", ""), &[], &pc), vec![], "{n}");
        }
        assert_eq!(found(&app("Update", "Vendor", ""), &[], &pc), vec![(r"C:\ProgramData\Vendor\Update".to_string(), Sure::Possible)]);
        assert_eq!(found(&app("", "", ""), &[], &pc), vec![], "a record without a name");
    }

    #[test]
    fn notepad_plus_plus_does_not_take_notepads_data() {
        let pc = Pc { dirs: vec![r"C:\Users\Sara\AppData\Roaming\Notepad", r"C:\Users\Sara\AppData\Roaming\Notepad++"], keys: vec![] };
        assert_eq!(found(&app("Notepad++ (64-bit x64)", "Notepad++ Team", ""), &[], &pc), vec![(r"C:\Users\Sara\AppData\Roaming\Notepad++".to_string(), Sure::Possible)]);
    }

    #[test]
    fn windows_and_qamra_data_are_never_listed() {
        let pc = Pc { dirs: vec![r"C:\Users\Sara\AppData\Local\Microsoft\Teams", r"C:\Users\Sara\AppData\Local\Qomra", r"C:\ProgramData\Microsoft\Teams"], keys: vec![(Hive::User, View::Native, r"Software\Microsoft\Teams")] };
        assert_eq!(found(&app("Microsoft Teams", "Microsoft Corporation", ""), &[], &pc), vec![]);
        assert_eq!(found(&app("Qomra", "", ""), &[], &pc), vec![]);
    }

    #[test]
    fn what_runs_from_the_folder_is_as_sure_as_the_folder() {
        let facts = Facts {
            services: vec![
                Service { name: "alpha".into(), title: "Alpha".into(), image: r#""C:\Program Files\Alpha Tool\svc.exe" -x"#.into(), start: 2, driver: false },
                Service { name: "near".into(), title: "Near".into(), image: r"C:\Program Files\Alpha Tool Pro\svc.exe".into(), start: 2, driver: false },
                Service { name: "host".into(), title: "Host".into(), image: r"C:\Windows\System32\svchost.exe -k x".into(), start: 2, driver: false },
            ],
            tasks: vec![Task { path: r"\Alpha update".into(), program: r"C:\Program Files\Alpha Tool\up.exe".into(), enabled: true }, Task { path: r"\Microsoft\x".into(), program: r"C:\Program Files\Alpha Tool\up.exe".into(), enabled: true }],
            startup: vec![Startup { name: "Alpha".into(), program: r"c:\program files\alpha tool\a.exe".into(), enabled: true, switch: None }],
            shortcuts: vec![
                Shortcut { path: r"C:\Users\Sara\Desktop\Alpha.lnk".into(), target: r"C:\Program Files\Alpha Tool\a.exe".into() },
                Shortcut { path: r"C:\Users\Sara\Desktop\Beta.lnk".into(), target: r"C:\Program Files\Beta\b.exe".into() },
            ],
            app_paths: vec![(KeyRef::new(Hive::Machine, View::Native, r"Software\Microsoft\Windows\CurrentVersion\App Paths\a.exe"), r"C:\Program Files\Alpha Tool\a.exe".into())],
            rules: vec![Rule { name: "Alpha".into(), program: r"C:\Program Files\Alpha Tool\a.exe".into() }],
        };
        let pc = Pc { dirs: vec![r"C:\Program Files\Alpha Tool"], keys: vec![] };
        let a = app("Alpha Tool", "Acme", r"C:\Program Files\Alpha Tool");
        let got = links(&a, &[], &roots(), &facts, &pc);
        assert_eq!(got.len(), 7, "{got:?}");
        assert!(got.iter().all(|l| l.sure == Sure::Certain));
        // the same things of an app whose folder is only possible are only possible
        let b = app("Something", "Else", r"C:\Program Files\Alpha Tool");
        assert!(links(&b, &[], &roots(), &facts, &pc).iter().all(|l| l.sure == Sure::Possible));
        // and of a shared folder nothing is listed but the folder
        let got = links(&a, &[a.clone(), b], &roots(), &facts, &pc);
        assert_eq!(got.iter().map(|l| l.sure).collect::<Vec<_>>(), vec![Sure::Shared]);
    }

    #[test]
    fn another_apps_install_folder_inside_a_data_folder_makes_it_shared() {
        let a = app("Acme Hub", "Acme", r"C:\Program Files\Acme Hub");
        let b = app("Zed Painter", "Zed", r"C:\Users\Sara\AppData\Local\Acme\Hub\Painter");
        let pc = Pc { dirs: vec![r"C:\Users\Sara\AppData\Local\Acme\Hub\Painter"], keys: vec![] };
        assert_eq!(found(&a, &[a.clone(), b], &pc), vec![(r"C:\Users\Sara\AppData\Local\Acme\Hub".to_string(), Sure::Shared)]);
    }

    #[test]
    fn a_limit_covers_only_the_apps_own_programs() {
        let r = roots();
        let mut a = app("Alpha Tool", "Acme", r"C:\Program Files\Alpha Tool");
        a.uninstall = Some(r"C:\Program Files\Alpha Tool\remove.exe".into());
        let c = folder_of(&a, &[], &r);
        let programs: Vec<String> = [r"C:\Program Files\Alpha Tool\a.exe", r"C:\Program Files\Alpha Tool\bin\b.exe", r"C:\Program Files\Alpha Tool\remove.exe", r"C:\Program Files\Alpha Tool\unins000.exe", r"C:\Program Files\Alpha Tool Pro\a.exe", r"C:\Windows\System32\cmd.exe"].map(String::from).to_vec();
        assert_eq!(limited_programs(&a, c.as_ref(), &programs, &r, true).len(), 2, "its uninstaller still opens");
        assert_eq!(limited_programs(&a, c.as_ref(), &programs, &r, false).len(), 4);
        let unsure = Claim { sure: Sure::Possible, ..c.unwrap() };
        assert!(limited_programs(&a, Some(&unsure), &programs, &r, false).is_empty());
        assert!(limited_programs(&a, None, &programs, &r, false).is_empty());
    }
}
