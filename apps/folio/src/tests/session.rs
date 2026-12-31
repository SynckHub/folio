use folio_package::{Folio, FolioDocument};
use shell::panels::SidebarSide;

use super::*;
use crate::{documents::Location, recovery::Draft};

struct Files {
    folder: PathBuf,
    nested: PathBuf,
    folio: PathBuf,
    loose: PathBuf,
}

impl Files {
    fn new(root: &Path) -> Self {
        let folio = fixture(root, "Workspace/Agreement.folio", b"# Agreement\nClause");
        let mut package = Folio::open(&folio).unwrap();
        let documents = [
            package.documents()[0].clone(),
            FolioDocument::new("schedule.fdoc".into()).unwrap(),
        ];
        package
            .write_documents(&documents, &[("schedule.fdoc", b"Schedule terms")], None)
            .unwrap();
        let loose = fixture(root, "Workspace/Notes/notes.txt", "Notes café".as_bytes());
        Self {
            folder: folio.parent().unwrap().to_owned(),
            nested: loose.parent().unwrap().to_owned(),
            folio,
            loose,
        }
    }

    fn set_up(&self, workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
        workspace.open_path(self.folder.clone(), window, cx);
        workspace.open_path(self.folio.clone(), window, cx);
        let main = workspace.tabs.active_id().unwrap();
        let schedule = workspace
            .open_folio_document(&self.folio, "schedule.fdoc", window, cx)
            .unwrap();
        workspace.open_path(self.loose.clone(), window, cx);
        let notes = workspace.tabs.active_id().unwrap();
        workspace.jump_to_tab(main, Mode::RichText, Selection::caret(4), window, cx);
        workspace.jump_to_tab(
            schedule,
            Mode::PlainText,
            Selection { anchor: 8, head: 2 },
            window,
            cx,
        );
        workspace.jump_to_tab(notes, Mode::PlainText, Selection::caret(7), window, cx);
        assert!(
            workspace
                .tabs
                .move_to(TabId::Document(notes), TabId::Document(schedule))
        );
        workspace.activate(main, window, cx);
        workspace.toggle_folder(&self.nested, cx);
        workspace.expand_package(&self.folio, cx);
    }

    fn assert_layout(
        &self,
        workspace: &Workspace,
        schedule_bytes: &[u8],
        schedule_selection: Selection,
        cx: &gpui_kit::App,
    ) {
        let tree = workspace.tree.as_ref().unwrap();
        assert_eq!(tree.root, self.folder);
        assert!(tree.children(&self.nested).is_some());
        let [expanded, ..] = workspace.explorer.expanded_packages();
        assert!(expanded.contains(&self.folio));
        let tabs = workspace.tabs.entries();
        assert_eq!(tabs.len(), 3);
        assert_eq!(workspace.tabs.active_id(), Some(tabs[0].entity_id()));
        for (tab, (location, mode, selection, bytes)) in tabs.iter().zip([
            (
                Location::Folio(self.folio.clone()),
                Mode::RichText,
                Selection::caret(4),
                b"# Agreement\nClause".as_slice(),
            ),
            (
                Location::File(self.loose.clone()),
                Mode::PlainText,
                Selection::caret(7),
                "Notes café".as_bytes(),
            ),
            (
                Location::folio_document(self.folio.clone(), "schedule.fdoc"),
                Mode::PlainText,
                schedule_selection,
                schedule_bytes,
            ),
        ]) {
            let view = tab.read(cx);
            assert_eq!(view.location.as_ref(), Some(&location));
            assert_eq!(view.mode, mode);
            assert_eq!(view.editor.read(cx).selections(), [selection]);
            assert_eq!(view.editor.read(cx).bytes(), bytes);
        }
    }
}

fn launch(cx: &mut TestAppContext, data: &Path) -> (AnyWindowHandle, Entity<Workspace>) {
    let (window, workspace) = open_workspace(cx, data);
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.restore_session(window, cx);
        workspace.prompt_for_recovery(window, cx);
    });
    (window, workspace)
}

fn drop_window(cx: &mut TestAppContext, window: AnyWindowHandle, workspace: Entity<Workspace>) {
    cx.update_window(window, |_, window, _| window.remove_window())
        .unwrap();
    drop(workspace);
    cx.run_until_parked();
    cx.update(|cx| {
        cx.remove_global::<SettingsFile>();
        cx.remove_global::<crate::preferences::Recent>();
    });
}

