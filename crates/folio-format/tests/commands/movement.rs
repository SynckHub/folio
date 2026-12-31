use super::{apply, check, sel};
use folio_format::commands::{
    Direction, Selection, Target, demote, move_block, move_block_to, promote,
};
use folio_format::{Document, RunKind, parse};
use proptest::prelude::*;

fn text(source: &str, value: &str) -> Selection {
    let start = source.find(value).unwrap();
    sel(start, start + value.len())
}

#[test]
fn moves_first_and_last_at_the_document_boundaries() {
    let original = "#. First\n\n#. Last";
    let swapped = "#. Last\n\n#. First";
    for (source, selected, direction, expected) in [
        (original, "First", Direction::Down, swapped),
        (original, "Last", Direction::Up, swapped),
        (swapped, "First", Direction::Up, original),
        (swapped, "Last", Direction::Down, original),
    ] {
        check(
            source,
            &[text(source, selected)],
            |doc, s| move_block(doc, s, direction),
            expected,
            &[text(expected, selected)],
        );
    }
    for (selected, direction) in [("First", Direction::Up), ("Last", Direction::Down)] {
        let doc = parse(original);
        let selection = text(original, selected);
        let change = move_block(&doc, &[selection], direction);
        assert!(change.edits.is_empty());
        assert_eq!(change.selections, [selection]);
    }
}

/// Only spaces and tabs make a line blank, so a line of other white space is
/// text to a block that lands beside it.
#[test]
fn a_line_of_other_white_space_is_not_blank() {
    for line in ["x", "\u{a0}", "\u{85}"] {
        let end = 7 + line.len();
        for (source, target, expected) in [
            (
                format!("a\n\nb\n\n{line}\n"),
                Target::After(6),
                format!("a\n\n{line}\n\nb\n"),
            ),
            (
                format!("a\n\nb\n\n{line}\nc\n"),
                Target::Before(end),
                format!("a\n\n{line}\n\nb\nc\n"),
            ),
            // Where it already stands, nothing changes.
            (
                format!("a\n\nb\n\n{line}\n"),
                Target::Before(6),
                format!("a\n\nb\n\n{line}\n"),
            ),
        ] {
            let doc = parse(&source);
            let change = move_block_to(&doc, &[sel(3, 3)], target);
            let moved = apply(&doc, &change);
            assert_eq!(moved.source(), expected, "{source:?}");
            let at = expected.find('b').unwrap();
            assert_eq!(change.selections, [sel(at, at)]);
        }
    }
}

#[test]
fn full_line_selections_follow_the_text_and_clamp_at_unterminated_eof() {
    let source = "#. A\r\n#. B";
    let expected = "#. B\r\n#. A";
    check(
        source,
        &[sel(0, 6)],
        |doc, s| move_block(doc, s, Direction::Down),
        expected,
        &[sel(6, 10)],
    );
    check(
        source,
        &[sel(10, 10)],
        |doc, s| move_block(doc, s, Direction::Up),
        expected,
        &[sel(4, 4)],
    );

    let source = "#. A\r\n#. B\r\n";
    let expected = "#. B\r\n#. A\r\n";
    check(
        source,
        &[sel(6, 12)],
        |doc, s| move_block(doc, s, Direction::Up),
        expected,
        &[sel(0, 6)],
    );
    check(
        source,
        &[sel(12, 12)],
        |doc, s| move_block(doc, s, Direction::Up),
        expected,
        &[sel(6, 6)],
    );
}

#[test]
fn moves_subclauses_and_continuations_with_their_clause() {
    let a = "#. Café {#a}\n   continuation\n   #. Child\n      #. Grandchild\n   separate paragraph [see](#a)";
    let b = "#. Second\n   #. Its child";
    let source = format!("{a}\n\n{b}\n");
    let expected = format!("{b}\n\n{a}\n");
    let selection = text(&source, "Café");
    let after = text(&expected, "Café");
    check(
        &source,
        &[sel(selection.head, selection.anchor)],
        |doc, s| move_block(doc, s, Direction::Down),
        &expected,
        &[sel(after.head, after.anchor)],
    );
}

