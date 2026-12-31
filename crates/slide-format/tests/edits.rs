//! What an edit changes in the text, and what it leaves.

use proptest::prelude::*;
use slide_format::{Deck, Dot, End, Id, Kind, Part, Place, Side, Slide, Thing};

const SLIDE: &str = "\
::: slide
# Project Alder completes in January
[row]
  [column]
    - All consents are in
    - Escrow is agreed at 10%
    [number]
      £4.2m
      paid to the sellers
  [window Payments by month] {width=58%}
    [note] {on=Jan}
      Completion
:::
";

fn slide(text: &str) -> Slide {
    match Deck::parse(text).parts.remove(0) {
        Part::Slide(slide) => slide.as_ref().clone(),
        part => panic!("{part:?}"),
    }
}

/// The first thing that has this in its head or its text.
fn id(slide: &Slide, text: &str) -> Id {
    let has = |thing: &&Thing| {
        let kind = format!("{:?}", thing.kind);
        kind.contains(text) || thing.lines.iter().any(|line| line.contains(text))
    };
    let all = slide.root.all();
    all.into_iter().skip(1).find(has).expect(text).id
}

const PLACE: Place = Place {
    x: 1.504,
    y: 2.,
    width: 6.,
    height: 1.25,
};

#[test]
fn a_thing_put_somewhere_changes_only_its_head_and_comes_back() {
    let mut slide = slide(SLIDE);
    let chart = id(&slide, "Payments");
    assert!(slide.place(chart, PLACE));
    let placed = "by month] {width=58% at=1.5,2 box=6x1.25}";
    assert_eq!(slide.text(), SLIDE.replace("by month] {width=58%}", placed));
    assert!(slide.back_to_layout(chart));
    assert_eq!(slide.text(), SLIDE);
    assert!(!slide.back_to_layout(chart));

    // What had no head gets one, and loses it again.
    let mut slide = self::slide(SLIDE);
    for text in ["Alder", "consents"] {
        let thing = id(&slide, text);
        slide.place(thing, PLACE);
        let reread = self::slide(&slide.text());
        assert!(slide.text().contains("] {at=1.5,2 box=6x1.25}\n"));
        assert_eq!(shape(&reread.root), shape(&slide.root));
        slide.back_to_layout(thing);
        assert_eq!(slide.text(), SLIDE);
    }
}

#[test]
fn a_line_keeps_its_direction_and_what_is_in_front_is_written_only_when_it_has_to_be() {
    let text = "::: slide\nHere\n[line] {at=6,2 to=1,5 arrow}\n[text] {at=1,1 box=2x1}\n  One\n\
                [text] {at=2,1 box=2x1}\n  Two\n:::\n";
    let mut slide = slide(text);
    let line = slide.root.things[1].id;
    let place = Place {
        x: 2.,
        y: 3.,
        width: 5.,
        height: 3.,
    };
    assert!(slide.place(line, place));
    let moved = text.replace("at=6,2 to=1,5", "at=7,3 to=2,6");
    assert_eq!(slide.text(), moved);
    assert!(slide.stretch(line, [Some(End::At(1., 1.)), Some(End::At(2.125, 2.))]));
    let pulled = text.replace("at=6,2 to=1,5", "at=1,1 to=2.13,2");
    assert_eq!(slide.text(), pulled);

    let (one, two) = (id(&slide, "One"), id(&slide, "Two"));
    let order = |slide: &Slide| {
        let painted = slide.root.painted().into_iter().map(|thing| thing.id);
        painted
            .filter(|id| *id != slide.root.id)
            .collect::<Vec<_>>()
    };
    let here = id(&slide, "Here");
    // The last one is in front already.
    slide.bring_to_front(two);
    assert_eq!(slide.text(), pulled);
    slide.bring_to_front(one);
    assert!(slide.text().contains("{at=1,1 box=2x1 layer=1}"));
    assert_eq!(order(&slide), [here, line, two, one]);
    slide.send_to_back(one);
    assert!(slide.text().contains("{at=1,1 box=2x1 layer=-1}"));
    assert_eq!(order(&slide), [one, here, line, two]);
    // One step at a time: over the layout, and over the next one that has a place.
    assert!(slide.step_layer(one, true));
    assert_eq!(order(&slide), [here, one, line, two]);
    assert!(slide.step_layer(one, true));
    assert_eq!(order(&slide), [here, line, one, two]);
    assert!(slide.step_layer(one, false));
    assert_eq!(order(&slide), [here, one, line, two]);
    assert!(slide.step_layer(one, false));
    assert_eq!(order(&slide), [one, here, line, two]);
    assert!(!slide.step_layer(one, false));
    // What has no place has no layer.
    assert!(!slide.send_to_back(here));
    slide.back_to_layout(one);
    slide.back_to_layout(line);
    assert!(slide.text().contains("\n[line]\n"), "{}", slide.text());
    slide.back_to_layout(two);
    assert!(!slide.text().contains("layer"));
}

