#[path = "commands/case.rs"]
mod case;
#[path = "commands/cells.rs"]
mod cells;
#[path = "commands/checkbox.rs"]
mod checkbox;
#[path = "commands/clean.rs"]
mod clean;
#[path = "commands/convert.rs"]
mod convert;
#[path = "commands/copied.rs"]
mod copied;
#[path = "commands/footnote.rs"]
mod footnote;
#[path = "commands/list.rs"]
mod list;
#[path = "commands/look.rs"]
mod look;
#[path = "commands/movement.rs"]
mod movement;
#[path = "commands/numbering.rs"]
mod numbering;
#[path = "commands/table.rs"]
mod table;

use folio_format::commands::{
    BlockStyle, Change, Direction, InlineStyle, Scope, Selection, Target, ToggleState, block_state,
    clear_formatting, crop_figure, demote, design_running, freeze_numbers, indent, inline_state,
    insert_contents, insert_cross_reference, insert_horizontal_line, insert_link,
    insert_page_break, insert_repeat, insert_table, make_automatic, move_block, move_block_to,
    order_marks, promote, renumber, set_alignment, set_block, set_figure_attributes, set_link,
    set_start, set_words, set_words_of, start_state, toggle_box, toggle_inline,
};
use folio_format::{
    BlockAlignment, Document, Kind, Node, NumberingStyle, RunKind, RunningPages, TextRole,
    TextStyle, parse,
};
use proptest::prelude::*;

fn sel(anchor: usize, head: usize) -> Selection {
    Selection { anchor, head }
}

fn apply(doc: &Document, change: &Change) -> Document {
    assert!(
        change
            .edits
            .windows(2)
            .all(|pair| pair[0].0.end <= pair[1].0.start)
    );
    let mut source = doc.source().to_owned();
    let mut incremental = parse(&source);
    let mut undo = Vec::new();
    for (range, replacement) in change.edits.iter().rev() {
        undo.push((
            range.start..range.start + replacement.len(),
            source[range.clone()].to_owned(),
        ));
        source.replace_range(range.clone(), replacement);
        incremental.edit(range.clone(), replacement).unwrap();
    }
    assert_eq!(incremental, parse(&source), "source {source:?}");
    let (mut original_at, mut result_at) = (0, 0);
    for (range, replacement) in &change.edits {
        let gap_end = result_at + range.start - original_at;
        assert_eq!(
            &doc.source()[original_at..range.start],
            &source[result_at..gap_end]
        );
        result_at = gap_end + replacement.len();
        original_at = range.end;
    }
    assert_eq!(&source[result_at..], &doc.source()[original_at..]);
    for selection in &change.selections {
        assert!(source.is_char_boundary(selection.anchor));
        assert!(source.is_char_boundary(selection.head));
    }
    for (range, replacement) in undo.into_iter().rev() {
        incremental.edit(range, &replacement).unwrap();
    }
    assert_eq!(&incremental, doc);
    for (range, replacement) in change.edits.iter().rev() {
        incremental.edit(range.clone(), replacement).unwrap();
    }
    assert_eq!(incremental, parse(&source));
    incremental
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(160))]
    #[test]
    fn commands_keep_unselected_boundaries_and_physical_endings(
        lines in prop::collection::vec((
            prop::sample::select(vec!["#. ", "7. ", "   #. ", "- ", "# ", "> ", "", "| "]),
            fragment(),
            any::<bool>(),
        ), 2..12),
        a in any::<usize>(),
        b in any::<usize>(),
        t in any::<usize>(),
    ) {
        const PREFIX: &str = "\u{feff}[line]\r\n\n";
        const SUFFIX: &str = "\nAfter\u{a0}אב\r\n";
        let mut source = PREFIX.to_owned();
        for (marker, body, crlf) in lines {
            source.push_str(marker);
            source.push_str(body);
            source.push_str(if crlf { "\r\n" } else { "\n" });
        }
        source.push_str("![Alt](asset.png) {width=60%}\r\n");
        let last = source.len();
        source.push_str(SUFFIX);
        let doc = parse(&source);
        let positions: Vec<_> = source.char_indices()
            .filter(|&(at, ch)| PREFIX.len() <= at && at < last &&
                !(ch == '\n' && source.as_bytes()[at - 1] == b'\r'))
            .map(|(at, _)| at)
            .collect();
        let selections = [sel(positions[a % positions.len()], positions[b % positions.len()])];
        let [selection] = selections;
        let targets: Vec<_> = doc.blocks()
            .map(|node| node.span().start)
            .filter(|at| (PREFIX.len()..last).contains(at))
            .collect();
        let target = targets[t % targets.len()];
        let style = NumberingStyle::default();
        let endings = |source: &str| source.match_indices('\n').map(|(at, _)| {
            source.as_bytes().get(at.wrapping_sub(1)) == Some(&b'\r')
        }).collect::<Vec<_>>();
        let stable = [
            toggle_inline(&doc, &selections, InlineStyle::Bold),
            toggle_inline(&doc, &selections, InlineStyle::Italic),
            toggle_inline(&doc, &selections, InlineStyle::Underline),
            toggle_inline(&doc, &selections, InlineStyle::Strike),
            toggle_inline(&doc, &selections, InlineStyle::Highlight),
            toggle_inline(&doc, &selections, InlineStyle::Code),
            toggle_inline(&doc, &selections, InlineStyle::Subscript),
            toggle_inline(&doc, &selections, InlineStyle::Superscript),
            clear_formatting(&doc, &selections),
            set_block(&doc, &selections, BlockStyle::Heading(2)),
            set_block(&doc, &selections, BlockStyle::Normal),
            set_block(&doc, &selections, BlockStyle::Quote),
            set_block(&doc, &selections, BlockStyle::Bullet),
            set_block(&doc, &selections, BlockStyle::Clause),
            set_block(&doc, &selections, BlockStyle::NumberedLiteral),
            indent(&doc, &selections, false),
            indent(&doc, &selections, true),
            set_alignment(&doc, &selections, Some(BlockAlignment::Right)),
            set_start(&doc, &selections, Some(5)),
            set_start(&doc, &selections, None),
            set_figure_attributes(&doc, source.rfind("![Alt]").unwrap(), Some(30), None),
            insert_link(&doc, selection, "https://example.test"),
            insert_cross_reference(&doc, selection, target, |_| false),
            renumber(&doc, Scope::Selection(selections.to_vec())),
            freeze_numbers(&doc, Scope::Selection(selections.to_vec()), &style),
            make_automatic(&doc, Scope::Selection(selections.to_vec()), &style),
        ];
        let original_endings = endings(&source);
        for change in stable {
            let result = apply(&doc, &change);
            prop_assert!(result.source().starts_with(PREFIX), "{change:?}");
            prop_assert!(result.source().ends_with(SUFFIX), "{change:?}");
            prop_assert_eq!(endings(result.source()), &original_endings[..], "{:?}", change);
        }
        for change in [
            insert_horizontal_line(&doc, selection),
            insert_page_break(&doc, selection),
            insert_contents(&doc, selection),
        ] {
            let result = apply(&doc, &change);
            prop_assert!(result.source().starts_with(PREFIX), "{change:?}");
            prop_assert!(result.source().ends_with(SUFFIX), "{change:?}");
        }
        for change in [
            move_block(&doc, &selections, Direction::Up),
            move_block(&doc, &selections, Direction::Down),
            move_block_to(&doc, &selections, Target::Before(target)),
            move_block_to(&doc, &selections, Target::After(target)),
            move_block_to(&doc, &selections, Target::LastChild(target)),
            promote(&doc, &selections),
            demote(&doc, &selections),
        ] {
            let result = apply(&doc, &change);
            prop_assert!(result.source().starts_with(PREFIX), "{change:?}");
            // Moving a heading can also move the section containing After.
            prop_assert_eq!(result.source().matches("After\u{a0}אב").count(), 1);
        }
    }
}

