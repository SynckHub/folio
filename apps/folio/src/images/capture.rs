use std::{env, path::PathBuf, time::Duration};

use folio_editor::Selection;
use gpui_kit::{Context, Window};

use crate::{commands::Command, workspace::Workspace};

// Supply the open panel's result in a separate debug instance without using
// the system clipboard or posting mouse or keyboard events.
pub(crate) fn picture() -> Option<PathBuf> {
    env::var_os("FOLIO_DEBUG_INSERT_PICTURE").map(PathBuf::from)
}

pub(crate) fn insert(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    if workspace.tabs.active().is_none() {
        workspace.run(Command::NewDocument, window, cx);
    }
    if let Ok(offset) = env::var("FOLIO_DEBUG_PICTURE_OFFSET") {
        let offset: usize = offset.parse().expect("picture insertion offset");
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            assert!(editor.snapshot().is_char_boundary(offset));
            editor.set_selections(vec![Selection::caret(offset)], window, cx);
        });
    }
    let handles = env::var("FOLIO_DEBUG_PICTURE_HANDLES").ok();
    if !matches!(handles.as_deref(), Some("selected" | "resizing")) {
        workspace.run(Command::ShowInsertRibbon, window, cx);
    }
    workspace.run(Command::InsertPicture, window, cx);
    if let Some(scene) = handles {
        let width = match scene.as_str() {
            "selected" | "ribbon" => None,
            "resizing" => Some(60),
            _ => panic!("unknown picture handles capture: {scene}"),
        };
        let tab = workspace.tabs.active().expect("capture document").clone();
        let editor = tab.update(cx, |tab, cx| {
            tab.configure_editor(cx);
            tab.editor.clone()
        });
        editor.update(cx, |editor, cx| {
            let source = editor.snapshot().text();
            let end = editor.selections()[0].head;
            let start = source[..end].rfind("![").expect("inserted capture picture");
            editor.feedback_select_figure(start, width, window, cx);
        });
    }
    if env::var_os("FOLIO_DEBUG_PICTURE_PREVIEW").is_some() {
        workspace.run(Command::ExpandOutput, window, cx);
        // A covered AppKit window stops receiving display-link ticks. Resize
        // only this capture window to request a native frame after each job.
        let size = window.viewport_size();
        cx.spawn_in(window, async move |_, cx| {
            for attempt in 0..6 {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                let _ = cx.update(|window, _| {
                    let mut size = size;
                    if attempt % 2 == 0 {
                        size.width += crate::metrics::SEPARATOR;
                    }
                    window.resize(size);
                });
            }
        })
        .detach();
    }
}
