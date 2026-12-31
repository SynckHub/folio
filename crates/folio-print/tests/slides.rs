use std::io;

use folio_print::{
    Hidden, HiddenPart, SlideDeck, bare_slides, check_slides, layout_slide, layout_slides,
};
use slide_format::{Deck, Kind};

struct Nothing;

impl folio_format::Resources for Nothing {
    fn asset(&self, _: &str) -> io::Result<Vec<u8>> {
        Err(io::ErrorKind::NotFound.into())
    }
}

fn lay_out(text: &str) -> (Deck, SlideDeck) {
    let deck = Deck::parse(text);
    let slides = layout_slides(&deck, &Nothing).unwrap();
    (deck, slides)
}

/// Left, top, width and height of the things of a kind, in whole points.
fn places(deck: &Deck, slides: &SlideDeck, kind: &Kind) -> Vec<[i32; 4]> {
    let slide = deck.slides().next().unwrap();
    let things = slide.root.all().into_iter();
    things
        .filter(|thing| thing.kind == *kind)
        .map(|thing| {
            let rect = &slides.slides[0].get(thing.id).unwrap().rect;
            [rect.left, rect.top, rect.width, rect.height].map(|side| side.round() as i32)
        })
        .collect()
}

#[test]
fn a_thing_that_somebody_put_elsewhere_leaves_its_place_empty_only_in_a_group() {
    let slide = |at: &str| {
        lay_out(&format!(
            "::: slide\n[row]\n  [text]\n    One\n  [text]{at}\n    Two\n[text]\n  Three\n:::\n"
        ))
    };
    let (deck, before) = slide("");
    let before = places(&deck, &before, &Kind::Text);
    // Two parts of the 876 points between the sides, with 24 between them.
    assert_eq!(before[0][..3], [42, 30, 426]);
    assert_eq!(before[1][..3], [492, 30, 426]);
    let (deck, after) = slide(" {at=8,4 box=5x2}");
    let after = places(&deck, &after, &Kind::Text);
    // A square is 60 points. The others do not move.
    assert_eq!(after, [before[0], [480, 240, 300, 120], before[2]]);
}

#[test]
fn a_check_has_what_the_text_says_and_what_is_missing_or_does_not_fit() {
    let lines = "Much\n".repeat(40);
    let deck = Deck::parse(&format!(
        "::: slide {{hidden}}\n[row]{{fill=accent}}\n[number]\n:::\n::: slide\n\
         ![Logo](assets/logo.png)\nPrice: {{{{price}}}}\n{lines}:::\n"
    ));
    let said: Vec<_> = check_slides(&deck, &Nothing)
        .into_iter()
        .map(|problem| (problem.line, problem.message))
        .collect();
    let has = |line, words: &str| {
        let mut said = said.iter();
        said.any(|(own, message)| *own == line && message.contains(words))
    };
    assert!(has(2, "a space between"), "{said:?}");
    assert!(has(3, "`[number]` has no text"), "{said:?}");
    assert!(has(6, "no picture `assets/logo.png`"), "{said:?}");
    assert!(has(5, "smaller `size`"), "{said:?}");
    assert!(has(7, "goes over the edge"), "{said:?}");
    assert!(has(7, "`price` has no value"), "{said:?}");
    assert_eq!(said.len(), 6, "{said:?}");
}

#[test]
fn a_slide_says_what_is_wrong_with_it() {
    let lines = "Much\n".repeat(40);
    let (_, slides) = lay_out(&format!(
        "::: slide\n{lines}:::\n::: slide\nHere\n[text] {{at=0.7,0.5 box=3x1}}\n  On it\n\
         [text] {{at=15.8,2 box=4x1}}\n  Far\n:::\n"
    ));
    let said: Vec<Vec<_>> = slides
        .slides
        .iter()
        .map(|slide| slide.problems.iter().map(|problem| problem.line).collect())
        .collect();
    assert_eq!(said, [vec![1, 2], vec![45, 47]]);
    // Words on a form without any, and on what was sent to the back, are there on purpose.
    let (_, slides) = lay_out(
        "::: slide\nHere\n[text] {shape=oval fill=accent at=0.5,0.3 box=4x1 layer=-1}\n  Behind\n\
         [text] {shape=rectangle fill=accent at=2,4 box=4x2}\n[text] {at=3,4.5 box=2x1}\n  On it\n\
         [line] {at=1,1 to=6,6 arrow=both}\n:::\n",
    );
    assert_eq!(slides.slides[0].problems, []);
    // An icon on a card hides nothing, unless it stands on the words.
    let (_, slides) = lay_out(
        "::: slide\n[text] {shape=rounded margin=6,6,6,60 at=1,3 box=6x1}\n  Card\n\
         [text] {shape=oval fill=accent at=1.2,3.2 box=0.6x0.6}\n\
         [text] {shape=oval fill=accent at=2,3.2 box=0.6x0.6}\n:::\n",
    );
    let said: Vec<_> = slides.slides[0].problems.iter().collect();
    assert_eq!(said.len(), 1, "{said:?}");
}

