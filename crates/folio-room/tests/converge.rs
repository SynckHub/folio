//! Several people work on one folio, over connections that are slow in their own ways and break.
//! When all is quiet everybody has the same, and it is a folio that can be opened.

use std::collections::{BTreeMap, VecDeque};

use folio_format::commands::Edit;
use folio_package::{
    Comment, CommentAnchor, CommentThread, Container, Entries, Entry, FolioDocument, PartKind,
};
use folio_room::{
    Beside, By, Change, Checkpoint, Folio, Made, Ordered, Replica, Role, Room, Seq, State, Submit,
    TextChange, digest_of,
};
use proptest::prelude::*;
use serde::Serialize;
use sheet_core::{About, Book};
use sheet_format::{Cells, Input, Package, TabFile};
use slide_format::{Deck, Kind, Place, Thing};

/// Random enough, and the same for the same seed.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((mixed ^ (mixed >> 31)) % sides.max(1) as u64) as usize
    }

    fn pick<'a, T>(&mut self, from: &'a [T]) -> &'a T {
        &from[self.roll(from.len())]
    }
}

const DOCUMENT: &str = "\
# Agreement

The **Buyer** pays the price on *completion*.
The Seller keeps {{seller.name}} informed.

- first point
- second point

| Party | Share |
|---|---|
| Ana | 10 |
| Bea | 20 |
";

const SHEETS: &str = "\
::: table Sales
Client
Amount {number}
Twice = Amount*2

| Ana | 100
| Bea | 250
| Cedar | 9
:::

Some words.

::: grid Notes {rows=3 columns=2}
| Total | =SUM(Sales[Amount])
| Twice | =B1*2
| x | 3
:::
";

const SLIDES: &str = "\
::: slide
# Hello
:::

::: slide
# Two
[text] {at=1,1 box=4x2}
  Two **words**
  - point