#[test]
fn a_group_moves_together_and_its_copy_is_another_one() {
    let text = "::: slide\nHere\n[text] {at=1,1 box=2x1}\n  One\n\
                [text] {at=4,1 box=2x1}\n  Two\n[text] {at=7,1 box=2x1 group=1}\n  Three\n:::\n";
    let mut slide = slide(text);
    let (here, one, two) = (id(&slide, "Here"), id(&slide, "One"), id(&slide, "Two"));
    // What stands in the layout has no group.
    assert!(!slide.group(&[here, one], true));
    assert_eq!(slide.text(), text);
    assert!(slide.group(&[one, two], true));
    let grouped = text.replace("box=2x1}", "box=2x1 group=2}");
    assert_eq!(slide.text(), grouped);
    assert_eq!(slide.grouped(two), [one, two]);
    assert_eq!(slide.grouped(here), [here]);

    for id in [one, two] {
        assert!(slide.leave_copy(id));
    }
    slide.regroup(&[one, two]);
    assert_eq!(slide.grouped(one), [one, two]);
    assert_eq!(slide.text().matches("group=2").count(), 2);
    assert_eq!(slide.text().matches("group=3").count(), 2);
    // A part of a group alone is none.
    slide.regroup(&[one]);
    assert_eq!(slide.grouped(one), [one]);

    let mut slide = self::slide(&grouped);
    let one = id(&slide, "One");
    let ids = slide.grouped(one);
    assert!(slide.group(&ids, false));
    assert_eq!(slide.text(), text);
}

#[test]
fn a_thing_joins_another() {
    // On the other side of the same row, with the bullets as they were.
    let mut slide = slide(SLIDE);
    let (chart, bullets) = (id(&slide, "Payments"), id(&slide, "consents"));
    let column = slide.root.parent_of(bullets).unwrap().0.id;
    assert!(slide.join(chart, column, Side::Left));
    assert_eq!(
        slide.text(),
        "\
::: slide
# Project Alder completes in January
[row]
  [window Payments by month] {width=58%}
    [note] {on=Jan}
      Completion
  [column]
    - All consents are in
    - Escrow is agreed at 10%
    [number]
      £4.2m
      paid to the sellers
:::
"
    );

    // The other way round, the one that is moved has no part of its own, and the chart keeps its.
    let swapped = slide.text();
    let mut slide = self::slide(SLIDE);
    assert!(slide.join(column, chart, Side::Right));
    assert_eq!(slide.text(), swapped);

    // Beside one thing of the column: the row that is left over goes.
    let mut slide = self::slide(SLIDE);
    assert!(slide.join(chart, bullets, Side::Right));
    assert_eq!(
        slide.text(),
        "\
::: slide
# Project Alder completes in January
[row]
  - All consents are in
  - Escrow is agreed at 10%
  [window Payments by month]
    [note] {on=Jan}
      Completion
[number]
  £4.2m
  paid to the sellers
:::
"
    );

    // Not on itself, not in what it holds, and nothing beside a mark.
    let mut slide = self::slide(SLIDE);
    let note = id(&slide, "Note");
    for (thing, to) in [
        (chart, chart),
        (column, bullets),
        (bullets, note),
        (note, bullets),
    ] {
        assert!(!slide.join(thing, to, Side::Below));
        assert_eq!(slide.text(), SLIDE);
    }
}

