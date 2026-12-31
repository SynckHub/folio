use gpui_kit::{ElementId, point};

use super::*;
use crate::{documents::TextKind, explorer, preferences::Recent};
use folio_package::Folio;

fn menu_item(cx: &mut TestAppContext, window: AnyWindowHandle, label: &str) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let mut menu = window.within("popup-menu");
        let id = menu.find_by_label(label).path().last().unwrap().clone();
        menu.click(id, cx);
    })
    .unwrap();
}

fn header_menu(cx: &mut TestAppContext, window: AnyWindowHandle, button: &'static str) {
    click(cx, window, button);
}

fn row_menu(cx: &mut TestAppContext, window: AnyWindowHandle, row: ElementId, label: &str) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.right_click(row, cx);
    })
    .unwrap();
    menu_item(cx, window, label);
}

#[gpui_kit::test]
fn explorer_header_dispatches_existing_commands(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (window, _) = open_workspace(cx, dir.path());
    cx.update(|cx| cx.set_global(ribbon::Dispatched(Vec::new())));

    for (button, label, command) in [
        ("explorer-new", "new-folio", Command::NewFolio),
        (
            "explorer-new",
            "new-from-template",
            Command::NewFromTemplate,
        ),
        ("explorer-open", "open-file", Command::OpenFile),
        ("explorer-open", "open-folder", Command::OpenFolder),
    ] {
        header_menu(cx, window, button);
        menu_item(cx, window, &tr(label));
        cx.update(|cx| {
            let dispatched = &mut cx.global_mut::<ribbon::Dispatched>().0;
            assert!(dispatched.as_slice() == [command], "{label}");
            dispatched.clear();
        });
    }

    cx.simulate_keystrokes(
        window,
        if cfg!(target_os = "macos") {
            "cmd-shift-n"
        } else {
            "ctrl-shift-n"
        },
    );
    cx.read(|cx| {
        assert!(cx.global::<ribbon::Dispatched>().0 == [Command::NewFromTemplate]);
    });
}

#[gpui_kit::test]
fn a_folio_gets_things_from_its_own_row(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dunce::canonicalize(dir.path()).unwrap();
    let first = folder.join("First.folio");
    let second = folder.join("Second.folio");
    Folio::create(&first, "First").unwrap();
    Folio::create(&second, "Second").unwrap();
    let (window, workspace) = open_workspace(cx, &folder.join("data"));
    open_document(cx, window, &workspace, &second);
    open_document(cx, window, &workspace, &first);
    cx.dispatch_action(window, commands::ShowExplorer);
    // The other folio is in front, and the row under the button is not chosen.
    let row = explorer::file_id(&second);
    for (label, count) in [
        ("explorer-add-document", 2),
        ("explorer-add-sheet", 3),
        ("explorer-add-presentation", 4),
    ] {
        open_document(cx, window, &workspace, &first);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.hover(row.clone(), cx);
            window.render_frame(cx);
            let close = window.find((row.clone(), "close")).bounds();
            window.click((row.clone(), "add"), cx);
            // The buttons of the row stay in place while the pointer is in the menu.
            window.render_frame(cx);
            window.hover(explorer::file_id(&first), cx);
            window.render_frame(cx);
            assert_eq!(window.find((row.clone(), "close")).bounds(), close);
        })
        .unwrap();
        cx.read(|cx| {
            let workspace = workspace.read(cx);
            let active = workspace.tabs.active().unwrap().read(cx).folio_path();
            assert_eq!(active.as_ref(), Some(&first), "{label}");
        });
        menu_item(cx, window, &tr(label));
        cx.run_until_parked();
        assert_eq!(
            Folio::open(&second).unwrap().parts().len(),
            count,
            "{label}"
        );
    }
    row_menu(cx, window, row, &tr("explorer-add-presentation"));
    let folio = Folio::open(&second).unwrap();
    assert!(folio.parts().len() == 5 && folio.parts()[4].file().ends_with(".fslides"));
}

