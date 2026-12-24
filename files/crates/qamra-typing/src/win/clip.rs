//! The clipboard, kept and put back whole, and a text offered without leaving a trace in a clipboard history.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use rf_core::cliphist::privacy;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{CopyEnhMetaFileW, DeleteEnhMetaFile, HENHMETAFILE};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardFormatNameW, GetClipboardOwner, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::UI::WindowsAndMessaging::{DefWindowProcW, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage, WM_RENDERALLFORMATS, WM_RENDERFORMAT};
use windows::core::PCWSTR;

use crate::flow::Copied;
use crate::keep::{self, Keep};

const CF_UNICODETEXT: u32 = 13;
/// More than this is not copied to and fro for a word that is fixed.
const MOST_BYTES: usize = 512 << 20;

enum Data {
    Memory(Vec<u8>),
    Picture(HENHMETAFILE),
}

/// Everything that was on the clipboard, in its order.
pub struct Saved {
    items: Vec<(u32, Data)>,
    /// Formats that could not be kept.
    pub lost: usize,
}

impl Drop for Saved {
    fn drop(&mut self) {
        for (_, d) in &self.items {
            if let Data::Picture(h) = d {
                let _ = unsafe { DeleteEnhMetaFile(Some(*h)) };
            }
        }
    }
}

struct Open;
impl Drop for Open {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

/// (another program may hold it for a moment)
fn open(owner: isize) -> Option<Open> {
    for _ in 0..25 {
        if unsafe { OpenClipboard(Some(HWND(owner as *mut _))) }.is_ok() {
            return Some(Open);
        }
        pump(20, || false);
    }
    None
}

fn name_of(format: u32) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClipboardFormatNameW(format, &mut buf) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n])
}

fn formats() -> Vec<(u32, String)> {
    let mut out = Vec::new();
    let mut f = 0;
    loop {
        f = unsafe { EnumClipboardFormats(f) };
        if f == 0 || out.len() > 500 {
            return out;
        }
        out.push((f, name_of(f)));
    }
}

unsafe fn bytes_of(h: HANDLE) -> Option<Vec<u8>> {
    unsafe {
        let g = HGLOBAL(h.0);
        let n = GlobalSize(g);
        let p = GlobalLock(g) as *const u8;
        if p.is_null() {
            return None;
        }
        let v = std::slice::from_raw_parts(p, n).to_vec();
        let _ = GlobalUnlock(g);
        Some(v)
    }
}

/// Copies everything on the clipboard. `None` when it cannot be opened, is too large, or holds only what could not be put back.
pub fn save(owner: isize) -> Option<Saved> {
    let _open = open(owner)?;
    let all = formats();
    let mut saved = Saved { items: Vec::new(), lost: 0 };
    let mut total = 0;
    for (format, how) in keep::plan(&all) {
        let got = match how {
            Keep::Skip => continue,
            Keep::Lost => None,
            Keep::Memory => unsafe { GetClipboardData(format) }.ok().and_then(|h| {
                total += unsafe { GlobalSize(HGLOBAL(h.0)) };
                if total > MOST_BYTES { None } else { unsafe { bytes_of(h) }.map(Data::Memory) }
            }),
            Keep::Picture => unsafe { GetClipboardData(format) }.ok().and_then(|h| {
                let copy = unsafe { CopyEnhMetaFileW(HENHMETAFILE(h.0), PCWSTR::null()) };
                (!copy.is_invalid()).then_some(Data::Picture(copy))
            }),
        };
        if total > MOST_BYTES {
            return None;
        }
        match got {
            Some(d) => saved.items.push((format, d)),
            None => saved.lost += 1,
        }
    }
    (saved.lost == 0 || !saved.items.is_empty()).then_some(saved)
}

unsafe fn put(format: u32, bytes: &[u8]) -> bool {
    unsafe {
        // (a block of no bytes cannot be locked again: one byte stands for it)
        let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)) else { return false };
        let p = GlobalLock(g) as *mut u8;
        if p.is_null() {
            let _ = GlobalFree(Some(g));
            return false;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        let _ = GlobalUnlock(g);
        if SetClipboardData(format, Some(HANDLE(g.0))).is_err() {
            let _ = GlobalFree(Some(g));
            return false;
        }
        true
    }
}

/// Puts everything back. False when the clipboard could not be opened or a format was refused.
pub fn restore(owner: isize, saved: &Saved) -> bool {
    let Some(_open) = open(owner) else { return false };
    OFFER.with(|o| *o.borrow_mut() = None);
    if unsafe { EmptyClipboard() }.is_err() {
        return false;
    }
    let mut all = true;
    for (format, d) in &saved.items {
        all &= match d {
            Data::Memory(b) => unsafe { put(*format, b) },
            Data::Picture(h) => unsafe {
                let copy = CopyEnhMetaFileW(*h, PCWSTR::null());
                let ok = !copy.is_invalid() && SetClipboardData(*format, Some(HANDLE(copy.0))).is_ok();
                if !ok && !copy.is_invalid() {
                    let _ = DeleteEnhMetaFile(Some(copy));
                }
                ok
            },
        };
    }
    all
}

