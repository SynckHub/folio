use super::{apply, sel};
use folio_format::commands::{
    InlineStyle, LookChange, clear_formatting, look_state, set_look, toggle_inline,
};
use folio_format::{Document, Language, PageFont, RunKind, TextColor, TextLook, TextSize, parse};
use proptest::prelude::*;

const RED: LookChange = LookChange::Color(Some(TextColor::Red));
const BLUE: LookChange = LookChange::Color(Some(TextColor::Blue));
const PLAIN: LookChange = LookChange::Color(None);

fn big() -> LookChange {
    LookChange::Size(TextSize::new(20.))
}

/// `source` with the selection between `‹` and `›`, or a caret at `|`.
fn marked(source: &str) -> (Document, folio_format::commands::Selection) {
    if let Some(at) = source.find('¦') {
        return (parse(&source.replace('¦', "")), sel(at, at));
    }
    let start = source.find('‹').unwrap();
    let end = source.find('›').unwrap() - '‹'.len_utf8();
    (parse(&source.replace(['‹', '›'], "")), sel(start, end))
}

#[test]
fn a_language_is_of_what_is_selected_or_of_the_line_at_the_caret() {
    let spanish = LookChange::Language(Language::read("es-ES"));
    for (source, change, expected) in [
        (
            "In ‹force majeure› only\n",
            LookChange::Language(Language::read("fr")),
            "In [force majeure]{language=fr} only\n",
        ),
        (
            "One\nEl pre¦cio {align=center}\nTwo\n",
            spanish,
            "One\nEl precio {align=center language=es-ES}\nTwo\n",
        ),
        (
            "1. El pre¦cio\n   1.1 Then\n",
            spanish,
            "1. El precio {language=es-ES}\n   1.1 Then\n",
        ),
        (
            "| A | B |\n|---|---|\n| The price | El pre¦cio |\n",
            spanish,
            "| A | B |\n|---|---|\n| The price | [El precio]{language=es-ES} |\n",
        ),
        (
            "Call ‹Acme Zubr› now {language=es-ES}\n",
            LookChange::Language(Some(Language::NONE)),
            "Call [Acme Zubr]{language=none} now {language=es-ES}\n",
        ),
        (
            "El pre¦cio {language=es-ES}\n",
            LookChange::Language(None),
            "El precio\n",
        ),
        // It is no look.
        (
            "‹El precio› {color=red language=es-ES}\n",
            LookChange::Clear,
            "El precio {language=es-ES}\n",
        ),
    ] {
        let (doc, selection) = marked(source);
        let after = apply(&doc, &set_look(&doc, &[selection], change));
        assert_eq!(after.source(), expected, "{source}");
    }
}

