//! "Do not start": one access rule on the program file that denies Everyone the right to run it. The file is not changed or moved,
//! it can still be read, copied and removed, and taking the rule away brings back exactly what was.
//!
//! The rule is written through one open handle after looking at what that handle really is, so a link put in the way in between
//! cannot lead the elevated copy to another file.

use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{DENY_ACCESS, EXPLICIT_ACCESS_W, GetSecurityInfo, SE_FILE_OBJECT, SetEntriesInAclW, SetSecurityInfo, TRUSTEE_IS_SID, TRUSTEE_IS_WELL_KNOWN_GROUP, TRUSTEE_W};
use windows::Win32::Security::{ACCESS_DENIED_ACE, ACE_HEADER, ACL, CreateWellKnownSid, DACL_SECURITY_INFORMATION, DeleteAce, EqualSid, GetAce, INHERITED_ACE, NO_INHERITANCE, PSECURITY_DESCRIPTOR, PSID, WinWorldSid};
use windows::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_EXECUTE, FILE_FLAG_OPEN_REPARSE_POINT, FILE_NAME_NORMALIZED, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, GetFileInformationByHandle, GetFinalPathNameByHandleW, OPEN_EXISTING};
use windows::core::{HSTRING, PWSTR};

use crate::trial::Hold;

const READ_CONTROL: u32 = 0x0002_0000;
const WRITE_DAC: u32 = 0x0004_0000;
/// (`FILE_READ_ATTRIBUTES`)
const ATTRIBUTES: u32 = 0x80;

struct File(HANDLE);
impl Drop for File {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct Local(HLOCAL);
impl Drop for Local {
    fn drop(&mut self) {
        let _ = unsafe { LocalFree(Some(self.0)) };
    }
}

fn open(exe: &str, access: u32, on: bool) -> anyhow::Result<File> {
    unsafe {
        let f = File(CreateFileW(&HSTRING::from(exe), access | READ_CONTROL | ATTRIBUTES, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None, OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT, None)?);
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        GetFileInformationByHandle(f.0, &mut info)?;
        // (0x10: a folder; 0x400: a link)
        anyhow::ensure!(info.dwFileAttributes & 0x410 == 0, "not a plain file");
        // a second name of the same file elsewhere (a hard link) would be blocked with it
        anyhow::ensure!(!on || info.nNumberOfLinks == 1, "the file has more than one name");
        let mut buf = vec![0u16; 32_768];
        let n = GetFinalPathNameByHandleW(f.0, &mut buf, FILE_NAME_NORMALIZED) as usize;
        let real = super::look::plain(std::path::Path::new(&String::from_utf16_lossy(&buf[..n.min(buf.len())])));
        anyhow::ensure!(crate::winpath::same(&real, &super::look::long(exe)), "the path leads somewhere else");
        Ok(f)
    }
}

fn everyone() -> anyhow::Result<Vec<u8>> {
    let mut sid = vec![0u8; 68];
    let mut len = sid.len() as u32;
    unsafe { CreateWellKnownSid(WinWorldSid, None, Some(PSID(sid.as_mut_ptr().cast())), &mut len)? };
    Ok(sid)
}

fn dacl(f: &File) -> anyhow::Result<(*mut ACL, Local)> {
    let (mut acl, mut sd) = (std::ptr::null_mut::<ACL>(), PSECURITY_DESCRIPTOR::default());
    unsafe { GetSecurityInfo(f.0, SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, None, None, Some(&mut acl), None, Some(&mut sd)) }.ok()?;
    let keep = Local(HLOCAL(sd.0));
    // (no list at all means everything is allowed: adding one rule to it would close the file to everybody)
    anyhow::ensure!(!acl.is_null(), "the file has no access list");
    Ok((acl, keep))
}

/// Where our rule stands in the list: written on the file itself, for Everyone, and denying exactly the right to run.
fn ours(acl: *const ACL, sid: PSID) -> Option<u32> {
    unsafe {
        for i in 0..u32::from((*acl).AceCount) {
            let mut p = std::ptr::null_mut();
            if GetAce(acl, i, &mut p).is_err() {
                continue;
            }
            let head = &*(p as *const ACE_HEADER);
            // (1: a rule that denies)
            if head.AceType != 1 || u32::from(head.AceFlags) & INHERITED_ACE.0 != 0 {
                continue;
            }
            let ace = p as *const ACCESS_DENIED_ACE;
            if (*ace).Mask == FILE_EXECUTE.0 && EqualSid(PSID(std::ptr::addr_of!((*ace).SidStart) as *mut _), sid).is_ok() {
                return Some(i);
            }
        }
    }
    None
}

pub fn denied(exe: &str) -> anyhow::Result<bool> {
    let mut sid = everyone()?;
    let f = open(exe, 0, false)?;
    let (acl, _keep) = dacl(&f)?;
    Ok(ours(acl, PSID(sid.as_mut_ptr().cast())).is_some())
}

/// The user this process runs as.
fn me() -> anyhow::Result<Vec<u64>> {
    use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TokenUser};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        let token = File(token);
        // (8-byte aligned: the answer starts with a pointer; a SID is at most 68 bytes)
        let mut buf = vec![0u64; 32];
        let mut len = 0;
        GetTokenInformation(token.0, TokenUser, Some(buf.as_mut_ptr().cast()), 256, &mut len)?;
        Ok(buf)
    }
}