[row]
  [column] {width=40%}
    - One
    - Two
  [table] {title=\"Buyers\"}
    |= Buyer |= Offer |
    | Alder | £4.6m |
[speaker]
  Say it slowly.
:::
";

fn start() -> Entries {
    let mut entries = Entries::new();
    Container::add_document(&mut entries, "Agreement", DOCUMENT.as_bytes()).unwrap();
    Container::add_document(&mut entries, "Annex", b"Second document\n").unwrap();
    Container::add_slides(&mut entries, "Deck", SLIDES.as_bytes()).unwrap();
    Container::insert(
        &mut entries,
        "settings.json",
        b"{\n  \"seller.name\": \"Ana\",\n  \"title\": \"Deal\"\n}\n",
    )
    .unwrap();
    let first = Container::parts(&entries).unwrap()[0].file().to_owned();
    let earlier = entries["info.json"].clone();
    entries.insert("tracked/info.json".into(), earlier);
    Container::insert(
        &mut entries,
        &format!("tracked/{first}"),
        b"An earlier version\n",
    )
    .unwrap();
    Container::insert(&mut entries, "assets/logo.png", b"not a picture").unwrap();
    let tab = TabFile {
        file: "Model.fsheet".into(),
        name: "Model".into(),
        text: SHEETS.into(),
        ..TabFile::default()
    };
    let mut package = Package::beside(&entries, vec![tab]);
    Book::open(&package.tabs).put_in(&mut package).unwrap();
    package.entries().unwrap()
}

fn begin() -> Room {
    let mut room = Room::new(Folio::open(&start()).unwrap(), 0);
    for number in 0..PICTURES {
        room.folio().add_bytes(picture(number).into());
    }
    room
}

const PICTURES: usize = 4;

fn picture(number: usize) -> Vec<u8> {
    format!("picture {number}").into_bytes()
}

fn edge(text: &str, dice: &mut Dice) -> usize {
    let mut at = dice.roll(text.len() + 1);
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn edit(text: &str, dice: &mut Dice) -> Vec<Edit> {
    let words = [
        "x",
        "é",
        " word",
        "\n",
        "**",
        "\n- new\n",
        "| a | b |\n",
        "`",
        "Buyer",
        "",
    ];
    let mut ends = vec![edge(text, dice), edge(text, dice)];
    if dice.roll(3) > 0 {
        ends[1] = ends[0];
    } else if ends[1].abs_diff(ends[0]) > 12 {
        let line = text[..ends[0]].rfind('\n').map_or(0, |at| at + 1);
        let end = text[line..]
            .find('\n')
            .map_or(text.len(), |at| line + at + 1);
        ends = vec![line, end];
    }
    ends.sort_unstable();
    vec![(ends[0]..ends[1], (*dice.pick(&words)).to_owned())]
}

struct App {
    replica: Replica,
    /// What is on its way, in both directions.
    up: VecDeque<Submit>,
    down: VecDeque<Down>,
    /// The documents as an editor beside the replica shows them.
    views: Vec<(String, String)>,
    /// The package as it was written for programs, some time ago.
    file: Option<(State, Entries)>,
    /// The workbook of a window beside it.
    book: Book,
    beside: Beside,
}

#[derive(Clone)]
enum Down {
    Made(Made),
    Taken(u64, u64, String),
}

impl App {
    fn new(room: &mut Room, site: u32) -> Self {
        let copy = room.folio().copy().unwrap();
        let mut replica = Replica::new(&copy, room.revision(), site).unwrap();
        let book = book_of(&mut replica);
        let mut app = Self {
            replica,
            beside: Beside::new(&book),
            book,
            up: VecDeque::new(),
            down: VecDeque::new(),
            views: Vec::new(),
            file: None,
        };
        app.look();
        app
    }

    fn look(&mut self) {
        let state = self.replica.state();
        let parts = state.parts();
        let views = parts
            .iter()
            .filter_map(|part| Some((part.id().to_owned(), state.text(part.id())?)));
        self.views = views.collect();
    }

    /// The views get only what differs.
    fn show(&mut self, change: &Change) {
        let was = self.book.now();
        assert!(self.beside.hear(&mut self.book, change));
        self.same("heard", &was, change);
        for (id, text) in &mut self.views {
            if let Some(TextChange::Edit(edits)) = change.texts.get(id) {
                *text = folio_format::edits::apply(text, edits);
            }
        }
        let state = self.replica.state();
        for (id, text) in &self.views {
            if let Some(shown) = state.text(id) {
                assert_eq!(*text, shown, "a view differs from the folio");
            }
        }
        self.look();
    }

    fn work(&mut self, dice: &mut Dice) {
        let state = self.replica.state();
        let parts = state.parts();
        let texts: Vec<_> = parts
            .iter()
            .filter(|part| part.kind() == PartKind::Document)
            .cloned()
            .collect();
        match dice.roll(19) {
            12..15 => self.work_on_slides(dice),
            0..3 => self.work_on_sheets(dice),
            3..7 if !texts.is_empty() => {
                let part = dice.pick(&texts);
                let text = state.text(part.id()).unwrap();
                let edits = edit(&text, dice);
                assert!(self.replica.edit_text(part.id(), &edits));
            }
            // What other parts of a program do goes through the package.
            what => {
                let now = |app: &mut Self| {
                    let entries = app.replica.folio().entries(false).unwrap();
                    (app.replica.state().clone(), entries)
                };
                let (base, mut entries) = match self.file.clone() {
                    Some(file) if dice.roll(2) == 0 => file,
                    _ => now(self),
                };
                self.file = Some((base.clone(), entries.clone()));
                let parts = base.parts();
                let of_text = |part: &&FolioDocument| part.kind() == PartKind::Document;
                let texts: Vec<_> = parts.iter().filter(of_text).cloned().collect();
                match what {
                    7 => {
                        let name = ["Notes", "Schedule"][dice.roll(2)];
                        Container::add_document(&mut entries, name, b"New\n").unwrap();
                    }
                    8 if !texts.is_empty() && parts.len() > 1 => {
                        let mut left = texts.clone();
                        let gone = left.remove(dice.roll(left.len()));
                        if left.is_empty() {
                            return;
                        }
                        Container::put_parts(&mut entries, PartKind::Document, &left).unwrap();
                        entries.remove(gone.file());
                        entries.remove(&format!("comments/{}.json", gone.id()));
                    }
                    9 if !texts.is_empty() => {
                        let mut list = texts.clone();
                        let (a, b) = (dice.roll(list.len()), dice.roll(list.len()));
                        list.swap(a, b);
                        list[a]
                            .rename(["One", "Two", "Three"][dice.roll(3)])
                            .unwrap();
                        Container::put_parts(&mut entries, PartKind::Document, &list).unwrap();
                    }
                    10 => {
                        let name = ["seller.name", "title", "price", "date"][dice.roll(4)];
                        let Entry::File(bytes) = &entries["settings.json"] else {
                            unreachable!()
                        };
                        let mut fields = folio_format::Fields::from_json(bytes).unwrap();
                        if dice.roll(4) == 0 {
                            fields.remove(name);
                        } else {
                            fields
                                .set(name, &format!("value {}", dice.roll(9)))
                                .unwrap();
                        }
                        let bytes = fields.entries().next().unwrap().1.into_owned();
                        Container::insert(&mut entries, "settings.json", &bytes).unwrap();
                    }
                    // Several people paste a picture, and each has the same name for it.
                    18 if !texts.is_empty() => {
                        let picture = picture(dice.roll(PICTURES));
                        let name = ["assets/image.png", "assets/Image.png", "assets/image"];
                        let name = name[dice.roll(3)];
                        let key = name.to_lowercase();
                        if entries.keys().any(|other| other.to_lowercase() == key) {
                            return;
                        }
                        Container::insert(&mut entries, name, &picture).unwrap();
                        let part = dice.pick(&texts);
                        let text = state_text(&entries, part.file());
                        let text = format!("![Image]({name})\n{text}");
                        Container::insert(&mut entries, part.file(), text.as_bytes()).unwrap();
                    }
                    _ if !texts.is_empty() => {
                        let part = dice.pick(&texts);
                        let text = state_text(&entries, part.file());
                        let mut threads = Container::comments(&entries, part).unwrap();
                        if threads.len() > 1 && dice.roll(3) == 0 {
                            threads.remove(0);
                        } else if !threads.is_empty() && dice.roll(2) == 0 {
                            threads[0].resolved ^= true;
                            let reply = Comment::new("Bea".into(), "Yes".into()).unwrap();
                            threads[0].comments.push(reply);
                        } else {
                            let (a, b) = (edge(&text, dice), edge(&text, dice));
                            let range = a.min(b)..a.max(b);
                            let comment = Comment::new("Ana".into(), "Why?".into()).unwrap();
                            let anchor = CommentAnchor::at(&text, range).unwrap();
                            threads.push(CommentThread::new(anchor, comment).unwrap());
                        }
                        Container::put_comments(&mut entries, part, &threads).unwrap();
                    }
                    _ => return,
                }
                let change = self
                    .replica
                    .take_entries(&base, &entries, Role::Edit)
                    .unwrap();
                self.show(&change);
                self.file = Some(now(self));
            }
        }
        self.look();
    }

    fn work_on_sheets(&mut self, dice: &mut Dice) {
        for _ in 0..=dice.roll(3) {
            change_sheets(&mut self.book, dice);
        }
        let done = self
            .beside
            .tell(&mut self.book, &mut self.replica, Role::Edit);
        assert!(done);
        let now = self.book.now();
        self.same("told", &now, &Change::default());
    }

    /// The window has what the replica has.
    fn same(&mut self, what: &str, was: &sheet_core::BookState, change: &Change) {
        if self.book.check() == self.replica.folio().book().check() {
            return;
        }
        self.book.go_back_to(was);
        let texts = |tabs: Vec<TabFile>| {
            tabs.iter()
                .map(|tab| format!("{}\n{}\n{:?}\n", tab.name, tab.text, tab.comments))
                .collect::<String>()
        };
        let was = texts(self.book.files().unwrap());
        let own = texts(self.replica.folio().tabs().unwrap());
        panic!(
            "{what}\n{was}\n{}\n---- the room has\n{own}",
            serde_json::to_string(&change.sheets).unwrap()
        );
    }

    fn submit(&mut self) {
        let submit = self.replica.submit();
        self.up.extend(submit);
        if let Some(settled) = self.replica.settled() {
            self.show(&settled);
        }
    }

    fn work_on_slides(&mut self, dice: &mut Dice) {
        let state = self.replica.state();
        let parts = state.parts();
        let part = parts.iter().find(|part| part.kind() == PartKind::Slides);
        let id = part.unwrap().id().to_owned();
        let mut deck = (**state.deck(&id).unwrap()).clone();
        let count = deck.slides().count();
        let at = dice.roll(count);
        match dice.roll(8) {
            0 => drop(deck.insert_slides(at, "::: slide\n# New\n:::\n")),
            1 if count > 1 => assert!(deck.remove_slide(at)),
            2 => drop(deck.move_slide(at, dice.roll(count))),
            what => {
                let Some(slide) = deck.slide_mut(at) else {
                    return;
                };
                let things: Vec<_> = slide.root.things.iter().map(|thing| thing.id).collect();
                if what < 5 || things.is_empty() {
                    slide.add(Thing::with_lines(
                        Kind::Text,
                        &["Some text", "- and a point"],
                    ));
                } else {
                    let id = *dice.pick(&things);
                    match what {
                        5 => drop(slide.remove(id)),
                        6 => {
                            let (x, y) = (dice.roll(9) as f64, dice.roll(5) as f64);
                            let (width, height) = (3., 1.);
                            slide.place(
                                id,
                                Place {
                                    x,
                                    y,
                                    width,
                                    height,
                                },
                            );
                        }
                        _ => {
                            let text = slide.thing(id).unwrap().lines.join("\n");
                            let text = folio_format::edits::apply(&text, &edit(&text, dice));
                            slide.write(id, text.split('\n').map(str::to_owned).collect());
                        }
                    }
                }
            }
        }
        let mut read = Deck::parse(&deck.text());
        read.keep_ids(&deck);
        self.replica.take_deck(&id, &read);
    }

    fn hear(&mut self) {
        match self.down.pop_front() {
            Some(Down::Made(made)) => {
                let change = self.replica.made(&made);
                self.show(&change);
            }
            Some(Down::Taken(number, revision, digest)) => {
                let taken = self.replica.taken(number, revision, Some(&digest));
                assert_eq!(taken, Ok(()));
            }
            None => {}
        }
    }
}

/// As a window opens it.
fn book_of(replica: &mut Replica) -> Book {
    Book::open(&replica.folio().tabs().unwrap())
}

/// Somebody works on the sheets of a window. What cannot be done is not done.
fn change_sheets(book: &mut Book, dice: &mut Dice) {
    let ids: Vec<_> = book.doc().sections().map(|section| section.id).collect();
    let id = ids.get(dice.roll(ids.len())).copied();
    let tabs = book.doc().tabs.len();
    let (row, column) = (dice.roll(6) as u32 + 1, dice.roll(4) as u32 + 1);
    let cells = Cells::cell(row, column);
    let what = dice.roll(16);
    let number = dice.roll(3) as u32;
    _ = book.change("", |book| {
        let own = id.ok_or("there is no section")?;
        match what {
            0..5 => {
                let inputs = ["12", "Bea", "=A2*2", "=SUM(Sales!B2:B4)", ""];
                let input = Input::parse(inputs[dice.roll(5)]);
                book.set_input(own, row, column, input)
            }
            5 => book.insert_rows(own, row, number + 1),
            6 => book.delete_rows(own, row, 1),
            7 => book.insert_columns(own, column, 1),
            8 => book.insert_records(own, row, number + 1),
            9 => book.delete_records(own, row, 1),
            10 => book.rename_section(own, ["Sales", "Costs", "Rates"][dice.roll(3)]),
            11 => book
                .add_tab(dice.roll(tabs + 1), Some(["More", "Other"][dice.roll(2)]))
                .map(drop),
            12 => book.rename_tab(dice.roll(tabs), ["Plan", "Model"][dice.roll(2)]),
            13 => book.duplicate_section(own).map(drop),
            14 => book.sort(
                own,
                Cells {
                    last_row: 4,
                    last_column: 2,
                    ..Cells::cell(2, 1)
                },
                &[(1, true)],
            ),
            _ => {
                let comment = sheet_format::Comment {
                    id: format!("c{}", dice.roll(1 << 30)),
                    author: "Ana".into(),
                    created: "2026-12-25T10:00:00Z".into(),
                    text: "Why?".into(),
                };
                book.add_thread(About::Cells(own, cells), comment).map(drop)
            }
        }
    });
}

fn entry_text(entries: &Entries, name: &str) -> String {
    match &entries[name] {
        Entry::File(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        Entry::Directory => String::new(),
    }
}

fn state_text(entries: &Entries, file: &str) -> String {
    match &entries[file] {
        Entry::File(bytes) => String::from_utf8(bytes.to_vec()).unwrap(),
        Entry::Directory => unreachable!(),
    }
}

fn serve(room: &mut Room, apps: &mut [App], index: usize) {
    let Some(submit) = apps[index].up.pop_front() else {
        return;
    };
    // As it goes over the wire.
    let submit: Submit =
        folio_room::wire::read(&folio_room::wire::write(&submit), 1 << 20).unwrap();
    let by = By {
        site: index as u32 + 1,
        name: "Ana",
        role: Role::Edit,
        at: "2026-12-25T10:00:00Z",
    };
    let shown = serde_json::to_string(&submit.change.sheets).unwrap();
    let base = submit.base;
    let (made, _) = room.take(submit, &by).unwrap();
    if std::env::var("SEED").is_ok() {
        println!(
            "{index} against {base}: {shown}\n -> {} {}",
            made.revision,
            serde_json::to_string(&made.change.sheets).unwrap()
        );
        println!(
            "   {:?}",
            room.folio()
                .tabs()
                .unwrap()
                .iter()
                .map(|tab| (tab.file.clone(), tab.id.clone()))
                .collect::<Vec<_>>()
        );
    }
    for (other, app) in apps.iter_mut().enumerate() {
        app.down.push_back(match other == index {
            true => Down::Taken(made.number, made.revision, digest_of(&made)),
            false => Down::Made(made.clone()),
        });
    }
}

fn session(seed: u64, steps: usize) {
    let mut dice = Dice(seed);
    let mut room = begin();
    let mut apps: Vec<App> = (1..=3).map(|site| App::new(&mut room, site)).collect();
    for _ in 0..steps {
        let index = dice.roll(3);
        match dice.roll(8) {
            0..3 => apps[index].work(&mut dice),
            3 => {
                apps[index].submit();
            }
            4 | 5 => serve(&mut room, &mut apps, index),
            6 => apps[index].hear(),
            _ if dice.roll(6) == 0 => come_back(&mut room, &mut apps[index], index, &mut dice),
            _ => apps[index].hear(),
        }
    }
    // Everything arrives.
    for _ in 0..20 {
        for index in 0..3 {
            apps[index].submit();
            while !apps[index].up.is_empty() {
                serve(&mut room, &mut apps, index);
            }
            for app in &mut apps {
                while !app.down.is_empty() {
                    app.hear();
                }
            }
        }
    }
    let checks = room.folio().checks();
    if std::env::var("SEED").is_ok() {
        for part in room.state().parts() {
            println!("{} {} {}", part.id(), part.file(), part.name());
        }
    }
    let entries = room.folio().entries(true).unwrap();
    for app in &mut apps {
        assert!(app.replica.is_settled());
        assert_eq!(app.replica.folio().checks(), checks);
    }
    // So does whoever comes now.
    let copy = room.folio().copy().unwrap();
    assert_eq!(Folio::from_copy(&copy, 9).unwrap().checks(), checks);
    // It is a good package, and opened again it is the same.
    let mut again = Folio::open(&entries).unwrap();
    let other = again.entries(true).unwrap();
    // Folders are only there because of what is in them.
    let is_file = |(_, entry): &(&String, &Entry)| matches!(entry, Entry::File(_));
    let names = |all: &Entries| -> Vec<String> {
        all.iter()
            .filter(is_file)
            .map(|(name, _)| name.clone())
            .collect()
    };
    assert_eq!(names(&other), names(&entries));
    for name in &names(&entries) {
        assert_eq!(
            entry_text(&other, name),
            entry_text(&entries, name),
            "{name}"
        );
    }
    // Whoever has a part of a text that is new since the earlier version is one of them.
    for part in room.state().parts() {
        if let Some(authors) = room.state().authors(part.id()) {
            let earlier = room.state().text(&format!("tracked/{}", part.id()));
            let present = room.state().text(part.id()).unwrap();
            assert!(authors.is_about(&earlier.unwrap_or_default(), &present));
        }
    }
}

/// The connection breaks: what was on its way is lost, in both directions. The app comes back
/// with what it kept in a file.
fn come_back(room: &mut Room, app: &mut App, index: usize, dice: &mut Dice) {
    app.up.clear();
    app.down.clear();
    if dice.roll(2) == 0 {
        let kept = app.replica.keep().unwrap();
        let kept = serde_json::from_slice(&serde_json::to_vec(&kept).unwrap()).unwrap();
        app.replica = Replica::from_kept(&kept).unwrap();
        app.book = book_of(&mut app.replica);
        app.beside = Beside::new(&app.book);
        // The state that the file had is one of the replica that is gone.
        app.file = None;
        app.look();
    }
    if dice.roll(3) == 0 {
        // The room does not know any more what happened, so the whole folio comes.
        let own = room.since(0).unwrap();
        let own = own.filter(|made| made.site == index as u32 + 1);
        let last = own.map(|made| made.number).max().unwrap_or(0);
        let copy = room.folio().copy().unwrap();
        let change = app
            .replica
            .renew(&copy, room.revision(), Some(last))
            .unwrap();
        app.show(&change);
    }
    let since: Vec<Made> = room
        .since(app.replica.revision())
        .unwrap()
        .cloned()
        .collect();
    for made in since {
        let change = app.replica.made(&made);
        app.show(&change);
    }
    app.up.extend(app.replica.sent_again());
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 100, ..ProptestConfig::default() })]

    #[test]
    fn everybody_ends_with_the_same(seed: u64, steps in 5usize..120) {
        session(seed, steps);
    }
}

