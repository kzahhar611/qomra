//! The registry: read, keep, delete, put back. Which keys may be changed is decided in `guard`; nothing here asks.

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, FILETIME, WIN32_ERROR};
use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PCWSTR, PWSTR};

use crate::job::{MAX_TREE, Tree};
use crate::model::{Hive, KeyRef, View};
use crate::record::{Value, Values};

pub struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

fn root(h: Hive) -> HKEY {
    if h == Hive::User { HKEY_CURRENT_USER } else { HKEY_LOCAL_MACHINE }
}

fn view(v: View) -> REG_SAM_FLAGS {
    if v == View::Wow32 { KEY_WOW64_32KEY } else { KEY_WOW64_64KEY }
}

fn ok(e: WIN32_ERROR) -> windows::core::Result<()> {
    if e == ERROR_SUCCESS { Ok(()) } else { Err(e.into()) }
}

pub fn open(k: &KeyRef, access: REG_SAM_FLAGS) -> windows::core::Result<Key> {
    let mut h = HKEY::default();
    ok(unsafe { RegOpenKeyExW(root(k.hive), &HSTRING::from(&k.path), None, access | view(k.view), &mut h) })?;
    Ok(Key(h))
}

/// Whether the key is there; one that may not be opened is there.
pub fn exists(k: &KeyRef) -> bool {
    open(k, KEY_QUERY_VALUE).map_or_else(|e| ![ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND].iter().any(|n| e.code() == n.to_hresult()), |_| true)
}

fn sub(h: &Key, name: &str) -> windows::core::Result<Key> {
    let mut out = HKEY::default();
    ok(unsafe { RegOpenKeyExW(h.0, &HSTRING::from(name), None, KEY_READ, &mut out) })?;
    Ok(Key(out))
}