fn check(
    source: &str,
    before: &[Selection],
    command: impl FnOnce(&Document, &[Selection]) -> Change,
    expected: &str,
    after: &[Selection],
) {
    let doc = parse(source);
    let change = command(&doc, before);
    assert_eq!(apply(&doc, &change).source(), expected, "source {source:?}");
    assert_eq!(change.selections, after, "source {source:?}");
}

#[test]
fn script_toggles_preserve_text_and_line_endings() {
    use InlineStyle::{Subscript, Superscript};

    for (style, source, before, expected, after) in [
        (Superscript, "x2\r\n", sel(1, 2), "x^2^\r\n", sel(2, 3)),
        (Subscript, "H2O", sel(2, 1), "H~2~O", sel(3, 2)),
        (Superscript, "H~2~O", sel(2, 2), "H^2^O", sel(2, 2)),
        (Subscript, "x^2^", sel(3, 3), "x~2~", sel(3, 3)),
        (Superscript, "x^2^", sel(2, 2), "x2", sel(1, 1)),
        (Subscript, "H~2~O", sel(3, 3), "H2O", sel(2, 2)),
        (
            Superscript,
            "a b\r\nc",
            sel(0, 6),
            "^a\\ b^\r\n^c^",
            sel(1, 10),
        ),
        (Subscript, "~a\\ b~", sel(1, 5), "a b", sel(0, 3)),
        (Superscript, "a ", sel(2, 2), "a ^^", sel(3, 3)),
        (Subscript, "a ", sel(2, 2), "a ~~", sel(3, 3)),
    ] {
        check(
            source,
            &[before],
            |doc, s| toggle_inline(doc, s, style),
            expected,
            &[after],
        );
    }

    let state = inline_state(&parse("x^2^ H~2~O"), &[sel(2, 2)]);
    assert_eq!(state.superscript, ToggleState::On);
    assert_eq!(state.subscript, ToggleState::Off);
    let state = inline_state(&parse("x^2^ H~2~O"), &[sel(7, 7)]);
    assert_eq!(state.superscript, ToggleState::Off);
    assert_eq!(state.subscript, ToggleState::On);
}

#[test]
fn figure_attributes_edit_only_the_group_and_keep_selection() {
    let figure = "![Café](assets/x.png \"Exhibit {A}\")";
    for ending in ["", "\n", "\r\n"] {
        for (old, width, alignment, new) in [
            (
                "",
                Some(60),
                Some(BlockAlignment::Center),
                " {width=60% align=center}",
            ),
            (
                " { align=right\t#fig-1  width=060%\t}",
                Some(60),
                Some(BlockAlignment::Center),
                " { align=center\t#fig-1  width=060%\t}",
            ),
            (
                " {#fig-1\twidth=060%  align=center}",
                Some(30),
                Some(BlockAlignment::Center),
                " {#fig-1\twidth=30%  align=center}",
            ),
            (
                " {#fig-1\t}",
                Some(100),
                Some(BlockAlignment::Right),
                " {#fig-1 width=100% align=right\t}",
            ),
            (
                " {\twidth=060%\t#fig-1  align=right  }",
                None,
                None,
                " {\t#fig-1  }",
            ),
            (" {width=60% align=center}", None, None, ""),
            (
                " {#fig-1 align=center width=060%}",
                Some(60),
                Some(BlockAlignment::Center),
                " {#fig-1 align=center width=060%}",
            ),
            ("", None, None, ""),
        ] {
            let source = format!("\u{feff}{figure}{old}{ending}");
            let expected = format!("\u{feff}{figure}{new}{ending}");
            let doc = parse(&source);
            let change = set_figure_attributes(&doc, 3, width, alignment);
            assert_eq!(apply(&doc, &change).source(), expected);
            assert_eq!(change.selections, [sel(3, 3)]);
            assert_eq!(change.edits.is_empty(), old == new);
            for (range, _) in change.edits {
                assert!(range.start >= 3 + figure.len());
                assert!(range.end <= source.len() - ending.len());
            }
        }
    }

    let doc = parse("![Alt](a.png)\n\nParagraph");
    let mut source = doc.source().to_owned();
    for (crop, width, group) in [
        ([100, 0, 55, 0], None, " {crop=10,0,5.5,0}"),
        ([0, 250, 55, 0], Some(30), " {crop=0,25,5.5,0 width=30%}"),
        ([0; 4], Some(40), " {width=40%}"),
        ([0, 0, 0, 1], None, " {crop=0,0,0,0.1}"),
        ([0, 600, 0, 400], None, " {crop=0,0,0,0.1}"),
        ([0; 4], None, ""),
    ] {
        let [top, right, bottom, left] = crop;
        let crop = folio_format::Crop {
            top,
            right,
            bottom,
            left,
        };
        source = crop_figure(&parse(&source), 0, crop, width).apply(&source);
        assert_eq!(source, format!("![Alt](a.png){group}\n\nParagraph"));
        let figure = parse(&source).blocks().next().unwrap().crop();
        assert_eq!(figure == crop, crop.is_valid());
    }
    for (position, width) in [(0, 0), (0, 101), (3, 60), (15, 60)] {
        let change = set_figure_attributes(&doc, position, Some(width), None);
        assert!(change.edits.is_empty());
        assert_eq!(change.selections, [sel(position, position)]);
    }
}

proptest! {
    #[test]
    fn figure_attributes_reparse_with_requested_values(
        old_width in prop::option::of(1u8..=100),
        width in prop::option::of(1u8..=100),
        old_alignment in prop::sample::select(vec![None, Some(BlockAlignment::Center), Some(BlockAlignment::Right)]),
        alignment in prop::sample::select(vec![None, Some(BlockAlignment::Center), Some(BlockAlignment::Right)]),
        ending in prop::sample::select(vec!["\n", "\r\n"]),
    ) {
        let source = format!("Prelude{ending}{ending}![A](a.png) {{#fig}}{ending}{ending}Next");
        let doc = parse(&source);
        let start = source.find("![").unwrap();
        let doc = apply(&doc, &set_figure_attributes(&doc, start, old_width, old_alignment));
        let updated = apply(&doc, &set_figure_attributes(&doc, start, width, alignment));
        let figure = updated.blocks().find(|node| node.kind() == Kind::Figure).unwrap();
        prop_assert_eq!(figure.width(), width);
        prop_assert_eq!(figure.alignment(), alignment);
        prop_assert_eq!(figure.label(), Some("fig"));
    }
}

