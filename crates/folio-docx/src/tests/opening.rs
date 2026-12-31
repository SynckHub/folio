//! What people write in Word, and how it reads in Folio.

use super::*;

const LISTS: &str = r#"
<w:abstractNum w:abstractNumId="1">
  <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:pStyle w:val="Clause1"/><w:lvlText w:val="%1."/><w:pPr><w:ind w:left="720" w:hanging="720"/></w:pPr></w:lvl>
  <w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1.%2"/><w:pPr><w:ind w:left="720" w:hanging="720"/></w:pPr></w:lvl>
  <w:lvl w:ilvl="2"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="(%3)"/><w:pPr><w:ind w:left="1440" w:hanging="720"/></w:pPr></w:lvl>
</w:abstractNum>
<w:abstractNum w:abstractNumId="2"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="·"/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum>
<w:abstractNum w:abstractNumId="5">
  <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1"/></w:lvl>
  <w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1.%2"/></w:lvl>
  <w:lvl w:ilvl="2"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1.%2.%3"/></w:lvl>
</w:abstractNum>
<w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num>
<w:num w:numId="5"><w:abstractNumId w:val="5"/></w:num>
<w:num w:numId="2"><w:abstractNumId w:val="2"/></w:num>
<w:num w:numId="3"><w:abstractNumId w:val="1"/></w:num>
<w:num w:numId="4"><w:abstractNumId w:val="1"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="1"/></w:lvlOverride></w:num>"#;

const STYLES: &str = r#"
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/><w:color w:val="2F5496"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:pPr><w:outlineLvl w:val="1"/></w:pPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading3"><w:name w:val="heading 3"/><w:pPr><w:outlineLvl w:val="2"/></w:pPr></w:style>
<w:style w:type="paragraph" w:styleId="Spaced"><w:name w:val="Spaced"/><w:pPr><w:spacing w:after="160"/></w:pPr></w:style>
<w:style w:type="paragraph" w:styleId="Loud"><w:name w:val="Loud"/><w:rPr><w:b/><w:bCs/><w:caps/></w:rPr></w:style>
<w:style w:type="character" w:styleId="Strong"><w:name w:val="Strong"/><w:rPr><w:b/><w:bCs/></w:rPr></w:style>"#;

/// Opens a document that has the lists and styles above.
fn open(body: &str, extra: &[(&str, &[u8])]) -> crate::Import {
    let mut relationships = [
        rel("numbering", "numbering", "numbering.xml", ""),
        rel("styles", "styles", "styles.xml", ""),
    ]
    .concat();
    for (path, _) in extra {
        let name = path.trim_start_matches("word/");
        let id = name.trim_end_matches(".xml");
        let kind = id.trim_end_matches(|digit: char| digit.is_ascii_digit());
        relationships.push_str(&rel(id, kind, name, ""));
    }
    let numbering = part("numbering", LISTS);
    let styles = part("styles", STYLES);
    let mut parts: Vec<(&str, &[u8])> = vec![
        ("word/numbering.xml", numbering.as_bytes()),
        ("word/styles.xml", styles.as_bytes()),
    ];
    parts.extend(extra);
    import(&word(body, &relationships, &parts)).unwrap()
}

fn paragraph(properties: &str, content: &str) -> String {
    format!("<w:p><w:pPr>{properties}</w:pPr>{content}</w:p>")
}

