//! What a room takes from people who may not do everything, or whose program does nonsense.

use std::collections::BTreeMap;

use folio_package::{Comment, CommentThread, Container, Entries, PartKind};
use folio_room::{
    At, Blob, By, Change, Folio, Place, Refusal, Replica, Role, Room, Submit, TextChange,
};
use serde_json::json;

const TEXT: &str = "The seller délivers.\n";

fn room() -> (Room, String) {
    let mut entries = Entries::new();
    Container::add_document(&mut entries, "Agreement", TEXT.as_bytes()).unwrap();
    let mut room = Room::new(Folio::open(&entries).unwrap(), 0);
    let parts = room.state().parts();
    let document = parts.iter().find(|part| part.kind() == PartKind::Document);
    let id = document.unwrap().id().to_owned();
    room.folio().add_bytes(b"picture".as_slice().into());
    (room, id)
}

fn by(name: &str, role: Role) -> By<'_> {
    By {
        site: 1,
        name,
        role,
        at: "2026-12-25T10:00:00Z",
    }
}

fn say(room: &mut Room, by: &By, base: u64, change: Change) -> Result<(), Refusal> {
    if !room.has_files(&change) {
        return Err(Refusal::Files);
    }
    let submit = Submit {
        number: 1,
        base,
        change,
        place: None,
    };
    let done = room.take(submit, by).map(drop);
    // Whatever was said, the folio can be written and opened.
    let entries = room.folio().entries(true).unwrap();
    let bytes = Container::to_bytes(&entries).unwrap();
    Folio::open(&Container::read(&bytes).unwrap()).unwrap();
    Folio::from_copy(&room.folio().copy().unwrap(), 1).unwrap();
    done
}

fn change(json: serde_json::Value) -> Change {
    serde_json::from_value(json).unwrap()
}

fn thread(id: &str, author: &str, text: &str, created: &str) -> CommentThread {
    CommentThread {
        id: format!("{id:0>32}"),
        anchor: folio_package::CommentAnchor {
            start: 0,
            end: 3,
            quote: "The".into(),
            prefix: String::new(),
            suffix: String::new(),
            replaced: None,
        },
        shared: true,
        resolved: false,
        comments: vec![Comment {
            id: format!("{:0>32}", format!("{id}c")),
            author: author.into(),
            created: created.into(),
            text: text.into(),
        }],
    }
}

fn comment(id: &str, thread: CommentThread) -> Change {
    let new = folio_room::ThreadsChange {
        new: vec![thread],
        ..Default::default()
    };
    Change {
        threads: BTreeMap::from([(id.to_owned(), new)]),
        ..Change::default()
    }
}

#[test]
fn nothing_can_make_a_folio_that_does_not_open() {
    let (mut room, id) = room();
    let picture = json!(Blob::of(b"picture"));
    let mut deep = json!(1);
    for _ in 0..100 {
        deep = json!({ "a": deep });
    }
    let long: Vec<String> = (0..80).map(|_| "a".to_owned()).collect();
    let all = [
        json!({ "jsons": { "settings.json": "gone" } }),
        json!({ "jsons": { "info.json": "gone" } }),
        json!({ "jsons": { "other.json": { "new": {} } } }),
        json!({ "jsons": { "info.json": { "do": [
            { "set": { "at": ["com.synckhub.folio", "version"], "value": 99 } }
        ] } } }),
        json!({ "jsons": { "settings.json": { "do": [{ "set": { "at": long, "value": deep } }] } } }),
        json!({ "blobs": { "info.json": picture } }),
        json!({ "blobs": { "../../x": picture } }),
        json!({ "blobs": { "assets/a.png": picture, "assets/A.png": picture } }),
        json!({ "blobs": { "assets/a.png": { "hash": Blob::of(b"picture").hash, "size": 8 } } }),
        json!({ "texts": { "unknown": { "edit": [[{ "start": 0, "end": 9999 }, "x"]] } } }),
        json!({ "texts": { &id: { "edit": [[{ "start": 12, "end": 13 }, "x"]] } } }),
        json!({}),
    ];
    for one in all {
        let what = one.to_string();
        let said = say(&mut room, &by("Eve", Role::Edit), 0, change(one));
        assert!(said.is_err(), "{what}");
        assert_eq!(room.revision(), 0);
    }
    let one = change(json!({ "blobs": { "assets/a.png": picture } }));
    say(&mut room, &by("Eve", Role::Edit), 0, one).unwrap();
}