/// Who may change the program or put something else at its path: read from the rights of the file and of every folder above it.
/// Anything that cannot be read or is unusual counts as open.
pub fn hold(exe: &str) -> Hold {
    judge(exe).unwrap_or_else(|e| {
        log::info!("apps: rights not read: {e}");
        Hold::Open
    })
}

pub(super) fn judge(exe: &str) -> anyhow::Result<Hold> {
    use windows::Win32::Security::{ACCESS_ALLOWED_ACE, GetLengthSid, INHERIT_ONLY_ACE, IsWellKnownSid, OWNER_SECURITY_INFORMATION, TOKEN_USER, WinBuiltinAdministratorsSid, WinCreatorOwnerSid, WinLocalSystemSid};
    use windows::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;
    // write into it, its attributes (a folder is made a link with these), delete it, its rights, its owner, all, write
    const CHANGE: u32 = 0x2 | 0x100 | 0x1_0000 | WRITE_DAC | 0x8_0000 | 0x1000_0000 | 0x4000_0000;
    // delete what is in it
    const CHILD: u32 = 0x40;
    // S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464, the owner of Windows' own files
    const INSTALLER: [u32; 6] = [80, 956_008_885, 3_418_522_649, 1_831_038_044, 1_853_292_631, 2_271_478_464];
    drop(open(exe, 0, true)?);
    let mine = me()?;
    let my_sid = unsafe { (*(mine.as_ptr() as *const TOKEN_USER)).User.Sid };
    let trusted = |sid: PSID| unsafe {
        if [WinLocalSystemSid, WinBuiltinAdministratorsSid, WinCreatorOwnerSid].into_iter().any(|k| IsWellKnownSid(sid, k).as_bool()) {
            return true;
        }
        // (revision 1, six numbers, authority 5)
        let head = std::slice::from_raw_parts(sid.0 as *const u8, 8);
        GetLengthSid(sid) == 32 && head == [1, 6, 0, 0, 0, 0, 0, 5] && std::slice::from_raw_parts((sid.0 as *const u8).add(8), 24).as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).eq(INSTALLER)
    };
    let mut everyone = everyone()?;
    let everyone = PSID(everyone.as_mut_ptr().cast());
    let mut closed = true;
    let mut my_file = false;
    let mut at = Some(exe.trim_end_matches('\\').to_string());
    let mut file = true;
    while let Some(path) = at {
        let above = crate::winpath::parent(&path).map(str::to_string);
        // (the drive itself: "C:" is not a folder)
        let real = if path.ends_with(':') { format!("{path}\\") } else { path.clone() };
        let f = unsafe { File(CreateFileW(&HSTRING::from(&real), READ_CONTROL, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None, OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS, None)?) };
        let (mut acl, mut owner, mut sd) = (std::ptr::null_mut::<ACL>(), PSID::default(), PSECURITY_DESCRIPTOR::default());
        unsafe { GetSecurityInfo(f.0, SE_FILE_OBJECT, DACL_SECURITY_INFORMATION | OWNER_SECURITY_INFORMATION, Some(&mut owner), None, Some(&mut acl), None, Some(&mut sd)) }.ok()?;
        let _keep = Local(HLOCAL(sd.0));
        anyhow::ensure!(!acl.is_null() && !owner.is_invalid(), "no access list");
        let who = |sid: PSID, closed: &mut bool, my_file: &mut bool, rights: u32| {
            if !trusted(sid) {
                *closed = false;
                *my_file |= file && rights & (WRITE_DAC | 0x1000_0000) != 0 && unsafe { EqualSid(sid, my_sid) }.is_ok();
            }
        };
        // (the owner may always change the rights)
        who(owner, &mut closed, &mut my_file, WRITE_DAC);
        for i in 0..u32::from(unsafe { (*acl).AceCount }) {
            unsafe {
                let mut p = std::ptr::null_mut();
                GetAce(acl, i, &mut p)?;
                let head = &*(p as *const ACE_HEADER);
                if u32::from(head.AceFlags) & INHERIT_ONLY_ACE.0 != 0 {
                    continue;
                }
                let ace = p as *const ACCESS_ALLOWED_ACE;
                let sid = PSID(std::ptr::addr_of!((*ace).SidStart) as *mut _);
                match head.AceType {
                    // (a "deny Everyone" of somebody else's: the net would take it away with ours)
                    1 => anyhow::ensure!(!file || u32::from(head.AceFlags) & INHERITED_ACE.0 != 0 || EqualSid(sid, everyone).is_err(), "somebody else denies this file"),
                    0 if (*ace).Mask & (CHANGE | if file { 0 } else { CHILD }) != 0 => who(sid, &mut closed, &mut my_file, (*ace).Mask),
                    0 => {}
                    _ => anyhow::bail!("an unusual rule"),
                }
            }
        }
        file = false;
        at = above.filter(|a| !a.is_empty());
    }
    Ok(if closed { Hold::Closed } else if my_file { Hold::Mine } else { Hold::Open })
}

