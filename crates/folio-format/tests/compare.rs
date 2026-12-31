use folio_format::compare::{
    ChangeKind, Comparison, ComparisonCache, apply, apply_renumbered, compare, revert,
    revert_renumbered, shifted,
};
use folio_format::{Document, Number, parse};
use proptest::prelude::*;
use std::hint::black_box;
use std::ops::Range;
use std::time::Instant;

fn edit(source: &str, edits: Vec<(Range<usize>, String)>) -> String {
    let mut result = source.to_owned();
    for (range, replacement) in edits.into_iter().rev() {
        result.replace_range(range, &replacement);
    }
    result
}

fn assert_ranges(document: &Document, ranges: impl Iterator<Item = Range<usize>>) {
    let source = document.source();
    let mut previous = 0;
    for range in ranges {
        assert!(previous <= range.start, "{previous} > {range:?}");
        assert!(
            source.get(range.clone()).is_some(),
            "{range:?} in {source:?}"
        );
        previous = range.end;
    }
}

fn round_trip(old: &Document, new: &Document, comparison: &Comparison) {
    assert_ranges(
        old,
        comparison.changes.iter().map(|change| change.old.clone()),
    );
    assert_ranges(
        new,
        comparison.changes.iter().map(|change| change.new.clone()),
    );
    let all: Vec<_> = (0..comparison.changes.len()).collect();
    let forward = apply(old, new, comparison, &all);
    let backward = revert(old, new, comparison, &all);
    assert_ranges(old, forward.iter().map(|(range, _)| range.clone()));
    assert_ranges(new, backward.iter().map(|(range, _)| range.clone()));
    assert_eq!(edit(old.source(), forward), new.source());
    assert_eq!(edit(new.source(), backward), old.source());
}

fn redline(old: &Document, new: &Document) -> Comparison {
    let comparison = compare(old, new);
    round_trip(old, new, &comparison);
    comparison
}

fn snippets<'a>(
    old: &'a Document,
    new: &'a Document,
    comparison: &Comparison,
) -> Vec<(ChangeKind, &'a str, &'a str)> {
    comparison
        .changes
        .iter()
        .map(|change| {
            (
                change.kind,
                &old.source()[change.old.clone()],
                &new.source()[change.new.clone()],
            )
        })
        .collect()
}

#[test]
fn defined_term_and_adjacent_words() {
    let old = parse("Notice means notice in writing to the **buyer** shall be given.\n");
    let new = parse("Notice means notice in writing to the seller must be given.\n");
    let comparison = redline(&old, &new);
    assert_eq!(
        snippets(&old, &new, &comparison),
        [(ChangeKind::Replace, "**buyer** shall", "seller must")]
    );

    let old = parse("The **Licensor** may inspect the records.\n");
    let new = parse("The Licensee may inspect the records.\n");
    let comparison = redline(&old, &new);
    assert_eq!(
        snippets(&old, &new, &comparison),
        [(ChangeKind::Replace, "**Licensor**", "Licensee")]
    );
}

#[test]
fn inserted_clause_and_literal_renumbering() {
    let old = parse(
        "4.1 The Seller must give notice.\n\n4.2 Service may be made by hand.\n\n## 4.3 Dispute resolution\n",
    );
    let new = parse(
        "4.1 The Seller must give notice.\n\n4.2 Notice by email is effective on receipt.\n\n4.3 Service may be made by hand.\n\n## 4.4 Dispute resolution\n",
    );
    let comparison = redline(&old, &new);
    assert_eq!(
        snippets(&old, &new, &comparison),
        [
            (
                ChangeKind::Insert,
                "",
                "4.2 Notice by email is effective on receipt.\n\n"
            ),
            (ChangeKind::Renumber, "4.2", "4.3"),
            (ChangeKind::Renumber, "4.3", "4.4"),
        ]
    );

    let old = parse("#. Notice.\n\n#. Service.\n\n#. Disputes.\n");
    let new = parse("#. Notice.\n\n#. Receipt.\n\n#. Service.\n\n#. Disputes.\n");
    let comparison = redline(&old, &new);
    assert_eq!(
        snippets(&old, &new, &comparison),
        [(ChangeKind::Insert, "", "#. Receipt.\n\n")]
    );
}

