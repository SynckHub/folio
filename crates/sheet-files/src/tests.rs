use folio_format::{Fields, parse};
use folio_package::Folio;

use super::*;

/// A PDF with these lines on its pages.
fn pdf(pages: &[&[&str]], trailer: &str) -> Vec<u8> {
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        String::new(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".into(),
    ];
    let mut kids = String::new();
    for lines in pages {
        let page = objects.len() + 1;
        kids += &format!("{page} 0 R ");
        let mut content = String::from("BT /F1 12 Tf 20 TL 72 720 Td ");
        for line in *lines {
            content += &format!("({line}) Tj T* ");
        }
        content += "ET";
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] \
             /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",
            page + 1
        ));
        objects.push(format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        ));
    }
    objects[1] = format!("<< /Type /Pages /Count {} /Kids [{kids}] >>", pages.len());
    let mut file = String::from("%PDF-1.7\n");
    let mut places = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        places.push(file.len());
        file += &format!("{} 0 obj\n{object}\nendobj\n", index + 1);
    }
    let table = file.len();
    file += &format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for place in places {
        file += &format!("{place:010} 00000 n \n");
    }
    file += &format!(
        "trailer << /Size {} /Root 1 0 R {trailer} >>\nstartxref\n{table}\n%%EOF\n",
        objects.len() + 1
    );
    file.into_bytes()
}

fn pages(pages: &[&str]) -> Text {
    Text {
        pages: pages.iter().map(|page| page.to_string()).collect(),
        notes: Vec::new(),
        digest: String::new(),
    }
}

fn page_of(text: &Text, quote: &str, page: Option<u32>) -> Option<u32> {
    find(text, quote, page).map(|place| place.page)
}

const CONTRACT: &str = "\
# **Loan** Agreement {#top}

#. The Buyer pays **{{price}}** under clause [](#pay), and {{seller}} accepts.
   #. It pays \\*at once\\*. {#pay}
   #. See [the start](#top)[footnote: Both are bound.] again.

| Item | Price |
| Boat | 4,000 |
";

fn contract_fields() -> Fields {
    let mut fields = Fields::default();
    fields.set("price", "EUR 12,500").unwrap();
    fields.set("seller", "").unwrap();
    fields.set("header", "Contract 77-B | {{page}}").unwrap();
    fields
}

#[test]
fn reads_every_format() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("loan.folio");
    Folio::create_with_fields(&path, CONTRACT, &contract_fields(), &[]).unwrap();
    let folio = read(&path).unwrap();
    assert_eq!(
        folio.pages,
        ["Loan Agreement\n\
          \n\
          1. The Buyer pays EUR 12,500 under clause 1.1, and [seller] accepts.\n\
          1.1 It pays *at once*.\n\
          1.2 See the start again.\n\
          Footnote 1: Both are bound.\n\
          \n\
          Item\tPrice\n\
          Boat\t4,000\n\
          Contract 77-B\n"]
    );
    assert_eq!(folio.digest, digest_file(&path).unwrap());
    assert_eq!(folio.digest, digest(&fs::read(&path).unwrap()));

    let opened = Folio::open(&path).unwrap();
    let document = parse(CONTRACT);
    let exported = folio_docx::export(&document, &opened).unwrap().bytes;
    let word = read_bytes("Loan.DOCX", exported).unwrap();
    assert_eq!(word.pages.len(), 1);
    for quote in ["The Buyer pays EUR 12,500", "Both are bound.", "Boat 4,000"] {
        assert!(find(&word, quote, None).is_some(), "{quote}: {word:?}");
    }

    let printed = folio_print::layout(&document, &opened)
        .unwrap()
        .pdf()
        .unwrap();
    let printed = read_bytes("loan.pdf", printed).unwrap();
    assert_eq!(printed.pages.len(), 1);
    for quote in [
        "The Buyer pays EUR 12,500 under clause 1.1",
        "Both are bound.",
    ] {
        assert_eq!(
            page_of(&printed, quote, None),
            Some(1),
            "{quote}: {printed:?}"
        );
    }

    let source = read_bytes("a.fdoc", b"The **Buyer**\npays.".to_vec()).unwrap();
    assert_eq!(source.pages, ["The Buyer\npays.\n"]);
    for name in ["a.txt", "a.md", "a.csv"] {
        let text = read_bytes(name, "\u{feff}Límite, **1**\r\n".into()).unwrap();
        assert_eq!(text.pages, ["Límite, **1**\r\n"]);
    }
}

