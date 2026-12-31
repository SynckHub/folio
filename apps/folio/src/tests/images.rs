use folio_format::Resources;
use folio_package::Folio;
use image::ImageFormat;

use crate::images::{Picture, tests::encoded_image};

use super::*;

#[gpui_kit::test]
fn untitled_pictures_survive_undo_redo_and_first_save(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    cx.dispatch_action(window, commands::NewDocument);
    let bytes = encoded_image(ImageFormat::Png, 9);
    let path = fixture(dir.path(), "Payment Schedule.png", &bytes);
    let figure = "![Payment schedule](assets/payment-schedule.png)";
    let asset = "assets/payment-schedule.png";
    let temporary = update(cx, window, &workspace, |workspace, window, cx| {
        let tab = workspace.tabs.active().unwrap().clone();
        tab.update(cx, |view, cx| {
            assert!(view.path().is_none());
            assert!(
                view.insert_pictures(&[Picture::File(&path)], None, window, cx)
                    .is_none()
            );
            view.staged_folio.as_ref().unwrap().path()
        })
    });
    let assert_editor = |cx: &TestAppContext, text: &str, position| {
        cx.read(|cx| {
            let view = workspace.read(cx).tabs.active().unwrap().read(cx);
            let editor = view.editor.read(cx);
            assert_eq!(editor.bytes(), text.as_bytes());
            assert_eq!(editor.selections(), [Selection::caret(position)]);
            assert_eq!(
                view.resource_loader(cx)().unwrap().asset(asset).unwrap(),
                bytes
            );
        });
    };
    assert_editor(cx, figure, figure.len());
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        let print =
            folio_print::layout(&view.syntax.document, &view.resource_loader(cx)().unwrap())
                .unwrap();
        assert!(print.diagnostics().is_empty());
    });
    cx.dispatch_action(window, commands::Undo);
    assert_editor(cx, "", 0);
    assert!(folio_package::check(&Folio::open(&temporary).unwrap()).is_empty());
    cx.dispatch_action(window, commands::Redo);
    assert_editor(cx, figure, figure.len());

    let saved = dir.path().join("Agreement.folio");
    cx.dispatch_action(window, commands::Save);
    cx.simulate_new_path_selection(|_| Some(saved.clone()));
    cx.run_until_parked();
    assert_editor(cx, figure, figure.len());
    let package = Folio::open(&saved).unwrap();
    assert_eq!(package.main_text().unwrap(), figure);
    assert_eq!(package.asset(asset).unwrap(), bytes);
    assert!(!temporary.exists());
    assert!(folio_package::check(&package).is_empty());

    cx.dispatch_action(window, commands::Undo);
    assert_editor(cx, "", 0);
    cx.dispatch_action(window, commands::Redo);
    assert_editor(cx, figure, figure.len());
}

