pub(super) mod ooxml;

use super::{PNG, part, rel, run, word_parts};
use crate::{Import, Resources, export_documents, import, package};
use folio_format::{Cover, Fields, OwnPages, parse};
use folio_print::{PrintLayout, layout_documents};
use std::fmt::Write as _;
use std::io::{self, Cursor};

/// Where the next document starts.
const NEXT: &str = "=====\n";

struct Fixture {
    bytes: Vec<u8>,
    /// With [`NEXT`] between its documents.
    source: String,
    losses: &'static [&'static str],
}

impl Fixture {
    fn new(
        body: &str,
        relationships: &str,
        parts: &[(&str, &[u8])],
        types: &str,
        source: impl Into<String>,
        losses: &'static [&'static str],
    ) -> Self {
        let mut package = word_parts(body, relationships, parts);
        let content_types = package.get_mut("[Content_Types].xml").unwrap();
        let end = content_types.len() - b"</Types>".len();
        content_types.splice(end..end, types.bytes());
        Self {
            bytes: package::write_zip(package).unwrap(),
            source: source.into(),
            losses,
        }
    }

    fn check(&self) -> PrintLayout {
        let print = self.check_with_reimport_losses(&[]);
        assert!(print.diagnostics().is_empty(), "{:?}", print.diagnostics());
        print
    }

    fn check_with_reimport_losses(&self, reimport_losses: &[&str]) -> PrintLayout {
        let before = import(&self.bytes).unwrap();
        let sources = |import: &Import| import.texts().collect::<Vec<_>>().join(NEXT);
        assert_eq!(sources(&before), self.source);
        assert_eq!(
            before
                .losses
                .iter()
                .map(|loss| loss.kind.to_string())
                .collect::<Vec<_>>(),
            self.losses,
            "{:#?}",
            before.losses
        );
        let parsed: Vec<_> = before.texts().map(parse).collect();
        let files: Vec<_> = (0..parsed.len()).map(|at| at.to_string()).collect();
        let files = files.iter().map(|file| Some(file.as_str()));
        let documents: Vec<_> = files.zip(&parsed).collect();
        let resources = Imported(&before);
        let clean = export_documents(&documents, &resources).unwrap();
        assert!(clean.losses.is_empty(), "{:?}", clean.losses);
        ooxml::validate(&clean.bytes);
        let after = import(&clean.bytes).unwrap();
        assert_eq!(sources(&after), sources(&before));
        let pages = |import: &Import| {
            let documents = import.documents.iter();
            documents
                .map(|own| (own.pages, own.cover))
                .collect::<Vec<_>>()
        };
        assert_eq!(pages(&after), pages(&before));
        assert_eq!(after.fields, before.fields);
        assert_eq!(after.assets, before.assets);
        assert_eq!(
            after
                .losses
                .iter()
                .map(|loss| loss.kind.to_string())
                .collect::<Vec<_>>(),
            reimport_losses
        );

        let print = layout_documents(&documents, &resources).unwrap();
        let bytes = print.pdf().unwrap();
        let pdf = hayro::hayro_syntax::Pdf::new(bytes).unwrap();
        assert_eq!(pdf.pages().len(), print.page_count());
        for (at, page) in pdf.pages().iter().enumerate() {
            let (width, height) = page.base_dimensions();
            let (expected_width, expected_height) = print.page_size(at);
            assert!((width - expected_width).abs() < 0.01);
            assert!((height - expected_height).abs() < 0.01);
        }
        print
    }
}

struct Imported<'a>(&'a Import);

impl Resources for Imported<'_> {
    fn asset(&self, path: &str) -> io::Result<Vec<u8>> {
        self.0
            .assets
            .iter()
            .find(|(name, _)| name == path)
            .map(|(_, bytes)| bytes.clone())
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    fn fields(&self) -> Option<&Fields> {
        Some(&self.0.fields)
    }

    fn pages(&self, file: Option<&str>) -> OwnPages {
        self.0.documents[file.unwrap().parse::<usize>().unwrap()].pages
    }

    fn cover(&self, file: Option<&str>) -> Option<Cover> {
        self.0.documents[file.unwrap().parse::<usize>().unwrap()].cover
    }
}

fn lines(print: &PrintLayout, page: usize) -> Vec<&str> {
    print
        .lines(page)
        .iter()
        .map(|line| line.text.as_str())
        .collect()
}