#[test]
fn moves_a_heading_section_past_the_whole_sibling_section() {
    let a = "# First\n\nLead\n\n## Subheading\n\n#. Clause";
    let b = "# Second\n\n> Content\n\n## Other subheading";
    let source = format!("{a}\n \t\n{b}");
    let expected = format!("{b}\n \t\n{a}");
    check(
        &source,
        &[text(&source, "Second")],
        |doc, s| move_block(doc, s, Direction::Up),
        &expected,
        &[text(&expected, "Second")],
    );
}

#[test]
fn drops_a_subtree_into_and_out_of_nested_levels() {
    let source =
        "#. Root\n   #. Parent\n      #. Child\n\n#. Moved\n   #. Moved child\n\n#. Tail\n";
    let nested = "#. Root\n   #. Parent\n      #. Child\n      #. Moved\n         #. Moved child\n\n#. Tail\n";
    check(
        source,
        &[text(source, "Moved")],
        |doc, s| {
            move_block_to(
                doc,
                s,
                Target::LastChild(source.find("   #. Parent").unwrap()),
            )
        },
        nested,
        &[text(nested, "Moved")],
    );
    let restored =
        "#. Moved\n   #. Moved child\n#. Root\n   #. Parent\n      #. Child\n\n#. Tail\n";
    check(
        nested,
        &[text(nested, "Moved")],
        |doc, s| move_block_to(doc, s, Target::Before(0)),
        restored,
        &[text(restored, "Moved")],
    );
}

#[test]
fn same_level_drops_handle_both_sides_of_nonadjacent_targets() {
    let source = "#. A\n\n#. B\n#. C\n \t\n#. D";
    let c = source.find("#. C").unwrap();
    let cases = [
        ("A", Target::Before(c), "#. B\n\n#. A\n#. C\n \t\n#. D"),
        ("A", Target::After(c), "#. B\n#. C\n\n#. A\n \t\n#. D"),
        ("D", Target::Before(c), "#. A\n\n#. B\n#. D\n \t\n#. C"),
        (
            "D",
            Target::After(source.find("#. B").unwrap()),
            "#. A\n\n#. B\n#. D\n \t\n#. C",
        ),
    ];
    for (selected, target, expected) in cases {
        check(
            source,
            &[text(source, selected)],
            |doc, s| move_block_to(doc, s, target),
            expected,
            &[text(expected, selected)],
        );
    }
}

#[test]
fn promotes_and_demotes_three_levels_in_one_change() {
    let source = "#. Parent\n#. Moved\n   #. Child\n      #. Grandchild";
    let nested = "#. Parent\n   #. Moved\n      #. Child\n         #. Grandchild";
    check(
        source,
        &[text(source, "Moved")],
        demote,
        nested,
        &[text(nested, "Moved")],
    );
    check(
        nested,
        &[text(nested, "Moved")],
        promote,
        source,
        &[text(source, "Moved")],
    );
}

#[test]
fn demotion_scopes_a_group_previously_separated_by_blanks() {
    let source = "#. A\n\n#. B\n \t\n#. C\n\n#. D";
    let expected = "#. A\n   #. B\n   #. C\n\n#. D";
    let before = [text(source, "C"), text(source, "B")];
    let after = [text(expected, "C"), text(expected, "B")];
    check(source, &before, demote, expected, &after);
}

#[test]
fn promotion_keeps_following_children_with_their_original_parent() {
    let source = "#. Parent\n   #. Moved\n      #. Child\n   #. Stays\n#. Last";
    let expected = "#. Parent\n   #. Stays\n#. Moved\n   #. Child\n#. Last";
    check(
        source,
        &[text(source, "Moved")],
        promote,
        expected,
        &[text(expected, "Moved")],
    );
}

#[test]
fn renumbers_affected_siblings_and_their_written_references() {
    let source = "See [2](#two) and [1.1](#child).\n\n1. First\n   1.1 Child {#child}\n\n2. Second {#two}\n\n#. Third\n   (z) Independent";
    let expected = "See [1](#two) and [2.1](#child).\n\n1. Second {#two}\n\n2. First\n   2.1 Child {#child}\n\n#. Third\n   (z) Independent";
    check(
        source,
        &[text(source, "Second")],
        |doc, s| move_block(doc, s, Direction::Up),
        expected,
        &[text(expected, "Second")],
    );
}