#[test]
fn a_thing_lies_on_another() {
    let mut slide = slide(SLIDE);
    let (number, chart) = (id(&slide, "Number"), id(&slide, "Payments"));
    assert!(slide.lay(number, chart, PLACE));
    assert_eq!(
        slide.text(),
        "\
::: slide
# Project Alder completes in January
[row]
  - All consents are in
  - Escrow is agreed at 10%
  [window Payments by month] {width=58%}
    [note] {on=Jan}
      Completion
    [number] {at=1.5,2 box=6x1.25}
      £4.2m
      paid to the sellers
:::
"
    );
    assert!(!slide.back_to_layout(number));
}

#[test]
fn two_texts_stay_two() {
    let text = "::: slide\nOne\n[line]\nTwo\n:::\n";
    let mut slide = slide(text);
    let line = id(&slide, "Line");
    slide.remove(line);
    assert_eq!(slide.text(), "::: slide\nOne\n\nTwo\n:::\n");
    let new = Thing::with_lines(Kind::Text, &["# Three", "", "Four"]);
    slide.add(new);
    let two = id(&slide, "Two");
    let first = id(&slide, "One");
    slide.insert(
        Thing::with_lines(Kind::Text, &["[row]"]),
        first,
        Side::Above,
    );
    slide.join(two, first, Side::Above);
    assert_eq!(
        slide.text(),
        "::: slide\n[text]\n  [row]\nTwo\n\nOne\n[text]\n  # Three\n\n  Four\n:::\n"
    );
}

#[test]
fn an_edit_keeps_the_spelling_of_the_rest() {
    let text = "::: slide  {cover}\r\n\r\n# Title  \r\n\t[row]   {title=\"A b\"  width=3}\r\n\t\t[text]\r\n\r\n\t\t\tOne  \r\n\t\t  Less\r\n\t\t[line]\r\n  \r\n:::";
    let mut slide = slide(text);
    let line = id(&slide, "Line");
    slide.set(line, "color", Some("red"));
    assert_eq!(slide.text(), text.replace("[line]", "[line] {color=red}"));
    slide.set(line, "color", None);
    assert_eq!(slide.text(), text);
    let one = id(&slide, "One");
    slide.place(one, PLACE);
    assert_eq!(
        slide.text(),
        text.replace("[text]", "[text] {at=1.5,2 box=6x1.25}")
    );
}

type Shape = (
    String,
    Vec<(String, Option<String>)>,
    Vec<String>,
    Vec<Shape2>,
);
#[derive(Clone, Debug, Eq, PartialEq)]
struct Shape2(Shape);

fn shape(thing: &Thing) -> Shape {
    let owned = |(name, value): (&str, Option<&str>)| (name.into(), value.map(Into::into));
    (
        format!("{:?}", thing.kind),
        thing.attributes.iter().map(owned).collect(),
        thing.lines.clone(),
        thing
            .things
            .iter()
            .map(|thing| Shape2(shape(thing)))
            .collect(),
    )
}

/// The text of all things, wherever they are.
fn content(slide: &Slide) -> Vec<String> {
    let mut content = Vec::new();
    for thing in slide.root.all() {
        if !thing.kind.is_group() {
            content.push(format!("{:?} {:?}", thing.kind, thing.lines));
        }
    }
    content.sort();
    content
}

fn line() -> impl Strategy<Value = String> {
    let text = prop::sample::select(vec![
        "",
        "  ",
        "# Title",
        "## Second",
        "- Bullet",
        "Plain text",
        "| a | b |",
        "[row]",
        "[column]",
        "[row] {title=\"T\" fill=red}",
        "[column] {width=30%}",
        "[text]",
        "[text] {at=2,1 box=3x3}",
        "[number]",
        "[title]",
        "[table]",
        "[line]",
        "[source]",
        "[window Sales]",
        "[window Sales] {width=60%}",
        "[note] {on=B2}",
        "[circle]",
        "![P](a.png)",
        "[video]",
        "\\[row]",
        "[text] {",
        "```",
        "é✓  ",
        "\u{a0}",
        // Only at the start of a line does this end a slide.
        " :::",
        " ::: slide",
    ]);
    (0..6usize, text, prop::bool::weighted(0.03)).prop_map(|(depth, text, tab)| {
        let spaces = if tab { "\t".into() } else { " ".repeat(depth) };
        format!("{spaces}{text}")
    })
}

