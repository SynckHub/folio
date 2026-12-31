use folio_format::{
    BlockAlignment, Kind, Node, Number, NumberingPattern, NumberingStyle, RunKind, TextRole, parse,
    parse_plain_text,
};

#[test]
fn plain_text_preserves_literal_lines_after_edits() {
    let source = "\u{feff}# Heading\r\n\r\n  **raw**\r\n[page break]";
    let mut document = parse_plain_text(source);
    assert_eq!(document.source(), source);
    assert_eq!(
        document
            .blocks()
            .map(|line| line.kind())
            .collect::<Vec<_>>(),
        [
            Kind::Bom,
            Kind::Paragraph,
            Kind::Blank,
            Kind::Paragraph,
            Kind::Paragraph
        ]
    );
    let runs = document.blocks().nth(3).unwrap().visible_runs();
    assert_eq!(&document.source()[runs[0].source.clone()], "  **raw**");
    let at = source.find("raw").unwrap();
    document.edit(at..at + 3, "literal").unwrap();
    assert_eq!(
        document,
        parse_plain_text(&source.replace("raw", "literal"))
    );
    document.edit(0..3, "").unwrap();
    assert_eq!(
        document,
        parse_plain_text(&source[3..].replace("raw", "literal"))
    );
}

#[test]
fn semantic_accessors_keep_source_order_and_spelling() {
    let source = "\u{feff}## 04.2. Sale {#sale align=right}\r\n\r\n\
                  See [](#sale) or [the sale](#sale \"title\"). {{buyer}}\r\n\r\n\
                  #. Next {#next}";
    let document = parse(source);
    let heading = document.headings().next().unwrap();
    assert_eq!(heading.level, 2);
    assert_eq!(heading.label, Some("sale"));
    assert_eq!(heading.node.alignment(), Some(BlockAlignment::Right));
    assert_eq!(heading.node.number(), Some(Number::Literal("04.2.")));
    assert_eq!(
        document
            .labels()
            .map(|(label, _)| label)
            .collect::<Vec<_>>(),
        ["sale", "next"]
    );
    assert_eq!(
        document
            .fields()
            .map(|field| field.name)
            .collect::<Vec<_>>(),
        ["buyer"]
    );
    let references: Vec<_> = document.cross_references().collect();
    assert_eq!(references[0].target, "sale");
    assert!(references[0].text.is_none());
    assert_eq!(references[1].text.unwrap().text(), "the sale");
    assert_eq!(
        document
            .clauses()
            .map(|clause| clause.number)
            .collect::<Vec<_>>(),
        [Number::Literal("04.2."), Number::Automatic]
    );
}

#[test]
fn numbering_counters_restart_and_preserve_literal_numbers() {
    let source = concat!(
        "#. Parent {start=5}\n",
        "   #. child\n",
        "      #. letters {start=27}\n",
        "         #. roman {start=4}\n",
        "         #. next roman\n",
        "   09. literal\n",
        "   #. sibling\n",
        "# #. Heading\n",
        "- #. Bullet\n",
        "#. last {start=18446744073709551615}\n",
        "#. more\n",
    );
    let document = parse(source);
    let numbers = document.clause_numbers(&NumberingStyle::default());
    assert_eq!(
        numbers
            .iter()
            .map(|item| item.clause.level)
            .collect::<Vec<_>>(),
        [1, 2, 3, 4, 4, 2, 2, 1, 2, 2, 2]
    );
    assert_eq!(
        numbers
            .iter()
            .map(|item| item.display.as_ref())
            .collect::<Vec<_>>(),
        [
            "5.",
            "5.1",
            "(aa)",
            "(iv)",
            "(v)",
            "09.",
            "5.3",
            "6.",
            "6.1",
            "6.18446744073709551615",
            "6.18446744073709551616"
        ]
    );
    let custom = NumberingStyle::new(NumberingPattern::LowerLetter, vec![]);
    assert_eq!(document.clause_numbers(&custom)[0].display, "(e)");
}

#[test]
fn headings_count_under_headings_and_clauses_under_both() {
    let source = concat!(
        "# Report\n",
        "## #. Scope\n",
        "### #. Method\n",
        "#### #. Sources\n",
        "#. A step\n",
        "   #. A part\n",
        "- A bullet\n",
        "  - #. Its own\n",
        "#### #. Dates\n",
        "### Unnumbered\n",
        "#. Another step\n",
        "### #. Limits {start=7}\n",
        "## Annex\n",
        "## #. Results\n",
        "#. A clause\n",
        "   #. A letter\n",
    );
    let document = parse(source);
    let displays = |style: &NumberingStyle| -> Vec<String> {
        let numbers = document.clause_numbers(style);
        numbers.into_iter().map(|n| n.display.into()).collect()
    };
    assert_eq!(
        displays(&NumberingStyle::default()),
        [
            "1.", "1.1", "1.1.1", "(a)", "(i)", "(ii)", "1.1.2", "1.2", "1.7", "2.", "2.1", "(a)"
        ]
    );
    let decimal = NumberingStyle::new(
        NumberingPattern::Decimal,
        vec![NumberingPattern::DottedDecimal],
    );
    assert_eq!(displays(&decimal)[3..5], ["1.1.1.1", "1.1.1.1.1"]);
}

