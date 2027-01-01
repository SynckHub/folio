//! Several people change one presentation at the same time.

use std::{collections::BTreeSet, fs, path::PathBuf, sync::OnceLock};

use folio_format::settle::{Done, Side as Kept};
use proptest::prelude::*;
use slide_format::{Deck, DeckChange, Dot, End, Id, Kind, Place, Side, Slide, Thing};

/// Real presentations, first those with nothing to correct.
fn decks() -> &'static [String] {
    static DECKS: OnceLock<Vec<String>> = OnceLock::new();
    DECKS.get_or_init(|| {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut paths = vec![root.join("templates/Tour of Folio/slides.fslides")];
        for entry in fs::read_dir(root.join("docs/format/corpus/slides")).unwrap() {
            let path = entry.unwrap().path();
            paths.extend((path.extension() == Some("fslides".as_ref())).then_some(path));
        }
        paths.sort();
        let texts = paths.iter().map(|path| fs::read_to_string(path).unwrap());
        let mut texts: Vec<_> = texts.collect();
        texts.push(SLIDES.into());
        texts.sort_by_key(|text| !Deck::parse(text).check().is_empty());
        texts
    })
}

const SLIDES: &str = "\
::: look {font=Arial}
:::

::: slide
# Project Alder
[text] {name=buyer at=1,2 box=3x1 shape=rounded}
  The buyer
[text] {name=seller at=8,2 box=3x1 group=1}
  The seller
[text] {at=8,5 box=3x1 group=1 fill=red}
  Its bank
[line] {at=buyer.right to=seller.left arrow}
:::

::: slide
# What is left to do
- Sign the letter
- Pay the price
- Celebrate, with everybody
[row]
  First
  [column] {width=30%}
    Second
    [number]
      4.2m
[speaker]
  Slowly
:::

::: slide {section}
# Last
:::
";

/// The program reads the text again after each edit.
fn read(deck: &Deck) -> Deck {
    let mut read = Deck::parse(&deck.text());
    read.keep_ids(deck);
    read
}

/// The numbers that an edit takes its choices from.
type Choice = (u8, u16, u16, u16);

fn pick<T>(from: &[T], choice: u16) -> Option<&T> {
    from.get(usize::from(choice) % from.len().max(1))
}

/// One thing that somebody does, with the functions that the program has for it.
fn edit(was: &Deck, (what, a, b, c): Choice) -> Deck {
    let mut deck = was.clone();
    let count = deck.slides().count();
    let index = usize::from(a) % count.max(1);
    let is_done = match what % 32 {
        0 => count < 12 && deck.duplicate_slide(index),
        1 => deck.remove_slide(index),
        2 | 3 => deck.move_slide(index, usize::from(b) % count.max(1)),
        4 => count < 12 && deck.insert_slides(index, "::: slide\n# New\n:::\n") > 0,
        5 => {
            let names = ["accent", "color"];
            let color = format!("#{:06x}", c);
            deck.set_look(names[usize::from(b) % 2], (c % 5 > 0).then_some(&color));
            true
        }
        6 => {
            // Somebody writes in the text itself.
            let text = deck.text();
            let mut lines: Vec<_> = text.split_inclusive('\n').collect();
            let at = usize::from(b) % (lines.len() + 1);
            let new = [
                "\n",
                "  \n",
                "Written\n",
                "  - More\n",
                "[row]\n",
                ":::\n",
                "::: slide\n",
            ];
            match c % 3 {
                0 if at < lines.len() => {
                    lines.remove(at);
                }
                _ => lines.insert(at, new[usize::from(c / 3) % new.len()]),
            }
            let mut read = Deck::parse(&lines.concat());
            read.keep_ids(&deck);
            return read;
        }
        7 if count > 1 => {
            // A thing goes to another slide, and stays the same one.
            let slide = deck.slide(index).unwrap();
            let ids = things(slide);
            let there = (index + 1 + usize::from(c) % (count - 1)) % count;
            pick(&ids, b).copied().is_some_and(|id| {
                let slide = deck.slide_mut(index).unwrap();
                let thing = slide.thing(id).unwrap().clone();
                slide.remove(id);
                if_loose(slide);
                let there = deck.slide_mut(there).unwrap();
                there.root.things.push(thing);
                if_loose(there);
                true
            })
        }
        _ => deck
            .slide_mut(index)
            .is_some_and(|slide| edit_slide(slide, what % 32, b, c)),
    };
    if !is_done {
        return was.clone();
    }
    // The program has more rules for what goes where than these functions.
    let new = read(&deck);
    match new.check().len() > was.check().len() {
        true => was.clone(),
        false => new,
    }
}

fn things(slide: &Slide) -> Vec<Id> {
    slide
        .root
        .all()
        .iter()
        .skip(1)
        .map(|thing| thing.id)
        .collect()
}

