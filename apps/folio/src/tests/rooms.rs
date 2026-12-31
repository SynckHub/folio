//! Several windows in one folio, on a real server. Each has a profile of its own, as if they were
//! on different computers.
use std::time::{Duration, Instant};

use folio_join::Link;
use folio_package::{Container, Entries, Folio, PartKind};
use folio_room::Role;
use folio_server::{Folder, Server, Times};
use sheet_core::{About, Book};
use sheet_format::{Cells, Package, TabFile};
use sheet_view::BookView;
use tokio::{net::TcpListener, runtime::Runtime};

use super::*;

const TIMES: Times = Times {
    follow: Duration::from_millis(30),
    check: Duration::from_millis(200),
    save: Duration::from_millis(100),
    at_most: Duration::from_secs(1),
    renew: Duration::from_millis(300),
    close: Duration::from_millis(300),
};
const LONG: Duration = Duration::from_secs(15);

const DECK: &str = "\
::: slide
# One
[text] {at=1,1 box=4x2}
  Hello
[text] {at=6,1 box=4x2}
  World
:::

::: slide
# Two
:::
";

const SHEET: &str = "\
Prices of today

::: grid Terms {rows=4 columns=2}
| Price | 12
| Twice | =B1*2
| Third | 3
| Fourth | 4
:::
";

struct Office {
    folder: tempfile::TempDir,
    address: String,
    _runtime: Runtime,
}

impl Office {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let mut entries = Entries::new();
        let text = b"# Agreement\n\nThe seller delivers.\n\nThe buyer pays.\n";
        Container::add_document(&mut entries, "Agreement", text).unwrap();
        let path = folder.path().join("Deal.folio");
        folio_package::write_file(&path, &Container::to_bytes(&entries).unwrap()).unwrap();
        let mut folio = Folio::open(&path).unwrap();
        folio.add_slides("Pitch", DECK.as_bytes()).unwrap();
        let mut package = Package::open(&path).unwrap();
        package.tabs.push(TabFile {
            file: "Prices.fsheet".into(),
            name: "Prices".into(),
            text: SHEET.into(),
            ..TabFile::default()
        });
        package.save(Default::default()).unwrap();
        let runtime = Runtime::new().unwrap();
        let server = Server::new(Folder::open(folder.path()).unwrap(), TIMES);
        let listener = runtime.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        runtime.spawn(server.serve(listener, std::future::pending()));
        Self {
            folder,
            address,
            _runtime: runtime,
        }
    }

    fn link(&self, name: &str, role: Role) -> Link {
        Link {
            server: self.address.parse().unwrap(),
            room: "Deal.folio".into(),
            ticket: Folder::invite(self.folder.path(), "Deal.folio", name, role).unwrap(),
            place: None,
            sealed: false,
        }
    }
}

struct Seat {
    window: AnyWindowHandle,
    workspace: Entity<Workspace>,
    _data: tempfile::TempDir,
}

impl Seat {
    fn new(cx: &mut TestAppContext, office: &Office, name: &str, role: Role) -> Self {
        Self::with(cx, office.link(name, role))
    }

    fn with(cx: &mut TestAppContext, link: Link) -> Self {
        let data = tempfile::tempdir().unwrap();
        let (window, workspace) = open_workspace(cx, &data.path().join("data"));
        update(cx, window, &workspace, |workspace, window, cx| {
            // As at its start, so that it remembers its tabs.
            workspace.restore_session(window, cx);
            workspace.join(link, window, cx);
        });
        Self {
            window,
            workspace,
            _data: data,
        }
    }

    fn poll(&self, cx: &mut TestAppContext) {
        update(cx, self.window, &self.workspace, |workspace, window, cx| {
            workspace.hear_rooms(window, cx);
        });
        // The file is written a moment after the last change.
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
    }

    fn text(&self, cx: &TestAppContext) -> Option<String> {
        cx.read(|cx| {
            let view = self.workspace.read(cx).tabs.active()?.read(cx);
            Some(view.editor.read(cx).snapshot().text())
        })
    }

    fn write(&self, cx: &mut TestAppContext, before: &str, after: &str) {
        update(cx, self.window, &self.workspace, |workspace, window, cx| {
            let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
            editor.update(cx, |editor, cx| {
                let start = editor.snapshot().text().find(before).unwrap();
                let place = start..start + before.len();
                assert!(editor.replace_source_range(place, after, window, cx));
            });
        });
    }

    fn show(&self, cx: &mut TestAppContext, kind: PartKind) {
        update(cx, self.window, &self.workspace, |workspace, window, cx| {
            let root = workspace.room_root().unwrap();
            let folio = Folio::open(&root).unwrap();
            let part = folio.parts().iter().find(|part| part.kind() == kind);
            let file = part.unwrap().file().to_owned();
            assert!(workspace.show_part(&root, &file, window, cx));
        });
    }

    fn show_sheet(&self, cx: &mut TestAppContext) {
        update(cx, self.window, &self.workspace, |workspace, window, cx| {
            let root = workspace.room_root().unwrap();
            workspace
                .open_sheet(&root, "Prices.fsheet", window, cx)
                .unwrap();
        });
    }

    fn sheets(&self, cx: &TestAppContext) -> Entity<BookView> {
        cx.read(|cx| self.workspace.read(cx).active_view().unwrap().clone())
    }

    /// Goes to a cell of the first section, and begins to write there.
    fn begin(&self, cx: &mut TestAppContext, (row, column): (u32, u32), text: &str) {
        let view = self.sheets(cx);
        cx.update_window(self.window, |_, window, cx| {
            view.update(cx, |view, cx| {
                let id = view.book.doc().tabs[0].sections().next().unwrap().id;
                view.go_to(id, Cells::cell(row, column), window, cx);
                view.focus_view(window, cx);
            });
            window.render_frame(cx);
        })
        .unwrap();
        cx.simulate_input(self.window, text);
    }

    fn enter(&self, cx: &mut TestAppContext) {
        cx.simulate_keystrokes(self.window, "enter");
    }

    fn sheet_text(&self, cx: &mut TestAppContext) -> String {
        let view = self.sheets(cx);
        view.update(cx, |view, _| view.book.files().unwrap()[0].text.clone())
    }