#[gpui_kit::test]
fn a_folio_keeps_files_of_any_kind(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dunce::canonicalize(dir.path()).unwrap();
    let root = folder.join("First.folio");
    Folio::create(&root, "First").unwrap();
    let notes = fixture(&folder, "Site Notes.CSV", b"A,B\n");
    let other = fixture(&folder.join("other"), "site notes.csv", b"C,D\n");
    let readme = fixture(&folder, "README", b"Read me");
    let (window, workspace) = open_workspace(cx, &folder.join("data"));
    open_document(cx, window, &workspace, &root);
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.add_assets(&root, &[notes.clone(), other, notes, readme], window, cx);
    });
    let folio = Folio::open(&root).unwrap();
    for (path, bytes) in [
        ("assets/site-notes.csv", &b"A,B\n"[..]),
        ("assets/site-notes-2.csv", b"C,D\n"),
        ("assets/readme", b"Read me"),
    ] {
        assert_eq!(folio.asset_bytes(path).unwrap(), bytes, "{path}");
    }
    assert!(folio.asset_bytes("assets/site-notes-3.csv").is_err());
}

#[gpui_kit::test]
fn explorer_open_menu_skips_missing_paths_and_limits_combined_recents(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dunce::canonicalize(dir.path()).unwrap();
    let data = folder.join("data");
    let recent_folder = folder.join("Recent folder");
    let folio = folder.join("Recent folio.folio");
    fs::create_dir(&recent_folder).unwrap();
    let mut recent = Recent::default();
    for i in 0..8 {
        let root = folder.join(format!("Draft {i}.folio"));
        Folio::create(&root, "").unwrap();
        recent.note(root, false);
    }
    Folio::create(&folio, "").unwrap();
    recent.note(folio.clone(), false);
    recent.note(recent_folder.clone(), true);
    recent.note(folder.join("Missing.folio"), false);
    recent.note(folder.join("Missing folder"), true);
    recent.note(fixture(&folder, "Draft.md", b""), false);
    shell::fs::write_json(&data.join("recent.json"), &recent).unwrap();

    let (window, workspace) = open_workspace(cx, &data);
    cx.read(|cx| {
        let paths: Vec<_> = cx.global::<Recent>().explorer_paths().collect();
        assert_eq!(paths.len(), 8);
        assert_eq!(paths[0], &recent_folder);
        assert_eq!(paths[1], &folio);
        assert_eq!(paths[7], &folder.join("Draft 2.folio"));
    });
    header_menu(cx, window, "explorer-open");
    menu_item(cx, window, "Recent folio.folio");
    cx.read(|cx| {
        assert_eq!(
            workspace.read(cx).tabs.active().unwrap().read(cx).path(),
            Some(folio.as_path())
        );
    });
    header_menu(cx, window, "explorer-open");
    menu_item(cx, window, "Recent folder");
    cx.read(|cx| {
        assert_eq!(
            workspace.read(cx).tree.as_ref().unwrap().root,
            recent_folder
        )
    });
}

#[gpui_kit::test]
fn explorer_close_folio_removes_documents_and_auxiliary_tabs(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dunce::canonicalize(dir.path()).unwrap();
    let root = folder.join("Agreement.folio");
    let unrelated = fixture(&folder, "Notes.md", b"Notes");
    Folio::create(&root, "Agreement").unwrap();
    list_document(&root, "schedule.fdoc", b"Schedule");
    let mut folio = Folio::open(&root).unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(1, 1)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    folio
        .add_asset("assets/diagram.png", png.get_ref())
        .unwrap();

    let (window, workspace) = open_workspace(cx, &folder.join("data"));
    open_document(cx, window, &workspace, &root);
    cx.dispatch_action(window, commands::ShowContents);
    cx.run_until_parked();
    cx.dispatch_action(window, commands::ShowFields);
    cx.dispatch_action(window, commands::Properties);
    click(cx, window, explorer::support_id(&root));
    click(cx, window, explorer::assets_id(&root));
    click(cx, window, explorer::asset_id(&root, "assets/diagram.png"));
    update(cx, window, &workspace, |workspace, _, _| {
        workspace.tabs.keep()
    });
    click(cx, window, explorer::document_id(&root, "schedule.fdoc"));
    open_document(cx, window, &workspace, &unrelated);
    cx.read(|cx| {
        let tabs: Vec<_> = workspace.read(cx).tabs.order().collect();
        assert_eq!(tabs.len(), 6);
        assert!(tabs.iter().any(|tab| matches!(tab, TabId::Fields(_))));
        assert!(tabs.iter().any(|tab| matches!(tab, TabId::Properties(_))));
        assert!(tabs.iter().any(|tab| matches!(tab, TabId::Image(..))));
    });

    let row = explorer::file_id(&root);
    let close = (row.clone(), "close");
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.simulate_mouse_move(point(px(600.), px(300.)), cx);
        window.render_frame(cx);
        assert!(window.try_find(close.clone()).is_none());
        window.simulate_mouse_move(window.find(row).bounds().center(), cx);
        window.render_frame(cx);
        window.click(close, cx);
    })
    .unwrap();
    assert!(!cx.has_pending_prompt());
    cx.read(|cx| {
        let tabs = &workspace.read(cx).tabs;
        assert_eq!(tabs.order().count(), 1);
        assert_eq!(
            tabs.active().unwrap().read(cx).path(),
            Some(unrelated.as_path())
        );
    });
}