#[test]
fn a_picture_on_a_cover_stays_on_the_slide() {
    let cover = |things: &str| lay_out(&format!("::: slide {{cover}}\n{things}:::\n"));
    for things in [
        "![One](assets/one.png)\n",
        "# Offer\n## Second round\n![One](assets/one.png)\n",
        "![One](assets/one.png) {at=1,1 box=8x4}\n![Two](assets/two.png)\n",
    ] {
        let (deck, slides) = cover(things);
        let slide = deck.slides().next().unwrap();
        for thing in slide.root.all().into_iter().skip(1) {
            let rect = slides.slides[0].get(thing.id).unwrap().rect;
            // The room for what is in the layout ends 42 points above the edge.
            assert!(
                rect.top >= 30. && rect.top + rect.height <= 498.1,
                "{things}"
            );
        }
    }
    // What it says is in the middle, as before.
    let (deck, slides) = cover("# Offer\n");
    let [_, top, _, height] = places(&deck, &slides, &Kind::Title)[0];
    assert!((top + height / 2 - 264).abs() <= 1);
}

#[test]
fn what_lies_beside_a_slide_is_seen_only_by_those_who_work_on_it() {
    let on = "::: slide\nHere\n";
    let beside = "[text] {at=-5,2 box=4x1}\n  Ask the bank[footnote: By Monday]\n";
    let deck = Deck::parse(&format!("{on}{beside}:::\n"));
    let printed = layout_slides(&deck, &Nothing).unwrap();
    assert!(printed.slides[0].problems.is_empty());
    assert_eq!(printed.print.page_size(0), (960., 540.));
    // Neither its words nor its footnote are in the file.
    let alone = layout_slides(&Deck::parse(&format!("{on}:::\n")), &Nothing).unwrap();
    assert_eq!(printed.print.pdf().unwrap(), alone.print.pdf().unwrap());

    let work = layout_slide(&deck, 0, &Nothing, &[], Some([235; 3])).unwrap();
    let bounds = work.slides[0].bounds;
    assert!(bounds.left <= -300. && bounds.top == 0.);
    assert_eq!(bounds.left + bounds.width, 960.);
    let lines = work.print.lines(0).iter();
    assert!(lines.clone().any(|line| line.text.contains("Ask the bank")));
}

#[test]
fn what_is_in_hand_keeps_its_room_and_is_not_drawn() {
    let text = "::: slide\n[text]\n  One\n| A | B \\| C |\n| 1 | 2 |\n:::\n";
    let deck = Deck::parse(text);
    let draw = |hidden: &[Hidden]| {
        let slides = layout_slide(&deck, 0, &Nothing, hidden, None).unwrap();
        (slides.print.rasterize(0, 1.).unwrap(), slides.slides)
    };
    let (whole, slides) = draw(&[]);
    let [title, table] = [0, 1].map(|index| slides[0].things[index].clone());
    let source = "| A | B \\| C |\n| 1 | 2 |";
    let words: Vec<_> = table
        .cells
        .iter()
        .map(|cell| (cell.row, cell.column, &source[cell.source.clone()]))
        .collect();
    assert_eq!(
        words,
        [(0, 0, "A"), (0, 1, "B \\| C"), (1, 0, "1"), (1, 1, "2")]
    );
    for (id, part, rect) in [
        (title.id, HiddenPart::Words, title.rect),
        (
            table.id,
            HiddenPart::Cell { row: 1, column: 1 },
            table.cells[3].inner,
        ),
        (table.id, HiddenPart::All, table.rect),
    ] {
        let hidden = Hidden { id, part };
        let (now, places) = draw(&[hidden]);
        assert_eq!(
            places[0].get(id).unwrap().rect,
            slides[0].get(id).unwrap().rect
        );
        let changed: Vec<_> = whole
            .enumerate_pixels()
            .filter(|(x, y, pixel)| now.get_pixel(*x, *y) != *pixel)
            .map(|(x, y, _)| (x as f32, y as f32))
            .collect();
        assert!(!changed.is_empty(), "{part:?}");
        assert!(changed.iter().all(|(x, y)| {
            (rect.left - 1. ..rect.left + rect.width + 1.).contains(x)
                && (rect.top - 1. ..rect.top + rect.height + 1.).contains(y)
        }));
    }
}

