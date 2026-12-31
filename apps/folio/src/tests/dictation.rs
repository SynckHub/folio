use gpui_kit::{Pixels, point};
use shell::dictation::testing::Ear;

use super::*;

struct Speaker {
    window: AnyWindowHandle,
    workspace: Entity<Workspace>,
    ear: Ear,
}

impl Speaker {
    fn in_document(cx: &mut TestAppContext, directory: &Path, text: &str) -> Self {
        let path = fixture(directory, "Draft.folio", text.as_bytes());
        let (window, workspace) = open_workspace(cx, &directory.join("data"));
        open_document(cx, window, &workspace, &path);
        Self::hearing(cx, window, workspace)
    }

    fn hearing(
        cx: &mut TestAppContext,
        window: AnyWindowHandle,
        workspace: Entity<Workspace>,
    ) -> Self {
        let ear = Ear::default();
        update(cx, window, &workspace, |workspace, window, cx| {
            workspace.dictation = ear.dictation(window, cx);
            workspace.see_dictation(cx);
        });
        Self {
            window,
            workspace,
            ear,
        }
    }

    /// A sheet with `text`, in its first cell.
    fn in_sheet(cx: &mut TestAppContext, directory: &Path, text: &str) -> Self {
        let path = dunce::canonicalize(directory).unwrap().join("Costs.folio");
        folio_package::Folio::create(&path, "").unwrap();
        let mut package = sheet_format::Package::open(&path).unwrap();
        let mut tab = sheets::sheet("Costs");
        tab.text = text.into();
        package.tabs.push(tab);
        package.save(Default::default()).unwrap();
        let (window, workspace) = open_workspace(cx, &directory.join("data"));
        sheets::show(cx, window, &workspace, &path, "Costs.fsheet");
        let one = Self::hearing(cx, window, workspace);
        one.go_to(cx, 1, 1);
        one
    }

    fn sheet(&self, cx: &TestAppContext) -> Entity<sheet_view::BookView> {
        cx.read(|cx| self.workspace.read(cx).active_view().unwrap().clone())
    }