    fn file(&self, cx: &TestAppContext) -> PathBuf {
        cx.read(|cx| self.workspace.read(cx).room_root().unwrap())
    }

    fn is_saved(&self, cx: &TestAppContext) -> bool {
        cx.read(|cx| self.workspace.read(cx).is_room_saved())
    }
}

fn wait(
    cx: &mut TestAppContext,
    seats: &[&Seat],
    what: &str,
    is_so: impl Fn(&mut TestAppContext) -> bool,
) {
    let began = Instant::now();
    while !is_so(cx) {
        let texts: Vec<_> = seats.iter().map(|seat| seat.text(cx)).collect();
        assert!(began.elapsed() < LONG, "{what}: {texts:#?}");
        std::thread::sleep(Duration::from_millis(5));
        for seat in seats {
            seat.poll(cx);
        }
    }
}

fn wait_same(cx: &mut TestAppContext, seats: &[&Seat], what: &str) -> String {
    wait(cx, seats, what, |cx| {
        let texts: Vec<_> = seats.iter().map(|seat| seat.text(cx)).collect();
        texts[0].is_some()
            && texts.windows(2).all(|two| two[0] == two[1])
            && seats.iter().all(|seat| seat.is_saved(cx))
    });
    seats[0].text(cx).unwrap()
}

/// SynckHub Desktop shows the window for the room in front. Who has no place in SynckHub came with
/// a link for anybody, and shares nothing.
#[cfg(unix)]
#[gpui_kit::test]
fn only_who_came_from_synckhub_shares_the_folio(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt as _;

    cx.executor().allow_parking();
    let office = Office::new();
    let program = office.folder.path().join("synckhub");
    let script =
        "#!/bin/sh\necho \"$@\" > \"$0.words\"\necho '{\"data\":{\"answer\":\"cancelled\"}}'\n";
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    cx.update(|cx| cx.set_global(crate::synckhub::Program(Some(program.clone()))));
    let words = program.with_extension("words");
    let mut link = office.link("Ana", Role::Edit);
    link.place = Some("Harbour Legal › Deals".into());
    let ana = Seat::with(cx, link);
    let sam = Seat::new(cx, &office, "Sam", Role::Edit);
    wait_same(cx, &[&ana, &sam], "the folio opens");
    let can_share = |seat: &Seat| cx.read(|cx| seat.workspace.read(cx).room_to_share(cx).is_some());
    assert_eq!([&ana, &sam].map(can_share), [true, false]);
    cx.dispatch_action(ana.window, commands::Share);
    wait(cx, &[&ana], "SynckHub is asked", |_| {
        std::fs::read_to_string(&words)
            .is_ok_and(|words| words == "--json files share-folio --room Deal.folio\n")
    });
}

#[gpui_kit::test]
fn two_people_write_in_one_document(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let office = Office::new();
    let ana = Seat::new(cx, &office, "Ana", Role::Edit);
    let bea = Seat::new(cx, &office, "Bea", Role::Edit);
    wait_same(cx, &[&ana, &bea], "the folio opens");
    ana.write(cx, "seller", "Seller");
    bea.write(cx, "buyer", "Buyer");
    bea.write(cx, "pays.", "pays now.");
    let text = wait_same(cx, &[&ana, &bea], "both have both");
    assert_eq!(
        text,
        "# Agreement\n\nThe Seller delivers.\n\nThe Buyer pays now.\n"
    );
    // Each undoes what is theirs.
    cx.dispatch_action(ana.window, commands::Undo);
    let text = wait_same(cx, &[&ana, &bea], "undone");
    assert_eq!(
        text,
        "# Agreement\n\nThe seller delivers.\n\nThe Buyer pays now.\n"
    );
    // Nothing is to be saved, and the file follows.
    for seat in [&ana, &bea] {
        let file = seat.file(cx);
        wait(cx, &[&ana, &bea], "the file follows", |_| {
            in_file(&file) == text
        });
        cx.read(|cx| {
            let view = seat.workspace.read(cx).tabs.active().unwrap().read(cx);
            assert!(!view.dirty);
        });
    }
    // A program writes that file.
    let mut folio = Folio::open(&ana.file(cx)).unwrap();
    let new = text.replace("Agreement", "Contract");
    folio.write_main_text(new.as_bytes()).unwrap();
    bea.write(cx, "now", "at once");
    let text = wait_same(cx, &[&ana, &bea], "what the program wrote");
    assert_eq!(
        text,
        "# Contract\n\nThe seller delivers.\n\nThe Buyer pays at once.\n"
    );
}

/// The text of the folio's first document, as a program sees it.
fn in_file(path: &Path) -> String {
    Folio::open(path).unwrap().main_text().unwrap()
}

#[gpui_kit::test]
fn two_people_move_and_write_on_one_slide(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let office = Office::new();
    let ana = Seat::new(cx, &office, "Ana", Role::Edit);
    let bea = Seat::new(cx, &office, "Bea", Role::Edit);
    wait_same(cx, &[&ana, &bea], "the folio opens");
    ana.show(cx, PartKind::Slides);
    bea.show(cx, PartKind::Slides);
    wait_same(cx, &[&ana, &bea], "the slides open");
    ana.write(cx, "Hello", "Hello there");
    bea.write(cx, "at=1,1", "at=2,3");
    bea.write(cx, "World", "Everybody");
    let text = wait_same(cx, &[&ana, &bea], "both have both");
    assert!(text.contains("at=2,3"), "{text}");
    assert!(text.contains("Hello there"), "{text}");
    assert!(text.contains("Everybody"), "{text}");
    cx.dispatch_action(bea.window, commands::Undo);
    let text = wait_same(cx, &[&ana, &bea], "only hers is undone");
    assert!(
        text.contains("World") && text.contains("Hello there"),
        "{text}"
    );
    cx.dispatch_action(bea.window, commands::Redo);
    let text = wait_same(cx, &[&ana, &bea], "and done again");
    assert!(
        text.contains("Everybody") && text.contains("Hello there"),
        "{text}"
    );
}