/// What a server has that cannot read the folio: entries in one order.
#[derive(Clone, Serialize)]
struct Item {
    seq: Seq,
    site: u32,
    follows: bool,
    number: u64,
    base: Seq,
    /// Nothing for a barrier.
    submit: Option<Submit>,
}

struct Line {
    all: Vec<Item>,
    barrier: Seq,
    last: BTreeMap<u32, u64>,
    keeper: u32,
    /// The checkpoint at a barrier, and the first one.
    checkpoint: (Seq, String),
}

impl Line {
    fn put(&mut self, mut item: Item) -> bool {
        let head = self.all.len() as Seq;
        if item.base < self.barrier || item.base > head {
            return false;
        }
        let last = self.last.entry(item.site).or_default();
        if !item.follows && item.submit.is_some() {
            if item.number <= *last {
                return true;
            }
            *last = item.number;
        }
        item.seq = head + 1;
        if item.submit.is_none() {
            self.barrier = item.seq;
        }
        self.all.push(item);
        true
    }
}

/// An app that runs the room itself.
struct Alone {
    app: App,
    own: Ordered,
    site: u32,
    /// What was asked to follow, and has no place yet.
    follows: bool,
}

impl Alone {
    fn new(line: &Line, site: u32) -> Self {
        let mut own = open(line);
        Self {
            app: App::new(own.room(), site),
            own,
            site,
            follows: false,
        }
    }

