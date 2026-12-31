use crate::tests::{open_workspace, update};
use folio_editor::Selection;
use gpui_kit::{AppContext as _, TestAppContext, test::TestWindowExt};
use shell::local_ai::{Action, Availability, Error, Generation, Model, Panel, Request, Update};

struct Rewrite;

impl Model for Rewrite {
    fn availability(&self) -> Availability {
        Availability::Ready
    }

    fn generate(&self, request: &Request<'_>) -> Result<Generation, Error> {
        assert_eq!(request.selection, "shall");
        assert_eq!(request.instruction, "Use plainer language");
        let (sender, receiver) = async_channel::unbounded();
        sender.try_send(Update::Text("must".into())).unwrap();
        sender.try_send(Update::Done(Ok(()))).unwrap();
        Ok(Generation::new(receiver, || {}))
    }
}

#[gpui_kit::test]
fn accepts_a_rewrite_as_one_byte_faithful_edit(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Selection.folio");
    let original = "Title\nThe buyer shall remit €5.\n**Keep**  \n";
    folio_package::Folio::create(&path, original).unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    let selection = Selection {
        anchor: 21,
        head: 16,
    };
    let editor = update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_path(path, window, cx);
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            assert_eq!(
                editor
                    .snapshot()
                    .text_for_range(selection.range())
                    .collect::<String>(),
                "shall"
            );
            editor.set_selections(vec![selection], window, cx);
        });
        workspace.open_local_ai(Panel::with_model(Action::Rewrite, &Rewrite), window, cx);
        editor
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.input("Use plainer language", cx);
        window.render_frame(cx);
        window.click("local-ai-generate", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(editor.read(cx).bytes(), original.as_bytes());
        window.click("local-ai-accept", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        editor.update(cx, |editor, cx| {
            let changed = "Title\nThe buyer must remit €5.\n**Keep**  \n";
            assert_eq!(editor.bytes(), changed.as_bytes());
            assert_eq!(editor.selections(), [Selection::caret(20)]);
            editor.undo_or_redo(false, window, cx);
            assert_eq!(editor.bytes(), original.as_bytes());
            assert_eq!(editor.selections(), [selection]);
            editor.undo_or_redo(true, window, cx);
            assert_eq!(editor.bytes(), changed.as_bytes());
            assert_eq!(editor.selections(), [Selection::caret(20)]);
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn stale_rewrite_cannot_touch_a_new_selection(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Selection.folio");
    let original = "A clause and another clause.\n";
    folio_package::Folio::create(&path, original).unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_path(path, window, cx);
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            editor.set_selections(vec![Selection { anchor: 2, head: 8 }], window, cx);
        });
        workspace.open_local_ai(Panel::new(Action::Rewrite), window, cx);
        editor.update(cx, |editor, cx| {
            editor.set_selections(
                vec![Selection {
                    anchor: 21,
                    head: 27,
                }],
                window,
                cx,
            );
        });
        workspace.accept_local_ai("condition", window, cx);
        assert!(workspace.local_ai.is_none());
        assert_eq!(editor.read(cx).bytes(), original.as_bytes());
    });
}
