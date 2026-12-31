#[path = "../tests/corpus/mod.rs"]
mod difficult;

mod contents;
mod hostile;
mod looks;
mod opening;
mod redline;
mod running;
mod whole;

use crate::package::{self, DRAWING, OFFICE_REL, PACKAGE_REL, WORD, WP};
use crate::{DocxError, Loss, LossKind, Resources, export, import};
use folio_format::{
    BlockAlignment, Document, Kind, Node, NumberingStyle, RunKind, TextRole, TextStyle, parse,
};
use proptest::prelude::*;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

static EMPTY: TestResources = TestResources::new(&[], "");
const PNG: &[u8] = include_bytes!("../tests/fixtures/pixel.png");

/// Assets and the folio's settings and fields as one JSON (empty for standalone text).
struct TestResources {
    assets: &'static [(&'static str, &'static [u8])],
    fields: &'static str,
    parsed: std::sync::OnceLock<folio_format::Fields>,
}

impl TestResources {
    const fn new(assets: &'static [(&'static str, &'static [u8])], fields: &'static str) -> Self {
        Self {
            assets,
            fields,
            parsed: std::sync::OnceLock::new(),
        }
    }
}

impl Resources for TestResources {
    fn asset(&self, path: &str) -> io::Result<Vec<u8>> {
        self.assets
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, bytes)| bytes.to_vec())
            .ok_or(io::ErrorKind::NotFound.into())
    }

    fn fields(&self) -> Option<&folio_format::Fields> {
        (!self.fields.is_empty()).then(|| {
            self.parsed
                .get_or_init(|| folio_format::Fields::from_json(self.fields.as_bytes()).unwrap())
        })
    }
}

fn word(body: &str, relationships: &str, extra: &[(&str, &[u8])]) -> Vec<u8> {
    package::write_zip(word_parts(body, relationships, extra)).unwrap()
}

