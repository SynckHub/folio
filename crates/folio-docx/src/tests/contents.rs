//! The table of contents in Word files.

use super::*;
use crate::{Original, export_redline};

const SOURCE: &str = "# Agreement\n\n[contents]\n\n#. Sale & purchase {#sale}\n   #. The Seller sells.\n#. Notices\n   #. In writing, under [](#sale).\n\n# Schedule\n\n## Part A\n\nText.\n";

fn word(source: &str) -> Vec<u8> {
    let exported = export(&parse(source), &TestResources::new(&[], "{}")).unwrap();
    assert!(exported.losses.is_empty(), "{:?}", exported.losses);
    difficult::ooxml::validate(&exported.bytes);
    exported.bytes
}

fn document(docx: &[u8]) -> String {
    entry(docx, "word/document.xml")
}

fn entry(docx: &[u8], name: &str) -> String {
    let mut archive = zip::ZipArchive::new(io::Cursor::new(docx)).unwrap();
    let mut text = String::new();
    io::Read::read_to_string(&mut archive.by_name(name).unwrap(), &mut text).unwrap();
    text
}

#[test]
fn a_contents_line_is_words_own_table_of_contents() {
    let docx = word(SOURCE);
    let xml = document(&docx);
    assert!(
        xml.contains(r#" TOC \o "1-3" \h \z \u \b folio_contents "#),
        "{xml}"
    );
    for entry in [
        r#"<w:pStyle w:val="TOC1"/></w:pPr><w:hyperlink w:anchor="_Toc"#,
        "<w:t>2.</w:t><w:tab/><w:t xml:space=\"preserve\">Notices</w:t><w:tab/><w:t>1</w:t>",
        r#"w:anchor="sale" w:history="1"><w:r><w:t>1.</w:t><w:tab/><w:t xml:space="preserve">Sale &amp; purchase</w:t>"#,
        r#"<w:pStyle w:val="TOC2"/>"#,
    ] {
        assert!(xml.contains(entry), "{entry}\n{xml}");
    }
    // With it, or with a field marked as dirty, Word asks everybody who opens the file whether to
    // update fields that "may refer to other files".
    assert!(!entry(&docx, "word/settings.xml").contains("updateFields"));
    assert!(!xml.contains("w:dirty"));
    // Word finds the clause titles by their outline level.
    assert_eq!(
        xml.matches(r#"<w:pStyle w:val="FolioClauseTitle"/>"#)
            .count(),
        2
    );
    assert_eq!(xml.matches(r#"<w:outlineLvl w:val="0"/>"#).count(), 2);

    let imported = import(&docx).unwrap();
    assert_eq!(
        imported.source().matches("[contents]").count(),
        1,
        "{}",
        imported.source()
    );
    assert!(
        imported
            .source()
            .starts_with("# Agreement\n\n[contents]\n\n#. Sale & purchase {#sale}\n"),
        "{}",
        imported.source()
    );
    assert!(
        !imported.source().contains("{#toc"),
        "{}",
        imported.source()
    );
    assert!(!imported.source().contains("# #."), "{}", imported.source());
}

#[test]
fn a_repeated_contents_line_adds_no_second_table() {
    let xml = document(&word("[contents]\n[contents]\n# Sale\n"));
    assert_eq!(xml.matches(r#" TOC \o "#).count(), 1, "{xml}");
}

#[test]
fn the_levels_of_a_list_go_to_word_and_come_back() {
    let source = "[contents] {levels=2}\n# Sale\n## Price\n### Tax\n";
    let docx = word(source);
    let xml = document(&docx);
    assert!(xml.contains(r#" TOC \o "1-2" "#), "{xml}");
    assert_eq!(xml.matches("TOC2").count(), 1, "{xml}");
    assert_eq!(import(&docx).unwrap().source(), source);
}

#[test]
fn a_document_that_is_not_listed_does_not_come_back_in_word() {
    struct Folio;
    impl Resources for Folio {
        fn asset(&self, _: &str) -> io::Result<Vec<u8>> {
            Err(io::ErrorKind::NotFound.into())
        }
        fn is_listed(&self, file: Option<&str>) -> bool {
            file != Some("b.fdoc")
        }
    }
    let [a, b, c] = ["[contents]\n# One\n", "# Two\n", "# Three\n"].map(parse);
    let documents = [
        (Some("a.fdoc"), &a),
        (Some("b.fdoc"), &b),
        (Some("c.fdoc"), &c),
    ];
    let exported = crate::export_with_comments(&documents, &Folio, &[]).unwrap();
    difficult::ooxml::validate(&exported.bytes);
    let xml = document(&exported.bytes);
    // Word would fill its own list with every title. It only counts the pages here.
    assert!(!xml.contains(r" TOC \o "), "{xml}");
    assert_eq!(xml.matches(" PAGEREF ").count(), 2, "{xml}");
    assert_eq!(xml.matches(">Two</w:t>").count(), 1, "{xml}");
    assert!(xml.contains("<w:t>3</w:t>"), "{xml}");
}

#[test]
fn a_document_that_is_not_printed_only_counts_for_the_numbers() {
    struct Folio;
    impl Resources for Folio {
        fn asset(&self, _: &str) -> io::Result<Vec<u8>> {
            Err(io::ErrorKind::NotFound.into())
        }
        fn is_printed(&self, file: Option<&str>) -> bool {
            file == Some("b.fdoc")
        }
    }
    let texts = [
        "#. Kept aside {#aside}\n",
        "[contents]\n#. Sale\nSee [](#aside) and [](#sale).\n#. Price {#sale}\n",
        "#. More\n",
    ];
    let [a, b, c] = texts.map(parse);
    let documents = [
        (Some("a.fdoc"), &a),
        (Some("b.fdoc"), &b),
        (Some("c.fdoc"), &c),
    ];
    let exported = crate::export_with_comments(&documents, &Folio, &[]).unwrap();
    difficult::ooxml::validate(&exported.bytes);
    let xml = document(&exported.bytes);
    assert!(
        !xml.contains("Kept aside") && !xml.contains("More"),
        "{xml}"
    );
    assert!(!xml.contains(r#"w:type="nextPage""#), "{xml}");
    // The title in it has the number that it has in the folio, and so has what refers to it.
    let numbering = entry(&exported.bytes, "word/numbering.xml");
    assert!(
        numbering.contains(r#"<w:startOverride w:val="2"/>"#),
        "{numbering}"
    );
    assert_eq!(xml.matches("REF sale ").count(), 1, "{xml}");
    assert!(!xml.contains("aside"), "{xml}");
}

#[test]
fn an_empty_contents_list_is_still_updatable() {
    let docx = word("# Agreement\n[contents]\nText\n");
    assert_eq!(
        import(&docx).unwrap().source(),
        "# Agreement\n[contents]\nText\n"
    );
}

#[test]
fn words_table_of_contents_becomes_one_line() {
    let field = |kind: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
    let body = format!(
        r#"<w:p><w:r><w:t>Before</w:t></w:r></w:p>
        <w:p>{begin}<w:r><w:instrText xml:space="preserve"> TOC \o "1-3" \h </w:instrText></w:r>{separate}<w:hyperlink w:anchor="_Toc1"><w:r><w:t>Sale</w:t></w:r><w:r><w:tab/></w:r>{begin}<w:r><w:instrText> PAGEREF _Toc1 \h </w:instrText></w:r>{separate}<w:r><w:t>2</w:t></w:r>{end}</w:hyperlink></w:p>
        <w:p><w:r><w:t>Notices</w:t></w:r></w:p>
        <w:p>{end}<w:r><w:br w:type="page"/></w:r></w:p>
        <w:p><w:bookmarkStart w:id="1" w:name="_Toc1"/><w:r><w:t>Sale</w:t></w:r><w:bookmarkEnd w:id="1"/></w:p>"#,
        begin = field("begin"),
        separate = field("separate"),
        end = field("end"),
    );
    let imported = import(&super::word(&body, "", &[])).unwrap();
    assert_eq!(
        imported.source(),
        "Before\n[contents]\n[page break]\nSale\n",
        "{:?}",
        imported.losses
    );
}

#[test]
fn a_list_of_figures_stays_as_text() {
    let body = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> TOC \h \c "Figure" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>Figure 1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
    let imported = import(&super::word(body, "", &[])).unwrap();
    assert!(imported.source().contains("Figure 1"));
    assert!(!imported.source().contains("[contents]"));
}

#[test]
fn a_redline_keeps_the_current_contents_list_unmarked() {
    let old = "# Agreement\n[contents]\n#. Sale\n   #. One.\nEnd\n";
    let new = "# Agreement\n[contents]\n#. Sale\n   #. One.\n#. Notices\n   #. Two.\nEnd\n";
    for (old, new, lists) in [
        (old, new, true),
        (new, old, true),
        (&old.replace("[contents]\n", ""), new, true),
        (old, &new.replace("[contents]\n", ""), false),
    ] {
        let (before, after) = (parse(old), parse(new));
        let resources = TestResources::new(&[], "{}");
        let exported = export_redline(
            &[(None, &after)],
            &resources,
            &[],
            &Original {
                documents: &[(None, &before)],
                resources: &resources,
                added: &[],
                removed: &[],
                author: "Ana",
                date: "2026-12-19T10:00:00Z",
            },
        )
        .unwrap();
        let xml = document(&exported.bytes);
        let count = usize::from(lists);
        assert_eq!(xml.matches("<w:sdt>").count(), count, "{xml}");
        assert_eq!(xml.matches("folio_contents\"").count(), count, "{xml}");
        if let Some((start, end)) = xml.find("<w:sdt>").zip(xml.find("</w:sdt>")) {
            let list = &xml[start..end];
            assert!(!list.contains("<w:ins ") && !list.contains("<w:del "));
        }
        assert_eq!(
            import(&exported.bytes)
                .unwrap()
                .source()
                .matches("[contents]")
                .count(),
            count
        );
    }
}