const A4: &str = r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#;
const NUMBERING_TYPE: &str = r#"<Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/>"#;
const STYLES_TYPE: &str = r#"<Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>"#;
const NOTES_TYPE: &str = r#"<Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/>"#;

#[test]
fn legal_numbering() {
    // Style numbering takes the level from w:lvl/w:pStyle, even when a style's
    // own w:numPr omits w:ilvl. The legal level prints its Roman parent in decimal.
    let numbering = part(
        "numbering",
        r#"
      <w:abstractNum w:abstractNumId="9"><w:multiLevelType w:val="multilevel"/>
        <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="upperRoman"/><w:pStyle w:val="Heading1"/><w:lvlText w:val="(%1)"/></w:lvl>
        <w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:pStyle w:val="Heading2"/><w:isLgl/><w:lvlText w:val="%1.%2"/></w:lvl>
        <w:lvl w:ilvl="2"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="(%3)"/></w:lvl>
        <w:lvl w:ilvl="3"><w:start w:val="1"/><w:numFmt w:val="lowerRoman"/><w:lvlText w:val="(%4)"/></w:lvl>
      </w:abstractNum>
      <w:abstractNum w:abstractNumId="10"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:lvlText w:val="•"/></w:lvl></w:abstractNum>
      <w:num w:numId="1"><w:abstractNumId w:val="9"/></w:num>
      <w:num w:numId="2"><w:abstractNumId w:val="9"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="5"/></w:lvlOverride></w:num>
      <w:num w:numId="3"><w:abstractNumId w:val="10"/></w:num>
    "#,
    );
    let styles = part(
        "styles",
        r#"
      <w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr></w:pPr></w:style>
      <w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr></w:pPr></w:style>
    "#,
    );
    let list = |id, level, text| {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{id}"/></w:numPr></w:pPr>{}</w:p>"#,
            run(text)
        )
    };
    let body = [
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Agreement</w:t></w:r></w:p>
           <w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Scope</w:t></w:r></w:p>"#.into(),
        list(1, 0, "Main"),
        list(1, 1, "Subclause"),
        list(1, 2, "Letter"),
        list(1, 3, "Roman"),
        list(1, 2, "Next letter"),
        list(1, 3, "Roman restarts"),
        list(2, 0, "New series"),
        r#"<w:p><w:pPr><w:tabs><w:tab w:val="left" w:pos="600"/></w:tabs></w:pPr><w:r><w:t>08.</w:t><w:tab/><w:t>Manual</w:t></w:r></w:p>"#.into(),
        list(3, 0, "Bullet"),
        A4.into(),
    ].concat();
    let fixture = Fixture::new(
        &body,
        &[
            rel("styles", "styles", "styles.xml", ""),
            rel("numbers", "numbering", "numbering.xml", ""),
        ]
        .concat(),
        &[
            ("word/styles.xml", styles.as_bytes()),
            ("word/numbering.xml", numbering.as_bytes()),
        ],
        &[STYLES_TYPE, NUMBERING_TYPE].concat(),
        "(I) Agreement\n    #. Scope\n(II) Main\n     #. Subclause\n        #. Letter\n           #. Roman\n        #. Next letter\n           #. Roman restarts\n(V) New series\n08. Manual\n- Bullet\n",
        &[],
    );
    let print = fixture.check();
    assert_eq!(
        lines(&print, 0),
        [
            "(I) Agreement",
            "1.1 Scope",
            "(II) Main",
            "2.1 Subclause",
            "(a) Letter",
            "(i) Roman",
            "(b) Next letter",
            "(i) Roman restarts",
            "(V) New series",
            "08. Manual",
            "• Bullet"
        ]
    );
}