#[gpui_kit::test]
fn who_only_reads_changes_nothing(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let office = Office::new();
    let ana = Seat::new(cx, &office, "Ana", Role::Edit);
    let bea = Seat::new(cx, &office, "Bea", Role::View);
    let text = wait_same(cx, &[&ana, &bea], "the folio opens");
    cx.simulate_input(bea.window, "nothing");
    assert_eq!(bea.text(cx).as_ref(), Some(&text));
    // Neither does a program in the file.
    let file = bea.file(cx);
    wait(cx, &[&ana, &bea], "the file is there", |_| file.is_file());
    Folio::open(&file)
        .unwrap()
        .write_main_text(b"Mine\n")
        .unwrap();
    ana.write(cx, "pays", "pays more");
    let text = wait_same(cx, &[&ana, &bea], "what Ana wrote");
    assert!(text.contains("pays more"), "{text}");
    wait(cx, &[&ana, &bea], "the file is as the room", |_| {
        in_file(&file) == text
    });
}

#[gpui_kit::test]
fn a_folio_that_was_closed_enters_its_room_again(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let office = Office::new();
    let ana = Seat::new(cx, &office, "Ana", Role::Edit);
    let bea = Seat::new(cx, &office, "Bea", Role::Edit);
    wait_same(cx, &[&ana, &bea], "the folio opens");
    let file = bea.file(cx);
    wait(cx, &[&ana, &bea], "the file is there", |_| file.is_file());
    update(cx, bea.window, &bea.workspace, |workspace, window, cx| {
        let id = workspace.tabs.active().unwrap().entity_id();
        workspace.close_tab(id, window, cx);
    });
    let left = |cx: &mut TestAppContext| cx.read(|cx| bea.workspace.read(cx).room_root().is_none());
    wait(cx, &[&bea], "she leaves", left);
    ana.write(cx, "pays", "pays more");
    update(cx, bea.window, &bea.workspace, |workspace, window, cx| {
        workspace.open_path(file.clone(), window, cx);
    });
    bea.write(cx, "# Agreement", "# Contract");
    let text = wait_same(cx, &[&ana, &bea], "she is back");
    assert!(
        text.contains("pays more") && text.contains("# Contract"),
        "{text}"
    );
}

#[gpui_kit::test]
fn comments_are_everybodys(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let office = Office::new();
    let ana = Seat::new(cx, &office, "Ana", Role::Edit);
    let bea = Seat::new(cx, &office, "Bea", Role::Comment);
    wait_same(cx, &[&ana, &bea], "the folio opens");
    let comments = |cx: &TestAppContext, seat: &Seat| -> Vec<(String, String, String)> {
        cx.read(|cx| {
            let view = seat.workspace.read(cx).tabs.active().unwrap().read(cx);
            let text = view.editor.read(cx).snapshot().text();
            let threads = view.comments_for_save(cx).unwrap_or_default();
            let comments = threads.iter().flat_map(|thread| {
                let range = thread.anchor.resolve(&text);
                let words = range.map_or_else(String::new, |range| text[range].to_owned());
                let comments = thread.comments.iter();
                comments.map(move |one| (one.author.clone(), one.text.clone(), words.clone()))
            });
            comments.collect()
        })
    };
    update(cx, bea.window, &bea.workspace, |workspace, window, cx| {
        let tab = workspace.tabs.active().unwrap().clone();
        tab.update(cx, |view, cx| {
            let start = view
                .editor
                .read(cx)
                .snapshot()
                .text()
                .find("buyer")
                .unwrap();
            view.editor.update(cx, |editor, cx| {
                let place = Selection {
                    anchor: start,
                    head: start + 5,
                };
                editor.set_selections(vec![place], window, cx);
            });
            assert!(view.new_comment(window, cx).unwrap());
            assert!(view.submit_comment("Which one?", cx).unwrap());
        });
    });
    // Ana writes before it, and it stays on its word.
    ana.write(cx, "seller", "first seller");
    let one = |words: &str| vec![("Bea".to_owned(), "Which one?".to_owned(), words.to_owned())];
    wait(cx, &[&ana, &bea], "the comment is there", |cx| {
        comments(cx, &ana) == one("buyer") && comments(cx, &bea) == one("buyer")
    });
    let text = wait_same(cx, &[&ana, &bea], "the text too");
    assert!(text.contains("first seller"), "{text}");
    // Ana replaces its words and takes that back, and it is on its word again for both.
    ana.write(cx, "The buyer pays.", "Something else.");
    wait(cx, &[&ana, &bea], "its words are gone", |cx| {
        comments(cx, &bea)[0].2 != "buyer"
    });
    cx.dispatch_action(ana.window, commands::Undo);
    wait(cx, &[&ana, &bea], "it is on its word", |cx| {
        comments(cx, &ana) == one("buyer") && comments(cx, &bea) == one("buyer")
    });
    assert_eq!(wait_same(cx, &[&ana, &bea], "the text as before"), text);
    // Who comments does not write, and is told what they may do.
    cx.simulate_input(bea.window, "x");
    assert_eq!(bea.text(cx), Some(text));
    cx.read(|cx| {
        let status = bea.workspace.read(cx).status.clone();
        assert!(status.is_none_or(|status| status == tr("room-comment-only")));
    });
}