#[test]
fn comments_are_of_who_wrote_them() {
    let (mut room, id) = room();
    let time = "2026-12-25T10:00:00Z";
    let bob = by("Bob", Role::Comment);
    let wrong = [
        CommentThread {
            id: "x".into(),
            ..thread("1", "Bob", "Why?", time)
        },
        thread("1", "Bob", "Why?", "now"),
        thread("1", "Ana", "Why?", time),
    ];
    for thread in wrong {
        assert!(say(&mut room, &bob, 0, comment(&id, thread)).is_err());
    }
    let first = comment(&id, thread("1", "Ana", "Why?", time));
    say(&mut room, &by("Ana", Role::Comment), 0, first).unwrap();
    // Bob says that he began before there was a comment of Ana.
    let of = folio_room::ThreadChange {
        id: format!("{:0>32}", 1),
        comments: thread("1", "Bob", "Because.", time).comments,
        ..Default::default()
    };
    for (threads, gone) in [(vec![of], vec![]), (vec![], vec![format!("{:0>32}", 1)])] {
        let one = folio_room::ThreadsChange {
            threads,
            gone,
            ..Default::default()
        };
        let change = Change {
            threads: BTreeMap::from([(id.clone(), one)]),
            ..Change::default()
        };
        assert_eq!(say(&mut room, &bob, 0, change), Err(Refusal::Role));
    }
    assert_eq!(room.state().threads(&id)[0].comments[0].text, "Why?");
}

#[test]
fn a_place_that_cannot_be_is_no_place() {
    let (mut room, id) = room();
    let edit = TextChange::Edit(vec![(0..0, "é".into())]);
    let change = Change {
        texts: BTreeMap::from([(id.clone(), edit)]),
        ..Change::default()
    };
    for (at, is_right) in [(0, true), (1, false), (2, true), (usize::MAX, false)] {
        let place = Place {
            part: id.clone(),
            at: Some(At::Text(vec![(at, at)])),
        };
        let submit = Submit {
            number: 1,
            base: 0,
            change: change.clone(),
            place: Some(place.clone()),
        };
        let mut room = Room::new(
            Folio::open(&room.folio().entries(true).unwrap()).unwrap(),
            0,
        );
        let (_, given) = room.take(submit, &by("Eve", Role::Edit)).unwrap();
        assert_eq!(given.is_some(), is_right, "{at}");
        assert!(
            room.place_now(&place, 0)
                .is_none_or(|place| match place.at {
                    Some(At::Text(all)) => all.len() <= 1,
                    _ => true,
                })
        );
    }
}

/// Two people paste a picture at the same time, and their programs give both the same name.
#[test]
fn two_new_pictures_with_one_name_both_stay() {
    let (mut room, id) = room();
    let copy = room.folio().copy().unwrap();
    let mut people: Vec<Replica> = (1..3)
        .map(|site| Replica::new(&copy, 0, site).unwrap())
        .collect();
    let pictures = [b"red".as_slice(), b"blue".as_slice()];
    let mut submits = Vec::new();
    for (own, picture) in people.iter_mut().zip(pictures) {
        room.folio().add_bytes(picture.into());
        let base = own.state().clone();
        let mut entries = own.folio().entries(false).unwrap();
        Container::insert(&mut entries, "assets/image.png", picture).unwrap();
        let file = base.parts()[0].file().to_owned();
        let text = format!("![One](assets/image.png)\n{TEXT}");
        Container::insert(&mut entries, &file, text.as_bytes()).unwrap();
        own.take_entries(&base, &entries, Role::Edit).unwrap();
        submits.push(own.submit().unwrap());
        // They write on before they hear of each other.
        let more = [(0..0, "![Again](assets/image.png)\n".to_owned())];
        assert!(own.edit_text(&id, &more));
    }
    let names = ["Ana", "Bea"];
    let mut take = |people: &mut [Replica], index: usize, submit: Submit| {
        let by = By {
            site: index as u32 + 1,
            ..by(names[index], Role::Edit)
        };
        let made = room.take(submit, &by).unwrap().0;
        people.iter_mut().for_each(|one| drop(one.made(&made)));
    };
    for (index, submit) in submits.into_iter().enumerate() {
        take(&mut people, index, submit);
    }
    for index in 0..2 {
        let submit = people[index].submit().unwrap();
        take(&mut people, index, submit);
    }
    for folio in [people[0].state(), people[1].state(), room.state()] {
        let text = folio.text(&id).unwrap();
        for picture in pictures {
            let hash = Blob::of(picture).hash;
            let mut blobs = folio.blobs().iter();
            let (name, _) = blobs.find(|(_, blob)| blob.hash == hash).unwrap();
            let count = text.matches(&format!("({name})")).count();
            assert_eq!(count, 2, "{name}\n{text}");
        }
    }
}