#[test]
fn tables_and_footnotes() {
    let mut body = String::from(
        r#"
      <w:p><w:r><w:t>Terms</w:t><w:footnoteReference w:id="7"/><w:t xml:space="preserve"> and conditions</w:t><w:footnoteReference w:id="42"/></w:r></w:p>
      <w:tbl><w:tblGrid><w:gridCol w:w="4500"/><w:gridCol w:w="4500"/></w:tblGrid>
      <w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:p><w:r><w:t>Service</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Status</w:t></w:r></w:p></w:tc></w:tr>
      <w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr>
        <w:p><w:r><w:t>Group</w:t></w:r></w:p>
        <w:tbl><w:tblGrid><w:gridCol w:w="9000"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>nested value</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
        <w:p><w:r><w:t>after nested table</w:t></w:r></w:p>
      </w:tc></w:tr>
    "#,
    );
    let mut expected = String::from(
        "Terms[footnote: First note] and conditions[footnote: Second note \\ Continuation]\n|= Service {lines=none padding=0,5.5} |= Status | {bold=no}\n| Group \\ nested value \\ after nested table |< |\n",
    );
    for index in 1..=62 {
        let note = if index == 40 {
            r#"<w:r><w:footnoteReference w:id="5"/></w:r>"#
        } else {
            ""
        };
        write!(
            body,
            "<w:tr><w:tc><w:p>{}{note}</w:p></w:tc><w:tc><w:p>{}</w:p></w:tc></w:tr>",
            run(&format!("Service {index:02}")),
            run("Ready")
        )
        .unwrap();
        writeln!(
            expected,
            "| Service {index:02}{} | Ready |",
            if index == 40 {
                "[footnote: Note from a cell]"
            } else {
                ""
            }
        )
        .unwrap();
    }
    write!(body, "</w:tbl>{A4}").unwrap();
    let notes = part(
        "footnotes",
        r#"
      <w:footnote w:id="5"><w:p><w:r><w:footnoteRef/><w:t>Note from a cell</w:t></w:r></w:p></w:footnote>
      <w:footnote w:id="7"><w:p><w:r><w:footnoteRef/><w:t>First note</w:t></w:r></w:p></w:footnote>
      <w:footnote w:id="42"><w:p><w:r><w:footnoteRef/><w:t>Second note</w:t></w:r></w:p><w:p><w:r><w:t>Continuation</w:t></w:r></w:p></w:footnote>
    "#,
    );
    let fixture = Fixture::new(
        &body,
        &rel("notes", "footnotes", "footnotes.xml", ""),
        &[("word/footnotes.xml", notes.as_bytes())],
        NOTES_TYPE,
        expected,
        &["A table inside a table cell became text."],
    );
    let print = fixture.check();
    assert!(print.page_count() > 1);
    let mut entries = Vec::new();
    for page in 0..print.page_count() {
        let text = lines(&print, page);
        assert!(text.windows(2).any(|line| line == ["Service", "Status"]));
        entries.extend(
            text.iter()
                .copied()
                .filter(|line| line.starts_with("Service ")),
        );
        let note = if page == 0 {
            Some("Continuation")
        } else if text.contains(&"Service 403") {
            Some("3. Note from a cell")
        } else {
            None
        };
        if let Some(note) = note {
            let last = print.lines(page).last().unwrap();
            assert_eq!(last.text, note);
            assert!(
                (last.bounds.top + last.bounds.height - (print.page_size(0).1 - 72.)).abs() < 0.01
            );
        } else {
            assert!(!text.iter().any(|line| line.contains("note")));
        }
    }
    assert_eq!(entries.len(), 62);
    for (index, entry) in (1..=62).zip(entries) {
        assert_eq!(
            entry,
            format!("Service {index:02}{}", if index == 40 { "3" } else { "" })
        );
    }
    assert_eq!(&lines(&print, 0)[0], &"Terms1 and conditions2");
}

#[test]
fn fields_and_bookmarks() {
    let body = r#"
      <w:p><w:bookmarkStart w:id="1" w:name="_Delivery_Date"/><w:r><w:t>Delivery terms</w:t></w:r><w:bookmarkEnd w:id="1"/></w:p>
      <w:p><w:r><w:t xml:space="preserve">Date: </w:t></w:r><w:fldSimple w:instr=" DATE "><w:r><w:t>2 December 2026</w:t></w:r></w:fldSimple></w:p>
      <w:p><w:r><w:t xml:space="preserve">See </w:t></w:r><w:hyperlink w:anchor="_Delivery_Date"><w:r><w:t>the terms</w:t></w:r></w:hyperlink><w:r><w:t xml:space="preserve"> or </w:t></w:r>
        <w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> REF _Delivery_Date \h </w:instrText></w:r>
        <w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>the reference</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>
        <w:r><w:t xml:space="preserve"> and </w:t></w:r><w:hyperlink r:id="url"><w:r><w:t>appendix</w:t></w:r></w:hyperlink>
      </w:p>
      <w:p><w:r><w:t xml:space="preserve">Page </w:t></w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple>
        <w:r><w:t xml:space="preserve">, Exhibit </w:t></w:r><w:fldSimple w:instr=" SEQ Exhibit "><w:r><w:t>12</w:t></w:r></w:fldSimple></w:p>
    "#;
    let fixture = Fixture::new(
        body,
        &rel(
            "url",
            "hyperlink",
            "https://example.test/appendix",
            r#"TargetMode="External""#,
        ),
        &[],
        "",
        "Delivery terms {#delivery-date}\nDate: 2 December 2026\nSee [the terms](#delivery-date) or [the reference](#delivery-date) and [appendix](https://example.test/appendix)\nPage 1, Exhibit 12\n",
        &["A value that Word updates, such as a date, is now typed text."],
    );
    let print = fixture.check();
    assert_eq!(
        lines(&print, 0),
        [
            "Delivery terms",
            "Date: 2 December 2026",
            "See the terms or the reference and appendix",
            "Page 1, Exhibit 12"
        ]
    );
}

