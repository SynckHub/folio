use std::{
    fs,
    path::{Path, PathBuf},
};

use folio_merge::Side;
use folio_package::{Container, Entries, Entry, FolioDocument, PartKind};
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};
use sha2::{Digest, Sha256};

use crate::{commands::Command, file_review::FileReview, l10n::tr, workspace::Workspace};

use super::{open_workspace, update};

const AGREEMENT: &str = "\
# Agreement

The Buyer pays the price.
The Seller delivers.
The law of England applies.
";
const ANNEX: &str = "First\n\nSecond\n";
const SHEET: &str = "\
::: grid Plan {rows=3 columns=2}
| Rent | 10
| Food | 20
| Total | =SUM(B1:B2)
:::
";
const SLIDES: &str = "\
::: slide
# Offer
[text] {at=1,1 box=4x2}
  Our price
:::
";

fn folio() -> Entries {
    let mut entries = Entries::new();
    Container::add_document(&mut entries, "Agreement", AGREEMENT.as_bytes()).unwrap();
    Container::add_document(&mut entries, "Annex", ANNEX.as_bytes()).unwrap();
    Container::add_slides(&mut entries, "Deck", SLIDES.as_bytes()).unwrap();
    let id = "000000000000000000000000000000aa".to_owned();
    let sheet = FolioDocument::part(id, "Model.fsheet".into()).unwrap();
    Container::put_parts(&mut entries, PartKind::Sheet, &[sheet]).unwrap();
    Container::insert(&mut entries, "Model.fsheet", SHEET.as_bytes()).unwrap();
    entries
}

fn text(entries: &Entries, file: &str) -> String {
    match &entries[file] {
        Entry::File(bytes) => String::from_utf8(bytes.to_vec()).unwrap(),
        Entry::Directory => unreachable!(),
    }
}

fn with(mut entries: Entries, file: &str, old: &str, new: &str) -> Entries {
    let was = text(&entries, file);
    assert!(was.contains(old), "{old} is not in {was}");
    let now = was.replacen(old, new, 1);
    Container::insert(&mut entries, file, now.as_bytes()).unwrap();
    entries
}

/// A folder as a program that keeps versions makes it.
fn request(folder: &Path, extension: &str, files: [&[u8]; 3]) -> PathBuf {
    fs::create_dir_all(folder).unwrap();
    for (name, bytes) in ["base", "mine", "theirs"].iter().zip(files) {
        fs::write(folder.join(format!("{name}.{extension}")), bytes).unwrap();
    }
    let path = folder.join("review.folioreview");
    let request = format!(
        r#"{{"version":1,"title":"Fees.{extension}","by":"Ana","base":"base.{extension}","mine":"mine.{extension}","theirs":"theirs.{extension}"}}"#
    );
    fs::write(&path, request).unwrap();
    path
}

/// Both changed who delivers, the food and nothing else.
fn both() -> [Entries; 3] {
    let base = folio();
    let mine = with(
        base.clone(),
        "Agreement.fdoc",
        "Seller delivers",
        "Seller sends",
    );
    let mine = with(mine, "Agreement.fdoc", "of England", "of Wales");
    let mine = with(mine, "Model.fsheet", "| Food | 20", "| Food | 21");
    let theirs = with(
        base.clone(),
        "Agreement.fdoc",
        "Seller delivers",
        "Seller ships",
    );
    let theirs = with(theirs, "Agreement.fdoc", "the price", "the whole price");
    let theirs = with(theirs, "Annex.fdoc", "Second", "Third");
    let theirs = with(theirs, "Model.fsheet", "| Food | 20", "| Food | 22");
    let theirs = with(theirs, "Model.fsheet", "| Rent | 10", "| Rent | 11");
    let theirs = with(theirs, "Deck.fslides", "Our price", "Our best price");
    [base, mine, theirs]
}

fn bytes(entries: &Entries) -> Vec<u8> {
    Container::to_bytes(entries).unwrap()
}