/// As with the button of an update.
pub(super) fn restart(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    workspace: &Entity<Workspace>,
) {
    update(cx, window, workspace, |workspace, window, cx| {
        workspace.update = Some(crate::restart::Update::at(std::env::current_exe().unwrap()));
        workspace.restart_mock = Some(Box::new(|| {}));
        workspace.restart_to_update(window, cx);
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn quitting_drains_settings_and_recents_before_relaunch(cx: &mut TestAppContext) {
    use crate::preferences::Recent;

    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let first = dunce::canonicalize(fixture(directory.path(), "First.folio", b"First")).unwrap();
    let second = dunce::canonicalize(fixture(directory.path(), "Second.folio", b"Second")).unwrap();
    let (window, workspace) = open_workspace(cx, &data);
    open_document(cx, window, &workspace, &first);
    open_document(cx, window, &workspace, &second);
    open_document(cx, window, &workspace, &first);
    update(cx, window, &workspace, |workspace, window, cx| {
        for width in [301, 302, 303] {
            workspace.change_settings(|settings| settings.sidebar_widths.right = width, window, cx);
        }
        assert_eq!(cx.global::<Settings>().sidebar_widths.right, 303);
        assert_eq!(
            cx.global::<Recent>().documents,
            [first.clone(), second.clone()]
        );
    });

    cx.update(|cx| cx.shutdown());
    // Keep both globals alive for this check, so only the quit hooks can drain them.
    let stored = fs::read_to_string(data.join("settings.json")).unwrap();
    assert_eq!(Settings::parse(&stored).unwrap().sidebar_widths.right, 303);
    assert_eq!(
        Recent::load(&data).unwrap().documents,
        [first.clone(), second.clone()]
    );
    cx.update(|cx| {
        cx.remove_global::<SettingsFile>();
        cx.remove_global::<Recent>();
    });
    open_workspace(cx, &data);
    cx.read(|cx| {
        assert_eq!(cx.global::<Settings>().sidebar_widths.right, 303);
        assert_eq!(cx.global::<Recent>().documents, [first, second]);
    });
}

#[gpui_kit::test]
fn session_restores_tabs_selections_and_sidebars_after_an_update(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let files = Files::new(directory.path());
    let (window, workspace) = launch(cx, &data);
    update(cx, window, &workspace, |workspace, window, cx| {
        files.set_up(workspace, window, cx);
        workspace.show_panel(Panel::Outline, window, cx);
        workspace.change_settings(
            |settings| {
                settings.panels.toggle(SidebarSide::Left);
                settings.sidebar_widths.left = 315;
                settings.sidebar_widths.right = 325;
            },
            window,
            cx,
        );
    });
    assert!(!data.join("session.json").exists());
    restart(cx, window, &workspace);
    assert!(data.join("session.json").is_file());
    drop_window(cx, window, workspace);

    let (_, workspace) = launch(cx, &data);
    cx.read(|cx| {
        files.assert_layout(
            workspace.read(cx),
            b"Schedule terms",
            Selection { anchor: 8, head: 2 },
            cx,
        );
        let settings = cx.global::<Settings>();
        assert!(!settings.panels.open(SidebarSide::Left));
        assert!(settings.panels.open(SidebarSide::Right));
        assert_eq!(
            settings.panels.shown(SidebarSide::Right),
            Some(Panel::Outline)
        );
        assert_eq!(settings.sidebar_widths.left, 315);
        assert_eq!(settings.sidebar_widths.right, 325);
    });
}

#[gpui_kit::test]
fn nothing_is_open_after_quitting_but_its_folder(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let files = Files::new(directory.path());
    let (window, workspace) = launch(cx, &data);
    update(cx, window, &workspace, |workspace, window, cx| {
        files.set_up(workspace, window, cx);
    });
    cx.dispatch_action(window, commands::Quit);
    // The system asks once more.
    #[cfg(target_os = "macos")]
    update(cx, window, &workspace, |workspace, window, cx| {
        assert!(workspace.may_quit(window, cx));
    });
    drop_window(cx, window, workspace);
    let (_, workspace) = launch(cx, &data);
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert!(workspace.tabs.order().next().is_none());
        assert_eq!(workspace.tree.as_ref().unwrap().root, files.folder);
    });
}

#[gpui_kit::test]
fn what_is_nowhere_yet_is_open_again_after_an_update(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let text = fixture(directory.path(), "Notes.fdoc", b"The maker delivers.");
    let sheet = fixture(directory.path(), "Costs.csv", b"Item,Price\nPaper,3\n");
    let (window, workspace) = launch(cx, &data);
    for file in [&text, &sheet] {
        open_document(cx, window, &workspace, file);
        cx.run_until_parked();
    }
    cx.dispatch_action(window, commands::OpenTour);
    cx.run_until_parked();
    cx.dispatch_action(window, commands::NewDocument);
    cx.run_until_parked();
    let titles = |cx: &mut TestAppContext, workspace: &Entity<Workspace>| {
        cx.read(|cx| {
            let workspace = workspace.read(cx);
            let tabs = workspace.tabs.main_order().iter();
            tabs.map(|&tab| workspace.view_tab_title(tab, cx).to_string())
                .collect::<Vec<_>>()
        })
    };
    let before = titles(cx, &workspace);
    assert_eq!(before.len(), 4, "{before:?}");
    restart(cx, window, &workspace);
    assert!(!cx.has_pending_prompt());
    #[cfg(target_os = "macos")]
    update(cx, window, &workspace, |workspace, window, cx| {
        assert!(workspace.may_quit(window, cx));
    });
    drop_window(cx, window, workspace);

    // They are what they were: nobody is asked about them, and nothing of them stays.
    let (window, workspace) = launch(cx, &data);
    assert_eq!(titles(cx, &workspace), before);
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert!(workspace.stages(cx).count() >= 4);
        assert_eq!(
            workspace.tabs.active_tab(),
            workspace.tabs.main_order().last().copied()
        );
    });
    cx.dispatch_action(window, commands::Quit);
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    drop_window(cx, window, workspace);
    let left = fs::read_dir(data.join("Recovery")).unwrap().flatten();
    let left: Vec<_> = left.filter(|entry| entry.path().is_dir()).collect();
    assert!(left.is_empty(), "{left:?}");
}