#[gpui_kit::test]
fn explorer_close_folio_prompts_once_and_save_writes_every_dirty_tab(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dunce::canonicalize(dir.path()).unwrap();
    let root = folder.join("Agreement.folio");
    Folio::create(&root, "Agreement").unwrap();
    list_document(&root, "schedule.fdoc", b"Schedule");
    let (window, workspace) = open_workspace(cx, &folder.join("data"));
    open_document(cx, window, &workspace, &root);
    cx.simulate_input(window, "New ");
    cx.dispatch_action(window, commands::ShowContents);
    cx.run_until_parked();
    click(cx, window, explorer::document_id(&root, "schedule.fdoc"));
    cx.simulate_input(window, "New ");

    let close = |cx: &mut TestAppContext| {
        row_menu(
            cx,
            window,
            explorer::file_id(&root),
            &tr("explorer-close-folio"),
        );
        assert!(cx.has_pending_prompt());
    };
    close(cx);
    cx.simulate_prompt_answer(&tr("cancel"));
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    cx.read(|cx| {
        let tabs = workspace.read(cx).tabs.entries();
        assert_eq!(tabs.len(), 2);
        assert!(tabs.iter().all(|tab| tab.read(cx).dirty));
    });
    assert_eq!(super::folio_entry(&root, "text.fdoc"), b"Agreement");
    assert_eq!(super::folio_entry(&root, "schedule.fdoc"), b"Schedule");

    close(cx);
    cx.simulate_prompt_answer(&tr("save"));
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    cx.read(|cx| assert!(workspace.read(cx).tabs.entries().is_empty()));
    assert_eq!(super::folio_entry(&root, "text.fdoc"), b"New Agreement");
    assert_eq!(super::folio_entry(&root, "schedule.fdoc"), b"New Schedule");
}

#[gpui_kit::test]
fn explorer_close_folder_keeps_outside_tabs_and_discards_only_after_confirmation(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dunce::canonicalize(dir.path()).unwrap();
    let child = fixture(&folder, "Folder/nested/Draft.md", b"Draft");
    let root = folder.join("Folder");
    let outside = fixture(&folder, "Folder Backup/Notes.md", b"Notes");
    let (window, workspace) = open_workspace(cx, &folder.join("data"));
    for path in [&root, &outside, &child] {
        open_document(cx, window, &workspace, path);
    }
    cx.simulate_input(window, "New ");
    let close = |cx: &mut TestAppContext| {
        row_menu(
            cx,
            window,
            explorer::file_id(&root),
            &tr("explorer-close-folder"),
        );
        assert!(cx.has_pending_prompt());
    };
    close(cx);
    cx.simulate_prompt_answer(&tr("cancel"));
    cx.run_until_parked();
    cx.read(|cx| {
        assert!(workspace.read(cx).tree.is_some());
        assert_eq!(workspace.read(cx).tabs.entries().len(), 2);
    });
    close(cx);
    cx.simulate_prompt_answer(&tr("discard"));
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert!(workspace.tree.is_none());
        assert_eq!(workspace.tabs.entries().len(), 1);
        assert_eq!(
            workspace.tabs.active().unwrap().read(cx).path(),
            Some(outside.as_path())
        );
    });
    assert_eq!(fs::read(child).unwrap(), b"Draft");
}