    /// Hears the next entry, as every other app does.
    fn hear(&mut self, line: &mut Line) -> bool {
        let Some(item) = line.all.get(self.own.heard() as usize).cloned() else {
            return false;
        };
        let Some(submit) = item.submit.clone() else {
            self.own.barrier(item.seq);
            if line.keeper == self.site
                && line.barrier == item.seq
                && let Some(checkpoint) = self.own.checkpoint().unwrap()
            {
                line.checkpoint = (item.seq, serde_json::to_string(&checkpoint).unwrap());
            }
            return true;
        };
        self.follows &= !(item.follows && item.site == self.site);
        let taken = self.own.take(entry(&item, submit));
        let is_own = item.site == self.site && !item.follows;
        match taken {
            Some((made, _)) => self.app.down.push_back(match is_own {
                true => Down::Taken(made.number, made.revision, digest_of(&made)),
                false => Down::Made(made),
            }),
            None => assert!(item.follows, "a change of an editor was refused"),
        }
        while !self.app.down.is_empty() {
            self.app.hear();
        }
        true
    }

    fn send(&mut self, line: &mut Line) {
        self.app.submit();
        let Some(submit) = self.app.up.pop_front() else {
            return;
        };
        let item = Item {
            seq: 0,
            site: self.site,
            follows: false,
            number: submit.number,
            base: self.own.place_of(submit.base).unwrap(),
            submit: Some(submit),
        };
        if !line.put(item) {
            while self.hear(line) {}
            self.app.up.extend(self.app.replica.sent_again());
        }
    }