#[gpui_kit::test]
fn who_suggests_has_every_change_tracked(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let office = Office::new();
    let ana = Seat::new(cx, &office, "Ana", Role::Edit);
    wait_same(cx, &[&ana], "the folio opens");
    let bea = Seat::new(cx, &office, "Bea", Role::Suggest);
    let is_tracked = |cx: &TestAppContext, seat: &Seat| {
        cx.read(|cx| {
            let tab = seat.workspace.read(cx).tabs.active();
            tab.is_some_and(|tab| tab.read(cx).tracking.is_some())
        })
    };
    wait(cx, &[&ana, &bea], "it is tracked", |cx| {
        is_tracked(cx, &ana) && is_tracked(cx, &bea)
    });
    bea.write(cx, "delivers", "ships");
    ana.write(cx, "pays", "pays at once");
    let text = wait_same(cx, &[&ana, &bea], "both have both");
    assert!(text.contains("ships") && text.contains("at once"), "{text}");
    for seat in [&ana, &bea] {
        let authors = cx.read(|cx| {
            let view = seat.workspace.read(cx).tabs.active().unwrap().read(cx);
            let changes = view.review.as_ref().unwrap().items.len();
            let authors = (0..changes).filter_map(|item| view.change_by(item));
            authors.map(|by| by.to_string()).collect::<Vec<_>>()
        });
        assert_eq!(authors.len(), 2, "{authors:?}");
        assert!(authors[0].starts_with("Bea"), "{authors:?}");
        assert!(authors[1].starts_with("Ana"), "{authors:?}");
    }
    // Ana takes the first.
    update(cx, ana.window, &ana.workspace, |workspace, window, cx| {
        let tab = workspace.tabs.active().unwrap().clone();
        workspace.decide_tracking_text(&tab, true, false, Some(0), window, cx);
    });
    let left = |cx: &TestAppContext, seat: &Seat| {
        cx.read(|cx| {
            let view = seat.workspace.read(cx).tabs.active().unwrap().read(cx);
            view.review.as_ref().map(|review| review.items.len())
        })
    };
    wait(cx, &[&ana, &bea], "it is accepted", |cx| {
        left(cx, &ana) == Some(1) && left(cx, &bea) == Some(1)
    });
}

const KEYS: usize = 200;

/// How long a key takes in a room, with a document of 300 pages.
#[gpui_kit::test]
#[ignore = "measures"]
fn keys_in_a_large_document(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let office = Office::new();
    let ana = Seat::new(cx, &office, "Ana", Role::Edit);
    let bea = Seat::new(cx, &office, "Bea", Role::Edit);
    wait_same(cx, &[&ana, &bea], "the folio opens");
    let line = "The seller delivers the goods at the agreed place, and the buyer pays the price.\n";
    let large = format!("pays.\n\n{}", line.repeat(12_000));
    ana.write(cx, "pays.\n", &large);
    wait_same(cx, &[&ana, &bea], "it is large");
    let alone = tempfile::tempdir().unwrap();
    let path = fixture(
        alone.path(),
        "Alone.folio",
        ana.text(cx).unwrap().as_bytes(),
    );
    let (window, workspace) = open_workspace(cx, &alone.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let mut times: [Vec<Duration>; 4] = Default::default();
    for _ in 0..KEYS {
        let mut time = |at: usize, work: &mut dyn FnMut()| {
            let began = Instant::now();
            work();
            times[at].push(began.elapsed());
        };
        time(0, &mut || cx.simulate_input(window, "x"));
        time(1, &mut || cx.simulate_input(ana.window, "x"));
        time(2, &mut || ana.poll(cx));
        std::thread::sleep(Duration::from_millis(30));
        time(3, &mut || bea.poll(cx));
        ana.poll(cx);
    }
    for (what, times) in ["alone", "in the room", "after it", "the other"]
        .iter()
        .zip(&mut times)
    {
        times.sort();
        println!(
            "{what}: half {:?}, most {:?}, all {:?}",
            times[KEYS / 2],
            times[KEYS * 9 / 10],
            times[KEYS - 1]
        );
    }
}

/// `HOME=… FOLIO_ROOM_PICTURES=folder cargo test -p folio pictures_of_a_room -- --ignored`
#[cfg(all(target_os = "macos", debug_assertions))]
#[::core::prelude::v1::test]
#[ignore = "writes pictures"]
fn pictures_of_a_room() {
    use std::sync::Arc;

    use folio_join::Session;
    use folio_room::{At, Place};
    use gpui_apple::AppleTextSystem;
    use gpui_kit::{HeadlessAppContext, platform};

    let output = PathBuf::from(std::env::var_os("FOLIO_ROOM_PICTURES").expect("a folder"));
    let office = Office::new();
    let own = tempfile::tempdir().unwrap();
    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(AppleTextSystem::new()),
        Arc::new(crate::ui_assets::FolioAssets),
        platform::current_headless_renderer,
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        folio_editor::bind_keys(cx);
        crate::preferences::register_fonts(cx).unwrap();
    });
    let window = cx
        .open_window(crate::metrics::CAPTURE_DESIGN, |window, cx| {
            cx.new(|cx| Workspace::new(own.path().join("data"), window, cx))
        })
        .unwrap();
    cx.simulate_window_scale_factor_change(window.into(), 1.);
    let mut link = office.link("Ana Ruiz", Role::Edit);
    link.place = Some("Harbour Legal › Deals".into());
    cx.update(|cx| cx.set_global(crate::synckhub::Program(Some("synckhub".into()))));
    window
        .update(&mut cx, |workspace, window, cx| {
            workspace.join(link, window, cx)
        })
        .unwrap();
    let mut others: Vec<Session> = [
        "Beatriz Soler",
        "Chen Li",
        "Dora",
        "Eva Mas",
        "Finn Ó Sé",
        "Gil",
    ]
    .iter()
    .map(|name| {
        let link = office.link(name, Role::Edit);
        Session::new(link, own.path().join(name), || {}).unwrap()
    })
    .collect();
    let wait = |cx: &mut HeadlessAppContext, others: &mut Vec<Session>| {
        for _ in 0..60 {
            for other in others.iter_mut() {
                other.poll();
            }
            window
                .update(cx, |workspace, window, cx| workspace.hear_rooms(window, cx))
                .unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let capture = |cx: &mut HeadlessAppContext, name: &str| {
        // Slides are drawn beside the frames, after a rest.
        for _ in 0..10 {
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            cx.advance_clock(Duration::from_millis(200));
            cx.run_until_parked();
        }
        let image = cx.capture_screenshot(window.into()).unwrap();
        image.save(output.join(format!("{name}.png"))).unwrap();
    };
    wait(&mut cx, &mut others);
    let state = others[0].state().unwrap().clone();
    let parts = state.parts();
    let text = state.text(parts[0].id()).unwrap();
    let place = |part: usize, at: At| {
        Some(Place {
            part: parts[part].id().to_owned(),
            at: Some(at),
        })
    };
    let seller = text.find("seller").unwrap();
    others[0].go_to(place(0, At::Text(vec![(seller, seller + 6)])));
    let pays = text.find("pays").unwrap();
    others[1].go_to(place(0, At::Text(vec![(pays, pays)])));
    wait(&mut cx, &mut others);
    capture(&mut cx, "document");
    let deck = state.deck(parts[1].id()).unwrap();
    let first = deck.slides().next().unwrap();
    let things: Vec<_> = first.root.things.iter().map(|thing| thing.id).collect();
    let (slide, second) = (first.root.id, deck.slides().nth(1).unwrap().root.id);
    others[0].go_to(place(
        1,
        At::Slide {
            slide,
            things: vec![things[1]],
        },
    ));
    others[1].go_to(place(
        1,
        At::Slide {
            slide,
            things: vec![things[2]],
        },
    ));
    others[2].go_to(place(
        1,
        At::Slide {
            slide: second,
            things: vec![],
        },
    ));
    window
        .update(&mut cx, |workspace, window, cx| {
            let root = workspace.room_root().unwrap();
            assert!(workspace.show_part(&root, parts[1].file(), window, cx));
        })
        .unwrap();
    wait(&mut cx, &mut others);
    capture(&mut cx, "slides");
    let sheet = state
        .parts()
        .iter()
        .position(|part| part.kind() == PartKind::Sheet);
    let sheet = sheet.unwrap();
    for (index, cells) in ["B2", "A3:B4", "C1"].into_iter().enumerate() {
        others[index].go_to(place(
            sheet,
            At::Cells {
                section: "Terms".into(),
                cells: cells.into(),
            },
        ));
    }
    window
        .update(&mut cx, |workspace, window, cx| {
            let root = workspace.room_root().unwrap();
            workspace
                .open_sheet(&root, parts[sheet].file(), window, cx)
                .unwrap();
        })
        .unwrap();
    wait(&mut cx, &mut others);
    capture(&mut cx, "sheet");
}

#[gpui_kit::test]
fn what_was_done_before_the_app_ended_is_sent_when_it_begins_again(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let office = Office::new();
    let ana = Seat::new(cx, &office, "Ana", Role::Edit);
    let bea = Seat::new(cx, &office, "Bea", Role::Edit);
    wait_same(cx, &[&ana, &bea], "the folio opens");
    let file = bea.file(cx);
    // The app ends before the room heard this.
    update(cx, bea.window, &bea.workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            assert!(editor.replace_source_range(0..0, "Last words\n", window, cx));
        });
    });
    update(cx, bea.window, &bea.workspace, |workspace, _, cx| {
        workspace.end_rooms(cx);
    });
    let Seat { window, _data, .. } = bea;
    cx.update_window(window, |_, window, _| window.remove_window())
        .unwrap();
    // A program writes meanwhile.
    assert_eq!(
        in_file(&file),
        "Last words\n# Agreement\n\nThe seller delivers.\n\nThe buyer pays.\n"
    );
    let words = in_file(&file).replace("pays", "pays twice");
    Folio::open(&file)
        .unwrap()
        .write_main_text(words.as_bytes())
        .unwrap();
    let (window, workspace) = open_workspace(cx, &_data.path().join("data"));
    let bea = Seat {
        window,
        workspace,
        _data,
    };
    update(cx, bea.window, &bea.workspace, |workspace, window, cx| {
        workspace.restore_session(window, cx);
        workspace.send_what_waits(window, cx);
    });
    let text = wait_same(cx, &[&ana, &bea], "it is sent");
    assert!(text.starts_with("Last words\n"), "{text}");
    assert!(text.contains("pays twice"), "{text}");
}

