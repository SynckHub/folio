use super::{apply, sel};
use folio_format::commands::{
    InlineStyle, Selection, ToggleState, footnote_place, inline_state, insert_link, set_footnote,
    toggle_inline,
};
use folio_format::{Document, Kind, Run, RunKind, parse, parse_note};
use proptest::prelude::*;

/// `source` with a caret at `¦`, or a selection between `‹` and `›`.
fn marked(source: &str) -> (Document, Selection) {
    if let Some(at) = source.find('¦') {
        return (parse(&source.replace('¦', "")), sel(at, at));
    }
    let start = source.find('‹').unwrap();
    let end = source.find('›').unwrap() - '‹'.len_utf8();
    (parse(&source.replace(['‹', '›'], "")), sel(start, end))
}

fn write(source: &str, lines: &str) -> Option<String> {
    let (doc, selection) = marked(source);
    let place = footnote_place(&doc, selection)?;
    let ((range, text), _) = set_footnote(&doc, place, lines);
    let mut result = doc.source().to_owned();
    result.replace_range(range, &text);
    Some(result)
}

#[test]
fn a_footnote_is_written_where_the_caret_is() {
    for (source, lines, expected) in [
        ("One.¦ Two.\n", "Note", "One.[footnote: Note] Two.\n"),
        ("‹One.› Two.\n", "Note", "One.[footnote: Note] Two.\n"),
        ("¦\n", "Note", "[footnote: Note]\n"),
        ("¦", "Note", "[footnote: Note]"),
        ("# Title¦ {#x}\n", "Note", "# Title[footnote: Note] {#x}\n"),
        ("# Title {#x}¦\n", "Note", "# Title[footnote: Note] {#x}\n"),
        ("**One¦**\n", "Note", "**One[footnote: Note]**\n"),
        (
            "[a li¦nk](#x) b\n",
            "Note",
            "[a link](#x)[footnote: Note] b\n",
        ),
        ("`co¦de` b\n", "Note", "`code`[footnote: Note] b\n"),
        ("|= A¦ | B |\n", "a | b", "|= A[footnote: a \\| b] | B |\n"),
        ("A¦\n", "a | b", "A[footnote: a | b]\n"),
        // The note beside the caret is the one to change.
        ("A[footnote: b]¦ c\n", "d", "A[footnote: d] c\n"),
        ("A[footnote: ¦b] c\n", "d", "A[footnote: d] c\n"),
        ("A[footnote: b]¦ c\n", " \n ", "A c\n"),
        ("A¦\n", "", "A\n"),
        // Spaces and tabs around the text go, other white space is part of it.
        ("A¦\n", "\u{a0}\n\u{85}", "A\n"),
        (
            "A¦\n",
            " \u{a0}b \r\n\tc\u{85}\n",
            "A[footnote: \u{a0}b \\ c\u{85}]\n",
        ),
        // Paragraphs.
        ("A¦\n", "One\n\n*Two*\n", "A[footnote: One \\ \\ *Two*]\n"),
        // Brackets that do not pair up, and a last backslash.
        ("A¦\n", "[1999] 2 AC", "A[footnote: [1999] 2 AC]\n"),
        ("A¦\n", "a] [b](#c)", "A[footnote: a\\] [b](#c)]\n"),
        ("A¦\n", "a [ b", "A[footnote: a \\[ b]\n"),
        ("A¦\n", "a \\[ b", "A[footnote: a \\[ b]\n"),
        ("A¦\n", "a\\", "A[footnote: a\\\\]\n"),
    ] {
        assert_eq!(
            write(source, lines).as_deref(),
            Some(expected),
            "{source:?}"
        );
    }
    for source in ["[page break¦]\n", "```\nco¦de\n```\n", "![a¦](b.png)\n"] {
        assert_eq!(write(source, "Note"), None, "{source:?}");
    }
}

/// White space is not text, whatever its character, and neither is a line break.
#[test]
fn a_footnote_without_text_is_text() {
    for space in [
        "",
        " ",
        "\u{85}",
        "\u{a0}",
        "\u{2028}",
        "\u{3000}",
        "\r",
        "\\ ",
        "\\ \u{85}",
    ] {
        for (before, after) in [("A", " b\n"), ("| ", " | b |\n")] {
            let source = format!("{before}[footnote: {space}]{after}");
            let mut doc = parse(&source);
            assert_eq!(doc.footnotes().count(), 0, "{source:?}");
            assert_eq!(doc.source(), source);
            // One sign makes it a footnote, and the white space stays in it.
            let at = source.find(']').unwrap();
            doc.edit(at..at, "x").unwrap();
            let written = format!("{before}[footnote: {space}x]{after}");
            assert_eq!(doc.source(), written);
            assert_eq!(doc, parse(&written));
            let note = doc.footnotes().next().unwrap();
            assert!(note.note_lines().ends_with('x'), "{written:?}");
        }
    }
}