#[test]
fn review_and_running_content() {
    let body = r#"
      <w:p><w:commentRangeStart w:id="0"/><w:r><w:t xml:space="preserve">Original </w:t></w:r>
        <w:del w:id="1" w:author="Reviewer"><w:r><w:delText>Deleted</w:delText></w:r></w:del>
        <w:ins w:id="2" w:author="Reviewer"><w:r><w:t>accepted.</w:t></w:r></w:ins><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r>
      </w:p>
      <w:p><w:pPr><w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr></w:pPr><w:r><w:t>First section ends.</w:t></w:r></w:p>
      <w:p><w:r><w:t>After section.</w:t><w:br w:type="page"/><w:t>After explicit break.</w:t></w:r></w:p>
      <w:p><w:pPr><w:pageBreakBefore/><w:sectPr><w:type w:val="continuous"/></w:sectPr></w:pPr><w:r><w:t>New page paragraph.</w:t></w:r></w:p>
      <w:p><w:r><w:t>Last section.</w:t></w:r></w:p>
      <w:sectPr><w:headerReference w:type="default" r:id="header"/><w:footerReference w:type="default" r:id="footer"/>
        <w:type w:val="oddPage"/><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="2160" w:right="2160" w:bottom="2160" w:left="2160" w:header="720" w:footer="720" w:gutter="0"/>
      </w:sectPr>"#;
    let header = part("hdr", "<w:p><w:r><w:t>Running header</w:t></w:r></w:p>");
    let footer = part("ftr", "<w:p><w:r><w:t>Running footer</w:t></w:r></w:p>");
    let comments = part(
        "comments",
        r#"<w:comment w:id="0" w:author="Reviewer"><w:p><w:r><w:t>Comment text.</w:t></w:r></w:p></w:comment>"#,
    );
    let fixture = Fixture::new(
        body,
        &[
            rel("header", "header", "header.xml", ""),
            rel("footer", "footer", "footer.xml", ""),
            rel("comments", "comments", "comments.xml", ""),
        ]
        .concat(),
        &[
            ("word/header.xml", header.as_bytes()),
            ("word/footer.xml", footer.as_bytes()),
            ("word/comments.xml", comments.as_bytes()),
        ],
        r#"<Override PartName="/word/header.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/><Override PartName="/word/footer.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml"/><Override PartName="/word/comments.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml"/>"#,
        "Original accepted.\nFirst section ends.\n=====\nAfter section.\n[page break]\nAfter explicit break.\n[page break]\nNew page paragraph.\n=====\n[header]\n  Running header\n[footer]\n  Running footer\nLast section.\n",
        &[],
    );
    let earlier = import(&fixture.bytes).unwrap().earlier.unwrap();
    let first = earlier.texts().next().unwrap();
    assert_eq!(first, "Original Deleted\nFirst section ends.\n");
    let print = fixture.check();
    let imported = import(&fixture.bytes).unwrap();
    let [thread] = imported.comments() else {
        panic!("{:?}", imported.comments());
    };
    assert!(thread.shared);
    assert_eq!(thread.anchor.quote, "Original accepted.");
    assert_eq!(thread.comments[0].author, "Reviewer");
    assert_eq!(thread.comments[0].text, "Comment text.");
    assert_eq!(print.page_size(1), (612., 792.));
    assert_eq!(print.page_count(), 5);
    assert_eq!(
        lines(&print, 0),
        ["Original accepted.", "First section ends."]
    );
    assert_eq!(lines(&print, 1), ["After section."]);
    assert_eq!(lines(&print, 2), ["After explicit break."]);
    assert_eq!(lines(&print, 3), ["New page paragraph."]);
    assert_eq!(lines(&print, 4), ["Last section."]);
    for page in 0..print.page_count() {
        let first = &print.lines(page)[0];
        let margin = if page == 4 { 108. } else { 72. };
        assert_eq!((first.bounds.left, first.bounds.top), (margin, margin));
    }
}

