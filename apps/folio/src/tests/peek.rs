use folio_package::Folio;

use super::*;
use crate::explorer;

fn titles(cx: &mut TestAppContext, workspace: &Entity<Workspace>) -> Vec<String> {
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        let tabs = workspace.tabs.order();
        tabs.map(|tab| {
            let is_peek = workspace.tabs.peek() == Some(tab);
            let mark = if is_peek { "~" } else { "" };
            format!("{mark}{}", workspace.view_tab_title(tab, cx))
        })
        .collect()
    })
}

fn front(cx: &mut TestAppContext, workspace: &Entity<Workspace>) -> String {
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        let tab = workspace.tabs.active_tab().unwrap();
        workspace.view_tab_title(tab, cx).to_string()
    })
}

#[gpui_kit::test]
fn what_is_only_looked_at_makes_place_for_the_next(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let folder = dunce::canonicalize(directory.path()).unwrap();
    let root = folder.join("Deal.folio");
    Folio::create(&root, "Agreement\n").unwrap();
    list_document(&root, "first.fdoc", b"First\n");
    list_document(&root, "second.fdoc", b"Second\n");
    list_document(&root, "third.fdoc", b"Third\n");
    let (window, workspace) = open_workspace(cx, &folder.join("data"));
    open_document(cx, window, &workspace, &root);
    cx.dispatch_action(window, commands::ShowContents);
    cx.run_until_parked();
    let main = titles(cx, &workspace)[0].trim_start_matches('~').to_owned();
    let look = |cx: &mut TestAppContext, file: &str| {
        click(cx, window, explorer::document_id(&root, file));
        cx.run_until_parked();
    };

    look(cx, "first.fdoc");
    look(cx, "second.fdoc");
    assert_eq!(titles(cx, &workspace), ["~second"]);

    // Back opens what was left, and Forward goes on from there.
    for (command, there) in [
        (Command::Back, "first"),
        (Command::Back, main.as_str()),
        (Command::Forward, "first"),
        (Command::Forward, "second"),
        (Command::Back, "first"),
    ] {
        update(cx, window, &workspace, |workspace, window, cx| {
            workspace.run(command, window, cx)
        });
        cx.run_until_parked();
        assert_eq!(titles(cx, &workspace), [format!("~{there}")]);
    }

    // What one changes stays, also when it is saved or undone.
    cx.simulate_input(window, "My ");
    cx.dispatch_action(window, commands::Undo);
    look(cx, "second.fdoc");
    assert_eq!(titles(cx, &workspace), ["first", "~second"]);
    look(cx, "third.fdoc");
    assert_eq!(titles(cx, &workspace), ["first", "~third"]);

    // So does what one double-clicks.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let row = window.find(explorer::document_id(&root, "third.fdoc"));
        let position = row.bounds().center();
        for click_count in [1, 2] {
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position,
                    click_count,
                    ..Default::default()
                }),
                cx,
            );
            window.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position,
                    click_count,
                    ..Default::default()
                }),
                cx,
            );
        }
    })
    .unwrap();
    look(cx, "second.fdoc");
    look(cx, "text.fdoc");
    assert_eq!(
        titles(cx, &workspace),
        ["first".to_owned(), "third".to_owned(), format!("~{main}")]
    );
    assert_eq!(front(cx, &workspace), main);
}

#[gpui_kit::test]
fn a_new_folio_that_is_nowhere_yet_is_not_lost_by_looking_at_others(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let folder = dunce::canonicalize(directory.path()).unwrap();
    let other = folder.join("Other.folio");
    Folio::create(&other, "Other\n").unwrap();
    let (window, workspace) = open_workspace(cx, &folder.join("data"));
    cx.dispatch_action(window, commands::OpenTour);
    cx.run_until_parked();
    let (root, files) = cx.read(|cx| {
        let workspace = workspace.read(cx);
        let root = workspace.tabs.active().unwrap().read(cx).folio_path();
        let root = root.unwrap();
        let folio = Folio::open(&root).unwrap();
        let files = folio.parts().iter().map(|part| part.file().to_owned());
        (root, files.collect::<Vec<_>>())
    });
    assert!(files.iter().any(|file| file.ends_with(".fsheet")));
    assert!(files.iter().any(|file| file.ends_with(".fslides")));
    let browse = |cx: &mut TestAppContext, root: &Path, file: &str| {
        update(cx, window, &workspace, |workspace, window, cx| {
            workspace.browse(window, cx, |workspace, window, cx| {
                assert!(workspace.show_part(root, file, window, cx));
            });
        });
        cx.run_until_parked();
    };
    // Its parts take the place of each other, of any kind.
    for file in files.iter().chain(files.iter().rev()) {
        browse(cx, &root, file);
        assert_eq!(titles(cx, &workspace).len(), 1, "{file}");
    }
    // Something else does not take the place of its last one.
    browse(cx, &other, "text.fdoc");
    assert_eq!(titles(cx, &workspace).len(), 2);
    assert!(root.exists());
}

#[gpui_kit::test]
fn an_office_file_that_is_nowhere_yet_is_not_lost_by_looking_at_others(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let folder = dunce::canonicalize(directory.path()).unwrap();
    let other = folder.join("Other.folio");
    Folio::create(&other, "Other\n").unwrap();
    let word = fixture(&folder, "Contract.docx", &office_files::word_file());
    let (window, workspace) = open_workspace(cx, &folder.join("data"));
    open_document(cx, window, &workspace, &word);
    cx.run_until_parked();

    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.browse(window, cx, |workspace, window, cx| {
            assert!(workspace.show_part(&other, "text.fdoc", window, cx));
        });
    });
    cx.run_until_parked();
    assert_eq!(titles(cx, &workspace), ["Contract", "~Other"]);
}