#[test]
fn a_clause_that_is_there_twice_is_matched_by_its_neighbours() {
    let compare = |old: &str, new: &str| {
        let (old, new) = (parse(old), parse(new));
        let comparison = redline(&old, &new);
        snippets(&old, &new, &comparison)
            .into_iter()
            .map(|(kind, old, new)| (kind, old.to_owned(), new.to_owned()))
            .collect::<Vec<_>>()
    };
    let change = |kind, old: &str, new: &str| (kind, old.to_owned(), new.to_owned());
    // The second copy is deleted, and the clauses before it are edited.
    assert_eq!(
        compare(
            "1. The buyer pays the fee.\n2. The seller insures the goods.\n3. The seller delivers the goods.\n4. The seller insures the goods.\n5. Either party may end this agreement.\n",
            "1. The buyer pays the fee in euros.\n2. The seller insures the goods.\n3. The seller ships the goods.\n\n5. Either party may end this agreement.\n",
        ),
        [
            change(ChangeKind::Insert, "", " in euros"),
            change(ChangeKind::Replace, "delivers", "ships"),
            change(ChangeKind::Delete, "4. The seller insures the goods.", ""),
        ]
    );
    // Two clauses that are there twice, together.
    assert_eq!(
        compare(
            "The buyer pays.\nNotices are in writing.\nTime matters.\nThe seller delivers the goods.\nNotices are in writing.\nTime matters.\nThe end.\n",
            "The buyer pays now.\nNotices are in writing.\nTime matters.\nThe seller ships the goods.\nThe end.\n",
        ),
        [
            change(ChangeKind::Insert, "", " now"),
            change(ChangeKind::Replace, "delivers", "ships"),
            change(ChangeKind::Delete, "Notices are in writing.\n", ""),
            change(ChangeKind::Delete, "Time matters.\n", ""),
        ]
    );
}

#[test]
fn deleted_sentence_leaves_the_paragraph_punctuation() {
    let old = parse(
        "The parties must sign each page. The parties may retain a copy. The Seller keeps the original.\n",
    );
    let new = parse("The parties must sign each page. The Seller keeps the original.\n");
    let comparison = redline(&old, &new);
    let changed = snippets(&old, &new, &comparison);
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].0, ChangeKind::Delete);
    assert_eq!(changed[0].1.trim(), "The parties may retain a copy.");
}

#[test]
fn moved_paragraph_is_a_deletion_and_an_insertion() {
    let old = parse(
        "Payment is due on Monday.\n\nDeliver the goods to Munich.\n\nNotice must be in writing.\n\nGerman law applies.\n",
    );
    let new = parse(
        "Payment is due on Monday.\n\nNotice must be in writing.\n\nGerman law applies.\n\nDeliver the goods to Munich.\n",
    );
    let comparison = redline(&old, &new);
    assert_eq!(
        comparison
            .changes
            .iter()
            .map(|change| change.kind)
            .collect::<Vec<_>>(),
        [ChangeKind::Delete, ChangeKind::Insert]
    );
    let changed = snippets(&old, &new, &comparison);
    assert_eq!(changed[0].1.trim(), "Deliver the goods to Munich.");
    assert_eq!(changed[1].2.trim(), "Deliver the goods to Munich.");
}

#[test]
fn formatting_can_be_applied_and_reverted_independently() {
    let old =
        parse("# Payment\n\nThe buyer and seller must sign.\n\nSee [this clause](#payment).\n");
    let new =
        parse("## Payment\n\nThe **buyer and seller** must sign.\n\nSee [this clause](#notice).\n");
    let comparison = redline(&old, &new);
    assert_eq!(
        snippets(&old, &new, &comparison),
        [
            (ChangeKind::Format, "# Payment", "## Payment"),
            (
                ChangeKind::Format,
                "buyer and seller",
                "**buyer and seller**"
            ),
            (
                ChangeKind::Format,
                "[this clause](#payment)",
                "[this clause](#notice)"
            ),
        ]
    );
    let only_bold =
        "# Payment\n\nThe **buyer and seller** must sign.\n\nSee [this clause](#payment).\n";
    assert_eq!(
        edit(old.source(), apply(&old, &new, &comparison, &[1, 1, 99])),
        only_bold
    );

    let old = parse("The **first buyer to sign** becomes a party.\n");
    let new = parse("The **first seller to sign** becomes a party.\n");
    let comparison = redline(&old, &new);
    assert_eq!(
        snippets(&old, &new, &comparison),
        [(ChangeKind::Replace, "buyer", "seller")]
    );

    let old = parse("Payment terms\n");
    let new = parse("## Payment terms\n");
    let comparison = redline(&old, &new);
    assert_eq!(comparison.changes[0].kind, ChangeKind::Format);
}