/// Lines let go of what is not there any more, as in the program.
fn if_loose(slide: &mut Slide) {
    for id in slide.loose_ends() {
        let names: BTreeSet<String> = (slide.root.all().iter())
            .filter_map(|thing| thing.name().map(str::to_owned))
            .collect();
        slide.let_go(id, [(1., 1.), (2., 2.)], |name| names.contains(name));
    }
}

fn edit_slide(slide: &mut Slide, what: u8, b: u16, c: u16) -> bool {
    let ids = things(slide);
    let place = Place {
        x: f64::from(c % 60) / 4.,
        y: f64::from(c % 34) / 4.,
        width: 2. + f64::from(c % 7),
        height: 1.,
    };
    if what == 8 {
        slide.add(Thing::with_lines(Kind::Text, &["New text"]));
        return true;
    }
    if what == 9 {
        let id = slide.add(Thing::with_lines(Kind::Text, &["A shape"]));
        slide.set(id, "shape", Some("oval"));
        return slide.place(id, place);
    }
    if what == 10 {
        return slide.write_notes(&format!("{}\nSay {c}", slide.notes()));
    }
    if what == 11 {
        return slide.hide(!slide.is_hidden());
    }
    let (Some(&id), Some(&other)) = (pick(&ids, b), pick(&ids, c)) else {
        return false;
    };
    let kind = slide.thing(id).unwrap().kind.clone();
    let side = [Side::Left, Side::Right, Side::Above, Side::Below][usize::from(c / 7) % 4];
    match what {
        12..=14 if kind != Kind::Speaker => slide.place(id, place),
        15 if kind != Kind::Line && kind != Kind::Speaker => {
            let colors = ["red", "accent-20", "#1f4e79"];
            slide.set(
                id,
                "fill",
                pick(&colors, c / 3)
                    .copied()
                    .filter(|_| !c.is_multiple_of(4)),
            )
        }
        16 if kind != Kind::Speaker => slide.set(id, "enter", Some(&format!("{} fade", c % 4))),
        17..=20 if kind.is_text() => {
            let mut lines = slide.thing(id).unwrap().lines.clone();
            let at = usize::from(c) % (lines.len() + 1);
            match (lines.get_mut(at), c % 5) {
                (Some(_), 0) => {
                    lines.remove(at);
                }
                (Some(line), 1..=3) => {
                    let letters: Vec<_> = line.char_indices().map(|(at, _)| at).collect();
                    let at = pick(&letters, c / 5).copied().unwrap_or(0);
                    let words = ["x", " and more", "é", "**bold**"];
                    line.insert_str(at, words[usize::from(c / 11) % words.len()]);
                }
                _ => lines.insert(at, "- Another".into()),
            }
            slide.write(id, lines)
        }
        21 | 22 => {
            let done = slide.remove(id);
            if_loose(slide);
            done
        }
        23 if kind != Kind::Speaker && slide.thing(other).unwrap().kind != Kind::Speaker => {
            slide.group(&[id, other], true)
        }
        24 if kind != Kind::Speaker && slide.thing(other).unwrap().kind != Kind::Speaker => {
            slide.join(id, other, side)
        }
        25 => {
            let new = Thing::with_lines(Kind::Text, &["Beside it"]);
            slide.insert(new, other, side).is_some()
        }
        26 if !matches!(kind, Kind::Series(_) | Kind::Speaker) => slide.lay(id, other, place),
        27 => slide.back_to_layout(id),
        28 => slide.bring_to_front(id) | slide.send_to_back(other),
        29 | 30 if ![&kind, &slide.thing(other).unwrap().kind].contains(&&Kind::Speaker) => {
            // An arrow from one to the other.
            let (Some(from), Some(to)) = (slide.name(id), slide.name(other)) else {
                return false;
            };
            let mut line = Thing::new(Kind::Line);
            line.attributes.set("at", Some("1,1"));
            line.attributes.set("to", Some("2,2"));
            let line = slide.add(line);
            slide.stretch(
                line,
                [
                    Some(End::On(from, Dot::Right)),
                    Some(End::On(to, Dot::Left)),
                ],
            )
        }
        31 => {
            slide.leave_copy(id) && {
                slide.regroup(&[id]);
                true
            }
        }
        _ => false,
    }
}

fn state(deck: &Deck) -> (String, String) {
    let ids = serde_json::to_string(&deck.identities()).unwrap();
    (deck.text(), ids)
}