#[gpui_kit::test]
fn session_reopens_history_agent_and_comments_panels(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let file = fixture(directory.path(), "Agreement.folio", b"# Agreement");
    let (mut window, mut workspace) = launch(cx, &data);
    open_document(cx, window, &workspace, &file);
    for (panel, key, side) in [
        (Panel::History, "history", "right-sidebar"),
        (Panel::Agent, "agent", "apart-sidebar"),
        (Panel::Comments, "comments", "right-sidebar"),
        (Panel::Terms, "terms", "right-sidebar"),
    ] {
        update(cx, window, &workspace, |workspace, window, cx| {
            // The window has no room for three columns.
            if workspace.panel_visible(Panel::Explorer, cx) {
                workspace.click_panel(Panel::Explorer, window, cx);
            }
            workspace.show_panel(panel, window, cx);
        });
        cx.dispatch_action(window, commands::Quit);
        drop_window(cx, window, workspace);
        (window, workspace) = launch(cx, &data);
        cx.read(|cx| assert!(workspace.read(cx).panel_visible(panel, cx)));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find(side).visible());
            assert_eq!(window.find(format!("panel-{key}")).checked(), Some(true));
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn session_recovers_a_dirty_member_in_place_without_activating_it(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let files = Files::new(directory.path());
    let (window, workspace) = launch(cx, &data);
    let edited = b"Schedule terms with unsaved edits";
    let selection = Selection {
        anchor: 31,
        head: 22,
    };
    update(cx, window, &workspace, |workspace, window, cx| {
        files.set_up(workspace, window, cx);
        let tab = &workspace.tabs.entries()[2];
        tab.read(cx).editor.clone().update(cx, |editor, cx| {
            assert!(editor.replace_source_range(14..14, " with unsaved edits", window, cx));
            editor.set_selections(vec![selection], window, cx);
        });
    });
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert!(data.join("session.json").is_file());
    fs::write(data.join("Recovery/damaged.json"), b"{").unwrap();
    drop_window(cx, window, workspace);

    let (window, workspace) = launch(cx, &data);
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        let Some(Overlay::Recovery(drafts)) = &workspace.overlay else {
            panic!("expected the recovery prompt");
        };
        assert_eq!(drafts.len(), 1);
        assert!(workspace.status.as_ref().unwrap().contains("damaged.json"));
    });
    click(cx, window, ("restore-draft", 0_usize));
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        files.assert_layout(workspace, edited, selection, cx);
        assert!(workspace.tabs.entries()[2].read(cx).dirty);
        assert!(workspace.overlay.is_none());
    });
    assert_eq!(
        folio_entry(&files.folio, "schedule.fdoc"),
        b"Schedule terms"
    );
    assert!(data.join("Recovery/damaged.json").is_file());
}

