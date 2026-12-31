//! Fields, dates, symbols, checkboxes, headers and footers from the Insert tab.
use folio_editor::Selection;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext, test::TestWindowExt};

use super::{assert_document, fixture, open_document, open_workspace, ribbon::choose, update};
use crate::{commands, workspace::Workspace};

struct Folio {
    window: AnyWindowHandle,
    workspace: Entity<Workspace>,
    _directory: tempfile::TempDir,
}

impl Folio {
    fn open(source: &str, anchor: usize, head: usize, cx: &mut TestAppContext) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let path = fixture(directory.path(), "Letter.folio", source.as_bytes());
        let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
        open_document(cx, window, &workspace, &path);
        let folio = Self {
            window,
            workspace,
            _directory: directory,
        };
        folio.select(cx, Selection { anchor, head });
        folio
    }

    fn select(&self, cx: &mut TestAppContext, selection: Selection) {
        update(cx, self.window, &self.workspace, |workspace, window, cx| {
            let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
            editor.update(cx, |editor, cx| {
                editor.set_selections(vec![selection], window, cx);
            });
        });
    }

    fn set(&self, cx: &mut TestAppContext, field: &str, value: &str) {
        update(cx, self.window, &self.workspace, |workspace, _, cx| {
            let tab = workspace.tabs.active().unwrap().clone();
            assert!(tab.update(cx, |tab, cx| tab.commit_field(field, value, cx)));
        });
    }

    fn field(&self, cx: &mut TestAppContext, field: &str) -> Option<String> {
        update(cx, self.window, &self.workspace, |workspace, _, cx| {
            let view = workspace.tabs.active().unwrap().read(cx);
            let fields = view.field_values(cx);
            fields
                .get(field)
                .map(|value| value.canonical().unwrap_or("").to_owned())
        })
    }

    fn keys(&self, cx: &mut TestAppContext, keys: &str) {
        cx.simulate_keystrokes(self.window, keys);
        self.draw(cx);
    }

    /// Search in the open picker and take what it finds first.
    fn find(&self, cx: &mut TestAppContext, query: &str) {
        self.draw(cx);
        cx.simulate_input(self.window, query);
        self.draw(cx);
        self.keys(cx, "enter");
    }

    fn draw(&self, cx: &mut TestAppContext) {
        cx.run_until_parked();
        cx.update_window(self.window, |_, window, cx| window.render_frame(cx))
            .unwrap();
    }

    fn assert(&self, cx: &mut TestAppContext, source: &str, selection: Selection, dirty: bool) {
        assert_document(cx, &self.workspace, source.as_bytes(), selection, dirty);
    }
}

#[gpui_kit::test]
fn a_field_is_found_by_name_and_replaces_the_selection(cx: &mut TestAppContext) {
    let source = "Dear NAME,\n";
    let folio = Folio::open(source, 5, 9, cx);
    folio.set(cx, "client.name", "Ada");
    folio.set(cx, "client.city", "Bath");
    folio.set(cx, "paper", "a5");
    cx.dispatch_action(folio.window, commands::InsertField);
    folio.find(cx, "client name");
    let caret = Selection::caret(20);
    folio.assert(cx, "Dear {{client.name}},\n", caret, true);
    folio.keys(cx, "secondary-z");
    let selected = Selection { anchor: 5, head: 9 };
    folio.assert(cx, source, selected, true);
    folio.keys(cx, "secondary-shift-z");
    folio.assert(cx, "Dear {{client.name}},\n", caret, true);
    // The page setup is not text to write.
    cx.dispatch_action(folio.window, commands::InsertField);
    folio.find(cx, "paper");
    folio.keys(cx, "escape");
    folio.assert(cx, "Dear {{client.name}},\n", caret, true);
}

#[gpui_kit::test]
fn a_field_that_is_new_is_made_and_written(cx: &mut TestAppContext) {
    let folio = Folio::open("Due: \n", 5, 5, cx);
    cx.dispatch_action(folio.window, commands::InsertField);
    folio.find(cx, "due date");
    // The dialog has the name that was searched for.
    folio.keys(cx, "enter");
    folio.assert(cx, "Due: {{deal.due_date}}\n", Selection::caret(22), true);
    assert_eq!(folio.field(cx, "deal.due_date").as_deref(), Some(""));
    // The text and the field are two steps to undo.
    folio.keys(cx, "secondary-z");
    folio.assert(cx, "Due: \n", Selection::caret(5), true);
    assert_eq!(folio.field(cx, "deal.due_date").as_deref(), Some(""));
    folio.keys(cx, "secondary-z");
    folio.assert(cx, "Due: \n", Selection::caret(5), false);
    assert_eq!(folio.field(cx, "deal.due_date"), None);
}