/// The text the program put on the clipboard.
pub fn read_copied(owner: isize) -> Copied {
    let Some(_open) = open(owner) else { return Copied::Nothing };
    let all = formats();
    let bytes = |f: u32| unsafe { GetClipboardData(f) }.ok().and_then(|h| unsafe { bytes_of(h) });
    if keep::copied_without_selection(&all, |f| bytes(f)) {
        return Copied::Nothing;
    }
    if !all.iter().any(|(f, _)| *f == CF_UNICODETEXT) {
        return Copied::Nothing;
    }
    let Some(b) = bytes(CF_UNICODETEXT) else { return Copied::Nothing };
    let units: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|u| *u != 0).collect();
    Copied::Text(String::from_utf16_lossy(&units))
}

thread_local! {
    /// The text on offer (on the worker's thread), given out when a program asks for it.
    static OFFER: RefCell<Option<Vec<u8>>> = const { RefCell::new(None) };
    static TAKEN: Cell<bool> = const { Cell::new(false) };
}

/// The window the text is offered from: Windows asks it for the text when a program pastes, which tells us that it did.
pub unsafe extern "system" fn offer_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let give = || {
        OFFER.with(|o| {
            if let Some(b) = o.borrow().as_ref() {
                unsafe { put(CF_UNICODETEXT, b) };
            }
        })
    };
    match msg {
        WM_RENDERFORMAT => {
            if wp.0 as u32 == CF_UNICODETEXT {
                give();
                TAKEN.set(true);
            }
            LRESULT(0)
        }
        WM_RENDERALLFORMATS => {
            if unsafe { OpenClipboard(Some(hwnd)) }.is_ok() {
                let _open = Open;
                if unsafe { GetClipboardOwner() }.is_ok_and(|o| o == hwnd) {
                    give();
                }
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// Offers a text, marked so that neither Windows' history, its cloud copy nor another history keeps it.
pub fn offer(owner: isize, text: &str) -> bool {
    let Some(_open) = open(owner) else { return false };
    if unsafe { EmptyClipboard() }.is_err() {
        return false;
    }
    TAKEN.set(false);
    OFFER.with(|o| *o.borrow_mut() = Some(text.encode_utf16().chain(std::iter::once(0)).flat_map(u16::to_le_bytes).collect()));
    unsafe {
        // the marks first: a history that looks at once already sees them
        for mark in [privacy::FORMAT_EXCLUDE, privacy::FORMAT_CAN_INCLUDE, "CanUploadToCloudClipboard"] {
            let name: Vec<u16> = mark.encode_utf16().chain(std::iter::once(0)).collect();
            let f = RegisterClipboardFormatW(PCWSTR(name.as_ptr()));
            if f == 0 || !put(f, &0u32.to_le_bytes()) {
                return false;
            }
        }
        // (no data now: the window is asked for it when a program pastes. Windows answers this call with an empty handle, which the
        // binding reads as an error, so the format's presence is what counts)
        let _ = SetClipboardData(CF_UNICODETEXT, None);
    }
    formats().iter().any(|(f, _)| *f == CF_UNICODETEXT)
}

/// Waits until the text was asked for, and a little more for a program that asks more than once. False: nobody asked.
pub fn wait_until_taken() -> bool {
    let start = Instant::now();
    pump(1_500, || TAKEN.get());
    if !TAKEN.get() {
        return false;
    }
    // (a clipboard tool may have asked before the program did: never less than this after the keys)
    let rest = Duration::from_millis(350).saturating_sub(start.elapsed()).max(Duration::from_millis(150));
    pump(rest.as_millis() as u64, || false);
    true
}

/// Lets `ms` pass while the window answers.
pub fn pump(ms: u64, done: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_millis(ms);
    loop {
        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if done() || Instant::now() >= until {
            return;
        }
        std::thread::sleep(Duration::from_millis(5).min(until.saturating_duration_since(Instant::now())));
    }
}

/// Windows' own clipboard history (Win+V) is on.
pub fn history_on() -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::w;
    let (mut v, mut n) = (0u32, 4u32);
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, w!(r"Software\Microsoft\Clipboard"), w!("EnableClipboardHistory"), RRF_RT_REG_DWORD, None, Some((&raw mut v).cast()), Some(&mut n)) };
    r.is_ok() && v == 1
}
