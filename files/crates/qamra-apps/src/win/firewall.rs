//! Windows Firewall rules, Qomra's own and (to look at only) those of apps.

use windows::Win32::Foundation::{VARIANT_FALSE, VARIANT_TRUE};
use windows::Win32::NetworkManagement::WindowsFirewall::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IDispatch};
use windows::Win32::System::Ole::IEnumVARIANT;
use windows::Win32::System::TaskScheduler::{TASK_CREATE_OR_UPDATE, TASK_LOGON_SERVICE_ACCOUNT};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{BSTR, Interface};

use crate::job;
use crate::model::Rule;

fn policy() -> windows::core::Result<INetFwPolicy2> {
    rf_win::shell::ensure_com();
    unsafe { CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER) }
}

fn each(mut f: impl FnMut(&INetFwRule)) -> windows::core::Result<()> {
    unsafe {
        let all: IEnumVARIANT = policy()?.Rules()?._NewEnum()?.cast()?;
        loop {
            let mut v = [VARIANT::default()];
            let mut n = 0;
            if all.Next(&mut v, &mut n).is_err() || n == 0 {
                break;
            }
            if let Ok(r) = IDispatch::try_from(&v[0]).and_then(|d| d.cast::<INetFwRule>()) {
                f(&r);
            }
        }
    }
    Ok(())
}

/// Every rule that names a program.
pub fn rules() -> windows::core::Result<Vec<Rule>> {
    let mut out = Vec::new();
    each(|r| unsafe {
        if let (Ok(n), Ok(p)) = (r.Name(), r.ApplicationName())
            && !p.is_empty()
            && job::id_of_rule(&n.to_string()).is_none()
        {
            out.push(Rule { name: n.to_string(), program: super::reg::expand(&p.to_string()) });
        }
    })?;
    Ok(out)
}

/// The programs Qomra's rules block now, by limit: only rules that are on, block, and stand in both directions.
pub fn held() -> windows::core::Result<Vec<(String, String)>> {
    let (mut out, mut into): (Vec<(String, String)>, Vec<(String, String)>) = Default::default();
    each(|r| unsafe {
        let (Ok(n), Ok(p)) = (r.Name(), r.ApplicationName()) else { return };
        let n = n.to_string();
        let Some(id) = job::id_of_rule(&n) else { return };
        if r.Enabled().is_ok_and(|e| e.as_bool()) && r.Action().is_ok_and(|a| a == NET_FW_ACTION_BLOCK) {
            let one = (id.to_string(), p.to_string());
            if r.Direction().is_ok_and(|d| d == NET_FW_RULE_DIR_OUT) { out.push(one) } else { into.push(one) }
        }
    })?;
    out.retain(|o| into.contains(o));
    Ok(out)
}

/// Whether a block would hold: the firewall is on for the networks in use, and this PC's own rules count.
pub fn works() -> windows::core::Result<bool> {
    unsafe {
        let p = policy()?;
        let now = p.CurrentProfileTypes()?;
        let on = [NET_FW_PROFILE2_DOMAIN, NET_FW_PROFILE2_PRIVATE, NET_FW_PROFILE2_PUBLIC].into_iter().filter(|k| now & k.0 != 0).all(|k| p.get_FirewallEnabled(k).is_ok_and(|e| e != VARIANT_FALSE));
        Ok(on && p.LocalPolicyModifyState()? != NET_FW_MODIFY_STATE_GP_OVERRIDE)
    }
}

fn task_name(id: &str) -> String {
    format!("End limit {id}")
}

pub fn block(id: &str, programs: &[String], until: Option<i64>, netsh: &str) -> anyhow::Result<()> {
    let done = (|| -> anyhow::Result<()> {
        let rules = unsafe { policy()?.Rules()? };
        // (a limit set again after an update: never two sets of rules)
        remove_rules(id)?;
        for exe in programs {
            for dir in [NET_FW_RULE_DIR_OUT, NET_FW_RULE_DIR_IN] {
                unsafe {
                    let r: INetFwRule = CoCreateInstance(&NetFwRule, None, CLSCTX_INPROC_SERVER)?;
                    r.SetName(&BSTR::from(job::rule_name(id)))?;
                    r.SetDescription(&BSTR::from("Blocks this app's internet. Set in Qomra, which lists it under \"Apps with limits\"."))?;
                    r.SetGrouping(&BSTR::from("Qomra"))?;
                    r.SetApplicationName(&BSTR::from(exe.as_str()))?;
                    r.SetDirection(dir)?;
                    r.SetProfiles(NET_FW_PROFILE2_ALL.0)?;
                    r.SetAction(NET_FW_ACTION_BLOCK)?;
                    r.SetEnabled(VARIANT_TRUE)?;
                    rules.Add(&r)?;
                }
            }
        }
        if let Some(t) = until {
            let xml = job::end_task_xml(id, t, netsh).ok_or_else(|| anyhow::anyhow!("no task for this limit"))?;
            let s = super::look::task_service()?;
            unsafe {
                let e = VARIANT::default();
                let dir = match s.GetFolder(&BSTR::from(r"\Qomra")) {
                    Ok(d) => d,
                    Err(_) => s.GetFolder(&BSTR::from("\\"))?.CreateFolder(&BSTR::from("Qomra"), &e)?,
                };
                dir.RegisterTask(&BSTR::from(task_name(id)), &BSTR::from(xml), TASK_CREATE_OR_UPDATE.0, &e, &e, TASK_LOGON_SERVICE_ACCOUNT, &e)?;
            }
        }
        Ok(())
    })();
    if done.is_err() {
        // all or nothing: half a block, or one that would never end, is taken away again
        let _ = unblock(id);
    }
    done
}

fn remove_rules(id: &str) -> windows::core::Result<()> {
    let name = job::rule_name(id);
    let mut n = 0usize;
    each(|r| {
        if unsafe { r.Name() }.is_ok_and(|x| x.to_string() == name) {
            n += 1;
        }
    })?;
    let rules = unsafe { policy()?.Rules()? };
    for _ in 0..n {
        // (removes one rule of that name at a time)
        unsafe { rules.Remove(&BSTR::from(name.as_str()))? };
    }
    Ok(())
}

pub fn unblock(id: &str) -> windows::core::Result<()> {
    remove_rules(id)?;
    if let Ok(dir) = super::look::task_service().and_then(|s| unsafe { s.GetFolder(&BSTR::from(r"\Qomra")) }) {
        // (no such task: the limit had no end)
        let _ = unsafe { dir.DeleteTask(&BSTR::from(task_name(id)), 0) };
    }
    Ok(())
}