/// A package cannot have two names that differ only in capitals.
#[test]
fn pictures_never_have_names_that_differ_only_in_capitals() {
    let blob = |bytes: &[u8]| serde_json::to_value(Blob::of(bytes)).unwrap();
    let [red, blue, green] = [b"red".as_slice(), b"blue", b"green"].map(blob);
    let blobs = |blobs: serde_json::Value| change(json!({ "blobs": blobs }));
    let hash = |blob: &serde_json::Value| blob["hash"].as_str().unwrap()[..8].to_owned();
    let start = || {
        let mut room = room().0;
        for bytes in [b"red".as_slice(), b"blue", b"green"] {
            room.folio().add_bytes(bytes.into());
        }
        let first = blobs(json!({ "assets/image.png": red }));
        say(&mut room, &by("Ana", Role::Edit), 0, first).unwrap();
        room
    };
    let names = |room: &Room| room.state().blobs().keys().cloned().collect::<Vec<_>>();

    // One picture twice, once with the name that the other would get.
    let mut room = start();
    let twice = format!("assets/image-{}.png", hash(&blue));
    let both = blobs(json!({ "assets/Image.png": blue, &twice: blue }));
    say(&mut room, &by("Bea", Role::Edit), 0, both).unwrap();
    assert_eq!(names(&room), [twice, "assets/image.png".into()]);

    // The picture with the old name is gone, and another has nearly that name.
    let mut room = start();
    let other = blobs(json!({ "assets/image.png": null, "assets/Image.png": blue }));
    say(&mut room, &by("Ana", Role::Edit), 1, other).unwrap();
    let new = blobs(json!({ "assets/image.png": green }));
    say(&mut room, &by("Bea", Role::Edit), 1, new).unwrap();
    let new = format!("assets/image-{}.png", hash(&green));
    assert_eq!(names(&room), ["assets/Image.png".into(), new]);
}

/// Two programs write in the package at the same time, and what they add is nearly the same.
#[test]
fn what_two_programs_add_stays_both() {
    let (mut room, id) = room();
    let mut own = Replica::new(&room.folio().copy().unwrap(), 0, 1).unwrap();
    let base = own.state().clone();
    let entries = own.folio().entries(false).unwrap();
    let file = base.parts()[0].file().to_owned();
    for name in ["Ana", "Bea"] {
        let mut entries = entries.clone();
        let text = format!("{TEXT}{name} said 5\n");
        Container::insert(&mut entries, &file, text.as_bytes()).unwrap();
        own.take_entries(&base, &entries, Role::Edit).unwrap();
    }
    let text = own.state().text(&id).unwrap();
    for name in ["Ana", "Bea"] {
        assert_eq!(
            text.matches(&format!("{name} said 5\n")).count(),
            1,
            "{text}"
        );
    }
}

/// The sheets of the room calculate with the fields, whoever changes them.
#[test]
fn a_field_that_a_formula_uses_reaches_the_sheets() {
    let mut entries = Entries::new();
    Container::add_document(&mut entries, "Agreement", TEXT.as_bytes()).unwrap();
    let sheet = "::: grid Offer {rows=2 columns=2}\n| Tax | =price.total*2\n| All | 5\n:::\n";
    let id = "000000000000000000000000000000aa".to_owned();
    let part = folio_package::FolioDocument::part(id, "Offer.fsheet".into()).unwrap();
    Container::put_parts(&mut entries, PartKind::Sheet, &[part]).unwrap();
    Container::insert(&mut entries, "Offer.fsheet", sheet.as_bytes()).unwrap();
    let price = br#"{"total":{"type":"number","value":"10"}}"#;
    entries.insert(
        "fields/price.json".into(),
        folio_package::Entry::File(price.as_slice().into()),
    );
    let mut room = Room::new(Folio::open(&entries).unwrap(), 0);
    let total = |room: &mut Room| {
        let book = room.folio().book();
        let id = book.doc().sections().next().unwrap().id;
        book.shown_text(id, 1, 2)
    };
    assert_eq!(total(&mut room), "20");
    let set = json!({ "set": { "at": ["total", "value"], "value": "30" } });
    let new = change(json!({ "jsons": { "fields/price.json": { "do": [set] } } }));
    say(&mut room, &by("Ana", Role::Edit), 0, new).unwrap();
    assert_eq!(total(&mut room), "60");
}

/// Where every app decides, a picture can come to one later than to another.
#[test]
fn what_a_room_takes_does_not_depend_on_which_files_are_here() {
    let (mut with, id) = room();
    let entries = with.folio().entries(true).unwrap();
    let mut without = Room::new(Folio::open(&entries).unwrap(), 0);
    let picture = Blob::of(b"picture");
    let comments = format!("comments/{id}.json");
    let all = [
        (json!({ "blobs": { "info.json": picture } }), false),
        (json!({ "blobs": { &comments: picture } }), false),
        (
            json!({ "blobs": { "assets/b.png": { "hash": picture.hash, "size": 1_u64 << 40 } } }),
            false,
        ),
        (json!({ "blobs": { "assets/a.png": picture } }), true),
        (
            json!({ "jsons": { "settings.json": { "do": [
            { "set": { "at": ["name"], "value": "Deal" } }
        ] } } }),
            true,
        ),
    ];
    for (one, is_taken) in all {
        let what = one.to_string();
        let take = |room: &mut Room| {
            let base = room.revision();
            let submit = Submit {
                number: 1,
                base,
                change: change(one.clone()),
                place: None,
            };
            room.take(submit, &by("Eve", Role::Edit)).is_ok()
        };
        assert_eq!(take(&mut with), is_taken, "{what}");
        assert_eq!(take(&mut without), is_taken, "{what}");
        assert_eq!(with.folio().checks(), without.folio().checks());
    }
    assert!(!without.folio().missing().is_empty());
}