    fn follow(&mut self, line: &mut Line) {
        let submit = self.own.follow();
        if line.keeper != self.site || self.follows {
            return;
        }
        if submit.is_some() {
            self.follows = line.put(Item {
                seq: 0,
                site: self.site,
                follows: true,
                number: 0,
                base: self.own.heard(),
                submit,
            });
        }
    }
}

fn open(line: &Line) -> Ordered {
    let checkpoint: Checkpoint = serde_json::from_str(&line.checkpoint.1).unwrap();
    Ordered::open(&checkpoint, line.checkpoint.0).unwrap()
}

fn entry(item: &Item, submit: Submit) -> folio_room::Entry<'static> {
    folio_room::Entry {
        seq: item.seq,
        site: item.site,
        follows: item.follows,
        number: item.number,
        base: item.base,
        name: "Ana",
        at: "2026-12-25T10:00:00Z",
        submit: Some(submit),
    }
}

/// The same without a server that knows the folio. Gives the first checkpoint, all entries and the
/// digest that everybody ends with.
fn session_in_every_app(seed: u64, steps: usize) -> (String, Vec<Item>, String) {
    let mut dice = Dice(seed);
    let mut entries = start();
    let part = Container::parts(&entries).unwrap()[0].clone();
    let text = state_text(&entries, part.file());
    let text = format!("{text}\n| Client {{from=Sales}} | Amount |\n\n");
    Container::insert(&mut entries, part.file(), text.as_bytes()).unwrap();
    let mut first = Ordered::new(Folio::open(&entries).unwrap());
    let first = serde_json::to_string(&first.checkpoint().unwrap().unwrap()).unwrap();
    let mut line = Line {
        all: Vec::new(),
        barrier: 0,
        last: BTreeMap::new(),
        keeper: 1,
        checkpoint: (0, first.clone()),
    };
    let mut apps: Vec<Alone> = (1..=3).map(|site| Alone::new(&line, site)).collect();
    for _ in 0..steps {
        let index = dice.roll(3);
        let app = &mut apps[index];
        match dice.roll(12) {
            0..3 => app.app.work(&mut dice),
            3 | 4 => app.send(&mut line),
            5 => app.follow(&mut line),
            6 => {
                line.keeper = app.site;
                app.follows = false;
            }
            7 if line.keeper == app.site && dice.roll(3) == 0 => {
                let base = line.all.len() as Seq;
                let barrier = Item {
                    seq: 0,
                    site: app.site,
                    follows: false,
                    number: 0,
                    base,
                    submit: None,
                };
                assert!(line.put(barrier));
            }
            // It was closed: what is on the disk comes back to the last checkpoint.
            8 if dice.roll(4) == 0 => {
                app.app.up.clear();
                app.own = open(&line);
                app.follows = false;
                while app.own.heard() < line.all.len() as Seq {
                    let item = line.all[app.own.heard() as usize].clone();
                    match item.submit.clone() {
                        Some(submit) => drop(app.own.take(entry(&item, submit))),
                        None => app.own.barrier(item.seq),
                    }
                }
                let (last, revision) = (app.own.numbers(app.site).done, app.own.revision());
                let copy = app.own.folio().copy().unwrap();
                let change = app.app.replica.renew(&copy, revision, Some(last)).unwrap();
                app.app.show(&change);
                app.app.up.extend(app.app.replica.sent_again());
            }
            _ => drop(app.hear(&mut line)),
        }
    }
    for _ in 0..12 {
        for app in &mut apps {
            app.send(&mut line);
            while app.hear(&mut line) {}
            app.follow(&mut line);
        }
        if line.all.last().is_none_or(|last| last.submit.is_some()) {
            line.keeper = 2;
        }
    }
    // Whoever comes now, from the last checkpoint.
    let mut late = Alone::new(&line, 9);
    while late.hear(&mut line) {}
    let digest = late.own.digest();
    for app in &mut apps {
        while app.hear(&mut line) {}
        assert!(app.app.replica.is_settled());
        assert!(app.own.follow().is_none(), "the documents do not follow");
        assert_eq!(app.own.digest(), digest);
        let checks = app.own.folio().checks();
        assert_eq!(app.app.replica.folio().checks(), checks);
    }
    let entries = late.own.folio().entries(false).unwrap();
    Folio::open(&entries).unwrap();
    (first, line.all, digest)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 100, ..ProptestConfig::default() })]

    #[test]
    fn everybody_ends_with_the_same_without_a_server_that_reads(seed: u64, steps in 5usize..160) {
        session_in_every_app(seed, steps);
    }
}