#[test]
fn a_footnote_reads_as_lines() {
    let doc = parse("A[footnote: One **two** \\ `three` \\ \\ [four]{color=red}] b\n");
    let note = doc.footnotes().next().unwrap();
    assert_eq!(
        note.note_lines(),
        "One **two**\n`three`\n\n[four]{color=red}"
    );
}

#[test]
fn formatting_reaches_into_a_footnote() {
    let (doc, selection) = marked("A[footnote: see ‹Smith› v Jones] b\n");
    let change = toggle_inline(&doc, &[selection], InlineStyle::Italic);
    let italic = apply(&doc, &change);
    assert_eq!(italic.source(), "A[footnote: see *Smith* v Jones] b\n");
    assert_eq!(
        inline_state(&italic, &change.selections).italic,
        ToggleState::On
    );
    let back = toggle_inline(&italic, &change.selections, InlineStyle::Italic);
    assert_eq!(apply(&italic, &back).source(), doc.source());
    let link = insert_link(&doc, selection, "https://example.com");
    assert_eq!(
        apply(&doc, &link).source(),
        "A[footnote: see [Smith](https://example.com) v Jones] b\n"
    );
    // Around a footnote the sentence changes and the note does not.
    let (doc, selection) = marked("‹A[footnote: b] c›\n");
    let change = toggle_inline(&doc, &[selection], InlineStyle::Bold);
    assert_eq!(apply(&doc, &change).source(), "**A[footnote: b] c**\n");
    // In code a bar has no backslash, and would end the cell that the note is in.
    let (doc, selection) = marked("| a[footnote: c ‹\\| d›] | e |\n");
    let change = toggle_inline(&doc, &[selection], InlineStyle::Code);
    assert_eq!(apply(&doc, &change).source(), doc.source());
    let change = toggle_inline(&doc, &[selection], InlineStyle::Bold);
    let bold = "| a[footnote: c **\\| d**] | e |\n";
    assert_eq!(apply(&doc, &change).source(), bold);
}

fn shown(doc: &Document) -> String {
    let runs = doc.footnotes().next().map(|note| note.note_runs());
    shown_runs(doc, runs.into_iter().flatten())
}

fn shown_runs(doc: &Document, runs: impl IntoIterator<Item = Run>) -> String {
    runs.into_iter()
        .filter_map(|run| match run.kind {
            RunKind::Visible(_) => Some(&doc.source()[run.source]),
            RunKind::Break => Some("\n"),
            RunKind::Hidden => None,
        })
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(600))]
    #[test]
    fn any_text_makes_one_footnote_and_reads_back(
        parts in prop::collection::vec(prop::sample::select(vec![
            "word", " ", "[", "]", "\\", "|", "`", "*", "**", "\n", "[a](#b)", "[x]{color=red}",
            "{{", "}}", "{{= 1}}", "[footnote:", "é", "^", "~",
        ]), 0..12),
        in_table in any::<bool>(),
    ) {
        let lines = parts.concat();
        let source = if in_table { "| A¦ | B |\n" } else { "A¦ B\n" };
        let written = write(source, &lines).unwrap();
        let doc = parse(&written);
        let empty = lines.trim().is_empty();
        prop_assert_eq!(doc.footnotes().count(), usize::from(!empty), "{}", written);
        prop_assert!(written.ends_with(if in_table { " | B |\n" } else { " B\n" }), "{}", written);
        prop_assert_eq!(doc.blocks().flat_map(|block| block.descendants()).filter(|node| node.kind() == Kind::Cell).count(), if in_table { 2 } else { 0 });
        if let Some(note) = doc.footnotes().next() {
            // Written again unchanged, it shows the same.
            let again = note.note_lines();
            let ((range, text), place) = set_footnote(&doc, note.span(), &again);
            let mut result = written.clone();
            result.replace_range(range, &text);
            let result = parse(&result);
            prop_assert_eq!(result.footnotes().next().map(|note| note.span()), Some(place));
            prop_assert_eq!(shown(&result), shown(&doc), "{}", written);
            // Its lines alone read as they do in the note.
            if !in_table {
                let mut lines = parse_note(&again);
                let text: Vec<_> = lines
                    .blocks()
                    .map(|line| shown_runs(&lines, line.visible_runs()).trim().to_owned())
                    .collect();
                let note = doc.footnotes().next().unwrap();
                let inside = shown_runs(&doc, note.note_runs());
                let inside: Vec<_> = inside.trim_matches('\n').lines().map(str::trim).collect();
                prop_assert_eq!(&text, &inside, "{}", written);
                lines.edit(0..0, "\n- x").unwrap();
                prop_assert_eq!(&lines, &parse_note(&format!("\n- x{again}")));
            }
        }
    }
}
