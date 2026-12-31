//! Writing, editing and removing footnotes in their box.
use folio_editor::Selection;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, Focusable, TestAppContext, test::TestWindowExt,
};

use super::{
    assert_document, everyday_writing::click, fixture, open_document, open_workspace, update,
};
use crate::{commands, workspace::Workspace};

struct Folio {
    window: AnyWindowHandle,
    workspace: Entity<Workspace>,
    _directory: tempfile::TempDir,
}

impl Folio {
    fn open(source: &str, cx: &mut TestAppContext) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let path = fixture(directory.path(), "Notes.folio", source.as_bytes());
        let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
        open_document(cx, window, &workspace, &path);
        Self {
            window,
            workspace,
            _directory: directory,
        }
    }

    fn select(&self, cx: &mut TestAppContext, selection: Selection) {
        update(cx, self.window, &self.workspace, |workspace, window, cx| {
            let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
            editor.update(cx, |editor, cx| {
                editor.set_selections(vec![selection], window, cx);
            });
        });
    }

    fn keys(&self, cx: &mut TestAppContext, keys: &str) {
        cx.simulate_keystrokes(self.window, keys);
        self.draw(cx);
    }

    fn write(&self, cx: &mut TestAppContext, text: &str) {
        cx.simulate_input(self.window, text);
        self.draw(cx);
    }

    fn draw(&self, cx: &mut TestAppContext) {
        cx.run_until_parked();
        cx.update_window(self.window, |_, window, cx| window.render_frame(cx))
            .unwrap();
    }

    /// The text in the box, which has the focus while it is open.
    fn note(&self, cx: &mut TestAppContext) -> Option<String> {
        update(cx, self.window, &self.workspace, |workspace, window, cx| {
            let view = workspace.tabs.active().unwrap().read(cx);
            let (_, editor) = view.text_target();
            assert!(editor.focus_handle(cx).is_focused(window));
            view.footnote
                .as_ref()
                .map(|_| editor.read(cx).snapshot().text())
        })
    }

    fn assert(&self, cx: &mut TestAppContext, source: &str, caret: usize, dirty: bool) {
        let caret = Selection::caret(caret);
        assert_document(cx, &self.workspace, source.as_bytes(), caret, dirty);
    }
}

#[gpui_kit::test]
fn a_new_footnote_is_written_in_its_sentence_as_it_is_typed(cx: &mut TestAppContext) {
    let source = "The fee is fixed. It is paid.\n";
    let folio = Folio::open(source, cx);
    folio.select(cx, Selection::caret(17));
    cx.dispatch_action(folio.window, commands::InsertFootnote);
    folio.draw(cx);
    assert_eq!(folio.note(cx).as_deref(), Some(""));
    folio.assert(cx, source, 17, false);

    folio.write(cx, "No VAT");
    let one = "The fee is fixed.[footnote: No VAT] It is paid.\n";
    folio.assert(cx, one, 35, true);
    folio.keys(cx, "enter");
    folio.write(cx, "# [Ask]");
    // A line of a note is only text, whatever it starts with.
    let two = "The fee is fixed.[footnote: No VAT \\ # [Ask]] It is paid.\n";
    folio.assert(cx, two, 45, true);
    assert_eq!(folio.note(cx).as_deref(), Some("No VAT\n# [Ask]"));

    folio.keys(cx, "escape");
    assert_eq!(folio.note(cx), None);
    folio.assert(cx, two, 45, true);
    // One undo for all that the box did.
    cx.dispatch_action(folio.window, commands::Undo);
    folio.assert(cx, source, 17, false);
    cx.dispatch_action(folio.window, commands::Redo);
    folio.assert(cx, two, 45, true);
}