/// Writes the sessions of `tests/order.rs`, for new rules:
/// `cargo test -p folio-room --test converge -- --ignored record`
#[test]
#[ignore = "writes a file"]
fn record_sessions() {
    let sessions: Vec<_> = (0..60)
        .map(|seed| session_in_every_app(seed, 120))
        .map(|(first, entries, digest)| {
            let first: serde_json::Value = serde_json::from_str(&first).unwrap();
            serde_json::json!({ "first": first, "entries": entries, "digest": digest })
        })
        .collect();
    let all = serde_json::json!({ "rules": folio_room::RULES, "sessions": sessions });
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/sessions");
    std::fs::write(file, folio_room::wire::write(&all)).unwrap();
}

/// A formula for several cells, `B2:B5 = A1*2`, as each of them has it.
fn each_by_itself(text: &str) -> String {
    let each = |line: &str| {
        let (cells, formula) = line.split_once(" = ")?;
        let count = Cells::parse(cells)?.count();
        Some(formula.repeat(usize::try_from(count).ok()?))
    };
    let lines = text.lines();
    let lines = lines.map(|line| each(line).unwrap_or_else(|| line.to_owned()));
    lines.collect::<Vec<_>>().join("\n")
}

/// Formulas without the names of sections and the letters of columns. One can name a section that
/// somebody deleted before, and then that name is free to be another one. And new columns in one
/// place stand in the order that they come.
fn without_places(text: &str) -> String {
    let mut parts: Vec<&str> = text.split('!').collect();
    let last = parts.pop().unwrap_or_default();
    let mut out = String::new();
    for part in parts {
        out += match part.strip_suffix('\'') {
            Some(quoted) => quoted.rsplit_once('\'').map_or(part, |(before, _)| before),
            None if part.ends_with("#REF") => part,
            None => part.trim_end_matches(char::is_alphanumeric),
        };
    }
    out += last;
    let mut kept = String::new();
    for letter in out.chars() {
        if letter.is_ascii_digit() {
            kept.truncate(kept.trim_end_matches(char::is_alphabetic).len());
        }
        kept.push(letter);
    }
    kept
}

/// The text without the names of pictures: one of two with one name gets another.
fn without_names(text: &str) -> String {
    let is_name = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '.';
    let mut parts = text.split("assets/");
    let first = parts.next().unwrap_or_default().to_owned();
    parts.fold(first, |text, part| text + part.trim_start_matches(is_name))
}

/// What a review gives if everything is kept, and if nothing is.
fn review(base: &Entries, mine: &Entries, theirs: &Entries) {
    use folio_format::settle::Side;
    let all = [base, mine, theirs];
    let review = |side: Option<Side>| {
        let mut asked = Vec::new();
        let mut seen = BTreeMap::new();
        let reviewed = folio_room::review(base, mine, theirs, &mut |clash| {
            asked.push(format!("{clash:?}"));
            // Nobody has to decide twice about one thing. Two formulas can be written alike and be
            // about other cells.
            let is_alike = clash.mine == clash.theirs;
            let key = (
                clash.part,
                clash.what,
                clash.place,
                clash.base,
                clash.theirs,
            );
            let is_first = seen.insert(key, clash.is_alone);
            let is_twice = is_first.is_some_and(|alone| alone != clash.is_alone);
            assert!(!is_twice || clash.what != "cell" || is_alike, "{asked:#?}");
            let one = [Side::Mine, Side::Theirs][asked.len() % 2];
            side.unwrap_or(one)
        });
        let reviewed = reviewed.unwrap();
        let bytes = Container::to_bytes(&reviewed.entries).unwrap();
        Folio::open(&Container::read(&bytes).unwrap()).unwrap();
        (reviewed, asked)
    };
    review(None);
    let (kept, _) = review(Some(Side::Theirs));
    let merged = folio_room::merge(base, mine, theirs, &mut |_| Side::Theirs).unwrap();
    let kept = folio_room::without_unused(&kept.entries, all).unwrap();
    let merged = folio_room::without_unused(&merged.entries, all).unwrap();
    same_entries(&kept, &merged);

    let (refused, asked) = review(Some(Side::Mine));
    let entries = folio_room::without_unused(&refused.entries, all).unwrap();
    let is_tracked = all
        .iter()
        .any(|entries| entries.contains_key("tracked/info.json"));
    let parts = |entries: &Entries| {
        let parts = Container::parts(entries).unwrap().into_iter();
        parts
            .map(|part| (part.id().to_owned(), part))
            .collect::<BTreeMap<_, _>>()
    };
    let (now, own) = (parts(&entries), parts(mine));
    assert_eq!(
        now.keys().collect::<Vec<_>>(),
        own.keys().collect::<Vec<_>>(),
        "{asked:#?}"
    );
    for (id, part) in &own {
        let there = &now[id];
        assert_eq!(
            (there.name(), there.pages()),
            (part.name(), part.pages()),
            "{asked:#?}"
        );
        let lines = |text: String| -> Vec<String> {
            let text = without_names(&text);
            // A title has two spellings.
            let lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
            let text = lines.collect::<Vec<_>>().join("\n");
            let text = text.replace("[title]\n", "# ");
            text.lines().map(str::to_owned).collect()
        };
        let (is, was) = (
            entry_text(&entries, there.file()),
            entry_text(mine, part.file()),
        );
        match part.kind() {
            PartKind::Document if !is_tracked => {
                assert_eq!(without_names(&refused.before[id]), without_names(&was));
            }
            // Whether an empty line stays is not asked, so words can come to stand in one of theirs.
            PartKind::Document => {
                assert_eq!(lines(is).concat(), lines(was).concat(), "{asked:#?}");
            }
            PartKind::Slides => assert_eq!(lines(is), lines(was), "{asked:#?}"),
            _ => {}
        }
    }
    assert_eq!(
        entry_text(&entries, "settings.json"),
        entry_text(mine, "settings.json"),
        "{asked:#?}"
    );
}

