//! Which clipboard formats are kept, and how. Pure.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    /// A block of memory: copied byte by byte.
    Memory,
    /// An enhanced metafile: Windows copies it.
    Picture,
    /// Windows makes it again from another format that is kept, or it only means something to the program that put it there.
    Skip,
    /// Cannot be copied by another program.
    Lost,
}

const CF_BITMAP: u32 = 2;
const CF_METAFILEPICT: u32 = 3;
const CF_DIB: u32 = 8;
const CF_PALETTE: u32 = 9;
const CF_ENHMETAFILE: u32 = 14;
const CF_DIBV5: u32 = 17;

/// What to do with each format, in the clipboard's order.
pub fn plan(all: &[(u32, String)]) -> Vec<(u32, Keep)> {
    let has = |f: u32| all.iter().any(|(g, _)| *g == f);
    let dib = has(CF_DIB) || has(CF_DIBV5);
    all.iter()
        .map(|(f, name)| {
            let how = match *f {
                CF_BITMAP | CF_PALETTE => if dib { Keep::Skip } else { Keep::Lost },
                CF_METAFILEPICT => if has(CF_ENHMETAFILE) { Keep::Skip } else { Keep::Lost },
                CF_ENHMETAFILE => Keep::Picture,
                // what its owner draws itself, the DSP forms, and handles of private and drawing kinds
                0x80..=0x8E | 0x200..=0x3FF => Keep::Lost,
                // OLE's own notes about the program that copied: they point at a window that no longer offers anything
                _ if matches!(name.as_str(), "DataObject" | "Ole Private Data") => Keep::Skip,
                _ => Keep::Memory,
            };
            (*f, how)
        })
        .collect()
}

/// Whether an editor copied the whole line because nothing was selected: they say so in formats of their own.
pub fn copied_without_selection(all: &[(u32, String)], bytes: impl Fn(u32) -> Option<Vec<u8>>) -> bool {
    all.iter().any(|(f, name)| match name.as_str() {
        "VisualStudioEditorOperationsLineCutCopyClipboardTag" | "MSDEVLineSelect" => true,
        "Chromium Web Custom MIME Data Format" | "vscode-editor-data" => bytes(*f).is_some_and(|b| {
            let flag = "\"isFromEmptySelection\":true";
            let wide: Vec<u8> = flag.encode_utf16().flat_map(u16::to_le_bytes).collect();
            b.windows(wide.len()).any(|w| w == wide) || b.windows(flag.len()).any(|w| w == flag.as_bytes())
        }),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(ids: &[(u32, &str)]) -> Vec<(u32, String)> {
        ids.iter().map(|(i, n)| (*i, n.to_string())).collect()
    }

    #[test]
    fn text_files_and_web_content_are_kept_byte_by_byte() {
        let p = plan(&f(&[(13, ""), (16, ""), (1, ""), (15, ""), (0xC0A1, "HTML Format"), (0xC0A2, "Preferred DropEffect")]));
        assert!(p.iter().all(|(_, k)| *k == Keep::Memory));
        assert_eq!(p.iter().map(|(f, _)| *f).collect::<Vec<_>>(), [13, 16, 1, 15, 0xC0A1, 0xC0A2], "in their order");
    }

    #[test]
    fn a_bitmap_comes_back_through_its_dib() {
        assert_eq!(plan(&f(&[(2, ""), (8, ""), (17, ""), (9, "")])), [(2, Keep::Skip), (8, Keep::Memory), (17, Keep::Memory), (9, Keep::Skip)]);
        assert_eq!(plan(&f(&[(2, "")])), [(2, Keep::Lost)]);
    }

    #[test]
    fn metafiles_ole_notes_and_private_handles() {
        assert_eq!(plan(&f(&[(14, ""), (3, "")])), [(14, Keep::Picture), (3, Keep::Skip)]);
        assert_eq!(plan(&f(&[(0xC009, "DataObject"), (0xC013, "Ole Private Data")])), [(0xC009, Keep::Skip), (0xC013, Keep::Skip)]);
        assert_eq!(plan(&f(&[(0x80, ""), (0x210, ""), (0x301, "")])).iter().filter(|(_, k)| *k == Keep::Lost).count(), 3);
    }

    #[test]
    fn a_line_copied_with_nothing_selected_is_not_a_selection() {
        let vs = f(&[(13, ""), (0xC100, "VisualStudioEditorOperationsLineCutCopyClipboardTag")]);
        assert!(copied_without_selection(&vs, |_| None));
        let code = f(&[(13, ""), (0xC101, "Chromium Web Custom MIME Data Format")]);
        let data = |on: bool| format!("vscode-editor-data {{\"version\":1,\"isFromEmptySelection\":{on}}}").encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        assert!(copied_without_selection(&code, |_| Some(data(true))));
        assert!(!copied_without_selection(&code, |_| Some(data(false))));
        assert!(!copied_without_selection(&f(&[(13, "")]), |_| None));
    }
}