#[test]
fn inline_delimiters_and_selection_bias() {
    for (style, delimiter) in [
        (InlineStyle::Bold, "**"),
        (InlineStyle::Italic, "*"),
        (InlineStyle::Underline, "__"),
        (InlineStyle::Strike, "~~"),
        (InlineStyle::Highlight, "=="),
        (InlineStyle::Code, "`"),
    ] {
        let width = delimiter.len();
        let styled = format!("{delimiter}Café{delimiter}");
        check(
            "Café",
            &[sel(5, 0)],
            |doc, s| toggle_inline(doc, s, style),
            &styled,
            &[sel(5 + width, width)],
        );
        check(
            &styled,
            &[sel(5 + width, width)],
            |doc, s| toggle_inline(doc, s, style),
            "Café",
            &[sel(5, 0)],
        );
    }
    check(
        "text ",
        &[sel(0, 5)],
        |doc, s| toggle_inline(doc, s, InlineStyle::Bold),
        "**text** ",
        &[sel(2, 9)],
    );
    check(
        "**one two three**",
        &[sel(6, 9)],
        |doc, s| toggle_inline(doc, s, InlineStyle::Bold),
        "**one** two **three**",
        &[sel(8, 11)],
    );
    check(
        "one *two three*",
        &[sel(0, 8)],
        |doc, s| toggle_inline(doc, s, InlineStyle::Bold),
        "**one *two*** *three*",
        &[sel(2, 10)],
    );
    check(
        "a * b",
        &[sel(0, 5)],
        |doc, s| toggle_inline(doc, s, InlineStyle::Bold),
        "**a * b**",
        &[sel(2, 7)],
    );
    check(
        "a** b",
        &[sel(0, 5)],
        |doc, s| toggle_inline(doc, s, InlineStyle::Bold),
        "**a\\** b**",
        &[sel(2, 8)],
    );
    check(
        "pi: \\*x\\*",
        &[sel(4, 9)],
        |doc, s| toggle_inline(doc, s, InlineStyle::Code),
        "pi: `*x*`",
        &[sel(5, 8)],
    );
}

#[test]
fn preserve_escapes_and_styles_at_lexical_boundaries() {
    check(
        "a\\`b",
        &[sel(0, 4)],
        |doc, s| toggle_inline(doc, s, InlineStyle::Code),
        "`a```b`",
        &[sel(1, 6)],
    );
    check(
        "\\1. prose",
        &[sel(1, 3)],
        |doc, s| toggle_inline(doc, s, InlineStyle::Bold),
        "**1.** prose",
        &[sel(2, 4)],
    );
    check(
        "**# prose**",
        &[sel(2, 9)],
        clear_formatting,
        "\\# prose",
        &[sel(1, 8)],
    );
    check(
        "_ordinary_",
        &[sel(1, 2)],
        |doc, s| toggle_inline(doc, s, InlineStyle::Underline),
        "\\___o__rdinary_",
        &[sel(4, 5)],
    );
    check(
        "*first\nsecond*",
        &[sel(1, 13)],
        |doc, s| toggle_inline(doc, s, InlineStyle::Bold),
        "***first**\n**second***",
        &[sel(3, 19)],
    );
    check(
        "The {{buyer}} agrees.",
        &[sel(6, 11)],
        |doc, s| toggle_inline(doc, s, InlineStyle::Underline),
        "The __{{buyer}}__ agrees.",
        &[sel(8, 13)],
    );
}

#[test]
fn editing_one_span_preserves_the_spelling_of_other_spans() {
    check(
        "**one****two** and three",
        &[sel(19, 24)],
        |doc, s| toggle_inline(doc, s, InlineStyle::Italic),
        "**one****two** and *three*",
        &[sel(20, 25)],
    );
}

#[test]
fn marks_get_one_order_where_something_changes() {
    use InlineStyle::*;
    let doc = parse("Pay now.");
    for styles in [
        [Bold, Italic, Underline, Strike, Highlight],
        [Highlight, Strike, Underline, Italic, Bold],
        [Underline, Bold, Highlight, Strike, Italic],
    ] {
        let mut text = doc.source().to_owned();
        let mut selected = vec![sel(5, 5)];
        for style in styles {
            let change = toggle_inline(&parse(&text), &selected, style);
            (text, selected) = (change.apply(&text), change.selections);
        }
        assert_eq!(text, "Pay ***__~~==now==~~__***.");
    }
    // The words beside it keep their spelling, and a link stands around what only it has.
    check(
        "*__one__* two and ~~*[act](x)*~~",
        &[sel(10, 13)],
        |doc, s| toggle_inline(doc, s, Bold),
        "*__one__* **two** and ~~*[act](x)*~~",
        &[sel(12, 15)],
    );
    let ordered = |source: &str| {
        let edits = order_marks(&parse(source), &[0..source.len()]);
        let mut text = source.to_owned();
        for (range, new) in edits.iter().rev() {
            text.replace_range(range.clone(), new);
        }
        text
    };
    for (source, expected) in [
        (
            "*__one__* and ~~*[act](x)*~~",
            "*__one__* and [*~~act~~*](x)",
        ),
        (
            "**See** [**the act**](x) **now**",
            "**See [the act](x) now**",
        ),
        ("**one****two** x", "**onetwo** x"),
        ("| __**a**__ | b |", "| **__a__** | b |"),
        ("***one** two*", "***one** two*"),
    ] {
        assert_eq!(ordered(source), expected);
        assert_eq!(ordered(expected), expected);
    }
}

#[test]
fn inline_carets_and_multiple_ranges() {
    check(
        "Pay now.",
        &[sel(5, 5)],
        |doc, s| toggle_inline(doc, s, InlineStyle::Bold),
        "Pay **now**.",
        &[sel(7, 7)],
    );
    check(
        "Pay ",
        &[sel(4, 4), sel(4, 4)],
        |doc, s| toggle_inline(doc, s, InlineStyle::Bold),
        "Pay ****",
        &[sel(6, 6), sel(6, 6)],
    );
    check(
        "one **two** three",
        &[sel(0, 3), sel(11, 17)],
        |doc, s| toggle_inline(doc, s, InlineStyle::Bold),
        "**one two three**",
        &[sel(2, 5), sel(9, 15)],
    );
    check(
        "**one** two\n\nthree",
        &[sel(2, 5), sel(18, 8)],
        |doc, s| toggle_inline(doc, s, InlineStyle::Bold),
        "one **two**\n\n**three**",
        &[sel(0, 3), sel(20, 6)],
    );
    check(
        "**one**two",
        &[sel(7, 10)],
        |doc, s| toggle_inline(doc, s, InlineStyle::Bold),
        "**onetwo**",
        &[sel(5, 8)],
    );
    check(
        "**[one two](ref)**",
        &[sel(7, 10)],
        clear_formatting,
        "[**one** two](ref)",
        &[sel(9, 12)],
    );
}

#[test]
fn clear_and_report_inline_state() {
    check(
        "**one *two* three**",
        &[sel(7, 10)],
        clear_formatting,
        "**one** two **three**",
        &[sel(8, 11)],
    );
    check(
        "# __bold__ **yes** {#stay}",
        &[sel(0, 26)],
        clear_formatting,
        "# bold yes {#stay}",
        &[sel(0, 18)],
    );
    let doc = parse("**bold** and *italic*");
    assert_eq!(inline_state(&doc, &[sel(3, 3)]).bold, ToggleState::On);
    assert_eq!(inline_state(&doc, &[sel(0, 20)]).bold, ToggleState::Mixed);
    assert_eq!(inline_state(&doc, &[sel(0, 8)]).italic, ToggleState::Off);
    assert_eq!(inline_state(&doc, &[sel(14, 14)]).italic, ToggleState::On);
}