#[gpui_kit::test]
fn external_picture_drop_in_both_views_uses_the_block_boundary(cx: &mut TestAppContext) {
    use gpui_kit::{ExternalPaths, FileDropEvent, point};

    let dir = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.change_settings(
            |s| s.reading_width = ReadingWidth::Narrow.into(),
            window,
            cx,
        );
    });
    let first = fixture(
        dir.path(),
        "First Photo.png",
        &encoded_image(ImageFormat::Png, 1),
    );
    let second = fixture(
        dir.path(),
        "Second Photo.png",
        &encoded_image(ImageFormat::Png, 2),
    );
    let unsupported = fixture(dir.path(), "Other.dat", b"unrecognised");
    let figures =
        "![First photo](assets/first-photo.png)\n\n![Second photo](assets/second-photo.png)\n\n";
    for (name, action, newline) in [
        ("Rich.folio", Command::ShowRichText, "\n"),
        ("Plain.folio", Command::ShowPlainText, "\n"),
    ] {
        let path = dir.path().join(name);
        let source = format!("First paragraph.{newline}{newline}Second paragraph.");
        Folio::create(&path, &source).unwrap();
        open_document(cx, window, &workspace, &path);
        cx.update_window(window, |_, window, cx| {
            window.dispatch_action(action.action(), cx)
        })
        .unwrap();
        let selection = Selection {
            anchor: 31,
            head: 29,
        };
        update(cx, window, &workspace, |workspace, window, cx| {
            let view = workspace.tabs.active().unwrap().read(cx);
            view.editor.clone().update(cx, |editor, cx| {
                editor.set_selections(vec![selection], window, cx);
            });
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let target = window.find("picture-drop-target").bounds();
            let position = point(target.center().x, target.top() + px(2.));
            window.dispatch_event(
                PlatformInput::FileDrop(FileDropEvent::Entered {
                    position,
                    paths: ExternalPaths(
                        [first.clone(), second.clone(), unsupported.clone()]
                            .into_iter()
                            .collect(),
                    ),
                }),
                cx,
            );
            window.render_frame(cx);
            let line = window.find("picture-drop-indicator").bounds();
            assert_eq!(line.top() - target.top(), px(48. + 8.));
            assert_eq!(line.size.width, px(560. - 2. * 16.));
            assert!(line.left() > target.left() + px(16.));
            window.dispatch_event(
                PlatformInput::FileDrop(FileDropEvent::Submit { position }),
                cx,
            );
            window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Ended), cx);
        })
        .unwrap();
        let assert_editor = |cx: &TestAppContext, text: &str, selections| {
            cx.read(|cx| {
                let view = workspace.read(cx).tabs.active().unwrap().read(cx);
                let editor = view.editor.read(cx);
                assert_eq!(editor.bytes(), text.as_bytes());
                assert_eq!(editor.selections(), [selections]);
                assert!(view.file_drop_line.is_none());
            })
        };
        let expected = format!("{}{source}", figures.replace('\n', newline));
        assert_editor(cx, &expected, Selection::caret(figures.len()));
        cx.read(|cx| {
            assert!(
                workspace
                    .read(cx)
                    .status
                    .as_ref()
                    .unwrap()
                    .contains("Other.dat")
            )
        });
        cx.dispatch_action(window, commands::Undo);
        assert_editor(cx, &source, selection);
        cx.dispatch_action(window, commands::Redo);
        assert_editor(cx, &expected, Selection::caret(figures.len()));
        let package = Folio::open(&path).unwrap();
        assert_eq!(
            package.asset("assets/first-photo.png").unwrap(),
            fs::read(&first).unwrap()
        );
        assert_eq!(
            package.asset("assets/second-photo.png").unwrap(),
            fs::read(&second).unwrap()
        );
        assert!(folio_package::check(&package).is_empty());
    }
}

#[gpui_kit::test]
fn external_document_drop_opens_supported_paths(cx: &mut TestAppContext) {
    use gpui_kit::{ExternalPaths, FileDropEvent};

    let dir = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    cx.dispatch_action(window, commands::NewDocument);
    let text = fixture(dir.path(), "Text.txt", b"Plain text.");
    let markdown = fixture(dir.path(), "Markdown.md", b"# Heading");
    let folio = dir.path().join("Agreement.folio");
    Folio::create(&folio, "A folio").unwrap();
    let word = fixture(
        dir.path(),
        "Returned.docx",
        include_bytes!("../../../../crates/folio-docx/tests/fixtures/equipment-loan-word.docx"),
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let position = window.find("picture-drop-target").bounds().center();
        window.dispatch_event(
            PlatformInput::FileDrop(FileDropEvent::Entered {
                position,
                paths: ExternalPaths([text, markdown, folio, word.clone()].into_iter().collect()),
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::FileDrop(FileDropEvent::Submit { position }),
            cx,
        );
        window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Ended), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert_eq!(workspace.tabs.entries().len(), 5);
        let active = workspace.tabs.active().unwrap().read(cx);
        assert!(active.template_stage().is_some());
        assert_eq!(
            active.path().unwrap().file_name().unwrap(),
            "Returned.folio"
        );
    });
}