struct Desk {
    window: AnyWindowHandle,
    workspace: Entity<Workspace>,
}

impl Desk {
    fn open(cx: &mut TestAppContext, data: &Path, request: &Path) -> Self {
        let (window, workspace) = open_workspace(cx, data);
        let desk = Self { window, workspace };
        let request = request.to_owned();
        desk.act(cx, |workspace, window, cx| {
            workspace.open_path(request, window, cx)
        });
        desk
    }

    fn act(
        &self,
        cx: &mut TestAppContext,
        act: impl FnOnce(&mut Workspace, &mut gpui_kit::Window, &mut gpui_kit::Context<Workspace>),
    ) {
        update(cx, self.window, &self.workspace, act);
        cx.run_until_parked();
        // It is drawn as it is now.
        update(cx, self.window, &self.workspace, |_, window, _| {
            window.refresh()
        });
        cx.run_until_parked();
    }

    fn run(&self, cx: &mut TestAppContext, command: Command) {
        self.act(cx, |workspace, window, cx| {
            workspace.run_review(command, window, cx)
        });
    }

    /// The clashes and the other changes that nobody decided about.
    fn left(&self, cx: &mut TestAppContext) -> (usize, usize) {
        self.workspace.read_with(cx, |workspace, cx| {
            let review = workspace.active_file_review(cx).expect("a review");
            let left = workspace.left_in_file_review(review, cx);
            (left.clashes, left.others)
        })
    }

    fn choose(&self, cx: &mut TestAppContext, place: &str, side: Side) {
        let place = place.to_owned();
        self.act(cx, |workspace, window, cx| {
            let review = workspace.active_file_review(cx).unwrap();
            let id = FileReview::item_at(review, &place);
            let root = review.root().to_owned();
            workspace.choose_in_file_review(&root, &[(id, Some(side))], window, cx);
        });
    }

    fn status(&self, cx: &mut TestAppContext) -> String {
        let status = self
            .workspace
            .read_with(cx, |workspace, _| workspace.status.clone());
        status.unwrap_or_default().to_string()
    }

    #[track_caller]
    fn front(&self, cx: &mut TestAppContext) -> String {
        self.workspace.read_with(cx, |workspace, cx| {
            let tab = workspace.tabs.active().expect("a document");
            tab.read(cx).editor.read(cx).snapshot().text()
        })
    }
}

fn working(folder: &Path) -> Entries {
    let path = folder.join("working/Fees.folio");
    Container::read(&fs::read(path).unwrap()).unwrap()
}

/// What the program that asked gets, checked as it checks it.
fn result(folder: &Path, extension: &str) -> Vec<u8> {
    let finished = fs::read(folder.join("finished.json")).unwrap();
    let finished: serde_json::Value = serde_json::from_slice(&finished).unwrap();
    assert_eq!(finished["version"], 1);
    assert_eq!(finished["result"], format!("result.{extension}"));
    let bytes = fs::read(folder.join(format!("result.{extension}"))).unwrap();
    let hash: String = Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(finished["sha256"], hash);
    bytes
}

