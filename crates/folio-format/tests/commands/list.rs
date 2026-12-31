use super::*;
use folio_format::commands::{list_state, toggle_list};

/// Press a list button with everything from `first` to `last` selected, or
/// with the caret at `first`.
fn press(source: &str, first: &str, last: Option<&str>, kind: BlockStyle) -> String {
    let start = source.find(first).unwrap();
    let end = last.map_or(start, |last| source.find(last).unwrap() + last.len());
    let doc = parse(source);
    let change = toggle_list(&doc, &[sel(start, end)], kind);
    let result = apply(&doc, &change);
    if !first.starts_with(['-', '#']) {
        // The caret or the selection stays with its text.
        let moved = change.selections[0];
        assert!(result.source()[moved.anchor..].starts_with(first));
    }
    result.source().to_owned()
}

#[test]
fn a_list_button_pressed_again_takes_the_marker_away() {
    use BlockStyle::{Bullet, Clause};
    let cases: &[(&str, &str, Option<&str>, BlockStyle, &str)] = &[
        ("- One\n- Two\n", "Two", None, Bullet, "- One\nTwo\n"),
        ("#. One\r\n#. Two", "One", Some("Two"), Clause, "One\r\nTwo"),
        // A typed number is a number too.
        (
            "4.2 One\n(a) Two\n",
            "One",
            Some("Two"),
            Clause,
            "One\nTwo\n",
        ),
        (
            "#. One {#one align=right}\n",
            "One",
            None,
            Clause,
            "One {#one align=right}\n",
        ),
        ("#. \n", "#", None, Clause, "\n"),
        // Only the line with the caret, not the one it is under.
        (
            "#. One\n   #. Two\n   #. Three\n",
            "Two",
            None,
            Clause,
            "#. One\n   Two\n   #. Three\n",
        ),
        // What a line owned moves out with it.
        (
            "#. One\n   - Two\n     Three\n#. Four\n",
            "One",
            None,
            Clause,
            "One\n- Two\n  Three\n#. Four\n",
        ),
        (
            "- One\n  - Two\n    - Three\n      Four\n",
            "One",
            Some("Two"),
            Bullet,
            "One\nTwo\n- Three\n  Four\n",
        ),
        // A line of other white space than spaces and tabs is text, not blank.
        (
            "#. One\n   \u{a0}\n   - Two\n",
            "One",
            None,
            Clause,
            "One\n\u{a0}\n- Two\n",
        ),
        // A bullet with a number loses only what the button stands for.
        ("- #. One\n", "One", None, Bullet, "#. One\n"),
        // Text that would become something else stays text.
        ("- # One\n", "One", None, Bullet, "\\# One\n"),
        ("- > One\n", "One", None, Bullet, "\\> One\n"),
    ];
    for &(source, first, last, kind, expected) in cases {
        assert_eq!(press(source, first, last, kind), expected, "{source:?}");
    }
}

#[test]
fn a_list_button_makes_every_selected_line_that_list() {
    use BlockStyle::{Bullet, Clause};
    let cases: &[(&str, &str, Option<&str>, BlockStyle, &str)] = &[
        ("One\nTwo\n", "One", Some("Two"), Clause, "#. One\n#. Two\n"),
        // The other list replaces the marker, and typed numbers are text.
        ("#. One\n", "One", None, Bullet, "- One\n"),
        ("- One\n", "One", None, Clause, "#. One\n"),
        ("4.2 One\n", "One", None, Bullet, "- 4.2 One\n"),
        // One line that is not in the list yet: all become it.
        (
            "#. One\nTwo\n",
            "One",
            Some("Two"),
            Clause,
            "#. One\n#. Two\n",
        ),
        // Inside a list, only the line with the caret changes.
        (
            "#. One\n   Two\n",
            "Two",
            None,
            Clause,
            "#. One\n   #. Two\n",
        ),
        (
            "#. One\n   - Two\n     Three\n   - Four\n",
            "Two",
            None,
            Clause,
            "#. One\n   #. Two\n      Three\n   - Four\n",
        ),
        (
            "- One\n  - Two\n    Three\n",
            "One",
            Some("Three"),
            Clause,
            "#. One\n   #. Two\n      #. Three\n",
        ),
    ];
    for &(source, first, last, kind, expected) in cases {
        assert_eq!(press(source, first, last, kind), expected, "{source:?}");
    }
}