#[gpui_kit::test]
fn paste_image_replaces_selection_and_copy_uses_figure_source(cx: &mut TestAppContext) {
    use folio_editor::command::{Copy, Paste};
    use gpui_kit::{
        ClipboardEntry, ClipboardItem, ExternalPaths, Image, ImageFormat as ClipboardFormat,
    };

    let dir = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    let path = dir.path().join("Document.folio");
    let source = "Before\n\nReplace this.\n\nAfter.";
    Folio::create(&path, source).unwrap();
    open_document(cx, window, &workspace, &path);
    let before = Selection {
        anchor: 21,
        head: 8,
    };
    let editor = update(cx, window, &workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            editor.set_selections(vec![before], window, cx)
        });
        editor
    });
    let tiff = encoded_image(ImageFormat::Tiff, 71);
    let file = fixture(dir.path(), "Other.png", &encoded_image(ImageFormat::Png, 1));
    cx.write_to_clipboard(ClipboardItem {
        entries: vec![
            "Browser text".to_owned().into(),
            ClipboardEntry::ExternalPaths(ExternalPaths([file].into_iter().collect())),
            ClipboardEntry::Image(Image::from_bytes(ClipboardFormat::Tiff, tiff.clone())),
        ],
    });
    cx.dispatch_action(window, Paste);

    let figure = "![Image](assets/image.png)";
    let expected = format!("Before\n\n{figure}\n\nAfter.");
    let after = Selection::caret(8 + figure.len());
    let assert_editor = |cx: &TestAppContext, text: &str, selection| {
        cx.read(|cx| {
            assert_eq!(editor.read(cx).bytes(), text.as_bytes());
            assert_eq!(editor.read(cx).selections(), [selection]);
        });
    };
    assert_editor(cx, &expected, after);
    let package = Folio::open(&path).unwrap();
    let stored = package.asset("assets/image.png").unwrap();
    assert_eq!(image::guess_format(&stored).unwrap(), ImageFormat::Png);
    assert_eq!(
        image::load_from_memory(&stored).unwrap().to_rgba8(),
        image::load_from_memory(&tiff).unwrap().to_rgba8(),
    );
    cx.dispatch_action(window, commands::Undo);
    assert_editor(cx, source, before);
    assert_eq!(package.asset("assets/image.png").unwrap(), stored);
    cx.dispatch_action(window, commands::Redo);
    assert_editor(cx, &expected, after);

    cx.update_window(window, |_, window, cx| {
        editor.update(cx, |editor, cx| {
            editor.set_selections(
                vec![Selection {
                    anchor: 8,
                    head: after.head,
                }],
                window,
                cx,
            );
        });
    })
    .unwrap();
    cx.dispatch_action(window, Copy);
    let copied = cx.read_from_clipboard().unwrap();
    let [gpui_kit::ClipboardEntry::String(string)] = copied.entries() else {
        panic!("expected a Folio string entry");
    };
    assert!(string.text().is_empty());
    let metadata: serde_json::Value = serde_json::from_str(copied.metadata().unwrap()).unwrap();
    assert_eq!(metadata["folio_text"]["fragments"][0]["source"], figure);
}