#[test]
fn unicode_boundaries_join_visible_text_across_markup() {
    let old = parse("The term Ca**fé** covers 甲乙 and cafe\u{301}.\n");
    let new = parse("The term Caffè covers 甲丙 and cafe\u{301}.\n");
    let comparison = redline(&old, &new);
    assert_eq!(
        snippets(&old, &new, &comparison),
        [
            (ChangeKind::Replace, "Ca**fé**", "Caffè"),
            (ChangeKind::Replace, "乙", "丙"),
        ]
    );
}

#[test]
fn nested_clauses_and_table_cells_keep_their_source_boundaries() {
    let old = parse(
        "4.2 Payment\n    (a) First delivery.\n    (b) Second delivery.\n\n|= Party |= Time |\n| **Buyer** | Thirty days |\n",
    );
    let new = parse(
        "4.2 Payment\n    (a) First delivery.\n    (c) Second delivery.\n\n|= Party |= Time |\n| Seller | Thirty days |\n",
    );
    let comparison = redline(&old, &new);
    assert_eq!(
        snippets(&old, &new, &comparison),
        [
            (ChangeKind::Renumber, "(b)", "(c)"),
            (ChangeKind::Replace, "**Buyer**", "Seller"),
        ]
    );
}

#[test]
fn line_endings_have_no_redline_but_round_trip_in_full() {
    let old = parse("\u{feff}# Payment\r\n\r\nThe **buyer** gives notice.\r\nNext line.\r\n");
    let new = parse("\u{feff}# Payment\n\nThe **buyer** gives notice.\nNext line.\n");
    assert!(redline(&old, &new).changes.is_empty());

    let new = parse("# Payment\n\nThe seller gives notice.\nNext line.\n");
    let comparison = redline(&old, &new);
    assert_eq!(comparison.changes.len(), 2);
    assert_eq!(
        edit(old.source(), apply(&old, &new, &comparison, &[1])),
        "\u{feff}# Payment\r\n\r\nThe seller gives notice.\r\nNext line.\r\n",
    );
}

#[test]
fn repeated_comparison_rebases_changes_and_rechecks_edited_pairs() {
    let old_text = "The **buyer** shall give notice.\r\n# Retention\r\nKeep all records for twenty calendar years.\r\n";
    let new_text =
        "The seller shall give notice.\n# Retention\nKeep all records for thirty calendar years.\n";
    let mut old = parse(old_text);
    let mut new = parse(new_text);
    let mut cache = ComparisonCache::default();
    let first = cache.compare(&old, &new);
    assert_eq!(
        snippets(&old, &new, &first),
        [
            (ChangeKind::Replace, "**buyer**", "seller"),
            (ChangeKind::Replace, "twenty", "thirty"),
        ]
    );

    // Keep the alignment but move the second change on both sides. A blank
    // line also changes its syntax-tree index without changing its alignment index.
    let notice = old.source().find("notice").unwrap();
    old.edit(notice..notice, "written ").unwrap();
    let seller = new.source().find("seller").unwrap();
    new.edit(seller..seller + "seller".len(), "fournisséur")
        .unwrap();
    let keep = new.source().find("Keep all").unwrap();
    new.edit(keep..keep, "\n").unwrap();

    let second = cache.compare(&old, &new);
    assert_eq!(second, redline(&old, &new));
    assert_ne!(second.changes[0], first.changes[0]);
    let before = first.changes.last().unwrap();
    let after = second.changes.last().unwrap();
    assert_eq!(after.old.start, before.old.start + "written ".len());
    assert_eq!(
        after.new.start,
        before.new.start + "fournisséur".len() - "seller".len() + 1
    );

    assert_eq!(cache.compare(&old, &old), Comparison::default());
    let old = parse(old_text);
    let new = parse(new_text);
    assert_eq!(cache.compare(&old, &new), first);
}

#[test]
fn each_appended_clause_carries_its_own_separators() {
    let old = parse("Existing paragraph.");
    let new = parse("Existing paragraph.\n\nFirst clause.\n\nSecond clause.");
    let comparison = redline(&old, &new);
    assert_eq!(comparison.changes.len(), 2);
    assert_eq!(
        edit(old.source(), apply(&old, &new, &comparison, &[1])),
        "Existing paragraph.\n\nSecond clause.",
    );
}