/// What somebody else gets.
fn sent(change: &DeckChange) -> DeckChange {
    let text = serde_json::to_string(change).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// The presentation is what its text says, for somebody who joins, and nothing is there twice.
fn check_whole(deck: &Deck, may_have: usize) {
    let text = deck.text();
    let joined = Deck::with_identities(&text, &deck.identities());
    let joined = joined.unwrap_or_else(|| panic!("other identities\n{text}"));
    assert_eq!(state(&joined), state(deck));
    assert!(
        joined.difference(deck).is_empty(),
        "{:?}\n{text}",
        joined.difference(deck)
    );
    let lines = |deck: &Deck| -> Vec<_> {
        deck.slides()
            .flat_map(|slide| slide.root.all())
            .map(Thing::line)
            .collect()
    };
    assert_eq!(lines(&joined), lines(deck), "{text}");
    let problems = deck.check();
    assert!(problems.len() <= may_have, "{problems:?}\n{text}");
}

struct Person {
    /// What the server has, as far as it is known here.
    known: Deck,
    waiting: Vec<DeckChange>,
    shown: Deck,
    /// How many changes of the server are done here, and how many of its own it has.
    seen: usize,
    given: usize,
}

/// A step: who, what comes next, and the choices of an edit.
type Step = (u8, u8, Choice);

fn steps(most: usize) -> impl Strategy<Value = Vec<Step>> {
    prop::collection::vec((any::<u8>(), any::<u8>(), any::<Choice>()), 1..most)
}

fn room(deck: usize, count: usize, steps: &[Step]) {
    let texts = decks();
    let text = &texts[deck % texts.len()];
    let start = Deck::parse(text);
    let is_clean = start.check().is_empty();
    // Whoever writes in the text itself can write something wrong.
    let is_clean = is_clean && !steps.iter().any(|(_, _, (what, ..))| what % 32 == 6);
    let mut server = Deck::with_identities(text, &start.identities()).unwrap();
    let mut log: Vec<(usize, DeckChange)> = Vec::new();
    let mut people: Vec<_> = (0..count)
        .map(|site| {
            let mut known = Deck::with_identities(text, &start.identities()).unwrap();
            known.set_site(site as u32 + 1);
            Person {
                shown: known.clone(),
                known,
                waiting: Vec::new(),
                seen: 0,
                given: 0,
            }
        })
        .collect();
    fn give(
        who: usize,
        person: &mut Person,
        server: &mut Deck,
        log: &mut Vec<(usize, DeckChange)>,
    ) {
        let on_its_way = person.given
            - log[..person.seen]
                .iter()
                .filter(|(of, _)| *of == who)
                .count();
        if let Some(change) = person.waiting.get(on_its_way) {
            let change = sent(change);
            server.apply(&change);
            log.push((who, change));
            person.given += 1;
        }
    }
    fn take(who: usize, person: &mut Person, log: &[(usize, DeckChange)]) {
        if let Some((of, change)) = log.get(person.seen) {
            person.seen += 1;
            person.known.apply(change);
            if *of == who {
                person.waiting.remove(0);
            }
            person.shown = person.known.clone();
            for own in &person.waiting {
                person.shown.apply(own);
            }
        }
    }
    for (who, next, choice) in steps {
        let who = usize::from(*who) % count;
        let person = &mut people[who];
        match next % 4 {
            0 => give(who, person, &mut server, &mut log),
            1 => take(who, person, &log),
            _ => {
                let new = edit(&person.shown, *choice);
                let change = person.shown.difference(&new);
                let mut done = person.shown.clone();
                done.apply(&change);
                assert_eq!(
                    state(&done),
                    state(&new),
                    "{change:#?}\n{}",
                    person.shown.text()
                );
                check_whole(&new, if is_clean { 0 } else { usize::MAX });
                person.shown = done;
                if !change.is_empty() {
                    person.waiting.push(change);
                }
            }
        }
    }
    for who in 0..count {
        while people[who].given < log.iter().filter(|(of, _)| *of == who).count() + 1 {
            let before = people[who].given;
            give(who, &mut people[who], &mut server, &mut log);
            if people[who].given == before {
                break;
            }
        }
    }
    for (who, person) in people.iter_mut().enumerate() {
        while person.seen < log.len() {
            take(who, person, &log);
        }
        assert!(person.waiting.is_empty());
        assert_eq!(state(&person.known), state(&server));
        assert_eq!(state(&person.shown), state(&server));
    }
    check_whole(&server, if is_clean { 0 } else { usize::MAX });
}

/// `FOLIO_CASES=20000` tries more of them.
fn cases(usual: u32) -> u32 {
    let more = std::env::var("FOLIO_CASES").ok();
    more.and_then(|more| more.parse().ok()).unwrap_or(usual)
}

proptest! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::with_cases(cases(300)) })]

    #[test]
    fn everybody_ends_with_the_same(deck in 0..64usize, count in 2..5usize, steps in steps(40)) {
        room(deck, count, &steps);
    }

    /// The state before comes back, with what others did meanwhile.
    #[test]
    fn undo_takes_back_only_what_one_did_oneself(
        deck in 0..64usize,
        own in any::<Choice>(),
        others in prop::collection::vec(any::<Choice>(), 0..4),
    ) {
        let texts = decks();
        let mut before = Deck::parse(&texts[deck % texts.len()]);
        before.set_site(1);
        let after = edit(&before, own);
        let mut back = after.clone();
        back.apply(&sent(&after.undo(&before, &after)));
        prop_assert_eq!(state(&back), state(&before));
        let mut now = after.clone();
        now.set_site(2);
        // Whoever writes in the text itself can take away the name that something of mine needs.
        for choice in others.into_iter().filter(|(what, ..)| what % 32 != 6) {
            now = edit(&now, choice);
        }
        let mut theirs = after.difference(&now);
        // A row or a column goes away with the last thing that it holds.
        let only_mine = now.slides().flat_map(|slide| slide.root.all()).any(|thing| {
            let is_mine = |thing: &&Thing| thing.kind.is_group() || thing.id >> 32 == 1;
            thing.kind.is_group() && thing.kind != Kind::Slide && thing.all().iter().all(is_mine)
        });
        let undone = now.undo(&before, &after);
        now.apply(&undone);
        check_whole(&now, usize::MAX);
        let json = |change: &DeckChange| serde_json::to_value(change).unwrap();
        if json(&undone).get("put").or(json(&undone).get("gone")).is_some() {
            // A width says nothing outside of a row, and so on.
            let mut rest = json(&theirs);
            rest.as_object_mut().unwrap().remove("set");
            theirs = serde_json::from_value(rest).unwrap();
        }
        // Where the text has mistakes, what belongs together is not known.
        let is_clean = before.check().is_empty();
        prop_assert!(!is_clean || only_mine || !now.lacks(&theirs), "{:#?}\n{:#?}\n{}", theirs, undone, now.text());
    }

    /// A server does whatever it gets.
    #[test]
    fn no_change_breaks_a_presentation(
        (from, to) in (0..64usize, 0..64usize),
        choices in prop::collection::vec(any::<Choice>(), 1..4),
        wrong in prop::collection::vec((any::<u16>(), any::<u8>()), 0..6),
    ) {
        let texts = decks();
        let mut deck = Deck::parse(&texts[from % texts.len()]);
        let mut new = deck.clone();
        for choice in choices {
            new = edit(&new, choice);
        }
        let mut json = serde_json::to_value(deck.difference(&new)).unwrap();
        for (at, what) in wrong {
            let mut left = usize::from(at) % 97;
            spoil(&mut json, &mut left, what);
        }
        let Ok(change) = serde_json::from_value::<DeckChange>(json) else {
            return Ok(());
        };
        deck.apply(&change);
        check_whole(&deck, usize::MAX);
        let mut other = Deck::parse(&texts[to % texts.len()]);
        other.apply(&change);
        check_whole(&other, usize::MAX);
    }
}

