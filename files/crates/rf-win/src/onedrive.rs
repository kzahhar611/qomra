//! OneDrive's own rows of Windows' right-click menu.

use crate::ctxmenu::ShellItem;

/// OneDrive's "Share" and "Copy link" out of Windows' menu. Its rows carry no name a program can rely on, so "Copy link" is told by its
/// text and "Share" is the row right before it (measured with OneDrive 26.228). In a language that is not here neither is taken out,
/// and both stay under "Show more options". Each keeps OneDrive's own words, so a row never says something it does not do.
pub fn share_rows(shell: &[ShellItem]) -> Vec<ShellItem> {
    const COPY_LINK: &[&str] = &["copy link", "نسخ الارتباط", "نسخ الرابط", "bağlantıyı kopyala", "link kopieren", "copier le lien", "copiar vínculo", "copiar enlace"];
    let plain = |s: &str| s.replace('&', "").trim().to_lowercase();
    let usable = |i: &&ShellItem| !i.separator && i.enabled && i.children.is_empty() && i.deferred.is_none();
    for (at, it) in shell.iter().enumerate() {
        if usable(&it) && COPY_LINK.contains(&plain(&it.label).as_str()) {
            let share = at.checked_sub(1).and_then(|b| shell.get(b)).filter(usable);
            return share
                .into_iter()
                .chain([it])
                .map(|i| ShellItem { label: format!("{} (OneDrive)", i.label.replace('&', "")), mnemonic: None, ..i.clone() })
                .collect();
        }
    }
    // (a menu that groups them in a submenu of its own)
    shell.iter().map(|i| share_rows(&i.children)).find(|r| !r.is_empty()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::share_rows;
    use crate::ctxmenu::ShellItem;

    fn row(id: u32, label: &str) -> ShellItem {
        ShellItem { id, label: label.into(), hint: None, mnemonic: None, verb: String::new(), icon: None, enabled: true, separator: label.is_empty(), children: vec![], deferred: None }
    }
    fn ids(v: &[ShellItem]) -> Vec<u32> {
        share_rows(v).iter().map(|i| i.id).collect()
    }

    #[test]
    fn share_is_the_row_before_copy_link_and_not_windows_own() {
        let menu = [row(1, "Free up space"), row(2, "Manage devices"), row(3, "&Share"), row(4, "Copy Link"), row(5, "Manage access"), row(6, "Copy &as path"), row(7, "&Share")];
        assert_eq!(ids(&menu), [3, 4]);
        assert_eq!(share_rows(&menu)[0].label, "Share (OneDrive)");
        assert_eq!(ids(&[ShellItem { children: menu.to_vec(), ..row(0, "OneDrive") }]), [3, 4], "in a submenu");
        assert_eq!(ids(&[row(0, ""), row(4, "Copy Link")]), [4], "a line is not Share");
        assert_eq!(ids(&[row(1, "Partager"), row(7, "&Share")]), [] as [u32; 0]);
    }
}
