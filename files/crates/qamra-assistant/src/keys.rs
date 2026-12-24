//! API keys, in Windows Credential Manager and nowhere else. A key is never written to a file, a log or a command line.

use crate::provider::Provider;

#[cfg_attr(not(windows), allow(dead_code))]
fn target(p: Provider) -> String {
    format!("Qomra/assistant/{}", p.id())
}

#[cfg(windows)]
mod sys {
    use rf_win::wide::wide;
    use windows::Win32::Foundation::{ERROR_NOT_FOUND, FILETIME};
    use windows::Win32::Security::Credentials::{CRED_FLAGS, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW};
    use windows::core::{PCWSTR, PWSTR};

    use super::*;

    pub fn save(p: Provider, key: &str) -> Result<(), String> {
        let (mut name, mut user) = (wide(target(p)), wide(p.company()));
        let mut blob = key.as_bytes().to_vec();
        let c = CREDENTIALW {
            Flags: CRED_FLAGS(0),
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(name.as_mut_ptr()),
            Comment: PWSTR::null(),
            LastWritten: FILETIME::default(),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            // (this PC, this Windows user; it does not travel to other PCs)
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            AttributeCount: 0,
            Attributes: std::ptr::null_mut(),
            TargetAlias: PWSTR::null(),
            UserName: PWSTR(user.as_mut_ptr()),
        };
        // SAFETY: every pointer in `c` outlives the call.
        let r = unsafe { CredWriteW(&c, 0) }.map_err(|e| e.message());
        blob.fill(0);
        r
    }

    pub fn load(p: Provider) -> Option<String> {
        let name = wide(target(p));
        let mut got: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: `got` is Windows' own memory until CredFree; the bytes are copied before that.
        unsafe {
            CredReadW(PCWSTR(name.as_ptr()), CRED_TYPE_GENERIC, None, &mut got).ok()?;
            let c = &*got;
            let key = (c.CredentialBlobSize > 0).then(|| std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec());
            CredFree(got as *const _);
            String::from_utf8(key?).ok()
        }
    }

    pub fn forget(p: Provider) -> Result<(), String> {
        let name = wide(target(p));
        // SAFETY: plain call.
        match unsafe { CredDeleteW(PCWSTR(name.as_ptr()), CRED_TYPE_GENERIC, None) } {
            Err(e) if e.code() != ERROR_NOT_FOUND.to_hresult() => Err(e.message()),
            _ => Ok(()),
        }
    }
}

/// There is no Credential Manager here, so there are no keys: never a file instead.
#[cfg(not(windows))]
mod sys {
    use super::*;
    pub fn save(_: Provider, _: &str) -> Result<(), String> {
        Err("no credential store".into())
    }
    pub fn load(_: Provider) -> Option<String> {
        None
    }
    pub fn forget(_: Provider) -> Result<(), String> {
        Ok(())
    }
}

pub use sys::{forget, load, save};
