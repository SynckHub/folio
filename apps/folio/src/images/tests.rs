use super::*;
use folio_format::Resources;
use std::io::Cursor;

/// The source of the figure that an import gives.
fn import_asset(
    package: &mut Folio,
    bytes: &[u8],
    name: Option<&Path>,
) -> Result<String, ImportError> {
    super::import_asset(package, bytes, name).map(|(alt, path)| format!("![{alt}]({path})"))
}

pub(crate) fn encoded_image(format: ImageFormat, value: u8) -> Vec<u8> {
    let pixels = image::RgbImage::from_pixel(8, 8, image::Rgb([value, 127, 255]));
    let mut output = Cursor::new(Vec::new());
    pixels.write_to(&mut output, format).unwrap();
    output.into_inner()
}

#[::core::prelude::v1::test]
fn import_names_deduplicates_and_preserves_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Document.folio");
    let mut package = Folio::create(&path, "").unwrap();
    let first = encoded_image(ImageFormat::Png, 1);
    let second = encoded_image(ImageFormat::Png, 2);
    let name = Some(Path::new("folder/PAYMENT_Schedule!! .PNG"));
    let import = |package: &mut Folio, bytes| import_asset(package, bytes, name).unwrap();
    assert_eq!(
        import(&mut package, &first),
        "![Payment schedule](assets/payment-schedule.png)"
    );
    assert_eq!(
        import(&mut package, &second),
        "![Payment schedule](assets/payment-schedule-2.png)"
    );
    assert_eq!(
        import(&mut package, &first),
        "![Payment schedule](assets/payment-schedule.png)"
    );
    assert_eq!(
        import(&mut package, &second),
        "![Payment schedule](assets/payment-schedule-2.png)"
    );
    assert_eq!(package.asset("assets/payment-schedule.png").unwrap(), first);
    assert_eq!(
        package.asset("assets/payment-schedule-2.png").unwrap(),
        second
    );
    assert_eq!(package.assets().count(), 2);

    assert_eq!(
        import_asset(&mut package, &first, None).unwrap(),
        "![Image](assets/image.png)"
    );
    assert_eq!(
        import_asset(&mut package, &second, None).unwrap(),
        "![Image](assets/image-2.png)"
    );
    assert_eq!(
        import_asset(&mut package, &first, Some(Path::new("CON.PNG"))).unwrap(),
        "![Con](assets/image-con.png)"
    );
    assert_eq!(
        import_asset(&mut package, &first, Some(Path::new("法廷 資料.PNG"))).unwrap(),
        "![法廷 資料](assets/法廷-資料.png)"
    );
    assert!(matches!(
        import_asset(&mut package, b"not an image", name),
        Err(ImportError::Unsupported)
    ));
    assert!(matches!(
        import_asset(&mut package, b"\x89PNG\r\n\x1a\n", name),
        Err(ImportError::Invalid)
    ));
    assert!(folio_package::check(&package).is_empty());
}

#[::core::prelude::v1::test]
fn imported_formats_render_in_print() {
    let dir = tempfile::tempdir().unwrap();
    let mut package = Folio::create(&dir.path().join("Document.folio"), "").unwrap();
    for (format, extension) in [
        (ImageFormat::Png, "png"),
        (ImageFormat::Jpeg, "jpeg"),
        (ImageFormat::Gif, "gif"),
        (ImageFormat::WebP, "webp"),
    ] {
        let bytes = encoded_image(format, 42);
        let name = format!("Evidence.{extension}");
        let figure = import_asset(&mut package, &bytes, Some(Path::new(&name))).unwrap();
        assert_eq!(figure, format!("![Evidence](assets/evidence.{extension})"));
        let layout = folio_print::layout(&folio_format::parse(&figure), &package).unwrap();
        assert!(
            layout.diagnostics().is_empty(),
            "{:?}",
            layout.diagnostics()
        );
        assert!(!layout.pdf().unwrap().is_empty());
    }
}

#[::core::prelude::v1::test]
fn import_keeps_case_collisions_portable() {
    let dir = tempfile::tempdir().unwrap();
    let mut package = Folio::create(&dir.path().join("Document.folio"), "").unwrap();
    let bytes = encoded_image(ImageFormat::Png, 9);
    package.add_asset("assets/Exhibit.PNG", &bytes).unwrap();
    let name = Path::new("Exhibit.png");
    let figure = import_asset(&mut package, &bytes, Some(name)).unwrap();
    assert_eq!(figure, "![Exhibit](assets/exhibit-2.png)");
    let mut reopened = Folio::open(&dir.path().join("Document.folio")).unwrap();
    assert_eq!(
        import_asset(&mut reopened, &bytes, Some(name)).unwrap(),
        figure
    );
    assert_eq!(reopened.asset("assets/Exhibit.PNG").unwrap(), bytes);
    assert_eq!(reopened.asset("assets/exhibit-2.png").unwrap(), bytes);
}