#[gpui_kit::test]
fn a_date_and_a_symbol_are_written_at_the_caret(cx: &mut TestAppContext) {
    let folio = Folio::open("On , under 4.\n", 3, 3, cx);
    cx.dispatch_action(folio.window, commands::InsertDate);
    folio.draw(cx);
    folio.keys(cx, "enter");
    let today = chrono::Local::now().format("%-d %B %Y").to_string();
    let source = format!("On {today}, under 4.\n");
    let caret = Selection::caret(3 + today.len());
    folio.assert(cx, &source, caret, true);
    let at = source.rfind('4').unwrap();
    folio.select(cx, Selection::caret(source.len() - 3));
    cx.dispatch_action(folio.window, commands::InsertSymbol);
    folio.find(cx, "section");
    let mut written = source.clone();
    written.insert(source.len() - 3, '§');
    folio.assert(cx, &written, Selection::caret(at + 2), true);
    cx.dispatch_action(folio.window, commands::InsertSymbol);
    folio.find(cx, "U+2117");
    written.insert(at + 2, '℗');
    folio.assert(cx, &written, Selection::caret(at + 5), true);
}

#[gpui_kit::test]
fn a_checkbox_goes_at_the_caret_or_before_each_line(cx: &mut TestAppContext) {
    let source = "Yes No\n- Read\n- Sign\n";
    let folio = Folio::open(source, 4, 4, cx);
    cx.dispatch_action(folio.window, commands::InsertCheckbox);
    let one = "Yes ☐ No\n- Read\n- Sign\n";
    folio.assert(cx, one, Selection::caret(8), true);
    let read = one.find("Read").unwrap();
    let end = one.len() - 1;
    let lines = Selection {
        anchor: read,
        head: end,
    };
    folio.select(cx, lines);
    cx.dispatch_action(folio.window, commands::InsertCheckbox);
    let list = "Yes ☐ No\n- ☐ Read\n- ☐ Sign\n";
    let selected = Selection {
        anchor: read + 4,
        head: end + 8,
    };
    folio.assert(cx, list, selected, true);
    folio.keys(cx, "secondary-z");
    folio.assert(cx, one, lines, true);
    folio.keys(cx, "secondary-shift-z");
    folio.assert(cx, list, selected, true);
}

#[gpui_kit::test]
fn a_footnote_takes_fields_and_symbols(cx: &mut TestAppContext) {
    let folio = Folio::open("Fee.\n", 4, 4, cx);
    folio.set(cx, "tax.vat", "20%");
    cx.dispatch_action(folio.window, commands::InsertFootnote);
    folio.draw(cx);
    cx.dispatch_action(folio.window, commands::InsertField);
    folio.find(cx, "vat");
    cx.dispatch_action(folio.window, commands::InsertSymbol);
    folio.find(cx, "euro");
    let source = "Fee.[footnote: {{tax.vat}}€]\n";
    folio.assert(cx, source, Selection::caret(source.len() - 1), true);
}

#[gpui_kit::test]
fn a_header_and_a_footer_are_written_from_insert(cx: &mut TestAppContext) {
    let folio = Folio::open("Text\n", 0, 0, cx);
    cx.dispatch_action(folio.window, commands::EditHeader);
    folio.draw(cx);
    cx.simulate_input(folio.window, "Draft | {{title}}");
    folio.keys(cx, "enter");
    assert_eq!(
        folio.field(cx, "header").as_deref(),
        Some("Draft | {{title}}")
    );
    // The footer that every page has is there to change.
    cx.dispatch_action(folio.window, commands::EditFooter);
    folio.draw(cx);
    folio.keys(cx, "end");
    cx.simulate_input(folio.window, " of {{pages}}");
    folio.keys(cx, "enter");
    assert_eq!(
        folio.field(cx, "footer").as_deref(),
        Some("{{page}} of {{pages}}")
    );
    let wide = gpui_kit::size(gpui_kit::px(1600.), gpui_kit::px(900.));
    cx.simulate_window_resize(folio.window, wide);
    cx.dispatch_action(folio.window, commands::ShowInsertRibbon);
    folio.draw(cx);
    let path = ["Page numbers", "None"];
    choose(cx, folio.window, "header-and-footer", &path);
    assert_eq!(folio.field(cx, "footer").as_deref(), Some("none"));
    folio.assert(cx, "Text\n", Selection::caret(0), true);
}
