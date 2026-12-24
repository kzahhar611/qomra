//! Settings > Appearance > "App icon": the file manager's icon on its windows, its shortcuts and in the notification area (the work
//! is `rf_win::app_icon`). The user's own file, or else the folder of the icon pack in use, or else the program's own folder.

use std::sync::atomic::{AtomicU64, Ordering};

use gpui_kit::*;
use parking_lot::Mutex;

use crate::settings::{IconThemePref, Settings};
use crate::t;

/// The Choose… button: a file dialog for an icon, then [`set`].
pub fn pick(window: &mut Window, cx: &mut App) {
    let _ = window;
    let (send, receive) = futures::channel::oneshot::channel();
    let (title, files) = (t!("Simge seçin"), t!("Simge dosyaları"));
    rf_win::sta::run(move |owner| {
        let _ = send.send(rf_win::dialogs::pick(owner, title, rf_win::dialogs::Pick::File { filters: &[(files, "*.ico;*.exe;*.dll")] }));
    });
    cx.spawn(async move |cx| {
        if let Ok(Some(path)) = receive.await {
            let _ = cx.update(|cx| set(Some(path.to_string_lossy().into_owned()), cx));
        }
    })
    .detach();
}

/// Keeps `icon` (`None`: the folder of the icon pack in use, or the program's own).
pub fn set(icon: Option<String>, cx: &mut App) {
    // (the settings' change puts it in place: see [`sync`])
    crate::settings::update(cx, move |s| s.app_icon = icon);
}

/// What the icon is made from: the user's own file, or the icon pack ("": none, so the program's own folder).
#[derive(Clone, PartialEq, Default)]
struct From {
    file: Option<String>,
    pack: String,
    dark: bool,
}

fn from(s: &Settings) -> From {
    let pack = if s.icon_theme == IconThemePref::Freedesktop { s.icon_theme_pack.clone() } else { String::new() };
    From { file: s.app_icon.clone().filter(|f| !f.trim().is_empty()), pack, dark: crate::settings::effective_dark() }
}

static LAST: Mutex<Option<From>> = Mutex::new(None);
static ASKED: AtomicU64 = AtomicU64::new(0);

/// The icon follows the settings: called with every change of them and at start, and does something only when the icon changes.
pub fn sync(s: &Settings) {
    let now = from(s);
    let before = LAST.lock().replace(now.clone());
    // (the program's own at the start is what the windows and the shortcuts already have)
    if before.as_ref() != Some(&now) && (before.is_some() || now.file.is_some() || !now.pack.is_empty()) {
        put(now);
    }
}

/// [`sync`] for a pack whose pictures changed under the same name.
pub fn refresh(s: &Settings) {
    let now = from(s);
    *LAST.lock() = Some(now.clone());
    put(now);
}

fn put(from: From) {
    if cfg!(test) {
        return;
    }
    // (the tray's icon is added right after this at the start: a chosen file is there in time, issue 1721)
    if from.file.is_some() {
        rf_win::tray::set_icon_file(from.file.as_deref());
    }
    let mine = ASKED.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        static WRITING: Mutex<()> = Mutex::new(());
        let _one = WRITING.lock();
        // of several asked for at once the last one stays
        if ASKED.load(Ordering::SeqCst) != mine {
            return;
        }
        rf_win::shell::ensure_com();
        // (DirectLook has a sign of its own in the notification area)
        let look = crate::background::DIRECTLOOK_PROCESS.load(Ordering::Relaxed);
        let icon = from.file.or_else(|| if look { None } else { folder_of(&from.pack) });
        rf_win::tray::set_icon_file(icon.as_deref());
        // (the shortcuts are the main program's to write; an update writes them anew, so also at every start,
        // and not of a copy with settings of its own: they belong to the user's Qomra)
        if !crate::background::side_process() && std::env::var_os("RUSTYFILES_CONFIG_DIR").is_none() {
            let n = rf_win::app_icon::apply(icon.as_deref());
            if n > 0 {
                log::info!("app icon: {n} shortcut(s) changed");
            }
        }
        // the running windows too (#2386: a taskbar button that is not combined shows the window's own icon)
        let w = rf_win::app_icon::apply_to_windows(icon.as_deref());
        log::info!("app icon: {w} window(s) got it");
    });
}

