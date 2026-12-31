mod common;

use common::check;
use folio_format::{Evaluation, Fields, Kind, NumberingStyle, compare, parse};
use proptest::prelude::*;

const FRAGMENTS: &[&str] = &[
    "",
    "a",
    "foo ",
    "甲",
    "é",
    "e\u{301}",
    "\u{a0}",
    "🧑🏽‍⚖️",
    "אב",
    "\u{feff}",
    "\0",
    "\n",
    "\r\n",
    "\r",
    "\n\n",
    "\n\t",
    " ",
    "  ",
    "\t",
    "# ",
    "####### ",
    "- ",
    "* ",
    "#. ",
    "1. ",
    "4.2 ",
    "(ab) ",
    "\\(iv) ",
    "> ",
    "> \n> ",
    "```",
    "````rs\n",
    "`",
    "`lit`",
    "\\",
    "\\\\",
    "\n[line]\n",
    "[line]\r\n",
    "[page break]",
    "[x]{color=red}",
    "[a ",
    "]{size=14}",
    " {color=blue align=center}",
    "{font=\"Courier New\"}",
    "[footnote: note]",
    "[footnote: ",
    " \\ ",
    "]",
    "|",
    "|= a |= b {align=right} |\n",
    "|\n||\n",
    "\\|",
    "![a](b \"caption\")",
    "{{include a/b.fdoc}}",
    "{{buyer}}",
    "{{=round(1.235,2)}}",
    "{{foo-bar.0}}",
    " {#label}",
    " {start=2 align=right}",
    " {#a align=center start=1}",
    " {width=60% align=center #fig}",
    " {width=101%}",
    " {..}",
    "**",
    "***",
    "*",
    "__",
    "~~",
    "==",
    "[",
    "]",
    "[text](url)",
    "[](#label)",
    "[**a**](url \"t\")",
    "<https://example.test>",
    "<b>",
    "\\[",
    "((",
    "\u{0085}",
];

fn fragment() -> impl Strategy<Value = String> {
    prop_oneof![
        8 => proptest::sample::select(FRAGMENTS).prop_map(str::to_owned),
        1 => any::<char>().prop_map(|ch| ch.to_string()),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn arbitrary_utf8_compares_reversibly_and_runs_semantic_projections(
        source in fragments(0..80),
        offset in any::<usize>(),
        replacement in fragments(0..24),
        expression in prop_oneof![fragments(0..32), "[0-9+*/().a-z ,-]{0,80}"],
    ) {
        let old = parse(&source);
        let mut modified = source.clone();
        let boundaries: Vec<_> = source.char_indices().map(|(at, _)| at)
            .chain(std::iter::once(source.len())).collect();
        let start = offset % boundaries.len();
        let end = (start + replacement.chars().count()).min(boundaries.len() - 1);
        modified.replace_range(boundaries[start]..boundaries[end], &replacement);
        let new = parse(&modified);
        for doc in [&old, &new] {
            check(doc);
            let style = NumberingStyle::default();
            let numbers = doc.clause_numbers(&style);
            prop_assert_eq!(numbers.len(), doc.clauses().count());
            for note in doc.footnotes() {
                prop_assert!(!note.note_lines().trim().is_empty());
                prop_assert!(note.descendants().all(|node| node.kind() != Kind::Footnote));
            }
            let fields = Fields::default();
            let mut evaluation = Evaluation::new(&fields);
            let _ = evaluation.inline(&expression);
            for formula in doc.formulas() {
                let _ = evaluation.inline(formula.body);
                for (name, span) in formula.references() {
                    prop_assert_eq!(doc.source().get(span), Some(name));
                }
            }
        }

        let comparison = compare::compare(&old, &new);
        let all: Vec<_> = (0..comparison.changes.len()).collect();
        for (mut actual, expected, edits) in [
            (source.clone(), modified.as_str(), compare::apply(&old, &new, &comparison, &all)),
            (modified.clone(), source.as_str(), compare::revert(&old, &new, &comparison, &all)),
        ] {
            for (range, replacement) in edits.into_iter().rev() {
                actual.replace_range(range, &replacement);
            }
            prop_assert_eq!(actual.as_str(), expected);
        }
    }
}

fn fragments(length: std::ops::Range<usize>) -> impl Strategy<Value = String> {
    prop::collection::vec(fragment(), length).prop_map(|parts| parts.concat())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: ProptestConfig::default().cases.max(4096), ..ProptestConfig::default() })]

    #[test]
    fn lossless_after_random_edits(
        source in fragments(0..100),
        edits in prop::collection::vec((any::<usize>(), any::<usize>(), fragments(0..12)), 1..8),
    ) {
        let mut incremental = parse(&source);
        check(&incremental);
        for (start, width, replacement) in edits {
            let source = incremental.source();
            let boundaries: Vec<_> = source.char_indices().map(|(index, _)| index)
                .chain(std::iter::once(source.len())).collect();
            let first = start % boundaries.len();
            let last = first + width % (boundaries.len() - first);
            let range = boundaries[first]..boundaries[last];
            let mut expected = source.to_owned();
            expected.replace_range(range.clone(), &replacement);
            let changes = incremental.edit(range, &replacement).unwrap();

            check(&incremental);
            let full = parse(&expected);
            prop_assert_eq!(changes.new.start, changes.old.start);
            prop_assert_eq!(&incremental, &full);
        }
    }
}

#[test]
fn deeply_nested_items_use_the_arena() {
    let mut source = String::new();
    for level in 0..4096 {
        source.extend(std::iter::repeat_n('\t', level));
        source.push_str("#. item\n");
    }
    let document = parse(&source);
    assert_eq!(document.blocks().len(), 1);
    assert_eq!(document.clauses().last().unwrap().level, 4096);
    check(&document);
}

#[test]
fn former_include_spelling_is_ordinary_prose() {
    let source = "{{include x}}";
    let document = folio_format::parse(source);
    let block = document.blocks().next().unwrap();
    assert_eq!(block.kind(), folio_format::Kind::Paragraph);
    assert_eq!(block.text(), source);
    assert_eq!(
        block
            .visible_runs()
            .iter()
            .map(|run| &source[run.source.clone()])
            .collect::<String>(),
        source
    );
}