#[test]
fn change_block_prefixes_without_rewriting_body() {
    check(
        "4.2 Payment {#payment}\n",
        &[sel(8, 8)],
        |doc, s| set_block(doc, s, BlockStyle::Heading(2)),
        "## 4.2 Payment {#payment}\n",
        &[sel(11, 11)],
    );
    check(
        "## 04.2. Payment {#payment}",
        &[sel(0, 27)],
        |doc, s| set_block(doc, s, BlockStyle::Clause),
        "04.2. Payment {#payment}",
        &[sel(0, 24)],
    );
    check(
        "First\n  **second** {#x}",
        &[sel(0, 22)],
        |doc, s| set_block(doc, s, BlockStyle::Heading(2)),
        "## First\n  ## **second** {#x}",
        &[sel(3, 28)],
    );
    check(
        "First\nsecond\n",
        &[sel(7, 7)],
        |doc, s| set_block(doc, s, BlockStyle::Quote),
        "First\n> second\n",
        &[sel(9, 9)],
    );
    check(
        "> First\n> second\n",
        &[sel(10, 10)],
        |doc, s| set_block(doc, s, BlockStyle::Normal),
        "> First\nsecond\n",
        &[sel(8, 8)],
    );
    check(
        "First\nsecond",
        &[sel(3, 3)],
        |doc, s| set_block(doc, s, BlockStyle::Bullet),
        "- First\nsecond",
        &[sel(5, 5)],
    );
    check(
        "First {start=007}",
        &[sel(3, 3)],
        |doc, s| set_block(doc, s, BlockStyle::Clause),
        "#. First {start=007}",
        &[sel(6, 6)],
    );
    check(
        "#. First {start=007}",
        &[sel(6, 6)],
        |doc, s| set_block(doc, s, BlockStyle::NumberedLiteral),
        "1. First {start=007}",
        &[sel(6, 6)],
    );
    check(
        "# One\n\n## Two",
        &[sel(0, 13)],
        |doc, s| set_block(doc, s, BlockStyle::Normal),
        "One\n\nTwo",
        &[sel(0, 8)],
    );
    let doc = parse("# One\n\n## Two");
    assert_eq!(
        block_state(&doc, &[sel(3, 3)]),
        Some(BlockStyle::Heading(1))
    );
    assert_eq!(block_state(&doc, &[sel(4, 10)]), None);
}

#[test]
fn words_of_lines_are_set_changed_and_taken_away() {
    let word = |name, value: Option<&str>| [(name, value.map(str::to_owned))];
    let cases = [
        ("Body", word("above", Some("6")), "Body {above=6}"),
        (
            "# Body  {#a  above=6}",
            word("above", Some("12")),
            "# Body  {#a  above=12}",
        ),
        ("- Body {above=6 #a}", word("above", None), "- Body {#a}"),
        ("Body {above=6}", word("above", None), "Body"),
        (
            "Body {tabs=\"8 center\" xx=1}",
            word("tabs", Some("4, 9 right dots")),
            "Body {tabs=\"4, 9 right dots\" xx=1}",
        ),
        ("> Body", word("above", Some("6")), "> Body"),
    ];
    for (source, words, expected) in cases {
        let doc = parse(source);
        let change = set_words(&doc, &[sel(3, 3)], &words);
        assert_eq!(apply(&doc, &change).source(), expected);
        assert_eq!(change.selections, [sel(3, 3)]);
    }
    let doc = parse("[text] {at=1,1 fill=red}\n  One\nTwo\n[line]");
    let fill = word("fill", Some("blue"));
    let of = |at| apply(&doc, &set_words(&doc, &[sel(at, at)], &fill));
    let after = "[text] {at=1,1 fill=blue}\n  One\nTwo\n[line]";
    assert_eq!(of(3).source(), after);
    let after = "[text] {at=1,1 fill=red}\n  One {fill=blue}\nTwo\n[line]";
    assert_eq!(of(29).source(), after);
    let border = set_words(&doc, &[sel(36, 36)], &word("border", Some("thin")));
    let after = "[text] {at=1,1 fill=red}\n  One\nTwo\n[line] {border=thin}";
    assert_eq!(apply(&doc, &border).source(), after);

    // A box that is selected gets the colour itself, and a line in it only its own.
    let doc = parse("::: box {padding=4}\nOne\n:::\nTwo");
    let of = |from, to| apply(&doc, &set_words(&doc, &[sel(from, to)], &fill));
    let boxed = "::: box {padding=4 fill=blue}\nOne\n:::\nTwo";
    assert_eq!(of(0, 25).source(), boxed);
    assert_eq!(of(3, 3).source(), boxed);
    let line = "::: box {padding=4}\nOne {fill=blue}\n:::\nTwo";
    assert_eq!(of(21, 21).source(), line);

    let doc = parse("[header]\n  One\n[text] {at=1,1}\n");
    let edit = set_words_of(&doc, 0, &word("pages", Some("first"))).unwrap();
    assert_eq!(edit, (8..8, " {pages=first}".into()));
    let edit = set_words_of(&doc, 15, &word("at", Some("2,3"))).unwrap();
    assert_eq!(edit, (21..30, " {at=2,3}".into()));
}

#[test]
fn a_picture_in_a_line_gets_its_group_right_behind_it() {
    let box_of = |source: &str| {
        let words = [("box", Some("3x1".to_owned()))];
        set_words_of(&parse(source), 2, &words).unwrap()
    };
    assert_eq!(box_of("A ![b](c.png) d"), (13..13, "{box=3x1}".into()));
    assert_eq!(
        box_of("A ![b](c.png){box=1x1} d"),
        (13..22, "{box=3x1}".into())
    );
}

#[test]
fn headers_and_text_boxes_are_started_and_found_again() {
    let design = |is_header, pages, line: &'static str| {
        move |doc: &Document, s: &[Selection]| design_running(doc, is_header, pages, line, s[0])
    };
    let head = "[header]\n  Alder {align=center}\n";
    check(
        "Body",
        &[sel(2, 2)],
        design(true, RunningPages::All, "Alder {align=center}"),
        &format!("{head}Body"),
        &[sel(16, 16)],
    );
    let footer = design(false, RunningPages::First, "");
    let both = format!("{head}[footer] {{pages=first}}\n  \nBody");
    let caret = head.len() + 25;
    check(
        &format!("{head}Body"),
        &[sel(33, 33)],
        footer,
        &both,
        &[sel(caret, caret)],
    );
    // One that is there is only gone to.
    let doc = parse(&both);
    let change = design(true, RunningPages::All, "New")(&doc, &[sel(0, 0)]);
    assert!(change.edits.is_empty());
    assert_eq!(change.selections, [sel(16, 16)]);

    // In a header it is one of the lines that this holds.
    check(
        "[header]\n  One\n  Two\nBody",
        &[sel(14, 14)],
        |doc, s| insert_table(doc, s[0], "|= |\n| |"),
        "[header]\n  One\n  |= |\n  | |\n  Two\nBody",
        &[sel(28, 28)],
    );
    let doc = parse("[header]\n  One\nBody");
    assert!(insert_page_break(&doc, sel(14, 14)).edits.is_empty());
}

#[test]
fn block_edits_keep_adjacent_blocks_and_unsupported_attributes_intact() {
    check(
        "First\n# Second",
        &[sel(10, 10)],
        |doc, s| set_block(doc, s, BlockStyle::Normal),
        "First\nSecond",
        &[sel(8, 8)],
    );
    check(
        "# - Body",
        &[sel(4, 8)],
        |doc, s| set_block(doc, s, BlockStyle::Normal),
        "\\- Body",
        &[sel(3, 7)],
    );
    check(
        "Body {#label}",
        &[sel(1, 1)],
        |doc, s| set_block(doc, s, BlockStyle::Quote),
        "Body {#label}",
        &[sel(1, 1)],
    );
    check(
        "Body {#label}",
        &[sel(1, 1)],
        |doc, s| set_block(doc, s, BlockStyle::Bullet),
        "- Body {#label}",
        &[sel(3, 3)],
    );
    check(
        "\n",
        &[sel(0, 0)],
        |doc, s| set_block(doc, s, BlockStyle::Heading(1)),
        "# \n",
        &[sel(2, 2)],
    );
    check(
        "",
        &[sel(0, 0)],
        |doc, s| set_block(doc, s, BlockStyle::Heading(2)),
        "## ",
        &[sel(3, 3)],
    );
}

