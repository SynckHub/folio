use super::*;
use gpui_kit::{ElementId, KeyUpEvent, Keystroke};
use shell::agent::ChatWorkspace as _;

fn keys(cx: &mut TestAppContext, window: AnyWindowHandle, keys: &'static str) {
    for key in keys.split_ascii_whitespace() {
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
        let stroke = Keystroke::parse(key).unwrap();
        cx.dispatch_keystroke(window, stroke.clone());
        cx.update_window(window, |_, window, cx| {
            window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke: stroke }), cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
}

fn shortcut(mac: &'static str, windows: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        mac
    } else {
        windows
    }
}

pub(super) fn editor_focused(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    workspace: &Entity<Workspace>,
) {
    update(cx, window, workspace, |workspace, window, cx| {
        let view = workspace.tabs.active().unwrap().read(cx);
        assert!(view.editor.focus_handle(cx).is_focused(window));
    });
}

#[gpui_kit::test]
fn keyboard_outline_activates_clauses_and_returns_to_editor(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let source = b"# Agreement\n#. First\n#. Second";
    let path = fixture(dir.path(), "Draft.folio", source);
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);

    keys(cx, window, shortcut("cmd-shift-l", "ctrl-shift-l"));
    update(cx, window, &workspace, |workspace, window, _| {
        assert!(workspace.outline_focus.is_focused(window));
    });
    keys(cx, window, "down");
    assert_document(cx, &workspace, source, Selection::caret(12), false);
    keys(cx, window, "down");
    assert_document(cx, &workspace, source, Selection::caret(21), false);
    keys(cx, window, "up enter");
    assert_document(cx, &workspace, source, Selection::caret(12), false);
    editor_focused(cx, window, &workspace);
}

#[gpui_kit::test]
fn keyboard_recovery_confines_tab_and_escape_preserves_the_draft(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path(), "Draft.folio", b"Saved");
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let record = update(cx, window, &workspace, |workspace, window, cx| {
        let recovery = workspace.recovery_directory();
        fs::create_dir_all(&recovery).unwrap();
        let record = recovery.join("draft.json");
        crate::recovery::Draft::new(None, b"", b"Recovered".to_vec())
            .write(&record)
            .unwrap();
        workspace.prompt_for_recovery(window, cx);
        record
    });
    let assert_restore_focus = |cx: &mut TestAppContext, expected| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let workspace = workspace.read(cx);
            assert!(workspace.overlay_focus.contains_focused(window, cx));
            assert_eq!(
                workspace.recovery_restore_focus.is_focused(window),
                expected
            );
        })
        .unwrap();
    };
    assert_restore_focus(cx, true);
    keys(cx, window, "tab");
    assert_restore_focus(cx, false);
    keys(cx, window, "tab");
    assert_restore_focus(cx, true);
    keys(cx, window, "shift-tab");
    assert_restore_focus(cx, false);
    keys(cx, window, "escape");
    editor_focused(cx, window, &workspace);
    assert!(record.is_file());
    cx.read(|cx| assert!(workspace.read(cx).overlay.is_none()));
}

#[gpui_kit::test]
fn the_keyboard_moves_the_output_by_page_and_jumps_to_source(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let source = b"First\n[page break]\nSecond";
    let path = fixture(dir.path(), "Draft.folio", source);
    list_document(&path, "annex.fdoc", b"Third");
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    command(cx, window, "Fill the Window with the Output");
    let page = |cx: &mut TestAppContext, expected| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let view = workspace.read(cx).tabs.active().unwrap().read(cx);
            assert!(view.output_focus.is_focused(window));
            assert_eq!(view.output.current_page(), Some(expected));
        })
        .unwrap();
    };
    // The print layout is requested when the output renders the first time.
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.run_until_parked();
    page(cx, 0);
    keys(cx, window, "end");
    page(cx, 2);
    keys(cx, window, "pageup");
    page(cx, 1);
    keys(cx, window, "home");
    page(cx, 0);
    keys(cx, window, "pagedown");
    page(cx, 1);
    keys(cx, window, "enter");
    assert_document(cx, &workspace, source, Selection::caret(19), false);
    editor_focused(cx, window, &workspace);

    command(cx, window, "Fill the Window with the Output");
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.run_until_parked();
    keys(cx, window, "end enter");
    editor_focused(cx, window, &workspace);
    assert_document(cx, &workspace, b"Third", Selection::caret(0), false);
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert_eq!(view.document_file().as_deref(), Some("annex.fdoc"));
    });
}

