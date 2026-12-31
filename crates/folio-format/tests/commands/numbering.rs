use super::{apply, check, sel};
use folio_format::commands::{
    NumberingIssueKind::*, Scope, Selection, follow_references, freeze_numbers, headings_numbered,
    make_automatic, numbering_issues, renumber, toggle_heading_numbers,
};
use folio_format::{
    Document, Kind, Node, Number, NumberingPattern, NumberingStyle, RunKind, parse,
};
use proptest::prelude::*;
use std::fmt::Write as _;

fn offset(source: &str, text: &str) -> usize {
    source.find(text).unwrap()
}

fn word(source: &str, text: &str) -> Selection {
    let at = offset(source, text);
    sel(at + text.len(), at)
}

fn caret(source: &str, text: &str) -> Selection {
    let at = offset(source, text);
    sel(at, at)
}

fn displays(doc: &Document, style: &NumberingStyle) -> Vec<String> {
    doc.clause_numbers(style)
        .into_iter()
        .map(|number| number.display.into_owned())
        .collect()
}

#[test]
fn renumbers_mixed_patterns_and_updates_references_outside_the_selection() {
    let source = concat!(
        "\u{feff}1. Agreement\r\n",
        "6. Supply {start=5 #supply}\r\n",
        "   4.7. Delivery {#delivery}\r\n",
        "        (C) Café\r\n",
        "        (vi) Payment\r\n",
        "4A Inserted\r\n",
        "# 9. Termination {#end}\r\n",
        "\r\nSee [4.7.](#delivery \"old\") and [9.](#end), [the clause](#end), [](#end), [**9.**](#end).\r\n",
    );
    let expected = concat!(
        "\u{feff}1. Agreement\r\n",
        "5. Supply {start=5 #supply}\r\n",
        "   5.1. Delivery {#delivery}\r\n",
        "        (A) Café\r\n",
        "        (ii) Payment\r\n",
        "4A Inserted\r\n",
        "# 6. Termination {#end}\r\n",
        "\r\nSee [5.1.](#delivery \"old\") and [6.](#end), [the clause](#end), [](#end), [**9.**](#end).\r\n",
    );
    let selections = |text| {
        [
            sel(offset(text, "4A Inserted"), offset(text, "Supply")),
            word(text, "Termination"),
            caret(text, "the clause"),
        ]
    };
    check(
        source,
        &selections(source),
        |doc, s| renumber(doc, Scope::Selection(s.to_vec())),
        expected,
        &selections(expected),
    );
    let issues = numbering_issues(&parse(expected), &NumberingStyle::default());
    assert!(
        issues
            .iter()
            .any(|issue| issue.kind == UnsupportedNumber && &expected[issue.range.clone()] == "4A")
    );
    assert!(renumber(&parse(expected), Scope::Document).edits.is_empty());
}

#[test]
fn selections_touch_clause_leads_without_selecting_their_ancestors() {
    let source = "8. Parent\n   3.8 Selected {#child}\n   8.3 Sibling\n9. Tail\n\n[3.8](#child)";
    let expected = "8. Parent\n   8.1 Selected {#child}\n   8.3 Sibling\n9. Tail\n\n[8.1](#child)";
    check(
        source,
        &[word(source, "Selected")],
        |doc, s| renumber(doc, Scope::Selection(s.to_vec())),
        expected,
        &[word(expected, "Selected")],
    );
}

#[test]
fn freezing_preserves_the_display_and_reindents_children_of_wider_markers() {
    let style = NumberingStyle::default();
    let source = concat!(
        "#. Supply {#supply\tstart=007 align=right}\r\n",
        "   #. Deliver {#delivery}\r\n",
        "      #. Price\r\n",
        "         #. Due\r\n",
        "#. Other\r\n",
        "\r\nSee [](#delivery).\r\n",
    );
    let expected = concat!(
        "7. Supply {#supply align=right}\r\n",
        "   7.1 Deliver {#delivery}\r\n",
        "       (a) Price\r\n",
        "           (i) Due\r\n",
        "8. Other\r\n",
        "\r\nSee [](#delivery).\r\n",
    );
    let selections = |text| {
        [
            word(text, "Due"),
            word(text, "Price"),
            caret(text, "Deliver"),
            word(text, "Other"),
            caret(text, "Supply"),
        ]
    };
    check(
        source,
        &selections(source),
        |doc, s| freeze_numbers(doc, Scope::Selection(s.to_vec()), &style),
        expected,
        &selections(expected),
    );
    assert_eq!(
        displays(&parse(source), &style),
        displays(&parse(expected), &style)
    );
}