#[test]
fn a_part_of_a_line_is_put_between_brackets() {
    for (source, change, expected) in [
        ("Pay by ‹30 June›.\n", RED, "Pay by [30 June]{color=red}.\n"),
        ("Pay ‹by ›June\n", RED, "Pay [by]{color=red} June\n"),
        ("Pay la¦te now\n", RED, "Pay [late]{color=red} now\n"),
        (
            "Pay ‹now› or later\n",
            LookChange::Font(Some(PageFont::TimesNewRoman)),
            "Pay [now]{font=\"Times New Roman\"} or later\n",
        ),
        (
            "‹Pay now› {fill=red bold=no}\n",
            LookChange::Fill(Some(TextColor::Green)),
            "[Pay now]{fill=green} {fill=red bold=no}\n",
        ),
        (
            "‹Pay now› {fill=red bold=no}\n",
            LookChange::SmallCaps(true),
            "Pay now {fill=red bold=no caps=small}\n",
        ),
        (
            "Pay [now]{color=red} ‹or› later\n",
            RED,
            "Pay [now]{color=red} [or]{color=red} later\n",
        ),
        (
            "Pay ‹[now]{color=red} or› later\n",
            RED,
            "Pay [now or]{color=red} later\n",
        ),
        (
            "Pay [one ‹two› three]{color=red} now\n",
            BLUE,
            "Pay [one]{color=red} [two]{color=blue} [three]{color=red} now\n",
        ),
        (
            "Pay [one ‹two›]{color=red} now\n",
            big(),
            "Pay [one]{color=red} [two]{color=red size=20} now\n",
        ),
        (
            "Pay [n¦ow]{color=red} or later\n",
            PLAIN,
            "Pay now or later\n",
        ),
        // Around the marks when it can be, and inside them when it must.
        ("a ‹**b** c› d\n", RED, "a [**b** c]{color=red} d\n"),
        (
            "a **b ‹c** d› e\n",
            RED,
            "a **b [c]{color=red}** [d]{color=red} e\n",
        ),
        ("x^‹2›^ y\n", RED, "x[^2^]{color=red} y\n"),
        (
            "a[footnote: ‹b› c]\n",
            RED,
            "a[footnote: [b]{color=red} c]\n",
        ),
        // A link or a field changes as a whole.
        (
            "See [our ‹terms›](https://a.example) now\n",
            RED,
            "See [[our terms](https://a.example)]{color=red} now\n",
        ),
        (
            "Dear {{‹name›}}, hello\n",
            RED,
            "Dear [{{name}}]{color=red}, hello\n",
        ),
        // Places to fill in stay as they are, and other brackets are guarded.
        (
            "In ‹[●] days› or so\n",
            RED,
            "In [[●] days]{color=red} or so\n",
        ),
        (
            "In ‹[a days› or so\n",
            RED,
            "In [\\[a days]{color=red} or so\n",
        ),
        ("| ‹Fee› | 1 |\n", RED, "| [Fee]{color=red} | 1 |\n"),
        ("> ‹Quoted›\n", RED, "> [Quoted]{color=red}\n"),
        ("- ‹Item›\n", RED, "- Item {color=red}\n"),
        (
            "‹1.5 metres› of rope\n",
            RED,
            "1.5 [metres]{color=red} of rope\n",
        ),
        (
            "\\‹1. Not› a clause\n",
            RED,
            "[1. Not]{color=red} a clause\n",
        ),
        (
            "[‹1. Not›]{color=red} a clause\n",
            PLAIN,
            "\\1. Not a clause\n",
        ),
    ] {
        let (doc, selection) = marked(source);
        let change = set_look(&doc, &[selection], change);
        assert_eq!(apply(&doc, &change).source(), expected, "{source}");
    }
}

#[test]
fn a_whole_line_says_its_look_at_its_end() {
    for (source, change, expected) in [
        ("# ‹Warning›\n", RED, "# Warning {color=red}\n"),
        ("# Warn¦ing\n", RED, "# Warning {color=red}\n"),
        (
            "# ‹Warning› {#w align=center}\n",
            RED,
            "# Warning {#w align=center color=red}\n",
        ),
        (
            "# ‹Warning› {color=red}\n",
            big(),
            "# Warning {color=red size=20}\n",
        ),
        (
            "# ‹Warning› {color=red align=center}\n",
            BLUE,
            "# Warning {align=center color=blue}\n",
        ),
        ("# ‹Warning› {color=red}\n", PLAIN, "# Warning\n"),
        (
            "# ‹Warning› {align=center color=red}\n",
            PLAIN,
            "# Warning {align=center}\n",
        ),
        (
            "4.2 ‹Late [fees]{color=blue}›\n",
            RED,
            "4.2 Late fees {color=red}\n",
        ),
        (
            "‹One line\nand another›\n",
            RED,
            "One line {color=red}\nand another {color=red}\n",
        ),
        ("- 1. ‹Item›\n", RED, "- 1. Item {color=red}\n"),
        // A part that differs from its line.
        (
            "Pay it ‹now› {color=red}\n",
            BLUE,
            "Pay it [now]{color=blue} {color=red}\n",
        ),
        (
            "Pay it ‹now› {color=red}\n",
            PLAIN,
            "[Pay it]{color=red} now\n",
        ),
        (
            "Pay it [‹now›]{color=blue} {color=red}\n",
            RED,
            "Pay it now {color=red}\n",
        ),
        ("‹Text›\r\n", RED, "Text {color=red}\r\n"),
    ] {
        let (doc, selection) = marked(source);
        let change = set_look(&doc, &[selection], change);
        assert_eq!(apply(&doc, &change).source(), expected, "{source}");
    }
}