#[test]
fn applying_a_heading_to_a_crlf_blank_preserves_its_terminator() {
    check(
        "Before\n \t\r\nAfter",
        &[sel(9, 9)],
        |doc, s| set_block(doc, s, BlockStyle::Heading(1)),
        "Before\n \t# \r\nAfter",
        &[sel(11, 11)],
    );
}

#[test]
fn block_style_does_not_insert_separator_before_untouched_indented_prose() {
    let source = "First\r\n    Second\n";
    check(
        source,
        &[sel(1, 1)],
        |doc, s| set_block(doc, s, BlockStyle::Clause),
        source,
        &[sel(1, 1)],
    );
}

#[test]
fn alignment_changes_only_the_attribute_class() {
    check(
        "#. Pay {start=007\t align=right  #x}\r\nNext line\n",
        &[sel(3, 6)],
        |doc, s| set_alignment(doc, s, Some(BlockAlignment::Justify)),
        "#. Pay {start=007\t align=justify  #x}\r\nNext line\n",
        &[sel(3, 6)],
    );
    check(
        "Pay {#x align=right}",
        &[sel(1, 1)],
        |doc, s| set_alignment(doc, s, Some(BlockAlignment::Center)),
        "Pay {#x align=center}",
        &[sel(1, 1)],
    );
    check(
        "#. Pay {start=007\t align=center  #x}",
        &[sel(3, 6)],
        |doc, s| set_alignment(doc, s, None),
        "#. Pay {start=007  #x}",
        &[sel(3, 6)],
    );
    check(
        "Pay {align=right}",
        &[sel(0, 3)],
        |doc, s| set_alignment(doc, s, None),
        "Pay",
        &[sel(0, 3)],
    );
    check(
        "Pay  \n",
        &[sel(2, 2)],
        |doc, s| set_alignment(doc, s, Some(BlockAlignment::Right)),
        "Pay   {align=right}\n",
        &[sel(2, 2)],
    );
}

#[test]
fn indent_and_outdent_move_item_subtrees() {
    check(
        "- First\n#. Second\n   - Child\n",
        &[sel(13, 13)],
        |doc, s| indent(doc, s, false),
        "- First\n  #. Second\n     - Child\n",
        &[sel(15, 15)],
    );
    check(
        "- First\n  #. Second\n     - Child\n",
        &[sel(15, 15)],
        |doc, s| indent(doc, s, true),
        "- First\n#. Second\n   - Child\n",
        &[sel(13, 13)],
    );
    check(
        "- First\n\n- Second\n",
        &[sel(13, 13)],
        |doc, s| indent(doc, s, false),
        "- First\n\n- Second\n",
        &[sel(13, 13)],
    );
    check(
        "- First\n\t- Child\n\t  Child text\n",
        &[sel(12, 12)],
        |doc, s| indent(doc, s, true),
        "- First\n- Child\n  Child text\n",
        &[sel(11, 11)],
    );
}

#[test]
fn a_link_gets_another_address_or_leaves_only_its_text() {
    let source = "See [the **terms**](https://a.test \"Title\"), or not.";
    check(
        source,
        &[sel(8, 8)],
        |doc, s| set_link(doc, s[0], Some("https://b.test/(x)")),
        "See [the **terms**](https://b.test/\\(x\\) \"Title\"), or not.",
        &[sel(8, 8)],
    );
    check(
        source,
        &[sel(8, 8)],
        |doc, s| set_link(doc, s[0], None),
        "See the **terms**, or not.",
        &[sel(7, 7)],
    );
}

#[test]
fn what_goes_before_a_heading_leaves_it_a_heading() {
    for source in ["# Scope\n", "- Scope\n", "**Scope**\n"] {
        check(
            &format!("One\n{source}"),
            &[sel(6, 6)],
            |doc, s| insert_page_break(doc, s[0]),
            &format!("One\n[page break]\n{source}"),
            &[sel(17, 17)],
        );
    }
}

#[test]
fn insert_links_and_page_breaks() {
    check(
        "The **terms** apply",
        &[sel(11, 6)],
        |doc, s| insert_link(doc, s[0], "#terms"),
        "The **[terms](#terms)** apply",
        &[sel(12, 7)],
    );
    check(
        "See ",
        &[sel(4, 4)],
        |doc, s| insert_link(doc, s[0], "https://example.test"),
        "See [https://example.test](https://example.test)",
        &[sel(25, 25)],
    );
    check(
        "See [x]",
        &[sel(4, 7)],
        |doc, s| insert_link(doc, s[0], "page(2)"),
        "See [\\[x\\]](page\\(2\\))",
        &[sel(5, 10)],
    );
    // A link has no colour of its own inside it.
    for (source, from, to, after, start, end) in [
        (
            "Pay [now]{color=red}.",
            5,
            8,
            "Pay [[now](#a)]{color=red}.",
            6,
            9,
        ),
        ("Pay [now]{color=red} or", 0, 8, "[Pay now](#a) or", 1, 8),
        ("Pay [n]{color=red} or", 0, 21, "[Pay n or](#a)", 1, 9),
        (
            "Pay [now or]{color=red} later",
            9,
            29,
            "Pay [now ]{color=red}[or later](#a)",
            22,
            30,
        ),
    ] {
        check(
            source,
            &[sel(from, to)],
            |doc, s| insert_link(doc, s[0], "#a"),
            after,
            &[sel(start, end)],
        );
    }
    check(
        "[OneTwo]{color=red}",
        &[sel(4, 4)],
        |doc, s| insert_page_break(doc, s[0]),
        "[One]{color=red}\n[page break]\n[Two]{color=red}",
        &[sel(31, 31)],
    );
    check(
        "OneTwo",
        &[sel(3, 3)],
        |doc, s| insert_page_break(doc, s[0]),
        "One\n[page break]\nTwo",
        &[sel(17, 17)],
    );
    check(
        "**OneTwo**",
        &[sel(5, 5)],
        |doc, s| insert_page_break(doc, s[0]),
        "**One**\n[page break]\n**Two**",
        &[sel(23, 23)],
    );
    check(
        "One\n\nTwo",
        &[sel(5, 5)],
        |doc, s| insert_page_break(doc, s[0]),
        "One\n\n[page break]\nTwo",
        &[sel(18, 18)],
    );
    check(
        "One\nTwo\n",
        &[sel(4, 4)],
        |doc, s| insert_page_break(doc, s[0]),
        "One\n[page break]\nTwo\n",
        &[sel(17, 17)],
    );
}