fn fragments(length: Range<usize>) -> impl Strategy<Value = String> {
    let fragment = prop_oneof![
        9 => prop::sample::select(vec![
            "", "a", "foo ", "甲", "é", "🧑🏽‍⚖️", "אב", "\u{feff}", "\0", "\n",
            "\r\n", "\r", "\n\n", "\n\t", " ", "  ", "\t", "# ", "- ", "#. ",
            "4.2 ", "(ab) ", "\\(iv) ", "> \n> ", "```", "````rs\n", "`lit`", "\\",
            "\n[line]\n", "[page break]", "[footnote: note]", "[footnote: ", "|",
            "|= a |= b {align=right} |\n", "\\|", "![a](b \"caption\")", "{{include a/b.fdoc}}",
            "{{buyer}}", " {#label}", " {start=2 align=right}", "**", "***", "*", "__",
            "~~", "==", "[", "]", "[text](url)", "[](#label)", "[**a**](url \"t\")",
            "<https://example.test>", "\\[", "\u{0085}",
        ]).prop_map(str::to_owned),
        1 => any::<char>().prop_map(|ch| ch.to_string()),
    ];
    prop::collection::vec(fragment, length).prop_map(|parts| parts.concat())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: ProptestConfig::default().cases.max(4096), ..ProptestConfig::default() })]

    #[test]
    fn exact_round_trips_for_arbitrary_source_edits(
        source in fragments(0..70),
        edits in prop::collection::vec((any::<usize>(), any::<usize>(), fragments(0..9)), 0..8),
    ) {
        let old = parse(&source);
        let mut edited = source;
        for (start, width, replacement) in edits {
            let boundaries: Vec<_> = edited.char_indices().map(|(index, _)| index)
                .chain(std::iter::once(edited.len())).collect();
            let start = start % boundaries.len();
            let end = start + width % (boundaries.len() - start);
            edited.replace_range(boundaries[start]..boundaries[end], &replacement);
        }
        let new = parse(&edited);
        let comparison = redline(&old, &new);
        prop_assert_eq!(compare(&old, &new), comparison);
    }

    #[test]
    fn subsets_leave_the_complement_for_independent_drafting_edits(
        script in prop::collection::vec((0..4u8, any::<bool>(), any::<bool>()), 1..16),
    ) {
        let mut old = String::new();
        let mut new = String::new();
        let mut expected = Vec::new();
        let mut selected = Vec::new();
        for (i, (action, replace_price, take)) in script.into_iter().enumerate() {
            let clause = format!("4.{i} Schedule {i}: The buyer shall deliver the documents within thirty days.\r\n\r\n");
            let changed = match action {
                0 => clause.replace("buyer", "seller"),
                1 => clause.replace("buyer", "**buyer**"),
                2 => clause.replace("buyer", "buyer and seller"),
                _ => clause.replace("deliver", "retain"),
            };
            let evidence = match action {
                0 => (ChangeKind::Replace, "buyer", "seller"),
                1 => (ChangeKind::Format, "buyer", "**buyer**"),
                2 => (ChangeKind::Insert, "", "and seller "),
                _ => (ChangeKind::Replace, "deliver", "retain"),
            };
            let index = expected.len();
            expected.push(evidence);
            if take {
                selected.push(index);
            }
            if replace_price {
                expected.push((ChangeKind::Replace, "thirty", "sixty"));
                if !take {
                    selected.push(index + 1);
                }
                new.push_str(&changed.replace("thirty", "sixty"));
            } else {
                new.push_str(&changed);
            }
            old.push_str(&clause);
        }
        let old = parse(&old);
        let new = parse(&new);
        let comparison = redline(&old, &new);
        prop_assert_eq!(snippets(&old, &new, &comparison), &expected[..]);
        let middle = parse(&edit(old.source(), apply(&old, &new, &comparison, &selected)));
        let rest = redline(&middle, &new);
        let complement: Vec<_> = expected.into_iter().enumerate()
            .filter_map(|(i, evidence)| (!selected.contains(&i)).then_some(evidence))
            .collect();
        prop_assert_eq!(snippets(&middle, &new, &rest), complement);
    }
}

#[test]
#[ignore = "release benchmark"]
fn compare_1000_paragraphs_50_edits() {
    let mut old = String::new();
    let mut new = String::new();
    for i in 0..1000 {
        let paragraph = format!(
            "4.{i} Payment schedule {i}. The **buyer** must remit the balance within thirty days of the invoice. The parties may agree otherwise in writing.\n\n"
        );
        if i % 20 == 5 {
            new.push_str(&paragraph.replace("thirty", "sixty"));
        } else {
            new.push_str(&paragraph);
        }
        old.push_str(&paragraph);
    }
    let old = parse(&old);
    let new = parse(&new);
    let mut times = Vec::new();
    for _ in 0..11 {
        let start = Instant::now();
        let comparison = black_box(compare(black_box(&old), black_box(&new)));
        times.push(start.elapsed());
        assert_eq!(comparison.changes.len(), 50);
    }
    times.sort_unstable();
    println!(
        "1,000 paragraphs, 50 edits, median of 11: {:.3} ms (range {:.3}–{:.3} ms)",
        times[5].as_secs_f64() * 1000.,
        times[0].as_secs_f64() * 1000.,
        times[10].as_secs_f64() * 1000.,
    );
    assert!(times[5].as_millis() < 50);
}