#[gpui_kit::test]
fn a_folio_that_both_changed_is_reviewed_and_finished(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("one");
    let files = both();
    let inputs = files.each_ref().map(bytes);
    let path = request(&folder, "folio", inputs.each_ref().map(|file| &file[..]));
    let desk = Desk::open(cx, &temp.path().join("data"), &path);

    // It begins at the clash in the text, which shows theirs in place of mine, and stays there
    // when somebody finishes too early.
    desk.act(cx, |workspace, window, cx| {
        workspace.finish_file_review(window, cx)
    });
    let front = desk.front(cx);
    assert!(front.contains("The Seller ships.\nThe law of Wales"));
    assert_eq!(desk.left(cx), (2, 4));
    desk.workspace.read_with(cx, |workspace, cx| {
        let view = workspace.tabs.active().unwrap().read(cx);
        let review = view.review.as_ref().unwrap();
        let item = &review.items[review.current];
        assert!(item.is_clash);
        assert_eq!(item.before.as_deref(), Some("sends"));
        assert_eq!(item.after.as_deref(), Some("ships"));
    });
    // Nobody finishes before the clashes are decided.
    assert!(!folder.join("finished.json").exists());
    assert!(!cx.has_pending_prompt());

    // The clash in the text is rejected, and what stands beside it is accepted.
    desk.run(cx, Command::RejectChange);
    assert!(desk.front(cx).contains("The Seller sends."));
    assert_eq!(desk.left(cx), (1, 4));
    desk.act(cx, |workspace, window, cx| {
        let tab = workspace.tabs.active().unwrap().clone();
        tab.update(cx, |view, cx| view.select_review(0, window, cx));
        workspace.run_review(Command::AcceptChange, window, cx);
    });
    assert_eq!(desk.left(cx), (1, 3));

    // The person writes there too, and it stays when a cell is decided.
    desk.act(cx, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            assert!(editor.replace_source_range(0..11, "# Contract", window, cx));
        });
    });
    desk.choose(cx, "Plan!B2", Side::Mine);
    assert_eq!(desk.left(cx).0, 0);
    let now = working(&folder);
    assert!(text(&now, "Model.fsheet").contains("| Rent | 11\n| Food | 21"));
    assert!(text(&now, "Agreement.fdoc").starts_with("# Contract\n"));
    desk.choose(cx, "Slide 1, text", Side::Mine);
    assert!(text(&working(&folder), "Deck.fslides").contains("Our price"));

    // Closed and opened again, all is as it was left.
    let left = desk.left(cx);
    desk.act(cx, |workspace, window, cx| {
        for tab in workspace.tabs.entries().to_vec() {
            workspace.close_tab(tab.entity_id(), window, cx);
        }
        let books: Vec<_> = workspace.books.iter().map(|book| book.id()).collect();
        for book in books {
            workspace.close_tab(book, window, cx);
        }
    });
    assert!(!cx.has_pending_prompt());
    let desk = Desk::open(cx, &temp.path().join("other"), &path);
    assert_eq!(desk.left(cx), left);

    // What is not decided stays, and the person is told how much that is.
    desk.act(cx, |workspace, window, cx| {
        workspace.finish_file_review(window, cx)
    });
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer(&tr("file-review-finish"));
    cx.run_until_parked();
    let end = Container::read(&result(&folder, "folio")).unwrap();
    assert_eq!(
        text(&end, "Agreement.fdoc"),
        "# Contract\n\nThe Buyer pays the whole price.\nThe Seller sends.\nThe law of Wales applies.\n"
    );
    assert_eq!(text(&end, "Annex.fdoc"), "First\n\nThird\n");
    assert!(text(&end, "Model.fsheet").contains("| Rent | 11\n| Food | 21"));
    assert_eq!(text(&end, "Deck.fslides"), SLIDES);
    // Its tabs are closed, and the three files are as they were.
    desk.workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.parts().count(), 0);
        assert!(workspace.file_reviews.is_empty());
    });
    for (name, bytes) in ["base", "mine", "theirs"].iter().zip(&inputs) {
        assert_eq!(
            &fs::read(folder.join(format!("{name}.folio"))).unwrap(),
            bytes
        );
    }
    desk.act(cx, |workspace, window, cx| {
        workspace.open_path(path, window, cx)
    });
    assert_eq!(desk.status(cx), tr("file-review-is-finished").to_string());
    // Folio's own copy is no document of the person, also when the review is over.
    let copy = folder.join("working/Fees.folio");
    desk.act(cx, |workspace, window, cx| {
        workspace.open_path(copy, window, cx)
    });
    desk.workspace.read_with(cx, |workspace, cx| {
        assert!(workspace.parts().count() > 0);
        let recent = cx.global::<crate::preferences::Recent>();
        assert!(recent.documents.is_empty(), "{:?}", recent.documents);
    });
}

