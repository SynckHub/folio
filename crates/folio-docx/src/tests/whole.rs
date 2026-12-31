//! What a Word file can hold beside its text, there and back.

use folio_format::{Cover, Fields, OwnPages};
use folio_package::{Author, AuthorSpan};

use super::*;
use crate::export_documents;

fn there_and_back(source: &str, fields: &'static str) -> (String, crate::Import) {
    let resources = TestResources::new(&[("assets/image1.png", PNG)], fields);
    let exported = export(&parse(source), &resources).unwrap();
    assert!(exported.losses.is_empty(), "{:?}", exported.losses);
    difficult::ooxml::validate(&exported.bytes);
    let mut archive = zip::ZipArchive::new(io::Cursor::new(&exported.bytes)).unwrap();
    let mut body = String::new();
    let mut document = archive.by_name("word/document.xml").unwrap();
    io::Read::read_to_string(&mut document, &mut body).unwrap();
    let imported = import(&exported.bytes).unwrap();
    assert!(
        imported.losses.is_empty(),
        "{source}\n{:?}",
        imported.losses
    );
    (body, imported)
}

#[test]
fn what_stands_on_the_page_comes_back_as_it_was() {
    let mut errors = Vec::new();
    for source in [
        // A letterhead with a logo, a line under it and a table at the foot.
        "[header] {pages=first}\n  ![Logo](assets/image1.png){box=3x1.2} \tAlder & Co {bottom=\"medium accent\" tabs=\"16 right\"}\n\
         [footer]\n  | Page {{page}} {lines=none} | Company 1234567 {align=right} |\nDear Ms Smith,\n",
        // Pages with an even number have their own.
        "[header]\n  Agreement\n[header] {pages=even}\n  Alder & Co {align=right}\nOne\n",
        // A box and a line beside the text, and a picture behind it.
        "[text] {at=1,2 box=6x3 fill=#eeeeee fade=\"blue right\"}\n  Reply by *30 June*\n  | a | b |\n\
         [line] {at=0,5 to=10,5 border=\"1 accent\"}\n![Mark](assets/image1.png) {at=2,2 box=4x4 layer=-1}\nBeside it.\n",
        // Lines in a box, with whatever a document can have.
        "Before\n::: box {fill=#fff4e3 border=\"1 accent\" padding=6,12}\n**First**\n- Item\n  - Deeper\n\n| a | b |\n:::\nAfter\n\n\
         ::: box\n#. Clause\n| a | b |\n\nEnd\n:::\n- Item\n  ::: box {fill=#eeeeee padding=0}\n  In the item\n  :::\n- Next\n",
        // Lines with a look of their own.
        "Shaded {fill=#fff2cc border=\"1 accent\"}\nSet out {above=12 below=3 line-spacing=1.5 indent=1,0.5 first-line=-0.5}\n\
         Name\tAmount {tabs=\"4 center, 12 right dots\"}\n[SMALL]{caps=small} [dark]{color=#ffffff font=Futura fill=black}\n",
        // A table with its own lines, a header without its tint and joined cells.
        "|= Item {lines=\"rows 0.5 #999999\" padding=4,8} |= Price {align=right} |\n| A {vertical=middle} | 1 | {height=1.5}\n\
         | Both {fill=#dddddd} |< |\n\n|= Plain {fill=none} |= Tinted |\n| One | Two {fill=accent bottom=\"double red\"} |\n",
    ] {
        let (_, imported) = there_and_back(source, r#"{"footer": "none"}"#);
        if imported.source() != source {
            errors.push(format!("{source}\n-- came back as\n{}", imported.source()));
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n\n"));
}

/// A folio of several documents, each with its own pages.
struct Package {
    fields: Fields,
    covers: usize,
}

impl Resources for Package {
    fn asset(&self, _: &str) -> io::Result<Vec<u8>> {
        Err(io::ErrorKind::NotFound.into())
    }

    fn fields(&self) -> Option<&Fields> {
        Some(&self.fields)
    }

    fn pages(&self, file: Option<&str>) -> OwnPages {
        let is_wide = file == Some("wide");
        OwnPages {
            paper: folio_format::Paper::read("a3", None).filter(|_| is_wide),
            margins: folio_format::Margins::read("2 cm", None).filter(|_| is_wide),
            landscape: is_wide,
            columns: match file {
                Some("2") => folio_format::Columns::Two,
                _ => folio_format::Columns::One,
            },
            notes: match file {
                Some("4") => folio_format::NotePlace::End,
                _ => folio_format::NotePlace::Page,
            },
        }
    }

    fn cover(&self, file: Option<&str>) -> Option<Cover> {
        let is_cover =
            file.is_some_and(|file| file.parse().is_ok_and(|at: usize| at < self.covers));
        is_cover.then_some(Cover::Middle)
    }
}

#[test]
fn the_languages_of_a_folio_go_to_word_and_back() {
    let source = "The price is payable at the closing of the sale\n\
                  El precio se pagará al cierre de la compraventa {language=es-ES}\n\
                  In [force majeure]{language=fr} [Zubr]{language=none} pays\n\n\
                  | Price | [Precio]{language=es-ES} |\n| --- | --- |\n| One | Two |\n";
    let (body, back) = there_and_back(source, r#"{"language": "en-GB"}"#);
    assert_eq!(back.source(), source);
    assert_eq!(back.fields.language(), Some("en-GB"));
    assert_eq!(body.matches(r#"<w:lang w:val="es-ES"/>"#).count(), 2);
    assert_eq!(body.matches("<w:noProof/>").count(), 1);
    // A folio that does not say its language does not get one there.
    let (_, back) = there_and_back("The price is payable\n", "{}");
    assert_eq!(back.fields.language(), None);
    // Nor does the one that a passage has.
    let (_, back) = there_and_back(source, "{}");
    assert_eq!(back.source(), source);
    assert_eq!(back.fields.language(), None);
}

#[test]
fn the_documents_of_a_folio_are_one_word_file_and_come_back() {
    let texts = [
        "# Agreement\nBetween us\n",
        "[contents]\n",
        "[header]\n  Alder & Co\n[header] {pages=first}\n  **Alder**\n#. Sale {#sale}\nText[footnote: Below]\n[page break]\n#. Price\n",
        "| Item | Price |\n",
        "# Schedule\nSee [](#sale)[footnote: At the **end** \\ of it].\n#. More\n",
        "[header]\n  Annex\n[footer]\n# Annex\nEnd\n",
    ];
    let files = ["0", "1", "2", "wide", "4", "5"];
    let parsed = texts.map(parse);
    let documents: Vec<_> = files.map(Some).into_iter().zip(&parsed).collect();
    let resources = Package {
        fields: Fields::from_json(br#"{"footer": "Page {{page}}"}"#).unwrap(),
        covers: 2,
    };
    let exported = export_documents(&documents, &resources).unwrap();
    assert!(exported.losses.is_empty(), "{:?}", exported.losses);
    difficult::ooxml::validate(&exported.bytes);
    let imported = import(&exported.bytes).unwrap();
    assert!(imported.losses.is_empty(), "{:?}", imported.losses);
    assert_eq!(imported.texts().collect::<Vec<_>>(), texts);
    for (document, file) in imported.documents.iter().zip(files) {
        assert_eq!(document.pages, resources.pages(Some(file)), "{file}");
        assert_eq!(document.cover, resources.cover(Some(file)), "{file}");
    }
    let names = crate::DocumentNames {
        cover: "Cover",
        contents: "Contents",
        other: &|number| format!("Document {number}"),
    };
    assert_eq!(
        imported.names(&names),
        [
            "Cover",
            "Cover (2)",
            "Sale",
            "Document 4",
            "Schedule",
            "Annex"
        ]
    );
}

#[test]
fn each_document_is_compared_with_itself_before_the_tracked_changes() {
    let before = [parse("# Sale\nOne\n"), parse("# Annex\nTwo\n")];
    let after = [
        parse("# Sale\nOne of them\n"),
        parse("# Annex\nThree of them\n"),
    ];
    let files = |texts: &'static str| texts.split(' ').map(Some);
    let old: Vec<_> = files("0 1").zip(&before).collect();
    let new: Vec<_> = files("0 1").zip(&after).collect();
    let span = |range, name, time: &str| AuthorSpan {
        range,
        author: Author::new(name, time.parse().unwrap()).unwrap(),
    };
    let [ana, ben] = [
        ("Ana", "2026-11-28T10:00:00Z"),
        ("Ben & Co", "2026-11-29T11:30:00Z"),
    ];
    let added = [
        vec![span(10..13, ana.0, ana.1), span(13..18, ben.0, ben.1)],
        vec![span(13..21, ben.0, ben.1)],
    ];
    let removed = [Vec::new(), vec![span(8..11, ana.0, ana.1)]];
    let word = crate::export_redline(
        &new,
        &super::EMPTY,
        &[],
        &crate::Original {
            documents: &old,
            resources: &super::EMPTY,
            added: &added,
            removed: &removed,
            author: "Dana Lee",
            date: "2026-12-01T09:00:00Z",
        },
    )
    .unwrap();
    let folder = tempfile::tempdir().unwrap();
    let names = crate::DocumentNames {
        cover: "Cover",
        contents: "Contents",
        other: &|number| format!("Document {number}"),
    };
    let imported = import(&word.bytes).unwrap();
    let path = folder.path().join("Returned.folio");
    let folio = imported.create(&path, &names, "Changes").unwrap();
    let tracked = folio.tracked().unwrap().unwrap();
    let now = folio.documents().iter();
    let texts = now.map(|own| {
        let earlier = tracked.document_text(own.id()).unwrap().unwrap();
        (
            own.name(),
            folio.document_text(own.file()).unwrap(),
            earlier,
        )
    });
    let expected = [("Sale", 0), ("Annex", 1)].map(|(name, at)| {
        let text = |own: &[Document]| own[at].source().to_owned();
        (name, text(&after), text(&before))
    });
    assert_eq!(texts.collect::<Vec<_>>(), expected);

    // Who made each change comes back too, and only this person for the rest.
    let rest = |range| span(range, "Dana Lee", "2026-12-01T09:00:00Z");
    let mut added = added;
    added[1].insert(0, rest(8..13));
    for (at, own) in folio.documents().iter().enumerate() {
        let names = folio.change_authors(own.id()).unwrap().unwrap();
        assert_eq!(names.added(), added[at], "{at}");
        assert_eq!(names.removed(), removed[at], "{at}");
    }
}

#[test]
fn sections_of_word_with_the_same_pages_are_one_document() {
    let section = |kind: &str, pages: &str| {
        format!(
            r#"<w:p><w:pPr><w:sectPr>{kind}<w:pgSz w:w="11906" w:h="16838"/>{pages}</w:sectPr></w:pPr></w:p>"#
        )
    };
    let narrow = r#"<w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720"/>"#;
    let text = |text: &str| format!("<w:p>{}</w:p>", run(text));
    let next = r#"<w:type w:val="nextPage"/>"#;
    let here = r#"<w:type w:val="continuous"/>"#;
    let page = r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#;
    let body = [
        text("One"),
        section("", ""),
        text("Two"),
        section(next, ""),
        // Its margins are there from the next page on.
        text("Three"),
        page.to_owned(),
        text("Four"),
        section(here, narrow),
        text("Five"),
        format!(r#"<w:sectPr>{next}<w:pgSz w:w="11906" w:h="16838"/></w:sectPr>"#),
    ]
    .concat();
    let imported = import(&word(&body, "", &[])).unwrap();
    let texts: Vec<_> = imported.texts().map(str::trim_end).collect();
    assert_eq!(texts, ["One\n\n[page break]\nTwo\n\nThree", "Four", "Five"]);
    let own = imported
        .documents
        .iter()
        .map(|own| own.pages.margins.is_some());
    assert_eq!(own.collect::<Vec<_>>(), [false, true, false]);
    assert!(imported.losses.is_empty(), "{:?}", imported.losses);
}

#[test]
fn a_number_stays_when_its_heading_is_in_another_document() {
    let numbering = part(
        "numbering",
        r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl><w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1.%2"/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#,
    );
    let heading = |level: usize, text: &str| {
        let own = level + 1;
        format!(
            r#"<w:p><w:pPr><w:pStyle w:val="Heading{own}"/><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="1"/></w:numPr></w:pPr>{}</w:p>"#,
            run(text)
        )
    };
    let narrow = r#"<w:p><w:pPr><w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720"/></w:sectPr></w:pPr></w:p>"#;
    let body = [
        heading(0, "One"),
        heading(0, "Two"),
        heading(1, "First"),
        narrow.to_owned(),
        heading(1, "Second"),
        heading(0, "Three"),
        heading(1, "Last"),
        r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr>"#.to_owned(),
    ]
    .concat();
    let relationship = rel("numbering", "numbering", "numbering.xml", "");
    let parts: [(&str, &[u8]); 1] = [("word/numbering.xml", numbering.as_bytes())];
    let imported = import(&word(&body, &relationship, &parts)).unwrap();
    let texts: Vec<_> = imported.texts().map(str::trim_end).collect();
    assert_eq!(
        texts,
        [
            "# #. One\n# #. Two\n## #. First",
            "## 2.2 Second\n# #. Three {start=3}\n## #. Last"
        ]
    );
}

#[test]
fn numbers_that_count_are_lists_of_word() {
    let source =
        "#. One {#one}\n   #. Below\n   #. Below\n#. {start=7} Seven\nSee [](#one).\n#. Eight\n";
    let (body, imported) = there_and_back(source, "{}");
    assert_eq!(body.matches("<w:numPr>").count(), 5, "{body}");
    assert!(body.contains("REF one"), "{body}");
    let numbers = |source: &str| -> Vec<String> {
        let document = parse(source);
        let numbers = document.clause_numbers(&NumberingStyle::default());
        numbers
            .into_iter()
            .map(|own| own.display.into_owned())
            .collect()
    };
    assert_eq!(
        numbers(imported.source()),
        numbers(source),
        "{}",
        imported.source()
    );
}

#[test]
fn lines_that_repeat_are_written_out_for_each_record() {
    struct Sellers;
    impl Resources for Sellers {
        fn asset(&self, _path: &str) -> io::Result<Vec<u8>> {
            Err(io::ErrorKind::NotFound.into())
        }

        fn records(&self, from: &str) -> Option<folio_format::Records> {
            let row = |text: &str| vec![text.to_owned()];
            (from == "Sellers").then(|| folio_format::Records {
                names: row("Name"),
                rows: vec![row("Ada"), row("Bo")],
            })
        }
    }
    let source = "|= Seller |\n::: for each seller in Sellers\n| [[seller.Name]] |\n:::\n\nEnd\n";
    let word = export(&parse(source), &Sellers).unwrap();
    let back = import(&word.bytes).unwrap().documents.remove(0).source;
    let words = |text: &str| back.matches(text).count();
    assert_eq!(
        (words("Ada"), words("Bo"), words(":::"), words("[[")),
        (1, 1, 0, 0),
        "{back}"
    );
    assert_eq!(
        parse(&back)
            .blocks()
            .filter(|b| b.kind() == Kind::Table)
            .count(),
        1
    );
}
