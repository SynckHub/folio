use std::sync::Arc;

use gpui_apple::AppleTextSystem;
use gpui_kit::{ClipboardItem, HeadlessAppContext, Keystroke, WindowHandle, platform};

use super::*;

#[test]
#[ignore = "renders the frame sequences with the macOS headless renderer"]
fn capture_folio_interaction_frames() {
    let output = PathBuf::from(std::env::var_os("FOLIO_INTERACTION_FRAMES").unwrap());
    assert!(output.is_absolute() && output.is_dir());
    let profile = tempfile::tempdir_in(&output).unwrap();
    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(AppleTextSystem::new()),
        Arc::new(crate::ui_assets::FolioAssets),
        platform::current_headless_renderer,
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        folio_editor::bind_keys(cx);
        crate::preferences::register_fonts(cx).unwrap();
        cx.set_global(folio_editor::ClipboardRichText(|| {
            Some(folio_editor::RichText::html(
                "<p><b>Payment</b> is due <i>at completion</i>.</p>",
            ))
        }));
    });
    let directory = profile.path().join("data");
    let window: WindowHandle<Workspace> = cx
        .open_window(size(px(1040.), px(700.)), |window, cx| {
            cx.new(|cx| Workspace::new(directory, window, cx))
        })
        .unwrap();
    let frame = |cx: &mut HeadlessAppContext, name: &str| {
        cx.update_window(window.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let image = window.render_to_image().unwrap();
            image.save(output.join(format!("{name}.png"))).unwrap();
        })
        .unwrap();
    };
    let open = |cx: &mut HeadlessAppContext, file: &str, source: &str, caret| {
        let path = fixture(profile.path(), file, source.as_bytes());
        assert!(path.starts_with(profile.path().canonicalize().unwrap()));
        window
            .update(cx, |workspace, window, cx| {
                workspace.open_path(path, window, cx);
                workspace.focus_document(window, cx);
                let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
                editor.update(cx, |editor, cx| {
                    editor.set_selections(vec![Selection::caret(caret)], window, cx);
                });
            })
            .unwrap();
    };
    let key = |cx: &mut HeadlessAppContext, binding| {
        cx.update_window(window.into(), |_, window, cx| {
            assert!(window.dispatch_keystroke(Keystroke::parse(binding).unwrap(), cx));
        })
        .unwrap();
    };
    let type_text = |cx: &mut HeadlessAppContext, text| {
        window
            .update(cx, |workspace, window, cx| {
                let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
                editor.update(cx, |editor, cx| {
                    editor.replace_text_in_range(None, text, window, cx);
                });
            })
            .unwrap();
    };

    let source = "# Agreement\nThe notice period is thirty days.";
    open(
        &mut cx,
        "Selection.folio",
        source,
        source.find("thirty").unwrap(),
    );
    frame(&mut cx, "01-selection-00-caret");
    key(&mut cx, "alt-shift-right");
    frame(&mut cx, "01-selection-01-word");
    type_text(&mut cx, "sixty");
    frame(&mut cx, "01-selection-02-typed");
    key(&mut cx, "cmd-z");
    frame(&mut cx, "01-selection-03-undo");

    let source = "# Payment\n#. Deposit";
    open(&mut cx, "Clauses.folio", source, source.len());
    frame(&mut cx, "02-clause-00-first");
    key(&mut cx, "enter");
    frame(&mut cx, "02-clause-01-continuation");
    key(&mut cx, "tab");
    type_text(&mut cx, "Due at signing.");
    frame(&mut cx, "02-clause-02-subclause");

    let source = "# Completion\nTerms\n";
    open(
        &mut cx,
        "Paste.folio",
        source,
        source.find("Terms").unwrap(),
    );
    frame(&mut cx, "03-paste-00-caret");
    key(&mut cx, "alt-shift-right");
    cx.update(|cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(
            "Payment is due at completion.".into(),
        ));
    });
    key(&mut cx, "cmd-v");
    frame(&mut cx, "03-paste-01-formatted");

    let source = "# Notices\nPayment is due on Monday.\nNotice must arrive on Monday.";
    open(&mut cx, "Find.folio", source, 0);
    window
        .update(&mut cx, |workspace, window, cx| {
            workspace.run(Command::Replace, window, cx);
            workspace.search_for("Monday", Some("Friday"), window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    frame(&mut cx, "04-find-00-matches");
    window
        .update(&mut cx, |workspace, window, cx| {
            workspace.tabs.active().unwrap().update(cx, |view, cx| {
                view.replace_matches(true, "Friday", window, cx);
            });
        })
        .unwrap();
    frame(&mut cx, "04-find-01-replaced");

    let source = "# Schedule\n|= Party |= Shares |\n| Seller | 600 |";
    open(&mut cx, "Table.folio", source, source.find("600").unwrap());
    frame(&mut cx, "05-table-00-last-cell");
    key(&mut cx, "tab");
    frame(&mut cx, "05-table-01-new-row");
    type_text(&mut cx, "Buyer");
    key(&mut cx, "tab");
    type_text(&mut cx, "400");
    frame(&mut cx, "05-table-02-filled");
}

#[test]
#[ignore = "renders paste frames with the macOS headless renderer"]
fn capture_folio_rich_paste_frames() {
    let output = PathBuf::from(std::env::var_os("FOLIO_RICH_PASTE_FRAMES").unwrap());
    assert!(output.is_absolute() && output.is_dir());
    let profile = tempfile::tempdir_in(&output).unwrap();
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
    let window: WindowHandle<Workspace> = cx
        .open_window(size(px(1040.), px(700.)), |window, cx| {
            cx.new(|cx| Workspace::new(profile.path().join("data"), window, cx))
        })
        .unwrap();
    for (name, payload) in [
        (
            "nested-clauses",
            folio_editor::ClipboardRichText(|| {
                Some(folio_editor::RichText::html(include_str!(
                    "../../../../crates/folio-editor/tests/fixtures/rich-paste/word-mac.html"
                )))
            }),
        ),
        (
            "table",
            folio_editor::ClipboardRichText(|| {
                Some(folio_editor::RichText::html(include_str!(
                    "../../../../crates/folio-editor/tests/fixtures/rich-paste/outlook-style.html"
                )))
            }),
        ),
    ] {
        let path = fixture(
            profile.path(),
            &format!("{name}.folio"),
            b"# Agreement\nPaste here\n",
        );
        assert!(path.starts_with(profile.path().canonicalize().unwrap()));
        window
            .update(&mut cx, |workspace, window, cx| {
                workspace.open_path(path, window, cx);
                workspace.focus_document(window, cx);
                let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
                editor.update(cx, |editor, cx| {
                    editor.set_selections(
                        vec![Selection {
                            anchor: 12,
                            head: 22,
                        }],
                        window,
                        cx,
                    );
                });
                cx.set_global(payload);
            })
            .unwrap();
        for (frame, binding) in [
            ("before", None),
            ("pasted", Some("cmd-v")),
            ("undo", Some("cmd-z")),
        ] {
            cx.update_window(window.into(), |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
                if let Some(binding) = binding {
                    assert!(window.dispatch_keystroke(Keystroke::parse(binding).unwrap(), cx));
                    window.refresh();
                    window.draw(cx).clear(cx);
                }
                window
                    .render_to_image()
                    .unwrap()
                    .save(output.join(format!("{name}-{frame}.png")))
                    .unwrap();
            })
            .unwrap();
        }
    }
}