#[gpui_kit::test]
fn what_a_program_wrote_after_the_app_was_killed_is_taken(cx: &mut TestAppContext) {
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let from = entry.unwrap().path();
            let to = to.join(from.file_name().unwrap());
            match from.is_dir() {
                true => copy(&from, &to),
                false => drop(std::fs::copy(&from, &to).unwrap()),
            }
        }
    }
    cx.executor().allow_parking();
    let office = Office::new();
    let ana = Seat::new(cx, &office, "Ana", Role::Edit);
    let bea = Seat::new(cx, &office, "Bea", Role::Edit);
    wait_same(cx, &[&ana, &bea], "the folio opens");
    let file = bea.file(cx);
    // The room has this, and then the file.
    ana.write(cx, "The buyer pays.", "The buyer pays.\n\nThe bank waits.");
    wait(cx, &[&ana, &bea], "the file has it", |_| {
        in_file(&file).contains("bank waits")
    });
    bea.write(cx, "seller delivers", "seller delivers at once");
    wait(cx, &[&ana, &bea], "the file has this too", |_| {
        in_file(&file).contains("at once")
    });
    // What is on the disk is all that is left of her app.
    let data = tempfile::tempdir().unwrap();
    copy(bea._data.path(), data.path());
    cx.update_window(bea.window, |_, window, _| window.remove_window())
        .unwrap();
    let was = dunce::canonicalize(bea._data.path()).unwrap();
    let left = data.path().join(file.strip_prefix(was).unwrap());
    let words = in_file(&left).replace("bank waits", "bank waits a week");
    Folio::open(&left)
        .unwrap()
        .write_main_text(words.as_bytes())
        .unwrap();
    ana.write(cx, "The bank", "Meanwhile.\n\nThe bank");
    let (window, workspace) = open_workspace(cx, &data.path().join("data"));
    let bea = Seat {
        window,
        workspace,
        _data: data,
    };
    let link = office.link("Bea", Role::Edit);
    update(cx, bea.window, &bea.workspace, |workspace, window, cx| {
        workspace.restore_session(window, cx);
        workspace.join(link, window, cx);
    });
    wait(cx, &[&ana, &bea], "both have all", |cx| {
        let is_all = |text: String| text.contains("Meanwhile.\n\nThe bank waits a week.");
        ana.text(cx).is_some_and(is_all) && bea.text(cx) == ana.text(cx)
    });
    let text = ana.text(cx).unwrap();
    assert_eq!(
        text,
        "# Agreement\n\nThe seller delivers at once.\n\nThe buyer pays.\n\nMeanwhile.\n\nThe bank \
         waits a week.\n"
    );
}