#[gpui_kit::test]
fn paste_finder_file_urls_uses_the_caret_and_keeps_text_paste(cx: &mut TestAppContext) {
    use folio_editor::{ClipboardPictureFallback, command::Paste};
    use gpui_kit::{ClipboardEntry, ClipboardItem, ExternalPaths};

    let dir = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    let path = dir.path().join("Document.folio");
    let source = "First";
    Folio::create(&path, source).unwrap();
    open_document(cx, window, &workspace, &path);
    let first_bytes = encoded_image(ImageFormat::Gif, 1);
    let second_bytes = encoded_image(ImageFormat::WebP, 2);
    let first = fixture(dir.path(), "One.gif", &first_bytes);
    let second = fixture(dir.path(), "Two.webp", &second_bytes);
    let url = url::Url::from_file_path(&first).unwrap().to_string();

    let editor = update(cx, window, &workspace, |workspace, window, cx| {
        cx.set_global(ClipboardPictureFallback(|text| {
            crate::images::clipboard::picture_from_text(text, None)
        }));
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            editor.set_selections(vec![Selection::caret(2)], window, cx)
        });
        editor
    });
    // GPUI supplies file URLs in its native path entry. Its text fallback is
    // present alongside them when Finder exposes both representations.
    cx.write_to_clipboard(ClipboardItem {
        entries: vec![
            ClipboardEntry::ExternalPaths(ExternalPaths([first, second].into_iter().collect())),
            url.clone().into(),
        ],
    });
    cx.dispatch_action(window, Paste);
    let expected = "First\n\n![One](assets/one.gif)\n\n![Two](assets/two.webp)";
    let assert_editor = |cx: &TestAppContext, text: &str, position| {
        cx.read(|cx| {
            assert_eq!(editor.read(cx).bytes(), text.as_bytes());
            assert_eq!(editor.read(cx).selections(), [Selection::caret(position)]);
        });
    };
    assert_editor(cx, expected, expected.len());
    let package = Folio::open(&path).unwrap();
    assert_eq!(package.asset("assets/one.gif").unwrap(), first_bytes);
    assert_eq!(package.asset("assets/two.webp").unwrap(), second_bytes);
    cx.dispatch_action(window, commands::Undo);
    assert_editor(cx, source, 2);
    cx.dispatch_action(window, commands::Redo);
    assert_editor(cx, expected, expected.len());
    cx.dispatch_action(window, commands::Undo);
    cx.write_to_clipboard(ClipboardItem::new_string(url));
    cx.dispatch_action(window, Paste);
    let expected = "First\n\n![One](assets/one.gif)";
    assert_editor(cx, expected, expected.len());
    cx.dispatch_action(window, commands::Undo);
    assert_editor(cx, source, 2);
    cx.dispatch_action(window, commands::Redo);
    assert_editor(cx, expected, expected.len());
    cx.dispatch_action(window, commands::Undo);

    for url in ["file:///Picked/One.gif", "https://example.test/One.gif"] {
        cx.write_to_clipboard(ClipboardItem::new_string(url.to_owned()));
        cx.dispatch_action(window, Paste);
        assert_editor(cx, &format!("Fi{url}rst"), 2 + url.len());
        cx.dispatch_action(window, commands::Undo);
        assert_editor(cx, source, 2);
    }
}

#[gpui_kit::test]
fn paste_a_single_embedded_html_picture_in_one_undo_step(cx: &mut TestAppContext) {
    use crate::images::clipboard::picture_from_text;
    use folio_editor::{ClipboardPictureFallback, command::Paste};
    use gpui_kit::ClipboardItem;

    const HTML: &str = concat!(
        "<!DOCTYPE html><html><head><meta charset='utf-8'></head><body><!--StartFragment-->",
        "<IMG alt='1 > 0' SRC='data:image/png;base64,",
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGOQDy2tBwAC6QFpZLSnBwAAAABJRU5ErkJggg==",
        "'><!--EndFragment--></body></html>"
    );
    let dir = tempfile::tempdir().unwrap();
    let source = b"Before\n\nOld\n\nAfter";
    let path = fixture(dir.path(), "Draft.folio", source);
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let before = Selection {
        anchor: 11,
        head: 8,
    };
    let figure = "![Image](assets/image.png)";
    let expected = format!("Before\n\n{figure}\n\nAfter");
    let after = Selection::caret(8 + figure.len());
    update(cx, window, &workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            editor.set_selections(vec![before], window, cx)
        });
        cx.set_global(ClipboardPictureFallback(|text| {
            picture_from_text(text, Some(HTML))
        }));
    });
    assert!(cx.read_from_clipboard().is_none());
    cx.dispatch_action(window, Paste);
    assert_document(cx, &workspace, expected.as_bytes(), after, true);
    let package = Folio::open(&path).unwrap();
    let bytes = package.asset("assets/image.png").unwrap();
    let pixels = image::load_from_memory(&bytes).unwrap().to_rgba8();
    assert_eq!(pixels.as_raw(), &[31, 85, 117, 127]);
    cx.dispatch_action(window, commands::Undo);
    assert_document(cx, &workspace, source, before, false);
    cx.dispatch_action(window, commands::Redo);
    assert_document(cx, &workspace, expected.as_bytes(), after, true);
    cx.dispatch_action(window, commands::Undo);

    update(cx, window, &workspace, |_, _, cx| {
        cx.set_global(ClipboardPictureFallback(|text| {
            picture_from_text(text, None)
        }));
    });
    cx.write_to_clipboard(ClipboardItem::new_string(HTML.to_owned()));
    cx.dispatch_action(window, Paste);
    assert_document(cx, &workspace, expected.as_bytes(), after, true);
    cx.dispatch_action(window, commands::Undo);
    assert_document(cx, &workspace, source, before, false);
    cx.dispatch_action(window, commands::Redo);
    assert_document(cx, &workspace, expected.as_bytes(), after, true);
}