#[test]
fn projection_hides_markup_and_keeps_style_within_each_line() {
    let source = "## #. ***Café*** {{buyer}} [`id`](#scope) legal@example.test[footnote: n] {#intro}\r\n\
                  \r\n\
                  **one\r\n\
                  two**\r\n\
                  **three**";
    let document = parse(source);
    let visible = |index| {
        document
            .visible_runs(index)
            .unwrap()
            .into_iter()
            .filter_map(|run| match run.kind {
                RunKind::Visible(style) => Some((&source[run.source], style)),
                RunKind::Break | RunKind::Hidden => None,
            })
            .collect::<Vec<_>>()
    };
    let heading = visible(0);
    assert_eq!(
        heading.iter().map(|(text, _)| *text).collect::<String>(),
        "Café buyer id legal@example.test[footnote: n]"
    );
    assert!(heading[0].1.bold && heading[0].1.italic);
    assert_eq!(heading[2].1.role, TextRole::Field);
    assert!(heading[4].1.link && heading[4].1.code);
    assert!(heading[6].1.link);
    assert_eq!(heading[7].1.role, TextRole::Footnote);
    assert_eq!(visible(2), vec![("**one", Default::default())]);
    assert_eq!(visible(3), vec![("two**", Default::default())]);
    let paragraph = visible(4);
    assert_eq!(paragraph[0].0, "three");
    assert!(paragraph[0].1.bold);
}

#[test]
fn local_edit_resynchronizes_after_changed_block() {
    let source = "\u{feff}# Intro\r\n\r\nOld text\r\n\r\n# Tail\r\n";
    let mut document = parse(source);
    let at = source.find("Old").unwrap();
    let changes = document.edit(at..at + 3, "Newer").unwrap();
    assert_eq!(changes.old, 1..4);
    assert_eq!(changes.new, 1..4);
    assert_eq!(document.block(5).unwrap().kind(), Kind::Heading(1));
    assert_eq!(document, parse(&source.replace("Old", "Newer")));
}

#[test]
fn changes_to_the_byte_order_mark_and_fences_reparse_the_document() {
    let mut document = parse("Name\n\n# Tail\n");
    let changes = document.edit(0..0, "\u{feff}").unwrap();
    assert_eq!(changes.old.start, 0);
    assert_eq!(document.blocks().next().unwrap().kind(), Kind::Bom);
    assert_eq!(document, parse(document.source()));
    document.edit(0..3, "").unwrap();
    assert_eq!(document, parse("Name\n\n# Tail\n"));

    let mut document = parse("\u{feff}");
    document.edit(3..3, "# Title\n").unwrap();
    assert_eq!(document, parse("\u{feff}# Title\n"));

    let mut document = parse("# Head\n\nParagraph\n\nLast");
    let at = document.source().find("Paragraph").unwrap();
    let changes = document.edit(at..at, "```\n").unwrap();
    assert_eq!(changes.old.start, 0);
    assert_eq!(document.blocks().last().unwrap().kind(), Kind::CodeFence);
    assert_eq!(document, parse(document.source()));
    let changes = document.edit(at..at + 4, "").unwrap();
    assert_eq!(changes.old.start, 0);
    assert_eq!(document, parse("# Head\n\nParagraph\n\nLast"));
}

#[test]
fn invalid_ranges_are_rejected_without_mutation() {
    let mut document = parse("é\r\n");
    for range in [1..2, 0..5, std::ops::Range { start: 4, end: 2 }] {
        assert!(document.edit(range, "x").is_err());
    }
    assert_eq!(document, parse("é\r\n"));
}

#[test]
fn edit_reconsiders_the_previous_table_row() {
    let source = "# Scope\n\n|= A |= B |\n| C | D\n[line]\n\n# Tail\n";
    let at = source.rfind("[line]").unwrap();
    let mut document = parse(source);
    assert_eq!(document.block(3).unwrap().kind(), Kind::HorizontalLine);

    let changes = document.edit(at..at, "| ").unwrap();
    assert_eq!(changes.old, 1..4);
    assert_eq!(changes.new, 1..3);
    assert_eq!(document.block(2).unwrap().children().count(), 3);
    assert_eq!(document, parse(document.source()));
}

#[test]
fn what_a_header_holds_goes_on_after_empty_lines() {
    let source = "Top\n[header]\n  One\n\n\nTwo\n\nEnd\n";
    let mut document = parse(source);
    let at = source.find("Two").unwrap();
    document.edit(at..at, "  ").unwrap();
    assert_eq!(document, parse(document.source()));
    assert_eq!(document.block(1).unwrap().children().count(), 5);
    document.edit(at..at + 2, "").unwrap();
    assert_eq!(document, parse(source));
}