/// Changes one value somewhere in it.
fn spoil(json: &mut serde_json::Value, left: &mut usize, what: u8) {
    use serde_json::Value;
    match json {
        Value::Array(all) => {
            if *left == 0 && !all.is_empty() {
                let at = usize::from(what) % all.len();
                match what % 3 {
                    0 => drop(all.remove(at)),
                    1 => all.push(all[at].clone()),
                    _ => all.reverse(),
                }
            }
            *left = left.wrapping_sub(1);
            all.iter_mut().for_each(|value| spoil(value, left, what));
        }
        Value::Object(all) => all.values_mut().for_each(|value| spoil(value, left, what)),
        value => {
            if *left == 0 {
                let texts = [
                    "\n:::\n::: slide\nX\n:::\n",
                    "::: slide",
                    "fill=red",
                    "[row]",
                    "a=\"\n:::\"",
                    "}",
                    "",
                    "![x](y)",
                    "name=1 at=1.left to=1.right",
                    "[text]\n  x\n[text]\n  y",
                ];
                *value = match &*value {
                    Value::Number(number) => {
                        let number = number.as_u64().unwrap_or(0);
                        let numbers =
                            [0, 1, 2, 3, number + 1, number / 2, u32::MAX.into(), 1 << 63];
                        numbers[usize::from(what) % numbers.len()].into()
                    }
                    Value::String(_) => texts[usize::from(what) % texts.len()].into(),
                    other => other.clone(),
                };
            }
            *left = left.wrapping_sub(1);
        }
    }
}