/// Names of the keys inside, with when each was last changed (seconds since 1970).
fn names(h: &Key) -> Vec<(String, i64)> {
    let mut out = Vec::new();
    for i in 0..100_000 {
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        let mut t = FILETIME::default();
        if unsafe { RegEnumKeyExW(h.0, i, Some(PWSTR(buf.as_mut_ptr())), &mut len, None, None, None, Some(&mut t)) } != ERROR_SUCCESS {
            break;
        }
        let ticks = (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
        out.push((String::from_utf16_lossy(&buf[..len as usize]), (ticks as i64 - 116_444_736_000_000_000) / 10_000_000));
    }
    out
}

pub fn subkeys(k: &KeyRef) -> Vec<(String, i64)> {
    open(k, KEY_READ).map(|h| names(&h)).unwrap_or_default()
}

/// Every value: (name, type, data). `None`: one could not be read, so a copy of the key would not be whole.
fn raw_values(h: &Key) -> Option<Vec<(String, u32, Vec<u8>)>> {
    let mut out = Vec::new();
    let (mut count, mut longest_name, mut longest) = (0u32, 0u32, 0u32);
    ok(unsafe { RegQueryInfoKeyW(h.0, None, None, None, None, None, None, Some(&mut count), Some(&mut longest_name), Some(&mut longest), None, None) }).ok()?;
    if u64::from(longest) > MAX_TREE {
        return None;
    }
    for i in 0..count {
        let mut name = vec![0u16; longest_name as usize + 1];
        let mut data = vec![0u8; longest as usize + 2];
        let (mut nl, mut dl, mut ty) = (name.len() as u32, data.len() as u32, 0u32);
        ok(unsafe { RegEnumValueW(h.0, i, Some(PWSTR(name.as_mut_ptr())), &mut nl, None, Some(&mut ty), Some(data.as_mut_ptr()), Some(&mut dl)) }).ok()?;
        data.truncate(dl as usize);
        out.push((String::from_utf16(&name[..nl as usize]).ok()?, ty, data));
    }
    Some(out)
}

pub fn text_of(data: &[u8]) -> String {
    let units: Vec<u16> = data.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]])).collect();
    let end = units.iter().position(|u| *u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

/// The key's values by lower-case name, `%VARIABLES%` filled in.
pub fn values(k: &KeyRef) -> Values {
    let Some(raw) = open(k, KEY_READ).ok().and_then(|h| raw_values(&h)) else { return Values::new() };
    raw.into_iter()
        .filter_map(|(n, ty, d)| {
            let v = match REG_VALUE_TYPE(ty) {
                REG_SZ => Value::Text(text_of(&d)),
                REG_EXPAND_SZ => Value::Text(expand(&text_of(&d))),
                REG_DWORD if d.len() == 4 => Value::Number(u32::from_le_bytes([d[0], d[1], d[2], d[3]])),
                _ => return None,
            };
            Some((n.to_lowercase(), v))
        })
        .collect()
}

pub fn text(k: &KeyRef, name: &str) -> Option<String> {
    match values(k).remove(name) {
        Some(Value::Text(s)) => Some(s),
        _ => None,
    }
}

pub fn expand(s: &str) -> String {
    use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
    if !s.contains('%') {
        return s.to_string();
    }
    let h = HSTRING::from(s);
    let mut buf = vec![0u16; 32_768];
    let n = unsafe { ExpandEnvironmentStringsW(&h, Some(&mut buf)) } as usize;
    if n == 0 || n > buf.len() { s.to_string() } else { String::from_utf16_lossy(&buf[..n - 1]) }
}

/// One value's data as it is, for a start-up switch.
pub fn data(k: &KeyRef, name: &str) -> Option<Vec<u8>> {
    let h = open(k, KEY_QUERY_VALUE).ok()?;
    let n = HSTRING::from(name);
    let mut len = 0u32;
    ok(unsafe { RegQueryValueExW(h.0, &n, None, None, None, Some(&mut len)) }).ok()?;
    if len > 4096 {
        return None;
    }
    let mut buf = vec![0u8; len as usize];
    ok(unsafe { RegQueryValueExW(h.0, &n, None, None, Some(buf.as_mut_ptr()), Some(&mut len)) }).ok()?;
    buf.truncate(len as usize);
    Some(buf)
}

/// A whole key to be put back later. `None` when a part of it cannot be read or it is too large: then it is not deleted either.
pub fn tree(k: &KeyRef) -> Option<Tree> {
    fn read(h: &Key, deep: u32, left: &mut u64) -> Option<Tree> {
        if deep > 60 {
            return None;
        }
        let values = raw_values(h)?;
        let size: u64 = values.iter().map(|v| (v.0.len() + v.2.len()) as u64).sum::<u64>() + 1;
        *left = left.checked_sub(size)?;
        let mut keys = Vec::new();
        for (n, _) in names(h) {
            let s = sub(h, &n).ok()?;
            keys.push((n, read(&s, deep + 1, left)?));
        }
        Some(Tree { values, keys })
    }
    let h = open(k, KEY_READ).ok()?;
    read(&h, 0, &mut { MAX_TREE })
}

pub fn delete(k: &KeyRef) -> windows::core::Result<()> {
    let (up, name) = k.path.rsplit_once('\\').ok_or_else(windows::core::Error::empty)?;
    let parent = open(&KeyRef::new(k.hive, k.view, up), KEY_READ | KEY_SET_VALUE | DELETE_ACCESS)?;
    match unsafe { RegDeleteTreeW(parent.0, &HSTRING::from(name)) } {
        ERROR_FILE_NOT_FOUND => Ok(()),
        e => ok(e),
    }
}

/// `DELETE`, which `RegDeleteTreeW` asks of the key it works in.
const DELETE_ACCESS: REG_SAM_FLAGS = REG_SAM_FLAGS(0x0001_0000);

fn create(parent: HKEY, path: &str, flags: REG_SAM_FLAGS) -> windows::core::Result<Key> {
    let mut h = HKEY::default();
    ok(unsafe { RegCreateKeyExW(parent, &HSTRING::from(path), None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_READ | KEY_WRITE | flags, None, &mut h, None) })?;
    Ok(Key(h))
}

fn set(h: &Key, name: &str, ty: u32, data: &[u8]) -> windows::core::Result<()> {
    ok(unsafe { RegSetValueExW(h.0, &HSTRING::from(name), None, REG_VALUE_TYPE(ty), Some(data)) })
}

/// Puts a key back. Values that are there now (an app installed again since) are kept: only what is missing is written.
pub fn restore(k: &KeyRef, t: &Tree) -> windows::core::Result<()> {
    fn put(h: &Key, t: &Tree) -> windows::core::Result<()> {
        let there: Vec<String> = raw_values(h).unwrap_or_default().into_iter().map(|v| v.0.to_lowercase()).collect();
        for (n, ty, d) in t.values.iter().filter(|v| !there.contains(&v.0.to_lowercase())) {
            set(h, n, *ty, d)?;
        }
        for (n, s) in &t.keys {
            put(&create(h.0, n, REG_SAM_FLAGS(0))?, s)?;
        }
        Ok(())
    }
    put(&create(root(k.hive), &k.path, view(k.view))?, t)
}

/// Writes a start-up switch, or takes it away.
pub fn switch(k: &KeyRef, name: &str, value: Option<&[u8]>) -> windows::core::Result<()> {
    let h = create(root(k.hive), &k.path, view(k.view))?;
    match value {
        Some(v) => set(&h, name, REG_BINARY.0, v),
        None => match unsafe { RegDeleteValueW(h.0, &HSTRING::from(name)) } {
            ERROR_FILE_NOT_FOUND => Ok(()),
            e => ok(e),
        },
    }
}