#[test]
fn an_empty_place_gets_a_piece_to_write_in() {
    let doc = parse("Pay  now\n");
    let change = set_look(&doc, &[sel(4, 4)], RED);
    let doc = apply(&doc, &change);
    assert_eq!(doc.source(), "Pay []{color=red} now\n");
    let caret = change.selections[0];
    assert_eq!(caret, sel(5, 5));
    assert_eq!(look_state(&doc, &[caret]).color, Some(Some(TextColor::Red)));
    let change = set_look(&doc, &[caret], big());
    let doc = apply(&doc, &change);
    assert_eq!(doc.source(), "Pay []{color=red size=20} now\n");
    let inside = parse("Dear {{name}}\n");
    assert!(set_look(&inside, &[sel(8, 8)], RED).edits.is_empty());
    let change = set_look(&doc, &change.selections, LookChange::Clear);
    assert_eq!(apply(&doc, &change).source(), "Pay  now\n");
}

/// A bracket frees a number only at the start of its line, and white space
/// other than spaces and tabs is text before it.
#[test]
fn a_bracket_after_white_space_that_is_text_frees_no_number() {
    for (source, expected) in [
        ("  ‹[1. *a]{color=red}› b*\n", "  \\1. \\*a b\\*\n"),
        ("\u{a0}‹[1. *a]{color=red}› b*\n", "\u{a0}1. \\*a b\\*\n"),
    ] {
        let (doc, selection) = marked(source);
        let change = set_look(&doc, &[selection], PLAIN);
        assert_eq!(apply(&doc, &change).source(), expected, "{source:?}");
    }
}

#[test]
fn marks_and_looks_live_together() {
    let toggle = |source: &str| {
        let (doc, selection) = marked(source);
        let change = toggle_inline(&doc, &[selection], InlineStyle::Bold);
        apply(&doc, &change).source().to_owned()
    };
    assert_eq!(
        toggle("a ‹[b c]{color=red}› d\n"),
        "a [**b c**]{color=red} d\n"
    );
    assert_eq!(
        toggle("a [b ‹c]{color=red} d›\n"),
        "a [b **c**]{color=red} **d**\n"
    );
    assert_eq!(toggle("a **[‹b›]{color=red}** d\n"), "a [b]{color=red} d\n");
    let clear = |source: &str| {
        let (doc, selection) = marked(source);
        let change = clear_formatting(&doc, &[selection]);
        apply(&doc, &change).source().to_owned()
    };
    assert_eq!(clear("a ‹**[b *c*]{color=red}** ==d==›\n"), "a b c d\n");
    assert_eq!(
        clear("# ‹**Big** word› {align=center size=20}\n"),
        "# Big word {align=center}\n"
    );
    assert_eq!(
        clear("a ‹**b**› c {color=red}\n"),
        "[a]{color=red} b [c]{color=red}\n"
    );
}

#[test]
fn the_state_is_what_the_selection_has_in_common() {
    let state = |source: &str| {
        let (doc, selection) = marked(source);
        look_state(&doc, &[selection])
    };
    let mixed = state("‹One [two]{color=red size=14}› {size=14}\n");
    assert_eq!(mixed.color, None);
    assert_eq!(mixed.size, Some(TextSize::new(14.)));
    assert_eq!(mixed.font, Some(None));
}