    fn go_to(&self, cx: &mut TestAppContext, row: u32, column: u32) {
        let view = self.sheet(cx);
        cx.update_window(self.window, |_, window, cx| {
            view.update(cx, |view, cx| {
                let grid = view.book.doc().tabs[0].sections().next().unwrap().id;
                view.go_to(grid, sheet_format::Cells::cell(row, column), window, cx);
                view.focus_view(window, cx);
            });
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    fn press(&self, cx: &mut TestAppContext, keys: &str) {
        cx.simulate_keystrokes(self.window, keys);
        cx.run_until_parked();
    }

    /// The sheet as its file would have it.
    fn sheet_holds(&self, cx: &mut TestAppContext, text: &str) {
        let view = self.sheet(cx);
        let is = cx.update(|cx| view.update(cx, |view, _| view.book.text(0).unwrap()));
        assert_eq!(is, text);
    }

    fn select(&self, cx: &mut TestAppContext, range: std::ops::Range<usize>) {
        update(cx, self.window, &self.workspace, |workspace, window, cx| {
            let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
            let selection = Selection {
                anchor: range.start,
                head: range.end,
            };
            editor.update(cx, |editor, cx| {
                editor.set_selections(vec![selection], window, cx)
            });
        });
        cx.run_until_parked();
    }

    fn click(&self, cx: &mut TestAppContext, id: &'static str) {
        let at = cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            window.find(id).bounds().center()
        });
        everyday_writing::click(cx, self.window, at.unwrap(), 1);
    }

    fn say(&self, cx: &mut TestAppContext, words: &str, is_last: bool) {
        cx.update(|cx| self.ear.say(words, is_last, cx));
        cx.run_until_parked();
    }

    fn holds(&self, cx: &mut TestAppContext, text: &str, caret: usize) {
        assert_document(
            cx,
            &self.workspace,
            text.as_bytes(),
            Selection::caret(caret),
            true,
        );
    }
}

#[gpui_kit::test]
fn a_document_takes_what_is_said_where_one_would_type(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let text = "The **old** day\n\n| a | b |\n| - | - |\n| c | d |\n";
    let one = Speaker::in_document(cx, directory.path(), text);

    // Over what is selected, between the marks that stay, and only what changes is written.
    one.select(cx, 6..9);
    one.click(cx, "dictation-start");
    one.say(cx, "new", false);
    one.say(cx, "newer and better.", false);
    let said = text.replace("old", "newer and better.");
    one.holds(cx, &said, 23);
    // One undo takes back a sentence.
    one.say(cx, "newer and better. Wetter", false);
    one.say(cx, "newer and better. Warm", true);
    let more = text.replace("old", "newer and better. Warm");
    one.holds(cx, &more, 28);
    cx.dispatch_action(one.window, commands::Undo);
    one.holds(cx, &said, 23);
    cx.dispatch_action(one.window, commands::Redo);
    one.holds(cx, &more, 28);
    cx.dispatch_action(one.window, commands::Undo);
    cx.dispatch_action(one.window, commands::Undo);
    assert_document(
        cx,
        &one.workspace,
        text.as_bytes(),
        Selection { anchor: 6, head: 9 },
        false,
    );

    // Escape stops it and keeps what was said, also the last words.
    one.select(cx, 15..15);
    one.click(cx, "dictation-start");
    one.say(cx, "of", false);
    one.press(cx, "escape");
    assert!(!cx.read(|cx| {
        let dictation = one.workspace.read(cx).dictation.read(cx);
        dictation.speech.read(cx).status().is_capturing()
    }));
    one.say(cx, "off", true);
    one.holds(cx, &text.replace("day", "day off"), 19);
    cx.dispatch_action(one.window, commands::Undo);

    // Delete leaves what was typed meanwhile, and one undo brings the words back.
    one.select(cx, 15..15);
    one.click(cx, "dictation-start");
    one.say(cx, "today", false);
    cx.simulate_input(one.window, "!");
    one.say(cx, "today\nor", false);
    one.holds(cx, &text.replace("day", "day today! or"), 25);
    one.click(cx, "dictation-delete");
    one.holds(cx, &text.replace("day", "day!"), 16);
    cx.dispatch_action(one.window, commands::Undo);
    cx.read(|cx| {
        let editor = one
            .workspace
            .read(cx)
            .tabs
            .active()
            .unwrap()
            .read(cx)
            .editor
            .clone();
        let words = text.replace("day", "day today! or");
        assert_eq!(String::from_utf8(editor.read(cx).bytes()).unwrap(), words);
    });
    cx.dispatch_action(one.window, commands::Redo);

    // In a cell.
    let at = text.replace("day", "day!").find("d |").unwrap();
    one.select(cx, at + 1..at + 1);
    one.click(cx, "dictation-start");
    one.say(cx, "or more", true);
    one.holds(
        cx,
        &text.replace("day", "day!").replace("d |", "d or more |"),
        at + 9,
    );
}

#[gpui_kit::test]
fn nothing_is_dictated_out_of_sight(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let one = Speaker::in_document(cx, directory.path(), "Hello\n");
    let listens = |cx: &mut TestAppContext| {
        update(cx, one.window, &one.workspace, |workspace, _, cx| {
            workspace
                .dictation
                .read(cx)
                .speech
                .read(cx)
                .status()
                .is_capturing()
        })
    };
    one.select(cx, 5..5);
    one.click(cx, "dictation-start");
    one.say(cx, "Marta", false);
    // Somebody else in the room writes before it, and nothing breaks off.
    update(cx, one.window, &one.workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            editor.receive(vec![(0..0, "Oh. ".into())], window, cx)
        });
    });
    one.say(cx, "Marta García", false);
    one.holds(cx, "Oh. Hello Marta García\n", 23);
    assert!(listens(cx));

    // Its last words still arrive once another document is in front.
    let other = fixture(directory.path(), "Other.folio", b"Other\n");
    let first = update(cx, one.window, &one.workspace, |workspace, _, cx| {
        workspace.tabs.active().unwrap().read(cx).editor.clone()
    });
    open_document(cx, one.window, &one.workspace, &other);
    cx.run_until_parked();
    assert!(!listens(cx));
    one.say(cx, "Marta García.", true);
    cx.read(|cx| {
        assert_eq!(
            first.read(cx).bytes(),
            "Oh. Hello Marta García.\n".as_bytes()
        )
    });
}

const COSTS: &str = "\
::: grid Costs {rows=5 columns=2}
| old | 1
| Rent | 2
:::
";

