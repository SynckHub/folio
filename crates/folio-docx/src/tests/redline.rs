//! Accepting every change must give the new document, and rejecting every
//! change the original, as Word resolves them.

use super::*;
use crate::{Original, export_redline};
use folio_package::{Author, AuthorSpan, ChangeAuthors};
use std::fmt::Write as _;

const DATE: &str = "2026-12-19T09:30:00Z";

fn redline(old: &str, new: &str, before: &TestResources, after: &TestResources) -> Vec<u8> {
    redline_by(old, new, before, after, [&[], &[]])
}

fn redline_by(
    old: &str,
    new: &str,
    before: &TestResources,
    after: &TestResources,
    [removed, added]: [&[AuthorSpan]; 2],
) -> Vec<u8> {
    let (old, new) = (parse(old), parse(new));
    export_redline(
        &[(None, &new)],
        after,
        &[],
        &Original {
            documents: &[(None, &old)],
            resources: before,
            added: &[added.to_vec()],
            removed: &[removed.to_vec()],
            author: "Alex & Pat",
            date: DATE,
        },
    )
    .unwrap()
    .bytes
}

fn part_text(docx: &[u8], name: &str) -> Option<String> {
    let mut archive = zip::ZipArchive::new(io::Cursor::new(docx)).unwrap();
    let mut file = archive.by_name(name).ok()?;
    let mut text = String::new();
    io::Read::read_to_string(&mut file, &mut text).unwrap();
    Some(text)
}

type Xml<'a> = roxmltree::Node<'a, 'a>;

fn is(node: Xml<'_>, name: &str) -> bool {
    node.has_tag_name((WORD, name))
}

fn child<'a>(node: Xml<'a>, name: &str) -> Option<Xml<'a>> {
    node.children().find(|child| is(*child, name))
}

/// Resolve every tracked change, and join paragraphs whose mark goes.
fn resolve(xml: &str, accept: bool) -> String {
    let document = roxmltree::Document::parse(xml).unwrap();
    let mut out = String::new();
    let root = document.root_element();
    element(root, accept, &mut out);
    out
}

fn removed(node: Xml<'_>, accept: bool) -> bool {
    is(node, if accept { "del" } else { "ins" })
}

fn open(node: Xml<'_>, out: &mut String) {
    let text = &node.document().input_text()[node.range()];
    let end = node
        .first_child()
        .map_or(text.len(), |child| child.range().start - node.range().start);
    let tag = &text[..end];
    out.push_str(tag.strip_suffix("/>").unwrap_or(tag.trim_end_matches('>')));
    out.push('>');
}

fn name<'a>(node: Xml<'a>) -> &'a str {
    let text = &node.document().input_text()[node.range()];
    text[1..].split([' ', '>', '/']).next().unwrap()
}

fn properties(node: Xml<'_>, accept: bool, out: &mut String) {
    let change = node
        .children()
        .find(|child| child.tag_name().name().ends_with("PrChange"));
    let kept = match change {
        Some(change) if !accept => change.first_element_child().unwrap(),
        _ => node,
    };
    open(node, out);
    for child in kept
        .children()
        .filter(|child| Some(*child) != change && !(is(node, "pPr") && is(*child, "rPr")))
    {
        out.push_str(&child.document().input_text()[child.range()]);
    }
    write!(out, "</{}>", name(node)).unwrap();
}

fn element(node: Xml<'_>, accept: bool, out: &mut String) {
    if node.is_text() {
        write!(out, "{}", package::Escaped(node.text().unwrap())).unwrap();
        return;
    }
    if is(node, "pPr") || is(node, "rPr") {
        properties(node, accept, out);
        return;
    }
    if is(node, "ins") || is(node, "del") {
        if !removed(node, accept) {
            contents(node, accept, out);
        }
        return;
    }
    if is(node, "tr")
        && child(node, "trPr")
            .is_some_and(|props| props.children().any(|child| removed(child, accept)))
    {
        return;
    }
    if !node.has_children() {
        out.push_str(&node.document().input_text()[node.range()]);
        return;
    }
    let mut start = String::new();
    open(node, &mut start);
    let mut end = format!("</{}>", name(node));
    if is(node, "delText") {
        start = start.replace("delText", "t");
        end = end.replace("delText", "t");
    }
    let mut inside = String::new();
    contents(node, accept, &mut inside);
    if is(node, "hyperlink") && inside.is_empty() {
        return;
    }
    out.push_str(&start);
    out.push_str(&inside);
    out.push_str(&end);
}