/// Two people each work on a copy for some time, with no room between them.
fn apart(seed: u64, steps: usize) {
    use folio_format::settle::Side;
    let mut dice = Dice(seed);
    let mut room = begin();
    let base = room.folio().entries(true).unwrap();
    let mut apps = [1, 2].map(|site| {
        let mut app = App::new(&mut room, site);
        for number in 0..PICTURES {
            app.replica.folio().add_bytes(picture(number).into());
        }
        app
    });
    for _ in 0..steps {
        let index = dice.roll(2);
        apps[index].work(&mut dice);
    }
    let [mine, theirs] = apps.map(|mut app| app.replica.folio().entries(true).unwrap());
    for side in [None, Some(Side::Mine), Some(Side::Theirs)] {
        let merged = folio_room::merge(&base, &mine, &theirs, &mut |clash| {
            // Two formulas can be written alike and be about other cells.
            let is_formula = |text: &Option<String>| {
                let text = text.as_ref();
                text.is_some_and(|text| text.starts_with('='))
            };
            let is_other = clash.mine != clash.theirs || is_formula(&clash.mine);
            assert!(is_other, "{clash:?}");
            let is_of_all = matches!(clash.what, "field" | "file");
            assert_eq!(clash.part.is_empty(), is_of_all, "{clash:?}");
            side.unwrap_or_else(|| clash.usual())
        })
        .unwrap();
        let bytes = Container::to_bytes(&merged.entries).unwrap();
        let mut folio = Folio::open(&Container::read(&bytes).unwrap()).unwrap();
        assert_eq!(folio.missing(), []);
        same_entries(&folio.entries(true).unwrap(), &merged.entries);
        assert!(lost(&merged.entries) <= lost(&mine) + lost(&theirs));
    }
    review(&base, &mine, &theirs);
    // Whoever is called mine, the same is there when the same is chosen: nothing of the other one
    // goes without a word.
    let with = |a: &Entries, b: &Entries, side| {
        let mut cases = Vec::new();
        let merged = folio_room::merge(&base, a, b, &mut |clash| {
            cases.push(format!("{} {} {}", clash.part, clash.what, clash.place));
            side
        });
        let mut words: Vec<String> = Vec::new();
        let entries = merged.unwrap().entries;
        for (name, entry) in &entries {
            let is_text = [".fdoc", ".fslides", ".fsheet", "settings.json"]
                .iter()
                .any(|end| name.ends_with(end) && !name.starts_with("tracked/"));
            if let (Entry::File(bytes), true) = (entry, is_text) {
                // Nor does it matter which of two pictures with one name gets another.
                let text = without_names(str::from_utf8(bytes).unwrap());
                // The bare names are only another way to write it, and a row that one deleted can
                // stay around what the other put in it.
                let names = ["[title]", "[text]", "[row]"];
                let text = names.iter().fold(text, |text, name| text.replace(name, ""));
                let text = match name.ends_with(".fsheet") {
                    true => without_places(&each_by_itself(&text)),
                    false => text,
                };
                let mut letters: Vec<char> = text.chars().collect();
                letters.retain(|letter| letter.is_alphabetic());
                letters.sort_unstable();
                // Two new ones with one name get their files in the order that they come.
                let kind = name.rsplit('.').next().unwrap_or_default();
                words.push(format!(
                    "{kind} {}",
                    letters.into_iter().collect::<String>()
                ));
            }
        }
        // Nobody is asked which sheet a section goes to that both moved.
        let (sheets, mut words): (Vec<_>, Vec<_>) = words
            .into_iter()
            .partition(|word| word.starts_with("fsheet"));
        let mut letters: Vec<char> = sheets.concat().chars().collect();
        letters.sort_unstable();
        words.push(letters.into_iter().collect());
        words.sort();
        (words, cases, entries)
    };
    let (one, cases, first) = with(&mine, &theirs, Side::Mine);
    let (two, turned, second) = with(&theirs, &mine, Side::Theirs);
    // Rows have no names, so which one a formula reads can be seen in two ways, and one of them
    // may be that it was deleted.
    let has_lost_a_cell = |entries: &Entries| {
        let mut names = entries.keys().filter(|name| name.ends_with(".fsheet"));
        names.any(|name| entry_text(entries, name).contains("#REF!"))
    };
    let is_alike = one == two || has_lost_a_cell(&first) != has_lost_a_cell(&second);
    if !is_alike {
        let all = [&base, &mine, &theirs, &first, &second];
        let names = ["base", "mine", "theirs", "one", "two"];
        for (name, entries) in names.iter().zip(all) {
            for (file, entry) in entries {
                if matches!(entry, Entry::File(_)) && !file.contains('/') && file != "info.json" {
                    println!("=== {name} {file}\n{}", entry_text(entries, file));
                }
            }
        }
    }
    assert!(is_alike, "{one:?}\n{two:?}\n{cases:?}\n{turned:?}");
    let alone = |a: &Entries, b: &Entries| {
        let mut nothing = |clash| panic!("{clash:?}");
        folio_room::merge(&base, a, b, &mut nothing)
            .unwrap()
            .entries
    };
    same_entries(&alone(&mine, &base), &mine);
    same_entries(&alone(&base, &theirs), &theirs);
    same_entries(&alone(&mine, &mine), &mine);
}