#[gpui_kit::test]
fn explorer_untitled_numbers_stay_with_their_folio_and_reuse_the_lowest_gap(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    let new = |cx: &mut TestAppContext| {
        cx.dispatch_action(window, commands::NewDocument);
        cx.read(|cx| workspace.read(cx).tabs.active_id().unwrap())
    };
    let first = new(cx);
    let second = new(cx);
    let root_of = |cx: &mut TestAppContext, id| {
        cx.read(|cx| {
            let tab = workspace.read(cx).tabs.get(id).unwrap();
            tab.read(cx).folio_path().unwrap()
        })
    };
    let roots = std::cell::RefCell::new(std::collections::HashMap::<_, PathBuf>::new());
    let row = |id| explorer::untitled_id(&roots.borrow()[&id]);
    let check_names = |cx: &mut TestAppContext, first| {
        for id in [first, second] {
            roots.borrow_mut().insert(id, root_of(cx, id));
        }
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find(row(first)).label(), Some("Untitled"));
            assert_eq!(window.find(row(second)).label(), Some("Untitled 2"));
            assert_eq!(window.find(("tab", first)).label(), Some("Untitled"));
            assert_eq!(window.find(("tab", second)).label(), Some("Untitled 2"));
        })
        .unwrap();
    };
    check_names(cx, first);
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.activate(first, window, cx)
    });
    cx.dispatch_action(window, commands::ShowContents);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find((row(first), "close")).is_some());
        assert!(window.try_find((row(second), "close")).is_none());
    })
    .unwrap();
    row_menu(cx, window, row(first), &tr("explorer-close-folio"));
    assert!(!cx.has_pending_prompt());
    let replacement = new(cx);
    check_names(cx, replacement);

    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.activate(second, window, cx)
    });
    cx.simulate_input(window, "Text for second folio");
    row_menu(cx, window, row(second), &tr("explorer-close-folio"));
    cx.simulate_prompt_answer(&tr("save"));
    cx.run_until_parked();
    cx.simulate_new_path_selection(|_| None);
    cx.run_until_parked();
    check_names(cx, replacement);

    row_menu(cx, window, row(second), &tr("explorer-close-folio"));
    cx.simulate_prompt_answer(&tr("save"));
    cx.run_until_parked();
    let destination = dir.path().join("Second.folio");
    cx.simulate_new_path_selection(|_| Some(destination.clone()));
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    cx.read(|cx| {
        let tabs = &workspace.read(cx).tabs;
        assert!(tabs.get(second).is_none());
        assert!(tabs.get(replacement).is_some());
    });
    assert_eq!(
        Folio::open(&destination).unwrap().main_text().unwrap(),
        "Text for second folio"
    );
}

#[gpui_kit::test]
fn what_goes_to_support_stays_out_of_the_pages_and_comes_back(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dunce::canonicalize(dir.path()).unwrap();
    let root = folder.join("Agreement.folio");
    Folio::create(&root, "Agreement\n").unwrap();
    list_document(&root, "notes.fdoc", b"Notes\n");
    let mut folio = Folio::open(&root).unwrap();
    let mut fields = folio.fields().unwrap().clone();
    fields.add_file("price").unwrap();
    folio.write_fields(&fields).unwrap();
    let (window, workspace) = open_workspace(cx, &folder.join("data"));
    open_document(cx, window, &workspace, &root);
    cx.dispatch_action(window, commands::ShowContents);
    cx.run_until_parked();
    let document = |file: &str| explorer::document_id(&root, file);
    let support = explorer::support_id(&root);
    // The pages with what is in front, and their text.
    let pages = |cx: &mut TestAppContext| {
        update(cx, window, &workspace, |workspace, _, cx| {
            let tab = workspace.tabs.active().unwrap().read(cx);
            let resources = tab.resource_loader(cx)().unwrap();
            let output = workspace.output_sources(tab, cx);
            let source = tab.editor.read(cx).snapshot().text();
            let layout = output.pdf_layout(&source, &resources, TextKind::Folio);
            let word = folder.join("Out.docx");
            crate::file_commands::ExportFormat::Word { comments: false }
                .write(
                    &word,
                    &source,
                    &resources,
                    &output,
                    TextKind::Folio,
                    &[],
                    "",
                )
                .unwrap();
            let word = folio_docx::import(&fs::read(word).unwrap()).unwrap();
            let texts = word.documents.into_iter().map(|document| document.source);
            (layout.unwrap().page_count(), texts.collect::<Vec<_>>())
        })
    };
    assert_eq!(pages(cx).0, 2);

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.drag_to(document("notes.fdoc"), support.clone(), cx);
        window.render_frame(cx);
        assert!(window.try_find(document("notes.fdoc")).is_none());
    })
    .unwrap();
    assert_eq!(pages(cx), (1, vec!["Agreement\n".to_owned()]));
    let price = explorer::fields_id(&root, "price");
    row_menu(cx, window, price.clone(), &tr("explorer-move-to-support"));
    let is_support = |file: &str| {
        let folio = Folio::open(&root).unwrap();
        let places = folio.places().unwrap();
        places
            .iter()
            .any(|place| place.file == file && place.support)
            || folio
                .parts()
                .iter()
                .any(|part| part.file() == file && part.is_support())
    };
    assert!(is_support("notes.fdoc") && is_support("fields/price.json"));

    // On its own it can still be sent.
    click(cx, window, support);
    click(cx, window, document("notes.fdoc"));
    assert_eq!(pages(cx), (1, vec!["Notes\n".to_owned()]));

    row_menu(
        cx,
        window,
        document("notes.fdoc"),
        &tr("explorer-move-out-of-support"),
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.drag_to(
            price,
            (document("text.fdoc"), gpui_kit::SharedString::from("after")),
            cx,
        );
    })
    .unwrap();
    assert!(!is_support("notes.fdoc") && !is_support("fields/price.json"));
    assert_eq!(pages(cx).0, 2);
}