#[test]
fn freezing_a_selection_keeps_only_restarts_needed_by_remaining_automatic_numbers() {
    let style = NumberingStyle::default();
    let source = "#. Supply {start=007}\n   #. Detail\n#. Other {start=008}\n#. Last\n";
    let expected = "7. Supply {start=007}\n   #. Detail\n8. Other\n#. Last\n";
    let selections = |text| [word(text, "Supply"), word(text, "Other")];
    check(
        source,
        &selections(source),
        |doc, s| freeze_numbers(doc, Scope::Selection(s.to_vec()), &style),
        expected,
        &selections(expected),
    );
    assert_eq!(
        displays(&parse(source), &style),
        displays(&parse(expected), &style)
    );
}

#[test]
fn make_automatic_round_trips_restarts_and_attribute_spelling() {
    let style = NumberingStyle::default();
    let source = "8. Preamble {#pre\t align=right\t}\r\n9. Supply\r\n   9.3 Details {#details}\r\n       (d) Café\r\n           (i) Due\r\n# 10. Later\r\n\r\n[9.3](#details) and [](#details)\r\n";
    let expected = "#. Preamble {#pre\t align=right\t start=8}\r\n#. Supply\r\n   #. Details {#details start=3}\r\n       #. Café {start=4}\r\n           #. Due\r\n# #. Later\r\n\r\n[9.3](#details) and [](#details)\r\n";
    let selections = |text| {
        [
            word(text, "Preamble"),
            word(text, "Supply"),
            word(text, "Details"),
            word(text, "Café"),
            word(text, "Due"),
            word(text, "Later"),
            caret(text, "and"),
        ]
    };
    check(
        source,
        &selections(source),
        |doc, s| make_automatic(doc, Scope::Selection(s.to_vec()), &style),
        expected,
        &selections(expected),
    );
    let doc = parse(expected);
    assert_eq!(displays(&parse(source), &style), displays(&doc, &style));
    assert_eq!(
        apply(&doc, &freeze_numbers(&doc, Scope::Document, &style)).source(),
        source
    );
}

#[test]
fn numbered_headings_renumber_and_become_automatic_on_every_level() {
    let style = NumberingStyle::default();
    let source = "# 1. Scope\n## 1.1 Method\n### 1.1.1 Dates {#dates}\n1.1.1.1 Text\n## 1.3 Limits\n# 3. Results\n## 2.1 Sales\nSee [1.1.1](#dates).\n";
    let doc = parse(source);
    let renumbered = apply(&doc, &renumber(&doc, Scope::Document));
    let expected = source.replace("1.3 L", "1.2 L").replace("3. R", "2. R");
    assert_eq!(renumbered.source(), expected);
    let automatic = apply(
        &renumbered,
        &make_automatic(&renumbered, Scope::Document, &style),
    );
    assert_eq!(
        automatic.source(),
        "# #. Scope\n## #. Method\n### #. Dates {#dates}\n1.1.1.1 Text\n## #. Limits\n# #. Results\n## #. Sales\nSee [1.1.1](#dates).\n"
    );
    assert_eq!(displays(&automatic, &style), displays(&renumbered, &style));
    let frozen = freeze_numbers(&automatic, Scope::Document, &style);
    assert_eq!(apply(&automatic, &frozen).source(), expected);
}

#[test]
fn headings_get_and_lose_their_numbers_together() {
    let plain = "Text\n# Scope\r\n #. Clause\n## Dates {#dates}\n###### \n- # Not one\n";
    let numbered =
        "Text\n# #. Scope\r\n #. Clause\n## #. Dates {#dates}\n###### #. \n- # Not one\n";
    let all = all_of;
    assert_eq!(headings_numbered(&parse(plain), &all(plain)), Some(false));
    assert_eq!(headings_numbered(&parse("Text"), &[sel(0, 4)]), None);
    check(
        plain,
        &all(plain),
        toggle_heading_numbers,
        numbered,
        &all(numbered),
    );
    check(
        numbered,
        &all(numbered),
        toggle_heading_numbers,
        plain,
        &all(plain),
    );
    // One without a number: the others keep theirs.
    let mixed = "# 4.2 Typed\n## New\n";
    let after = "# 4.2 Typed\n## #. New\n";
    check(
        mixed,
        &all_of(mixed),
        toggle_heading_numbers,
        after,
        &all_of(after),
    );
    let started = "# #. Scope {#scope start=5}\n# #. End {start=2}";
    let bare = "# Scope {#scope}\n# End";
    check(
        started,
        &all_of(started),
        toggle_heading_numbers,
        bare,
        &all_of(bare),
    );
}