#[test]
fn cross_reference_reuses_or_creates_the_target_label() {
    let after_ref = |after: &str, label: &str| {
        let end = after.find(&format!("({label})")).unwrap() + label.len() + 2;
        sel(end, end)
    };
    let refer = |target: &'static str| {
        move |doc: &Document, s: &[Selection]| {
            let at = doc.source().find(target).unwrap();
            insert_cross_reference(doc, s[0], at, |label| label == "taken")
        }
    };
    // A labelled clause keeps its label and is referred to by number.
    let source = "#. Sale {#sale}\nSee .";
    let end = source.len() - 1;
    let after = "#. Sale {#sale}\nSee [](#sale).";
    check(
        source,
        &[sel(end, end)],
        refer("#. Sale"),
        after,
        &[after_ref(after, "#sale")],
    );
    // An unlabelled clause gets a label from its first words, after any
    // other attributes, and a typed number is not part of it.
    check(
        "1. Sale and Purchase of Shares, Café\r\nSee .",
        &[sel(43, 43)],
        refer("1. Sale"),
        "1. Sale and Purchase of Shares, Café {#sale-and-purchase-of}\r\nSee [](#sale-and-purchase-of).",
        &[after_ref(
            "1. Sale and Purchase of Shares, Café {#sale-and-purchase-of}\r\nSee [](#sale-and-purchase-of).",
            "#sale-and-purchase-of",
        )],
    );
    check(
        "#. Taken {start=4}\nSee .",
        &[sel(23, 23)],
        refer("#. Taken"),
        "#. Taken {start=4 #taken-2}\nSee [](#taken-2).",
        &[after_ref(
            "#. Taken {start=4 #taken-2}\nSee [](#taken-2).",
            "#taken-2",
        )],
    );
    // An unnumbered heading is referred to by its escaped title.
    check(
        "See .\n# Fees *and* [costs]\n",
        &[sel(4, 4)],
        refer("# Fees"),
        "See [Fees and \\[costs\\]](#fees-and-costs).\n# Fees *and* [costs] {#fees-and-costs}\n",
        &[after_ref(
            "See [Fees and \\[costs\\]](#fees-and-costs).\n# Fees *and* [costs] {#fees-and-costs}\n",
            "#fees-and-costs",
        )],
    );
    // A reference to its own line goes before the new label.
    check(
        "#. Self",
        &[sel(7, 7)],
        refer("#. Self"),
        "#. Self[](#self) {#self}",
        &[after_ref("#. Self[](#self) {#self}", "#self")],
    );
    // Code cannot hold a reference, and a quote is not a target.
    check(
        "#. Sale\n`code`",
        &[sel(10, 10)],
        refer("#. Sale"),
        "#. Sale\n`code`",
        &[sel(10, 10)],
    );
    check(
        "> Quote\nSee",
        &[sel(11, 11)],
        refer("> Quote"),
        "> Quote\nSee",
        &[sel(11, 11)],
    );
}

#[test]
fn horizontal_line_is_a_line_of_its_own() {
    check(
        "OneTwo",
        &[sel(3, 3)],
        |doc, s| insert_horizontal_line(doc, s[0]),
        "One\n[line]\nTwo",
        &[sel(11, 11)],
    );
    check(
        "One\r\nTwo",
        &[sel(3, 3)],
        |doc, s| insert_horizontal_line(doc, s[0]),
        "One\r\n[line]\r\nTwo",
        &[sel(13, 13)],
    );
    check(
        "**one two**",
        &[sel(5, 5)],
        |doc, s| insert_horizontal_line(doc, s[0]),
        "**one**\n[line]\n **two**",
        &[sel(15, 15)],
    );
    check(
        "",
        &[sel(0, 0)],
        |doc, s| insert_horizontal_line(doc, s[0]),
        "[line]\n",
        &[sel(7, 7)],
    );
    // A field cannot be split.
    check(
        "a {{name}} b",
        &[sel(5, 5)],
        |doc, s| insert_horizontal_line(doc, s[0]),
        "a {{name}} b",
        &[sel(5, 5)],
    );
}

#[test]
fn contents_is_a_line_of_its_own_at_the_root() {
    check(
        "# Title\r\n\r\n#. One",
        &[sel(9, 9)],
        |doc, s| insert_contents(doc, s[0]),
        "# Title\r\n[contents]\r\n[page break]\r\n#. One",
        &[sel(35, 35)],
    );
    // A page break already there is enough.
    check(
        "A\n\n[page break]\nB",
        &[sel(2, 2)],
        |doc, s| insert_contents(doc, s[0]),
        "A\n[contents]\n[page break]\nB",
        &[sel(13, 13)],
    );
    // A document has one table of contents.
    check(
        "[contents]\nOne\n",
        &[sel(12, 12)],
        |doc, s| insert_contents(doc, s[0]),
        "[contents]\nOne\n",
        &[sel(12, 12)],
    );
    check(
        "",
        &[sel(0, 0)],
        |doc, s| insert_contents(doc, s[0]),
        "[contents]\n[page break]\n",
        &[sel(24, 24)],
    );
    // A code fence shows its lines as written.
    check(
        "```\none\n```",
        &[sel(5, 5)],
        |doc, s| insert_contents(doc, s[0]),
        "```\none\n```",
        &[sel(5, 5)],
    );
}

#[test]
fn page_break_at_whitespace_in_a_styled_span_preserves_the_words() {
    check(
        "**one two**",
        &[sel(5, 5)],
        |doc, s| insert_page_break(doc, s[0]),
        "**one**\n[page break]\n **two**",
        &[sel(21, 21)],
    );
    check(
        "",
        &[sel(0, 0)],
        |doc, s| insert_page_break(doc, s[0]),
        "[page break]\n",
        &[sel(13, 13)],
    );
}

#[test]
fn a_table_goes_on_lines_of_its_own_with_the_endings_around_it() {
    let table = "| Due |\n| 1 May |";
    let test = |source, at, after, end| {
        check(
            source,
            &[sel(at, at)],
            |doc, s| insert_table(doc, s[0], table),
            after,
            &[sel(end, end)],
        );
    };
    test("OneTwo", 3, "One\n| Due |\n| 1 May |\nTwo", 22);
    test(
        "One\r\n\r\nTwo",
        5,
        "One\r\n| Due |\r\n| 1 May |\r\nTwo",
        25,
    );
    test("One\r\n", 5, "One\r\n| Due |\r\n| 1 May |\r\n", 25);
    // Beside another table it would be a part of that.
    test("| A |\n", 6, "| A |\n", 6);
}

#[test]
fn a_repeat_goes_around_the_lines_and_what_they_hold() {
    let test = |source, from, after, there| {
        check(
            source,
            &[from],
            |doc, s| insert_repeat(doc, s[0], "Sellers"),
            after,
            &[there],
        );
    };
    let head = "::: for each seller in Sellers\n".len();
    test(
        "One\nTwo",
        sel(5, 5),
        "One\n::: for each seller in Sellers\nTwo\n:::\n",
        sel(5 + head, 5 + head),
    );
    // The lines under it go with it, and a selection that ends where a line starts leaves that.
    test(
        "#. One\r\n   Two\r\n#. Three\r\n",
        sel(3, 8),
        "::: for each seller in Sellers\r\n#. One\r\n   Two\r\n:::\r\n#. Three\r\n",
        sel(3 + head + 1, 8 + head + 1),
    );
    // Nothing repeats inside another one.
    let inside = "::: for each s in A\nOne\n:::\n";
    test(inside, sel(21, 21), inside, sel(21, 21));
}

#[test]
fn a_box_goes_around_the_lines_and_away_again() {
    let test = |source, from, after, there| {
        check(
            source,
            &[from],
            |doc, s| toggle_box(doc, s[0]),
            after,
            &[there],
        );
    };
    test(
        "One\r\nTwo\r\nThree",
        sel(1, 6),
        "::: box\r\nOne\r\nTwo\r\n:::\r\nThree",
        sel(10, 15),
    );
    test("", sel(0, 0), "::: box\n\n:::\n", sel(8, 8));
    test(
        "- A\n  B\n",
        sel(6, 6),
        "- A\n  ::: box\n  B\n  :::\n",
        sel(16, 16),
    );
    // With what repeats in it.
    let inside = "::: box {corner=4}\n::: for each s in S\nOne\n:::\n:::\nTwo";
    test(
        inside,
        sel(40, 42),
        "::: for each s in S\nOne\n:::\nTwo",
        sel(21, 23),
    );
    // None stands in another one.
    let two = "One\n::: box\nTwo\n:::\n";
    test(two, sel(0, 14), two, sel(0, 14));
}