/// How often the documents show a picture that is not there. Somebody types into a name too.
fn lost(entries: &Entries) -> usize {
    let parts = Container::parts(entries).unwrap();
    let documents = parts.iter();
    let documents = documents.filter(|part| part.kind() == PartKind::Document);
    let texts = documents.map(|part| folio_format::parse(&entry_text(entries, part.file())));
    let count = |document: folio_format::Document| {
        let names = folio_package::asset_references(&document);
        names.filter(|name| !entries.contains_key(name)).count()
    };
    texts.map(count).sum()
}

fn same_entries(a: &Entries, b: &Entries) {
    let [a, b] = [a, b].map(|entries| {
        let mut entries = entries.clone();
        entries.retain(|_, entry| matches!(entry, Entry::File(_)));
        entries
    });
    // One can be calculated a second after the other.
    let text = |entries: &Entries, name: &str| {
        let text = entry_text(entries, name);
        match text.strip_prefix("{\"calculated\":") {
            Some(rest) => rest.split_once(',').unwrap().1.to_owned(),
            None => text,
        }
    };
    assert!(a.keys().eq(b.keys()), "{:?}\n{:?}", a.keys(), b.keys());
    for name in a.keys().filter(|name| a[*name] != b[*name]) {
        let [a, b] = [&a, &b].map(|entries| text(entries, name));
        assert!(a == b, "{name}\n{a}\n---- and\n{b}");
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 60, ..ProptestConfig::default() })]

    #[test]
    fn two_copies_come_together(seed: u64, steps in 2usize..40) {
        apart(seed, steps);
    }
}

/// The Explorer writes the file that the room follows, or a window writes its text into it, while
/// somebody types.
#[test]
fn a_file_that_a_program_wrote_takes_nothing_away() {
    let mut room = begin();
    let mut app = App::new(&mut room, 1);
    let own = &mut app.replica;
    let part = own.state().parts()[0].clone();
    let (id, base) = (part.id(), own.state().clone());
    let file = own.folio().entries(false).unwrap();
    own.edit_text(id, &[(0..0, "Typed since. ".into())]);
    let mut wrote = file.clone();
    let mut fields = base.fields();
    fields.set("price", "12").unwrap();
    Container::put_fields(&mut wrote, &fields).unwrap();
    assert!(
        own.take_entries(&base, &wrote, Role::Edit)
            .unwrap()
            .has_fields()
    );
    assert!(own.state().text(id).unwrap().starts_with("Typed since. "));
    assert_eq!(own.state().fields(), fields);
    // A command of the app wrote what its window shows.
    let live = own.state().text(id).unwrap();
    let mut wrote = file;
    Container::insert(&mut wrote, part.file(), live.as_bytes()).unwrap();
    own.take_entries(&base, &wrote, Role::Edit).unwrap();
    assert_eq!(own.state().text(id), Some(live));
}

/// Somebody was cut off while something of theirs was on its way, and the room ended before they
/// came back. Whether it had arrived shows in the folio.
#[test]
fn what_arrived_is_not_done_twice() {
    for arrives in [true, false] {
        let mut room = begin();
        let mut app = App::new(&mut room, 1);
        let id = room.state().parts()[0].id().to_owned();
        app.replica
            .edit_text(&id, &[(13..13, "Some words. ".into())]);
        let submit = app.replica.submit().unwrap();
        let by = By {
            site: 1,
            name: "Ana",
            role: Role::Edit,
            at: "2026-12-25T10:00:00Z",
        };
        if arrives {
            room.take(submit, &by).unwrap();
        }
        app.replica.edit_text(&id, &[(0..0, "Later. ".into())]);
        let mut again = Room::new(
            Folio::open(&room.folio().entries(false).unwrap()).unwrap(),
            0,
        );
        app.replica.set_site(7);
        let copy = again.folio().copy().unwrap();
        app.replica.renew(&copy, 0, None).unwrap();
        while let Some(submit) = app.replica.sent_again().or_else(|| app.replica.submit()) {
            let (made, _) = again.take(submit, &By { site: 7, ..by }).unwrap();
            let digest = digest_of(&made);
            app.replica
                .taken(made.number, made.revision, Some(&digest))
                .unwrap();
        }
        let text = again.state().text(&id).unwrap();
        assert_eq!(Some(&text), app.replica.state().text(&id).as_ref());
        assert_eq!(text.matches("Some words. ").count(), 1);
        assert_eq!(text.matches("Later. ").count(), 1);
    }
}

#[test]
fn one_seed() {
    let Ok(seed) = std::env::var("SEED") else {
        return;
    };
    let (seed, steps) = seed.split_once(' ').unwrap();
    session(seed.parse().unwrap(), steps.parse().unwrap());
}

#[test]
fn a_program_deletes_the_last_sheet() {
    let mut room = begin();
    let mut app = App::new(&mut room, 1);
    let base = app.replica.state().clone();
    let mut entries = app.replica.folio().entries(true).unwrap();
    let parts = base.parts();
    let sheets = parts.iter().filter(|part| part.kind() == PartKind::Sheet);
    for sheet in sheets {
        entries.remove(sheet.file());
    }
    Container::put_parts(&mut entries, PartKind::Sheet, &[]).unwrap();
    let own = &mut app.replica;
    own.take_entries(&base, &entries, Role::Edit).unwrap();
    assert!(own.folio().tabs().unwrap().is_empty());
    let entries = own.folio().entries(true).unwrap();
    let names: Vec<_> = entries
        .keys()
        .filter(|name| name.ends_with(".fsheet"))
        .collect();
    assert!(names.is_empty(), "{names:?}");
    let submit = own.submit().unwrap();
    let by = By {
        site: 1,
        name: "Ana",
        role: Role::Edit,
        at: "2026-12-25T10:00:00Z",
    };
    room.take(submit, &by).unwrap();
    assert!(room.folio().tabs().unwrap().is_empty());
}
