//! Colour, font and size of text, to Word and back.
use super::*;

fn round_trip(source: &str, fields: &'static str) -> crate::Import {
    let exported = export(&parse(source), &TestResources::new(&[], fields)).unwrap();
    assert!(exported.losses.is_empty(), "{:?}", exported.losses);
    difficult::ooxml::validate(&exported.bytes);
    import(&exported.bytes).unwrap()
}

#[test]
fn looks_survive_word() {
    let source = r##"# Terms

Pay by [30 June]{color=red}, or [**write** to us]{color=blue size=14} at once.

A whole line in Georgia. {color=purple font=Georgia}

A red centred line. {color=red align=center}

Very large text {size=30}

#. A clause in grey. {color=grey}
#. A clause with [Courier]{font="Courier New"} in it.
- A bullet with [orange]{color=orange} and [#00AACC]{color=#00aacc}.

> A quote with [green]{color=green} in it.
> [A quote all in purple]{color=purple size=18}

|= Item |= Price |
| [Red]{color=red} thing | 100 |

Between.

| Only {size=9} | small |

A note[footnote: A note with [red]{color=red} text.] a longer line, with [a [site](https://example.com) inside]{size=9}.
"##;
    let imported = round_trip(source, "{}");
    assert_eq!(imported.source(), source);
}

#[test]
fn a_cell_goes_to_word_with_its_look() {
    let source = "| A {fill=accent bottom=\"double red\"} | B {border=none color=blue} |\n";
    let exported = export(&parse(source), &TestResources::new(&[], "{}")).unwrap();
    assert!(exported.losses.is_empty(), "{:?}", exported.losses);
    difficult::ooxml::validate(&exported.bytes);
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&exported.bytes)).unwrap();
    let mut xml = String::new();
    let mut document = archive.by_name("word/document.xml").unwrap();
    std::io::Read::read_to_string(&mut document, &mut xml).unwrap();
    for part in [
        r#"w:fill="1F4E79""#,
        r#"<w:bottom w:val="double" w:sz="6" w:space="0" w:color="C62828"/>"#,
        r#"<w:left w:val="nil"/>"#,
        r#"<w:color w:val="FFFFFF"/>"#,
        r#"<w:color w:val="1D5FBF"/>"#,
    ] {
        assert!(xml.contains(part), "{part} is not in {xml}");
    }
}

#[test]
fn headings_share_their_font_and_colour() {
    let fields = r#"{"font": "Cambria", "heading_font": "Calibri", "heading_color": "blue"}"#;
    let source = "# One\n## Two\nText.\n# Red {color=red size=30}\n";
    let imported = round_trip(source, fields);
    assert_eq!(imported.source(), source);
    assert_eq!(imported.fields.value("font"), Some("Cambria"));
    assert_eq!(imported.fields.value("heading_font"), Some("Calibri"));
    assert_eq!(imported.fields.value("heading_color"), Some("blue"));
}

#[test]
fn the_colour_of_the_text_is_said_once() {
    let fields = r##"{"font_color": "#204060"}"##;
    let source = "# One\nText **bold** [black]{color=black}. {above=9.3}\n- Item\n| Cell | red {color=red} |\n> Quoted\n";
    let imported = round_trip(source, fields);
    assert_eq!(imported.source(), source);
    assert_eq!(imported.fields.value("font_color"), Some("#204060"));
}

#[test]
fn a_word_file_says_its_colour_once_its_space_in_half_points_and_bold_with_marks() {
    let blue = |text: &str| looked(r#"<w:color w:val="204060"/>"#, text);
    let bold = |text: &str| looked(r#"<w:b/><w:color w:val="204060"/>"#, text);
    let line = |after: u32, text: &str| {
        let space = format!(r#"<w:pPr><w:spacing w:after="{after}"/></w:pPr>"#);
        format!("<w:p>{space}{}</w:p>", blue(text))
    };
    let cell = |text: String| format!("<w:tc><w:p>{text}</w:p></w:tc>");
    let body = [
        line(184, "Most lines have this space."),
        line(184, "This one too."),
        line(307, "And this one another."),
        format!(
            "<w:tbl><w:tr>{}{}</w:tr><w:tr>{}{}</w:tr></w:tbl>",
            cell(bold("Name")),
            cell(bold("Date")),
            cell(blue("Ann")),
            cell(blue("Friday"))
        ),
    ];
    let imported = read(&body.concat());
    assert_eq!(imported.fields.value("font_color"), Some("#204060"));
    assert_eq!(imported.fields.value("paragraph_spacing"), Some("9"));
    assert_eq!(
        imported.source(),
        "Most lines have this space.\nThis one too.\nAnd this one another. {below=15.5}\n| **Name** {lines=none padding=0,5.5} | **Date** |\n| Ann | Friday |\n"
    );
}

fn looked(properties: &str, text: &str) -> String {
    format!(r#"<w:r><w:rPr>{properties}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

fn read(body: &str) -> crate::Import {
    let styles = part(
        "styles",
        r#"<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri"/><w:sz w:val="22"/></w:rPr></w:rPrDefault></w:docDefaults>"#,
    );
    import(&word(
        body,
        &rel("styles", "styles", "styles.xml", ""),
        &[("word/styles.xml", styles.as_bytes())],
    ))
    .unwrap()
}

#[test]
fn a_look_that_most_of_the_text_has_is_the_look_of_the_document() {
    // Many files leave the style alone and format every run.
    let own = r#"<w:rFonts w:ascii="Georgia"/><w:sz w:val="20"/>"#;
    let small = r#"<w:rFonts w:ascii="Georgia"/><w:sz w:val="16"/>"#;
    let body = format!(
        "<w:p>{}</w:p><w:p>{}{}</w:p><w:tbl><w:tr><w:tc><w:p>{}</w:p></w:tc><w:tc><w:p>{}</w:p></w:tc></w:tr></w:tbl>",
        looked(own, "Most of the text of the document looks like this."),
        looked(own, "One word is "),
        looked(
            r#"<w:rFonts w:ascii="Georgia"/><w:sz w:val="28"/>"#,
            "bigger"
        ),
        looked(small, "A small table"),
        looked(small, "is not a list of small words"),
    );
    let imported = read(&body);
    assert_eq!(imported.fields.value("font"), Some("Georgia"));
    assert_eq!(imported.fields.value("font_size"), Some("10"));
    assert_eq!(
        imported.source(),
        "Most of the text of the document looks like this.\nOne word is [bigger]{size=14}\n| A small table {lines=none padding=0.5,5.5 size=8} | is not a list of small words |\n"
    );
    assert!(imported.losses.is_empty(), "{:?}", imported.losses);
}

#[test]
fn colours_that_say_nothing_stay_out() {
    let color = |value: &str, text: &str| looked(&format!(r#"<w:color w:val="{value}"/>"#), text);
    let body = format!(
        "<w:p>{}{}{}{}{}</w:p>",
        color("000000", "black "),
        color("1F1F1F", "nearly black "),
        color("auto", "automatic "),
        color("FFFFFF", "white "),
        color("FF0000", "red"),
    );
    assert_eq!(
        read(&body).source(),
        "black [nearly black]{color=#1f1f1f} automatic [white]{color=#ffffff} [red]{color=#ff0000}\n"
    );
}

#[test]
fn text_beside_a_look_keeps_its_signs() {
    let red = r#"<w:color w:val="C62828"/>"#;
    let body = format!(
        "<w:p>{}{}{}</w:p><w:p>{}{}</w:p>",
        looked("", "Really!"),
        looked(red, "a] {b} [c"),
        looked("", "(d) {color=red}"),
        looked(red, " two "),
        looked(red, "words "),
    );
    let imported = read(&body);
    let parsed = parse(imported.source());
    let first = projection(parsed.block(0).unwrap(), imported.source());
    let text: Vec<_> = first.iter().map(|(text, _)| text.as_str()).collect();
    assert_eq!(
        text,
        ["Really!", "a] {b} [c", "(d) {color=red}"],
        "{}",
        imported.source()
    );
    assert!(
        imported
            .source()
            .ends_with("\ntwo words  {color=red first-line=0.09}\n"),
        "{}",
        imported.source()
    );
}

#[test]
fn a_look_ends_with_the_words_and_not_with_the_space_after_them() {
    let look = |size| TextStyle {
        bold: true,
        look: folio_format::TextLook {
            size: folio_format::TextSize::new(size),
            ..Default::default()
        },
        ..TextStyle::default()
    };
    let write = |runs: &[_]| crate::write_text(runs, crate::TextPlace::Line, None);
    let runs = |last: &str| {
        [
            ("Painful, ".to_owned(), look(21.3), None),
            (last.to_owned(), TextStyle::default(), None),
        ]
    };
    assert_eq!(write(&runs("")).trim_end(), "**Painful,** {size=21.3}");
    assert_eq!(write(&runs("but")), "[**Painful,**]{size=21.3} but");
}
