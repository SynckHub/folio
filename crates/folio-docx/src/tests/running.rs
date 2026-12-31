//! Headers, footers, the watermark and the house style in Word files.

use super::*;
use crate::export_documents;
use folio_format::{Cover, Fields};

fn round_trip(json: &'static str) -> crate::Import {
    let exported = export(
        &parse("# Agreement\n\nText[footnote: Note.].\n"),
        &TestResources::new(&[], json),
    )
    .unwrap();
    assert!(exported.losses.is_empty(), "{:?}", exported.losses);
    difficult::ooxml::validate(&exported.bytes);
    let imported = import(&exported.bytes).unwrap();
    assert!(
        imported
            .source()
            .starts_with("# Agreement\n\nText[footnote: Note.].")
    );
    assert!(!imported.source().contains("Page"), "{}", imported.source());
    imported
}

fn part_text(docx: &[u8], name: &str) -> String {
    let mut archive = zip::ZipArchive::new(io::Cursor::new(docx)).unwrap();
    let mut text = String::new();
    io::Read::read_to_string(&mut archive.by_name(name).unwrap(), &mut text).unwrap();
    text
}

#[test]
fn every_arrangement_of_running_text_survives_word() {
    for line in [
        "Centre",
        "Left |",
        "| Right",
        "Left | Right",
        "Left | Centre | Right",
        "Left | Centre |",
        "| Centre | Right",
        "AB/12 & <Co> | Page {{page}} of {{pages}}",
    ] {
        let json = format!(r#"{{"header": "{line}", "footer": "{line}"}}"#);
        let imported = round_trip(json.leak());
        for name in ["header", "footer"] {
            assert_eq!(imported.fields.value(name), Some(line), "{name}");
        }
    }
}

#[test]
fn fields_fill_in_and_the_page_number_is_the_default() {
    let imported = round_trip(r#"{"ref": "AB/12", "header": "{{ref}} | {{client}}"}"#);
    assert_eq!(imported.fields.value("header"), Some("AB/12 | [client]"));
    assert_eq!(imported.fields.value("footer"), Some("{{page}}"));

    let imported = round_trip(r#"{"footer": "none"}"#);
    assert_eq!(imported.fields.value("header"), None);
    assert_eq!(imported.fields.value("footer"), Some("none"));
}

#[test]
fn a_watermark_survives_word_with_and_without_a_header() {
    for (json, header) in [
        (r#"{"watermark": "DRAFT & more"}"#, None),
        (
            r#"{"watermark": "DRAFT & more", "header": "Left | Right"}"#,
            Some("Left | Right"),
        ),
    ] {
        let imported = round_trip(json);
        assert_eq!(imported.fields.value("watermark"), Some("DRAFT & more"));
        assert_eq!(imported.fields.value("header"), header);
    }
}

#[test]
fn the_house_style_sets_word_styles() {
    let json = r#"{"font": "Times New Roman", "font_size": "10.5", "line_spacing": "1.5", "numbering": "decimal"}"#;
    let document = parse("#. One\n   #. Two\n      #. Three\n");
    let exported = export(&document, &TestResources::new(&[], json)).unwrap();
    difficult::ooxml::validate(&exported.bytes);
    let styles = part_text(&exported.bytes, "word/styles.xml");
    assert!(styles.contains(r#"w:ascii="Times New Roman""#));
    assert!(styles.contains(r#"<w:sz w:val="21"/><w:szCs w:val="21"/></w:rPr>"#));
    assert!(part_text(&exported.bytes, "word/numbering.xml").contains("%1.%2.%3"));
    let imported = import(&exported.bytes).unwrap();
    assert_eq!(imported.fields.value("font"), Some("Times New Roman"));
    assert_eq!(imported.fields.value("font_size"), Some("10.5"));
    assert_eq!(imported.fields.value("line_spacing"), Some("1.5"));
}

#[test]
fn every_font_goes_to_word_by_name_and_comes_back() {
    for font in folio_format::PageFont::ALL.map(folio_format::PageFont::name) {
        let json = format!(r#"{{"font": "{font}"}}"#);
        let imported = round_trip(json.leak());
        let kept = imported.fields.value("font").unwrap_or("Arial");
        assert_eq!(kept, font);
    }
}

#[test]
fn the_font_of_a_word_file_is_the_one_it_or_its_theme_names() {
    let theme = |latin: &str| {
        format!(
            r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:fontScheme><a:majorFont><a:latin typeface="Georgia"/></a:majorFont><a:minorFont><a:latin typeface="{latin}"/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#
        )
    };
    let font = |fonts: &str, theme: &str| {
        let styles = part(
            "styles",
            &format!(
                "<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts {fonts}/></w:rPr></w:rPrDefault></w:docDefaults>"
            ),
        );
        let rels =
            rel("styles", "styles", "styles.xml", "") + &rel("theme", "theme", "theme.xml", "");
        let imported = import(&word(
            "<w:p><w:r><w:t>Text</w:t></w:r></w:p>",
            &rels,
            &[
                ("word/styles.xml", styles.as_bytes()),
                ("word/theme.xml", theme.as_bytes()),
            ],
        ))
        .unwrap();
        imported.fields.value("font").map(str::to_owned)
    };
    // The theme's font holds over a name beside it, as in Word.
    let body = r#"w:asciiTheme="minorHAnsi" w:ascii="Arial""#;
    assert_eq!(font(body, &theme("Calibri")).as_deref(), Some("Calibri"));
    assert_eq!(font(body, &theme("Aptos")).as_deref(), Some("Aptos"));
    let unheard = font(body, &theme("Unheard Of"));
    assert_eq!(unheard.as_deref(), Some("Unheard Of"));
    assert_eq!(
        font(body, "not a theme").as_deref(),
        Some("Times New Roman")
    );
    let heading = r#"w:asciiTheme="majorHAnsi""#;
    assert_eq!(font(heading, &theme("Cambria")).as_deref(), Some("Georgia"));
    for (name, own) in [
        ("cambria", Some("Cambria")),
        ("Calibri Light", Some("Calibri Light")),
        ("EB Garamond", Some("EB Garamond")),
        ("Helvetica Neue", Some("Helvetica Neue")),
        ("Times New Roman", Some("Times New Roman")),
    ] {
        let fonts = format!(r#"w:ascii="{name}""#);
        assert_eq!(font(&fonts, &theme("Calibri")).as_deref(), own, "{name}");
    }
}

#[test]
fn line_numbers_become_words_own_and_come_back() {
    let json = r#"{"line_numbers": "page", "line_number_size": "7", "line_number_step": "5"}"#;
    let document = parse("One\nTwo\n");
    let exported = export(&document, &TestResources::new(&[], json)).unwrap();
    assert!(exported.losses.is_empty(), "{:?}", exported.losses);
    difficult::ooxml::validate(&exported.bytes);
    let body = part_text(&exported.bytes, "word/document.xml");
    assert!(body.contains(
        r#"w:gutter="0"/><w:lnNumType w:countBy="5" w:distance="360" w:restart="newPage"/></w:sectPr>"#
    ));
    let imported = import(&exported.bytes).unwrap().fields;
    assert_eq!(imported.value("line_numbers"), Some("page"));
    assert_eq!(imported.value("line_number_size"), Some("7"));
    assert_eq!(imported.value("line_number_step"), Some("5"));
    assert_eq!(imported.value("line_number_ink"), None);

    // Word cannot count lines as written, and leaves tables out.
    let json = r#"{"line_numbers": "written", "line_number_ink": "black"}"#;
    let document = parse("One\n\n|= A |= B |\n| 1 | 2 |\n");
    let exported = export(&document, &TestResources::new(&[], json)).unwrap();
    difficult::ooxml::validate(&exported.bytes);
    let kinds: Vec<_> = exported.losses.iter().map(|loss| &loss.kind).collect();
    assert!(kinds.contains(&&crate::LossKind::LineNumbersCountPrintedLines));
    assert!(kinds.contains(&&crate::LossKind::TableLinesNotNumbered));
    let imported = import(&exported.bytes).unwrap().fields;
    assert_eq!(imported.value("line_numbers"), Some("document"));
    assert_eq!(imported.value("line_number_ink"), Some("black"));

    // A plain Word document keeps none, and says when it started elsewhere.
    let section = r#"<w:sectPr><w:lnNumType w:countBy="1" w:start="9"/></w:sectPr>"#;
    let body = format!("<w:p>{}</w:p>{section}", run("Body"));
    let imported = import(&word(&body, "", &[])).unwrap();
    assert_eq!(imported.fields.value("line_numbers"), Some("page"));
    assert!(
        imported
            .losses
            .iter()
            .any(|loss| loss.kind == crate::LossKind::LineNumberStartOmitted)
    );
}

#[test]
fn word_page_number_fields_are_read() {
    let footer = part(
        "ftr",
        r#"<w:sdt><w:sdtContent><w:p><w:r><w:t>Ref</w:t></w:r><w:r><w:tab/></w:r><w:r><w:tab/><w:t xml:space="preserve">Page </w:t></w:r>
        <w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> PAGE  \\* MERGEFORMAT </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>7</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:sdtContent></w:sdt><w:p/>"#,
    );
    let body = format!(
        r#"<w:p>{}</w:p><w:sectPr><w:footerReference w:type="default" r:id="footer"/><w:titlePg/></w:sectPr>"#,
        run("Body")
    );
    let imported = import(&word(
        &body,
        &rel("footer", "footer", "footer.xml", ""),
        &[("word/footer.xml", footer.as_bytes())],
    ))
    .unwrap();
    // Its first page has nothing at its foot.
    assert_eq!(
        imported.source(),
        "[footer]\n  Ref\t\tPage {{page}}\n[footer] {pages=first}\nBody\n"
    );
    assert!(imported.losses.is_empty(), "{:?}", imported.losses);
}

#[test]
fn the_page_setup_survives_word() {
    for json in [
        r#"{"paper": "legal", "margins": "normal, left 1.5 in"}"#,
        r#"{"paper": "a3", "margins": "wide, top 2 cm, bottom 2 cm"}"#,
        r#"{"paper": "17 cm x 24 cm", "margins": "2 cm"}"#,
        r#"{"paper": "a5", "paragraph_spacing": "6"}"#,
        r#"{"paragraph_spacing": "7.5", "heading_font": "Georgia", "heading_color": "blue"}"#,
        r#"{"sides": "two", "margins": "normal, left 4 cm", "header": "Ref | Title", "footer": "| {{page}}"}"#,
        r#"{"header": "Title", "watermark": "DRAFT"}"#,
    ] {
        let document = parse("# One\nTwo\n\nThree\n\n```\na\nb\n```\nEnd\n|= A |\n| b |\n");
        let resources = TestResources::new(&[], json);
        let exported = export(&document, &resources).unwrap();
        assert!(exported.losses.is_empty(), "{json}: {:?}", exported.losses);
        difficult::ooxml::validate(&exported.bytes);
        let imported = import(&exported.bytes).unwrap();
        assert!(imported.losses.is_empty(), "{json}: {:?}", imported.losses);
        assert_eq!(imported.source(), document.source(), "{json}");
        let written = Fields::from_json(json.as_bytes()).unwrap();
        for name in [
            "paper",
            "margins",
            "paragraph_spacing",
            "heading_font",
            "heading_color",
            "sides",
            "header",
            "footer",
            "watermark",
        ] {
            let expected = written.value(name).or(match name {
                "paper" => Some("a4"),
                "margins" => Some("normal"),
                "footer" => Some("{{page}}"),
                _ => None,
            });
            assert_eq!(imported.fields.value(name), expected, "{json}: {name}");
        }
    }
}

/// A folio with a cover, or two of them.
struct Bound {
    fields: Fields,
    cover: Cover,
}

impl Resources for Bound {
    fn asset(&self, _: &str) -> io::Result<Vec<u8>> {
        Err(io::ErrorKind::NotFound.into())
    }

    fn fields(&self) -> Option<&Fields> {
        Some(&self.fields)
    }

    fn cover(&self, file: Option<&str>) -> Option<Cover> {
        file.unwrap().starts_with("cover").then_some(self.cover)
    }
}

#[test]
fn a_cover_is_a_section_of_its_own() {
    let (cover, text) = (parse("# Agreement\n"), parse("# Sale\nText\n"));
    let bound = |json: &str, cover_at, files: &[&str]| {
        let resources = Bound {
            fields: Fields::from_json(json.as_bytes()).unwrap(),
            cover: cover_at,
        };
        let documents: Vec<_> = files
            .iter()
            .map(|&file| (Some(file), if file == "text" { &text } else { &cover }))
            .collect();
        let exported = export_documents(&documents, &resources).unwrap();
        difficult::ooxml::validate(&exported.bytes);
        exported.bytes
    };
    let json = r#"{"header": "Ref", "footer": "{{page}} of {{pages}}", "line_numbers": "page"}"#;
    let bytes = bound(json, Cover::Middle, &["cover", "text"]);
    let body = part_text(&bytes, "word/document.xml");
    let (front, rest) = body.split_once("</w:sectPr>").unwrap();
    assert!(front.contains(r#"<w:vAlign w:val="center"/>"#) && !front.contains("lnNumType"));
    assert!(rest.contains(r#"<w:pgNumType w:start="1"/>"#) && !rest.contains("vAlign"));
    // Nothing stands at the edges of the cover, and it is not among the pages.
    assert!(!front.contains("headerReference") && !front.contains("footerReference"));
    assert!(part_text(&bytes, "word/header1.xml").contains("Ref"));
    assert!(part_text(&bytes, "word/footer2.xml").contains("SECTIONPAGES"));
    let imported = import(&bytes).unwrap();
    let texts: Vec<_> = imported.texts().collect();
    assert_eq!(texts, ["# Agreement\n", "# Sale\nText\n"]);
    assert_eq!(imported.documents[0].cover, Some(Cover::Middle));
    assert_eq!(imported.fields.value("header"), Some("Ref"));

    let json = r#"{"sides": "two"}"#;
    let bytes = bound(json, Cover::Top, &["text", "cover", "text"]);
    let body = part_text(&bytes, "word/document.xml");
    let sections: Vec<_> = body.split("</w:sectPr>").collect();
    assert_eq!(sections.len(), 4);
    let has = |text: &str| [0, 1, 2].map(|at| sections[at].contains(text));
    assert_eq!(has(r#"<w:type w:val="oddPage"/>"#), [false, true, true]);
    assert_eq!(has("pgNumType"), [false, false, false]);
    assert!(part_text(&bytes, "word/settings.xml").contains("<w:mirrorMargins/>"));
}

#[test]
fn running_content_the_fields_cannot_say_stays_in_the_document() {
    for content in [
        format!("<w:p>{}</w:p>", run("A | B")),
        format!("<w:p>{}</w:p>", run("{{name}}")),
        format!(
            "<w:tbl><w:tr><w:tc><w:p>{}</w:p></w:tc></w:tr></w:tbl>",
            run("Cell")
        ),
    ] {
        let footer = part("ftr", &content);
        let body = format!(
            r#"<w:p>{}</w:p><w:sectPr><w:footerReference r:id="footer"/></w:sectPr>"#,
            run("Body")
        );
        let imported = import(&word(
            &body,
            &rel("footer", "footer", "footer.xml", ""),
            &[("word/footer.xml", footer.as_bytes())],
        ))
        .unwrap();
        assert!(imported.source().len() > "Body\n".len(), "{content}");
        assert_eq!(imported.fields.value("footer"), Some("none"));
        assert!(
            imported.source().starts_with("[footer]\n  "),
            "{}",
            imported.source()
        );
        assert!(imported.losses.is_empty(), "{:?}", imported.losses);
    }
}