#[gpui_kit::test]
fn what_is_said_goes_from_cell_to_cell(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let one = Speaker::in_sheet(cx, directory.path(), COSTS);
    one.sheet_holds(cx, COSTS);

    // It takes the place of what the cell had, and Enter goes to the next one.
    one.click(cx, "dictation-start");
    one.say(cx, "Office", false);
    one.say(cx, "Office rent.", false);
    one.press(cx, "enter");
    let first = COSTS.replace("old", "Office rent");
    one.sheet_holds(cx, &first);
    one.say(cx, "Office rent.\nWater", false);
    // The last words arrive when one is in the next cell already.
    one.press(cx, "enter");
    one.say(cx, "Office rent.\nWater and light.", false);
    let second = first.replace("Rent", "Water and light");
    one.sheet_holds(cx, &second);
    // Also the first words, and numbers are numbers.
    one.press(cx, "enter");
    one.say(cx, "Office rent.\nWater and light.\nFive.", false);
    one.say(cx, "Office rent.\nWater and light.\nFive.\nMinus 40.", true);
    one.press(cx, "enter");
    let five = second.replace("2\n:::", "2\n| 5\n:::");
    let whole = five.replace("| 5", "| 5\n| -40");
    one.sheet_holds(cx, &whole);

    // One undo for each cell, also for one whose words came in two times.
    for text in [five, second, first] {
        one.press(cx, "secondary-z");
        one.sheet_holds(cx, &text);
    }
    one.press(cx, "secondary-z");
    one.sheet_holds(cx, COSTS);
}

#[gpui_kit::test]
fn delete_brings_back_what_the_cells_had(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let one = Speaker::in_sheet(cx, directory.path(), COSTS);

    one.click(cx, "dictation-start");
    one.say(cx, "Office.", false);
    one.press(cx, "enter");
    // What is typed stays.
    one.press(cx, "enter");
    cx.simulate_input(one.window, "typed");
    one.press(cx, "enter");
    let typed = COSTS.replace("2\n:::", "2\n| typed\n:::");
    let said = typed.replace("old", "Office");
    one.sheet_holds(cx, &said);
    one.say(cx, "Office.\n\n\nWater", false);
    one.click(cx, "dictation-delete");
    one.sheet_holds(cx, &typed);
    let view = one.sheet(cx);
    assert!(!cx.read(|cx| view.read(cx).is_typing()));
    one.press(cx, "secondary-z");
    one.sheet_holds(cx, &said);

    // Escape stops it and keeps the words. Once more leaves the cell as it was.
    one.go_to(cx, 1, 1);
    one.click(cx, "dictation-start");
    one.say(cx, "Water", false);
    // Twice does not leave it to the last words, which may still come.
    for _ in 0..2 {
        one.press(cx, "escape");
        assert!(cx.read(|cx| view.read(cx).is_typing()));
    }
    one.say(cx, "Water.", true);
    assert!(cx.read(|cx| view.read(cx).is_typing()));
    one.press(cx, "escape");
    assert!(!cx.read(|cx| view.read(cx).is_typing()));
    one.sheet_holds(cx, &said);

    // Inside a cell the words go where the caret is.
    one.go_to(cx, 2, 1);
    one.press(cx, "f2");
    one.click(cx, "dictation-start");
    one.say(cx, "for May.", true);
    one.press(cx, "enter");
    one.sheet_holds(cx, &said.replace("Rent", "Rent for May"));
}

const DECK: &str = "\
::: slide
# Costs
[row]
  [text]
    - Old
  [text]
    Kept
|= Item |= Price |
| Rent | 1200 |
| Heating | 90 |
:::
::: slide
# Next
:::
";
const TITLE: (f32, f32) = (100., 43.);
const LEFT: (f32, f32) = (70., 85.);
const RIGHT: (f32, f32) = (500., 85.);
const PRICE: (f32, f32) = (498., 172.);
const HEATING: (f32, f32) = (498., 210.);

impl Speaker {
    fn in_slides(cx: &mut TestAppContext) -> (tempfile::TempDir, Self) {
        let (directory, window, workspace) = slides::open_text(cx, DECK);
        (directory, Self::hearing(cx, window, workspace))
    }

    /// Clicks on the first slide.
    fn on_slide(&self, cx: &mut TestAppContext, (x, y): (f32, f32), count: usize) {
        let at = slides::at(cx, &self.workspace, x, y);
        for count in 1..=count {
            slides::press(cx, self.window, at, count);
        }
        slides::draw(cx, self.window);
    }

    fn deck_holds(&self, cx: &mut TestAppContext, text: &str) {
        slides::draw(cx, self.window);
        assert_eq!(slides::text(cx, &self.workspace), text);
    }

    fn takes_speech(&self, cx: &TestAppContext) -> bool {
        cx.read(|cx| {
            let view = self.workspace.read(cx).tabs.active().unwrap().read(cx);
            view.takes_speech()
        })
    }

    fn undo(&self, cx: &mut TestAppContext) {
        cx.dispatch_action(self.window, commands::Undo);
        slides::draw(cx, self.window);
    }
}