#[::core::prelude::v1::test]
fn figure_insertion_preserves_surrounding_source() {
    const FIGURE: &str = "![Image](assets/image.png)";
    for (source, selection, boundary, expected, after) in [
        (
            "",
            Selection::caret(0),
            None,
            FIGURE.to_owned(),
            FIGURE.len(),
        ),
        (
            "First\n\nLast",
            Selection::caret(6),
            None,
            format!("First\n\n{FIGURE}\n\nLast"),
            8 + FIGURE.len(),
        ),
        (
            "First\n\nLast",
            Selection::caret(3),
            None,
            format!("First\n\n{FIGURE}\n\nLast"),
            7 + FIGURE.len(),
        ),
        (
            "First\nSecond\n\n# Last",
            Selection::caret(2),
            None,
            format!("First\n\n{FIGURE}\n\nSecond\n\n# Last"),
            8 + FIGURE.len(),
        ),
        (
            "First\n",
            Selection::caret(2),
            None,
            format!("First\n\n{FIGURE}\n"),
            7 + FIGURE.len(),
        ),
        (
            "First",
            Selection::caret(2),
            None,
            format!("First\n\n{FIGURE}"),
            7 + FIGURE.len(),
        ),
        (
            "One two three",
            Selection { anchor: 7, head: 4 },
            None,
            format!("One \n\n{FIGURE}\n\n three"),
            8 + FIGURE.len(),
        ),
        (
            "# First\n# Last",
            Selection::caret(2),
            Some(8),
            format!("# First\n\n{FIGURE}\n\n# Last"),
            11 + FIGURE.len(),
        ),
        (
            "First\n\n\u{a0}\n\nLast",
            Selection::caret(7),
            None,
            format!("First\n\n\u{a0}\n\n{FIGURE}\n\nLast"),
            11 + FIGURE.len(),
        ),
    ] {
        let document = folio_format::parse(source);
        let (range, text) = figure_edit(&document, selection, boundary, &[FIGURE.into()]).unwrap();
        assert_eq!(range.start + text.len(), after, "{source:?}");
        let mut result = source.to_owned();
        result.replace_range(range, &text);
        assert_eq!(result, expected);
        assert_eq!(
            folio_format::parse(&result)
                .blocks()
                .filter(|block| block.kind() == Kind::Figure)
                .count(),
            1
        );
    }
}

#[::core::prelude::v1::test]
fn figure_markup_must_form_a_separate_block() {
    let figures = ["![Image](assets/image.png)".to_owned()];
    let source = "```\ncode\n```";
    let document = folio_format::parse(source);
    assert!(figure_edit(&document, Selection { anchor: 4, head: 8 }, None, &figures).is_none());
    assert!(figure_edit(&document, Selection::caret(5), None, &figures).is_some());
    let document = folio_format::parse("```\ncode");
    assert!(figure_edit(&document, Selection::caret(5), None, &figures).is_none());
}

#[::core::prelude::v1::test]
fn pictures_go_into_the_lines_of_headers_and_cells() {
    let pictures = ["![Logo](assets/logo.png)".to_owned()];
    let after = |source: &str, at: usize| {
        let document = folio_format::parse(source);
        let edit = line_picture_edit(&document, at..at, &pictures, &[(1200, 300)]);
        edit.map(|(range, text)| {
            let mut source = source.to_owned();
            source.replace_range(range, &text);
            source
        })
    };
    let alone = "[header]\n  ![Logo](assets/logo.png) {box=6x1.5}\n";
    assert_eq!(after("[header]\n  \n", 11).as_deref(), Some(alone));
    assert_eq!(after("[header]\n", 3).as_deref(), Some(alone));
    assert_eq!(
        after("[footer]\n  Alder & Co\nText\n", 11).as_deref(),
        Some("[footer]\n  ![Logo](assets/logo.png){box=6x1.5}Alder & Co\nText\n")
    );
    assert_eq!(
        after("| A | B |\n", 3).as_deref(),
        Some("| A![Logo](assets/logo.png){box=4x1} | B |\n")
    );
    // Anywhere else a picture has a line of its own.
    assert_eq!(after("[footer]\n  A\nText\n", 15), None);
    assert_eq!(after("[footer]\n  A\n\nText\n", 14), None);
}
