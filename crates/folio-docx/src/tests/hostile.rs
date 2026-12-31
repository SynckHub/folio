use super::{import, package, rel, run, word, word_parts};
use crate::DocxError;
use proptest::prelude::*;
use std::fmt::Write as _;
use std::io::Cursor;
use std::sync::LazyLock;
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

const MAIN: &str = "word/document.xml";
static SMALL_DOCX: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let bytes = word(&format!("<w:p>{}</w:p>", run("Agreement")), "", &[]);
    assert_eq!(import(&bytes).unwrap().source().trim(), "Agreement");
    bytes
});

#[test]
fn hostile_docx_rejects_traversal_absolute_drive_and_backslash_paths() {
    for path in [
        "../outside",
        "word/../outside",
        "/absolute",
        "C:/outside",
        "word\\outside",
    ] {
        assert_error(
            &word("", "", &[(path, b"")]),
            "Invalid Word archive entry path",
        );
    }
}

#[test]
fn hostile_docx_rejects_symlink_entries() {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.add_symlink("word/linked", "../outside", SimpleFileOptions::default())
        .unwrap();
    assert_error(&zip.finish().unwrap().into_inner(), "symbolic link");
}

#[test]
fn hostile_docx_rejects_exact_and_case_only_duplicates() {
    assert_error(
        &word("", "", &[("word/Document.xml", b"")]),
        "Duplicate Word archive entry",
    );
    let mut bytes = word("", "", &[("word/a.xml", b""), ("word/b.xml", b"")]);
    change_entry(&mut bytes, "word/b.xml", 30, 46, b"word/a.xml");
    assert_error(&bytes, "Duplicate Word archive entry");
}

#[test]
fn hostile_docx_limits_entry_count_before_decompressing() {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for index in 0..8193 {
        zip.start_file(format!("word/{index}"), options).unwrap();
    }
    assert_error(&zip.finish().unwrap().into_inner(), "too many entries");
}

#[test]
fn hostile_docx_rejects_oversized_declarations_and_actual_size_mismatches() {
    let mib = 1024 * 1024u32;
    for (sizes, offender) in [
        (vec![129 * mib], "word/a"),
        (vec![100 * mib, 100 * mib, 100 * mib], "word/c"),
    ] {
        let members = ["word/a", "word/b", "word/c"];
        let parts: Vec<_> = members
            .iter()
            .take(sizes.len())
            .map(|&name| (name, b"small".as_slice()))
            .collect();
        let mut bytes = word("", "", &parts);
        for (name, size) in members.into_iter().zip(sizes) {
            change_entry(&mut bytes, name, 22, 24, &size.to_le_bytes());
        }
        assert_error(&bytes, &format!("size limit exceeded at {offender:?}"));
    }
    let mut bytes = SMALL_DOCX.clone();
    change_entry(&mut bytes, MAIN, 22, 24, &1u32.to_le_bytes());
    assert_error(&bytes, "larger than its declared uncompressed size");

    let mut bytes = SMALL_DOCX.clone();
    change_entry(&mut bytes, MAIN, 22, 24, &(33 * mib).to_le_bytes());
    assert_error(&bytes, "Word archive read limit exceeded");
}

#[test]
fn hostile_docx_rejects_encryption_unsupported_compression_and_truncation() {
    let mut bytes = SMALL_DOCX.clone();
    change_entry(&mut bytes, MAIN, 6, 8, &1u16.to_le_bytes());
    assert_error(&bytes, "Encrypted Word archive entry");
    let mut bytes = SMALL_DOCX.clone();
    change_entry(&mut bytes, MAIN, 8, 10, &93u16.to_le_bytes());
    assert_error(&bytes, "Unsupported Word archive compression");
    let mut bytes = SMALL_DOCX.clone();
    change_entry(&mut bytes, MAIN, 18, 20, &100_000u32.to_le_bytes());
    assert_error(&bytes, "Truncated Word archive entry");
    assert!(matches!(
        import(&SMALL_DOCX[..SMALL_DOCX.len() - 10]),
        Err(DocxError::Zip(_))
    ));
}

#[test]
fn hostile_docx_limits_xml_depth_attributes_and_markup() {
    let body = format!("{}{}", "<w:sdt>".repeat(128), "</w:sdt>".repeat(128));
    assert_error(&word(&body, "", &[]), "element depth limit");
    let long = "x".repeat(8 * 1024 * 1024 + 1);
    assert_error(
        &word(&format!("<w:p w:attr=\"{long}\"/>"), "", &[]),
        "XML attribute exceeds",
    );
    assert_error(
        &word(&format!("<w:p xmlns:long=\"urn:{long}\"/>"), "", &[]),
        "XML attribute exceeds",
    );
    let markup = "=".repeat(2_000_001);
    assert_error(
        &word(
            &format!("<w:p><w:r><w:t>{markup}</w:t></w:r></w:p>"),
            "",
            &[],
        ),
        "markup limit",
    );
}