fn contents(node: Xml<'_>, accept: bool, out: &mut String) {
    // The contents of a paragraph without a mark move into the next one.
    let mut carried = String::new();
    for child_node in node.children() {
        if !is(child_node, "p") {
            assert!(
                carried.is_empty() || !is(child_node, "tbl"),
                "text before a table lost its mark"
            );
            element(child_node, accept, out);
            continue;
        }
        let mut body = String::new();
        for inline in child_node.children().filter(|inline| !is(*inline, "pPr")) {
            element(inline, accept, &mut body);
        }
        let props = child(child_node, "pPr");
        let mark = props.and_then(|props| child(props, "rPr"));
        carried.push_str(&body);
        if mark.is_some_and(|mark| mark.children().any(|child| removed(child, accept))) {
            continue;
        }
        out.push_str("<w:p>");
        if let Some(props) = props {
            properties(props, accept, out);
        }
        out.push_str(&std::mem::take(&mut carried));
        out.push_str("</w:p>");
    }
    assert_eq!(carried, "", "the last paragraph lost its mark");
}

/// Text with its formatting, one line per paragraph.
fn outline(xml: &str) -> Vec<String> {
    let document = roxmltree::Document::parse(xml).unwrap();
    let mut lines: Vec<_> = document
        .descendants()
        .filter(|node| is(*node, "p"))
        .map(|paragraph| {
            let mut line = String::new();
            if let Some(props) = child(paragraph, "pPr") {
                for prop in props.children().filter(|prop| !is(*prop, "keepNext")) {
                    line.push_str(&xml[prop.range()]);
                }
            }
            line.push('¶');
            let mut style = None;
            for run in paragraph.descendants().filter(|node| is(*node, "r")) {
                let props = child(run, "rPr").map_or(String::new(), |props| {
                    props.children().map(|prop| &xml[prop.range()]).collect()
                });
                for piece in run.children().filter(|piece| !is(*piece, "rPr")) {
                    if style.as_ref() != Some(&props) {
                        write!(line, "{{{props}}}").unwrap();
                        style = Some(props.clone());
                    }
                    match piece.tag_name().name() {
                        "t" => line.push_str(piece.text().unwrap_or_default()),
                        "drawing" | "footnoteReference" => line.push_str(piece.tag_name().name()),
                        _ => line.push_str(&xml[piece.range()]),
                    }
                }
            }
            line
        })
        .collect();
    // What follows a last table so that Word has a line there is no text.
    lines.pop_if(|line| *line == format!("{}¶", crate::export::SECTION_SPACING));
    lines
}

fn check(old: &str, new: &str, before: &TestResources, after: &TestResources) -> String {
    let word = redline(old, new, before, after);
    let body = part_text(&word, "word/document.xml").unwrap();
    for (accept, source, resources) in [(true, new, after), (false, old, before)] {
        // The numbers of a redline are text, so the same version twice is what it is made of.
        let clean = redline(source, source, resources, resources);
        let expected = part_text(&clean, "word/document.xml").unwrap();
        assert_eq!(
            outline(&resolve(&body, accept)),
            outline(&expected),
            "accept: {accept}\nold: {old:?}\nnew: {new:?}\n{body}"
        );
        let notes = |docx: &[u8], resolved: bool| -> Vec<String> {
            let Some(notes) = part_text(docx, "word/footnotes.xml") else {
                return Vec::new();
            };
            let notes = if resolved {
                resolve(&notes, accept)
            } else {
                notes
            };
            let document = if resolved {
                resolve(&body, accept)
            } else {
                part_text(docx, "word/document.xml").unwrap()
            };
            let document = roxmltree::Document::parse(&document).unwrap();
            let parsed = roxmltree::Document::parse(&notes).unwrap();
            // In the order Word numbers them, whatever their identifiers.
            document
                .descendants()
                .filter(|node| is(*node, "footnoteReference"))
                .map(|reference| {
                    let id = reference.attribute((WORD, "id"));
                    let note = parsed
                        .descendants()
                        .find(|node| is(*node, "footnote") && node.attribute((WORD, "id")) == id)
                        .expect("every reference has a note");
                    note.descendants()
                        .filter(|node| is(*node, "t"))
                        .filter_map(|node| node.text())
                        .collect()
                })
                .collect()
        };
        assert_eq!(notes(&word, true), notes(&clean, false), "accept: {accept}");
    }
    let imported = import(&word).unwrap();
    let clean = import(&export(&parse(new), after).unwrap().bytes).unwrap();
    assert_eq!(
        imported.source(),
        clean.source(),
        "old: {old:?}\nnew: {new:?}"
    );

    // The same file also gives back the version before the changes.
    let original = import(&export(&parse(old), before).unwrap().bytes).unwrap();
    let pictured = |source: &str, assets: &[(String, Vec<u8>)]| {
        assets
            .iter()
            .fold(source.to_owned(), |source, (path, bytes)| {
                source.replace(path, &format!("{bytes:?}"))
            })
    };
    let (source, assets) = match &imported.earlier {
        Some(earlier) => {
            assert_eq!(earlier.fields, original.fields);
            assert_eq!(earlier.authors, ["Alex & Pat"]);
            (&earlier.source(), &earlier.assets)
        }
        None => (&imported.source(), &imported.assets),
    };
    assert_eq!(
        pictured(source, assets),
        pictured(original.source(), &original.assets),
        "old: {old:?}\nnew: {new:?}\n{body}"
    );
    check_names(old, new, before, after, &body);
    body
}