/// Two people do one thing each before they see the other, and the server takes both in this
/// order.
/// The words that an assistant and a person both changed are as the person wrote them.
#[test]
fn an_assistant_gives_way() {
    let was = Deck::parse("::: slide\n# Price\nThe price is open and fair.\n:::\n");
    let read = |line: &str| {
        let mut deck = Deck::parse(&format!("::: slide\n# Price\n{line}\n:::\n"));
        deck.keep_ids(&was);
        was.difference(&deck)
    };
    for (own, person, both, gives_way) in [
        (
            "The price is agreed and fair.",
            "The price is low and fair.",
            "The price is low and fair.",
            true,
        ),
        (
            "Our price is agreed and right.",
            "The price is low and fair.",
            "Our price is low and right.",
            true,
        ),
        (
            "The price is open and right.",
            "The price is low and fair.",
            "The price is low and right.",
            false,
        ),
        (
            "The price is open and fair.",
            "The price is low and fair.",
            "The price is low and fair.",
            false,
        ),
    ] {
        let (mut own, person) = (read(own), read(person));
        assert_eq!(own.give_way(&person), gives_way, "{both}");
        let mut deck = was.clone();
        deck.apply(&own);
        deck.apply(&person);
        assert_eq!(deck.text(), format!("::: slide\n# Price\n{both}\n:::\n"));
    }
}