#[test]
fn a_rewritten_paragraph_is_one_replacement_that_applies_or_reverts_cleanly() {
    fn edit(source: &str, edits: Vec<(std::ops::Range<usize>, String)>) -> String {
        let mut source = source.to_owned();
        for (range, text) in edits.into_iter().rev() {
            source.replace_range(range, &text);
        }
        source
    }
    for (old, new) in [
        ("Alpha\n", "Beta\n"),
        ("One.\n\nAlpha\n\nTwo.\n", "One.\n\nBeta\n\nTwo.\n"),
        (
            "One.\n\nAlpha.\n\nGamma.\n\nTwo.\n",
            "One.\n\nDelta.\n\nTwo.\n",
        ),
    ] {
        let (a, b) = (folio_format::parse(old), folio_format::parse(new));
        let comparison = folio_format::compare::compare(&a, &b);
        assert_eq!(comparison.changes.len(), 1, "{old:?} -> {new:?}");
        assert_eq!(
            comparison.changes[0].kind,
            folio_format::compare::ChangeKind::Replace
        );
        let applied = folio_format::compare::apply(&a, &b, &comparison, &[0]);
        assert_eq!(edit(old, applied), new);
        let reverted = folio_format::compare::revert(&a, &b, &comparison, &[0]);
        assert_eq!(edit(new, reverted), old);
    }
}

/// Clauses as an importer writes them, with the numbers of their places.
/// Headings and flat clauses do not nest; the others stand under their parent.
fn numbered(clauses: &[(usize, usize)], nested: bool, first: usize) -> String {
    let mut source = String::new();
    let mut counts = [first - 1, 0, 0];
    let mut columns = [0; 4];
    let mut deepest = 0;
    for &(level, body) in clauses {
        let level = level.min(deepest);
        deepest = level + 1;
        counts[level] += 1;
        counts[level + 1..].fill(0);
        let number = match level {
            0 => format!("{}.", counts[0]),
            1 => format!("{}.{}", counts[0], counts[1]),
            _ => format!("({})", char::from(b'a' + (counts[2] - 1) as u8)),
        };
        let column = if nested { columns[level] } else { 0 };
        columns[level + 1] = column + number.len() + 1;
        source.push_str(&" ".repeat(column));
        source.push_str(&format!("{number} Body{body} of clause{body}\n"));
        deepest = deepest.min(2);
    }
    source
}

/// Some of the clauses with a paragraph, a bullet or an automatic clause in them,
/// or with a blank line after them, which ends what they are in.
fn with_content(clauses: &str, nested: bool) -> String {
    let mut source = String::new();
    for line in clauses.lines() {
        source.push_str(line);
        source.push('\n');
        let (_, body) = line.rsplit_once("clause").unwrap();
        let column = line.find("Body").filter(|_| nested).unwrap_or(0);
        let space = " ".repeat(column);
        match body.parse::<usize>().unwrap() % 7 {
            1 => source.push_str(&format!("{space}Text{body} of it\n")),
            3 => source.push_str(&format!(
                "{space}- Point{body} of it\n{space}  More{body} on it\n"
            )),
            5 => source.push_str(&format!("{space}#. Automatic{body} in it\n")),
            6 => source.push('\n'),
            _ => {}
        }
    }
    source
}

fn visible(old: &Document, new: &Document) -> (Comparison, Vec<usize>) {
    let comparison = compare(old, new);
    let hidden = shifted(old, new, &comparison);
    let visible = (0..comparison.changes.len()).filter(|index| !hidden.contains(index));
    let visible = visible.collect();
    (comparison, visible)
}

/// Whether the change only adds or deletes whole clauses, or changes words.
fn leaves_numbers_alone(old: &str, new: &str) -> bool {
    let clauses = |text: &str| {
        let mut lines = text.lines().filter(|line| !line.is_empty()).peekable();
        lines.peek().is_some() && lines.all(|line| line.contains(" of clause"))
    };
    let words =
        |text: &str| !text.trim().is_empty() && text.chars().all(|c| c.is_alphabetic() || c == ' ');
    old.is_empty() && clauses(new) || clauses(old) && new.is_empty() || words(old) && words(new)
}