#[test]
fn literal_descendants_follow_automatic_parents_and_marker_selections_stay_put() {
    let source = "#. First\n   1.1 Child {#child}\n#. Second\n\nSee [1.1](#child).";
    let expected = "#. Second\n#. First\n   2.1 Child {#child}\n\nSee [2.1](#child).";
    check(
        source,
        &[text(source, "Second")],
        |doc, s| move_block(doc, s, Direction::Up),
        expected,
        &[text(expected, "Second")],
    );

    let source = "1. First\n2. Second";
    let expected = "1. Second\n2. First";
    check(
        source,
        &[sel(0, 2), sel(1, 1)],
        |doc, s| move_block(doc, s, Direction::Down),
        expected,
        &[sel(10, 12), sel(11, 11)],
    );
}

#[test]
fn siblings_with_unequal_indent_take_each_others_columns() {
    let source = "#. Parent\n       #. First\n          first continuation\n   #. Second";
    let expected = "#. Parent\n       #. Second\n   #. First\n      first continuation";
    check(
        source,
        &[text(source, "Second")],
        |doc, s| move_block(doc, s, Direction::Up),
        expected,
        &[text(expected, "Second")],
    );
    check(
        expected,
        &[text(expected, "Second")],
        |doc, s| move_block(doc, s, Direction::Down),
        source,
        &[text(source, "Second")],
    );
}

#[test]
fn reindentation_preserves_code_contents() {
    let source = "#. Parent\n   #. Moved\n      ```txt\n      content\n      ```";
    let expected = "#. Parent\n#. Moved\n   ```txt\n      content\n   ```";
    check(
        source,
        &[text(source, "Moved")],
        promote,
        expected,
        &[text(expected, "Moved")],
    );
    check(
        expected,
        &[text(expected, "Moved")],
        demote,
        source,
        &[text(source, "Moved")],
    );
}

#[test]
fn last_child_drop_preserves_heading_sections_inside_the_target() {
    let source = "#. Parent\n   ## Heading\n   #. Child\n\n#. Move";
    let expected = "#. Parent\n   ## Heading\n   #. Child\n   #. Move";
    check(
        source,
        &[text(source, "Move")],
        |doc, s| move_block_to(doc, s, Target::LastChild(0)),
        expected,
        &[text(expected, "Move")],
    );
}

#[test]
fn preserves_bom_crlf_and_trailing_separator_bytes() {
    let source = "\u{feff}#. First\r\n \t\r\n#. Last\r\n\r\n";
    let expected = "\u{feff}#. Last\r\n \t\r\n#. First\r\n\r\n";
    check(
        source,
        &[text(source, "Last")],
        |doc, s| move_block(doc, s, Direction::Up),
        expected,
        &[text(expected, "Last")],
    );
}

#[test]
fn rejects_paragraph_selections_invalid_targets_and_drops_into_self() {
    let doc = parse("Plain\n\n#. Parent\n   #. Child");
    let paragraph = text(doc.source(), "Plain");
    let parent = text(doc.source(), "Parent");
    let child = doc.source().find("   #. Child").unwrap();
    let changes = [
        (move_block(&doc, &[paragraph], Direction::Down), paragraph),
        (move_block_to(&doc, &[parent], Target::Before(1)), parent),
        (
            move_block_to(&doc, &[parent], Target::LastChild(child)),
            parent,
        ),
    ];
    for (change, selection) in changes {
        assert!(change.edits.is_empty());
        assert_eq!(change.selections, [selection]);
    }
}

#[test]
fn moves_contiguous_and_disjoint_selections_in_caller_order() {
    let source = "#. A\n#. B\n#. C\n#. D\n#. E";
    let expected = "#. B\n#. C\n#. A\n#. E\n#. D";
    check(
        source,
        &[text(source, "E"), text(source, "C"), text(source, "B")],
        |doc, s| move_block(doc, s, Direction::Up),
        expected,
        &[
            text(expected, "E"),
            text(expected, "C"),
            text(expected, "B"),
        ],
    );
}