/// Names divide the changes among several people, and change nothing else.
fn check_names(old: &str, new: &str, before: &TestResources, after: &TestResources, without: &str) {
    let author = |name| Author::new(name, DATE.parse().unwrap()).unwrap();
    let mut names = ChangeAuthors::new(old, old);
    names.follow(old, &mut old.to_owned(), new, Some(&author("Ana")));
    let mut spans = [names.removed(), names.added()];
    for span in spans
        .iter_mut()
        .flat_map(|spans| spans.iter_mut().step_by(2))
    {
        span.author = author("Ben");
    }
    let word = redline_by(old, new, before, after, [&spans[0], &spans[1]]);
    let body = part_text(&word, "word/document.xml").unwrap();
    for accept in [true, false] {
        assert_eq!(
            outline(&resolve(&body, accept)),
            outline(&resolve(without, accept)),
            "old: {old:?}\nnew: {new:?}\n{body}"
        );
    }
    let notes = part_text(&word, "word/footnotes.xml").unwrap_or_default();
    for xml in [&body, &notes] {
        assert!(!xml.contains("w:by="), "{xml}");
    }
}

fn check_text(old: &str, new: &str) -> String {
    check(old, new, &EMPTY, &EMPTY)
}

#[test]
fn a_redline_marks_only_the_words_that_changed() {
    let body = check_text(
        "The Buyer shall pay **£50** within 30 days.\n",
        "The Buyer shall pay **£75** within 30 days of Completion.\n",
    );
    let attributes = |id| format!(r#" w:id="{id}" w:author="Alex &amp; Pat" w:date="{DATE}""#);
    for expected in [
        format!(
            r#"<w:del{}><w:r><w:rPr><w:b/></w:rPr><w:delText xml:space="preserve">50</w:delText></w:r></w:del>"#,
            attributes(1)
        ),
        format!(
            r#"<w:ins{}><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">75</w:t></w:r></w:ins>"#,
            attributes(2)
        ),
        format!(
            r#"<w:ins{}><w:r><w:t xml:space="preserve"> of Completion</w:t></w:r></w:ins>"#,
            attributes(3)
        ),
    ] {
        assert!(body.contains(&expected), "{expected}\n{body}");
    }
    assert_eq!(
        body.matches("<w:ins").count() + body.matches("<w:del ").count(),
        3
    );
}

#[test]
fn an_unchanged_document_has_no_changes_and_tracks_replies() {
    let source = "# Title\n\nOne **bold** line.\n\n|= A |= B |\n| 1 | 2 |\n";
    let word = redline(source, source, &EMPTY, &EMPTY);
    let clean = export(&parse(source), &EMPTY).unwrap().bytes;
    assert_eq!(
        outline(&part_text(&word, "word/document.xml").unwrap()),
        outline(&part_text(&clean, "word/document.xml").unwrap())
    );
    assert!(
        !part_text(&word, "word/document.xml")
            .unwrap()
            .contains("w:author")
    );
    assert!(
        part_text(&word, "word/settings.xml")
            .unwrap()
            .contains("<w:trackRevisions/>")
    );
    assert!(
        !part_text(&clean, "word/settings.xml")
            .unwrap()
            .contains("trackRevisions")
    );
}

#[test]
fn the_lines_in_a_box_are_marked_one_by_one() {
    let old = "One\n::: box {fill=#eeeeee}\nThe seller pays the costs\n- Item\n:::\nEnd\n";
    let new = "One\n::: box {fill=#eeeeee}\nThe buyer pays the costs\n- Item\nMore\n:::\nEnd\n";
    check_text(old, new);
    let resources = TestResources::new(&[], "{}");
    let docx = redline(old, new, &resources, &resources);
    let xml = part_text(&docx, "word/document.xml").unwrap();
    assert_eq!(xml.matches("<w:tbl>").count(), 1);
    assert!(
        xml.contains(">seller<") && xml.contains(">buyer<") && !xml.contains("<w:delText>pays")
    );
    // One that is new, and one that is gone.
    let without = "One\nEnd\n";
    check_text(without, new);
    check_text(old, without);
}

#[test]
fn every_kind_of_change_can_be_accepted_or_rejected() {
    for (old, new) in [
        ("One.\nTwo.\nThree.\n", "One.\nThree.\n"),
        ("One.\nThree.\n", "One.\nTwo.\nThree.\n"),
        ("One.\n", "One.\nTwo.\nThree {align=center}\n"),
        ("One.\nTwo.\nThree {align=center}\n", "One.\n"),
        ("One {align=center}\n", "One\n\nTwo words here.\n"),
        ("Alpha beta gamma.\n", "Nothing in common whatsoever!\n"),
        (
            "One.\nOld ending here.\n",
            "One.\nFresh and different finish.\nAnd more.\n",
        ),
        ("# Heading\nText.\n", "## Heading\nText.\n"),
        ("A plain word.\n", "A **plain** word.\n"),
        (
            "See [the site](https://a.example).\n",
            "See [the site](https://b.example) now.\n",
        ),
        (
            "#. First\n#. Second\n#. Third\n",
            "#. First\n#. Added clause\n#. Second\n#. Third\n",
        ),
        ("- one\n- two\n", "- one\n  - inner\n- two\n"),
        ("One.\n\n[page break]\n\nTwo.\n", "One.\n\nTwo.\n"),
        (
            "|= A |= B |\n| 1 | 2 |\n| 3 | 4 |\n",
            "|= A |= B |\n| 1 | 5 |\n| 9 | 9 |\n| 3 | 4 |\n",
        ),
        (
            "|= A |= B |\n| 1 | 2 |\n",
            "|= A |= B |= C |\n| 1 | 2 | 3 |\n",
        ),
        ("Text.\n\n|= A |\n| 1 |\n\nEnd.\n", "Text.\n\nEnd.\n"),
        ("Text.\n\nEnd.\n", "Text.\n\n|= A |\n| 1 |\n\nEnd.\n"),
        (
            "A note.[footnote: Old text here.]\n",
            "A note.[footnote: New text here. \\ And more.]\n",
        ),
        ("A note.[footnote: Old text here.]\n", "A note.\n"),
        ("A note.\n", "A note.[footnote: Text.]\n"),
        (
            "One[footnote: First.] and two[footnote: Second.].\n",
            "One and two[footnote: Second.].\n",
        ),
        ("One.\nTwo.\n", "| cell |\nTwo.\n"),
        ("```\none\ntwo\n```\n", "```\none\nthree\ntwo\n```\n"),
        ("```\none\ntwo\n```\nEnd.\n", "```\none\n```\nEnd.\n"),
        ("```\none\ntwo\n```\nEnd.\n", "```\ntwo\n```\nEnd.\n"),
        ("", "One.\n"),
        ("Same.\n", "Same.\r\n"),
    ] {
        check_text(old, new);
        check_text(new, old);
    }
}

#[test]
fn changed_fields_and_pictures_are_changes_too() {
    static OTHER: std::sync::LazyLock<Vec<u8>> = std::sync::LazyLock::new(|| {
        let mut png = io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(3, 2)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        png.into_inner()
    });
    let before = TestResources::new(&[("assets/plan.png", PNG)], r#"{"price": "£50"}"#);
    let assets: &'static [(&str, &[u8])] =
        Box::leak(Box::new([("assets/plan.png", OTHER.as_slice())]));
    let after = TestResources::new(assets, r#"{"price": "£75"}"#);
    let source = "Pay {{price}} today.\n\n![Plan](assets/plan.png)\n\nEnd.\n";
    let body = check(source, source, &before, &after);
    assert!(
        body.contains("<w:delText xml:space=\"preserve\">50</w:delText>"),
        "{body}"
    );
    assert_eq!(body.matches("<w:drawing>").count(), 2);
    let unchanged = check(source, source, &before, &before);
    assert!(!unchanged.contains("w:author"));
    assert_eq!(unchanged.matches("<w:drawing>").count(), 1);
}

#[test]
fn comments_stay_on_the_current_text() {
    use folio_package::{Comment, CommentAnchor, CommentThread};

    let new = "The price is £75 today.\n";
    let start = new.find("£75").unwrap();
    let mut thread = CommentThread::new(
        CommentAnchor::at(new, start..start + "£75".len()).unwrap(),
        Comment::new("Alex".into(), "Agreed?".into()).unwrap(),
    )
    .unwrap();
    thread.shared = true;
    let word = export_redline(
        &[(None, &parse(new))],
        &EMPTY,
        &[vec![thread]],
        &Original {
            documents: &[(None, &parse("The price is £50 today.\n"))],
            resources: &EMPTY,
            added: &[],
            removed: &[],
            author: "Alex",
            date: DATE,
        },
    )
    .unwrap();
    let returned = import(&word.bytes).unwrap();
    assert_eq!(returned.source(), new);
    assert_eq!(returned.comments()[0].anchor.quote, "£75");
}

proptest! {
    #[test]
    fn random_edits_can_be_accepted_or_rejected(
        lines in proptest::collection::vec(0_usize..14, 1..12),
        edits in proptest::collection::vec((0_usize..12, 0_usize..14, 0_u8..4), 0..6),
    ) {
        const LINES: [&str; 14] = [
            "The Seller shall sell the Shares.",
            "The Buyer shall buy the **Shares** on Completion.",
            "# Interpretation",
            "#. Notices must be in writing.",
            "#. This clause survives termination.",
            "- a bullet",
            "",
            "[page break]",
            "Centred text {align=center}",
            "| cell | other |",
            "| cell | changed |",
            "See [here](https://example.com) and _there_.",
            "> quoted words",
            "1.2 A literal clause number.",
        ];
        let mut new = lines.clone();
        for (at, line, kind) in edits {
            let at = at % (new.len() + 1);
            match kind {
                0 => new.insert(at, line),
                1 if at < new.len() && new.len() > 1 => { new.remove(at); }
                _ if at < new.len() => new[at] = line,
                _ => {}
            }
        }
        let source = |lines: &[usize]| -> String {
            lines.iter().map(|&line| format!("{}\n", LINES[line])).collect()
        };
        check_text(&source(&lines), &source(&new));
    }
}

#[test]
#[ignore = "release benchmark on a generated 300-page agreement"]
fn agreement_redline() {
    let text = |edited: bool| {
        let mut source = String::new();
        for page in 1..=300 {
            writeln!(source, "# Schedule {page}\n\n1. Completion terms").unwrap();
            for clause in 0..7 {
                let who = if edited && (page * 7 + clause) % 20 == 0 {
                    "independent"
                } else {
                    "designated"
                };
                writeln!(
                    source,
                    "   #. The parties shall preserve all material records and deliver them \
                     to the {who} representative promptly after written notice. Each party \
                     shall ensure its officers comply with the applicable confidentiality \
                     obligations and shall make any further assurances reasonably necessary \
                     to give effect to this agreement, subject to schedule {page}."
                )
                .unwrap();
            }
            source.push_str("\n|= Party |= Payment |\n| Buyer | On completion |\n\n");
        }
        source
    };
    let (old, new) = (text(false), text(true));
    let resources = TestResources::new(&[], "{}");
    let mut samples: Vec<_> = (0..11)
        .map(|_| {
            let start = std::time::Instant::now();
            std::hint::black_box(redline(&old, &new, &resources, &resources));
            start.elapsed()
        })
        .collect();
    samples.sort();
    let start = std::time::Instant::now();
    std::hint::black_box(export(&parse(&new), &resources).unwrap());
    println!(
        "redline median {:?}, worst {:?}; clean {:?}",
        samples[5],
        samples[10],
        start.elapsed()
    );
}

/// A folio whose documents are upright, or sideways where the name says so.
struct Pages;

impl Resources for Pages {
    fn asset(&self, _: &str) -> io::Result<Vec<u8>> {
        Err(io::ErrorKind::NotFound.into())
    }

    fn pages(&self, file: Option<&str>) -> folio_format::OwnPages {
        folio_format::OwnPages {
            landscape: file.is_some_and(|file| file.starts_with("wide")),
            ..Default::default()
        }
    }
}

/// The width and height of each section, whether Word calls it landscape, and
/// the text of its header.
fn sections(docx: &[u8]) -> Vec<(u32, u32, bool, String)> {
    let text = part_text(docx, "word/document.xml").unwrap();
    let rels = part_text(docx, "word/_rels/document.xml.rels").unwrap();
    let rels = roxmltree::Document::parse(&rels).unwrap();
    let xml = roxmltree::Document::parse(&text).unwrap();
    let number = |node: Xml<'_>, name| node.attribute((WORD, name)).unwrap().parse().unwrap();
    xml.descendants()
        .filter(|node| is(*node, "sectPr"))
        .map(|section| {
            let child = |name| section.children().find(|node| is(*node, name)).unwrap();
            let size = child("pgSz");
            let footer = child("footerReference")
                .attribute((OFFICE_REL, "id"))
                .unwrap();
            let target = rels
                .descendants()
                .find(|node| node.attribute("Id") == Some(footer))
                .and_then(|node| node.attribute("Target"))
                .unwrap();
            assert!(part_text(docx, &format!("word/{target}")).is_some());
            (
                number(size, "w"),
                number(size, "h"),
                size.attribute((WORD, "orient")) == Some("landscape"),
                target.to_owned(),
            )
        })
        .collect()
}

#[test]
fn a_sideways_document_is_a_section_of_its_own() {
    let (agreement, prices, end) = (parse("Agreement"), parse("| Item | £ |"), parse("Signed"));
    let documents = [
        (Some("text.fdoc"), &agreement),
        (Some("wide.fdoc"), &prices),
        (Some("wide-2.fdoc"), &prices),
        (Some("end.fdoc"), &end),
    ];
    let upright = (11_906, 16_838, false, "footer1.xml".to_owned());
    let sideways = (16_838, 11_906, true, "footer1.xml".to_owned());
    let expected = [upright.clone(), sideways.clone(), sideways, upright.clone()];
    let word = crate::export_documents(&documents, &Pages).unwrap();
    difficult::ooxml::validate(&word.bytes);
    assert_eq!(sections(&word.bytes), expected);
    let xml = part_text(&word.bytes, "word/document.xml").unwrap();
    // A section starts a page itself.
    assert!(!xml.contains(r#"w:type="page""#));

    // Tracked changes keep the sections of the current version.
    let before = parse("Agreement before");
    let changed = export_redline(
        &documents,
        &Pages,
        &[],
        &Original {
            documents: &[(Some("text.fdoc"), &before), (Some("end.fdoc"), &end)],
            resources: &Pages,
            added: &[],
            removed: &[],
            author: "Ana",
            date: DATE,
        },
    )
    .unwrap();
    assert_eq!(sections(&changed.bytes), expected);

    // The other way round, only the page breaks stay as deleted.
    let changed = export_redline(
        &[(Some("text.fdoc"), &agreement), (Some("end.fdoc"), &end)],
        &Pages,
        &[],
        &Original {
            documents: &documents,
            resources: &Pages,
            added: &[],
            removed: &[],
            author: "Ana",
            date: DATE,
        },
    )
    .unwrap();
    assert_eq!(sections(&changed.bytes), [upright.clone(), upright]);
}

#[test]
fn a_sideways_word_document_stays_sideways() {
    let document = parse("| Item | £ |");
    let sideways = [(Some("wide.fdoc"), &document)];
    let word = crate::export_documents(&sideways, &Pages).unwrap();
    let back = import(&word.bytes).unwrap();
    assert!(back.documents[0].pages.landscape);
    assert_eq!(back.losses.len(), 0, "{:?}", back.losses);
    let upright = parse("Agreement");
    let mixed = [
        (Some("text.fdoc"), &upright),
        (Some("wide.fdoc"), &document),
    ];
    let back = import(&crate::export_documents(&mixed, &Pages).unwrap().bytes).unwrap();
    assert!(back.losses.is_empty(), "{:?}", back.losses);
    let pages = back.documents.iter().map(|own| own.pages.landscape);
    assert_eq!(pages.collect::<Vec<_>>(), [false, true]);
}