fn command(cx: &mut TestAppContext, window: AnyWindowHandle, name: &str) {
    keys(cx, window, shortcut("cmd-shift-p", "ctrl-shift-p"));
    cx.simulate_input(window, name);
    keys(cx, window, "enter");
}

fn focused(cx: &mut TestAppContext, window: AnyWindowHandle, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(id.clone()).focused(),
            Some(true),
            "focus for {id:?}"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn keyboard_explorer_opens_folder_and_member_and_returns_from_rename_and_menu(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("Documents");
    let path = fixture(&folder, "Draft.folio", b"Body");
    list_document(&path, "annex.fdoc", b"Annex terms");
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));

    keys(cx, window, shortcut("cmd-shift-o", "ctrl-shift-o"));
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|_| Some(vec![folder.clone()]));
    cx.run_until_parked();
    keys(cx, window, shortcut("cmd-shift-e", "ctrl-shift-e"));
    focused(cx, window, "explorer-navigation");
    keys(cx, window, "down right right down");
    focused(cx, window, "explorer-navigation");
    keys(cx, window, "shift-f10");
    focused(cx, window, "popup-menu");
    keys(cx, window, "escape");
    focused(cx, window, "explorer-navigation");
    keys(cx, window, "f2");
    focused(cx, window, "explorer-rename-document-input");
    keys(cx, window, shortcut("cmd-a", "ctrl-a"));
    cx.simulate_input(window, "Cancelled");
    keys(cx, window, "escape");
    focused(cx, window, "explorer-navigation");
    keys(cx, window, "f2");
    keys(cx, window, shortcut("cmd-a", "ctrl-a"));
    cx.simulate_input(window, "Delivery Annex");
    keys(cx, window, "enter");
    focused(cx, window, "explorer-navigation");
    let folio = folio_package::Folio::open(&path).unwrap();
    assert_eq!(folio.documents()[1].name(), "Delivery Annex");
    assert_eq!(folio_entry(&path, "annex.fdoc"), b"Annex terms");
    keys(cx, window, "enter");
    editor_focused(cx, window, &workspace);
    assert_document(cx, &workspace, b"Annex terms", Selection::caret(0), false);
    keys(cx, window, shortcut("cmd-w", "ctrl-w"));
    cx.read(|cx| assert!(workspace.read(cx).tabs.entries().is_empty()));
    keys(cx, window, shortcut("cmd-shift-e", "ctrl-shift-e"));
    keys(cx, window, "home");
    keys(cx, window, "shift-f10 down down down down enter");
    cx.read(|cx| assert!(workspace.read(cx).tree.is_none()));
}

#[gpui_kit::test]
fn keyboard_numbering_results_take_focus_and_jump_to_the_issue(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let source = b"1. First
3. Payment
5. Delivery";
    let path = fixture(dir.path(), "Draft.folio", source);
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);

    command(cx, window, "Check Numbering");
    keys(cx, window, "down");
    focused(cx, window, ("numbering-issue", 0_usize));
    keys(cx, window, "down");
    focused(cx, window, ("numbering-issue", 1_usize));
    keys(cx, window, "up");
    focused(cx, window, ("numbering-issue", 0_usize));
    keys(cx, window, "enter");
    editor_focused(cx, window, &workspace);
    assert_document(
        cx,
        &workspace,
        source,
        Selection {
            anchor: 9,
            head: 11,
        },
        false,
    );
}