pub fn set(exe: &str, on: bool) -> anyhow::Result<()> {
    let mut sid = everyone()?;
    let sid = PSID(sid.as_mut_ptr().cast());
    let f = open(exe, WRITE_DAC, on)?;
    let (acl, _keep) = dacl(&f)?;
    match (ours(acl, sid), on) {
        (Some(_), true) | (None, false) => Ok(()),
        (Some(i), false) => unsafe {
            DeleteAce(acl, i)?;
            Ok(SetSecurityInfo(f.0, SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, None, None, Some(acl), None).ok()?)
        },
        (None, true) => unsafe {
            let rule = EXPLICIT_ACCESS_W {
                grfAccessPermissions: FILE_EXECUTE.0,
                grfAccessMode: DENY_ACCESS,
                grfInheritance: NO_INHERITANCE,
                Trustee: TRUSTEE_W { TrusteeForm: TRUSTEE_IS_SID, TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP, ptstrName: PWSTR(sid.0.cast()), ..Default::default() },
            };
            let mut new = std::ptr::null_mut();
            SetEntriesInAclW(Some(&[rule]), Some(acl), &mut new).ok()?;
            let _free = Local(HLOCAL(new.cast()));
            Ok(SetSecurityInfo(f.0, SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, None, None, Some(new), None).ok()?)
        },
    }
}