#[gpui_kit::test]
fn folio_clipboard_transfers_assets_atomically_and_rewrites_names_inside_the_paste(
    cx: &mut TestAppContext,
) {
    use folio_editor::command::{Copy, Paste, SelectAll};

    let dir = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    let origin = dir.path().join("Origin.folio");
    let destination = dir.path().join("Destination.folio");
    let asset = encoded_image(ImageFormat::Png, 1);
    let collision = encoded_image(ImageFormat::Png, 2);
    let excerpt =
        "![Chart](assets/chart.png)\n[Same](assets/same.png)\n[Fresh](assets/fresh.png)\n";
    Folio::create_with_assets(
        &origin,
        excerpt,
        &[
            ("assets/chart.png".into(), asset.clone()),
            ("assets/same.png".into(), asset.clone()),
            ("assets/fresh.png".into(), asset.clone()),
        ],
    )
    .unwrap();
    let prefix = "[Outside](assets/chart.png)\n";
    Folio::create_with_assets(
        &destination,
        prefix,
        &[
            ("assets/chart.png".into(), collision.clone()),
            ("assets/chart-2.png".into(), collision.clone()),
            ("assets/same.png".into(), asset.clone()),
        ],
    )
    .unwrap();

    open_document(cx, window, &workspace, &origin);
    cx.dispatch_action(window, SelectAll);
    cx.dispatch_action(window, Copy);
    let copied = cx.read_from_clipboard().unwrap();
    assert!(copied.metadata().is_some());
    open_document(cx, window, &workspace, &destination);
    let (editor, before) = update(cx, window, &workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        let before = Selection::caret(editor.read(cx).snapshot().len());
        editor.update(cx, |editor, cx| {
            editor.set_selections(vec![before], window, cx)
        });
        (editor, before)
    });
    cx.dispatch_action(window, Paste);
    let expected = format!(
        "{prefix}![Chart](assets/chart-3.png)\n[Same](assets/same.png)\n[Fresh](assets/fresh.png)\n"
    );
    let after = Selection::caret(
        folio_editor::normalized_source(expected.as_bytes())
            .unwrap()
            .len(),
    );
    let assert_editor = |cx: &TestAppContext, text: &str, selection| {
        cx.read(|cx| {
            assert_eq!(editor.read(cx).bytes(), text.as_bytes());
            assert_eq!(editor.read(cx).selections(), [selection]);
        });
    };
    assert_editor(cx, &expected, after);
    let package = Folio::open(&destination).unwrap();
    assert_eq!(package.asset("assets/chart.png").unwrap(), collision);
    assert_eq!(package.asset("assets/chart-3.png").unwrap(), asset);
    assert_eq!(package.asset("assets/fresh.png").unwrap(), asset);
    assert_eq!(package.assets().count(), 5);
    cx.dispatch_action(window, commands::Undo);
    assert_editor(cx, prefix, before);
    cx.dispatch_action(window, commands::Redo);
    assert_editor(cx, &expected, after);

    // Within a folio, asset references are kept and the package is left alone.
    cx.dispatch_action(window, SelectAll);
    cx.dispatch_action(window, Copy);
    let same_folio_caret = after;
    cx.update_window(window, |_, window, cx| {
        editor.update(cx, |editor, cx| {
            editor.set_selections(vec![same_folio_caret], window, cx)
        });
    })
    .unwrap();
    cx.dispatch_action(window, Paste);
    let doubled = expected.repeat(2);
    assert_editor(cx, &doubled, Selection::caret(after.head * 2));
    assert_eq!(Folio::open(&destination).unwrap().assets().count(), 5);
}