fn visible_payload(doc: &Document) -> Vec<char> {
    let mut visible: Vec<_> = doc
        .blocks()
        .flat_map(|node| node.visible_runs())
        .filter(|run| matches!(run.kind, RunKind::Visible(_)))
        .flat_map(|run| doc.source()[run.source].chars())
        .collect();
    visible.sort_unstable();
    visible
}

proptest! {
    #[test]
    fn swapping_siblings_round_trips_and_preserves_visible_text(
        bodies in prop::collection::vec("[a-zéβ]{1,10}", 2..12),
        selected in any::<prop::sample::Index>(),
        blank_lines in prop::collection::vec(0..4usize, 12),
        crlf in any::<bool>(),
        bom in any::<bool>(),
        final_ending in any::<bool>(),
        literal in any::<bool>(),
    ) {
        let ending = if crlf { "\r\n" } else { "\n" };
        let mut source = if bom { "\u{feff}".to_owned() } else { String::new() };
        let mut cursors = Vec::new();
        for (index, (body, blank)) in bodies.iter().zip(blank_lines).enumerate() {
            if index != 0 {
                source.push_str(&ending.repeat(blank + 1));
            }
            let marker = if literal { format!("{}.", index + 1) } else { "#.".into() };
            source.push_str(&format!("{marker} "));
            cursors.push(source.len());
            source.push_str(&format!("**{body}**{ending}    continuation{ending}    #. child"));
        }
        if final_ending {
            source.push_str(ending);
        }
        let doc = parse(&source);
        let index = 1 + selected.index(cursors.len() - 1);
        let selection = sel(cursors[index], cursors[index]);
        let up = move_block(&doc, &[selection], Direction::Up);
        prop_assert_ne!(&up.selections, &[selection]);
        let moved = apply(&doc, &up);
        // Literal markers remain canonical in both orders, so their characters
        // also cancel out in this multiset comparison.
        prop_assert_eq!(visible_payload(&moved), visible_payload(&doc));
        let down = move_block(&moved, &up.selections, Direction::Down);
        prop_assert_eq!(apply(&moved, &down), doc);
        prop_assert_eq!(down.selections, [selection]);
    }

    #[test]
    fn reparenting_retains_visible_text_and_incremental_tree(
        tail in "[a-zéβ]{1,10}",
        body in "[a-zéβ]{1,10}",
        crlf in any::<bool>(),
        blank in 1..4usize,
        final_ending in any::<bool>(),
    ) {
        let ending = if crlf { "\r\n" } else { "\n" };
        let gap = ending.repeat(blank);
        let final_ending = if final_ending { ending } else { "" };
        let doc = parse(&format!("#. Parent{ending}   #. Existing{gap}#. Away {tail}{gap}#. Move **{body}**{ending}   continued{ending}   #. Child{final_ending}"));
        let moved = move_block_to(&doc, &[text(doc.source(), "Move")], Target::LastChild(0));
        prop_assert!(!moved.edits.is_empty());
        let nested = apply(&doc, &moved);
        prop_assert_eq!(visible_payload(&nested), visible_payload(&doc));
        let promoted = promote(&nested, &moved.selections);
        prop_assert!(!promoted.edits.is_empty());
        let root = apply(&nested, &promoted);
        prop_assert_eq!(visible_payload(&root), visible_payload(&doc));
        prop_assert_eq!(&root.source()[promoted.selections[0].anchor..promoted.selections[0].head], "Move");
    }

}

#[test]
fn a_paragraph_moves_beside_prose_without_joining_it_or_leaving_a_gap() {
    let source = "# Title\n\n**Date:** 1 May\\\n**Buyer:** Juniper\n\nThis agreement.\n\n|= A |\n";
    let doc = parse(source);
    let moved = source.find("This").unwrap();
    let block = source.find("**Date").unwrap();
    let expected =
        "# Title\n\nThis agreement.\n\n**Date:** 1 May\\\n**Buyer:** Juniper\n\n|= A |\n";
    check(
        source,
        &[sel(moved, moved)],
        |doc, s| move_block_to(doc, s, Target::Before(block)),
        expected,
        &[sel(block, block)],
    );
    // The paragraph already follows that block: nothing changes.
    let preceding = source.find("**Buyer").unwrap();
    let change = move_block_to(&doc, &[sel(moved, moved)], Target::After(preceding));
    assert!(change.edits.is_empty());
}