fn any_slide() -> impl Strategy<Value = String> {
    let lines = prop::collection::vec(line(), 0..22);
    (lines, prop::bool::weighted(0.2)).prop_map(|(lines, crlf)| {
        let newline = if crlf { "\r\n" } else { "\n" };
        let mut text = format!("::: slide{newline}");
        for line in lines {
            text += &line;
            text += newline;
        }
        text + ":::" + newline
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(3000))]

    #[test]
    fn whatever_is_done_reads_back_the_same(
        text in any_slide(),
        steps in prop::collection::vec((0..7u8, any::<u16>(), any::<u16>(), 0..4u8), 1..12),
    ) {
        let mut slide = slide(&text);
        prop_assert_eq!(slide.text(), text);
        for (what, first, second, side) in steps {
            let ids: Vec<Id> = slide.root.all().iter().skip(1).map(|thing| thing.id).collect();
            if ids.is_empty() {
                break;
            }
            let id = ids[first as usize % ids.len()];
            let to = ids[second as usize % ids.len()];
            let side = [Side::Left, Side::Right, Side::Above, Side::Below][side as usize];
            let before = (slide.text(), content(&slide));
            let done = match what {
                0..=2 => slide.join(id, to, side),
                3 => slide.place(id, PLACE),
                4 => slide.lay(id, to, PLACE),
                5 => slide.back_to_layout(id),
                _ => {
                    slide.insert(Thing::with_lines(Kind::Text, &["New"]), to, side).is_some()
                }
            };
            let now = slide.text();
            if !done {
                prop_assert_eq!(&before.0, &now);
            }
            if what < 6 {
                prop_assert_eq!(before.1, content(&slide));
            }
            let reread = self::slide(&now);
            prop_assert_eq!(shape(&slide.root), shape(&reread.root), "{}\n---\n{}", before.0, now);
            if second % 2 == 0 {
                slide = reread;
            }
        }
    }
}

#[test]
fn slides_come_go_and_move_and_the_text_between_them_stays() {
    let text = "::: look {font=Arial}\n:::\n\n::: slide\nA\n:::\n\nBetween\n::: slide\nB\n:::\n\n::: slide\nC\n:::";
    let change = |edit: &dyn Fn(&mut Deck)| {
        let mut deck = Deck::parse(text);
        edit(&mut deck);
        deck.text()
    };
    let new = "::: slide\nNew\n:::\n";
    assert_eq!(
        change(&|deck| assert_eq!(deck.insert_slides(1, new), 1)),
        text.replace("::: slide\nB", "::: slide\nNew\n:::\n\n::: slide\nB")
    );
    assert_eq!(
        change(&|deck| assert_eq!(deck.insert_slides(3, new), 1)),
        format!("{text}\n\n{new}")
    );
    assert_eq!(
        change(&|deck| assert!(deck.duplicate_slide(2))),
        format!("{text}\n\n::: slide\nC\n:::")
    );
    assert_eq!(
        change(&|deck| assert!(deck.remove_slide(0))),
        text.replacen("::: slide\nA\n:::\n", "", 1)
    );
    assert_eq!(
        change(&|deck| assert!(deck.remove_slide(2))),
        text.replace("\n::: slide\nC\n:::", "")
    );
    assert_eq!(
        change(&|deck| assert!(deck.move_slide(2, 0))),
        "::: look {font=Arial}\n:::\n\n::: slide\nC\n:::\n\nBetween\n::: slide\nA\n:::\n\n::: slide\nB\n:::\n"
    );
    assert_eq!(
        change(&|deck| deck.set_look("accent", Some("red"))),
        text.replace("Arial}", "Arial accent=red}")
    );
    assert_eq!(
        change(&|deck| deck.set_look("font", None)),
        text.replace(" {font=Arial}", "")
    );
    let mut empty = Deck::parse("");
    assert_eq!(empty.insert_slides(0, new), 1);
    empty.set_look("font", Some("Georgia"));
    assert_eq!(
        empty.text(),
        format!("::: look {{font=Georgia}}\n:::\n\n{new}")
    );
    for (span, slide) in Deck::parse(text)
        .slide_spans()
        .into_iter()
        .zip(["A", "B", "C"])
    {
        assert_eq!(&text[span].trim_end(), &format!("::: slide\n{slide}\n:::"));
    }
}