#[gpui_kit::test]
fn parts_come_and_go_for_everybody_and_a_copy_is_free(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let office = Office::new();
    let ana = Seat::new(cx, &office, "Ana", Role::Edit);
    let bea = Seat::new(cx, &office, "Bea", Role::Edit);
    wait_same(cx, &[&ana, &bea], "the folio opens");
    let (own, theirs) = (ana.file(cx), bea.file(cx));
    let names = |path: &Path| -> Vec<String> {
        let folio = Folio::open(path).unwrap();
        folio
            .parts()
            .iter()
            .map(|part| part.name().to_owned())
            .collect()
    };
    let mut folio = Folio::open(&own).unwrap();
    let file = folio.add_document("Annex", b"Annex of Ana\n").unwrap();
    // After the other documents, as anywhere else.
    let all = names(&own);
    assert_eq!(all.len(), 4, "{all:?}");
    wait(cx, &[&ana, &bea], "the annex is there", |_| {
        names(&theirs) == all
    });
    // Bea has it in front, and it is deleted.
    update(cx, bea.window, &bea.workspace, |workspace, window, cx| {
        assert!(workspace.show_part(&theirs, &file, window, cx));
    });
    assert_eq!(bea.text(cx).as_deref(), Some("Annex of Ana\n"));
    let mut folio = Folio::open(&own).unwrap();
    let documents = folio.documents()[..1].to_vec();
    folio.write_documents(&documents, &[], None).unwrap();
    wait(cx, &[&ana, &bea], "it is gone", |cx| {
        names(&theirs) == ["Agreement", "Pitch", "Prices"]
            && bea
                .text(cx)
                .is_some_and(|text| text.starts_with("# Agreement"))
    });
    // A copy is not in the room.
    let copy = office.folder.path().join("Copy.folio");
    update(cx, ana.window, &ana.workspace, |workspace, window, cx| {
        assert!(workspace.save_room_copy(&own, &copy, window, cx));
    });
    ana.write(cx, "pays", "pays more");
    let text = wait_same(cx, &[&ana, &bea], "it goes on");
    assert!(text.contains("pays more"));
    assert!(!in_file(&copy).contains("pays more"));
}

#[gpui_kit::test]
fn fields_and_pictures_are_everybodys(cx: &mut TestAppContext) {
    use folio_editor::command::Paste;
    use gpui_kit::{ClipboardItem, Image, ImageFormat};

    cx.executor().allow_parking();
    let office = Office::new();
    let ana = Seat::new(cx, &office, "Ana", Role::Edit);
    let bea = Seat::new(cx, &office, "Bea", Role::Edit);
    wait_same(cx, &[&ana, &bea], "the folio opens");
    let fields = |seat: &Seat, cx: &TestAppContext| {
        cx.read(|cx| {
            let tab = seat.workspace.read(cx).tabs.active().unwrap();
            tab.read(cx)
                .editor
                .read(cx)
                .package_fields()
                .cloned()
                .unwrap()
        })
    };
    // Both set one at the same time.
    for (seat, name, value) in [(&ana, "deal.buyer", "Acme"), (&bea, "deal.price", "100")] {
        let mut all = (*fields(seat, cx)).clone();
        all.set(name, value).unwrap();
        update(cx, seat.window, &seat.workspace, |workspace, _, cx| {
            let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
            editor.update(cx, |editor, cx| {
                editor.set_package_fields(Some(std::sync::Arc::new(all)), cx)
            });
        });
    }
    let files = [ana.file(cx), bea.file(cx)];
    wait(cx, &[&ana, &bea], "both have both", |cx| {
        let is_right = |fields: &folio_format::Fields| {
            fields.value("deal.buyer") == Some("Acme") && fields.value("deal.price") == Some("100")
        };
        is_right(&fields(&ana, cx))
            && is_right(&fields(&bea, cx))
            && files
                .iter()
                .all(|file| is_right(Folio::open(file).unwrap().fields().unwrap()))
    });
    // A picture comes with its bytes.
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(40, 30)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(
        ImageFormat::Png,
        png.into_inner(),
    )));
    update(cx, ana.window, &ana.workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.read(cx).focus_handle(cx).focus(window, cx);
    });
    cx.dispatch_action(ana.window, Paste);
    wait(cx, &[&ana, &bea], "the picture is there", |cx| {
        bea.text(cx).is_some_and(|text| text.contains("assets/"))
    });
    let assets = |path: &Path| -> Vec<(String, Vec<u8>)> {
        let entries = Container::read(&std::fs::read(path).unwrap()).unwrap();
        entries
            .iter()
            .filter(|(name, _)| name.starts_with("assets/"))
            .filter_map(|(name, entry)| match entry {
                folio_package::Entry::File(bytes) => Some((name.to_string(), bytes.to_vec())),
                folio_package::Entry::Directory => None,
            })
            .collect()
    };
    wait(cx, &[&ana, &bea], "both files have it", |_| {
        let own = assets(&files[0]);
        own.len() == 1 && own == assets(&files[1])
    });
    let text = wait_same(cx, &[&ana, &bea], "and the words");
    assert!(text.contains(&assets(&files[0])[0].0), "{text}");
}

fn wait_same_sheet(cx: &mut TestAppContext, seats: &[&Seat], what: &str) -> String {
    wait(cx, seats, what, |cx| {
        let texts: Vec<_> = seats.iter().map(|seat| seat.sheet_text(cx)).collect();
        texts.windows(2).all(|two| two[0] == two[1]) && seats.iter().all(|seat| seat.is_saved(cx))
    });
    seats[0].sheet_text(cx)
}