#[test]
fn two_people_at_once() {
    fn id(slide: &Slide, text: &str) -> Id {
        let all = slide.root.all().into_iter().skip(1);
        let mut found = all.filter(|thing| thing.lines.iter().any(|line| line.contains(text)));
        found.next().expect(text).id
    }
    fn drag(deck: &mut Deck, slide: usize, text: &str, x: f64) {
        let slide = deck.slide_mut(slide).unwrap();
        let place = Place {
            x,
            y: 6.,
            width: 3.,
            height: 1.,
        };
        assert!(slide.place(id(slide, text), place));
    }
    fn write(deck: &mut Deck, text: &str, new: &str) {
        let slide = deck.slide_mut(1).unwrap();
        let id = id(slide, text);
        let lines = slide.thing(id).unwrap().lines.join("\n").replace(text, new);
        assert!(slide.write(id, lines.split('\n').map(str::to_owned).collect()));
    }
    type Edit = fn(&mut Deck);
    fn arrow(deck: &mut Deck, text: &str) {
        let slide = deck.slide_mut(0).unwrap();
        let bank = slide.name(id(slide, "bank")).unwrap();
        let new = slide.add(Thing::with_lines(Kind::Text, &[text]));
        slide.place(
            new,
            Place {
                x: 1.,
                y: 7.,
                width: 1.,
                height: 1.,
            },
        );
        let name = slide.name(new).unwrap();
        let mut line = Thing::new(Kind::Line);
        line.attributes.set("at", Some(&format!("{name}.right")));
        line.attributes.set("to", Some(&format!("{bank}.left")));
        slide.add(line);
    }
    fn exchange_names(deck: &mut Deck) {
        let slide = deck.slide_mut(0).unwrap();
        let ids = ["buyer", "seller"].map(|text| id(slide, text));
        slide.set(ids[0], "name", Some("seller"));
        slide.set(ids[1], "name", Some("buyer"));
    }
    fn names_exchanged(text: &str) -> String {
        text.replace("name=buyer", "name=other")
            .replace("name=seller", "name=buyer")
            .replace("name=other", "name=seller")
    }
    let cases: [(&str, Edit, Edit, &dyn Fn(&str) -> String); 13] = [
        (
            "both drag it",
            |deck| drag(deck, 0, "buyer", 7.25),
            |deck| drag(deck, 0, "buyer", 2.75),
            &|text| text.replace("at=1,2 box", "at=2.75,6 box"),
        ),
        (
            "one drags it, and the other gives it a colour",
            |deck| drag(deck, 0, "buyer", 7.25),
            |deck| {
                let slide = deck.slide_mut(0).unwrap();
                slide.set(id(slide, "buyer"), "fill", Some("red"));
            },
            &|text| {
                text.replace(
                    "at=1,2 box=3x1 shape=rounded",
                    "at=7.25,6 box=3x1 shape=rounded fill=red",
                )
            },
        ),
        (
            "one drags something, and the other gives two things the name of each other",
            |deck| drag(deck, 0, "bank", 7.25),
            exchange_names,
            &|text| names_exchanged(&text.replace("at=8,5", "at=7.25,6")),
        ),
        (
            "one has the arrow go somewhere else, and the other gives the things other names",
            |deck| {
                let slide = deck.slide_mut(0).unwrap();
                let all = slide.root.all().into_iter();
                let mut lines = all.filter(|thing| thing.kind == Kind::Line);
                let line = lines.next().unwrap().id;
                assert!(slide.stretch(line, [None, Some(End::At(9., 7.))]));
            },
            exchange_names,
            &|text| names_exchanged(text).replace("to=seller.left", "to=9,7"),
        ),
        (
            "one drags it, and the other deletes it",
            |deck| drag(deck, 0, "bank", 7.25),
            |deck| {
                let slide = deck.slide_mut(0).unwrap();
                slide.remove(id(slide, "bank"));
            },
            &|text| text.replace("[text] {at=8,5 box=3x1 group=1 fill=red}\n  Its bank\n", ""),
        ),
        (
            "one moves the slide, and the other drags something on it",
            |deck| assert!(deck.move_slide(0, 2)),
            |deck| drag(deck, 0, "bank", 7.25),
            &|text| {
                let parts: Vec<_> = text.split("\n\n").collect();
                let [look, one, two, three] = parts[..] else {
                    panic!()
                };
                let one = one.replace("at=8,5", "at=7.25,6");
                format!("{look}\n\n{two}\n\n{three}\n{one}\n")
            },
        ),
        (
            "one moves the slide to the end, and the other to the start",
            |deck| assert!(deck.move_slide(1, 2)),
            |deck| assert!(deck.move_slide(1, 0)),
            &|text| {
                let parts: Vec<_> = text.split("\n\n").collect();
                let [look, one, two, three] = parts[..] else {
                    panic!()
                };
                format!("{look}\n\n{two}\n\n{one}\n\n{three}")
            },
        ),
        (
            "both type in one text",
            |deck| write(deck, "Sign the letter", "Sign the long letter"),
            |deck| write(deck, "Celebrate, with", "Celebrate, together with"),
            &|text| {
                text.replace("the letter", "the long letter")
                    .replace(", with", ", together with")
            },
        ),
        (
            "both type in one line",
            |deck| write(deck, "Celebrate", "Then celebrate"),
            |deck| write(deck, "everybody", "everybody there"),
            &|text| {
                text.replace(
                    "Celebrate, with everybody",
                    "Then celebrate, with everybody there",
                )
            },
        ),
        (
            "both add a line in one place",
            |deck| write(deck, "Pay", "One\n- Pay"),
            |deck| write(deck, "Pay", "Two\n- Pay"),
            &|text| text.replace("- Pay", "- One\n- Two\n- Pay"),
        ),
        (
            "both add a slide at the end",
            |deck| assert!(deck.insert_slides(9, "::: slide\nOne\n:::\n") > 0),
            |deck| assert!(deck.insert_slides(9, "::: slide\nTwo\n:::\n") > 0),
            &|text| format!("{text}\n::: slide\nOne\n:::\n\n::: slide\nTwo\n:::\n"),
        ),
        (
            "both add something with an arrow, and both give it the name that is free",
            |deck| arrow(deck, "One"),
            |deck| arrow(deck, "Two"),
            &|text| {
                let of = |text: &str, name: u8| {
                    format!(
                        "[text] {{at=1,7 box=1x1 name={name}}}\n  {text}\n[line] {{at={name}.right to=1.left}}\n"
                    )
                };
                let arrow = "[line] {at=buyer.right to=seller.left arrow}\n";
                text.replace("group=1 fill=red", "group=1 fill=red name=1")
                    .replace(arrow, &format!("{arrow}{}{}", of("One", 2), of("Two", 3)))
            },
        ),
        (
            "both make a group, and each has its own",
            |deck| {
                let slide = deck.slide_mut(0).unwrap();
                let ids = ["buyer", "bank"].map(|text| id(slide, text));
                assert!(slide.group(&ids, true));
            },
            |deck| {
                let slide = deck.slide_mut(0).unwrap();
                let new = ["One", "Two"].map(|text| {
                    let id = slide.add(Thing::with_lines(Kind::Text, &[text]));
                    slide.place(
                        id,
                        Place {
                            x: 1.,
                            y: 1.,
                            width: 1.,
                            height: 1.,
                        },
                    );
                    id
                });
                assert!(slide.group(&new, true));
            },
            &|text| {
                let arrow = "[line] {at=buyer.right to=seller.left arrow}\n";
                let new = "[text] {at=1,1 box=1x1 group=3}\n  One\n[text] {at=1,1 box=1x1 group=3}\n  Two\n";
                text.replace("shape=rounded", "shape=rounded group=2")
                    .replace("group=1 fill=red", "group=2 fill=red")
                    .replace(arrow, &format!("{arrow}{new}"))
            },
        ),
    ];
    let start = Deck::parse(SLIDES);
    for (name, first, second, expected) in cases {
        let change = |site: u32, edit: Edit| {
            let mut deck = start.clone();
            deck.set_site(site);
            edit(&mut deck);
            start.difference(&deck)
        };
        let mut deck = start.clone();
        deck.apply(&change(1, first));
        deck.apply(&change(2, second));
        assert_eq!(deck.text(), expected(SLIDES), "{name}");
        check_whole(&deck, 0);
    }
}