#[gpui_kit::test]
fn folio_clipboard_checks_anchors_in_other_documents_of_the_destination(cx: &mut TestAppContext) {
    use folio_editor::command::{Copy, Paste, SelectAll};

    let dir = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    let origin = dir.path().join("Origin.folio");
    let destination = dir.path().join("Destination.folio");
    let source = "#. Clause {#id}\nSee [](#id).\n";
    Folio::create(&origin, source).unwrap();
    let mut folio = Folio::create(&destination, "").unwrap();
    folio
        .add_document("Other", b"#. Other clause {#id}\n")
        .unwrap();

    open_document(cx, window, &workspace, &origin);
    cx.dispatch_action(window, SelectAll);
    cx.dispatch_action(window, Copy);
    open_document(cx, window, &workspace, &destination);
    cx.dispatch_action(window, Paste);
    let expected = "#. Clause {#id-2}\nSee [](#id-2).\n";
    let assert_editor = |cx: &TestAppContext, text: &str| {
        cx.read(|cx| {
            let editor = workspace
                .read(cx)
                .tabs
                .active()
                .unwrap()
                .read(cx)
                .editor
                .read(cx);
            assert_eq!(editor.bytes(), text.as_bytes());
            assert_eq!(editor.selections(), [Selection::caret(text.len())]);
        });
    };
    assert_editor(cx, expected);
    cx.dispatch_action(window, commands::Undo);
    assert_editor(cx, "");
    cx.dispatch_action(window, commands::Redo);
    assert_editor(cx, expected);
}

#[gpui_kit::test]
fn text_from_another_app_brings_its_pictures(cx: &mut TestAppContext) {
    use folio_editor::{ClipboardRichText, RichText, command::Paste};
    use gpui_kit::ClipboardItem;

    // A red dot, and one that is broken.
    const HTML: &str = concat!(
        "<p class=MsoTitle>Report</p><p>Before <img width=312 alt='The [seal]' src='data:image/png;base64,",
        "iVBORw0KGgoAAAANSUhEUgAAAAUAAAAFCAYAAACNbyblAAAAHElEQVQI12P4//8/w38GIAXDIBKE0DHxgljNBAAO9TXL0Y4OHwAAAABJRU5ErkJggg==",
        "'> after</p><p><img alt='Lost' src='data:image/png;base64,AAEC'></p>",
        "<ol><li>First</li><li>Second</li></ol>",
    );
    let dir = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    let path = dir.path().join("Document.folio");
    Folio::create(&path, "Top\n").unwrap();
    open_document(cx, window, &workspace, &path);
    cx.update(|cx| cx.set_global(ClipboardRichText(|| Some(RichText::html(HTML)))));
    let editor = update(cx, window, &workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            editor.set_selections(vec![Selection::caret(4)], window, cx)
        });
        editor
    });
    cx.write_to_clipboard(ClipboardItem::new_string("Report".to_owned()));
    cx.dispatch_action(window, Paste);

    let pasted = "Top\n# Report\nBefore\n![The \\[seal\\]](assets/image.png) {width=50%}\nafter\nLost\n#. First\n#. Second";
    let assert_editor = |cx: &TestAppContext, text: &str, caret| {
        cx.read(|cx| {
            let editor = editor.read(cx);
            assert_eq!(String::from_utf8(editor.bytes()).unwrap(), text);
            assert_eq!(editor.selections(), [Selection::caret(caret)]);
        });
    };
    assert_editor(cx, pasted, pasted.len());
    let stored = Folio::open(&path)
        .unwrap()
        .asset("assets/image.png")
        .unwrap();
    assert_eq!(image::load_from_memory(&stored).unwrap().width(), 5);
    assert!(cx.read(|cx| workspace.read(cx).status.is_some()));
    cx.dispatch_action(window, commands::Undo);
    assert_editor(cx, "Top\n", 4);
    cx.dispatch_action(window, commands::Redo);
    assert_editor(cx, pasted, pasted.len());
}