#[test]
fn a_thing_is_the_same_one_after_the_text_is_read_again() {
    let mut deck = Deck::parse(SLIDE);
    let of = |deck: &Deck, text: &str| id(deck.slide(0).unwrap(), text);
    let consents = of(&deck, "consents");
    let money = of(&deck, "4.2m");
    let slide = deck.slide_mut(0).unwrap();
    let row = slide.root.parent_of(consents).unwrap().0.id;
    let new = slide
        .insert(
            Thing::with_lines(Kind::Text, &["New"]),
            consents,
            Side::Above,
        )
        .unwrap();
    assert!(slide.join(money, row, Side::Right));
    let mut again = Deck::parse(&deck.text());
    again.keep_ids(&deck);
    for (text, id) in [("consents", consents), ("4.2m", money), ("New", new)] {
        assert_eq!(of(&again, text), id, "{text}");
    }
    // Somebody took the first line out of the text, and wrote a slide before it.
    let text = again
        .text()
        .replace("[text]\n", "")
        .replace("    New\n", "");
    let mut third = Deck::parse(&format!("::: slide\nBefore\n:::\n{text}"));
    third.keep_ids(&again);
    let slide = third.slide(1).unwrap();
    assert_eq!(self::id(slide, "4.2m"), money);
}

#[test]
fn a_line_holds_on_to_things_by_their_names() {
    let mut deck = Deck::parse(
        "::: slide\n[text] {shape=oval at=1,1 box=2x1}\n[text] {name=buyer at=5,1 box=2x1}\n  Buyer\n[line] {at=3,1.5 to=5,1.5 arrow}\n:::\n",
    );
    let slide = deck.slide_mut(0).unwrap();
    let ids: Vec<_> = slide.root.things.iter().map(|thing| thing.id).collect();
    let [oval, buyer, line] = ids[..] else {
        panic!("three things")
    };
    let first = slide.name(oval).unwrap();
    assert_eq!(slide.name(line), None);
    assert!(slide.stretch(line, [Some(End::On(first, Dot::Right)), None]));
    let last = slide.name(buyer).unwrap();
    assert!(slide.stretch(line, [None, Some(End::On(last, Dot::Left))]));
    assert!(
        slide
            .text()
            .contains("name=1}\n[text] {name=buyer at=5,1 box=2x1}\n  Buyer\n[line] {at=1.right to=buyer.left arrow}"),
        "{}",
        slide.text()
    );
    assert_eq!(deck.check(), []);
    // Copies hold on to one another.
    let slide = deck.slide_mut(0).unwrap();
    let copies: Vec<_> = [oval, line]
        .map(|id| slide.thing(id).unwrap().clone())
        .into_iter()
        .map(|thing| slide.add(thing))
        .collect();
    slide.regroup(&copies);
    assert!(
        slide
            .text()
            .contains("name=2}\n[line] {at=2.right to=buyer.left arrow}"),
        "{}",
        slide.text()
    );
    assert!(slide.loose_ends().is_empty());
    assert!(slide.remove(oval));
    assert_eq!(slide.loose_ends(), [line]);
    assert_eq!(deck.check().len(), 1);
    let slide = deck.slide_mut(0).unwrap();
    slide.let_go(line, [(3., 1.5), (5., 1.5)], |name| name == "buyer");
    assert!(slide.loose_ends().is_empty());
    let line = slide.thing(line).unwrap().line_ends().unwrap();
    assert_eq!(line, [End::At(3., 1.5), End::On("buyer".into(), Dot::Left)]);
}