/// `cargo test -p slide-format --release --test changes -- --ignored --nocapture`
#[test]
#[ignore = "it measures"]
fn how_long_it_takes() {
    let mut text = String::from("::: look {font=Arial}\n:::\n");
    for slide in 0..200 {
        text += &format!("\n::: slide\n# Slide number {slide}\n");
        for thing in 0..19 {
            text += &format!(
                "[text] {{at={thing},3 box=3x1 fill=red}}\n  The words of {thing}\n  And more\n"
            );
        }
        text += ":::\n";
    }
    let deck = Deck::parse(&text);
    let edits: [(&str, fn(&mut Deck)); 4] = [
        ("drag", |deck| {
            let slide = deck.slide_mut(100).unwrap();
            let id = slide.root.things[7].id;
            slide.place(
                id,
                Place {
                    x: 7.25,
                    y: 4.5,
                    width: 3.,
                    height: 1.,
                },
            );
        }),
        ("type", |deck| {
            let slide = deck.slide_mut(3).unwrap();
            let id = slide.root.things[7].id;
            slide.write(id, vec!["The words of 6!".into(), "And more".into()]);
        }),
        ("add", |deck| {
            deck.slide_mut(3)
                .unwrap()
                .add(Thing::with_lines(Kind::Text, &["New"]));
        }),
        ("move a slide", |deck| {
            deck.move_slide(150, 10);
        }),
    ];
    for (name, edit) in edits {
        let mut edited = deck.clone();
        edit(&mut edited);
        let new = read(&edited);
        let change = deck.difference(&new);
        let size = serde_json::to_string(&change).unwrap();
        let time = |what: &mut dyn FnMut()| {
            let mut times: Vec<_> = (0..200)
                .map(|_| {
                    let start = std::time::Instant::now();
                    what();
                    start.elapsed()
                })
                .collect();
            times.sort();
            (times[100], times[198])
        };
        println!("{name}: {} bytes {size}", size.len());
        println!(
            "  difference {:?}",
            time(&mut || drop(deck.difference(&new)))
        );
        println!("  apply {:?}", time(&mut || deck.clone().apply(&change)));
        println!(
            "  parse and keep_ids {:?}",
            time(&mut || drop(read(&edited)))
        );
    }
}

/// The text of two versions brought together, and what was asked.
fn reviewed(
    base: &Deck,
    mine: &Deck,
    theirs: &Deck,
    is_review: bool,
    side: Kept,
) -> (Deck, Vec<String>) {
    let mut asked = Vec::new();
    let [own, other] = base.settle(mine, theirs, is_review, &mut |clash| {
        asked.push(format!("{clash:?}"));
        side
    });
    let mut now = base.clone();
    now.apply(&other);
    now.apply(&own);
    (read(&now), asked)
}

/// To keep all that they did is as if nobody was asked, and to refuse all of it is as if they did
/// nothing.
fn check_review(mine: &[Choice], theirs: &[Choice]) {
    let base = Deck::parse(SLIDES);
    let after = |edits: &[Choice]| {
        let edits = edits.iter();
        let deck = edits.fold(base.clone(), |deck, choice| edit(&deck, *choice));
        let mut deck = Deck::parse(&deck.text());
        deck.keep_ids(&base);
        deck
    };
    let (mine, theirs) = (after(mine), after(theirs));
    let (files, _) = reviewed(&base, &mine, &theirs, false, Kept::Theirs);
    let (all, _) = reviewed(&base, &mine, &theirs, true, Kept::Theirs);
    assert_eq!(all.text(), files.text());
    let (none, asked) = reviewed(&base, &mine, &theirs, true, Kept::Mine);
    // Empty lines are not asked about, nor lines in a look, which say nothing.
    let lines = |deck: &Deck| -> Vec<String> {
        let text = deck.text();
        let mut is_look = false;
        let lines = text.lines().filter(|line| {
            let is_said = !is_look && !line.trim().is_empty();
            is_look = line.starts_with("::: look") || is_look && *line != ":::";
            is_said
        });
        // A title and a text can be written in two ways.
        let lines = lines.map(|line| line.trim_start().trim_start_matches("# "));
        let lines = lines.filter(|line| !["[title]", "[text]"].contains(line));
        lines.map(str::to_owned).collect()
    };
    assert!(
        lines(&none) == lines(&mine),
        "{}\n{}\n{}\n{}",
        mine.text(),
        theirs.text(),
        none.text(),
        asked.join("\n")
    );
}

#[test]
fn a_review_of_what_stands_after_the_last_slide() {
    // They wrote a line there, and I deleted the slide.
    check_review(&[(161, 16520, 0, 0)], &[(38, 0, 14156, 1959)]);
    // They put an empty line there, and I another slide.
    check_review(&[(32, 33500, 0, 0)], &[(70, 0, 42998, 8589)]);
}

/// They put an empty line in the slide where I joined two things, which are each other since then.
#[test]
fn a_review_leaves_an_arrow_where_it_goes() {
    check_review(&[(216, 22473, 39217, 9704)], &[(6, 0, 31783, 2983)]);
}

proptest! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::with_cases(cases(300)) })]

    #[test]
    fn a_review_asks_about_all_that_they_did(
        mine in prop::collection::vec(any::<Choice>(), 0..3),
        theirs in prop::collection::vec(any::<Choice>(), 1..3),
    ) {
        check_review(&mine, &theirs);
    }
}