/// The text of the document, then that of its footnotes.
fn visible(doc: &Document) -> Vec<(usize, char, TextStyle)> {
    doc.blocks()
        .flat_map(Node::visible_runs)
        .chain(doc.footnotes().flat_map(Node::note_runs))
        .filter_map(|run| match run.kind {
            RunKind::Visible(style) => Some((run.source, style)),
            RunKind::Break | RunKind::Hidden => None,
        })
        .filter(|(_, style)| style.role != TextRole::Footnote)
        .flat_map(|(source, style)| {
            doc.source()[source.clone()]
                .char_indices()
                .map(move |(offset, ch)| (source.start + offset, ch, style))
        })
        .collect()
}

fn flag(style: &mut TextStyle, which: InlineStyle) -> &mut bool {
    match which {
        InlineStyle::Bold => &mut style.bold,
        InlineStyle::Italic => &mut style.italic,
        InlineStyle::Underline => &mut style.underline,
        InlineStyle::Strike => &mut style.strike,
        InlineStyle::Highlight => &mut style.highlight,
        InlineStyle::Code => &mut style.code,
        InlineStyle::Superscript | InlineStyle::Subscript => unreachable!(),
    }
}

// Complete inline fragments use forms from the conformance corpus. Spaces
// keep adjacent fragments lexically independent, and blank lines let ranges
// cross block boundaries without introducing visible newline characters.
fn fragment() -> impl Strategy<Value = &'static str> {
    proptest::sample::select(vec![
        include_str!("../../../docs/format/corpus/inline-styles.fdoc").trim_end(),
        "**bold**",
        "***bold italic***",
        "__one **two** three__",
        "See [**here**](#part)",
        "Some \\*literal\\*",
        "An `_ordinary_` code",
        "*italic*",
        "__underline__",
        "~~strike~~",
        "==highlight==",
        "plain",
        "Café",
        "甲乙",
    ])
}

fn corpus() -> impl Strategy<Value = String> {
    let directory =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/format/corpus");
    let mut files: Vec<_> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|file| file.extension().is_some_and(|ext| ext == "fdoc"))
        .collect();
    files.sort();
    let fragments: Vec<_> = files
        .into_iter()
        .map(|file| std::fs::read_to_string(file).unwrap().replace("\r\n", "\n"))
        .filter(|source| !source.is_empty())
        .collect();
    proptest::sample::select(fragments)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: ProptestConfig::default().cases.max(512), failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn inline_transforms_preserve_text_and_other_style_flags(
        fragments in prop::collection::vec((fragment(), any::<bool>()), 1..8),
        a in any::<usize>(),
        b in any::<usize>(),
        which in 0..6usize,
    ) {
        let source: String = fragments.into_iter().map(|(fragment, break_after)| {
            format!("{fragment}{}", if break_after { "\n\n" } else { " " })
        }).collect();
        let doc = parse(&source);
        let old = visible(&doc);
        let positions: Vec<_> = old.iter().enumerate()
            .filter(|(_, (_, ch, _))| !ch.is_whitespace())
            .map(|(index, _)| index).collect();
        let left = positions[a % positions.len()];
        let right = positions[b % positions.len()];
        let (first, last) = (left.min(right), left.max(right));
        let selection = sel(old[first].0, old[last].0 + old[last].1.len_utf8());
        let target = [InlineStyle::Bold, InlineStyle::Italic, InlineStyle::Underline,
                      InlineStyle::Strike, InlineStyle::Highlight, InlineStyle::Code][which];
        let selected = &old[first..=last];
        let remove = selected.iter().all(|&(_, ch, mut style)| ch.is_whitespace() || *flag(&mut style, target));
        let mut toggled: Vec<_> = old.iter().map(|&(_, ch, style)| (ch, style)).collect();
        let mut cleared = toggled.clone();
        for (_, style) in &mut toggled[first..=last] {
            *flag(style, target) = !remove;
        }
        for (_, style) in &mut cleared[first..=last] {
            for target in [InlineStyle::Bold, InlineStyle::Italic, InlineStyle::Underline,
                           InlineStyle::Strike, InlineStyle::Highlight, InlineStyle::Code] {
                *flag(style, target) = false;
            }
        }

        for (change, expected) in [
            (toggle_inline(&doc, &[selection], target), &toggled),
            (clear_formatting(&doc, &[selection]), &cleared),
        ] {
            let new = apply(&doc, &change);
            let actual: Vec<_> = visible(&new).into_iter().map(|(_, ch, style)| (ch, style)).collect();
            prop_assert!(actual.iter().map(|(ch, _)| ch).eq(expected.iter().map(|(ch, _)| ch)),
                "source {:?}, output {:?}", source, new.source());
            // The grammar requires non-whitespace characters at delimiter
            // boundaries, so fringe whitespace can lose a style.
            prop_assert!(actual.iter().zip(expected).all(|((ch, style), (_, want))| ch.is_whitespace() || style == want),
                "source {:?}, output {:?}, selection {:?}, style {:?}, edits {:?}", source, new.source(), selection, target, change.edits);
            let result = change.selections[0];
            let after: String = visible(&new).into_iter()
                .filter(|(at, _, _)| result.anchor <= *at && *at < result.head)
                .map(|(_, ch, _)| ch).collect();
            let before: String = selected.iter().map(|(_, ch, _)| ch).collect();
            prop_assert_eq!(after, before);
        }
        // A mixed selection is lossy by the Word toggle rule. Uniform
        // selections can round trip unless their edge spaces cannot carry a mark.
        if remove || selected.iter().all(|&(_, _, mut style)| !*flag(&mut style, target)) {
            let change = toggle_inline(&doc, &[selection], target);
            let middle = apply(&doc, &change);
            let undo = toggle_inline(&middle, &change.selections, target);
            let result = apply(&middle, &undo);
            let after = visible(&result);
            prop_assert!(old.iter().filter(|(_, ch, _)| !ch.is_whitespace()).map(|(_, ch, style)| (ch, style))
                .eq(after.iter().filter(|(_, ch, _)| !ch.is_whitespace()).map(|(_, ch, style)| (ch, style))),
                "source {:?}, selection {:?}, style {:?}, middle {:?}, middle selection {:?}, result {:?}",
                source, selection, target, middle.source(), change.selections, result.source());

        }
    }

    #[test]
    fn inline_edits_keep_corpus_projections(
        source in corpus(),
        a in any::<usize>(),
        b in any::<usize>(),
        which in 0..6usize,
    ) {
        let doc = parse(&source);
        let positions: Vec<_> = source.char_indices().map(|(at, _)| at)
            .chain(std::iter::once(source.len())).collect();
        let left = a % positions.len();
        let mut right = b % positions.len();
        if left == right {
            right = (right + 1) % positions.len();
        }
        let selection = sel(positions[left], positions[right]);
        let target = [InlineStyle::Bold, InlineStyle::Italic, InlineStyle::Underline,
                      InlineStyle::Strike, InlineStyle::Highlight, InlineStyle::Code][which];
        for change in [
            toggle_inline(&doc, &[selection], target),
            clear_formatting(&doc, &[selection]),
        ] {
            let result = apply(&doc, &change);
            let before = visible(&doc);
            let after = visible(&result);
            prop_assert!(before.iter().map(|(_, ch, _)| ch).eq(after.iter().map(|(_, ch, _)| ch)),
                "source {:?}, output {:?}, selection {:?}, style {:?}", source, result.source(), selection, target);
        }
    }

    #[test]
    fn block_transform_retains_inline_content(
        fragments in prop::collection::vec(fragment(), 1..8),
        level in 1..=6u8,
        a in any::<usize>(),
        b in any::<usize>(),
    ) {
        let source = fragments.join("\n\n");
        let doc = parse(&source);
        let positions: Vec<_> = source.char_indices().map(|(at, _)| at)
            .chain(std::iter::once(source.len())).collect();
        let selection = sel(positions[a % positions.len()], positions[b % positions.len()]);
        for kind in [BlockStyle::Heading(level), BlockStyle::Quote, BlockStyle::Bullet, BlockStyle::Clause] {
            let change = set_block(&doc, &[selection], kind);
            let result = apply(&doc, &change);
            let content = |doc: &Document| visible(doc).into_iter().map(|(_, ch, style)| (ch, style)).collect::<Vec<_>>();
            prop_assert_eq!(content(&doc), content(&result));
            prop_assert_eq!(result.source().matches('\n').count(), source.matches('\n').count());
        }
    }
}