#[gpui_kit::test]
fn who_rejects_all_has_their_own_file(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(crate::language::Known(["en-US".to_owned()].into())));
    let temp = tempfile::tempdir().unwrap();
    let files = both().each_ref().map(bytes);
    for (name, command, side) in [
        ("rejected", Command::RejectAllChanges, 1),
        ("accepted", Command::AcceptAllChanges, 2),
    ] {
        let folder = temp.path().join(name);
        let path = request(&folder, "folio", files.each_ref().map(|file| &file[..]));
        let desk = Desk::open(cx, &temp.path().join(format!("data-{name}")), &path);
        desk.run(cx, command);
        assert_eq!(desk.left(cx), (0, 0), "{name}");
        desk.act(cx, |workspace, window, cx| {
            workspace.finish_file_review(window, cx)
        });
        assert!(!cx.has_pending_prompt());
        let end = result(&folder, "folio");
        if side == 1 {
            assert_eq!(end, files[1]);
            continue;
        }
        let end = Container::read(&end).unwrap();
        let theirs = Container::read(&files[2]).unwrap();
        for file in ["Annex.fdoc", "Deck.fslides"] {
            assert_eq!(text(&end, file), text(&theirs, file));
        }
        assert!(text(&end, "Model.fsheet").contains("| Rent | 11\n| Food | 22"));
        assert_eq!(
            text(&end, "Agreement.fdoc"),
            "# Agreement\n\nThe Buyer pays the whole price.\nThe Seller ships.\nThe law of Wales applies.\n"
        );
    }
}

/// A document by itself, with the line endings of Windows. Nobody waits for the second one.
#[gpui_kit::test]
fn a_file_of_one_part_keeps_its_kind(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let base = "One\r\nTwo\r\nThree\r\n";
    let mine = base.replace("One", "First");
    let theirs = base.replace("Three", "Third");
    let files = [base.as_bytes(), mine.as_bytes(), theirs.as_bytes()];
    let folder = temp.path().join("one");
    let path = request(&folder, "fdoc", files);
    let desk = Desk::open(cx, &temp.path().join("data"), &path);
    assert_eq!(desk.left(cx), (0, 1));
    desk.run(cx, Command::AcceptChange);
    desk.act(cx, |workspace, window, cx| {
        workspace.finish_file_review(window, cx)
    });
    assert_eq!(result(&folder, "fdoc"), b"First\r\nTwo\r\nThird\r\n");

    let folder = temp.path().join("two");
    let path = request(&folder, "fdoc", files);
    desk.act(cx, |workspace, window, cx| {
        workspace.open_path(path, window, cx)
    });
    assert_eq!(desk.left(cx), (0, 1));
    fs::remove_file(folder.join("review.folioreview")).unwrap();
    desk.act(cx, |workspace, window, cx| {
        workspace.finish_file_review(window, cx)
    });
    assert_eq!(desk.status(cx), tr("file-review-ended").to_string());
    assert!(!folder.join("finished.json").exists());
    assert!(!folder.join("result.fdoc").exists());
    desk.workspace
        .read_with(cx, |workspace, _| assert_eq!(workspace.parts().count(), 0));
}