/// Two versions of the slides that come together: what comes out, and what had to be chosen, with
/// the earlier value, mine and theirs.
fn settled(
    mine: &[(&str, &str)],
    theirs: &[(&str, &str)],
    side: Option<Kept>,
) -> (String, Vec<String>) {
    let base = Deck::parse(SLIDES);
    let [mine, theirs] = [mine, theirs].map(|edits| {
        let mut text = SLIDES.to_owned();
        for (old, new) in edits {
            assert!(text.contains(old), "{old}");
            text = text.replacen(old, new, 1);
        }
        let mut deck = Deck::parse(&text);
        deck.keep_ids(&base);
        deck
    });
    let mut asked = Vec::new();
    let [own, other] = base.settle(&mine, &theirs, false, &mut |clash| {
        let text = |text: &Option<String>| text.clone().unwrap_or_else(|| "-".into());
        let (base, mine, theirs) = (text(&clash.base), text(&clash.mine), text(&clash.theirs));
        asked.push(format!(
            "{} in {}: {base} | {mine} | {theirs}",
            clash.what, clash.place
        ));
        side.unwrap_or_else(|| clash.usual())
    });
    let mut now = base;
    now.apply(&other);
    now.apply(&own);
    (now.text(), asked)
}

#[test]
fn two_versions_come_together_and_nothing_goes_without_a_word() {
    let of = |edits: &[(&str, &str)]| {
        edits.iter().fold(SLIDES.to_owned(), |text, (old, new)| {
            text.replacen(old, new, 1)
        })
    };
    // Both moved the same thing, and one colored it too.
    let mine = [("at=1,2 box=3x1", "at=2,2 box=3x1")];
    let theirs = [(
        "at=1,2 box=3x1 shape=rounded",
        "at=1,4 box=3x1 shape=rounded fill=red",
    )];
    let asked = vec!["position in Slide 1, buyer: at=1,2 | at=2,2 | at=1,4".to_owned()];
    let both = of(&[(
        "at=1,2 box=3x1 shape=rounded",
        "at=2,2 box=3x1 shape=rounded fill=red",
    )]);
    assert_eq!(settled(&mine, &theirs, None), (both, asked.clone()));
    assert_eq!(
        settled(&mine, &theirs, Some(Kept::Theirs)),
        (of(&theirs), asked)
    );

    // A slide goes that somebody changed.
    let slide = &SLIDES
        [SLIDES.find("::: slide\n# What").unwrap()..SLIDES.find("::: slide {section}").unwrap()];
    let gone = [(slide, "")];
    let changed = [("Pay the price", "Pay half of the price")];
    let (text, asked) = settled(&gone, &changed, None);
    assert_eq!((text, asked.len()), (of(&changed), 1));
    assert!(
        asked[0].starts_with("slide in Slide 2: What is left to do | - | "),
        "{asked:?}"
    );
    assert_eq!(settled(&gone, &changed, Some(Kept::Mine)).0, of(&gone));
    assert_eq!(settled(&changed, &gone, None).0, of(&changed));
    assert_eq!(settled(&changed, &gone, Some(Kept::Theirs)).0, of(&gone));

    // The same words, and other ones.
    let mine = [("Pay the price", "Pay the price today")];
    let theirs = [("Pay the price", "Pay the fee")];
    let (text, asked) = settled(&mine, &theirs, None);
    assert_eq!(
        (text, asked.len()),
        (of(&[("Pay the price", "Pay the fee today")]), 0)
    );
    let theirs = [("the price", "nothing"), ("Celebrate", "Dance")];
    let mine = [("the price", "the bill"), ("Sign", "Read")];
    let (text, asked) = settled(&mine, &theirs, Some(Kept::Theirs));
    let both = of(&[
        ("the price", "nothing"),
        ("Celebrate", "Dance"),
        ("Sign", "Read"),
    ]);
    assert_eq!((text, asked.len()), (both, 1), "{asked:?}");

    // One leaves a text empty that the other one changed.
    let (changed, empty) = ([("Alder", "Birch")], [("# Project Alder", "[title]")]);
    let (text, asked) = settled(&changed, &empty, None);
    assert_eq!((text, asked.len()), (of(&changed), 1));

    // What differs, in words.
    let old = Deck::parse(SLIDES);
    let mut new = Deck::parse(&of(&[("at=1,2", "at=2,2"), (slide, "")]));
    new.keep_ids(&old);
    let said: Vec<_> = old
        .differences(&new)
        .into_iter()
        .map(|one| (one.what, one.place, one.done))
        .collect();
    assert_eq!(
        said,
        [
            ("position", "Slide 1, buyer".to_owned(), Done::Changed),
            ("slide", "Slide 2".to_owned(), Done::Deleted),
        ]
    );
}