#[test]
fn fence_before_an_edit_can_be_reused() {
    let source = "# Scope\n\n```\ncode\n```\nText.\n\n# Tail\n";
    let at = source.find("Text").unwrap();
    let mut document = parse(source);
    let changes = document.edit(at..at, "New ").unwrap();
    assert_eq!(changes.old, 1..4);
    assert_eq!(changes.new, 1..4);
    assert_eq!(document, parse(document.source()));
}

#[test]
fn figure_attributes_are_projected_and_width_is_figure_only() {
    let doc = parse("![Alt](assets/x.png \"Caption\") {width=060% align=center #fig-1}\r\n");
    let figure = doc.blocks().next().unwrap();
    assert_eq!(figure.kind(), Kind::Figure);
    assert_eq!(figure.width(), Some(60));
    assert_eq!(figure.alignment(), Some(BlockAlignment::Center));
    assert_eq!(figure.label(), Some("fig-1"));
    assert_eq!(
        figure
            .children()
            .find(|node| node.kind() == Kind::Caption)
            .unwrap()
            .text(),
        "Caption"
    );
    assert_eq!(doc.labels().next().unwrap().1.span(), figure.span());

    // What cannot be stays in the group and says nothing.
    for source in [
        "![Alt](x) {width=0%}",
        "![Alt](x) {width=101%}",
        "![Alt](x) {width=1.5%}",
        "![Alt](x) {width=+5%}",
        "![Alt](x) {width=60}",
        "![Alt](x) {crop=1,2,3}",
        "![Alt](x) {crop=1,2,3,4,5}",
        "![Alt](x) {crop=50,0,50,0}",
        "![Alt](x) {crop=1.25,0,0,0}",
        "Paragraph {crop=1,2,3,4}",
        "# Heading {width=60%}",
        "#. Clause {width=60%}",
    ] {
        let doc = parse(source);
        let block = doc.blocks().next().unwrap();
        assert_eq!(block.width(), None, "{source:?}");
        assert!(block.crop().is_none(), "{source:?}");
        let is_unknown = |node: Node<'_>| node.kind() == Kind::Unknown;
        assert!(block.descendants().any(is_unknown), "{source:?}");
    }
    for source in ["![Alt](x)  {width=60%}", "![Alt](x) {width=60%} "] {
        let kind = parse(source).blocks().next().unwrap().kind();
        assert_eq!(kind, Kind::Paragraph, "{source:?}");
    }
}

#[test]
fn edits_reparse_the_quote_and_item_boundaries_incrementally() {
    let source = "# Heading\n> First\n> Second\nBody\n- First\n  Second\n# Tail\nMore\n";
    for (before, after) in [
        ("> Second", "  Second"),
        ("  Second\n# Tail", " Second\n# Tail"),
    ] {
        let start = source.find(before).unwrap();
        let mut document = parse(source);
        let changes = document.edit(start..start + before.len(), after).unwrap();
        assert_eq!(document, parse(&source.replacen(before, after, 1)));
        assert!(changes.new.end < document.blocks().len());
    }
}

#[test]
fn the_title_of_an_item_leads_what_is_in_it() {
    for (source, leads) in [
        ("#. **Payment**\n   The Buyer pays.\n", true),
        (
            "#. [**Payment**]{color=red}.\n   #. The Buyer pays.\n",
            true,
        ),
        ("#. **Payment**\n", false),
        ("#. **Payment.** The Buyer pays.\n   In euros.\n", false),
        ("#. Payment\n   The Buyer pays.\n", false),
    ] {
        let document = folio_format::parse(source);
        let first = document.blocks().next().unwrap();
        assert_eq!(first.leads(), leads, "{source}");
    }
}

#[test]
fn justification_is_a_prose_attribute() {
    use folio_format::{BlockAlignment, Kind};

    let source = "Prose {#tag align=justify}\r\n#. {align=justify}\n![Alt](assets/item.png) {align=justify}\n|= Header {align=justify} |\n";
    let document = folio_format::parse(source);
    let mut blocks = document.blocks();
    assert_eq!(
        blocks.next().unwrap().alignment(),
        Some(BlockAlignment::Justify)
    );
    let bare = blocks.next().unwrap();
    assert_eq!(bare.alignment(), Some(BlockAlignment::Justify));
    assert!(bare.is_bare_number());
    assert!(blocks.next().unwrap().alignment().is_none());
    let header = blocks
        .next()
        .unwrap()
        .children()
        .next()
        .unwrap()
        .children()
        .find(|node| node.kind() == Kind::HeaderCell)
        .unwrap();
    assert!(header.alignment().is_none());
    assert_eq!(document.source().as_bytes(), source.as_bytes());
}