fn all_of(source: &str) -> [Selection; 1] {
    [sel(0, source.len())]
}

#[test]
fn references_that_spell_a_number_follow_it() {
    let style = NumberingStyle::default();
    let source = "#. Pay\n   #. When {align=justify}\n      #. Now {#now}\n#. End {#end}\n3. Typed {#typed}\nSee [1.1(a)](#now), [(a)](#now), [2](#end), [3](#typed), [here](#end) and [2](#none).\n";
    let doc = parse(source);
    let change = follow_references(&doc, &doc.clause_numbers(&style));
    assert_eq!(
        change.apply(source),
        "#. Pay\n   #. When {#clause-1-1 align=justify}\n      #. Now {#now}\n#. End {#end}\n3. Typed {#typed}\nSee [](#clause-1-1)[](#now), [](#now), [](#end), [3](#typed), [here](#end) and [2](#none).\n"
    );
}

#[test]
fn unconvertible_literals_and_unrelated_automatic_displays_are_preserved() {
    let style = NumberingStyle::default();
    let source = "4. Skip\n#. Keep display\n6. Explicit {start=006}\n   6.1 Child\n       (A) Uppercase\n       (iv) Roman\n\n10. Parent\n   11. Independent\n";
    let expected = "4. Skip\n#. Keep display\n6. Explicit {start=006}\n   #. Child\n       (A) Uppercase\n       #. Roman {start=256}\n\n10. Parent\n   #. Independent {start=11}\n";
    let doc = parse(source);
    let automatic = apply(&doc, &make_automatic(&doc, Scope::Document, &style));
    assert_eq!(automatic.source(), expected);
    assert_eq!(displays(&doc, &style), displays(&automatic, &style));
}

#[test]
fn custom_style_and_grammar_limits() {
    use NumberingPattern::*;
    let style = NumberingStyle::new(LowerLetter, vec![Decimal, LowerRoman]);
    let source = "(b) First\n    1. Child\n       (iv) Due\n";
    let expected = "#. First {start=2}\n    #. Child\n       #. Due {start=4}\n";
    let doc = parse(source);
    let automatic = apply(&doc, &make_automatic(&doc, Scope::Document, &style));
    assert_eq!(automatic.source(), expected);
    assert_eq!(displays(&doc, &style), displays(&automatic, &style));
    assert_eq!(
        apply(
            &automatic,
            &freeze_numbers(&automatic, Scope::Document, &style)
        )
        .source(),
        source
    );

    let doc = parse("#. First\n");
    let style = NumberingStyle::new(DottedDecimal, vec![]);
    assert!(
        freeze_numbers(&doc, Scope::Document, &style)
            .edits
            .is_empty()
    );
    let doc = parse("#. First {start=10000}\n");
    let style = NumberingStyle::new(LowerRoman, vec![]);
    assert!(
        freeze_numbers(&doc, Scope::Document, &style)
            .edits
            .is_empty()
    );
}

#[test]
fn dropping_a_start_cannot_hide_visible_attributes() {
    let style = NumberingStyle::default();
    let source = "#. Body {#visible} {start=4}\n#. Trailing \\ {start=6}\n";
    let doc = parse(source);
    let result = apply(&doc, &freeze_numbers(&doc, Scope::Document, &style));
    assert_eq!(
        result.source(),
        "4. Body {#visible} {start=4}\n6. Trailing \\\n"
    );
    assert_eq!(non_number_text(&doc), non_number_text(&result));
}

#[test]
fn reports_precise_diagnostics_in_source_order() {
    let source = "1. Supply {#supply}\n   6.4 Delivery {#delivery}\n       (iv) Due\n3. Omitted\n3. Repeated\n4A Inserted\n\n(iv-bis) Supplement\n\nSee [5.4](#delivery), [](#supply), [2.](#missing), [otherwise](#supply).";
    let issues = numbering_issues(&parse(source), &NumberingStyle::default());
    let actual: Vec<_> = issues
        .iter()
        .map(|issue| {
            assert!(!issue.message().is_empty());
            (issue.kind, &source[issue.range.clone()])
        })
        .collect();
    assert_eq!(
        actual,
        [
            (SkippedNumber, "6.4"),
            (WrongPrefix, "6.4"),
            (SkippedNumber, "(iv)"),
            (WrongPattern, "(iv)"),
            (SkippedNumber, "3."),
            (DuplicateNumber, "3."),
            (UnsupportedNumber, "4A"),
            (UnsupportedNumber, "(iv-bis)"),
            (StaleReference, "5.4"),
            (UnknownLabel, "#missing"),
        ],
    );
}