/// The clauses must have the numbers and the indentation of their places. False
/// when a subclause has no parent, and so no place that tells them.
fn assert_numbered(source: &str) -> bool {
    let mut clauses = Vec::new();
    let mut lines = Vec::new();
    for line in source.lines().filter(|line| line.contains("Body")) {
        let (number, body) = line.trim_start().split_once(" Body").unwrap();
        let level = match number {
            _ if number.starts_with('(') => 2,
            _ if number.ends_with('.') => 0,
            _ => 1,
        };
        if level > clauses.last().map_or(0, |&(level, _)| level + 1) {
            return false;
        }
        let digits = body.split(|c: char| !c.is_ascii_digit()).next().unwrap();
        clauses.push((level, digits.parse().unwrap()));
        lines.push(&line[..line.find("Body").unwrap()]);
    }
    let nested = lines.iter().any(|line| line.starts_with(' '));
    // A blank line ends what is above it, so there is nothing to be under.
    let blank = source.contains("\n\n");
    for (line, expected) in lines.iter().zip(numbered(&clauses, nested, 1).lines()) {
        let expected = &expected[..expected.find("Body").unwrap()];
        if blank {
            assert_eq!(line.trim_start(), expected.trim_start(), "{source}");
        } else {
            assert_eq!(*line, expected, "{source}");
        }
    }
    true
}

/// Decide the changes one by one, until none is left to see.
fn decide(old: &str, new: &str, decisions: &[(usize, bool)]) {
    let (mut old, mut new) = (old.to_owned(), new.to_owned());
    let mut numbered = true;
    for step in 0.. {
        assert!(
            step < 400,
            "the decisions do not end\nold: {old:?}\nnew: {new:?}"
        );
        let (before, after) = (parse(&old), parse(&new));
        let (comparison, visible) = visible(&before, &after);
        if visible.is_empty() {
            assert!(comparison.changes.is_empty(), "old: {old:?}\nnew: {new:?}");
            break;
        }
        let (index, accept) = decisions[step % decisions.len()];
        let which = [visible[index % visible.len()]];
        let change = &comparison.changes[which[0]];
        numbered &= leaves_numbers_alone(&old[change.old.clone()], &new[change.new.clone()]);
        if accept {
            old = edit(&old, apply_renumbered(&before, &after, &comparison, &which));
        } else {
            new = edit(
                &new,
                revert_renumbered(&before, &after, &comparison, &which),
            );
        }
        numbered = numbered && assert_numbered(if accept { &old } else { &new });
    }
    assert_eq!(old, new);
}

#[test]
fn numbers_that_only_shifted_follow_the_change_that_moved_them() {
    for (nested, first) in [(false, 1), (true, 1), (false, 5)] {
        let mut clauses: Vec<_> = (0..36).map(|body| ([0, 1, 2][body % 3], body)).collect();
        let old = numbered(&clauses, nested, first);
        clauses.insert(6, (0, 100));
        let new = numbered(&clauses, nested, first);
        let (before, after) = (parse(&old), parse(&new));
        let (comparison, visible) = visible(&before, &after);
        // Ten clauses and their subclauses move, past 9 to 10.
        assert!(comparison.changes.len() > 20);
        assert_eq!(visible.len(), 1, "{nested} {first}");
        let change = &comparison.changes[visible[0]];
        assert!(new[change.new.clone()].contains("Body100"));
        assert_eq!(
            edit(
                &new,
                revert_renumbered(&before, &after, &comparison, &visible)
            ),
            old
        );
        assert_eq!(
            edit(
                &old,
                apply_renumbered(&before, &after, &comparison, &visible)
            ),
            new
        );
    }
}

/// "9." has its subclauses at column 3, and "10." has them at column 4.
#[test]
fn a_clause_stays_under_its_parent_when_one_change_is_decided() {
    let decided = |old: &str, new: &str, changes: &[(&str, &str)]| {
        let (before, after) = (parse(old), parse(new));
        let comparison = compare(&before, &after);
        let which: Vec<_> = (0..comparison.changes.len())
            .filter(|&index| {
                let change = &comparison.changes[index];
                changes.contains(&(&old[change.old.clone()], &new[change.new.clone()]))
            })
            .collect();
        assert_eq!(which.len(), changes.len(), "{comparison:?}");
        (
            edit(old, apply_renumbered(&before, &after, &comparison, &which)),
            edit(new, revert_renumbered(&before, &after, &comparison, &which)),
        )
    };

    let old = "9. One\n10. Two\n    10.1 Three\n    10.2 Four\n         Text\n11. Five\n";
    let new = "9. Two\n   9.1 Three\n   9.2 Four\n       Text\n10. Five\n";
    assert_eq!(
        decided(old, new, &[(" 10.2", "9.2")]),
        (
            "9. One\n10. Two\n    10.1 Three\n    9.2 Four\n        Text\n11. Five\n".to_owned(),
            "9. Two\n   9.1 Three\n   10.2 Four\n        Text\n10. Five\n".to_owned(),
        )
    );

    let old = "9. One\n   9.1 Two\n   9.2 Three\n       Text\n";
    let new = "9. Added here\n10. One\n    10.1 Two\n";
    assert_eq!(
        decided(old, new, &[("\n   9.2 Three", ""), ("\n       Text", "")]),
        (
            "9. One\n   9.1 Two\n".to_owned(),
            format!("{new}    10.2 Three\n         Text\n"),
        )
    );
}