#[gpui_kit::test]
fn two_people_work_in_one_sheet(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let office = Office::new();
    let ana = Seat::new(cx, &office, "Ana", Role::Edit);
    let bea = Seat::new(cx, &office, "Bea", Role::Edit);
    let both = [&ana, &bea];
    wait_same(cx, &both, "the folio opens");
    ana.show_sheet(cx);
    bea.show_sheet(cx);
    wait_same_sheet(cx, &both, "the sheet opens");
    ana.begin(cx, (1, 2), "20");
    ana.enter(cx);
    bea.begin(cx, (3, 2), "30");
    bea.enter(cx);
    let text = wait_same_sheet(cx, &both, "both have both");
    assert!(text.contains("| Price | 20\n"), "{text}");
    assert!(text.contains("| Third | 30\n"), "{text}");
    // Bea is writing in a cell when a row comes in above it.
    bea.begin(cx, (4, 2), "44");
    let view = ana.sheets(cx);
    update(cx, ana.window, &ana.workspace, |_, _, cx| {
        view.update(cx, |view, cx| {
            let id = view.book.doc().tabs[0].sections().next().unwrap().id;
            let done = view.edit("step-insert-rows", cx, |book| book.insert_rows(id, 1, 1));
            assert!(done.is_some());
        });
    });
    wait_same_sheet(cx, &both, "the row is there");
    bea.enter(cx);
    let text = wait_same_sheet(cx, &both, "what she wrote is in its row");
    assert!(text.contains("| Fourth | 44\n"), "{text}");
    // Each undoes what is theirs.
    cx.dispatch_action(ana.window, commands::Undo);
    cx.dispatch_action(ana.window, commands::Undo);
    let text = wait_same_sheet(cx, &both, "undone");
    assert!(text.contains("| Price | 12\n"), "{text}");
    assert!(text.contains("| Third | 30\n"), "{text}");
    assert!(text.contains("| Fourth | 44\n"), "{text}");
    // Nothing waits to be saved, and the file follows.
    for seat in both {
        let file = seat.file(cx);
        wait(cx, &both, "the file follows", |_| {
            Package::open(&file).unwrap().tabs[0].text == text
        });
        cx.read(|cx| {
            let workspace = seat.workspace.read(cx);
            assert!(!workspace.active_book().unwrap().is_dirty(cx));
        });
    }
}

#[gpui_kit::test]
fn who_only_reads_changes_no_sheet(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let office = Office::new();
    let ana = Seat::new(cx, &office, "Ana", Role::Edit);
    let bea = Seat::new(cx, &office, "Bea", Role::View);
    let both = [&ana, &bea];
    wait_same(cx, &both, "the folio opens");
    ana.show_sheet(cx);
    bea.show_sheet(cx);
    let text = wait_same_sheet(cx, &both, "the sheet opens");
    bea.begin(cx, (1, 2), "99");
    bea.enter(cx);
    cx.simulate_keystrokes(bea.window, "delete");
    assert_eq!(bea.sheet_text(cx), text);
    ana.begin(cx, (1, 2), "20");
    ana.enter(cx);
    let text = wait_same_sheet(cx, &both, "what Ana wrote");
    assert!(text.contains("| Price | 20\n"), "{text}");
    // Who only comments does that, and nothing else.
    let eva = Seat::new(cx, &office, "Eva", Role::Comment);
    let all = [&ana, &bea, &eva];
    wait_same(cx, &[&eva], "the folio opens");
    eva.show_sheet(cx);
    wait_same_sheet(cx, &all, "the sheet opens");
    eva.begin(cx, (1, 2), "99");
    eva.enter(cx);
    let view = eva.sheets(cx);
    update(cx, eva.window, &eva.workspace, |_, _, cx| {
        view.update(cx, |view, cx| {
            let id = view.book.doc().tabs[0].sections().next().unwrap().id;
            let why = sheet_format::Comment {
                id: "one".into(),
                author: "Eva".into(),
                created: "2026-12-25T10:00:00Z".into(),
                text: "Why?".into(),
            };
            let about = About::Cells(id, Cells::cell(1, 2));
            let done = view.edit("step-comment", cx, |book| book.add_thread(about, why));
            assert!(done.is_some());
            let done = view.edit("step-insert-rows", cx, |book| book.insert_rows(id, 1, 1));
            assert!(done.is_none());
        });
    });
    wait(cx, &all, "her comment", |cx| {
        all.iter().all(|seat| {
            let view = seat.sheets(cx);
            cx.read(|cx| view.read(cx).book.doc().tabs[0].threads.len() == 1)
        })
    });
    assert_eq!(wait_same_sheet(cx, &all, "and nothing else"), text);
    // Ana deletes the sheet that everybody has in front.
    let root = ana.file(cx);
    update(cx, ana.window, &ana.workspace, |workspace, window, cx| {
        let keep = |_: &str, _: &[u8]| Ok(());
        assert!(workspace.delete_sheet(&root, "Prices.fsheet", keep, window, cx));
    });
    wait(cx, &all, "it is gone", |cx| {
        all.iter().all(|seat| {
            let file = seat.file(cx);
            let is_closed = cx.read(|cx| seat.workspace.read(cx).active_book().is_none());
            is_closed && Package::open(&file).unwrap().tabs.is_empty()
        })
    });
}

/// An assistant writes in the file of the folio again and again, while people write.
#[gpui_kit::test]
fn what_a_program_wrote_right_before_the_app_ends_is_everybodys(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let office = Office::new();
    let ana = Seat::new(cx, &office, "Ana", Role::Edit);
    let bea = Seat::new(cx, &office, "Bea", Role::Edit);
    wait_same(cx, &[&ana, &bea], "the folio opens");
    let file = bea.file(cx);
    let words = in_file(&file).replace("The buyer", "Today the buyer");
    Folio::open(&file)
        .unwrap()
        .write_main_text(words.as_bytes())
        .unwrap();
    // The app goes on for as long as the room does not have it.
    cx.update_window(bea.window, |_, window, cx| {
        let workspace = bea.workspace.clone();
        workspace.update(cx, |workspace, cx| workspace.may_leave_rooms(window, cx));
    })
    .unwrap();
    let text = wait_same(cx, &[&ana, &bea], "ana has it");
    assert!(text.contains("Today the buyer"), "{text}");
}