#[gpui_kit::test]
fn the_same_command_opens_the_footnote_beside_the_caret(cx: &mut TestAppContext) {
    let source = "Fee[footnote: No  VAT \\ Ask]. Paid.\n";
    let folio = Folio::open(source, cx);
    folio.select(cx, Selection::caret(28));
    cx.dispatch_action(folio.window, commands::InsertFootnote);
    folio.draw(cx);
    assert_eq!(folio.note(cx).as_deref(), Some("No  VAT\nAsk"));
    // Looking at a note changes nothing.
    folio.keys(cx, "escape");
    folio.assert(cx, source, 28, false);

    cx.dispatch_action(folio.window, commands::InsertFootnote);
    folio.draw(cx);
    folio.keys(cx, "shift-home");
    cx.dispatch_action(folio.window, commands::Bold);
    folio.draw(cx);
    let bold = "Fee[footnote: No  VAT \\ **Ask**]. Paid.\n";
    folio.assert(cx, bold, 32, true);
    // Undo in the box goes back in the note.
    cx.dispatch_action(folio.window, commands::Undo);
    folio.draw(cx);
    assert_eq!(folio.note(cx).as_deref(), Some("No  VAT\nAsk"));
    folio.assert(cx, source, 28, false);

    // A note without text goes, with its number.
    folio.keys(cx, "secondary-a backspace");
    folio.assert(cx, "Fee. Paid.\n", 3, true);
    folio.write(cx, "New");
    folio.assert(cx, "Fee[footnote: New]. Paid.\n", 18, true);
    // Another command goes to the document.
    cx.dispatch_action(folio.window, commands::Heading1);
    folio.draw(cx);
    assert_eq!(folio.note(cx), None);
    folio.assert(cx, "# Fee[footnote: New]. Paid.\n", 20, true);
}

#[gpui_kit::test]
fn a_click_on_the_number_opens_the_footnote_and_a_click_in_the_text_closes_it(
    cx: &mut TestAppContext,
) {
    let source = "Fee[footnote: No VAT]. Paid.\n\nMore text here.\n";
    let folio = Folio::open(source, cx);
    folio.draw(cx);
    let at = |cx: &mut TestAppContext, place: std::ops::Range<usize>| {
        update(cx, folio.window, &folio.workspace, |workspace, _, cx| {
            let editor = &workspace.tabs.active().unwrap().read(cx).editor;
            editor.read(cx).footnote_anchor(place).unwrap().center()
        })
    };
    let number = at(cx, 3..21);
    click(cx, folio.window, number, 1);
    folio.draw(cx);
    assert_eq!(folio.note(cx).as_deref(), Some("No VAT"));
    folio.assert(cx, source, 21, false);
    let text = at(cx, 0..3);
    click(cx, folio.window, text, 1);
    folio.draw(cx);
    assert_eq!(folio.note(cx), None);
}

#[gpui_kit::test]
fn a_cross_reference_goes_into_the_open_footnote(cx: &mut TestAppContext) {
    let folio = Folio::open("#. Sale\n#. Price\n\nFee. Paid.\n", cx);
    folio.select(cx, Selection::caret(22));
    cx.dispatch_action(folio.window, commands::InsertFootnote);
    folio.draw(cx);
    folio.write(cx, "See ");
    cx.dispatch_action(folio.window, commands::InsertCrossReference);
    cx.run_until_parked();
    update(
        cx,
        folio.window,
        &folio.workspace,
        |workspace, window, cx| {
            workspace.confirm_picker(window, cx);
            assert!(workspace.overlay.is_none());
        },
    );
    folio.draw(cx);
    assert_eq!(folio.note(cx).as_deref(), Some("See [](#sale)"));
    let source = "#. Sale {#sale}\n#. Price\n\nFee.[footnote: See [](#sale)] Paid.\n";
    folio.assert(cx, source, 55, true);
}

#[gpui_kit::test]
fn plain_text_writes_the_footnote_in_the_source(cx: &mut TestAppContext) {
    let folio = Folio::open("Fee. Paid.\n", cx);
    cx.dispatch_action(folio.window, commands::ShowPlainText);
    folio.select(cx, Selection::caret(4));
    cx.dispatch_action(folio.window, commands::InsertFootnote);
    folio.draw(cx);
    assert_eq!(folio.note(cx), None);
    folio.assert(cx, "Fee.[footnote: ] Paid.\n", 15, true);
    folio.write(cx, "No VAT");
    let written = "Fee.[footnote: No VAT] Paid.\n";
    folio.assert(cx, written, 21, true);
    folio.select(cx, Selection::caret(4));
    cx.dispatch_action(folio.window, commands::InsertFootnote);
    folio.assert(cx, written, 21, true);
}