/// Letters before the first clause are not above it.
#[test]
fn clauses_after_recitals_keep_their_numbers() {
    let recitals = "(a) The seller owns the shares.\n(b) The buyer wants them.\n";
    let old = format!("{recitals}1. Terms\n(a) One\n(b) Two\n2. Price\n(a) Three\n3. Law\n");
    let new = format!(
        "{recitals}1. Terms\n(a) One\n(b) Two\n2. Added here\n3. Price\n(a) Three\n4. Law\n"
    );
    let (before, after) = (parse(&old), parse(&new));
    let (comparison, visible) = visible(&before, &after);
    assert_eq!(visible.len(), 1, "{comparison:?}");
    assert_eq!(
        edit(
            &old,
            apply_renumbered(&before, &after, &comparison, &visible)
        ),
        new
    );
    assert_eq!(
        edit(
            &new,
            revert_renumbered(&before, &after, &comparison, &visible)
        ),
        old
    );
}

/// A blank line ends the list, so "(a)" is in clause 1 in one version only.
#[test]
fn a_clause_after_a_blank_line_is_still_the_same_clause() {
    let old = "1. One\n   (a) Two\n   (b) Three\n";
    let new = "1. One\n\n   (a) Two\n   (b) Three here\n";
    let (before, after) = (parse(old), parse(new));
    let comparison = redline(&before, &after);
    assert_eq!(
        snippets(&before, &after, &comparison),
        [
            (ChangeKind::Format, "", "\n"),
            (ChangeKind::Insert, "", " here"),
        ]
    );
}

#[test]
fn a_number_that_someone_chose_is_a_change() {
    for (old, new, expected) in [
        // Skips ahead. What follows it only follows.
        (
            "1. One\n2. Two\n3. Three\n4. Four\n",
            "1. One\n2. Two\n9. Three\n10. Four\n",
            vec![("3.", "9.")],
        ),
        // Puts a wrong number right.
        ("1. One\n5. Two\n", "1. One\n2. Two\n", vec![("5.", "2.")]),
        // Another parent.
        (
            "1. One\n1.1 Two\n",
            "1. One\n3.1 Two\n",
            vec![("1.1", "3.1")],
        ),
        (
            "(a) One\n(b) Two\n",
            "(a) One\n(c) Two\n",
            vec![("(b)", "(c)")],
        ),
    ] {
        let (before, after) = (parse(old), parse(new));
        let (comparison, visible) = visible(&before, &after);
        let seen: Vec<_> = visible
            .iter()
            .map(|&index| &comparison.changes[index])
            .map(|change| (&old[change.old.clone()], &new[change.new.clone()]))
            .collect();
        assert_eq!(seen, expected, "{old:?}");
    }
}

#[test]
fn letters_and_roman_numbers_are_told_apart_by_what_they_follow() {
    let old = "(a) A\n(b) B\n(i) I\n(ii) II\n(iii) III\n(c) C\n(d) D\n(e) E\n(f) F\n(g) G\n(h) H\n(i) J\n";
    let new = "(a) A\n(b) B\n(i) Added here\n(ii) I\n(iii) II\n(iv) III\n(c) More words\n(d) C\n(e) D\n(f) E\n(g) F\n(h) G\n(i) H\n(j) J\n";
    let (before, after) = (parse(old), parse(new));
    let (comparison, visible) = visible(&before, &after);
    let kinds: Vec<_> = visible
        .iter()
        .map(|&i| comparison.changes[i].kind)
        .collect();
    assert!(!kinds.contains(&ChangeKind::Renumber), "{comparison:?}");
    assert_eq!(
        edit(
            new,
            revert_renumbered(&before, &after, &comparison, &visible)
        ),
        old
    );
}