#[test]
fn unicode_and_wrappers() {
    let body = format!(
        r#"
      <w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t>مرحبا بالعالم</w:t></w:r></w:p>
      <w:p><w:smartTag w:uri="urn:example" w:element="city"><w:r><w:t>東京</w:t></w:r></w:smartTag>
        <w:sdt><w:sdtPr><w:alias w:val="Destination"/></w:sdtPr><w:sdtContent><w:r><w:t>と上海</w:t></w:r></w:sdtContent></w:sdt>
      </w:p>
      <w:p><w:r><w:pict xmlns:v="urn:schemas-microsoft-com:vml"><v:shape id="Box"><v:textbox><w:txbxContent>
        <w:p><w:r><w:t>Box one</w:t></w:r></w:p><w:p><w:r><w:t>Box two</w:t></w:r></w:p>
      </w:txbxContent></v:textbox></v:shape></w:pict></w:r></w:p>
      <w:p><w:r><w:t xml:space="preserve">Visible </w:t></w:r><w:r><w:rPr><w:vanish/></w:rPr><w:t xml:space="preserve">editorial note </w:t></w:r><w:r><w:t>end</w:t></w:r></w:p>
      <w:sdt><w:sdtContent><w:tbl><w:tblGrid><w:gridCol w:w="9000"/></w:tblGrid><w:tr>
        <w:sdt><w:sdtContent><w:tc><w:sdt><w:sdtContent><w:p><w:r><w:t>Controlled cell</w:t></w:r></w:p></w:sdtContent></w:sdt></w:tc></w:sdtContent></w:sdt>
      </w:tr></w:tbl></w:sdtContent></w:sdt>
      {A4}"#
    );
    let fixture = Fixture::new(
        &body,
        "",
        &[],
        "",
        "مرحبا بالعالم\n東京と上海\nBox one\nBox two\nVisible end\n| Controlled cell {lines=none padding=0,5.5} |\n",
        &[
            "The text of a text box is now part of the text around it.",
            "Hidden text was left out.",
        ],
    );
    let print = fixture.check();
    assert_eq!(
        lines(&print, 0),
        [
            "مرحبا بالعالم",
            "東京と上海",
            "Box one",
            "Box two",
            "Visible end",
            "Controlled cell"
        ]
    );
    assert!(print.lines(0)[0].clusters.iter().all(|cluster| cluster.rtl));
    let raster = print.rasterize(0, 1.).unwrap();
    for line in &print.lines(0)[..2] {
        let bounds = line.bounds;
        assert!(
            raster.enumerate_pixels().any(|(x, y, pixel)| {
                (bounds.left..bounds.left + bounds.width).contains(&(x as f32))
                    && (bounds.top..bounds.top + bounds.height).contains(&(y as f32))
                    && pixel.0[..3].iter().all(|&channel| channel < 128)
            }),
            "no glyph ink for {}",
            line.text
        );
    }
}

#[test]
fn large_document() {
    let mut body = String::new();
    let mut source = String::new();
    for index in 1..=4_000 {
        let line = format!("Record {index:04} — verified against the signed agreement.");
        write!(body, "<w:p>{}</w:p>", run(&line)).unwrap();
        writeln!(source, "{line}").unwrap();
    }
    body.push_str(A4);
    let print = Fixture::new(&body, "", &[], "", &source, &[]).check();
    assert!((print.page_size(0).0 - 595.28).abs() < 0.01);
    assert!((print.page_size(0).1 - 841.89).abs() < 0.01);
    assert!(print.page_count() > 80);
    let printed: Vec<_> = (0..print.page_count())
        .flat_map(|page| lines(&print, page))
        .collect();
    assert_eq!(printed, source.lines().collect::<Vec<_>>());
}