#[test]
fn unnumbered_bullets_are_separate_parents_for_literal_sequences() {
    let source = "- One\n  1.4 Child\n- Two\n  1.7 Child\n";
    let doc = parse(source);
    let result = apply(&doc, &renumber(&doc, Scope::Document));
    assert_eq!(result.source(), "- One\n  1.1 Child\n- Two\n  1.1 Child\n");
    assert!(numbering_issues(&result, &NumberingStyle::default()).is_empty());
}

#[test]
fn nonstandard_numbers_in_continuations_are_reported() {
    let source = "1. Parent\n   (iv-bis) Supplement\n   4A Inserted\n";
    let issues: Vec<_> = numbering_issues(&parse(source), &NumberingStyle::default())
        .into_iter()
        .map(|issue| (issue.kind, &source[issue.range]))
        .collect();
    assert_eq!(
        issues,
        [(UnsupportedNumber, "(iv-bis)"), (UnsupportedNumber, "4A")]
    );
}

#[test]
fn transforms_preserve_non_number_text_across_the_format_corpus() {
    let directory =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/format/corpus");
    let style = NumberingStyle::default();
    for file in std::fs::read_dir(directory).unwrap() {
        let path = file.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "fdoc") {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        let doc = parse(&source);
        let renumbered = apply(&doc, &renumber(&doc, Scope::Document));
        let frozen = apply(&doc, &freeze_numbers(&doc, Scope::Document, &style));
        let automatic = apply(&doc, &make_automatic(&doc, Scope::Document, &style));
        for result in [&renumbered, &frozen, &automatic] {
            assert_eq!(non_number_text(&doc), non_number_text(result), "{path:?}");
        }
        assert_eq!(
            displays(&doc, &style),
            displays(&automatic, &style),
            "{path:?}"
        );
        assert_eq!(
            displays(&doc, &style),
            displays(&frozen, &style),
            "{path:?}"
        );
        if doc
            .clauses()
            .all(|clause| matches!(clause.number, Number::Literal(_)))
        {
            let round_trip = apply(
                &automatic,
                &freeze_numbers(&automatic, Scope::Document, &style),
            );
            assert_eq!(round_trip.source(), source, "{path:?}");
        }
    }
}

#[derive(Clone, Debug)]
struct Tree {
    count: u16,
    pattern: usize,
    restart: bool,
    kids: Vec<Tree>,
}

fn forest() -> impl Strategy<Value = Vec<Tree>> {
    let tree = (1..=12u16, 0..5usize, any::<bool>()).prop_map(|(count, pattern, restart)| Tree {
        count,
        pattern,
        restart,
        kids: vec![],
    });
    let tree = tree.prop_recursive(3, 35, 4, |inner| {
        (
            1..=12u16,
            0..5usize,
            any::<bool>(),
            prop::collection::vec(inner, 1..5),
        )
            .prop_map(|(count, pattern, restart, kids)| Tree {
                count,
                pattern,
                restart,
                kids,
            })
    });
    prop::collection::vec(tree, 1..6)
}

fn write_forest(
    source: &mut String,
    trees: &[Tree],
    indent: usize,
    parents: &[u16],
    canonical: bool,
) {
    const ROMANS: &[&str] = &[
        "i", "ii", "iii", "iv", "v", "vi", "vii", "viii", "ix", "x", "xi", "xii", "xiii", "xiv",
        "xv", "xvi",
    ];
    let mut counter = 0;
    for tree in trees {
        counter = if tree.restart {
            tree.count
        } else {
            counter + 1
        };
        let token = if canonical {
            match parents.len() {
                0 => format!("{counter}."),
                1 => format!("{}.{counter}", parents[0]),
                2 => format!("({})", char::from(b'a' + (counter - 1) as u8)),
                _ => format!("({})", ROMANS[usize::from(counter - 1)]),
            }
        } else {
            let count = tree.count;
            match tree.pattern {
                0 => format!("{count:02}."),
                1 => format!("7.{count}."),
                2 => format!("({})", char::from(b'a' + (count - 1) as u8)),
                3 => format!("({})", char::from(b'A' + (count - 1) as u8)),
                _ => format!("({})", ROMANS[usize::from(count - 1)]),
            }
        };
        let start = if !canonical && tree.restart {
            format!(" {{start={}}}", tree.count)
        } else {
            String::new()
        };
        writeln!(
            source,
            "{}{} **Café** (legal){start}",
            " ".repeat(indent),
            token
        )
        .unwrap();
        let mut path = parents.to_vec();
        path.push(counter);
        write_forest(
            source,
            &tree.kids,
            indent + token.len() + 1,
            &path,
            canonical,
        );
    }
}

