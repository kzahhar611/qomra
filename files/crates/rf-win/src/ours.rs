//! What on this PC is Qomra's own. The project Qomra is built on, rustyfiles, may be installed beside it: its settings, its running
//! copy and what it registered in Windows are not Qomra's to read, change or undo. The program file keeps its old name, so a name
//! alone says nothing: a path is ours when it goes through a folder called Qomra (the install folder, the data folder).

/// The folder under `%APPDATA%` and `%LOCALAPPDATA%`, and the install folder's name.
pub const HOME: &str = "Qomra";

/// Whether a registered command or path is one of ours.
pub fn is_ours(command: &str) -> bool {
    command.to_lowercase().replace('/', "\\").contains("\\qomra\\")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_original_beside_us_is_not_ours() {
        assert!(is_ours(r#""C:\Users\Me\AppData\Local\Programs\Qomra\rustyfiles.exe" "%1""#));
        assert!(is_ours(r"c:\users\me\appdata\local\QOMRA\dialog\1\rustyfiles_dialog.dll"));
        assert!(!is_ours(r#""C:\Users\Me\AppData\Local\rustyfiles\current\rustyfiles.exe" "%1""#));
        assert!(!is_ours(r"C:\Users\Qomra Tech\rustyfiles.exe"));
    }
}