#[gpui_kit::test]
fn session_keeps_named_tabs_after_saving_and_discarding_for_an_update(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let files = Files::new(directory.path());
    let (window, workspace) = launch(cx, &data);
    update(cx, window, &workspace, |workspace, window, cx| {
        files.set_up(workspace, window, cx);
        for tab in &workspace.tabs.entries()[1..] {
            tab.read(cx).editor.clone().update(cx, |editor, cx| {
                assert!(editor.replace_source_range(0..0, "Draft ", window, cx));
            });
        }
    });
    restart(cx, window, &workspace);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer(&tr("discard"));
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer(&tr("save"));
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    assert_eq!(fs::read(&files.loose).unwrap(), "Notes café".as_bytes());
    assert_eq!(
        folio_entry(&files.folio, "schedule.fdoc"),
        b"Draft Schedule terms"
    );
    drop_window(cx, window, workspace);

    let (_, workspace) = launch(cx, &data);
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        let tabs = workspace.tabs.entries();
        assert_eq!(tabs.len(), 3);
        assert_eq!(workspace.tabs.active_id(), Some(tabs[0].entity_id()));
        assert_eq!(tabs[1].read(cx).path(), Some(files.loose.as_path()));
        assert_eq!(
            tabs[2].read(cx).document_file().as_deref(),
            Some("schedule.fdoc")
        );
        assert!(tabs.iter().all(|tab| !tab.read(cx).dirty));
        assert!(workspace.overlay.is_none());
    });
}

#[gpui_kit::test]
fn session_shows_missing_paths_and_preserves_a_recoverable_member(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let files = Files::new(directory.path());
    let (window, workspace) = launch(cx, &data);
    update(cx, window, &workspace, |workspace, window, cx| {
        files.set_up(workspace, window, cx);
        let missing = workspace.tabs.entries()[1].entity_id();
        workspace.activate(missing, window, cx);
    });
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    drop_window(cx, window, workspace);
    fs::remove_dir_all(&files.folder).unwrap();
    let recovery = data.join("Recovery");
    fs::create_dir_all(&recovery).unwrap();
    Draft::new(
        Some(Location::folio_document(
            files.folio.clone(),
            "schedule.fdoc",
        )),
        b"Schedule terms",
        b"Recovered schedule".to_vec(),
    )
    .write(&recovery.join("orphan.json"))
    .unwrap();

    let (window, workspace) = launch(cx, &data);
    cx.read(|cx| {
        let tabs = &workspace.read(cx).tabs;
        assert_eq!(
            tabs.active_tab(),
            Some(TabId::Document(tabs.entries()[1].entity_id()))
        );
    });
    click(cx, window, ("restore-draft", 0_usize));
    let missing = cx.read(|cx| {
        let workspace = workspace.read(cx);
        let tabs = workspace.tabs.entries();
        assert_eq!(tabs.len(), 3);
        assert!(workspace.tabs.is_unavailable(tabs[0].entity_id()));
        let view = tabs[2].read(cx);
        assert_eq!(view.editor.read(cx).bytes(), b"Recovered schedule");
        assert!(view.dirty);
        tabs[1].entity_id()
    });
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.activate(missing, window, cx);
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("missing-workspace-folder").visible());
        assert!(window.find("unavailable-document").visible());
        let texts = gpui_kit::base::test_support::texts(window);
        assert!(
            texts
                .iter()
                .any(|text| text.visible() && text.text().contains("Folder missing"))
        );
        assert!(texts.iter().any(|text| {
            text.visible()
                && text.text().contains("File missing")
                && text.text().contains("notes.txt")
        }));
    })
    .unwrap();
}