fn non_number_text(doc: &Document) -> Vec<(String, folio_format::TextStyle)> {
    let mut omit: Vec<_> = doc
        .clauses()
        .flat_map(|clause| clause.node.children())
        .filter(|node| matches!(node.kind(), Kind::LiteralNumber | Kind::AutomaticNumber))
        .map(|node| node.span().start..node.span().end + 1)
        .collect();
    for reference in doc.cross_references() {
        if let Some(text) = reference
            .text
            .filter(|text| text.text().chars().any(|ch| ch.is_ascii_digit()))
        {
            omit.push(text.span());
        }
    }
    doc.blocks()
        .flat_map(Node::visible_runs)
        .filter_map(|run| {
            let RunKind::Visible(style) = run.kind else {
                return None;
            };
            let text: String = doc.source()[run.source.clone()]
                .char_indices()
                .filter_map(|(at, ch)| {
                    (!omit
                        .iter()
                        .any(|span| span.contains(&(run.source.start + at))))
                    .then_some(ch)
                })
                .collect();
            (!text.is_empty()).then_some((text, style))
        })
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn renumber_is_idempotent_and_cleans_sequences(trees in forest()) {
        let mut source = String::new();
        write_forest(&mut source, &trees, 0, &[], false);
        let doc = parse(&source);
        let result = apply(&doc, &renumber(&doc, Scope::Document));
        prop_assert!(renumber(&result, Scope::Document).edits.is_empty(), "{}", result.source());
        let sequence_issues: Vec<_> = numbering_issues(&result, &NumberingStyle::default()).into_iter().filter(|issue| {
            matches!(issue.kind, SkippedNumber | DuplicateNumber | OutOfSequence | WrongPrefix)
        }).collect();
        prop_assert!(sequence_issues.is_empty(), "{:?}\n{}", sequence_issues, result.source());
        prop_assert_eq!(non_number_text(&doc), non_number_text(&result));
        prop_assert_eq!(doc.clauses().map(|clause| clause.level).collect::<Vec<_>>(), result.clauses().map(|clause| clause.level).collect::<Vec<_>>());
    }

    #[test]
    fn freeze_after_make_automatic_is_byte_exact(trees in forest()) {
        let mut source = String::from("\u{feff}");
        write_forest(&mut source, &trees, 0, &[], true);
        let doc = parse(&source);
        let style = NumberingStyle::default();
        let automatic = apply(&doc, &make_automatic(&doc, Scope::Document, &style));
        prop_assert!(automatic.clauses().all(|clause| clause.number == Number::Automatic), "{}", automatic.source());
        prop_assert_eq!(displays(&doc, &style), displays(&automatic, &style));
        let frozen = apply(&automatic, &freeze_numbers(&automatic, Scope::Document, &style));
        prop_assert_eq!(non_number_text(&doc), non_number_text(&automatic));
        prop_assert_eq!(non_number_text(&automatic), non_number_text(&frozen));
        prop_assert_eq!(frozen.source(), source.as_str());
    }
}

#[test]
fn cited_references_without_the_full_stop_follow_and_are_not_stale() {
    let source = "1. First\n3. Second {#second}\n\nSee clause [3](#second) and [3.](#second).\n";
    let doc = parse(source);
    assert!(
        !numbering_issues(&doc, &NumberingStyle::default())
            .iter()
            .any(|issue| issue.kind == StaleReference),
        "\"3\" cites clause \"3.\""
    );
    let renumbered = apply(&doc, &renumber(&doc, Scope::Document));
    assert_eq!(
        renumbered.source(),
        "1. First\n2. Second {#second}\n\nSee clause [2](#second) and [2.](#second).\n"
    );
    let stale = parse("1. First {#first}\n\nSee [2](#first).\n");
    assert!(
        numbering_issues(&stale, &NumberingStyle::default())
            .iter()
            .any(|issue| issue.kind == StaleReference)
    );
}

#[test]
fn a_skip_is_reported_once_and_the_sequence_continues_from_it() {
    let source = "1. Delivery\n\n3. Inspection\n\n4. Notice\n";
    let issues = numbering_issues(&parse(source), &NumberingStyle::default());
    let skipped: Vec<_> = issues
        .iter()
        .filter(|issue| issue.kind == SkippedNumber)
        .map(|issue| &source[issue.range.clone()])
        .collect();
    assert_eq!(skipped, ["3."]);
}