#[gpui_kit::test]
fn what_programs_write_is_never_lost(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let office = Office::new();
    let ana = Seat::new(cx, &office, "Ana", Role::Edit);
    let bea = Seat::new(cx, &office, "Bea", Role::Edit);
    wait_same(cx, &[&ana, &bea], "the folio opens");
    let writes = |name: &'static str, file: PathBuf| {
        std::thread::spawn(move || {
            for round in 0..15 {
                let line = format!("{name} said {round}\n");
                loop {
                    let done = Folio::open(&file).and_then(|mut folio| {
                        let main = folio.documents()[0].file().to_owned();
                        let text = folio.document_text(&main)? + &line;
                        folio.write_main_text(text.as_bytes())
                    });
                    if done.is_ok() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                std::thread::sleep(Duration::from_millis(round * 7 % 40));
            }
        })
    };
    let programs = [writes("Ana", ana.file(cx)), writes("Bea", bea.file(cx))];
    let mut typed = 0;
    while !programs.iter().all(|one| one.is_finished()) || typed < 15 {
        if typed < 15 {
            ana.write(cx, "The buyer", &format!("typed {typed}\n\nThe buyer"));
            typed += 1;
        }
        ana.poll(cx);
        bea.poll(cx);
    }
    for one in programs {
        one.join().unwrap();
    }
    let has_once = |text: &str, line: &str| text.lines().filter(|one| *one == line).count() == 1;
    let is_all = |text: &str| {
        (0..15).all(|round| {
            has_once(text, &format!("Ana said {round}"))
                && has_once(text, &format!("Bea said {round}"))
                && has_once(text, &format!("typed {round}"))
        })
    };
    wait(cx, &[&ana, &bea], "all is there", |cx| {
        let (one, other) = (ana.text(cx), bea.text(cx));
        one == other && one.is_some_and(|text| is_all(&text))
    });
}

#[gpui_kit::test]
fn a_field_gets_another_name_for_everybody(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let office = Office::new();
    let ana = Seat::new(cx, &office, "Ana", Role::Edit);
    let bea = Seat::new(cx, &office, "Bea", Role::Edit);
    wait_same(cx, &[&ana, &bea], "the folio opens");
    ana.write(cx, "The buyer", "{{deal.buyer}}");
    update(cx, ana.window, &ana.workspace, |workspace, _, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            let mut all = (*editor.package_fields().cloned().unwrap()).clone();
            all.set("deal.buyer", "Acme").unwrap();
            editor.set_package_fields(Some(std::sync::Arc::new(all)), cx);
        });
    });
    wait_same(cx, &[&ana, &bea], "both have the field");
    // The file does not have this yet.
    ana.write(cx, "pays", "pays at once");
    update(cx, ana.window, &ana.workspace, |workspace, window, cx| {
        workspace
            .rename_field_in_front("deal.buyer", "deal.client", window, cx)
            .unwrap();
    });
    let text = wait_same(cx, &[&ana, &bea], "it has another name");
    assert!(text.contains("\n{{deal.client}} pays at once.\n"), "{text}");
}

/// Three people do everything in no order in one part. All have the same whenever they stop, in the
/// window and in the file.
#[ignore = "people who work for a long time"]
#[gpui_kit::test]
fn three_as_users(cx: &mut TestAppContext) {
    use super::as_a_user::{Dice, User, Work, numbers};
    cx.executor().allow_parking();
    let steps = numbers("USER_STEPS", 0..200).end;
    for seed in numbers("USER_SEEDS", 0..3) {
        let (work, kind) = [
            (Work::Text, PartKind::Document),
            (Work::Slides, PartKind::Slides),
            (Work::Sheet, PartKind::Sheet),
        ][(seed % 3) as usize];
        let office = Office::new();
        let seats = ["Ana", "Bea", "Cid"].map(|name| Seat::new(cx, &office, name, Role::Edit));
        let all = seats.each_ref();
        wait_same(cx, &all, "the folio opens");
        let folio = Folio::open(&seats[0].file(cx)).unwrap();
        let part = folio.parts().iter().find(|part| part.kind() == kind);
        let file = part.unwrap().file().to_owned();
        let back = |seat: &Seat, user: &User, cx: &mut TestAppContext| {
            let root = seat.file(cx);
            update(cx, seat.window, &seat.workspace, |workspace, window, cx| {
                workspace.show_part(&root, &file, window, cx)
            });
            user.draw(cx);
            user.to_the_text(cx);
        };
        let mut users = Vec::new();
        for (index, seat) in seats.iter().enumerate() {
            let user = User {
                work,
                window: seat.window,
                workspace: seat.workspace.clone(),
                dice: Dice(seed * 100 + index as u64),
                done: Vec::new(),
            };
            back(seat, &user, cx);
            users.push(user);
        }
        let mut dice = Dice(seed);
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            for step in 0..steps {
                let who = dice.roll(3);
                users[who].step(cx);
                let is_there = work == Work::Slides
                    && cx.read(|cx| {
                        let view = users[who].workspace.read(cx).tabs.active();
                        let shown = view.and_then(|view| view.read(cx).document_file());
                        shown.as_deref() == Some(&*file)
                    });
                if !is_there {
                    back(&seats[who], &users[who], cx);
                }
                if dice.roll(2) == 0 {
                    seats[dice.roll(3)].poll(cx);
                }
                if step % 40 != 39 {
                    continue;
                }
                for (seat, user) in seats.iter().zip(&users) {
                    back(seat, user, cx);
                }
                wait(cx, &all, "all have the same", |cx| {
                    if !seats.iter().all(|seat| seat.is_saved(cx)) {
                        return false;
                    }
                    if work == Work::Sheet {
                        // The looks of cells can be spelled in several ways.
                        let sums = seats.iter().flat_map(|seat| {
                            let shown = seat.sheets(cx).read_with(cx, |view, _| view.book.check());
                            let package = Package::open(&seat.file(cx)).unwrap();
                            [shown, Book::open_package(&package).check()]
                        });
                        let sums: Vec<u64> = sums.collect();
                        return sums.iter().all(|sum| *sum == sums[0]);
                    }
                    let there = users[0].bytes(cx);
                    users.iter().all(|user| user.bytes(cx) == there)
                        && seats
                            .iter()
                            .all(|seat| folio_entry(&seat.file(cx), &file) == there)
                });
            }
        }));
        if caught.is_err() {
            for (index, user) in users.iter().enumerate() {
                let last = user.done.len().saturating_sub(15);
                println!("SEED {seed} {file} user {index}: {:?}", &user.done[last..]);
                println!("--- has\n{}", String::from_utf8_lossy(&user.bytes(cx)));
                let saved = folio_entry(&seats[index].file(cx), &file);
                println!("--- file\n{}", String::from_utf8_lossy(&saved));
            }
            std::process::exit(1);
        }
        println!(
            "seed {seed} {file} fine, {} bytes",
            users[0].bytes(cx).len()
        );
    }
}