#[test]
fn a_line_goes_where_the_things_go_that_it_holds_on_to() {
    let ends = |place: &str, last: &str| {
        let deck = Deck::parse(&format!(
            "::: slide\n[text] {{name=a shape=oval at={place} box=2x1}}\n[row]\n  [text] {{name=b}}\n    B\n  [text]\n    C\n[line] {{at=a.right to={last}}}\n:::\n"
        ));
        let out = layout_slide(&deck, 0, &Nothing, &[], None).unwrap();
        let slide = &out.slides[0];
        let line = deck.slide(0).unwrap().root.things.last().unwrap().id;
        let b = deck.slide(0).unwrap().named("b").unwrap().id;
        let left = slide.get(b).unwrap().rect.left;
        (slide.get(line).map(|line| line.ends.unwrap()), left)
    };
    let square = 60.;
    let (line, left) = ends("4,5", "b.left");
    let [from, to] = line.unwrap();
    assert_eq!(from, (6. * square, 5.5 * square));
    assert_eq!(to.0, left);
    let ([from, _], _) = (ends("7,3", "b.left").0.unwrap(), ());
    assert_eq!(from, (9. * square, 3.5 * square));
    assert!(ends("4,5", "gone.left").0.is_none());
}

#[test]
fn others_see_no_notes_and_no_hidden_slides() {
    let text = "::: slide\n# One\n[speaker]\n  A secret\n:::\n::: slide {hidden}\n# Two\n:::\n\
                ::: slide\n# Three\n:::\n";
    let (_, slides) = lay_out(text);
    assert_eq!(slides.slides.len(), 2);
    assert_eq!(slides.slides[0].things.len(), 1);
    let words = |page: usize| {
        let lines = slides.print.lines(page).iter();
        lines.map(|line| line.text.clone()).collect::<Vec<_>>()
    };
    assert_eq!([words(0), words(1)], [["One"], ["Three"]]);
}

#[test]
fn what_moves_has_its_own_picture() {
    let deck = Deck::parse(
        "::: slide\n[text] {shape=oval fill=accent at=1,1 box=3x2 turn=20 enter=\"1 fade\"}\n:::\n\
         ::: slide\n# Title\n[text] {fill=#ff0000 at=1,3 box=4x4 enter=\"1 fade one-by-one\"}\n  One\n  Two\n\
         [text] {fill=accent at=2,4 box=4x1}\n  Before it\n[row] {at=9,3 box=4x2 emphasis=\"2 pulse\"}\n  A\n  B\n:::\n",
    );
    let layers = |index| folio_print::slide_layers(&deck, index, &Nothing).unwrap();
    let slide = deck.slides().nth(1).unwrap();
    let things = &slide.root.things;
    let (text, row) = (things[1].id, things[3].id);
    let out = layers(1);
    let of: Vec<_> = out.layers.iter().map(|layer| layer.of).collect();
    let expected = [
        None,
        Some((text, Some(0))),
        Some((text, Some(1))),
        None,
        Some((row, None)),
        None,
    ];
    assert_eq!(of, expected);
    // The first paragraph brings the ground of the text, and the second one only its words.
    let square = (out.size.0 / 16.) as u32;
    let (x, y) = (square * 3 / 2, square * 13 / 2);
    let first = out.rasterize(1, 1.).unwrap();
    assert_eq!(first.get_pixel(x, y).0, [255, 0, 0, 255]);
    assert_eq!(first.get_pixel(2, 2).0[3], 0);
    let second = out.rasterize(2, 1.).unwrap();
    assert_eq!(second.get_pixel(x, y).0[3], 0);
    assert!(second.pixels().any(|pixel| pixel.0[3] > 0));
    assert_eq!(layers(0).layers.len(), 3);
}

#[test]
fn a_check_says_which_slide_is_half_empty_and_a_high_arrow_holds_its_words() {
    let row = "[row] {height=70%}\n  [text] {shape=chevron}\n    Arrival and a walk\n  \
               [text] {shape=chevron}\n    Museums\n  [text] {shape=chevron}\n    Shops\n";
    let deck = Deck::parse(&format!(
        "::: slide {{cover}}\n# Trip\n:::\n::: slide\n# Little\nOne line\n:::\n\
         ::: slide\n# Days\n{row}:::\n"
    ));
    assert!(check_slides(&deck, &Nothing).is_empty());
    assert_eq!(bare_slides(&deck, &Nothing), [4]);

    let out = layout_slides(&deck, &Nothing).unwrap();
    let arrow = out.slides[2].things.iter().find(|thing| {
        let slide = deck.slides().nth(2).unwrap();
        let mut all = slide.root.all().into_iter();
        all.any(|own| own.id == thing.id && own.shape().is_some())
    });
    let arrow = arrow.unwrap();
    // The notch and the point have a quarter of it each.
    assert!(arrow.inner.left - arrow.rect.left >= arrow.rect.width / 4.);
}