#[test]
fn start_value_is_written_into_the_attribute_group_byte_for_byte() {
    let cases: &[(&str, &str, Option<u64>, &str)] = &[
        (
            "#. Sale\n#. Price\n",
            "Price",
            Some(5),
            "#. Sale\n#. Price {start=5}\n",
        ),
        (
            "#. Price\r\nNext",
            "Price",
            Some(5),
            "#. Price {start=5}\r\nNext",
        ),
        (
            "#. Price {#price align=right}\n",
            "Price",
            Some(5),
            "#. Price {#price align=right start=5}\n",
        ),
        (
            "#. Price {start=007 #p}\r\n",
            "Price",
            Some(3),
            "#. Price {start=3 #p}\r\n",
        ),
        (
            "#. Price {start=007 #p}\r\n",
            "Price",
            Some(7),
            "#. Price {start=007 #p}\r\n",
        ),
        ("#. Price {start=5}\n", "Price", None, "#. Price\n"),
        ("#. Price {#p  start=5}\n", "Price", None, "#. Price {#p}\n"),
        ("#. Price {start=5  #p}\n", "Price", None, "#. Price {#p}\n"),
        ("#. Price\n", "Price", None, "#. Price\n"),
        ("4.2 Price\n", "Price", Some(5), "4.2 Price {start=5}\n"),
        ("## #. Price\n", "Price", Some(2), "## #. Price {start=2}\n"),
        ("- #. Price\n", "Price", Some(2), "- #. Price {start=2}\n"),
        (
            "#. Sale\n   Price paid.\n",
            "Price",
            Some(5),
            "#. Sale {start=5}\n   Price paid.\n",
        ),
        (
            "#. Sale\n   #. Price\n",
            "Price",
            Some(5),
            "#. Sale\n   #. Price {start=5}\n",
        ),
        ("Price\n", "Price", Some(5), "Price\n"),
    ];
    for &(source, at, start, expected) in cases {
        let doc = parse(source);
        let caret = source.find(at).unwrap();
        let change = set_start(&doc, &[sel(caret, caret)], start);
        assert_eq!(
            apply(&doc, &change).source(),
            expected,
            "{source:?} {start:?}"
        );
        let after = expected.find(at).unwrap();
        assert_eq!(change.selections, [sel(after, after)], "{source:?}");
    }
}

#[test]
fn start_state_reads_the_clause_at_the_selection() {
    let source = "#. Sale {start=007}\n#. Price\nPlain\n4. Typed {start=9}\n";
    let doc = parse(source);
    let at = |text: &str| {
        let caret = source.find(text).unwrap();
        start_state(&doc, &[sel(caret, caret)])
    };
    assert_eq!(at("Sale"), Some((Some(7), false)));
    assert_eq!(at("Price"), Some((None, false)));
    assert_eq!(at("Plain"), None);
    assert_eq!(at("Typed"), Some((Some(9), true)));
    assert_eq!(start_state(&doc, &[]), None);
    let both = [
        sel(3, 3),
        sel(source.find("Price").unwrap(), source.find("4.").unwrap()),
    ];
    let change = set_start(&doc, &both, Some(2));
    assert_eq!(
        apply(&doc, &change).source(),
        "#. Sale {start=2}\n#. Price {start=2}\nPlain\n4. Typed {start=9}\n"
    );
}

#[test]
fn styles_apply_in_table_cells() {
    let bold = |doc: &Document, s: &[Selection]| toggle_inline(doc, s, InlineStyle::Bold);
    let table = "|= A {align=right} |= B\\|C |\n| one \\ two | x |\n";
    let styled = "|= A {align=right} |= B\\|C |\n| **one** \\ **two** | x |\n";
    let at = table.find("one").unwrap();
    check(
        table,
        &[sel(at, at + 9)],
        bold,
        styled,
        &[sel(at + 2, at + 15)],
    );
    check(
        styled,
        &[sel(at + 2, at + 15)],
        bold,
        table,
        &[sel(at, at + 9)],
    );
    // The word at the caret, beside an escaped pipe.
    check(
        "| Bee\\|C |\n",
        &[sel(3, 3)],
        bold,
        "| **Bee**\\|C |\n",
        &[sel(5, 5)],
    );
    // A header is bold without marks, and takes the other styles.
    check(
        "|= A |\n| b |\n",
        &[sel(0, 13)],
        bold,
        "|= A |\n| **b** |\n",
        &[sel(0, 17)],
    );
    check(
        "|= A |\n",
        &[sel(3, 4)],
        |doc, s| toggle_inline(doc, s, InlineStyle::Italic),
        "|= *A* |\n",
        &[sel(4, 5)],
    );
    // Several cells at once.
    check(
        "| a | b |\n| c |< |\n",
        &[sel(0, 19)],
        bold,
        "| **a** | **b** |\n| **c** |< |\n",
        &[sel(0, 31)],
    );
}

#[test]
fn style_state_in_a_table_is_that_of_the_cell() {
    let doc = parse("|= A |\n| b | **c** |\n");
    let bold = |at| inline_state(&doc, &[sel(at, at)]).bold;
    assert_eq!(bold(3), ToggleState::On);
    assert_eq!(bold(9), ToggleState::Off);
    assert_eq!(bold(15), ToggleState::On);
    // The word at the caret ends with its line.
    check(
        "| one \\ two |\n",
        &[sel(3, 3)],
        |doc, s| toggle_inline(doc, s, InlineStyle::Bold),
        "| **one** \\ two |\n",
        &[sel(5, 5)],
    );
}

#[test]
fn the_words_of_a_contents_line_change_nothing_else() {
    let written = |source: &str, words: &[(&str, Option<&str>)]| {
        let words: Vec<_> = words
            .iter()
            .map(|(name, value)| (*name, value.map(Into::into)))
            .collect();
        let (range, text) =
            folio_format::commands::set_words_of(&parse(source), 0, &words).unwrap();
        let mut after = source.to_owned();
        after.replace_range(range, &text);
        after
    };
    let plain = "[contents]\r\n# Sale\r\n";
    let two = written(plain, &[("levels", Some("2"))]);
    assert_eq!(two, "[contents] {levels=2}\r\n# Sale\r\n");
    let both = written(&two, &[("only", Some("documents"))]);
    assert_eq!(both, "[contents] {levels=2 only=documents}\r\n# Sale\r\n");
    let only = written(&both, &[("levels", None)]);
    assert_eq!(only, "[contents] {only=documents}\r\n# Sale\r\n");
    assert_eq!(written(&only, &[("only", None)]), plain);
}
