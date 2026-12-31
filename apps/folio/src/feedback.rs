use gpui_kit::*;

use crate::{commands::Command, workspace::Workspace};

pub(super) fn stage(
    mode: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    match mode {
        "plain" => workspace.run(Command::ShowPlainText, window, cx),
        "sidebar" => workspace.run(Command::ShowOutline, window, cx),
        "occurrences" | "fields" | "drag" | "live-drag-gutter" | "live-drag-rich"
        | "live-drag-plain" | "paragraph-hover" | "paragraph-drag" => {
            if mode == "live-drag-plain" {
                workspace.run(Command::ShowPlainText, window, cx);
            }
            let Some(tab) = workspace.tabs.active() else {
                return;
            };
            let editor = tab.read(cx).editor.clone();
            editor.update(cx, |editor, cx| {
                let source = editor.snapshot().text();
                match mode {
                    "occurrences" => {
                        let at = source
                            .find("share information")
                            .expect("Mutual NDA fixture")
                            + "share in".len();
                        editor.feedback_occurrences(at, window, cx);
                    }
                    "fields" => {
                        let name = "{{first_party.name}}";
                        let at = source.find(name).expect("Mutual NDA fixture");
                        editor.feedback_hover_field(at..at + name.len(), cx);
                    }
                    "drag" => {
                        let from = source
                            .find("This agreement takes effect")
                            .expect("Mutual NDA fixture");
                        let to = source.find("The parties wish").expect("Mutual NDA fixture");
                        editor.feedback_drag_row(from, to, cx);
                    }
                    "live-drag-gutter" | "live-drag-rich" | "live-drag-plain" => {
                        let from = source.find("#. **Delivery.**").expect("live drag fixture");
                        if mode == "live-drag-gutter" {
                            editor.feedback_hover_row(from, cx);
                        } else {
                            let to = source.find("#. **Records.**").expect("live drag fixture");
                            editor.feedback_drag_row(from, to, cx);
                        }
                    }
                    "paragraph-hover" | "paragraph-drag" => {
                        if mode == "paragraph-hover" {
                            editor.feedback_hover_row(0, cx);
                        } else {
                            let blank = source.find("\n\n\n").expect("paragraph drag fixture");
                            editor.feedback_drag_row(0, blank + 1, cx);
                        }
                    }
                    _ => unreachable!(),
                }
            });
        }
        "desk" => {}
        _ => panic!("unknown Folio feedback scene: {mode}"),
    }
}