#[gpui_kit::test]
fn keyboard_workspace_search_moves_between_query_and_hits(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("Documents");
    let path = fixture(&folder, "Draft.folio", b"Body");
    let part = b"First payment
Second payment";
    list_document(&path, "annex.fdoc", part);
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &folder);

    keys(cx, window, shortcut("cmd-shift-f", "ctrl-shift-f"));
    focused(cx, window, "search-input");
    cx.simulate_input(window, "payment");
    cx.run_until_parked();
    // The file, its part, and what was found in it.
    keys(cx, window, "down");
    focused(cx, window, "search-file-0");
    keys(cx, window, "down down");
    focused(cx, window, "search-hit-0-0-0");
    keys(cx, window, "down");
    focused(cx, window, "search-hit-0-0-1");
    keys(cx, window, "escape");
    focused(cx, window, "search-input");
    keys(cx, window, "down down down");
    focused(cx, window, "search-hit-0-0-0");
    keys(cx, window, "down enter");
    editor_focused(cx, window, &workspace);
    assert_document(
        cx,
        &workspace,
        part,
        Selection {
            anchor: 21,
            head: 28,
        },
        false,
    );
}

#[gpui_kit::test]
fn keyboard_settings_and_fields_restore_focus_after_dismissal(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Draft.folio");
    let values =
        folio_format::Fields::from_json(br#"{"deal.buyer":"First","deal.seller":"Original"}"#)
            .unwrap();
    folio_package::Folio::create_with_fields(
        &path,
        "{{deal.buyer}} {{deal.seller}}\n",
        &values,
        &[],
    )
    .unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);

    command(cx, window, "Fields");
    focused(cx, window, "fields-table");
    keys(cx, window, "up");
    assert_field_cell(cx, &workspace, 0, "fields-value", false);
    keys(cx, window, "tab");
    assert_field_cell(cx, &workspace, 0, "fields-uses", false);
    command(cx, window, "New Field");
    keys(cx, window, "escape");
    focused(cx, window, "fields-table");

    keys(cx, window, shortcut("cmd-,", "ctrl-,"));
    // The search has the focus, so that typing finds a setting at once.
    cx.simulate_input(window, "theme");
    keys(cx, window, "tab");
    while cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.find("theme").focused() != Some(true)
        })
        .unwrap()
    {
        keys(cx, window, "tab");
    }
    keys(cx, window, "enter");
    focused(cx, window, "popup-menu");
    // Escape closes the menu, then the search, then the settings.
    keys(cx, window, "escape");
    focused(cx, window, "theme");
    keys(cx, window, "escape");
    assert!(workspace.update(cx, |workspace, _| workspace.overlay.is_some()));
    keys(cx, window, "escape");
    assert!(workspace.update(cx, |workspace, _| workspace.overlay.is_none()));
    focused(cx, window, "fields-table");
}

#[gpui_kit::test]
fn keyboard_comments_selects_a_thread_and_tabs_to_reply(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let source = b"Sale terms";
    let path = dir.path().join("Draft.folio");
    let anchor = folio_package::CommentAnchor::at("Sale terms", 0..4).unwrap();
    let note = folio_package::Comment::new("Test".into(), "Check the terms".into()).unwrap();
    let thread = folio_package::CommentThread::new(anchor, note).unwrap();
    let id = thread.id.clone();
    folio_package::Folio::create_with_comments(
        &path,
        "Sale terms",
        &folio_format::Fields::default(),
        &[],
        &[thread],
    )
    .unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);

    keys(cx, window, shortcut("cmd-shift-m", "ctrl-shift-m"));
    keys(cx, window, "down");
    focused(cx, window, "comment-filter");
    keys(cx, window, "down");
    focused(cx, window, format!("comment-select-{id}"));
    keys(cx, window, "enter");
    assert_document(
        cx,
        &workspace,
        source,
        Selection { anchor: 0, head: 4 },
        false,
    );
    update(cx, window, &workspace, |workspace, window, cx| {
        assert!(
            workspace
                .panel_focus(Panel::Comments, cx)
                .contains_focused(window, cx)
        );
    });
    keys(cx, window, "tab");
    focused(cx, window, format!("comment-reply-button-{id}"));
    keys(cx, window, "enter");
    cx.simulate_input(window, "Agreed");
    keys(cx, window, "tab");
    focused(cx, window, "comment-post");
    keys(cx, window, "enter");
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert_eq!(view.comments.threads[0].comments[1].text, "Agreed");
        assert_eq!(view.editor.read(cx).bytes(), source);
    });
    keys(cx, window, "escape");
    editor_focused(cx, window, &workspace);
}