fn item(list: usize, level: usize, content: &str) -> String {
    paragraph(
        &format!(r#"<w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{list}"/></w:numPr>"#),
        content,
    )
}

fn styled(style: &str, content: &str) -> String {
    paragraph(&format!(r#"<w:pStyle w:val="{style}"/>"#), content)
}

fn kinds(import: &crate::Import) -> Vec<LossKind> {
    import.losses.iter().map(|loss| loss.kind.clone()).collect()
}

#[test]
fn numbered_clauses_count_themselves_and_references_follow() {
    let reference = |target: &str, text: &str| {
        format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> REF {target} \r \h </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{}<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
            run(text)
        )
    };
    let body = [
        item(1, 0, &run("Definitions")),
        item(1, 1, &run("In this Agreement:")),
        paragraph(
            r#"<w:ind w:left="720"/>"#,
            &run("Goods means the things sold."),
        ),
        item(
            1,
            1,
            &format!(
                r#"<w:bookmarkStart w:id="1" w:name="_Ref1"/>{}<w:bookmarkEnd w:id="1"/>"#,
                run("Headings do not matter.")
            ),
        ),
        item(1, 0, &run("Sale")),
        item(
            1,
            1,
            &format!(
                "{}{}{}",
                run("Clause "),
                reference("_Ref1", "1.2"),
                run(" applies.")
            ),
        ),
    ]
    .concat();
    let imported = open(&body, &[]);
    assert_eq!(
        imported.source(),
        "#. Definitions\n   #. In this Agreement:\n      Goods means the things sold.\n   #. Headings do not matter. {#ref1}\n#. Sale\n   #. Clause [](#ref1) applies.\n"
    );
    assert_eq!(kinds(&imported), []);
}

#[test]
fn headings_count_themselves_on_every_level() {
    let heading = |level: usize, text: &str| {
        let numbered = format!(
            r#"<w:pStyle w:val="Heading{}"/><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="5"/></w:numPr>"#,
            level + 1
        );
        paragraph(&numbered, &run(text))
    };
    let imported = open(
        &[
            heading(0, "Scope"),
            heading(1, "Method"),
            paragraph("", &run("We asked.")),
            heading(2, "People"),
            heading(2, "Dates"),
            heading(1, "Limits"),
            heading(0, "Results"),
            heading(1, "Sales"),
        ]
        .concat(),
        &[],
    );
    let lines: Vec<_> = imported
        .source()
        .lines()
        .filter(|l| !l.is_empty())
        .collect();
    assert_eq!(
        lines,
        [
            "# #. Scope",
            "## #. Method",
            "We asked.",
            "### #. People",
            "### #. Dates",
            "## #. Limits",
            "# #. Results",
            "## #. Sales"
        ]
    );
    let document = parse(imported.source());
    let numbers = document.clause_numbers(&NumberingStyle::default());
    let shown: Vec<_> = numbers.iter().map(|n| n.display.as_ref()).collect();
    assert_eq!(shown, ["1.", "1.1", "1.1.1", "1.1.2", "1.2", "2.", "2.1"]);
}

#[test]
fn lists_that_share_a_definition_count_on_unless_word_restarts_them() {
    let imported = open(
        &[
            item(1, 0, &run("One")),
            paragraph("", &run("Between.")),
            item(3, 0, &run("Two")),
            item(4, 0, &run("One again")),
        ]
        .concat(),
        &[],
    );
    let document = parse(imported.source());
    let numbers: Vec<_> = document
        .clause_numbers(&NumberingStyle::default())
        .into_iter()
        .map(|number| number.display.into_owned())
        .collect();
    assert_eq!(numbers, ["1.", "2.", "1."], "{}", imported.source());
}

#[test]
fn space_between_paragraphs_stays() {
    let imported = open(
        &[
            styled("Spaced", &run("First.")),
            styled("Spaced", &run("Second.")),
            paragraph("", &run("Close")),
            paragraph("", &run("together")),
        ]
        .concat(),
        &[],
    );
    assert_eq!(
        imported.source(),
        "First.\nSecond.\nClose {below=0}\ntogether\n"
    );
}

/// Word shows the larger of the space below a line and that above the next one.
#[test]
fn two_spaces_that_meet_are_not_added() {
    let spaced = |above: u32, below: u32, text: &str| {
        let own = format!(r#"<w:spacing w:before="{above}" w:after="{below}"/>"#);
        paragraph(&own, &run(text))
    };
    let body = [
        spaced(320, 120, "One"),
        spaced(320, 120, "Two"),
        spaced(320, 120, "Three"),
        spaced(500, 120, "Four"),
        paragraph("", &run("Five")),
    ];
    let imported = open(&body.concat(), &[]);
    assert_eq!(imported.fields.value("paragraph_spacing"), Some("16"));
    assert_eq!(
        imported.source(),
        "One {above=16}\nTwo\nThree\nFour {above=25 below=6}\nFive\n"
    );
}

#[test]
fn the_look_of_a_style_that_means_something_is_kept() {
    let strong = r#"<w:r><w:rPr><w:rStyle w:val="Strong"/></w:rPr><w:t>must</w:t></w:r>"#;
    let bold = r#"<w:r><w:rPr><w:b/></w:rPr><w:t>Term</w:t></w:r>"#;
    let imported = open(
        &[
            styled("Loud", &run("Experience")),
            paragraph("", &format!("{}{strong}{}", run("You "), run(" pay."))),
            styled("Heading1", bold),
        ]
        .concat(),
        &[],
    );
    assert_eq!(
        imported.source(),
        "**EXPERIENCE**\nYou **must** pay.\n# Term\n"
    );
    assert_eq!(kinds(&imported), []);
}

#[test]
fn hidden_text_symbols_and_check_boxes() {
    let imported = open(
        &paragraph(
            "",
            &format!(
                r#"<w:r><w:sym w:font="Wingdings" w:char="F0A8"/></w:r>{}<w:r><w:rPr><w:vanish/></w:rPr><w:t>secret</w:t></w:r><w:r><w:sym w:font="Wingdings" w:char="F0E0"/></w:r>"#,
                run(" I agree ")
            ),
        ),
        &[],
    );
    assert!(
        !imported.source().contains("secret"),
        "{}",
        imported.source()
    );
    assert!(
        imported.source().contains(" I agree →"),
        "{}",
        imported.source()
    );
    assert_eq!(kinds(&imported), [LossKind::HiddenTextOmitted]);
}

#[test]
fn cells_merged_across_stay_merged() {
    let cell = |span: usize, text: &str| {
        format!(
            r#"<w:tc><w:tcPr><w:gridSpan w:val="{span}"/></w:tcPr><w:p>{}</w:p></w:tc>"#,
            run(text)
        )
    };
    let imported = open(
        &format!(
            r#"<w:tbl><w:tr><w:trPr><w:tblHeader/></w:trPr>{}{}</w:tr><w:tr>{}{}{}</w:tr></w:tbl>"#,
            cell(1, "Region"),
            cell(2, "Sales"),
            cell(1, "North"),
            cell(1, "1"),
            cell(1, "2"),
        ),
        &[],
    );
    assert_eq!(
        imported.source(),
        "|= Region {lines=none padding=0,5.5 font=\"Times New Roman\" size=10} |= Sales |< | {bold=no}\n| North | 1 | 2 |\n"
    );
    assert_eq!(kinds(&imported), []);
}

#[test]
fn endnotes_and_footnotes_are_footnotes() {
    let notes = |root: &str, note: &str, text: &str| {
        part(
            root,
            &format!(r#"<w:{note} w:id="1"><w:p>{}</w:p></w:{note}>"#, run(text)),
        )
    };
    let footnotes = notes("footnotes", "footnote", "At the foot.");
    let endnotes = notes("endnotes", "endnote", "At the end.");
    let imported = open(
        &paragraph(
            "",
            &format!(
                r#"{}<w:r><w:footnoteReference w:id="1"/></w:r>{}<w:r><w:endnoteReference w:id="1"/></w:r>"#,
                run("One"),
                run(" two")
            ),
        ),
        &[
            ("word/footnotes.xml", footnotes.as_bytes()),
            ("word/endnotes.xml", endnotes.as_bytes()),
        ],
    );
    assert_eq!(
        imported.source(),
        "One[footnote: At the foot.] two[footnote: At the end.]\n"
    );
}

#[test]
fn a_document_has_the_columns_of_most_of_it_and_its_endnotes_at_its_end() {
    let endnotes = part(
        "endnotes",
        &format!(
            r#"<w:endnote w:id="1"><w:p>{}</w:p></w:endnote>"#,
            run("At the end.")
        ),
    );
    // A title across the page, and then the text in two columns.
    let imported = open(
        &format!(
            r#"<w:p><w:pPr><w:sectPr/></w:pPr>{}</w:p><w:p>{}<w:r><w:endnoteReference w:id="1"/></w:r></w:p><w:sectPr><w:type w:val="continuous"/><w:cols w:num="2"/></w:sectPr>"#,
            run("Title"),
            run("A text that is longer")
        ),
        &[("word/endnotes.xml", endnotes.as_bytes())],
    );
    assert_eq!(
        imported.source(),
        "Title\nA text that is longer[footnote: At the end.]\n"
    );
    let pages = imported.documents[0].pages;
    assert_eq!(pages.columns, folio_format::Columns::Two);
    assert_eq!(pages.notes, folio_format::NotePlace::End);
    assert_eq!(kinds(&imported), [LossKind::PageSetupVaries]);
}

#[test]
fn a_letterhead_stands_on_the_first_page_alone() {
    let first = part("hdr", &format!("<w:p>{}</w:p>", run("Example & Co")));
    let rest = part("hdr", &format!("<w:p>{}</w:p>", run("Continued")));
    let imported = open(
        &format!(
            r#"{}<w:sectPr><w:headerReference w:type="first" r:id="header1"/><w:headerReference w:type="default" r:id="header2"/><w:titlePg/></w:sectPr>"#,
            paragraph("", &run("Dear Ana,"))
        ),
        &[
            ("word/header1.xml", first.as_bytes()),
            ("word/header2.xml", rest.as_bytes()),
        ],
    );
    assert_eq!(
        imported.source(),
        "[header]\n  Continued\n[header] {pages=first}\n  Example & Co\nDear Ana,\n"
    );
    assert_eq!(kinds(&imported), []);
}

#[test]
fn the_lines_of_a_header_stay_lines() {
    let header = part(
        "hdr",
        &format!(
            "<w:p>{}</w:p><w:p>{}</w:p>",
            run("Example & Co"),
            run("Draft 2")
        ),
    );
    let imported = open(
        &format!(
            r#"{}<w:sectPr><w:headerReference w:type="default" r:id="header1"/></w:sectPr>"#,
            paragraph("", &run("Text"))
        ),
        &[("word/header1.xml", header.as_bytes())],
    );
    assert_eq!(
        imported.source(),
        "[header]\n  Example & Co\n  Draft 2\nText\n"
    );
}

#[test]
fn a_typed_bullet_is_a_bullet() {
    let imported = open(
        r#"<w:p><w:r><w:t>·</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t>By hand</w:t></w:r></w:p>"#,
        &[],
    );
    assert_eq!(imported.source(), "- By hand\n");
}

#[test]
fn automatic_numbers_come_back_from_word_automatic() {
    let source = "#. Sale {#sale}\n   #. The Seller sells.\n#. Price\n   #. Clause [](#sale) applies.\n\n7. Typed\n";
    let exported = export(&parse(source), &TestResources::new(&[], "{}")).unwrap();
    assert_eq!(import(&exported.bytes).unwrap().source(), source);
}

#[test]
fn the_languages_of_word_are_kept_where_the_words_are_in_them() {
    let run = |language: &str, text: &str| {
        format!(
            r#"<w:r><w:rPr><w:lang w:val="{language}"/></w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#
        )
    };
    let english = "The Seller shall deliver the goods to the Buyer within thirty days.";
    let spanish = "El Vendedor entregará los bienes al Comprador en treinta días.";
    let lines = |lines: &[String]| {
        let body: String = lines.iter().map(|line| paragraph("", line)).collect();
        let import = open(&body, &[]);
        let language = import.fields.language().map(str::to_owned);
        (import.source().trim().replace("\n\n", "\n"), language)
    };
    let (source, language) = lines(&[
        run("en-US", english),
        run("en-US", english),
        run("es-MX", spanish),
        // Marked by mistake, as another region, and too short to say anything.
        run("es-MX", english),
        run("en-GB", english),
        run("en-US", "In a case of ") + &run("fr-FR", "force majeure") + &run("fr-FR", " a"),
    ]);
    assert_eq!(language.as_deref(), Some("en-US"));
    assert_eq!(
        source,
        format!(
            "{english}\n{english}\n{spanish} {{language=es-MX}}\n{english}\n{english}\n\
             In a case of [force majeure a]{{language=fr-FR}}"
        )
    );
    // Many programs mark everything as English.
    let (source, language) = lines(&[(); 3].map(|()| run("en-US", spanish)));
    assert_eq!(source, [spanish; 3].join("\n"));
    assert_eq!(language, None);
}

#[test]
fn an_equation_keeps_its_meaning_on_one_line() {
    let m = |text: &str| format!("<m:r><m:t>{text}</m:t></m:r>");
    let root = format!(
        "<m:rad><m:radPr><m:degHide/></m:radPr><m:deg/><m:e><m:sSup><m:e>{}</m:e><m:sup>{}</m:sup></m:sSup>{}</m:e></m:rad>",
        m("b"),
        m("2"),
        m("-4ac")
    );
    let quadratic = format!(
        "<m:oMath>{}<m:f><m:num>{}{root}</m:num><m:den>{}</m:den></m:f></m:oMath>",
        m("x="),
        m("-b±"),
        m("2a")
    );
    let sum = format!(
        r#"<m:oMath><m:f><m:num>{}</m:num><m:den>{}</m:den></m:f><m:nary><m:naryPr><m:chr m:val="∑"/></m:naryPr><m:sub>{}</m:sub><m:sup>{}</m:sup><m:e>{}</m:e></m:nary></m:oMath>"#,
        m("1"),
        m("2"),
        m("n=1"),
        m("∞"),
        m("n")
    );
    let imported = open(
        &[paragraph("", &quadratic), paragraph("", &sum)].concat(),
        &[],
    );
    assert_eq!(
        imported.source(),
        "x=(-b±√(b^2^-4ac))/(2a)\n(1/2)∑~n=1~^∞^n\n"
    );
    assert_eq!(kinds(&imported), [LossKind::EquationAsText]);
}

#[test]
fn a_long_attribute_is_no_reason_to_refuse_a_file() {
    // Word keeps a second copy of each drawing in one attribute.
    let picture = format!(
        r#"<w:r><w:pict o:gfxdata="{}" xmlns:o="urn:schemas-microsoft-com:office:office"/></w:r>"#,
        "A".repeat(600_000)
    );
    let imported = open(&paragraph("", &format!("{picture}{}", run("Text"))), &[]);
    assert_eq!(imported.source(), "Text\n");
}

/// Word writes a shape twice: as it is now, and for old versions of Word.
fn shape(text: &str) -> String {
    let content = format!("<w:txbxContent><w:p>{}</w:p></w:txbxContent>", run(text));
    format!(
        r#"<w:r><mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice Requires="wps"><w:drawing><wp:anchor><wp:extent cx="1270000" cy="635000"/><a:graphic><a:graphicData><wps:wsp xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:txbx>{content}</wps:txbx></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></mc:Choice><mc:Fallback><w:pict>{content}</w:pict></mc:Fallback></mc:AlternateContent></w:r>"#
    )
}

#[test]
fn each_text_box_is_read_once_and_stands_apart() {
    let body = paragraph(
        "",
        &[run("Before"), shape("One"), shape("Two"), run("After")].concat(),
    ) + &paragraph("", &shape("Three"))
        + &paragraph("", &run("End"));
    let imported = open(&body, &[]);
    assert_eq!(
        imported.source(),
        "[text] {at=0,0 box=3.53x1.76 margin=3.6,7.2,3.6,7.2}\n  One\n\
         [text] {at=0,0 box=3.53x1.76 margin=3.6,7.2,3.6,7.2}\n  Two\nBeforeAfter\n\
         [text] {at=0,0 box=3.53x1.76 margin=3.6,7.2,3.6,7.2}\n  Three\n\nEnd\n"
    );
    assert_eq!(kinds(&imported), []);
}

#[test]
fn a_floating_picture_is_a_picture() {
    let body = paragraph(
        "",
        r#"<w:r><w:drawing><wp:anchor behindDoc="1"><wp:extent cx="1270000" cy="1270000"/><wp:docPr id="1" name="Logo" descr="Our logo"/><a:graphic><a:graphicData><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:blipFill><a:blip r:embed="logo"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r>"#,
    ) + &paragraph("", &run("Text"));
    let imported = import(&word(
        &body,
        &rel("logo", "image", "media/logo.png", ""),
        &[("word/media/logo.png", PNG)],
    ))
    .unwrap();
    assert!(
        imported
            .source()
            .contains("![Our logo](assets/image1.png) {at=0,0 box=3.53x3.53"),
        "{}",
        imported.source()
    );
    assert_eq!(imported.assets.len(), 1);
    assert_eq!(kinds(&imported), []);
}

fn sized(size: u32, text: &str) -> String {
    format!(r#"<w:r><w:rPr><w:sz w:val="{size}"/></w:rPr><w:t>{text}</w:t></w:r>"#)
}

#[test]
fn large_text_is_a_title_and_plain_sentences_are_not() {
    let imported = open(
        &[
            paragraph("", &sized(44, "Employment Offer Letter")),
            paragraph("", &sized(28, "Cover Terms")),
            paragraph(
                r#"<w:pStyle w:val="Heading2"/>"#,
                &run("We both agree to these terms."),
            ),
            paragraph(r#"<w:pStyle w:val="Heading2"/>"#, &run("Confidentiality")),
            paragraph(r#"<w:pStyle w:val="Heading1"/>"#, &run("Who we are.")),
            paragraph("", &sized(28, "Please read this first.")),
            paragraph(
                "",
                &[r"<w:r><w:tab/></w:r>".into(), sized(28, "( ) Option")].concat(),
            ),
            paragraph("", &[sized(28, "O"), run("nce upon a time")].concat()),
            paragraph(
                "",
                &run("The key business terms follow, and they bind both of us."),
            ),
        ]
        .concat(),
        &[],
    );
    assert_eq!(
        imported.source(),
        "# Employment Offer Letter\n## Cover Terms\nWe both agree to these terms.\n## Confidentiality {size=10}\n# **Who we are.** {color=#2f5496 size=10}\nPlease read this first. {size=14}\n( ) Option {size=14 first-line=1.27}\n[O]{size=14}nce upon a time\nThe key business terms follow, and they bind both of us.\n"
    );
}

#[test]
fn readings_and_signs_beyond_the_symbol_range_are_kept() {
    let imported = open(
        &paragraph(
            "",
            &format!(
                r#"<w:r><w:ruby><w:rt>{}</w:rt><w:rubyBase>{}</w:rubyBase></w:ruby></w:r><w:r><s:symEx xmlns:s="http://schemas.microsoft.com/office/word/2015/wordml/symex" s:font="Segoe UI Emoji" s:char="0001F600"/></w:r>"#,
                run("とうきょう"),
                run("東京")
            ),
        ),
        &[],
    );
    assert_eq!(imported.source(), "東京(とうきょう)😀\n");
}

#[test]
fn locked_and_older_files_say_so() {
    let mut file = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1".to_vec();
    let error = |file: &[u8]| import(file).unwrap_err().to_string();
    assert!(error(&file).contains("older Word format"));
    file.extend("EncryptedPackage".encode_utf16().flat_map(u16::to_le_bytes));
    assert!(error(&file).contains("password"));
}

#[test]
fn a_first_page_header_that_repeats_the_others_is_not_said_twice() {
    let header = |tabs: &str| {
        part(
            "hdr",
            &format!(
                r#"<w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r>{tabs}</w:r>{}</w:p><w:p><w:pPr><w:jc w:val="center"/></w:pPr>{}</w:p>"#,
                run("Version 1.2"),
                run("DISCOUNT ONLY")
            ),
        )
    };
    let (every, first) = (header(""), header("<w:tab/>"));
    let imported = open(
        &format!(
            r#"{}<w:sectPr><w:headerReference w:type="default" r:id="header1"/><w:headerReference w:type="first" r:id="header2"/><w:titlePg/></w:sectPr>"#,
            paragraph("", &run("Terms"))
        ),
        &[
            ("word/header1.xml", every.as_bytes()),
            ("word/header2.xml", first.as_bytes()),
        ],
    );
    assert_eq!(
        imported.source().matches("DISCOUNT ONLY").count(),
        1,
        "{}",
        imported.source()
    );
}

#[test]
fn joined_cells_and_their_lines_go_to_word_and_back() {
    let source = concat!(
        "|= Service |= Fees {align=center} |< |= Notes |\n",
        "|^ |= Monthly {align=right} |= Yearly {align=right} |^ |\n",
        "| Advice \\ **Calls** | 1 | 2 | Two \\ \\ lines |\n",
        "| Both |< | 3 |^ |\n",
        "|^ |< | 4 | x |\n",
    );
    let exported = crate::export(&folio_format::parse(source), &super::EMPTY).unwrap();
    assert!(exported.losses.is_empty(), "{:?}", exported.losses);
    let back = import(&exported.bytes).unwrap();
    assert_eq!(back.source(), source);
    assert!(back.losses.is_empty(), "{:?}", back.losses);
}

#[test]
fn paragraphs_of_a_cell_are_its_lines_and_cells_merged_down_stay_merged() {
    let cell = |properties: &str, content: &str| {
        format!("<w:tc><w:tcPr>{properties}</w:tcPr>{content}</w:tc>")
    };
    let lines = format!(
        "{}{}<w:p/>",
        paragraph("", &run("First")),
        paragraph("", &run("Second"))
    );
    let imported = open(
        &format!(
            "<w:tbl><w:tr>{}{}</w:tr><w:tr>{}{}</w:tr></w:tbl>",
            cell(r#"<w:vMerge w:val="restart"/>"#, &lines),
            cell("", &paragraph("", &run("1"))),
            cell("<w:vMerge/>", "<w:p/>"),
            cell("", &paragraph("", &run("2"))),
        ),
        &[],
    );
    assert_eq!(
        imported.source(),
        "| First \\ Second {lines=none padding=0,5.5 font=\"Times New Roman\" size=10} | 1 |\n|^ | 2 |\n"
    );
    assert_eq!(kinds(&imported), []);
}

#[test]
fn a_column_that_every_row_skips_is_left_out() {
    let row = |after: &str, text: &str| {
        format!(
            r#"<w:tr><w:trPr><w:gridAfter w:val="{after}"/></w:trPr><w:tc><w:p>{0}</w:p></w:tc><w:tc><w:p>{0}</w:p></w:tc></w:tr>"#,
            run(text)
        )
    };
    let table = format!("<w:tbl>{}{}</w:tbl>", row("1", "a"), row("2", "b"));
    assert_eq!(
        open(&table, &[]).source(),
        "| a {lines=none padding=0,5.5 font=\"Times New Roman\" size=10} | a |\n| b | b |\n"
    );
}
