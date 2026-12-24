use std::fmt::Write as _;
use std::io::{Cursor, Write as _};

use zip::write::SimpleFileOptions;

use super::Guide;
use crate::{is_rtl, xml};

/// 914400 to the inch.
const EMU_PER_PX: u64 = 9525;
/// The text's width on A4 with these margins: 17 cm.
const TEXT_EMU: u64 = 6_120_000;
const TALLEST_EMU: u64 = 6_000_000;

const TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/></Types>"#;

const RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/></Relationships>"#;

fn styles(arabic: bool) -> String {
    let style = |id: &str, name: &str, size: u32, before: u32, after: u32, level: Option<u32>, color: &str, keep: bool| {
        format!(
            "<w:style w:type=\"paragraph\" w:styleId=\"{id}\"><w:name w:val=\"{name}\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:qFormat/><w:pPr>{}<w:spacing w:before=\"{before}\" w:after=\"{after}\"/>{}</w:pPr><w:rPr><w:b/><w:bCs/><w:color w:val=\"{color}\"/><w:sz w:val=\"{size}\"/><w:szCs w:val=\"{size}\"/></w:rPr></w:style>",
            if keep { "<w:keepNext/>" } else { "" },
            level.map(|l| format!("<w:outlineLvl w:val=\"{l}\"/>")).unwrap_or_default()
        )
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"Segoe UI\" w:hAnsi=\"Segoe UI\" w:eastAsia=\"Segoe UI\" w:cs=\"Segoe UI\"/><w:sz w:val=\"22\"/><w:szCs w:val=\"22\"/><w:lang w:val=\"{}\" w:bidi=\"ar-SA\"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after=\"120\" w:line=\"276\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/></w:style>{}{}</w:styles>",
        if arabic { "ar-SA" } else { "en-US" },
        style("Title", "Title", 44, 0, 120, None, "141A1F", true),
        style("Heading1", "heading 1", 28, 320, 60, Some(0), "8A4B08", true)
    )
}

/// A paragraph with its own direction: `bidi` turns the paragraph and `rtl` its letters, and Word needs both.
fn paragraph(out: &mut String, style: &str, text: &str, keep: bool, arabic: bool) {
    let rtl = is_rtl(text) || arabic && !text.chars().any(char::is_alphabetic);
    let _ = write!(
        out,
        "<w:p><w:pPr>{}{}{}</w:pPr>",
        if style.is_empty() { String::new() } else { format!("<w:pStyle w:val=\"{style}\"/>") },
        if keep { "<w:keepNext/>" } else { "" },
        if rtl { "<w:bidi/>" } else { "" }
    );
    for (i, line) in text.lines().enumerate() {
        let _ = write!(
            out,
            "<w:r>{}{}<w:t xml:space=\"preserve\">{}</w:t></w:r>",
            if rtl { "<w:rPr><w:rtl/></w:rPr>" } else { "" },
            if i > 0 { "<w:br/>" } else { "" },
            xml(line)
        );
    }
    out.push_str("</w:p>");
}

pub fn write(g: &Guide) -> anyhow::Result<Vec<u8>> {
    let mut body = String::new();
    let mut rels = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>");
    let mut media: Vec<(String, &[u8])> = Vec::new();
    paragraph(&mut body, "Title", &g.title, false, g.arabic);
    if !g.intro.trim().is_empty() {
        paragraph(&mut body, "", g.intro.trim(), false, g.arabic);
    }
    for (i, s) in g.steps.iter().enumerate() {
        paragraph(&mut body, "Heading1", &format!("{}. {}", i + 1, s.title), false, g.arabic);
        if !s.detail.trim().is_empty() {
            paragraph(&mut body, "", s.detail.trim(), s.picture.is_some(), g.arabic);
        }
        let Some(p) = &s.picture else { continue };
        let id = media.len() + 1;
        let (mut w, mut h) = (u64::from(p.w) * EMU_PER_PX, u64::from(p.h) * EMU_PER_PX);
        if w > TEXT_EMU {
            (w, h) = (TEXT_EMU, h * TEXT_EMU / w);
        }
        if h > TALLEST_EMU {
            (w, h) = (w * TALLEST_EMU / h, TALLEST_EMU);
        }
        let _ = write!(rels, "<Relationship Id=\"rIdP{id}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"media/step-{id}.png\"/>");
        let _ = write!(
            body,
            "<w:p><w:pPr>{}</w:pPr><w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\"><wp:extent cx=\"{w}\" cy=\"{h}\"/><wp:docPr id=\"{id}\" name=\"step-{id}\" descr=\"{}\"/><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic><pic:nvPicPr><pic:cNvPr id=\"{id}\" name=\"step-{id}.png\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"rIdP{id}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>",
            if g.arabic { "<w:bidi/>" } else { "" },
            xml(&s.title)
        );
        media.push((format!("word/media/step-{id}.png"), &p.png));
    }
    rels.push_str("</Relationships>");
    let document = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><w:body>{body}<w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/><w:pgMar w:top=\"1134\" w:right=\"1134\" w:bottom=\"1134\" w:left=\"1134\" w:header=\"709\" w:footer=\"709\" w:gutter=\"0\"/>{}</w:sectPr></w:body></w:document>",
        if g.arabic { "<w:bidi/>" } else { "" }
    );
    let core = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>{}</dc:title></cp:coreProperties>",
        xml(&g.title)
    );
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let packed = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, text) in [("[Content_Types].xml", TYPES), ("_rels/.rels", RELS), ("docProps/core.xml", &core), ("word/document.xml", &document), ("word/styles.xml", &styles(g.arabic)), ("word/_rels/document.xml.rels", &rels)] {
        z.start_file(name, packed)?;
        z.write_all(text.as_bytes())?;
    }
    for (name, png) in media {
        z.start_file(name, SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored))?;
        z.write_all(png)?;
    }
    Ok(z.finish()?.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::GuideStep;

    #[test]
    fn arabic_paragraphs_are_turned_and_latin_ones_are_not() {
        let mut s = String::new();
        paragraph(&mut s, "", "احفظ", false, true);
        assert!(s.contains("<w:bidi/>") && s.contains("<w:rtl/>"));
        s.clear();
        paragraph(&mut s, "", "Save <it>", false, true);
        assert!(!s.contains("bidi") && s.contains("Save &lt;it&gt;"));
    }

    #[test]
    fn every_part_is_well_formed_xml() {
        let g = Guide { title: "أ & <ب>".into(), intro: "سطر\nتاني".into(), arabic: true, steps: vec![GuideStep { title: "\"س\"".into(), detail: "\u{2}د".into(), picture: None }] };
        let mut z = zip::ZipArchive::new(Cursor::new(write(&g).unwrap())).unwrap();
        for i in 0..z.len() {
            let mut text = String::new();
            std::io::Read::read_to_string(&mut z.by_index(i).unwrap(), &mut text).unwrap();
            // (usvg's XML reader says whether it is XML; that it is not an SVG is no matter)
            resvg::usvg::roxmltree::Document::parse(&text).unwrap();
        }
    }
}