#[gpui_kit::test]
fn a_request_reads_only_its_own_files(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &temp.path().join("data"));
    let desk = Desk { window, workspace };
    fs::write(temp.path().join("secret.fdoc"), "Secret\n").unwrap();
    for (index, (from, to)) in [
        ("\"mine.fdoc\"", "\"../secret.fdoc\""),
        ("\"mine.fdoc\"", "\"mine.fsheet\""),
        ("\"mine.fdoc\"", "\"nothing.fdoc\""),
        ("\"version\":1", "\"version\":2"),
    ]
    .iter()
    .enumerate()
    {
        let folder = temp.path().join(index.to_string());
        let path = request(&folder, "fdoc", [b"One\n", b"Two\n", b"Three\n"]);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(from));
        fs::write(&path, text.replacen(from, to, 1)).unwrap();
        desk.act(cx, |workspace, window, cx| {
            workspace.open_path(path, window, cx)
        });
        assert!(!desk.status(cx).is_empty(), "{to}");
        assert!(!folder.join("working").exists(), "{to}");
        desk.workspace
            .read_with(cx, |workspace, _| assert_eq!(workspace.parts().count(), 0));
    }
    assert_eq!(desk.status(cx), tr("file-review-newer").to_string());
}

/// The version that can read the request is installed over the one that runs.
#[gpui_kit::test]
fn a_review_for_the_installed_version_opens_after_a_restart(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let path = request(
        &temp.path().join("one"),
        "fdoc",
        [b"One\n", b"Two\n", b"Three\n"],
    );
    let now = fs::read_to_string(&path).unwrap();
    fs::write(&path, now.replacen("\"version\":1", "\"version\":2", 1)).unwrap();
    let (window, workspace) = open_workspace(cx, &data);
    let desk = Desk { window, workspace };
    let launched = std::rc::Rc::new(std::cell::Cell::new(false));
    desk.act(cx, |workspace, window, cx| {
        workspace.restore_session(window, cx);
        workspace.update = Some(crate::restart::Update::at(std::env::current_exe().unwrap()));
        let launched = launched.clone();
        workspace.restart_mock = Some(Box::new(move || launched.set(true)));
        workspace.open_path(path.clone(), window, cx);
    });
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer(&tr("file-review-restart-now"));
    cx.run_until_parked();
    assert!(launched.get());

    // The next version knows it, and opens it only once.
    fs::write(&path, now).unwrap();
    let (window, workspace) = open_workspace(cx, &data);
    let desk = Desk { window, workspace };
    desk.act(cx, |workspace, window, cx| {
        workspace.restore_session(window, cx);
    });
    assert_eq!(desk.left(cx), (1, 0));
    desk.act(cx, |workspace, _, cx| {
        shell::session::checkpoint(workspace, true, cx);
    });
    let session = fs::read_to_string(data.join("session.json")).unwrap();
    assert!(!session.contains("folioreview"));
}

/// Finishing waits for the clashes, so each has to be marked in the text.
#[test]
fn every_clash_is_marked_in_the_text() {
    use folio_merge::{Kind, Review};
    use std::collections::BTreeMap;

    let mut seed = 7_u64;
    let mut any = move |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        usize::try_from(seed % below as u64).unwrap()
    };
    let words = [
        "price",
        "pays",
        "**Buyer**",
        "of",
        "whole",
        "Seller",
        "ships",
    ];
    let base = [
        "# Agreement",
        "",
        "The Buyer pays the price.",
        "- One point",
        "The end.",
    ];
    let mut found = 0;
    for _ in 0..3000 {
        let mut changed = || {
            let mut lines: Vec<String> = base.map(str::to_owned).to_vec();
            for _ in 0..=any(3) {
                let at = any(lines.len());
                match any(5) {
                    0 if lines.len() > 1 => _ = lines.remove(at),
                    1 => lines.insert(at, words[any(words.len())].to_owned()),
                    2 => lines[at].push_str(words[any(words.len())]),
                    _ => {
                        let spaces: Vec<_> =
                            lines[at].match_indices(' ').map(|(at, _)| at).collect();
                        let to = if spaces.is_empty() {
                            0
                        } else {
                            spaces[any(spaces.len())]
                        };
                        lines[at].insert_str(to, &format!(" {}", words[any(words.len())]));
                    }
                }
            }
            lines.join("\n") + "\n"
        };
        let (mine, theirs) = (changed(), changed());
        let base = base.join("\n") + "\n";
        let review = Review::open(
            Kind::Document,
            base.as_bytes(),
            mine.as_bytes(),
            theirs.as_bytes(),
        );
        let now = review.unwrap().resolve(&BTreeMap::new()).unwrap();
        let (_, before) = now.before.first_key_value().unwrap();
        let live = text(&now.entries, "Document.fdoc");
        for line in &now.lines {
            // A line that came out as mine has it leaves nothing to decide.
            let count = |text: &str, line: &Option<String>| {
                let line = line.as_deref().unwrap_or_default();
                text.lines().filter(|there| *there == line).count()
            };
            let is_as_mine = match &line.mine {
                Some(_) => count(&live, &line.mine) >= count(before, &line.mine),
                None => count(&live, &line.theirs) <= count(before, &line.theirs),
            };
            if is_as_mine {
                continue;
            }
            found += 1;
            let clash = [line.mine.clone(), line.theirs.clone()];
            let left = crate::review::undecided(before, &live, &[], std::slice::from_ref(&clash));
            assert!(
                left.iter().any(|(_, is_clash)| *is_clash),
                "{clash:?}\n--- base\n{base}--- mine\n{mine}--- theirs\n{theirs}--- live\n{live}"
            );
        }
    }
    assert!(found > 300, "{found}");
}