proptest! {
    #[test]
    fn moving_a_paragraph_keeps_every_paragraph_and_the_row_count(
        bodies in prop::collection::vec("[a-z]{1,6}", 2..8),
        gaps in prop::collection::vec(1..4usize, 8),
        moved in any::<prop::sample::Index>(),
        target in any::<prop::sample::Index>(),
        before in any::<bool>(),
        final_ending in any::<bool>(),
    ) {
        let mut source = String::new();
        let mut starts = Vec::new();
        for (index, body) in bodies.iter().enumerate() {
            if index > 0 {
                source.push_str(&"\n".repeat(gaps[index] + 1));
            }
            starts.push(source.len());
            source.push_str(body);
        }
        if final_ending {
            source.push('\n');
        }
        let doc = parse(&source);
        let from = starts[moved.index(starts.len())];
        let at = starts[target.index(starts.len())];
        let target = if before { Target::Before(at) } else { Target::After(at) };
        let change = move_block_to(&doc, &[sel(from, from)], target);
        let result = apply(&doc, &change);
        let paragraphs = |doc: &Document| {
            let mut texts: Vec<_> = doc
                .blocks()
                .filter(|block| block.kind() == folio_format::Kind::Paragraph)
                .map(|block| block.text().trim_end().to_owned())
                .collect();
            texts.sort();
            texts
        };
        // No paragraph joins another, and no blank rows appear or vanish.
        prop_assert_eq!(paragraphs(&result), paragraphs(&doc));
        let rows = |text: &str| text.split('\n').count();
        prop_assert_eq!(rows(result.source()), rows(&source), "{:?} -> {:?}", source, result.source());
    }
}

proptest! {
    #[test]
    fn moves_in_mixed_documents_keep_each_physical_prose_line(
        kinds in prop::collection::vec(0..5usize, 3..9),
        crlf in any::<bool>(),
        terminal_end in any::<bool>(),
    ) {
        use folio_format::Kind;

        let ending = if crlf { "\r\n" } else { "\n" };
        let mut lines = vec!["# Top".to_owned(), "Opening prose".to_owned(), String::new()];
        for (index, kind) in kinds.into_iter().enumerate() {
            match kind {
                0 => lines.push(format!("## Heading {index}")),
                1 => {
                    lines.push(format!("#. Clause {index}"));
                    lines.push(format!("   Item prose {index}"));
                }
                2 => lines.push(String::new()),
                _ => lines.push(format!("Prose {index}")),
            }
        }
        let mut source = lines.join(ending);
        if terminal_end {
            source.push_str(ending);
        }
        let doc = parse(&source);
        let locations: Vec<_> = doc.blocks().flat_map(|node| std::iter::once(node).chain(node.descendants())).filter(|node| {
            matches!(node.kind(), Kind::Paragraph | Kind::Heading(_) | Kind::Clause)
        }).map(|node| node.span().start).collect();
        let prose_lines = |doc: &Document| {
            let mut text: Vec<_> = doc.blocks().flat_map(|node| std::iter::once(node).chain(node.descendants()))
                .filter(|node| node.kind() == Kind::Paragraph)
                .map(|node| node.text().trim_start_matches([' ', '\t']).trim_end_matches(['\r', '\n']).to_owned())
                .collect();
            text.sort();
            text
        };
        let expected = prose_lines(&doc);
        for &start in &locations {
            for at in locations.iter().copied().chain(
                source.match_indices(ending).filter_map(|(end, _)| {
                    let start = end + ending.len();
                    source[start..].starts_with(ending).then_some(start)
                }),
            ) {
                for target in [Target::Before(at), Target::After(at)] {
                    let change = move_block_to(&doc, &[sel(start, start)], target);
                    let moved = apply(&doc, &change);
                    let actual = prose_lines(&moved);
                    prop_assert_eq!(actual.as_slice(), expected.as_slice());
                }
            }
        }
    }
}