#[test]
fn the_list_buttons_show_the_line_with_the_caret() {
    let doc = parse("#. One\n   - Two\n     Three\n\nFour\n");
    let at = |text: &str| list_state(&doc, &[Selection::caret_at(&doc, text)]);
    assert_eq!(at("One"), Some(BlockStyle::Clause));
    assert_eq!(at("Two"), Some(BlockStyle::Bullet));
    assert_eq!(at("Three"), None);
    assert_eq!(at("Four"), None);
    assert_eq!(list_state(&doc, &[sel(3, 14)]), None);
}

fn nodes(doc: &Document) -> impl Iterator<Item = Node<'_>> {
    doc.blocks()
        .flat_map(|root| std::iter::once(root).chain(root.descendants()))
}

trait CaretAt {
    fn caret_at(doc: &Document, text: &str) -> Self;
}

impl CaretAt for Selection {
    fn caret_at(doc: &Document, text: &str) -> Self {
        let at = doc.source().find(text).unwrap();
        sel(at, at)
    }
}

#[test]
fn a_style_keeps_the_number_and_the_list() {
    use BlockStyle::{Heading, Normal, Quote};
    let cases: &[(&str, &str, BlockStyle, &str)] = &[
        ("## #. One {#one}\n", "One", Normal, "#. One {#one}\n"),
        ("## 4.2 One\n", "One", Normal, "4.2 One\n"),
        ("## One\n", "One", Normal, "One\n"),
        ("#. One\n", "One", Heading(2), "## #. One\n"),
        ("#. One\n", "One", Normal, "#. One\n"),
        ("- One\n", "One", Normal, "- One\n"),
        // Inside a list, the line above keeps its look.
        (
            "#. One\n   #. Two\n",
            "Two",
            Heading(2),
            "#. One\n   ## #. Two\n",
        ),
        (
            "#. One\n   ## #. Two\n",
            "Two",
            Normal,
            "#. One\n   #. Two\n",
        ),
        ("#. One\n   Two\n", "Two", Quote, "#. One\n   > Two\n"),
        ("#. One\n   > Two\n", "Two", Normal, "#. One\n   Two\n"),
    ];
    for &(source, text, style, expected) in cases {
        let doc = parse(source);
        let change = set_block(&doc, &[Selection::caret_at(&doc, text)], style);
        assert_eq!(apply(&doc, &change).source(), expected, "{source:?}");
    }
}

#[test]
fn alignment_changes_the_line_with_the_caret() {
    let doc = parse("#. One\n   #. Two\n");
    let change = set_alignment(
        &doc,
        &[Selection::caret_at(&doc, "Two")],
        Some(BlockAlignment::Center),
    );
    assert_eq!(
        apply(&doc, &change).source(),
        "#. One\n   #. Two {align=center}\n"
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]
    #[test]
    fn list_buttons_keep_every_word(
        lines in prop::collection::vec((
            0..4usize,
            prop::sample::select(vec!["#. ", "7. ", "- ", "- #. ", "", "# ", "> "]),
            prop::sample::select(vec!["word", "**bold** word", "word {#x}", "# word", "| word", ""]),
        ), 1..10),
        a in any::<usize>(),
        b in any::<usize>(),
        numbered in any::<bool>(),
    ) {
        let mut source = String::new();
        for (depth, marker, text) in lines {
            source.push_str(&"   ".repeat(depth));
            source.push_str(marker);
            source.push_str(text);
            source.push('\n');
        }
        let doc = parse(&source);
        let selection = sel(a % (source.len() + 1), b % (source.len() + 1));
        let kind = if numbered { BlockStyle::Clause } else { BlockStyle::Bullet };
        let on = list_state(&doc, &[selection]) == Some(kind);
        let result = apply(&doc, &toggle_list(&doc, &[selection], kind));
        prop_assert_eq!(result.source().matches("word").count(), source.matches("word").count());
        prop_assert_eq!(result.source().matches('\n').count(), source.matches('\n').count());
        if on {
            let markers = |doc: &Document| nodes(doc)
                .filter(|node| matches!(node.kind(), Kind::Bullet | Kind::Clause))
                .count();
            let numbered_bullets = nodes(&doc)
                .filter(|node| node.kind() == Kind::Bullet && node.number().is_some())
                .count();
            prop_assert!(markers(&result) < markers(&doc) || numbered_bullets > 0);
        }
    }
}