#[gpui_kit::test]
fn an_open_review_is_there_again_when_the_app_starts(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let (folder, data) = (temp.path().join("one"), temp.path().join("data"));
    let files = both().map(|entries| bytes(&entries));
    let path = request(&folder, "folio", files.each_ref().map(|file| &file[..]));
    let (window, workspace) = open_workspace(cx, &data);
    let desk = Desk { window, workspace };
    desk.act(cx, |workspace, window, cx| {
        workspace.restore_session(window, cx);
        workspace.open_path(path, window, cx);
    });
    desk.run(cx, Command::RejectChange);
    let left = desk.left(cx);
    desk.act(cx, |workspace, _, cx| {
        shell::session::checkpoint(workspace, true, cx);
    });
    let Desk { window, .. } = desk;
    cx.update_window(window, |_, window, _| window.remove_window())
        .unwrap();
    let (window, workspace) = open_workspace(cx, &data);
    let desk = Desk { window, workspace };
    desk.act(cx, |workspace, window, cx| {
        workspace.restore_session(window, cx)
    });
    assert_eq!(desk.left(cx), left);
    assert!(desk.front(cx).contains("The Seller sends."));
}

/// `FOLIO_REVIEW=review.folioreview FOLIO_REVIEW_PICTURES=folder cargo test -p folio pictures_of_a_review -- --ignored`
#[cfg(all(target_os = "macos", debug_assertions))]
#[::core::prelude::v1::test]
#[ignore = "writes pictures"]
fn pictures_of_a_review() {
    use std::{sync::Arc, time::Duration};

    use gpui_apple::AppleTextSystem;
    use gpui_kit::{HeadlessAppContext, platform};

    let folder = |name: &str| PathBuf::from(std::env::var_os(name).expect("a path"));
    let (request, output) = (folder("FOLIO_REVIEW"), folder("FOLIO_REVIEW_PICTURES"));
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
    window
        .update(&mut cx, |workspace, window, cx| {
            workspace.open_path(request, window, cx);
        })
        .unwrap();
    let capture = |cx: &mut HeadlessAppContext, name: &str| {
        for _ in 0..10 {
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            cx.advance_clock(Duration::from_millis(200));
            cx.run_until_parked();
        }
        let image = cx.capture_screenshot(window.into()).unwrap();
        image.save(output.join(format!("{name}.png"))).unwrap();
    };
    capture(&mut cx, "0");
    for step in 1..10 {
        window
            .update(&mut cx, |workspace, window, cx| {
                workspace.move_in_file_review(true, window, cx);
            })
            .unwrap();
        capture(&mut cx, &step.to_string());
    }
}
