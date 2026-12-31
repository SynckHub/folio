use crate::{
    commands::Command,
    documents::DocumentResources,
    l10n::tr,
    tests::{click, open_workspace, update},
    workspace::Panel,
};
use folio_editor::Selection;
use folio_package::{Comment, CommentAnchor, CommentThread, Folio};
use gpui_kit::{
    App, AppContext as _, Focusable, SharedString, TestAppContext, test::TestWindowExt as _,
};

#[gpui_kit::test]
fn comment_commands_save_replies_sharing_resolution_and_deletion_without_editing_text(
    cx: &mut TestAppContext,
) {
    let directory = tempfile::tempdir().unwrap();
    let scratch = dunce::canonicalize(directory.path()).unwrap();
    let path = scratch.join("Agreement.folio");
    let source = "Agreement\nThe sale price is £50.\n";
    Folio::create(&path, source).unwrap();
    let data = scratch.join("data");
    let (window, workspace) = open_workspace(cx, &data);
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.change_settings(
            |settings| settings.interface.author = "Alex Counsel".into(),
            window,
            cx,
        );
        workspace.open_path(path.clone(), window, cx);
        let tab = workspace.tabs.active().unwrap().clone();
        let editor = tab.read(cx).editor.clone();
        let at = editor.read(cx).snapshot().text().find("price").unwrap();
        editor.update(cx, |editor, cx| {
            editor.set_selections(vec![Selection::caret(at + 1)], window, cx)
        });
    });
    let shortcut = if cfg!(target_os = "macos") {
        "cmd-alt-m"
    } else {
        "ctrl-alt-m"
    };
    cx.simulate_keystrokes(window, shortcut);
    let id = update(cx, window, &workspace, |workspace, _, cx| {
        assert!(workspace.panel_visible(Panel::Comments, cx));
        let tab = workspace.tabs.active().unwrap().clone();
        let view = tab.read(cx);
        let pending = view.comments.pending.as_ref().unwrap();
        assert_eq!(pending.anchor.quote, "price");
        assert!(!view.dirty);
        pending.id.clone()
    });
    cx.simulate_input(window, "Confirm the amount.");
    click(cx, window, "comment-post");
    update(cx, window, &workspace, |workspace, _, cx| {
        let tab = workspace.tabs.active().unwrap().clone();
        assert!(tab.read(cx).dirty);
        assert!(!tab.read(cx).comments.threads[0].shared);
        assert!(tab.read(cx).comments.composer.is_none());
    });
    let element = |action| SharedString::from(format!("{action}-{id}"));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let row = window.find(element("comment-select"));
        assert_eq!(row.label(), Some("Confirm the amount."));
        assert!(
            row.description()
                .is_some_and(|text| text.contains("Alex Counsel"))
        );
    })
    .unwrap();
    click(cx, window, element("comment-reply-button"));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window
            .within(element("comment-select"))
            .find("inline-comment-composer");
    })
    .unwrap();
    cx.simulate_input(window, "Checked against the schedule.");
    click(cx, window, "comment-post");
    click(cx, window, element("comment-edit"));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press(
            if cfg!(target_os = "macos") {
                "cmd-a"
            } else {
                "ctrl-a"
            },
            cx,
        );
        window.input("Confirm the purchase price.", cx);
        window.click("comment-post", cx);
    })
    .unwrap();
    click(cx, window, element("comment-actions"));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let mut menu = window.within("popup-menu");
        let share = menu
            .find_by_label(&tr("comment-share-in-word"))
            .path()
            .last()
            .unwrap()
            .clone();
        menu.click(share, cx);
    })
    .unwrap();
    update(cx, window, &workspace, |workspace, window, cx| {
        let tab = workspace.tabs.active().unwrap().clone();
        workspace.run(Command::ResolveComment, window, cx);
        workspace.run(Command::Save, window, cx);
        assert!(!tab.read(cx).dirty);
        let editor = tab.read(cx).editor.read(cx);
        assert_eq!(editor.bytes(), source.as_bytes());
        assert!(editor.selections()[0].range().is_empty());
    });
    let folio = Folio::open(&path).unwrap();
    let document_id = folio.documents()[0].id().to_owned();
    let saved = folio.comments(&document_id).unwrap();
    let thread = &saved[0];
    assert_eq!(thread.id, id);
    assert!(thread.shared && thread.resolved);
    assert_eq!(thread.anchor.start, source.find("price").unwrap());
    assert_eq!(thread.comments.len(), 2);
    assert_eq!(thread.comments[0].author, "Alex Counsel");
    assert_eq!(thread.comments[0].text, "Confirm the purchase price.");
    assert_eq!(thread.comments[1].text, "Checked against the schedule.");
    update(cx, window, &workspace, |workspace, window, cx| {
        let tab = workspace.tabs.active().unwrap().clone();
        workspace.run(Command::NextComment, window, cx);
        let editor = tab.read(cx).editor.read(cx);
        let start = editor.snapshot().text().find("price").unwrap();
        assert_eq!(editor.selections()[0].range(), start..start + 5);
        workspace.run(Command::ResolveComment, window, cx);
        assert!(!tab.read(cx).comments.threads[0].resolved);
        workspace.run(Command::Undo, window, cx);
        assert_eq!(tab.read(cx).editor.read(cx).bytes(), source.as_bytes());
        assert!(!tab.read(cx).comments.threads[0].resolved);
        workspace.run(Command::DeleteComment, window, cx);
        assert!(tab.read(cx).dirty);
        workspace.run(Command::Save, window, cx);
        assert!(!tab.read(cx).dirty);
    });
    let folio = Folio::open(&path).unwrap();
    assert!(folio.comments(&document_id).unwrap().is_empty());
    assert_eq!(folio.main_text().unwrap().as_bytes(), source.as_bytes());
}