/// The pack's folder as an icon file in the settings' folder. Its name comes from its picture, so Windows never shows an old one from
/// its cache, and the same pack makes it once.
fn folder_of(pack: &str) -> Option<String> {
    if pack.is_empty() {
        return None;
    }
    let pictures = crate::icon_theme::folder_pictures(pack, &[16, 20, 24, 32, 40, 48, 64, 256]);
    if pictures.is_empty() {
        return None;
    }
    let bytes = ico(&pictures);
    let dir = crate::settings::app_dir()?.join("app-icon");
    let file = dir.join(format!("folder-{:016x}.ico", bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100_0000_01b3))));
    if !file.is_file() {
        let part = dir.join(format!("folder-{}.part", std::process::id()));
        if let Err(e) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&part, &bytes)).and_then(|()| std::fs::rename(&part, &file)) {
            log::warn!("app icon: {}: {e}", file.display());
            return None;
        }
    }
    Some(file.to_string_lossy().into_owned())
}

/// An `.ico` of square BGRA pictures, as plain bitmaps (every Windows API reads those; some do not read PNG ones).
fn ico(pictures: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    for v in [0u16, 1, pictures.len() as u16] {
        out.extend(v.to_le_bytes());
    }
    let mut at = 6 + 16 * pictures.len() as u32;
    let mask = |px: u32| px.div_ceil(32) * 4 * px;
    for (px, _) in pictures {
        let size = 40 + px * px * 4 + mask(*px);
        // (256 is written as 0)
        out.extend([*px as u8, *px as u8, 0, 0, 1, 0, 32, 0]);
        out.extend(size.to_le_bytes());
        out.extend(at.to_le_bytes());
        at += size;
    }
    for (px, bgra) in pictures {
        out.extend(40u32.to_le_bytes());
        out.extend(px.to_le_bytes());
        out.extend((px * 2).to_le_bytes());
        out.extend([1, 0, 32, 0, 0, 0, 0, 0]);
        out.extend((px * px * 4 + mask(*px)).to_le_bytes());
        out.extend([0u8; 16]);
        for row in bgra.chunks_exact(*px as usize * 4).rev() {
            out.extend(row);
        }
        // (the picture's own alpha counts, the mask stays empty)
        out.resize(out.len() + mask(*px) as usize, 0);
    }
    out
}

#[cfg(test)]
mod tests {
    // (not `super::*`: it brings in the interface library's own `test`)
    use super::{IconThemePref, Settings, folder_of, from, ico};

    #[test]
    fn the_icon_file_holds_every_size_where_it_says() {
        let made: Vec<(u32, Vec<u8>)> = [16u32, 20, 256].iter().map(|&px| (px, vec![px as u8; (px * px * 4) as usize])).collect();
        let f = ico(&made);
        let n = |at: usize| u32::from_le_bytes(f[at..at + 4].try_into().unwrap());
        assert_eq!(&f[..6], &[0, 0, 1, 0, 3, 0]);
        let mut end = 6 + 16 * 3;
        for (i, (px, _)) in made.iter().enumerate() {
            let e = 6 + 16 * i;
            assert_eq!(f[e] as u32, px % 256);
            assert_eq!(n(e + 12) as usize, end);
            assert_eq!((n(end), n(end + 4), n(end + 8)), (40, *px, px * 2));
            end += n(e + 8) as usize;
        }
        assert_eq!(end, f.len());
    }

    #[test]
    fn a_chosen_file_comes_before_the_pack_and_no_pack_is_the_programs_own() {
        let mut s = Settings { icon_theme_pack: "Qomra Kids".into(), ..Default::default() };
        assert!(from(&s).pack.is_empty() && folder_of("").is_none(), "the pack is not in use");
        s.icon_theme = IconThemePref::Freedesktop;
        assert_eq!(from(&s).pack, "Qomra Kids");
        s.app_icon = Some("C:\\x.ico".into());
        assert!(from(&s).file.is_some());
    }
}