#[gpui_kit::test]
fn keyboard_review_selects_change_from_panel(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(
        dir.path(),
        "Draft.folio",
        b"Delivery shall take one day.\n\nLaw is English.",
    );
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    keys(cx, window, "end");
    cx.simulate_input(window, " agreed");
    command(cx, window, "Compare with Last Save");
    let range = cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        view.review.as_ref().unwrap().items[0].range.clone()
    });
    command(cx, window, "Review Pane");
    // Compare already opened Review; the toggle closes it on the first invocation.
    command(cx, window, "Review Pane");
    keys(cx, window, "down down down");
    focused(cx, window, ("review-select", 0_usize));
    keys(cx, window, "enter");
    editor_focused(cx, window, &workspace);
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert_eq!(view.editor.read(cx).selections()[0].range(), range);
    });
}

#[gpui_kit::test]
fn keyboard_agent_shortcut_focuses_the_composer(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path(), "Draft.folio", b"Delivery terms");
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let composer = update(cx, window, &workspace, |workspace, _, cx| {
        super::agent::connect_fake("", cx);
        workspace.talk().read(cx).composer.clone()
    });
    keys(cx, window, shortcut("cmd-shift-j", "ctrl-shift-j"));
    update(cx, window, &workspace, |workspace, window, cx| {
        assert!(workspace.panel_visible(Panel::Agent, cx));
        assert!(composer.focus_handle(cx).is_focused(window));
    });
    cx.simulate_input(window, "Review");
    cx.read(|cx| assert_eq!(composer.read(cx).value(), "Review"));
    keys(cx, window, "tab");
    focused(cx, window, "agent-model");
    keys(cx, window, "tab");
    focused(cx, window, "agent-dictate");
    keys(cx, window, "tab");
    focused(cx, window, "agent-send");
    keys(cx, window, "shift-tab shift-tab shift-tab");
    update(cx, window, &workspace, |_, window, cx| {
        assert!(composer.focus_handle(cx).is_focused(window));
    });
    keys(cx, window, "escape");
    editor_focused(cx, window, &workspace);
}

#[gpui_kit::test]
fn keyboard_history_traverses_actions_and_restores_version_menu_focus(cx: &mut TestAppContext) {
    use crate::history::Repository;

    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path(), "Draft.folio", b"Earlier terms");
    for args in [
        &["init", "--quiet"][..],
        &["config", "user.name", "Test"][..],
        &["config", "user.email", "test@example.test"][..],
    ] {
        assert!(
            std::process::Command::new("git")
                .current_dir(dir.path())
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    assert!(Repository::Git.commit(&path, "Earlier draft").unwrap());
    write_folio_text(&path, b"Current terms");
    assert!(Repository::Git.commit(&path, "Current draft").unwrap());
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);

    keys(cx, window, shortcut("cmd-shift-h", "ctrl-shift-h"));
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.run_until_parked();
    keys(cx, window, "tab");
    focused(cx, window, "history-save-version");
    keys(cx, window, "enter escape");
    focused(cx, window, "history-save-version");
    keys(cx, window, "down down down");
    focused(cx, window, ("history-version-actions", 1_usize));
    keys(cx, window, "enter");
    focused(cx, window, "popup-menu");
    keys(cx, window, "escape");
    focused(cx, window, ("history-version-actions", 1_usize));
    keys(cx, window, "enter down enter");
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer(&tr("review-direction-baseline"));
    cx.run_until_parked();
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert!(view.review.is_some());
        assert_eq!(view.editor.read(cx).bytes(), b"Current terms");
    });
}