#[gpui_kit::test]
fn what_is_said_goes_from_text_to_text_of_a_slide(cx: &mut TestAppContext) {
    let (_directory, one) = Speaker::in_slides(cx);
    // The bar is there before a text is chosen, and stands still when one is.
    assert!(!one.takes_speech(cx));
    let bar = one.bounds(cx, "dictation");
    one.click(cx, "dictation-start");
    assert!(!one.is_listening(cx));
    one.on_slide(cx, TITLE, 1);
    assert_eq!(one.bounds(cx, "dictation"), bar);

    // It takes the place of what a chosen text had. A title and a cell end with no stop.
    one.click(cx, "dictation-start");
    one.say(cx, "Water", false);
    one.say(cx, "Water costs.", false);
    let title = DECK.replace("# Costs", "# Water costs");
    one.deck_holds(cx, &title);
    one.on_slide(cx, LEFT, 1);
    one.say(cx, "Water costs.\nThe tenant pays.", false);
    let left = title.replace("Old", "The tenant pays.");
    one.deck_holds(cx, &left);
    one.on_slide(cx, PRICE, 1);
    one.say(cx, "Water costs.\nThe tenant pays.\n13", false);
    let price = left.replace("1200", "13");
    one.deck_holds(cx, &price);
    // The last words of a cell arrive when one writes in another one of the same table.
    one.on_slide(cx, HEATING, 2);
    one.say(cx, "Water costs.\nThe tenant pays.\n1300 a month.", false);
    let late = left.replace("1200", "1300 a month");
    one.deck_holds(cx, &late);
    one.say(
        cx,
        "Water costs.\nThe tenant pays.\n1300 a month.\n95",
        true,
    );
    let whole = late.replace("90", "90 95");
    one.deck_holds(cx, &whole);

    // One undo for each, also for the cell whose words came in two times.
    for text in [&late, &left, &title, DECK] {
        one.undo(cx);
        one.deck_holds(cx, text);
    }
}

#[gpui_kit::test]
fn delete_brings_back_what_the_slide_had(cx: &mut TestAppContext) {
    let (_directory, one) = Speaker::in_slides(cx);
    one.on_slide(cx, LEFT, 1);
    one.click(cx, "dictation-start");
    one.say(cx, "New.", false);
    one.on_slide(cx, RIGHT, 1);
    one.say(cx, "New.\nMore.", false);
    cx.simulate_input(one.window, " typed");
    let said = DECK.replace("Old", "New.").replace("Kept", "More typed");
    // Somebody who goes on by hand goes on with the sentence.
    one.deck_holds(cx, &said);
    one.click(cx, "dictation-delete");
    one.deck_holds(cx, &DECK.replace("Kept", "Kept typed"));

    // Who may only read says nothing.
    assert!(one.takes_speech(cx));
    update(cx, one.window, &one.workspace, |workspace, _, cx| {
        let view = workspace.tabs.active().unwrap().clone();
        view.update(cx, |view, _| view.role = Some(folio_room::Role::View));
    });
    assert!(!one.takes_speech(cx));
}

#[gpui_kit::test]
fn the_notes_take_what_is_said(cx: &mut TestAppContext) {
    let (_directory, one) = Speaker::in_slides(cx);
    cx.update_window(one.window, |_, window, _| window.activate_window())
        .unwrap();
    // This goes into them.
    cx.dispatch_action(one.window, commands::SlideNotes);
    slides::draw(cx, one.window);
    one.click(cx, "dictation-start");
    one.say(cx, "Say hello.", false);
    one.say(cx, "Say hello. Then wait.", false);
    // The last words go to the slide where they were said, also when another one is there.
    cx.update_window(one.window, |_, window, cx| {
        let view = one.workspace.read(cx).tabs.active().unwrap().clone();
        view.update(cx, |view, cx| view.go_to_slide(1, window, cx));
    })
    .unwrap();
    slides::draw(cx, one.window);
    assert!(!one.takes_speech(cx));
    one.say(cx, "Say hello. Then wait for them.", true);
    let notes = "| 90 |\n[speaker]\n  Say hello. Then wait for them.\n";
    one.deck_holds(cx, &DECK.replace("| 90 |\n", notes));
}

impl Speaker {
    fn bounds(&self, cx: &mut TestAppContext, id: &'static str) -> Bounds<Pixels> {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            window.find(id).bounds()
        })
        .unwrap()
    }

    /// Presses on `id`, goes by `by` in small steps and lets go.
    fn drag(&self, cx: &mut TestAppContext, id: &'static str, by: Point<Pixels>) {
        let from = self.bounds(cx, id).center();
        slides::drag(cx, self.window, (from, from + by), Modifiers::default());
    }

    fn is_listening(&self, cx: &TestAppContext) -> bool {
        cx.read(|cx| self.workspace.read(cx).dictation.read(cx).is_active(cx))
    }
}