#[test]
fn says_what_to_do_with_a_file_it_cannot_read() {
    let scanned = pdf(&[&[], &[]], "");
    let locked = format!(
        "/ID [<00> <00>] /Encrypt << /Filter /Standard /V 1 /R 2 /P -4 /O <{0}> /U <{0}> >>",
        "41".repeat(32)
    );
    let mut cut = pdf(&[&["Some words"]], "");
    cut.truncate(60);
    let mut old_word = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1".to_vec();
    old_word.resize(4096, 0);
    let cases: [(&str, Vec<u8>, &str); 14] = [
        ("a.pdf", scanned, "OCR"),
        ("a.pdf", pdf(&[&["Some words"]], &locked), "password"),
        ("a.pdf", cut, "damaged"),
        ("a.pdf", b"PK\x03\x04".to_vec(), "not a PDF"),
        ("a.pdf", Vec::new(), "not a PDF"),
        ("a.docx", b"PK\x03\x04 broken".to_vec(), "save it again"),
        ("a.docx", old_word, "older Word format"),
        ("a.doc", b"words".to_vec(), "save it as .docx"),
        ("a.folio", b"PK\x05\x06".to_vec(), "save it again"),
        ("a.txt", b"caf\xe9".to_vec(), "UTF-8"),
        ("a.csv", b"\xff\xfea\0b\0".to_vec(), "UTF-8"),
        ("a.txt", b" \n".to_vec(), "no text"),
        ("a.xlsx", b"PK".to_vec(), "cannot be read"),
        ("name", b"words".to_vec(), "cannot be read"),
    ];
    for (name, bytes, say) in cases {
        let error = read_bytes(name, bytes).unwrap_err();
        assert!(error.starts_with(name) && error.contains(say), "{error}");
    }
    let folder = tempfile::tempdir().unwrap();
    assert!(read(folder.path()).unwrap_err().contains("not a file"));
    let missing = read(&folder.path().join("missing.pdf")).unwrap_err();
    assert!(missing.contains("no such file"), "{missing}");

    // Text that nests far deeper than any document.
    for deep in [
        "> ".repeat(100_000),
        "**_".repeat(100_000),
        "[".repeat(100_000),
    ] {
        let _ = read_bytes("a.fdoc", (deep + "word").into_bytes());
    }
}

#[test]
fn a_page_without_text_is_a_note() {
    let bytes = pdf(&[&["Some words"], &[], &[], &["More"], &[]], "");
    let text = read_bytes("a.pdf", bytes).unwrap();
    assert_eq!(text.pages.len(), 5);
    assert_eq!(
        text.notes,
        ["No text on pages 2–3, 5. They may be blank or a picture."]
    );
    assert_eq!(page_of(&text, "More", Some(2)), Some(4));
}

#[test]
fn forgives_what_copying_changes() {
    let text = pages(&[
        "The “Buyer’s”  oﬃce\r\nis in Mu\u{308}nchen\u{a0}– it may re-\n\
        fuse the agree\u{ad}\nment, a non-\ncompete clause of 2024-\n25 and tax\u{ad}es \
        of 4,000. 株式\n会社 signs.",
    ]);
    for quote in [
        "\"Buyer's\" office is in M\u{fc}nchen - it",
        "it may refuse the agreement",
        "it may re-\nfuse the agree-\nment",
        "it may re- fuse",
        "a non-compete clause",
        "clause of 2024-25 and taxes",
        "2024\u{2011}25",
        "  taxes\tof 4,000.  ",
        "株式会社",
        "株式 会社 signs",
    ] {
        assert_eq!(page_of(&text, quote, None), Some(1), "{quote}");
    }
    let joined = pages(&["The agreement of 2024-25"]);
    assert!(find(&joined, "agree-\nment of 2024-\n25", None).is_some());
}

#[test]
fn forgives_nothing_else() {
    let text = pages(&[
        "The Buyer shall not pay 14,000.50 euros in 10-\n20 days if \
        the clause is unenforceable or un-\nlawful. Area: 10 m².",
    ]);
    for quote in [
        "",
        " \n",
        "…",
        "- “”",
        "The Buyer shall pay",
        "The buyer shall not",
        "Buyer The shall",
        "The Buyer shall not pay 14000.50",
        "4,000.50 euros",
        "14,000",
        "pay 14",
        "000.50",
        "1020 days",
        "10 20 days",
        "enforceable",
        "lawful",
        "the clause is un",
        "The Buyer shall not pay 14,000.50 euros in 10-20 days, if",
        "TheBuyer",
        "10 m2",
    ] {
        assert_eq!(find(&text, quote, None), None, "{quote}");
    }
}

#[test]
fn finds_the_page_and_quotes_over_a_break() {
    let text = pages(&[
        "Loan Agreement\nThe Buyer pays the\nContract 7   Page 1 of 3",
        "Loan Agreement\nprice in ten in-\nContract 7   Page 2 of 3",
        "Loan Agreement\nstalments. The Buyer pays.\nContract 7   Page 3 of 3",
    ]);
    assert_eq!(page_of(&text, "The Buyer pays", None), Some(1));
    assert_eq!(page_of(&text, "The Buyer pays", Some(3)), Some(3));
    assert_eq!(page_of(&text, "price in ten", Some(1)), Some(2));
    assert_eq!(page_of(&text, "price in ten", Some(99)), Some(2));
    assert_eq!(page_of(&text, "Buyer pays the price in ten", None), Some(1));
    assert_eq!(
        page_of(&text, "Buyer pays the price in ten", Some(2)),
        Some(1)
    );
    assert_eq!(page_of(&text, "ten instalments", Some(3)), Some(2));
    assert_eq!(page_of(&text, "Page 2 of 3", None), Some(2));
    // Only a header or a footer may be left out.
    let text = pages(&["The Buyer pays\nnot more than", "ten euros"]);
    assert_eq!(page_of(&text, "more than ten euros", None), Some(1));
    assert_eq!(page_of(&text, "The Buyer pays ten euros", None), None);
}

#[test]
fn a_wrong_quote_is_told_what_is_there() {
    let text = pages(&[
        "Parties and dates.",
        "The Buyer shall pay a price\nof EUR 4,000 on completion.",
    ]);
    let near = |quote: &str| closest(&text, quote).map(|(place, words)| (place.page, words));
    assert_eq!(
        near("the buyer will pay a price of EUR 5,000"),
        Some((2, "The Buyer shall pay a price of EUR 4,000".into()))
    );
    assert_eq!(near("governed by the laws of Spain"), None);
    assert_eq!(near("..."), None);
}