#[test]
fn a_dot_is_on_the_form() {
    let dots = |shape: slide_format::Shape| {
        let outline = shape.outline(100., 60., None);
        Dot::ALL.map(|dot| {
            let (x, y) = dot.on(Some(&outline), 100., 60.);
            (x.round(), y.round())
        })
    };
    assert_eq!(
        dots(slide_format::Shape::Oval),
        [(50., 0.), (100., 30.), (50., 60.), (0., 30.)]
    );
    assert_eq!(
        dots(slide_format::Shape::Triangle),
        [(50., 0.), (75., 30.), (50., 60.), (25., 30.)]
    );
}

#[test]
fn notes_stay_at_the_end_and_a_hidden_slide_has_no_number() {
    let text =
        "::: slide\n# One\n:::\n\n::: slide {cover}\n# Two\n:::\n\n::: slide\n# Three\n:::\n";
    let mut deck = Deck::parse(text);
    let slide = deck.slide_mut(1).unwrap();
    assert!(slide.write_notes("Say hello\n\n- Be brief") && slide.hide(true));
    assert!(!slide.hide(true) && !slide.write_notes("Say hello\n\n- Be brief"));
    slide.add(Thing::with_lines(Kind::Text, &["More"]));
    let written = "::: slide\n# One\n:::\n\n::: slide {cover hidden}\n# Two\nMore\n[speaker]\n  \
                   Say hello\n\n  - Be brief\n:::\n\n::: slide\n# Three\n:::\n";
    assert_eq!(deck.text(), written);
    assert_eq!(
        [0, 1, 2].map(|index| deck.number(index)),
        [Some(1), None, Some(2)]
    );
    assert_eq!(
        Deck::parse(written).slide(1).unwrap().notes(),
        "Say hello\n\n- Be brief"
    );
    let slide = deck.slide_mut(1).unwrap();
    assert_eq!(slide.without_notes().root.things.len(), 2);
    let more = slide.root.things[1].id;
    assert!(slide.write_notes(" \n") && slide.hide(false) && slide.remove(more));
    assert_eq!(deck.text(), text);
}

#[test]
fn another_layout_takes_what_the_slide_says_and_loses_nothing() {
    let layout = |body: &str| slide(&format!("::: slide\n[title]\n{body}:::\n"));
    let columns = layout("[row]\n  [text]\n  [text] {width=30%}\n");
    let text = "\
::: slide
# Three things
All consents are in
[text] {at=1,5 box=4x1}
  Stays there
[row]
  [text] {width=70%}
    - One
      - Two
  [number]
    4.2m
[source]
  The accounts
[speaker]
  Slowly
:::
";
    let mut arranged = slide(text);
    assert!(arranged.arrange_as(&columns));
    assert_eq!(
        arranged.text(),
        "\
::: slide
# Three things
[row]
  All consents are in
  [column] {width=30%}
    - One
      - Two
    [number]
      4.2m
[text] {at=1,5 box=4x1}
  Stays there
[source]
  The accounts
[speaker]
  Slowly
:::
"
    );
    assert!(!arranged.arrange_as(&columns));

    // Each goes where there is a place for its like, and an empty text is none.
    let mut arranged = slide("::: slide\n# Title\nWords\n[text]\n[number]\n  7\n:::\n");
    arranged.arrange_as(&layout("[row]\n  [number]\n  [number]\n[text]\n"));
    assert_eq!(
        arranged.text(),
        "::: slide\n# Title\n[row]\n  [number]\n    7\n  [number]\nWords\n:::\n"
    );
    // Without a title there, only an empty one goes.
    arranged.arrange_as(&slide("::: slide {section}\n:::\n"));
    assert_eq!(
        arranged.text(),
        "::: slide {section}\n# Title\n[number]\n  7\nWords\n:::\n"
    );
}