proptest! {
    #![proptest_config(ProptestConfig { cases: ProptestConfig::default().cases.max(1024), ..ProptestConfig::default() })]

    #[test]
    fn decisions_one_by_one_keep_the_numbers_right(
        clauses in prop::collection::vec(0_usize..3, 1..30),
        edits in prop::collection::vec((any::<usize>(), 0_usize..3, 0..4), 1..8),
        decisions in prop::collection::vec((any::<usize>(), any::<bool>()), 1..12),
        nested: bool,
    ) {
        let old: Vec<_> = clauses.into_iter().enumerate().map(|(body, level)| (level, body)).collect();
        let mut new = old.clone();
        let mut words = Vec::new();
        for (body, (at, level, action)) in edits.into_iter().enumerate() {
            if action == 3 {
                words.push(format!("Body{} of", new[at % new.len()].1));
                continue;
            }
            let mut clause = (level, 100 + body);
            // Delete, move or add a clause.
            if action < 2 && new.len() > 1 {
                clause.1 = new.remove(at % new.len()).1;
            }
            if action > 0 {
                new.insert((at / 64) % (new.len() + 1), clause);
            }
        }
        let (old, mut new) = (numbered(&old, nested, 1), numbered(&new, nested, 1));
        for body in words {
            new = new.replace(&body, &body.replace("of", "under the"));
        }
        decide(&old, &new, &decisions);
        decide(&with_content(&old, nested), &with_content(&new, nested), &decisions);
    }

    #[test]
    fn decisions_on_any_text_are_plain_edits_unless_numbers_follow(
        source in fragments(0..50),
        edits in prop::collection::vec((any::<usize>(), any::<usize>(), fragments(0..9)), 0..6),
    ) {
        let mut edited = source.clone();
        for (start, width, replacement) in edits {
            let boundaries: Vec<_> = edited.char_indices().map(|(index, _)| index)
                .chain(std::iter::once(edited.len())).collect();
            let start = start % boundaries.len();
            let end = start + width % (boundaries.len() - start);
            edited.replace_range(boundaries[start]..boundaries[end], &replacement);
        }
        let (old, new) = (parse(&source), parse(&edited));
        let (comparison, visible) = visible(&old, &new);
        let written = |doc: &Document| doc.clauses().any(|clause| matches!(clause.number, Number::Literal(_)));
        for index in visible {
            let applied = edit(&source, apply_renumbered(&old, &new, &comparison, &[index]));
            let reverted = edit(&edited, revert_renumbered(&old, &new, &comparison, &[index]));
            if comparison.changes.len() > 1 && !written(&old) && !written(&new) {
                prop_assert_eq!(applied, edit(&source, apply(&old, &new, &comparison, &[index])));
                prop_assert_eq!(reverted, edit(&edited, revert(&old, &new, &comparison, &[index])));
            }
        }
    }
}

#[test]
#[ignore = "release benchmark"]
fn shifted_numbers_in_a_long_agreement() {
    let mut clauses: Vec<_> = (0..6000)
        .map(|body| ([0, 1, 1, 2][body % 4], body))
        .collect();
    let old = parse(&numbered(&clauses, true, 1));
    clauses.insert(8, (0, 100_000));
    let new = parse(&numbered(&clauses, true, 1));
    let comparison = compare(&old, &new);
    let mut samples: Vec<_> = (0..11)
        .map(|_| {
            let start = Instant::now();
            black_box(shifted(&old, &new, &comparison));
            start.elapsed()
        })
        .collect();
    samples.sort();
    let start = Instant::now();
    black_box(compare(&old, &new));
    println!(
        "{} changes in {} bytes: median {:?}, worst {:?}; comparison {:?}",
        comparison.changes.len(),
        new.source().len(),
        samples[5],
        samples[10],
        start.elapsed()
    );
}

#[test]
fn a_clause_stays_beside_the_one_before_it_when_a_blank_line_moved_their_parent() {
    // After the blank line "2.1" stands on its own, and in the new text under "1.".
    let old = "1. Sale\n2. Price\n\n   2.1 Terms\n       (a) First\n";
    let new = "1. Sale\n   1.1 Terms\n       (a) First\n       (b) Second\n";
    let (before, after) = (parse(old), parse(new));
    let comparison = compare(&before, &after);
    let added = (comparison.changes.iter())
        .position(|change| new[change.new.clone()].contains("Second"))
        .unwrap();
    assert_eq!(
        edit(
            old,
            apply_renumbered(&before, &after, &comparison, &[added])
        ),
        "1. Sale\n2. Price\n\n   2.1 Terms\n       (a) First\n       (b) Second\n"
    );
}