#[gpui_kit::test]
fn live_comment_anchors_follow_typing_undo_redo_and_reopen(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let scratch = dunce::canonicalize(directory.path()).unwrap();
    let path = scratch.join("Agreement.folio");
    let source = "Agreement\nThe sale price is £50.\n";
    let at = source.find("sale price").unwrap();
    let mut thread = CommentThread::new(
        CommentAnchor::at(source, at..at + 10).unwrap(),
        Comment::new("Alex".into(), "Confirm this.".into()).unwrap(),
    )
    .unwrap();
    thread.shared = true;
    Folio::create_with_comments(
        &path,
        source,
        &Default::default(),
        &[],
        std::slice::from_ref(&thread),
    )
    .unwrap();
    let (window, workspace) = open_workspace(cx, &scratch.join("data"));
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_path(path.clone(), window, cx);
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            let range = editor.comment_range(&thread.id).unwrap();
            assert_eq!(range, 14..24);
            editor.set_selections(
                vec![Selection::caret(range.start + "sale ".len())],
                window,
                cx,
            );
            editor.focus_handle(cx).focus(window, cx);
        });
    });
    cx.simulate_input(window, "final ");
    let expected = "Agreement\nThe sale final price is £50.\n";
    update(cx, window, &workspace, |workspace, window, cx| {
        let tab = workspace.tabs.active().unwrap().clone();
        let check = |source: &str, range, caret, cx: &App| {
            let editor = tab.read(cx).editor.read(cx);
            assert_eq!(editor.bytes(), source.as_bytes());
            assert_eq!(editor.comment_range(&thread.id), Some(range));
            assert_eq!(editor.selections(), [Selection::caret(caret)]);
        };
        check(expected, 14..30, 25, cx);
        workspace.run(Command::Undo, window, cx);
        check(source, 14..24, 19, cx);
        workspace.run(Command::Redo, window, cx);
        check(expected, 14..30, 25, cx);
        let resources = DocumentResources::open(tab.read(cx).location.as_ref()).unwrap();
        let output = workspace.collect_output_sources(tab.read(cx), true, cx);
        let comments = output.comments(&resources, true).unwrap();
        assert_eq!(comments[0][0].anchor.quote, "sale final price");
        workspace.run(Command::Save, window, cx);
        let id = tab.entity_id();
        workspace.forget_tab(id, window, cx);
        workspace.open_path(path.clone(), window, cx);
        let editor = workspace.tabs.active().unwrap().read(cx).editor.read(cx);
        assert_eq!(editor.comment_range(&thread.id), Some(14..30));
    });
    let folio = Folio::open(&path).unwrap();
    let saved = folio.comments(folio.documents()[0].id()).unwrap();
    assert_eq!(saved[0].anchor.quote, "sale final price");
    assert_eq!(
        saved[0].anchor.start,
        expected.find("sale final price").unwrap()
    );
    assert_eq!(folio.main_text().unwrap().as_bytes(), expected.as_bytes());
}