#[gpui_kit::test]
fn a_double_click_on_a_tab_renames_the_folio_and_its_file(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let folder = dunce::canonicalize(directory.path()).unwrap();
    let (first, taken) = (folder.join("First.folio"), folder.join("Taken.folio"));
    Folio::create(&first, "First").unwrap();
    Folio::create(&taken, "Taken").unwrap();
    let (window, workspace) = open_workspace(cx, &folder.join("data"));
    open_document(cx, window, &workspace, &first);
    let id = cx.read(|cx| workspace.read(cx).tabs.active_id().unwrap());
    // What is not saved yet comes along.
    cx.simulate_input(window, "x");
    let rename = |cx: &mut TestAppContext, name: &str| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.double_click(("tab", id), cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.simulate_input(window, name);
        cx.simulate_keystrokes(window, "enter");
        cx.run_until_parked();
    };
    // The name of another file is not taken from it.
    rename(cx, "Taken");
    let names = || {
        let files = fs::read_dir(&folder).unwrap();
        let mut names: Vec<_> = files.map(|file| file.unwrap().file_name()).collect();
        names.sort();
        names
    };
    assert_eq!(names(), ["First.folio", "Taken.folio", "data"]);
    assert_eq!(Folio::open(&taken).unwrap().documents().len(), 1);

    rename(cx, "Second");
    let second = folder.join("Second.folio");
    assert_eq!(names(), ["Second.folio", "Taken.folio", "data"]);
    assert_eq!(folio_entry(&second, "text.fdoc"), b"xFirst");
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        let tab = workspace.tabs.active().unwrap().read(cx);
        assert_eq!(tab.folio_path().as_ref(), Some(&second));
        assert!(!tab.dirty);
        let title = workspace.view_tab_title(workspace.tabs.active_tab().unwrap(), cx);
        assert_eq!(title.as_ref(), "Second");
    });
}

#[gpui_kit::test]
fn the_menu_of_the_open_tab_renames_a_sheet_that_was_not_saved(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    cx.dispatch_action(window, commands::NewSheet);
    cx.run_until_parked();
    let title = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            let workspace = workspace.read(cx);
            workspace.view_tab_title(workspace.tabs.active_tab().unwrap(), cx)
        })
    };
    let Some(TabId::Sheet(id, sheet)) = cx.read(|cx| workspace.read(cx).tabs.active_tab()) else {
        panic!("a sheet is in front");
    };
    let row = crate::chrome::sheet_tab_id("sheet-tab", id, sheet);
    row_menu(cx, window, row.clone(), &tr("explorer-rename-document"));
    cx.run_until_parked();
    cx.simulate_input(window, "Budget");
    cx.simulate_keystrokes(window, "enter");
    cx.run_until_parked();
    assert_eq!(title(cx).as_ref(), "Budget");

    row_menu(cx, window, row, &tr("close-tab"));
    cx.run_until_parked();
    cx.read(|cx| assert!(workspace.read(cx).tabs.active_tab().is_none()));
}