fn looks(doc: &Document) -> Vec<(char, usize, TextLook)> {
    doc.blocks()
        .flat_map(|block| block.visible_runs())
        .filter_map(|run| match run.kind {
            // The weight is of the whole line.
            RunKind::Visible(style) => Some((
                run.source,
                TextLook {
                    bold: None,
                    ..style.look
                },
            )),
            _ => None,
        })
        .flat_map(|(span, look)| {
            doc.source()[span.clone()]
                .char_indices()
                .map(move |(at, ch)| (ch, span.start + at, look))
        })
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(600))]
    #[test]
    fn a_look_changes_what_is_selected_and_nothing_else(
        parts in prop::collection::vec(prop::sample::select(vec![
            "one ", "two", " three", "**four** ", "*fi ve*", "^six^", "`se ven`", "[●]", "{{name}}",
            "[a link](https://a.example)", "[x y]{color=blue}", "[**z**]{size=14 color=red}", "\n",
            "\n# ", "\n- ", "\n4.2 ", " {color=green}\n", " {align=center}\n", " {caps=small bold=no}\n", " {fill=red above=6}\n", "[u v]{fill=red caps=small}", "\n| ", " | ", "\n> ", "~~a [b]{size=9} c~~",
        ]), 1..12),
        ends in (0usize..200, 0usize..200),
        change in prop::sample::select(vec![RED, BLUE, PLAIN, big(), LookChange::Fill(Some(TextColor::Green)), LookChange::Fill(None),
            LookChange::SmallCaps(true), LookChange::SmallCaps(false),
            LookChange::Language(Language::read("es-ES")), LookChange::Language(None), LookChange::Clear]),
    ) {
        let doc = parse(&parts.concat());
        let place = |at: usize| (0..=at % (doc.source().len() + 1)).rev().find(|&at| doc.source().is_char_boundary(at)).unwrap();
        let (a, b) = (place(ends.0), place(ends.1));
        let (start, end) = (a.min(b), a.max(b));
        prop_assume!(start < end);
        let edit = set_look(&doc, &[sel(start, end)], change);
        let after = apply(&doc, &edit);
        let (old, new) = (looks(&doc), looks(&after));
        prop_assert_eq!(old.iter().map(|x| x.0).collect::<String>(), new.iter().map(|x| x.0).collect::<String>());
        let whole: Vec<_> = doc.blocks().flat_map(|block| std::iter::once(block).chain(block.descendants())).filter(|node| matches!(node.kind(),
            folio_format::Kind::Link | folio_format::Kind::Field | folio_format::Kind::Code)).map(|node| node.span()).collect();
        let numbers: Vec<_> = doc.blocks().flat_map(|block| std::iter::once(block).chain(block.descendants())).filter(|node| node.kind() == folio_format::Kind::LiteralNumber).map(|node| node.span()).collect();
        for (old, new) in old.iter().zip(&new) {
            if old.0.is_whitespace() || numbers.iter().any(|span| span.contains(&old.1)) { continue; }
            let chosen = (start..end).contains(&old.1)
                || whole.iter().any(|span| span.contains(&old.1) && span.start < end && start < span.end);
            let mut expected = old.2;
            if chosen {
                match change {
                    LookChange::Color(color) => expected.color = color,
                    LookChange::Size(size) => expected.size = size,
                    LookChange::Font(font) => expected.font = font,
                    LookChange::Fill(fill) => expected.fill = fill,
                    LookChange::SmallCaps(on) => expected.small_caps = on,
                    LookChange::Language(language) => expected.language = language,
                    LookChange::Clear => expected = TextLook { language: expected.language, ..TextLook::default() },
                }
            }
            prop_assert_eq!(new.2, expected, "{:?} in {:?} -> {:?}", old.0, doc.source(), after.source());
        }
        // Once more changes nothing.
        let again = set_look(&after, &edit.selections, change);
        if start < end {
            let twice = apply(&after, &again);
            prop_assert_eq!(looks(&twice).iter().map(|x| (x.0, x.2)).filter(|x| !x.0.is_whitespace()).collect::<Vec<_>>(),
                new.iter().map(|x| (x.0, x.2)).filter(|x| !x.0.is_whitespace()).collect::<Vec<_>>());
        }
    }
}