#[gpui_kit::test]
fn the_bar_stays_where_one_drags_it(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let one = Speaker::in_document(cx, directory.path(), "Hello\n");
    let own = one.bounds(cx, "dictation");

    // Also from a button, which is then not clicked.
    let by = point(px(-120.), px(-200.));
    one.drag(cx, "dictation-grip", by);
    assert_eq!(one.bounds(cx, "dictation").origin, own.origin + by);
    one.drag(cx, "dictation-start", point(px(20.), px(0.)));
    assert!(!one.is_listening(cx));
    let put = one.bounds(cx, "dictation");
    assert_eq!(put.origin, own.origin + by + point(px(20.), px(0.)));

    // A click is still a click, and it stays there while one speaks and afterwards.
    one.select(cx, 5..5);
    let start = one.bounds(cx, "dictation-start");
    one.click(cx, "dictation-start");
    assert!(one.is_listening(cx));
    let listening = one.bounds(cx, "dictation");
    assert_eq!(listening.origin, put.origin);
    // One clicks at the same place to stop.
    assert_eq!(one.bounds(cx, "dictation-stop"), start);
    let stop = one.bounds(cx, "dictation-stop");
    assert_eq!(stop.center().x, listening.center().x);
    // The wave takes the place of the dots, and nothing gets larger.
    assert_eq!(listening.size, put.size);
    one.say(cx, "Marta", true);
    one.holds(cx, "Hello Marta\n", 11);
    assert_eq!(one.bounds(cx, "dictation"), put);

    // Each document has its own, and the window keeps the whole of it.
    let other = fixture(directory.path(), "Other.folio", b"Other\n");
    open_document(cx, one.window, &one.workspace, &other);
    assert_eq!(one.bounds(cx, "dictation"), own);
    one.drag(cx, "dictation-grip", point(px(200.), px(5000.)));
    let low = one.bounds(cx, "dictation");
    // A little lower than its own place.
    assert!(low.bottom() > own.bottom());
    // Near its own place it goes back there.
    one.drag(cx, "dictation-grip", point(px(-190.), px(-20.)));
    assert_eq!(one.bounds(cx, "dictation"), own);

    // Also there the button is where it was, and in the corner.
    for by in [point(px(0.), px(0.)), point(px(5000.), px(5000.))] {
        one.drag(cx, "dictation-grip", by);
        let start = one.bounds(cx, "dictation-start");
        one.click(cx, "dictation-start");
        assert_eq!(one.bounds(cx, "dictation-stop"), start);
        one.click(cx, "dictation-stop");
        one.say(cx, "", true);
        assert_eq!(one.bounds(cx, "dictation-start"), start);
    }
}

#[gpui_kit::test]
fn the_bar_of_a_sheet_stands_as_low_as_that_of_a_document(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let rows = "| 1\n".repeat(200);
    let text = format!("Notes\n\n::: table Costs\nAmount {{number total=sum}}\n\n{rows}:::\n");
    let one = Speaker::in_sheet(cx, directory.path(), &text);
    // Also over the totals, which stand at the end of what one sees of a long table.
    let bar = one.bounds(cx, "dictation");
    let view = one.sheet(cx);
    // And in the text of the sheet, which takes what is said like that of a document.
    cx.update_window(one.window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.run(sheet_view::Command::ShowPlainText, window, cx)
        });
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(one.bounds(cx, "dictation"), bar);
    let other = fixture(directory.path(), "Other.folio", b"Other\n");
    open_document(cx, one.window, &one.workspace, &other);
    let low = one.bounds(cx, "dictation");
    assert_eq!((low.bottom(), low.size), (bar.bottom(), bar.size));
}

#[gpui_kit::test]
fn the_bar_can_be_put_away(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let one = Speaker::in_document(cx, directory.path(), "Hello\n");
    let toggle = |cx: &mut TestAppContext| {
        update(cx, one.window, &one.workspace, |workspace, window, cx| {
            workspace.run(Command::ToggleDictationBar, window, cx);
        });
        cx.run_until_parked();
    };
    let is_there = |cx: &mut TestAppContext| {
        cx.update_window(one.window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("dictation").is_some()
        })
        .unwrap()
    };
    assert!(is_there(cx));
    one.click(cx, "dictation-start");
    toggle(cx);
    one.say(cx, "Marta", true);
    assert!(!is_there(cx) && !one.is_listening(cx));
    toggle(cx);
    assert!(is_there(cx));
}