#[gpui_kit::test]
fn keyboard_properties_tabs_to_the_first_value(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path(), "Draft.folio", b"Body");
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    command(cx, window, "Properties");
    focused(cx, window, "properties-tab");
    keys(cx, window, "tab");
    focused(cx, window, "property-value-title");
    keys(cx, window, "enter");
    cx.simulate_input(window, "Lease");
    keys(cx, window, "enter");
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert_eq!(view.field_values(cx).value("title"), Some("Lease"));
        assert!(matches!(
            workspace.read(cx).tabs.active_tab(),
            Some(TabId::Properties(_))
        ))
    });
    keys(cx, window, shortcut("cmd-w", "ctrl-w"));
    editor_focused(cx, window, &workspace);
}

#[gpui_kit::test]
fn keyboard_assets_open_an_image_and_follow_its_document_use(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Draft.folio");
    let source = "Body\n\n![Diagram](assets/diagram.png)";
    let png = crate::images::tests::encoded_image(image::ImageFormat::Png, 1);
    folio_package::Folio::create_with_assets(&path, source, &[("assets/diagram.png".into(), png)])
        .unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);

    command(cx, window, "Show Package in Explorer");
    focused(cx, window, "explorer-navigation");
    keys(cx, window, "down down right right right right enter");
    update(cx, window, &workspace, |workspace, window, _| {
        assert!(matches!(
            workspace.tabs.active_tab(),
            Some(TabId::Image(..))
        ));
        assert!(workspace.auxiliary_focus.is_focused(window));
    });
    keys(cx, window, "tab");
    focused(cx, window, ("image-use", 0_usize));
    keys(cx, window, "enter");
    editor_focused(cx, window, &workspace);
    assert_document(
        cx,
        &workspace,
        source.as_bytes(),
        Selection {
            anchor: 6,
            head: source.len(),
        },
        false,
    );
}

#[gpui_kit::test]
fn keyboard_recovery_scrolls_the_focused_choice_into_view(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    update(cx, window, &workspace, |workspace, window, cx| {
        let recovery = workspace.recovery_directory();
        fs::create_dir_all(&recovery).unwrap();
        for index in 0..18 {
            crate::recovery::Draft::new(None, b"", b"Draft".to_vec())
                .write(&recovery.join(format!("{index}.json")))
                .unwrap();
        }
        workspace.prompt_for_recovery(window, cx);
    });
    keys(cx, window, "shift-tab");
    focused(cx, window, ("discard-draft", 17_usize));
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let button = window.find(("discard-draft", 17_usize)).bounds();
        let scroll = workspace.read(cx).recovery_scroll.bounds();
        assert!(scroll.bottom() >= button.bottom());
        assert!(scroll.top() <= button.top());
    })
    .unwrap();
}

#[gpui_kit::test]
fn command_picker_keeps_input_focus_when_results_scroll(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path(), "Draft.folio", b"Body");
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    keys(cx, window, shortcut("cmd-shift-p", "ctrl-shift-p"));
    let results = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let Some(Overlay::Picker(picker)) = &workspace.read(cx).overlay else {
                panic!("command picker is closed");
            };
            assert!(picker.input.focus_handle(cx).is_focused(window));
            let nodes = window.find_all_by_role(gpui_kit::Role::ListBoxOption);
            let ids: std::collections::HashSet<_> =
                nodes.iter().map(|node| node.path().to_vec()).collect();
            assert_eq!(nodes.len(), ids.len());
            assert_eq!(
                nodes
                    .iter()
                    .filter(|row| row.selected() == Some(true))
                    .count(),
                1
            );
            (ids, picker.scroll.offset().y)
        })
        .unwrap()
    };
    let (before, position) = results(cx);
    for _ in 0..30 {
        keys(cx, window, "down");
    }
    let (after, scrolled) = results(cx);
    assert_eq!(before, after);
    assert!(scrolled < position);
    keys(cx, window, "escape");
    editor_focused(cx, window, &workspace);
    cx.read(|cx| assert!(workspace.read(cx).overlay.is_none()));
}