#[gpui_kit::test]
fn loose_text_disables_comment_commands_with_an_explanation(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("notes.txt");
    std::fs::write(&file, "Notes").unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_path(file.clone(), window, cx);
        workspace.run(Command::ShowReviewRibbon, window, cx);
        workspace.run(Command::NewComment, window, cx);
        assert_eq!(workspace.status.as_ref(), Some(&tr("comments-folio-only")));
        assert!(!workspace.tabs.active().unwrap().read(cx).comments_enabled());
        assert!(!workspace.panel_visible(Panel::Comments, cx));
    });
}

#[gpui_kit::test]
fn external_text_changes_reattach_by_quote_and_keep_missing_quotes_detached(
    cx: &mut TestAppContext,
) {
    let directory = tempfile::tempdir().unwrap();
    let scratch = dunce::canonicalize(directory.path()).unwrap();
    let path = scratch.join("Agreement.folio");
    let source = "The price is £50.\nThe sale is final.\n";
    let make = |quote: &str| {
        let start = source.find(quote).unwrap();
        CommentThread::new(
            CommentAnchor::at(source, start..start + quote.len()).unwrap(),
            Comment::new("Alex".into(), "Review.".into()).unwrap(),
        )
        .unwrap()
    };
    let price = make("price");
    let sale = make("sale");
    let mut folio = Folio::create_with_comments(
        &path,
        source,
        &Default::default(),
        &[],
        &[price.clone(), sale.clone()],
    )
    .unwrap();
    let (window, workspace) = open_workspace(cx, &scratch.join("data"));
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_path(path.clone(), window, cx);
    });

    let changed = "Preamble.\nThe price is £50.\nScope changed.\n";
    folio.write_main_text(changed.as_bytes()).unwrap();
    update(cx, window, &workspace, |workspace, window, cx| {
        let tab = workspace.tabs.active().unwrap().clone();
        tab.update(cx, |view, cx| assert!(view.check_disk(window, cx)));
        let editor = tab.read(cx).editor.read(cx);
        let start = editor.snapshot().text().find("price").unwrap();
        assert_eq!(editor.comment_range(&price.id), Some(start..start + 5));
        assert_eq!(editor.comment_range(&sale.id), None);
        workspace.run(Command::Save, window, cx);
        workspace.run(Command::ShowComments, window, cx);
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let row_id = SharedString::from(format!("comment-select-{}", sale.id));
        assert_eq!(
            window.within(row_id).find("comment-quote").label(),
            Some("sale")
        );
    })
    .unwrap();
    let package = Folio::open(&path).unwrap();
    let comments = package.comments(package.documents()[0].id()).unwrap();
    assert_eq!(package.main_text().unwrap().as_bytes(), changed.as_bytes());
    assert_eq!(comments[0].anchor.start, changed.find("price").unwrap());
    assert_eq!(comments[1], sale);
}

#[gpui_kit::test]
fn comment_groups_follow_live_headings_and_order_open_threads_first(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let scratch = dunce::canonicalize(directory.path()).unwrap();
    let path = scratch.join("Agreement.folio");
    let source = "Preamble\n# First\nTerms for the buyer.\nTerms for the seller.\n# Second\nCompletion terms.\n";
    let thread = |quote: &str, body: &str| {
        let start = source.find(quote).unwrap();
        CommentThread::new(
            CommentAnchor::at(source, start..start + quote.len()).unwrap(),
            Comment::new("Alex Counsel".into(), body.into()).unwrap(),
        )
        .unwrap()
    };
    let mut buyer = thread("buyer", "Buyer");
    buyer.resolved = true;
    Folio::create_with_comments(
        &path,
        source,
        &Default::default(),
        &[],
        &[
            thread("Completion", "Completion"),
            buyer,
            thread("Preamble", "Preamble"),
            thread("seller", "Seller"),
        ],
    )
    .unwrap();
    let (window, workspace) = open_workspace(cx, &scratch.join("data"));
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_path(path, window, cx);
        let tab = workspace.tabs.active().unwrap().read(cx);
        let groups = tab.comment_groups(cx);
        assert_eq!(
            groups
                .iter()
                .map(|group| group.label.as_ref())
                .collect::<Vec<_>>(),
            ["Document", "First", "Second"],
        );
        assert_eq!(
            groups[1]
                .threads
                .iter()
                .map(|thread| thread.root.text)
                .collect::<Vec<_>>(),
            ["Seller", "Buyer"],
        );
        assert_eq!(tab.editor.read(cx).bytes(), source.as_bytes());
    });
}