#[test]
fn hostile_docx_limits_attribute_and_namespace_counts_before_parsing() {
    let mut tag = String::from("<w:p");
    for index in 0..257 {
        write!(tag, " x{index}='value'").unwrap();
    }
    tag.push_str("/>");
    assert_error(&word(&tag, "", &[]), "too many attributes");

    let mut body = String::new();
    for index in 0..1025 {
        write!(body, "<w:p xmlns:n{index} = 'urn:test'/>").unwrap();
    }
    assert_error(&word(&body, "", &[]), "too many namespace declarations");
}

#[test]
fn hostile_docx_xml_scan_respects_quoted_values_and_ignores_miscellaneous_markup() {
    let body = r#"<?extra text <XML?> <!-- <root> --> <w:p title='a>b=c'><w:r><w:t><![CDATA[<!DOCTYPE word>]]></w:t></w:r></w:p>"#;
    let imported = import(&word(body, "", &[])).unwrap();
    assert_eq!(imported.source().trim(), "<!DOCTYPE word>");
}

#[test]
fn hostile_docx_rejects_dtd_external_and_expanding_entities() {
    let mut expanding = String::from(r#"<!DOCTYPE w:document [<!ENTITY a "a">"#);
    for (id, previous) in ('b'..='j').zip('a'..='i') {
        expanding.push_str(&format!(
            "<!ENTITY {id} \"{}\">",
            format!("&{previous};").repeat(10)
        ));
    }
    expanding.push_str("]>");
    for dtd in [
        "<!DOCTYPE w:document>",
        r#"<!DOCTYPE w:document SYSTEM "https://example.invalid/document.dtd">"#,
        r#"<!DOCTYPE w:document [<!ENTITY a "a">]>"#,
        &expanding,
    ] {
        let document = format!(
            r#"{dtd}<w:document xmlns:w="{}"><w:body>&j;</w:body></w:document>"#,
            package::WORD
        );
        assert!(matches!(
            roxmltree::Document::parse(&document),
            Err(roxmltree::Error::DtdDetected)
        ));
        assert!(matches!(
            import(&word("", "", &[(MAIN, document.as_bytes())])),
            Err(DocxError::Xml {
                error: roxmltree::Error::DtdDetected,
                ..
            })
        ));
    }
}

#[test]
fn hostile_docx_checks_xml_encoding_and_required_parts() {
    for (bytes, expected) in [
        (b"\xff".as_slice(), "invalid UTF-8"),
        (b"\xff\xfe\0".as_slice(), "Incomplete UTF-16"),
        (b"\xff\xfe\0\xd8".as_slice(), "invalid UTF-16"),
        (b"\xfe\xff\xd8\0".as_slice(), "invalid UTF-16"),
    ] {
        assert_error(&word("", "", &[(MAIN, bytes)]), expected);
    }
    let original = word_parts(&format!("<w:p>{}</w:p>", run("Accord")), "", &[]);
    for missing in ["_rels/.rels", "[Content_Types].xml", MAIN] {
        let mut members = original.clone();
        members.remove(missing);
        assert_error(
            &package::write_zip(members).unwrap(),
            &format!("Missing required Word XML part at {missing:?}"),
        );
    }
    let valid = std::str::from_utf8(&original[MAIN]).unwrap();
    for little_endian in [true, false] {
        let mut encoded = if little_endian {
            vec![0xff, 0xfe]
        } else {
            vec![0xfe, 0xff]
        };
        encoded.extend(valid.encode_utf16().flat_map(|unit| {
            if little_endian {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            }
        }));
        assert_eq!(
            import(&word("", "", &[(MAIN, &encoded)]))
                .unwrap()
                .source()
                .trim(),
            "Accord"
        );
    }
}

#[test]
fn hostile_docx_reports_unknown_content_types() {
    let parts = word_parts("", "", &[]);
    let original = std::str::from_utf8(&parts["[Content_Types].xml"]).unwrap();
    let main_mime =
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
    let unknown = original.replace(main_mime, "application/x-unknown");
    assert_error(
        &word("", "", &[("[Content_Types].xml", unknown.as_bytes())]),
        "Unsupported Word main document content type",
    );

    let macro_enabled = original.replace(
        main_mime,
        "application/vnd.ms-word.document.macroEnabled.main+xml",
    );
    assert!(
        import(&word(
            "",
            "",
            &[("[Content_Types].xml", macro_enabled.as_bytes())]
        ))
        .is_ok()
    );

    let unknown_image = original.replace("image/png", "application/x-unknown");
    let result = import(&word(
        &image(),
        &rel("image", "image", "media/thing.png", ""),
        &[
            ("[Content_Types].xml", unknown_image.as_bytes()),
            ("word/media/thing.png", b"opaque bytes"),
        ],
    ))
    .unwrap();
    assert_eq!(result.assets[0].1, b"opaque bytes");
    assert!(
        result
            .losses
            .iter()
            .any(|loss| loss.kind.to_string().contains("unknown content type"))
    );
}

#[test]
fn hostile_docx_reports_outside_and_external_image_targets() {
    for (target, mode) in [
        ("../../outside.png", ""),
        ("//word/media/thing.png", ""),
        ("file:///word/media/thing.png", ""),
        ("https://example.invalid/thing.png", ""),
        (
            "https://example.invalid/thing.png",
            r#"TargetMode="External""#,
        ),
        ("media/thing.png", r#"TargetMode="External""#),
    ] {
        let result = import(&word(
            &image(),
            &rel("image", "image", target, mode),
            &[
                ("word/media/thing.png", b"bytes"),
                ("outside.png", b"bytes"),
            ],
        ))
        .unwrap();
        assert!(result.assets.is_empty(), "{target}");
        assert!(
            result.losses.iter().any(|loss| loss
                .kind
                .to_string()
                .contains("image could not be extracted")),
            "{target}"
        );
    }
}

#[test]
fn hostile_docx_keeps_corrupt_and_mislabeled_images_opaque() {
    for data in [
        b"not an image".as_slice(),
        b"GIF89a\x01\0\x01\0\0\0\0;".as_slice(),
    ] {
        let result = import(&word(
            &image(),
            &rel("image", "image", "/word/media/thing.png", ""),
            &[("word/media/thing.png", data)],
        ))
        .unwrap();
        assert_eq!(result.assets, [("assets/image1.png".into(), data.to_vec())]);
        assert!(
            result
                .source()
                .contains("![External exhibit](assets/image1.png)")
        );
    }
}

#[test]
fn hostile_docx_limits_logical_field_nesting() {
    let fields = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#.repeat(129)
        + "<w:r><w:t>Text</w:t></w:r>";
    assert_error(
        &word(&format!("<w:p>{fields}</w:p>"), "", &[]),
        "fields exceed the nesting limit",
    );
}

#[test]
fn hostile_docx_limits_style_inheritance() {
    let mut styles = format!(r#"<w:styles xmlns:w="{}">"#, package::WORD);
    for index in 0..129 {
        write!(
            styles,
            r#"<w:style w:styleId="s{index}"><w:basedOn w:val="s{}"/></w:style>"#,
            index + 1
        )
        .unwrap();
    }
    styles.push_str("</w:styles>");
    assert_error(
        &word(
            r#"<w:p><w:pPr><w:pStyle w:val="s0"/></w:pPr></w:p>"#,
            &rel("styles", "styles", "styles.xml", ""),
            &[("word/styles.xml", styles.as_bytes())],
        ),
        "style inheritance exceeds the nesting limit",
    );
}

fn image() -> String {
    r#"<w:p><w:r><w:drawing><wp:inline><wp:docPr descr="External exhibit"/><a:graphic><a:graphicData><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:blipFill><a:blip r:embed="image"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#.into()
}

fn assert_error(bytes: &[u8], expected: &str) {
    let error = import(bytes).unwrap_err();
    assert!(error.to_string().contains(expected), "{error}");
}

fn change_entry(bytes: &mut [u8], name: &str, local: usize, central: usize, value: &[u8]) {
    let (header, directory) = {
        let mut zip = ZipArchive::new(Cursor::new(&*bytes)).unwrap();
        let entry = zip.by_name_raw(name.as_bytes()).unwrap();
        (
            entry.header_start() as usize,
            entry.central_header_start() as usize,
        )
    };
    bytes[header + local..][..value.len()].copy_from_slice(value);
    bytes[directory + central..][..value.len()].copy_from_slice(value);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    #[test]
    fn hostile_docx_mutated_bytes_never_panic(
        mode in 0..3u8,
        position in any::<usize>(),
        flip in 1..=255u8,
        removed in 0..32usize,
        inserted in prop::collection::vec(any::<u8>(), 0..32),
    ) {
        let mut bytes = SMALL_DOCX.clone();
        let at = position % bytes.len();
        match mode {
            0 => bytes.truncate(at),
            1 => bytes[at] ^= flip,
            _ => { bytes.splice(at..(at + removed).min(bytes.len()), inserted); }
        }
        let _ = import(&bytes);
    }
}