#[test]
fn raster_images_and_emf_fallback() {
    // The source embeds three raster formats and an EMF in a legacy VML picture.
    let jpeg_color = [60, 170, 90];
    let webp_color = [214, 60, 80];
    let encode = |fmt, rgb| {
        let pixels = image::RgbImage::from_pixel(8, 4, image::Rgb(rgb));
        let mut bytes = Cursor::new(Vec::new());
        pixels.write_to(&mut bytes, fmt).unwrap();
        bytes.into_inner()
    };
    let jpeg = encode(image::ImageFormat::Jpeg, jpeg_color);
    let webp = encode(image::ImageFormat::WebP, webp_color);
    // EMR_HEADER, EMR_RECTANGLE, EMR_EOF. The bounds are 20 by 10 pixels.
    let mut emf = vec![0; 132];
    for (offset, value) in [
        (0, 1_u32),
        (4, 88),
        (16, 19),
        (20, 9),
        (32, 500),
        (36, 250),
        (40, 0x464d4520),
        (44, 0x00010000),
        (48, 132),
        (52, 3),
        (56, 1),
        (72, 1920),
        (76, 1080),
        (80, 508),
        (84, 286),
        (88, 43),
        (92, 24),
        (104, 20),
        (108, 10),
        (112, 14),
        (116, 20),
        (128, 20),
    ] {
        emf[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    let picture = |id, alt, rel, height| {
        format!(
            r#"<w:p><w:r><w:drawing><wp:inline>
          <wp:extent cx="573151" cy="{height}"/><wp:docPr id="{id}" name="Picture {id}" descr="{alt}"/>
          <a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture">
            <pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture">
              <pic:nvPicPr><pic:cNvPr id="{id}" name="Picture {id}"/><pic:cNvPicPr/></pic:nvPicPr>
              <pic:blipFill><a:blip r:embed="{rel}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>
              <pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="573151" cy="{height}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr>
            </pic:pic>
          </a:graphicData></a:graphic>
        </wp:inline></w:drawing></w:r></w:p>"#
        )
    };
    let body = [
        picture(1, "PNG exhibit", "png", 573_151),
        picture(2, "JPEG exhibit", "jpeg", 286_576),
        picture(3, "WebP exhibit", "webp", 286_576),
        r#"<w:p><w:r><w:pict xmlns:v="urn:schemas-microsoft-com:vml">
          <v:shape id="Picture4" alt="EMF exhibit" style="width:45.13pt;height:22.56pt"><v:imagedata r:id="emf"/></v:shape>
        </w:pict></w:r></w:p>"#.into(),
        A4.into(),
    ].concat();
    let fixture = Fixture::new(
        &body,
        &[
            rel("png", "image", "media/exhibit.png", ""),
            rel("jpeg", "image", "media/exhibit.jpeg", ""),
            rel("webp", "image", "media/exhibit.webp", ""),
            rel("emf", "image", "media/exhibit.emf", ""),
        ]
        .concat(),
        &[
            ("word/media/exhibit.png", PNG),
            ("word/media/exhibit.jpeg", &jpeg),
            ("word/media/exhibit.webp", &webp),
            ("word/media/exhibit.emf", &emf),
        ],
        r#"<Default Extension="jpeg" ContentType="image/jpeg"/><Default Extension="webp" ContentType="image/webp"/><Default Extension="emf" ContentType="image/x-emf"/>"#,
        "![PNG exhibit](assets/image1.png) {width=10%}\n![JPEG exhibit](assets/image2.jpeg) {width=10%}\n![WebP exhibit](assets/image3.png) {width=10%}\n![EMF exhibit](assets/image4.png) {width=10%}\n",
        &[],
    );
    let print = fixture.check();
    let imported = import(&fixture.bytes).unwrap();
    assert_eq!(imported.assets[0].1, PNG);
    assert_eq!(imported.assets[1].1, jpeg);
    let drawn = image::load_from_memory(&imported.assets[3].1).unwrap();
    assert_eq!(drawn.width(), 2 * drawn.height());
    let converted =
        image::load_from_memory_with_format(&imported.assets[2].1, image::ImageFormat::Png)
            .unwrap()
            .to_rgb8();
    assert_eq!(converted.dimensions(), (8, 4));
    assert!(converted.pixels().all(|pixel| pixel.0 == webp_color));
    assert_eq!(print.page_count(), 1);
    let raster = print.rasterize(0, 1.).unwrap();
    assert!(raster.pixels().any(|pixel| pixel.0[..3] == webp_color));
    assert!(raster.pixels().any(|pixel| {
        pixel.0[..3]
            .iter()
            .zip(jpeg_color)
            .all(|(&actual, expected)| actual.abs_diff(expected) <= 5)
    }));
}