fn word_parts(
    body: &str,
    relationships: &str,
    extra: &[(&str, &[u8])],
) -> BTreeMap<String, Vec<u8>> {
    let root = format!(
        r#"<Relationships xmlns="{PACKAGE_REL}"><Relationship Id="rel" Type="{OFFICE_REL}/officeDocument" Target="word/document.xml"/></Relationships>"#
    );
    let rels = format!(r#"<Relationships xmlns="{PACKAGE_REL}">{relationships}</Relationships>"#);
    let document = format!(
        r#"<w:document xmlns:w="{WORD}" xmlns:r="{OFFICE_REL}" xmlns:a="{DRAWING}" xmlns:wp="{WP}" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math" xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><w:body>{body}</w:body></w:document>"#
    );
    let mut parts = BTreeMap::from([
        ("[Content_Types].xml".into(), br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#.to_vec()),
        ("_rels/.rels".into(), root.into_bytes()),
        ("word/_rels/document.xml.rels".into(), rels.into_bytes()),
        ("word/document.xml".into(), document.into_bytes()),
    ]);
    parts.extend(
        extra
            .iter()
            .map(|(name, bytes)| (name.to_string(), bytes.to_vec())),
    );
    parts
}

fn run(text: &str) -> String {
    format!(
        "<w:r><w:t xml:space=\"preserve\">{}</w:t></w:r>",
        package::Escaped(text)
    )
}

fn rel(id: &str, kind: &str, path: &str, mode: &str) -> String {
    format!(r#"<Relationship Id="{id}" Type="{OFFICE_REL}/{kind}" Target="{path}" {mode}/>"#)
}

fn part(root: &str, text: &str) -> String {
    format!(r#"<w:{root} xmlns:w="{WORD}">{text}</w:{root}>"#)
}

fn projection(node: Node<'_>, source: &str) -> Vec<(String, TextStyle)> {
    let mut runs: Vec<(String, TextStyle)> = Vec::new();
    for run in node.visible_runs() {
        let RunKind::Visible(style) = run.kind else {
            continue;
        };
        let text = &source[run.source];
        if let Some((previous, before)) = runs.last_mut()
            && *before == style
        {
            previous.push_str(text);
        } else {
            runs.push((text.to_owned(), style));
        }
    }
    runs
}

fn fields(import: &crate::Import) -> Vec<(&str, &str)> {
    import
        .fields
        .iter()
        .map(|(name, value)| (name, value.display().unwrap_or_default()))
        .collect()
}

fn assert_runs(source: &str, index: usize, expected: &[(&str, TextStyle)]) {
    let parsed = parse(source);
    let block = parsed
        .blocks()
        .filter(|node| node.kind() != Kind::Blank)
        .nth(index)
        .unwrap();
    let actual = projection(block, source);
    assert_eq!(
        actual,
        expected
            .iter()
            .map(|(text, style)| (text.to_string(), *style))
            .collect::<Vec<_>>(),
        "{source:?}"
    );
}

#[test]
fn equipment_loan_golden() {
    let result = import(include_bytes!("../tests/fixtures/equipment-loan-word.docx")).unwrap();
    assert_eq!(
        result.source(),
        include_str!("../tests/fixtures/equipment-loan-word.fdoc")
    );
    let earlier = result.earlier.as_ref().unwrap();
    // Whoever added the line left it in the font of the style.
    let inserted =
        "Late returns require written approval. {font=Aptos line-spacing=1.18 first-line=0.12}";
    assert_eq!(result.fields.value("font"), Some("Times New Roman"));
    assert!(result.source().contains(inserted));
    assert_eq!(
        earlier.source(),
        result.source().replace(&format!("{inserted}\n"), "")
    );
    assert_eq!(earlier.fields, result.fields);
    assert_eq!(earlier.authors, ["Fixture Author"]);
    assert_eq!(loss_report(&result.losses), []);
}

#[test]
fn imports_title_styles_alignment_and_precise_run_losses() {
    let styles = part(
        "styles",
        r#"
        <w:style w:styleId="Custom"><w:basedOn w:val="Parent"/></w:style>
        <w:style w:styleId="Parent"><w:name w:val="Heading 2"/><w:pPr><w:jc w:val="center"/></w:pPr></w:style>
        <w:style w:styleId="ByOutline"><w:pPr><w:outlineLvl w:val="5"/></w:pPr></w:style>"#,
    );
    let body = r#"
        <w:p><w:pPr><w:pStyle w:val="Title"/></w:pPr><w:r><w:t>Agreement * A</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Custom"/></w:pPr><w:r><w:rPr><w:b/><w:i/><w:u w:val="single"/><w:strike/><w:highlight w:val="green"/></w:rPr><w:t>All flags</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="ByOutline"/></w:pPr><w:r><w:t>Outline</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Title"/><w:jc w:val="right"/></w:pPr><w:r><w:rPr><w:rFonts w:ascii="Calibri"/><w:sz w:val="40"/><w:color w:val="112233"/><w:smallCaps/></w:rPr><w:t>Second</w:t></w:r><w:r><w:rPr><w:sz w:val="42"/></w:rPr><w:t> title</w:t></w:r></w:p>"#;
    let result = import(&word(
        body,
        &rel("styles", "styles", "styles.xml", ""),
        &[("word/styles.xml", styles.as_bytes())],
    ))
    .unwrap();
    let doc = parse(result.source());
    assert_eq!(
        fields(&result),
        [
            ("heading_font", "Times New Roman"),
            ("heading_1", "size=10 bold=no line-spacing=0.92"),
            ("heading_2", "size=10 align=center line-spacing=0.92"),
            ("heading_6", "size=10 bold=no line-spacing=0.92"),
            ("title", "Agreement * A"),
            ("paper", "letter"),
            ("margins", "normal"),
            ("footer", "none")
        ]
    );
    let headings: Vec<_> = doc
        .headings()
        .map(|heading| (heading.level, heading.node.alignment()))
        .collect();
    use folio_format::BlockAlignment::*;
    assert_eq!(
        headings,
        [(1, None), (2, None), (6, None), (1, Some(Right))]
    );
    // A heading is bold already.
    assert_runs(
        result.source(),
        1,
        &[(
            "All flags",
            TextStyle {
                italic: true,
                underline: true,
                strike: true,
                look: folio_format::TextLook {
                    fill: folio_format::TextColor::read("#00ff00"),
                    ..folio_format::TextLook::default()
                },
                ..TextStyle::default()
            },
        )],
    );
    assert_runs(result.source(), 2, &[("Outline", TextStyle::default())]);
    let look = folio_format::TextLook {
        color: folio_format::TextColor::read("#112233"),
        font: Some(folio_format::PageFont::Calibri),
        size: folio_format::TextSize::new(20.),
        ..folio_format::TextLook::default()
    };
    let small = folio_format::TextLook {
        small_caps: true,
        ..look
    };
    let title = folio_format::TextLook {
        color: Some(folio_format::TextColor::Black),
        font: Some(folio_format::PageFont::TimesNewRoman),
        size: folio_format::TextSize::new(21.),
        ..folio_format::TextLook::default()
    };
    let of = |look| TextStyle {
        look,
        ..TextStyle::default()
    };
    assert_runs(
        result.source(),
        3,
        &[("Second", of(small)), (" ", of(look)), ("title", of(title))],
    );
    assert_eq!(loss_report(&result.losses), []);
}

#[test]
fn keeps_both_versions_of_revised_text_and_imports_comments() {
    let body = r#"
        <w:p><w:pPr><w:rPr><w:del w:id="7"/></w:rPr></w:pPr>
        <w:commentRangeStart w:id="8"/><w:r><w:t xml:space="preserve">Keep </w:t></w:r>
        <w:ins w:id="1"><w:r><w:t xml:space="preserve">new </w:t></w:r></w:ins>
        <w:del w:id="2"><w:r><w:delText>old</w:delText></w:r></w:del>
        <w:moveFrom w:id="3"><w:r><w:t>away</w:t></w:r></w:moveFrom></w:p>
        <w:p><w:moveTo w:id="4"><w:r><w:t>moved</w:t></w:r></w:moveTo>
        <w:commentRangeEnd w:id="8"/><w:r><w:commentReference w:id="8"/></w:r>
        <w:r><w:rPr><w:b/><w:rPrChange w:id="5"><w:rPr><w:b w:val="0"/></w:rPr></w:rPrChange></w:rPr><w:t>!</w:t></w:r></w:p>"#;
    let comments = part("comments", r#"<w:comment w:id="8"/><w:comment w:id="9"/>"#);
    let bytes = word(
        body,
        &rel("comments", "comments", "comments.xml", ""),
        &[("word/comments.xml", comments.as_bytes())],
    );
    let result = import(&bytes).unwrap();
    assert_runs(
        result.source(),
        0,
        &[
            ("Keep new moved", TextStyle::default()),
            (
                "!",
                TextStyle {
                    bold: true,
                    ..TextStyle::default()
                },
            ),
        ],
    );
    assert_eq!(
        result.earlier.as_ref().unwrap().source(),
        // Only the second paragraph's mark was there, and its text was not.
        "Keep oldaway\n!\n"
    );
    assert!(result.losses.is_empty(), "{:?}", result.losses);
    assert_eq!(result.comments().len(), 2);
    assert!(result.comments().iter().all(|thread| thread.shared));
    assert_eq!(result.comments()[0].anchor.quote, "Keep new moved");
    assert_eq!(result.comments()[1].anchor.resolve(result.source()), None);
}

#[test]
fn numbers_word_lists_with_restarts_and_shared_counters() {
    let numbering = part(
        "numbering",
        r#"
        <w:abstractNum w:abstractNumId="7">
         <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl>
         <w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1.%2"/></w:lvl>
         <w:lvl w:ilvl="2"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="(%3)"/></w:lvl>
         <w:lvl w:ilvl="3"><w:start w:val="4"/><w:numFmt w:val="upperRoman"/><w:lvlText w:val="(%4)"/><w:lvlRestart w:val="0"/></w:lvl>
         <w:lvl w:ilvl="4"><w:start w:val="9"/><w:numFmt w:val="lowerRoman"/><w:lvlText w:val="(%5)"/></w:lvl>
         <w:lvl w:ilvl="5"><w:start w:val="28"/><w:numFmt w:val="upperLetter"/><w:lvlText w:val="(%6)"/></w:lvl>
         <w:lvl w:ilvl="6"><w:numFmt w:val="bullet"/><w:lvlText w:val="•"/></w:lvl>
        </w:abstractNum>
        <w:num w:numId="1"><w:abstractNumId w:val="7"/></w:num>
        <w:num w:numId="2"><w:abstractNumId w:val="7"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="4"/></w:lvlOverride></w:num>
        <w:num w:numId="3"><w:abstractNumId w:val="7"/><w:lvlOverride w:ilvl="0"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/><w:lvlText w:val="Section %1"/></w:lvl></w:lvlOverride></w:num>"#,
    );
    let p = |id, level, text| {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{id}"/></w:numPr></w:pPr>{}</w:p>"#,
            run(text)
        )
    };
    let body = [
        (1, 0, "One"),
        (1, 1, "Decimal"),
        (1, 2, "Letter"),
        (1, 3, "Roman"),
        (1, 4, "Lower"),
        (1, 5, "Upper"),
        (1, 6, "Bullet"),
        (1, 0, "Two"),
        (1, 1, "Restart"),
        (1, 2, "Restart letter"),
        (1, 3, "No restart"),
        (2, 0, "Other list"),
        (1, 0, "Resume"),
        (3, 0, "Plain"),
    ]
    .into_iter()
    .map(|(id, level, t)| p(id, level, t))
    .collect::<String>();
    let result = import(&word(
        &body,
        &rel("num", "numbering", "numbering.xml", ""),
        &[("word/numbering.xml", numbering.as_bytes())],
    ))
    .unwrap();
    let doc = parse(result.source());
    let numbers: Vec<_> = doc
        .clause_numbers(&NumberingStyle::default())
        .into_iter()
        .map(|n| (n.display.into_owned(), n.clause.level))
        .collect();
    let expected = [
        ("1.", 1),
        ("1.1", 2),
        ("(a)", 3),
        ("(IV)", 4),
        ("(ix)", 5),
        ("(BB)", 6),
        ("2.", 1),
        ("2.1", 2),
        ("(a)", 3),
        ("(V)", 4),
        ("4.", 1),
        ("5.", 1),
    ];
    assert_eq!(numbers, expected.map(|(n, level)| (n.to_string(), level)));
    assert_eq!(
        doc.blocks()
            .flat_map(Node::descendants)
            .filter(|n| n.kind() == Kind::Bullet)
            .count(),
        1
    );
    assert_eq!(
        loss_report(&result.losses),
        [loss(
            "Paragraph 14",
            "A number that Word counted is now typed text."
        )]
    );
    let text: Vec<_> = projected(&doc).into_iter().map(|(_, text)| text).collect();
    assert_eq!(
        text,
        [
            "1. One",
            "1.1 Decimal",
            "(a) Letter",
            "(IV) Roman",
            "(ix) Lower",
            "(BB) Upper",
            "Bullet",
            "2. Two",
            "2.1 Restart",
            "(a) Restart letter",
            "(V) No restart",
            "4. Other list",
            "5. Resume",
            "Section 6 Plain"
        ]
    );
}

#[test]
fn imports_relationships_images_tables_footnotes_and_page_setup() {
    let body = r#"
      <w:p><w:pPr><w:pageBreakBefore/></w:pPr><w:hyperlink r:id="url"><w:r><w:t>Web</w:t></w:r></w:hyperlink><w:r><w:t xml:space="preserve"> and </w:t></w:r><w:hyperlink w:anchor="_Due_Date"><w:r><w:t>due</w:t></w:r></w:hyperlink><w:r><w:footnoteReference w:id="42"/><w:br w:type="page"/></w:r></w:p>
      <w:p><w:bookmarkStart w:name="_Due_Date" w:id="1"/><w:r><w:t>Target</w:t></w:r><w:bookmarkEnd w:id="1"/></w:p>
      <w:p><w:bookmarkStart w:name="Due-Date" w:id="2"/><w:r><w:t>Another target</w:t></w:r><w:bookmarkEnd w:id="2"/></w:p>
      <w:tbl><w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>A|B</w:t></w:r></w:p><w:p><w:r><w:t>extra</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>C</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
      <w:p><w:r><w:drawing><wp:inline><wp:docPr id="1" name="test" descr="A [pixel]"/><a:graphic><a:graphicData><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:blipFill><a:blip r:embed="image"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>
      <w:sectPr><w:pgSz w:w="11900" w:h="16840"/><w:pgMar w:top="720" w:bottom="718" w:left="721" w:right="720"/></w:sectPr>"#;
    let notes = part(
        "footnotes",
        r#"<w:footnote w:id="42"><w:p><w:r><w:footnoteRef/><w:t>A note.</w:t></w:r></w:p></w:footnote>"#,
    );
    let rels = [
        rel(
            "url",
            "hyperlink",
            "https://example.test/a?x=3&amp;y=(1)",
            r#"TargetMode="External""#,
        ),
        rel("image", "image", "media/thing.PNG", ""),
        rel("notes", "footnotes", "footnotes.xml", ""),
    ]
    .concat();
    let result = import(&word(
        body,
        &rels,
        &[
            ("word/media/thing.PNG", PNG),
            ("word/footnotes.xml", notes.as_bytes()),
        ],
    ))
    .unwrap();
    assert_eq!(result.assets, [("assets/image1.png".into(), PNG.to_vec())]);
    assert_eq!(loss_report(&result.losses), []);
    let source = &result.source();
    assert!(
        source.contains(
            "[Web](https://example.test/a?x=3&y=\\(1\\)) and [due](#due-date)[footnote: A note.]"
        ),
        "{source}"
    );
    let doc = parse(source);
    assert_eq!(
        fields(&result),
        [("paper", "a4"), ("margins", "compact"), ("footer", "none")]
    );
    assert_eq!(
        doc.labels().map(|(label, _)| label).collect::<Vec<_>>(),
        ["due-date", "due-date-2"]
    );
    assert_eq!(doc.cross_references().next().unwrap().target, "due-date");
    assert_eq!(
        doc.blocks()
            .filter(|node| node.kind() == Kind::PageBreak)
            .count(),
        2
    );
    assert_runs(
        source,
        1,
        &[
            (
                "Web",
                TextStyle {
                    link: true,
                    ..TextStyle::default()
                },
            ),
            (" and ", TextStyle::default()),
            (
                "due",
                TextStyle {
                    link: true,
                    ..TextStyle::default()
                },
            ),
            (
                "[footnote: A note.]",
                TextStyle {
                    role: TextRole::Footnote,
                    ..TextStyle::default()
                },
            ),
        ],
    );
    assert_runs(source, 5, &[("A|BextraC", TextStyle::default())]);
    assert_runs(
        source,
        6,
        &[(
            "A [pixel]",
            TextStyle {
                role: TextRole::Alt,
                ..TextStyle::default()
            },
        )],
    );
}

#[test]
fn unsupported_word_objects_keep_available_text_and_report_losses() {
    // A field cannot hold a table, so it stays as text, above the rest.
    let header = part(
        "hdr",
        &format!(
            "<w:tbl><w:tr><w:tc><w:p>{}</w:p></w:tc></w:tr></w:tbl>",
            run("Header text")
        ),
    );
    let footer = part("ftr", &format!("<w:p>{}</w:p>", run("Footer text")));
    let chart = r#"<c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:v>Chart text</c:v></c:chart>"#;
    let body = r#"<w:p><w:sdt><w:sdtContent><w:r><w:t>Control.</w:t></w:r></w:sdtContent></w:sdt>
      <w:fldSimple w:instr=" DATE "><w:r><w:t xml:space="preserve"> Today.</w:t></w:r></w:fldSimple>
      <w:r><w:fldChar w:fldCharType="begin"/><w:instrText> HYPERLINK "mailto:a@example.test" </w:instrText><w:fldChar w:fldCharType="separate"/><w:t xml:space="preserve"> Email.</w:t><w:fldChar w:fldCharType="end"/></w:r>
      <w:r><w:pict><w:txbxContent><w:p><w:r><w:t xml:space="preserve"> Box.</w:t></w:r></w:p></w:txbxContent></w:pict></w:r>
      <m:oMath><m:r><m:t> x+y.</m:t></m:r></m:oMath>
      <w:r><w:object/><w:drawing><c:chart r:id="chart"/></w:drawing></w:r></w:p>
      <w:sectPr><w:headerReference r:id="header"/><w:footerReference r:id="footer"/><w:pgSz w:w="13000" w:h="40000"/><w:pgMar w:left="5000"/></w:sectPr>"#;
    let rels = [
        rel("header", "header", "header.xml", ""),
        rel("footer", "footer", "footer.xml", ""),
        rel("chart", "chart", "chart.xml", ""),
    ]
    .concat();
    let result = import(&word(
        body,
        &rels,
        &[
            ("word/header.xml", header.as_bytes()),
            ("word/footer.xml", footer.as_bytes()),
            ("word/chart.xml", chart.as_bytes()),
        ],
    ))
    .unwrap();
    let doc = parse(result.source());
    assert!(
        result.source().starts_with(
            "[header]\n  | Header text {lines=none padding=0,5.5} |\n[footer]\n  Footer text\nControl."
        ),
        "{}",
        result.source()
    );
    let projected: Vec<_> = projected(&doc).into_iter().map(|(_, text)| text).collect();
    assert_eq!(
        projected,
        [
            "",
            "Header text",
            "",
            "Footer text",
            "Control. Today. Email.",
            "Box. x+y. Chart text",
        ]
    );
    assert!(
        doc.blocks()
            .flat_map(Node::descendants)
            .any(|node| node.kind() == Kind::Link)
    );
    for message in [
        "A value that Word updates, such as a date, is now typed text.",
        "The text of a text box is now part of the text around it.",
        "An equation is now a line of text.",
        "An embedded object was flattened.",
        "A chart was replaced with its text.",
        "The paper is smaller or larger than Folio's can be. The pages are now A4.",
        "Some margins were narrower or wider than Folio's can be, and changed.",
    ] {
        assert!(
            result
                .losses
                .iter()
                .any(|loss| loss.kind.to_string() == message),
            "{message} missing from {:#?}",
            result.losses
        );
    }
}

#[test]
fn escapes_word_paragraphs_and_retains_literal_punctuation() {
    let examples = [
        "1. Plain",
        "1. ",
        "# ",
        "- ",
        "> ",
        "(a) ",
        "(a) Plain",
        "#. Plain",
        "# Hash",
        "\\1. Slash",
        "- Bullet",
        "* Bullet",
        "> Quote",
        "[line]",
        "```fence",
        "[page break]",
        "[footnote: definition]",
        "[footnote: definition",
        "{{x}}",
        "*a* **b** __c__ ~~d~~ ==e==",
        "<b>tag</b>",
        "![x](y)",
        "single * and # plain [",
        "last \\",
        "\u{feff}Text",
    ];
    let body = examples
        .iter()
        .map(|example| format!("<w:p>{}</w:p>", run(example)))
        .collect::<String>();
    let result = import(&word(&body, "", &[])).unwrap();
    let doc = parse(result.source());
    let paragraphs: Vec<_> = doc
        .blocks()
        .filter(|node| node.kind() != Kind::Blank)
        .collect();
    assert_eq!(paragraphs.len(), examples.len());
    for (index, example) in examples.iter().enumerate() {
        assert_eq!(paragraphs[index].kind(), Kind::Paragraph, "{example:?}");
        assert_runs(result.source(), index, &[(example, TextStyle::default())]);
    }
    assert!(result.source().contains("single * and # plain [\n"));
    assert!(result.losses.is_empty());
}

#[test]
fn bare_addresses_export_as_hyperlinks_and_import_back_bare() {
    let source = "See https://example.test/a?b=1, or write to legal@example.test.\n";
    let docx = export(&parse(source), &EMPTY).unwrap();
    assert!(docx.losses.is_empty(), "{:?}", docx.losses);
    let mut archive = package::Archive::new(&docx.bytes).unwrap();
    let rels = package::Xml::required(&mut archive, "word/_rels/document.xml.rels").unwrap();
    let rels = rels.parse().unwrap();
    let targets: Vec<_> = rels
        .descendants()
        .filter(|node| node.attribute("TargetMode") == Some("External"))
        .filter_map(|node| node.attribute("Target"))
        .collect();
    assert_eq!(
        targets,
        ["https://example.test/a?b=1", "mailto:legal@example.test"]
    );
    let imported = import(&docx.bytes).unwrap();
    assert!(imported.losses.is_empty(), "{:?}", imported.losses);
    assert_eq!(imported.source(), source);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]
    #[test]
    fn escaped_word_run_text_stays_plain(punctuation in prop::collection::vec(
        prop_oneof![Just('*'), Just('#'), Just('['), Just(']'), Just('~'), Just('_'), Just('='), Just('{'), Just('}'),
                     Just('('), Just(')'), Just(' '), Just('-'), Just('`'), Just('\\'), Just('.'), Just('>'), Just('|'),
                     Just('<'), Just('!'), Just('1'), Just('a'), Just('é'), Just('界')], 0..96)) {
        let text = punctuation.into_iter().collect::<String>();
        let text = text.trim_start_matches(' ');
        if !text.is_empty() {
            let bytes = word(&format!("<w:p>{}</w:p>", run(text)), "", &[]);
            let result = import(&bytes).unwrap();
            let doc = parse(result.source());
            prop_assert_eq!(doc.blocks().len(), 1, "{:?}", result.source());
            prop_assert_eq!(doc.block(0).unwrap().kind(), Kind::Paragraph);
            prop_assert_eq!(projection(doc.block(0).unwrap(), result.source()), vec![(text.to_owned(), TextStyle::default())], "{:?}", result.source());
            prop_assert!(result.losses.is_empty());
        }
    }
}

#[test]
fn table_columns_keep_their_widths_and_alignment_through_word() {
    let resources = TestResources::new(&[], "{}");
    for (source, sized) in [
        (
            "|= Item {width=60%} |= Days {width=15% align=center} |= Fee {width=25% align=right} |\n| A | 1 | 2 |\n",
            true,
        ),
        // Without a header the first row says it, and joined cells do not.
        (
            "| Cover {align=center} |< |< |\n| {width=20%} | B {width=50%} | 7 {width=10% align=right} |\n| C | D | 8 |\n",
            true,
        ),
        (
            "|= Even {width=50%} |= More {width=50%} |\n| A | 1 |\n",
            true,
        ),
        ("|= Item |= Fee {align=right} |\n| A | 1 |\n", false),
        ("| Name | Date {align=right} |\n", false),
    ] {
        let output = crate::export_documents(&[(None, &parse(source))], &resources).unwrap();
        assert!(output.losses.is_empty(), "{source}");
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&output.bytes)).unwrap();
        let mut xml = String::new();
        let mut document = archive.by_name("word/document.xml").unwrap();
        std::io::Read::read_to_string(&mut document, &mut xml).unwrap();
        assert_eq!(xml.contains(r#"<w:tblLayout w:type="fixed"/>"#), sized);
        assert!(xml.contains("<w:tblCellMar>"));
        assert_eq!(xml.contains("w:shd"), source.contains("|="), "{source}");
        let back = import(&output.bytes).unwrap();
        assert_eq!(back.source(), source);
        assert_eq!(loss_report(&back.losses), []);
    }
}

#[test]
fn columns_that_someone_sized_in_word_keep_their_share_of_the_page() {
    let table = |layout: &str, widths: &[u32], kind: &str| {
        let grid: String = widths
            .iter()
            .map(|width| format!(r#"<w:gridCol w:w="{width}"/>"#))
            .collect();
        let cells: String = widths
            .iter()
            .map(|width| {
                format!(
                    r#"<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="{kind}"/></w:tcPr><w:p>{}</w:p></w:tc>"#,
                    run("x")
                )
            })
            .collect();
        let body = format!(
            r#"<w:tbl><w:tblPr>{layout}</w:tblPr><w:tblGrid>{grid}</w:tblGrid><w:tr>{cells}</w:tr></w:tbl><w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>"#
        );
        let source = import(&word(&body, "", &[])).unwrap();
        source.source().trim_end().to_owned()
    };
    // The room for text is 9026 wide. Word lets a table reach into the margins.
    assert_eq!(
        table("", &[2300, 6942], "dxa"),
        "| x {lines=none padding=0,5.5 width=25%} | x {width=75%} |"
    );
    assert_eq!(
        table("", &[1805, 2708], "dxa"),
        "| x {lines=none padding=0,5.5 width=20%} | x {width=30%} |"
    );
    assert_eq!(
        table("", &[4513, 4513], "dxa"),
        "| x {lines=none padding=0,5.5 width=50%} | x {width=50%} |"
    );
    assert_eq!(
        table("", &[2300, 6942], "auto"),
        "| x {lines=none padding=0,5.5} | x |"
    );
    assert_eq!(
        table(r#"<w:tblLayout w:type="fixed"/>"#, &[4513, 4513], "dxa"),
        "| x {lines=none padding=0,5.5 width=50%} | x {width=50%} |"
    );
}

#[test]
fn margins_of_any_length_go_to_word_and_back() {
    for (margins, fields_json, twips) in [
        ("normal", r#"{"margins": "normal"}"#, 1440),
        ("compact", r#"{"margins": "compact"}"#, 720),
        ("wide", r#"{"margins": "wide"}"#, 2160),
        ("2.5 cm", r#"{"margins": "2.5 cm"}"#, 1417),
        ("0.5 cm", r#"{"margins": "0.5 cm"}"#, 283),
        ("7 cm", r#"{"margins": "7 cm"}"#, 3969),
    ] {
        let resources = TestResources::new(&[], fields_json);
        let output = crate::export_documents(&[(None, &parse("Text"))], &resources).unwrap();
        assert!(output.losses.is_empty(), "{margins}");
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&output.bytes)).unwrap();
        let mut xml = String::new();
        let mut document = archive.by_name("word/document.xml").unwrap();
        std::io::Read::read_to_string(&mut document, &mut xml).unwrap();
        for side in ["top", "bottom", "left", "right"] {
            let side = format!(r#"w:{side}="{twips}""#);
            assert!(xml.contains(&side), "{side} for {margins}");
        }
        let back = import(&output.bytes).unwrap();
        assert!(fields(&back).contains(&("margins", margins)), "{margins}");
        assert_eq!(loss_report(&back.losses), []);
    }
}

#[test]
fn export_resources_and_deterministic_package() {
    let resources = TestResources::new(
        &[("assets/pixel.png", PNG)],
        r#"{"title": "Test & title", "paper": "a4", "margins": "wide", "company": "Acme"}"#,
    );
    let doc = parse(
        "See [appendix](#appendix).\n\n![Pixel](assets/pixel.png \"Caption\")\n\n![Repeated](assets/pixel.png)",
    );
    let appendix = parse("# Appendix {#appendix}\n\nTerms for {{company}}");
    let assets = parse("# Appendix notes");
    let docs = [&doc, &appendix, &assets].map(|document| (None, document));
    let output = crate::export_documents(&docs, &resources).unwrap();
    assert_eq!(
        output.bytes,
        crate::export_documents(&docs, &resources).unwrap().bytes
    );
    assert!(output.losses.is_empty());
    difficult::ooxml::validate(&output.bytes);
    let imported = import(&output.bytes).unwrap();
    assert_eq!(
        imported.assets,
        [("assets/image1.png".into(), PNG.to_vec())]
    );
    let source: String = imported.texts().collect();
    assert!(source.contains("Terms for Acme"), "{source}");
    assert!(source.contains("![Pixel](assets/image1.png) {width=1%}\nCaption"));
    assert!(
        source
            .lines()
            .any(|line| line == "![Repeated](assets/image1.png) {width=1%}")
    );
    let parsed = parse(&source);
    assert_eq!(
        fields(&imported),
        [
            ("title", "Test & title"),
            ("paper", "a4"),
            ("margins", "wide"),
            ("footer", "{{page}}")
        ]
    );
    assert_eq!(parsed.headings().count(), 2);
    assert_eq!(parsed.cross_references().count(), 1);
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&output.bytes)).unwrap();
    let names = archive.file_names().map(Result::unwrap).collect::<Vec<_>>();
    assert_eq!(
        names
            .iter()
            .filter(|name| name.starts_with("word/media/"))
            .count(),
        1
    );
    assert!(archive.by_name("docProps/core.xml").is_ok());
}

#[test]
fn exports_webp_as_png_with_the_original_pixels_and_extent() {
    let resources = TestResources::new(
        &[(
            "assets/swatch.WEBP",
            include_bytes!("../tests/fixtures/swatch.webp"),
        )],
        "",
    );
    let source = "![Swatch](assets/swatch.WEBP)\n![Again](assets/swatch.WEBP)";
    let output = export(&parse(source), &resources).unwrap();
    assert!(output.losses.is_empty());

    let imported = import(&output.bytes).unwrap();
    let [(path, png)] = imported.assets.as_slice() else {
        panic!("expected one embedded asset");
    };
    assert_eq!(path, "assets/image1.png");
    let pixels = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .unwrap()
        .to_rgba8();
    assert_eq!(pixels.dimensions(), (2, 1));
    assert_eq!(pixels.as_raw(), &[255, 0, 0, 255, 0, 0, 255, 64]);

    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(output.bytes)).unwrap();
    let mut xml = String::new();
    std::io::Read::read_to_string(&mut archive.by_name("word/document.xml").unwrap(), &mut xml)
        .unwrap();
    assert_eq!(
        xml.matches(r#"<wp:extent cx="19050" cy="9525"/>"#).count(),
        2
    );
}

#[test]
fn paper_defaults_to_a4_and_unknown_paper_is_a4_with_a_loss() {
    for (json, paper, loss) in [
        ("{}", "a4", false),
        (r#"{"paper": "letter"}"#, "letter", false),
        (r#"{"paper": "legal"}"#, "legal", false),
        (r#"{"paper": "b9"}"#, "a4", true),
    ] {
        let exported = export(&parse("Text"), &TestResources::new(&[], json)).unwrap();
        assert_eq!(
            exported
                .losses
                .iter()
                .any(|loss| loss.kind.to_string().contains("replaced with A4")),
            loss,
            "{json}"
        );
        assert_eq!(
            fields(&import(&exported.bytes).unwrap()),
            [
                ("paper", paper),
                ("margins", "normal"),
                ("footer", "{{page}}")
            ],
            "{json}"
        );
    }
}

#[test]
fn round_trips_figure_sizes_and_justification_through_docx_xml() {
    let resources = TestResources::new(
        &[("assets/pixel.png", PNG), ("assets/opaque.wmf", b"opaque")],
        r#"{"paper": "a4", "margins": "compact"}"#,
    );
    let source = "![Natural](assets/pixel.png)\n\n\
                  ![Centered](assets/pixel.png) {width=50% align=center #exhibit}\n\n\
                  ![Right](assets/pixel.png) {width=30% crop=0,12.5,0,40 align=right}\n\n\
                  [Exhibit](#exhibit)";
    let exported = export(&parse(source), &resources).unwrap();
    assert!(exported.losses.is_empty());
    let mut archive = package::Archive::new(&exported.bytes).unwrap();
    let xml = package::Xml::required(&mut archive, "word/document.xml").unwrap();
    let xml = xml.parse().unwrap();
    let extents = xml
        .descendants()
        .filter(|node| node.has_tag_name((WP, "extent")))
        .map(|extent| {
            let paragraph = extent
                .ancestors()
                .find(|node| node.has_tag_name((WORD, "p")))
                .unwrap();
            let justification = paragraph
                .descendants()
                .find(|node| node.has_tag_name((WORD, "jc")))
                .and_then(|node| node.attribute((WORD, "val")));
            let inner = paragraph
                .descendants()
                .find(|node| node.has_tag_name((DRAWING, "ext")))
                .unwrap();
            let cx = extent.attribute("cx").unwrap();
            let cy = extent.attribute("cy").unwrap();
            assert_eq!(inner.attribute("cx"), Some(cx));
            assert_eq!(inner.attribute("cy"), Some(cy));
            (cx, cy, justification)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        extents,
        [
            ("9525", "9525", None),
            ("3322800", "3322800", Some("center")),
            ("1993680", "1993680", Some("right")),
        ]
    );
    let bookmark = xml
        .descendants()
        .find(|node| node.has_tag_name((WORD, "bookmarkStart")))
        .unwrap();
    let link = xml
        .descendants()
        .find(|node| node.has_tag_name((WORD, "hyperlink")))
        .unwrap();
    assert_eq!(
        link.attribute((WORD, "anchor")),
        bookmark.attribute((WORD, "name"))
    );

    let imported = import(&exported.bytes).unwrap();
    assert!(imported.losses.is_empty());
    let document = parse(imported.source());
    let figures: Vec<_> = document
        .blocks()
        .filter(|node| node.kind() == Kind::Figure)
        .collect();
    assert_eq!(
        figures
            .iter()
            .map(|figure| (
                figure.width(),
                figure.crop().to_string(),
                figure.alignment()
            ))
            .collect::<Vec<_>>(),
        [
            (Some(1), "0,0,0,0".into(), None), // The natural 1 px drawing is below one percent.
            (Some(50), "0,0,0,0".into(), Some(BlockAlignment::Center)),
            (Some(30), "0,12.5,0,40".into(), Some(BlockAlignment::Right)),
        ]
    );
    assert_eq!(
        document.cross_references().next().unwrap().target,
        figures[1].label().unwrap()
    );

    let estimated = export(
        &parse("![Opaque](assets/opaque.wmf) {width=50%}"),
        &resources,
    )
    .unwrap();
    assert_eq!(
        estimated.losses[0].kind.to_string(),
        "The figure size was estimated."
    );
}

#[test]
fn round_trips_script_runs_and_a_footnote() {
    let source = "x^2^ H~2~O **^a\\ b^** ~sub~~~struck~~.[footnote: A **b** note.]\n";
    let exported = export(&parse(source), &EMPTY).unwrap();
    assert!(exported.losses.is_empty(), "{:?}", exported.losses);
    let mut archive = package::Archive::new(&exported.bytes).unwrap();
    let xml = package::Xml::required(&mut archive, "word/document.xml").unwrap();
    let xml = xml.parse().unwrap();
    let alignments: Vec<_> = xml
        .descendants()
        .filter(|node| node.has_tag_name((WORD, "vertAlign")))
        .map(|node| node.attribute((WORD, "val")).unwrap())
        .collect();
    assert_eq!(
        alignments,
        [
            "superscript",
            "subscript",
            "superscript",
            "superscript",
            "superscript",
            "subscript",
        ]
    );
    let imported = import(&exported.bytes).unwrap();
    assert!(imported.losses.is_empty(), "{:?}", imported.losses);
    assert_eq!(imported.source(), source);
}

/// Word starts a line on the right, and puts its words in order, only if the file says so.
#[test]
fn tells_word_what_is_read_from_right_to_left() {
    let source =
        "עם **Synergy** בלבד\nEnglish with עם inside.\n- **עם**\nעם {align=center}\n| עם | 1 |\n";
    let exported = export(&parse(source), &EMPTY).unwrap();
    let mut archive = package::Archive::new(&exported.bytes).unwrap();
    let xml = package::Xml::required(&mut archive, "word/document.xml").unwrap();
    let xml = xml.parse().unwrap();
    let has = |node: roxmltree::Node<'_, '_>, name: &str| {
        node.descendants()
            .any(|node| node.has_tag_name((WORD, name)))
    };
    let lines = xml
        .descendants()
        .filter(|node| node.has_tag_name((WORD, "p")));
    let turned: Vec<_> = lines.map(|line| has(line, "bidi")).collect();
    assert_eq!(turned[..6], [true, false, true, true, true, false]);
    for run in xml
        .descendants()
        .filter(|node| node.has_tag_name((WORD, "r")))
    {
        let words = run.descendants().filter(|node| node.is_text());
        let text: String = words.filter_map(|node| node.text()).collect();
        assert_eq!(
            has(run, "rtl"),
            text.contains('ע') || text.trim() == "בלבד",
            "{text}"
        );
        assert!(
            !has(run, "rtl") || has(run, "b") == has(run, "bCs"),
            "{text}"
        );
    }
    assert_eq!(import(&exported.bytes).unwrap().source(), source);
}

#[test]
fn imports_figure_extents_relative_to_each_word_section() {
    let drawing = |extent: &str| {
        format!(
            r#"<w:r><w:drawing><wp:inline>{extent}<wp:docPr descr="Exhibit"/><a:graphic><a:graphicData><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:blipFill><a:blip r:embed="image"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
        )
    };
    let extent = r#"<wp:extent cx="2114550" cy="1000000"/>"#;
    let first_section = r#"<w:sectPr><w:pgSz w:w="10000" w:h="15000"/><w:pgMar w:left="1000" w:right="2000" w:gutter="1000"/></w:sectPr>"#;
    let bytes = word(
        &format!(
            "<w:p><w:pPr><w:jc w:val=\"center\"/>{first_section}</w:pPr>{}</w:p>\
             <w:p><w:pPr><w:jc w:val=\"end\"/></w:pPr>{}</w:p>\
             <w:p><w:pPr><w:jc w:val=\"center\"/></w:pPr>{}</w:p>\
             <w:p>{}</w:p><w:sectPr/>",
            drawing(extent),
            drawing(extent),
            drawing(""),
            drawing(r#"<wp:extent cx="18446744073709551615" cy="1"/>"#)
        ),
        &rel("image", "image", "media/thing.png", ""),
        &[("word/media/thing.png", PNG)],
    );
    let imported = import(&bytes).unwrap();
    assert_eq!(
        imported.texts().collect::<String>(),
        "![Exhibit](assets/image1.png) {width=56% align=center}\n\
         ![Exhibit](assets/image1.png) {width=36% align=right}\n\
         ![Exhibit](assets/image1.png) {align=center}\n\
         ![Exhibit](assets/image1.png) {width=100%}\n"
    );
}

#[test]
fn export_starts_each_document_on_a_new_page_in_list_order() {
    let agreement = parse("#. Agreement");
    let fees = parse("#. Fees");
    let annex = parse("#. Annex");
    let output = crate::export_documents(
        &[&annex, &agreement, &fees].map(|document| (None, document)),
        &EMPTY,
    )
    .unwrap();
    let mut archive = package::Archive::new(&output.bytes).unwrap();
    let xml = package::Xml::required(&mut archive, "word/document.xml").unwrap();
    let xml = xml.parse().unwrap();
    let content: Vec<_> = xml
        .descendants()
        .filter_map(|node| {
            if node.has_tag_name((WORD, "sectPr")) {
                Some("[section]")
            } else if node.has_tag_name((WORD, "t")) {
                node.text()
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        content,
        [
            "Annex",
            "[section]",
            "Agreement",
            "[section]",
            "Fees",
            "[section]"
        ]
    );
    assert!(
        matches!(export(&parse("![a](missing.png)"), &EMPTY), Err(DocxError::Resource { path, .. }) if path == "missing.png")
    );
}

fn loss(location: &str, message: &str) -> (String, String) {
    (location.to_owned(), message.to_owned())
}

fn loss_report(losses: &[Loss]) -> Vec<(String, String)> {
    losses
        .iter()
        .map(|item| (item.location(), item.kind.to_string()))
        .collect()
}

fn corpus() -> Vec<(String, Document)> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/format/corpus");
    let mut all: Vec<_> = fs::read_dir(path)
        .unwrap()
        .map(|path| path.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "fdoc"))
        .collect();
    all.sort();
    all.into_iter()
        .map(|path| {
            let name = path.file_stem().unwrap().to_str().unwrap().to_owned();
            let doc = parse(&fs::read_to_string(path).unwrap());
            (name, doc)
        })
        // Word has the records in place of the lines that repeat, which have a test of their own.
        .filter(|(_, doc)| doc.repeats().is_empty())
        .collect()
}

// The formatted view substitutes resolved fields and references. Compare the
// visible text of each prose block in order, cutting list children at their own
// block boundaries and keeping table cell text in reading order.
fn projected(document: &Document) -> Vec<(Kind, String)> {
    project_document(document, false)
}

fn project_document(document: &Document, textutil: bool) -> Vec<(Kind, String)> {
    let numbers: HashMap<_, _> = document
        .clause_numbers(&NumberingStyle::default())
        .into_iter()
        .map(|number| (number.clause.node.span().start, number.display.into_owned()))
        .collect();
    let labels: HashMap<_, _> = document.labels().collect();
    let fields = folio_format::Fields::default();
    let mut context = Projection {
        numbers,
        labels,
        evaluation: folio_format::Evaluation::new(&fields),
        notes: Vec::new(),
        textutil,
    };
    let mut result = Vec::new();
    for block in document.blocks() {
        project_block(block, &mut context, &mut result);
    }
    if !textutil {
        for note in std::mem::take(&mut context.notes) {
            project_block(note, &mut context, &mut result);
        }
    }
    result
}

struct Projection<'a> {
    numbers: HashMap<usize, String>,
    labels: HashMap<&'a str, Node<'a>>,
    evaluation: folio_format::Evaluation<'a>,
    notes: Vec<Node<'a>>,
    textutil: bool,
}

fn project_block<'a>(
    node: Node<'a>,
    context: &mut Projection<'a>,
    result: &mut Vec<(Kind, String)>,
) {
    if matches!(node.kind(), Kind::Blank | Kind::Bom) {
        return;
    }
    let mut text = String::new();
    if context.textutil && node.kind() == Kind::Table {
        for cell in node.children().flat_map(folio_format::table::cells) {
            let mut text = String::new();
            project_inline(cell, context, &mut text);
            result.push((Kind::Cell, text));
        }
        return;
    }
    // It shows a number that Word counts as a bullet, and leaves out what stands apart.
    if context.textutil && matches!(node.kind(), Kind::Header | Kind::Footer) {
        return;
    }
    if node.number() == Some(folio_format::Number::Automatic) && !context.textutil {
        text.push_str(&context.numbers[&node.span().start]);
        text.push(' ');
    }
    for child in node
        .children()
        .filter(|child| !super::export::block_kind(child.kind()))
    {
        project_inline(child, context, &mut text);
    }
    result.push((node.kind(), text));
    for child in node
        .children()
        .filter(|child| super::export::block_kind(child.kind()))
    {
        project_block(child, context, result);
    }
}

fn project_inline<'a>(node: Node<'a>, context: &mut Projection<'a>, text: &mut String) {
    match node.kind() {
        Kind::LineBreak => text.push('\u{2028}'),
        Kind::Field => {
            let name = node
                .children()
                .find(|n| n.kind() == Kind::FieldName)
                .unwrap()
                .text();
            let result = context.evaluation.field(name);
            if let Some(value) = result.display() {
                text.push_str(value);
            } else {
                text.push_str(&format!("[{name}]"));
            }
        }
        Kind::Formula => {
            use folio_format::FormulaResult;
            let formula = node.formula().unwrap();
            let rendered = match context.evaluation.inline(formula.body) {
                FormulaResult::Filled(value) => value,
                FormulaResult::Unfilled => FormulaResult::unfilled_label(),
                FormulaResult::Error(_) => FormulaResult::error_label(),
            };
            text.push_str(&rendered);
        }
        Kind::CrossReference if !node.children().any(|n| n.kind() == Kind::LinkText) => {
            let target = node
                .children()
                .find(|n| n.kind() == Kind::Target)
                .unwrap()
                .text();
            if let Some(number) = context
                .labels
                .get(&target[1..])
                .and_then(|n| context.numbers.get(&n.span().start))
            {
                text.push_str(folio_format::reference_text(number));
            }
        }
        Kind::Autolink => text.push_str(
            node.children()
                .find(|n| n.kind() == Kind::Target)
                .unwrap()
                .text(),
        ),
        Kind::Text | Kind::CodeText | Kind::LiteralNumber => text.push_str(node.text()),
        Kind::Alt if context.textutil => {}
        Kind::Alt | Kind::Caption if node.children().next().is_none() => text.push_str(node.text()),
        Kind::Footnote => {
            context.notes.push(node);
            if !context.textutil {
                text.push_str(&context.notes.len().to_string());
            }
        }
        Kind::Markup
        | Kind::Target
        | Kind::Title
        | Kind::Attributes
        | Kind::ClauseEscape
        | Kind::AutomaticNumber
        | Kind::CodeInfo => {}
        _ => {
            for child in node.children() {
                project_inline(child, context, text);
            }
        }
    }
}

/// Every picture of the corpus is there.
struct CorpusResources;

impl Resources for CorpusResources {
    fn asset(&self, _path: &str) -> io::Result<Vec<u8>> {
        Ok(PNG.to_vec())
    }
}

#[test]
fn corpus_round_trip() {
    let mut errors = Vec::new();
    for (name, doc) in corpus() {
        if doc
            .blocks()
            .flat_map(|b| std::iter::once(b).chain(b.descendants()))
            .any(|node| node.kind() == Kind::Figure)
        {
            continue;
        }
        let output = export(&doc, &CorpusResources).unwrap();
        difficult::ooxml::validate(&output.bytes);
        let imported = import(&output.bytes).unwrap();
        // One that holds nothing says so only where there is something before it.
        let texts = |document: &Document| -> Vec<String> {
            let own = projected(document).into_iter();
            own.filter(|(kind, text)| {
                !(matches!(kind, Kind::Header | Kind::Footer) && text.is_empty())
            })
            .map(|(_, text)| text)
            .collect()
        };
        let expected = texts(&doc);
        let actual = texts(&parse(imported.source()));
        if actual != expected {
            errors.push(format!("{name}: expected {expected:?}; got {actual:?}; source {:?}; export losses {:?}; import losses {:?}", imported.source(), output.losses, imported.losses));
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

fn word_output_directory() -> PathBuf {
    let path = std::env::temp_dir().join(format!("folio-docx-textutil-{}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn textutil_converts_every_corpus_export() {
    if !Path::new("/usr/bin/textutil").is_file() {
        return;
    }
    let path = word_output_directory();
    let all = corpus();
    let resources = CorpusResources;
    let mut errors = Vec::new();
    for (name, doc) in all {
        // It shows a box in place of the line that it stands with.
        if doc.blocks().any(|node| node.kind() == Kind::TextBox) {
            continue;
        }
        let file = path.join(format!("{name}.docx"));
        fs::write(&file, export(&doc, &resources).unwrap().bytes).unwrap();
        let output = Command::new("/usr/bin/textutil")
            .args(["-convert", "txt", "-stdout"])
            .arg(&file)
            .output()
            .unwrap();
        if !output.status.success() {
            errors.push(format!(
                "{name}: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
            continue;
        }
        let text = String::from_utf8(output.stdout).unwrap();
        let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
        // Cocoa's plain-text converter omits native note text and figure alt
        // text. The DOCX import tests assert those independently.
        for (kind, expected) in project_document(&doc, true) {
            let expected = expected.replace('\u{feff}', "");
            let expected = expected.split_whitespace().collect::<Vec<_>>().join(" ");
            if !expected.is_empty() && !normalized.contains(&expected) {
                errors.push(format!(
                    "{name}: missing {expected:?} ({kind:?}) in {text:?}"
                ));
            }
        }
    }
    if std::env::var_os("FOLIO_T06_KEEP_DOCX").is_none() {
        fs::remove_dir_all(&path).unwrap();
    } else {
        eprintln!("Word exports: {}", path.display());
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
fn preserves_text_at_style_boundaries_and_breaks() {
    let body = r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>*bold*</w:t></w:r>
        <w:r><w:rPr><w:i/></w:rPr><w:t>_italic_</w:t></w:r><w:r><w:t>!</w:t></w:r>
        <w:hyperlink r:id="url"><w:r><w:rPr><w:u w:val="single"/></w:rPr><w:t>[link]</w:t></w:r></w:hyperlink>
        <w:r><w:br/><w:t>1. Still prose</w:t><w:cr/><w:t>{{field}}</w:t></w:r></w:p>"#;
    let result = import(&word(
        body,
        &rel(
            "url",
            "hyperlink",
            "https://example.test/has space",
            r#"TargetMode="External""#,
        ),
        &[],
    ))
    .unwrap();
    let default = TextStyle::default();
    assert_runs(
        result.source(),
        0,
        &[
            (
                "*bold*",
                TextStyle {
                    bold: true,
                    ..default
                },
            ),
            (
                "_italic_",
                TextStyle {
                    italic: true,
                    ..default
                },
            ),
            ("!", default),
            (
                "[link]",
                TextStyle {
                    link: true,
                    underline: true,
                    ..default
                },
            ),
        ],
    );
    assert_runs(result.source(), 1, &[("1. Still prose", default)]);
    assert_runs(result.source(), 2, &[("{{field}}", default)]);
    assert!(result.source().contains("https://example.test/has%20space"));
    assert!(result.losses.is_empty(), "{:?}", result.losses);
}

#[test]
fn review_markup_inside_tables_and_broken_comments_do_not_block_import() {
    let body = r#"<w:tbl><w:tr><w:trPr><w:del w:id="1"/></w:trPr><w:tc><w:p><w:r><w:t>Deleted row</w:t></w:r></w:p></w:tc></w:tr>
        <w:tr><w:trPr><w:ins w:id="2"/></w:trPr><w:tc><w:p><w:r><w:t>Inserted row</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl><w:p><w:r><w:t>Commented</w:t><w:commentReference w:id="3"/></w:r></w:p>"#;
    let result = import(&word(
        body,
        &rel("comments", "comments", "comments.xml", ""),
        &[("word/comments.xml", b"unreadable")],
    ))
    .unwrap();
    assert_runs(
        result.source(),
        0,
        &[("Inserted row", TextStyle::default())],
    );
    assert_runs(result.source(), 1, &[("Commented", TextStyle::default())]);
    assert_eq!(
        loss_report(&result.losses),
        [
            loss("Document", "Dropped 1 comment."),
            loss("Document", "Unreadable Word comments were discarded."),
        ]
    );
}

/// What each kind of Word revision gives before and after it.
#[test]
fn every_kind_of_word_revision_has_an_earlier_version() {
    let by = r#"w:id="1" w:author="Dana Lee" w:date="2026-12-01T09:00:00Z""#;
    let run = |text: &str| format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#);
    let p = |inside: &str| format!("<w:p>{inside}</w:p>");
    let cell = |change: &str, text: &str| {
        format!("<w:tc><w:tcPr>{change}</w:tcPr>{}</w:tc>", p(&run(text)))
    };
    let end = p(&run("End."));
    for (body, before, after) in [
        // Deleted by one person after another had inserted it: in neither.
        (
            p(&format!(
                "{}<w:ins {by}><w:del {by}><w:r><w:delText>gone</w:delText></w:r></w:del></w:ins><w:ins {by}>{}</w:ins>",
                run("One"),
                run(" two")
            )),
            "One\n",
            "One two\n",
        ),
        // Formatting, with properties that the change did not touch.
        (
            p(&format!(
                r#"<w:r><w:rPr><w:b/><w:rPrChange {by}><w:rPr><w:i/></w:rPr></w:rPrChange></w:rPr><w:t>Word</w:t></w:r>"#
            )),
            "*Word*\n",
            "**Word**\n",
        ),
        (
            p(&format!(
                r#"<w:r><w:rPr><w:b/><w:rPrChange {by}/></w:rPr><w:t>Word</w:t></w:r>"#
            )),
            "Word\n",
            "**Word**\n",
        ),
        // A paragraph that was centred and lost its mark's neighbour.
        (
            format!(
                r#"<w:p><w:pPr><w:jc w:val="center"/><w:rPr><w:ins {by}/></w:rPr><w:pPrChange {by}><w:pPr/></w:pPrChange></w:pPr><w:ins {by}>{}</w:ins></w:p>{end}"#,
                run("New.")
            ),
            "End. {align=left}\n",
            "New.\nEnd. {align=left}\n",
        ),
        (
            format!(
                r#"<w:p><w:pPr><w:pPrChange {by}><w:pPr><w:jc w:val="center"/></w:pPr></w:pPrChange></w:pPr>{}</w:p>"#,
                run("Text.")
            ),
            "Text. {align=center}\n",
            "Text.\n",
        ),
        // Text moved from one place to another.
        (
            format!(
                r#"<w:p><w:pPr><w:rPr><w:moveFrom {by}/></w:rPr></w:pPr><w:moveFromRangeStart {by} w:name="m"/><w:moveFrom {by}>{text}</w:moveFrom><w:moveFromRangeEnd w:id="1"/></w:p>{end}<w:p><w:pPr><w:rPr><w:moveTo {by}/></w:rPr></w:pPr><w:moveToRangeStart {by} w:name="m"/><w:moveTo {by}>{text}</w:moveTo><w:moveToRangeEnd w:id="1"/></w:p>{last}"#,
                text = run("Moved."),
                last = p(&run("Last.")),
            ),
            "Moved.\nEnd.\nLast.\n",
            "End.\nMoved.\nLast.\n",
        ),
        // Columns.
        (
            format!(
                "<w:tbl><w:tr>{}{}{}</w:tr></w:tbl>{end}",
                cell("", "a"),
                cell(&format!("<w:cellDel {by}/>"), "b"),
                cell(&format!("<w:cellIns {by}/>"), "c"),
            ),
            "| a {lines=none padding=0,5.5} | b |\nEnd.\n",
            "| a {lines=none padding=0,5.5} | c |\nEnd.\n",
        ),
        // Rows, one of them with other properties changed too.
        (
            format!(
                "<w:tbl><w:tr><w:trPr><w:del {by}/></w:trPr>{}</w:tr><w:tr><w:trPr><w:ins {by}/><w:trPrChange {by}><w:trPr/></w:trPrChange></w:trPr>{}</w:tr></w:tbl>{end}",
                cell("", "old"),
                cell("", "new"),
            ),
            "| old {lines=none padding=0,5.5} |\nEnd.\n",
            "| new {lines=none padding=0,5.5} |\nEnd.\n",
        ),
    ] {
        let result = import(&word(&body, "", &[])).unwrap();
        let earlier = result.earlier.as_ref().expect(&body);
        assert_eq!(result.source(), after, "{body}");
        assert_eq!(earlier.source(), before, "{body}");
        assert_eq!(earlier.authors, ["Dana Lee"]);
        assert!(
            !result
                .losses
                .iter()
                .any(|loss| matches!(loss.kind, LossKind::AcceptedChanges(_))),
            "{body}"
        );
    }
    // A change that Folio cannot show is still reported.
    let body = p(&format!(
        r#"<w:r><w:rPr><w:kern w:val="2"/><w:rPrChange {by}><w:rPr/></w:rPrChange></w:rPr><w:t>Word</w:t></w:r>"#
    ));
    let result = import(&word(&body, "", &[])).unwrap();
    assert!(result.earlier.is_none());
    assert!(loss_report(&result.losses).contains(&loss("Document", "Accepted 1 tracked change.")));
}

/// Word renumbers the clauses after a new one without marking them.
#[test]
fn a_clause_inserted_in_word_is_the_only_change_to_see() {
    use folio_format::compare::{compare, revert_renumbered, shifted};

    let level = |index: usize, format: &str, text: &str| {
        format!(
            r#"<w:lvl w:ilvl="{index}"><w:start w:val="1"/><w:numFmt w:val="{format}"/><w:lvlText w:val="{text}"/></w:lvl>"#
        )
    };
    let numbering = part(
        "numbering",
        &format!(
            r#"<w:abstractNum w:abstractNumId="0">{}{}{}</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#,
            level(0, "decimal", "%1."),
            level(1, "decimal", "%1.%2"),
            level(2, "lowerLetter", "(%3)"),
        ),
    );
    let by = r#"w:id="1" w:author="Dana Lee" w:date="2026-12-01T09:00:00Z""#;
    let clause = |level: usize, text: &str, new: bool| {
        let run = format!("<w:r><w:t>{text}</w:t></w:r>");
        let (mark, run) = if new {
            (
                format!("<w:rPr><w:ins {by}/></w:rPr>"),
                format!("<w:ins {by}>{run}</w:ins>"),
            )
        } else {
            (String::new(), run)
        };
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="1"/></w:numPr>{mark}</w:pPr>{run}</w:p>"#
        )
    };
    let mut body = String::new();
    for (index, (title, first, second)) in [
        (
            "Definitions",
            "Terms defined here apply throughout.",
            "Headings do not affect meaning.",
        ),
        (
            "Supply",
            "The Seller shall deliver the Goods.",
            "Delivery is at the Seller's risk.",
        ),
        (
            "Price",
            "The Buyer shall pay the Price.",
            "The Price excludes tax.",
        ),
        (
            "Payment",
            "Invoices are due within 30 days.",
            "Late sums bear interest.",
        ),
        (
            "Warranties",
            "The Goods are free from defects.",
            "The Seller has good title.",
        ),
        (
            "Liability",
            "Neither party excludes fraud.",
            "Liability is limited to the Price.",
        ),
        (
            "Confidentiality",
            "Each party keeps the terms secret.",
            "This lasts for two years.",
        ),
        (
            "Termination",
            "Either party may end this agreement.",
            "Notice must be in writing.",
        ),
        (
            "Notices",
            "Notices go to the registered office.",
            "Email is not enough.",
        ),
        (
            "Law",
            "English law governs this agreement.",
            "The English courts decide disputes.",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        body += &clause(0, title, false);
        body += &clause(1, first, false);
        body += &clause(2, second, false);
        if index == 1 {
            body += &clause(0, "Inspection of the Goods on arrival", true);
        }
    }
    let bytes = word(
        &body,
        &rel("numbering", "numbering", "numbering.xml", ""),
        &[("word/numbering.xml", numbering.as_bytes())],
    );
    let result = import(&bytes).unwrap();
    let earlier = result.earlier.as_ref().unwrap();
    let (old, new) = (parse(earlier.source()), parse(result.source()));
    let comparison = compare(&old, &new);
    let hidden = shifted(&old, &new, &comparison);
    let seen: Vec<_> = (0..comparison.changes.len())
        .filter(|index| !hidden.contains(index))
        .collect();
    assert_eq!(seen.len(), 1, "{}\n{}", earlier.source(), result.source());
    let change = &comparison.changes[seen[0]];
    assert_eq!(
        result.source()[change.new.clone()].trim(),
        "#. Inspection of the Goods on arrival"
    );
    // Folio counts the clauses, so none of the others changed.
    assert!(hidden.is_empty(), "{hidden:?}");
    let mut rejected = result.source().to_owned();
    for (range, text) in revert_renumbered(&old, &new, &comparison, &seen)
        .into_iter()
        .rev()
    {
        rejected.replace_range(range, &text);
    }
    assert_eq!(rejected, earlier.source());
}

#[test]
fn round_trips_blocks_inside_lists() {
    let source =
        "- Parent\n  # Heading\n  > Quote\n  [page break]\n  |= One |\n  | Two |\n  - Child\n";
    let result = import(&export(&parse(source), &EMPTY).unwrap().bytes).unwrap();
    let doc = parse(result.source());
    let list = doc
        .blocks()
        .find(|node| node.kind() == Kind::Bullet)
        .unwrap();
    let children: Vec<_> = list
        .children()
        .filter(|node| super::export::block_kind(node.kind()))
        .map(|node| node.kind())
        .collect();
    assert_eq!(
        children,
        [
            Kind::Heading(1),
            Kind::Quote,
            Kind::PageBreak,
            Kind::Table,
            Kind::Bullet
        ]
    );
    assert!(result.losses.is_empty(), "{:?}", result.losses);
}

#[test]
fn retains_page_breaks_inside_hyperlinks() {
    let body = r#"<w:p><w:hyperlink r:id="url"><w:r><w:t>Before</w:t><w:br w:type="page"/><w:t>After</w:t></w:r></w:hyperlink></w:p>"#;
    let bytes = word(
        body,
        &rel(
            "url",
            "hyperlink",
            "https://example.test/",
            r#"TargetMode="External""#,
        ),
        &[],
    );
    let result = import(&bytes).unwrap();
    let doc = parse(result.source());
    let blocks = projected(&doc);
    assert_eq!(
        blocks,
        [
            (Kind::Paragraph, "Before".into()),
            (Kind::PageBreak, String::new()),
            (Kind::Paragraph, "After".into())
        ]
    );
    assert_eq!(
        loss_report(&result.losses),
        [loss(
            "Paragraph 1",
            "A hyperlink without a single text span was flattened."
        )]
    );
}

#[test]
fn agreement_lines_and_blanks_round_trip_as_distinct_word_paragraphs() {
    let resources = TestResources::new(
        &[],
        r#"{"agreement_date": "1 May", "company_name": "Grove", "buyer_name": "Juniper"}"#,
    );
    let source = concat!(
        "**Agreement date:** {{agreement_date}}\n",
        "**Company:** {{company_name}}\n",
        "**Buyer:** {{buyer_name}}\n",
        "\n\n",
        "Signed.\n",
    );
    let docx = export(&parse(source), &resources).unwrap();
    assert!(docx.losses.is_empty(), "{:?}", docx.losses);
    let mut archive = package::Archive::new(&docx.bytes).unwrap();
    let xml = package::Xml::required(&mut archive, "word/document.xml").unwrap();
    let xml = xml.parse().unwrap();
    let body = xml
        .descendants()
        .find(|node| node.has_tag_name((WORD, "body")))
        .unwrap();
    let paragraphs: Vec<_> = body
        .children()
        .filter(|node| node.has_tag_name((WORD, "p")))
        .map(|node| {
            assert!(
                !node
                    .descendants()
                    .any(|child| child.has_tag_name((WORD, "br")))
            );
            node.descendants()
                .filter(|child| child.has_tag_name((WORD, "t")))
                .filter_map(|child| child.text())
                .collect::<String>()
        })
        .collect();
    assert_eq!(
        paragraphs,
        [
            "Agreement date: 1 May",
            "Company: Grove",
            "Buyer: Juniper",
            "",
            "",
            "Signed."
        ]
    );

    let result = import(&docx.bytes).unwrap();
    assert!(result.losses.is_empty(), "{:?}", result.losses);
    assert_eq!(
        result.source(),
        "**Agreement date:** 1 May\n**Company:** Grove\n**Buyer:** Juniper\n\n\nSigned.\n"
    );
}

#[test]
fn manual_word_breaks_and_empty_paragraphs_produce_physical_lines() {
    let bytes = word(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Heading</w:t><w:br/><w:t>Prose</w:t><w:br/><w:br/><w:t>Last</w:t><w:br/></w:r></w:p><w:p/><w:p><w:r><w:t>| A |</w:t></w:r></w:p><w:p><w:r><w:t>| --- |</w:t></w:r></w:p>"#,
        "",
        &[],
    );
    let result = import(&bytes).unwrap();
    assert!(result.losses.is_empty(), "{:?}", result.losses);
    assert_eq!(
        result.source(),
        "# Heading\nProse\n\nLast\n\n\n\\| A \\|\n\\| --- \\|\n"
    );
    let parsed = parse(result.source());
    assert_eq!(parsed.blocks().last().unwrap().kind(), Kind::Paragraph);
}

#[test]
fn fenced_code_uses_word_paragraphs_and_keeps_fence_boundaries() {
    let source = "```\nfirst\n\n  second\n```\n```\nthird\n```\n";
    let docx = export(&parse(source), &EMPTY).unwrap();
    let mut archive = package::Archive::new(&docx.bytes).unwrap();
    let xml = package::Xml::required(&mut archive, "word/document.xml").unwrap();
    let xml = xml.parse().unwrap();
    assert_eq!(
        xml.descendants()
            .filter(|node| node.has_tag_name((WORD, "p")))
            .count(),
        4
    );
    assert!(
        !xml.descendants()
            .any(|node| node.has_tag_name((WORD, "br")))
    );
    let result = import(&docx.bytes).unwrap();
    assert_eq!(result.source(), source);
    assert!(result.losses.is_empty(), "{:?}", result.losses);
}

#[test]
fn the_paragraphs_of_a_footnote_are_paragraphs_in_word() {
    let source = "Text[footnote: First. \\ \\ **Third** [due](#later).].\n\n| Cell[footnote: a \\| b \\ c] |\n\n# Later {#later}\n";
    let docx = export(&parse(source), &EMPTY).unwrap();
    let mut archive = package::Archive::new(&docx.bytes).unwrap();
    let notes = package::Xml::required(&mut archive, "word/footnotes.xml").unwrap();
    let xml = notes.parse().unwrap();
    let note = xml
        .descendants()
        .find(|node| {
            node.has_tag_name((WORD, "footnote")) && node.attribute((WORD, "id")) == Some("1")
        })
        .unwrap();
    assert_eq!(
        note.children()
            .filter(|node| node.has_tag_name((WORD, "p")))
            .count(),
        3
    );
    let imported = import(&docx.bytes).unwrap();
    assert!(imported.losses.is_empty(), "{:?}", imported.losses);
    assert_eq!(imported.source(), source);
}

struct FormulaFields(folio_format::Fields);
impl folio_format::Resources for FormulaFields {
    fn asset(&self, _: &str) -> std::io::Result<Vec<u8>> {
        Err(std::io::ErrorKind::NotFound.into())
    }
    fn fields(&self) -> Option<&folio_format::Fields> {
        Some(&self.0)
    }
}

#[test]
fn word_renders_formulas_and_marks_errors() {
    let fields = FormulaFields(
        folio_format::Fields::from_json(
            br#"{
        "price":{"type":"money","currency":"GBP","value":"1.00"},
        "payment":{"type":"money","currency":"GBP","formula":"price * 2.5"},
        "rate":{"type":"number"}
    }"#,
        )
        .unwrap(),
    );
    let document = folio_format::parse(
        "**{{payment}}** {{= payment / price | words}}
{{= payment * rate}} {{= 1 / 0}}",
    );
    let result = crate::export(&document, &fields).unwrap();
    let mut archive = package::Archive::new(&result.bytes).unwrap();
    let xml = package::Xml::required(&mut archive, "word/document.xml").unwrap();
    let xml = xml.parse().unwrap();
    let runs = xml
        .descendants()
        .filter(|node| node.has_tag_name((WORD, "t")))
        .filter_map(|node| node.text())
        .collect::<Vec<_>>();
    assert_eq!(
        runs,
        [
            "£2.50",
            " ",
            "two point five",
            "Unfilled formula",
            " ",
            "Formula error"
        ]
    );
    assert!(
        result
            .losses
            .iter()
            .any(|loss| loss.kind.to_string() == "Division by zero")
    );
}

#[test]
fn exports_equivalent_pagination_and_hyphenation_properties() {
    static SPANISH: TestResources = TestResources::new(&[], r#"{"language":"es-ES"}"#);
    let source = "# A heading\n\nJustified prose {align=justify}\n#. {#clause}\n   Supporting text.\n\n|= Header |\n| Body |\n|= Late header cell |\n";
    let output = export(&parse(source), &SPANISH).unwrap();
    let mut archive = package::Archive::new(&output.bytes).unwrap();
    let xml = package::Xml::required(&mut archive, "word/document.xml").unwrap();
    let xml = xml.parse().unwrap();
    let body = xml.root_element().first_element_child().unwrap();
    let paragraphs: Vec<_> = body
        .children()
        .filter(|node| node.has_tag_name((WORD, "p")))
        .collect();
    let prop = |paragraph: usize, name: &str| {
        paragraphs[paragraph]
            .descendants()
            .find(|node| node.has_tag_name((WORD, name)))
    };
    assert_eq!(
        prop(0, "pStyle").unwrap().attribute((WORD, "val")),
        Some("Heading1")
    );
    assert!(prop(1, "keepNext").is_some());
    assert_eq!(
        prop(2, "jc").unwrap().attribute((WORD, "val")),
        Some("both")
    );
    assert_eq!(
        prop(2, "suppressAutoHyphens")
            .unwrap()
            .attribute((WORD, "val")),
        Some("0")
    );
    assert!(prop(3, "keepNext").is_some());
    assert!(prop(4, "keepNext").is_none());
    assert!(prop(5, "keepNext").is_none());
    let rows: Vec<_> = body
        .descendants()
        .filter(|node| node.has_tag_name((WORD, "trPr")))
        .collect();
    assert_eq!(rows.len(), 3);
    for (index, row) in rows.iter().enumerate() {
        assert!(
            row.children()
                .any(|node| node.has_tag_name((WORD, "cantSplit")))
        );
        assert_eq!(
            row.children()
                .any(|node| node.has_tag_name((WORD, "tblHeader"))),
            index == 0
        );
    }
    let styles = package::Xml::required(&mut archive, "word/styles.xml").unwrap();
    let styles = styles.parse().unwrap();
    let defaults = styles.root_element().first_element_child().unwrap();
    assert!(
        defaults
            .descendants()
            .any(|node| node.has_tag_name((WORD, "widowControl")))
    );
    assert!(
        defaults
            .descendants()
            .any(|node| node.has_tag_name((WORD, "suppressAutoHyphens")))
    );
    assert_eq!(
        defaults
            .descendants()
            .find(|node| node.has_tag_name((WORD, "lang")))
            .unwrap()
            .attribute((WORD, "val")),
        Some("es-ES")
    );
    let heading = styles
        .root_element()
        .children()
        .find(|node| node.attribute((WORD, "styleId")) == Some("Heading1"))
        .unwrap();
    assert!(
        heading
            .descendants()
            .any(|node| node.has_tag_name((WORD, "keepNext")))
    );
    let settings = package::Xml::required(&mut archive, "word/settings.xml").unwrap();
    let settings = settings.parse().unwrap();
    assert!(
        settings
            .root_element()
            .children()
            .any(|node| node.has_tag_name((WORD, "autoHyphenation")))
    );
    // Word opens the file as current, not in Compatibility Mode.
    assert!(settings.descendants().any(|node| {
        node.has_tag_name((WORD, "compatSetting"))
            && node.attribute((WORD, "name")) == Some("compatibilityMode")
            && node.attribute((WORD, "val")) == Some("15")
    }));
    let imported = import(&output.bytes).unwrap();
    assert!(
        imported
            .source()
            .contains("Justified prose {align=justify}")
    );
}

#[test]
fn exports_native_table_with_bold_header_aligned_cells_and_inline_runs() {
    let document = parse(
        "|= Item {from=\"All plans\"} |= Centered {align=center} |= Right {align=right} |\n| **Plan** | *Italic* | `9\\|2` |\n",
    );
    let output = export(&document, &EMPTY).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(output.bytes)).unwrap();
    let mut xml = String::new();
    std::io::Read::read_to_string(&mut archive.by_name("word/document.xml").unwrap(), &mut xml)
        .unwrap();
    let xml = roxmltree::Document::parse(&xml).unwrap();
    let table = xml
        .descendants()
        .find(|node| node.has_tag_name((WORD, "tbl")))
        .unwrap();
    let rows: Vec<_> = table
        .children()
        .filter(|node| node.has_tag_name((WORD, "tr")))
        .collect();
    assert_eq!(rows.len(), 2);
    let text = |row: &roxmltree::Node<'_, '_>| -> String {
        let texts = row
            .descendants()
            .filter(|node| node.has_tag_name((WORD, "t")));
        texts.filter_map(|node| node.text()).collect()
    };
    assert_eq!(text(&rows[0]), "ItemCenteredRight");
    assert!(
        rows[0]
            .descendants()
            .any(|node| node.has_tag_name((WORD, "tblHeader")))
    );
    for row in &rows {
        let cells: Vec<_> = row
            .children()
            .filter(|node| node.has_tag_name((WORD, "tc")))
            .collect();
        let alignments: Vec<_> = cells
            .iter()
            .map(|cell| {
                cell.descendants()
                    .find(|node| node.has_tag_name((WORD, "jc")))
                    .unwrap()
                    .attribute((WORD, "val"))
                    .unwrap()
            })
            .collect();
        assert_eq!(alignments, ["left", "center", "right"]);
        if *row == rows[0] {
            assert!(cells.iter().all(|cell| {
                cell.descendants()
                    .any(|node| node.has_tag_name((WORD, "b")))
            }));
        }
    }
    assert!(
        rows[1]
            .descendants()
            .any(|node| node.has_tag_name((WORD, "i")))
    );
    assert_eq!(text(&rows[1]), "PlanItalic9|2");
}

#[test]
fn word_exports_filled_and_unfilled_formulas_as_native_table_runs() {
    let source =
        "|= Result {align=right} |= Pending |\n| **{{= 0.25 | percent}}** | {{= rate}} |\n";
    let fields =
        FormulaFields(folio_format::Fields::from_json(br#"{"rate":{"type":"number"}}"#).unwrap());
    let result = export(&parse(source), &fields).unwrap();
    assert!(result.losses.is_empty());
    let mut archive = package::Archive::new(&result.bytes).unwrap();
    let xml = package::Xml::required(&mut archive, "word/document.xml").unwrap();
    let xml = xml.parse().unwrap();
    let table = xml
        .descendants()
        .find(|node| node.has_tag_name((WORD, "tbl")))
        .unwrap();
    let body = table
        .children()
        .filter(|node| node.has_tag_name((WORD, "tr")))
        .nth(1)
        .unwrap();
    let cells: Vec<_> = body
        .children()
        .filter(|node| node.has_tag_name((WORD, "tc")))
        .collect();
    assert_eq!(cells.len(), 2);
    for (cell, text) in cells.iter().zip(["25%", "Unfilled formula"]) {
        assert_eq!(
            cell.descendants()
                .find(|node| node.has_tag_name((WORD, "t")))
                .and_then(|node| node.text()),
            Some(text)
        );
    }
    assert!(
        cells[0]
            .descendants()
            .any(|node| node.has_tag_name((WORD, "b")))
    );
    let highlight = cells[1]
        .descendants()
        .find(|node| node.has_tag_name((WORD, "highlight")))
        .unwrap();
    assert_eq!(highlight.attribute((WORD, "val")), Some("yellow"));
}

#[test]
fn shared_open_comments_and_replies_round_trip_at_their_word_ranges() {
    use folio_package::{Comment, CommentAnchor, CommentThread};

    let source =
        "# Agreement\r\nThe **sale price** is £50.\r\n|= Item |= Price |\r\n| Asset | £50 |\r\n";
    let make = |quote: &str, message: &str| {
        let start = source.rfind(quote).unwrap();
        CommentThread::new(
            CommentAnchor::at(source, start..start + quote.len()).unwrap(),
            Comment::at(
                "Alex & Pat".into(),
                "2026-12-02T09:30:00Z".into(),
                message.into(),
            )
            .unwrap(),
        )
        .unwrap()
    };
    let mut shared = make("price** is", "Verify <price>.");
    shared.shared = true;
    shared.comments.push(
        Comment::at(
            "Jamie".into(),
            "2026-12-02T10:00:00Z".into(),
            "First line\nSecond\tline\n".into(),
        )
        .unwrap(),
    );
    let internal = make("Agreement", "PRIVATE_COMMENT_MARKER");
    let mut resolved = make("Asset", "RESOLVED_COMMENT_MARKER");
    resolved.shared = true;
    resolved.resolved = true;
    let mut in_cell = make("£50", "Rounding?");
    in_cell.shared = true;
    let mut detached = make("Asset", "DETACHED_COMMENT_MARKER");
    detached.shared = true;
    detached.anchor.quote = "Gone!".into();
    let annotated = crate::export_with_comments(
        &[(None, &parse(source))],
        &EMPTY,
        &[vec![shared, internal, resolved, in_cell, detached]],
    )
    .unwrap();
    let clean = export(&parse(source), &EMPTY).unwrap();
    let mut archive = package::Archive::new(&annotated.bytes).unwrap();
    let xml = package::Xml::required(&mut archive, "word/document.xml").unwrap();
    let xml = xml.parse().unwrap();
    for marker in ["commentRangeStart", "commentRangeEnd", "commentReference"] {
        assert_eq!(
            xml.descendants()
                .filter(|node| node.has_tag_name((WORD, marker)))
                .count(),
            2
        );
    }
    let xml = package::Xml::required(&mut archive, "word/comments.xml").unwrap();
    let xml = xml.parse().unwrap();
    assert_eq!(
        xml.root_element()
            .children()
            .filter(roxmltree::Node::is_element)
            .count(),
        3
    );
    for marker in [
        "PRIVATE_COMMENT_MARKER",
        "RESOLVED_COMMENT_MARKER",
        "DETACHED_COMMENT_MARKER",
    ] {
        assert!(
            !xml.descendants()
                .filter_map(|node| node.text())
                .any(|text| text.contains(marker))
        );
    }

    let imported = import(&annotated.bytes).unwrap();
    assert_eq!(imported.source(), import(&clean.bytes).unwrap().source());
    assert_eq!(imported.comments().len(), 2);
    let mut comments = imported.comments().iter();
    let first = comments.next().unwrap();
    assert!(first.shared && !first.resolved);
    assert_eq!(
        &imported.source()[first.anchor.resolve(imported.source()).unwrap()],
        "price** is"
    );
    assert_eq!(first.comments[0].author, "Alex & Pat");
    assert_eq!(first.comments[0].created, "2026-12-02T09:30:00Z");
    assert_eq!(first.comments[0].text, "Verify <price>.");
    assert_eq!(first.comments[1].author, "Jamie");
    assert_eq!(first.comments[1].text, "First line\nSecond\tline\n");
    let table = comments.next().unwrap();
    assert_eq!(table.anchor.start, imported.source().rfind("£50").unwrap());
    assert_eq!(table.anchor.quote, "£50");
}

#[test]
fn imports_reference_only_comments_as_points() {
    let source = r#"<w:p><w:r><w:t>Pay</w:t><w:commentReference w:id="7"/></w:r><w:r><w:t> later.</w:t></w:r></w:p>"#;
    let comments = part(
        "comments",
        r#"<w:comment w:id="7" w:author="Jo"><w:p><w:r><w:t>When?</w:t></w:r></w:p></w:comment>"#,
    );
    let result = import(&word(
        source,
        &rel("comment", "comments", "comments.xml", ""),
        &[("word/comments.xml", comments.as_bytes())],
    ))
    .unwrap();
    assert_eq!(result.source(), "Pay later.\n");
    let thread = &result.comments()[0];
    assert_eq!(thread.anchor.resolve(result.source()), Some(3..3));
    assert_eq!(thread.comments[0].text, "When?");
}

#[test]
fn comments_on_footnote_text_do_not_steal_body_markers() {
    use folio_package::{Comment, CommentAnchor, CommentThread};

    let source = "Read the note.[footnote: First. \\ **Note text**.]\nReview tomorrow.\n";
    let make = |quote: &str| {
        let start = source.find(quote).unwrap();
        let mut thread = CommentThread::new(
            CommentAnchor::at(source, start..start + quote.len()).unwrap(),
            Comment::new("Alex".into(), quote.into()).unwrap(),
        )
        .unwrap();
        thread.shared = true;
        thread
    };
    let doc = parse(source);
    let word = crate::export_with_comments(
        &[(None, &doc)],
        &EMPTY,
        &[vec![make("tomorrow"), make("Note text")]],
    )
    .unwrap();
    let returned = import(&word.bytes).unwrap();
    assert_eq!(returned.comments().len(), 2);
    for thread in returned.comments() {
        assert_eq!(thread.anchor.quote, thread.comments[0].text);
        assert!(thread.anchor.resolve(returned.source()).is_some());
    }
}
