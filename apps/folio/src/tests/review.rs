use std::{fs, process::Command as Process};

use folio_package::{Folio, FolioDocument};
use gpui_kit::{AppContext as _, TestAppContext, test::TestWindowExt};

use crate::{commands, history::Repository, l10n::tr, workspace::Panel};

use super::{assert_review, open_document, open_workspace, review_selection_at_end, update};

#[gpui_kit::test]
fn compare_matches_the_active_member_by_id_and_limits_review_edits_to_it(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("repo");
    fs::create_dir(&repo).unwrap();
    let git = |args: &[&str]| {
        let output = Process::new("git")
            .current_dir(&repo)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "--quiet"]);
    git(&["config", "user.name", "Test"]);
    git(&["config", "user.email", "test@example.test"]);

    let path = repo.join("Live.folio");
    let returned = temp.path().join("Returned.folio");
    let missing = temp.path().join("Missing.folio");
    let main = "Main agreement.\n";
    let main_draft = "Draft main agreement.\n";
    let earlier = "The vendor shall deliver.\n\nThe buyer shall contact the seller.\n";
    let live = "The seller shall deliver.\n\nThe buyer shall notify the seller.\n";
    let mut folio = Folio::create(&path, main).unwrap();
    let old_file = folio.add_document("Annex", earlier.as_bytes()).unwrap();
    folio.add_asset("assets/attachment.txt", b"v1").unwrap();
    assert!(Repository::Git.commit(&path, "Earlier draft").unwrap());
    folio.save_copy(&returned, None).unwrap();

    let main_entry = folio.documents()[0].clone();
    let mut annex = serde_json::to_value(&folio.documents()[1]).unwrap();
    let new_file = "schedule.fdoc";
    annex["file"] = new_file.into();
    let mut annex: FolioDocument = serde_json::from_value(annex).unwrap();
    annex.rename("Delivery Schedule").unwrap();
    folio
        .write_documents(
            &[annex, main_entry.clone()],
            &[(new_file, live.as_bytes())],
            None,
        )
        .unwrap();
    assert_ne!(old_file, new_file);
    folio.add_asset("assets/attachment.txt", b"v2").unwrap();

    let replacement = FolioDocument::new(new_file.into()).unwrap();
    folio
        .save_copy_with_documents(&missing, &[main_entry, replacement], &[], None)
        .unwrap();
    let disk = fs::read(&path).unwrap();
    let (window, workspace) = open_workspace(cx, &temp.path().join("data"));
    let main_id = update(cx, window, &workspace, |workspace, window, cx| {
        let main_id = workspace
            .open_folio_document(&path, "text.fdoc", window, cx)
            .unwrap();
        let editor = workspace.tabs.get(main_id).unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            assert!(editor.replace_source_range(0..1, "Draft m", window, cx));
        });
        let id = workspace
            .open_folio_document(&path, new_file, window, cx)
            .unwrap();
        workspace.activate(id, window, cx);
        workspace.tabs.get(id).unwrap().update(cx, |view, cx| {
            assert!(view.commit_field("title", "Current title", cx));
        });
        main_id
    });

    let assert_package = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            let workspace = workspace.read(cx);
            assert!(workspace.panel_visible(Panel::Review, cx));
            let annex = workspace.tabs.active().unwrap().read(cx);
            let notes = &annex.review_notes;
            assert!(!notes.missing_member);
            assert!(
                notes.package.documents,
                "the main editor contains an unsaved change"
            );
            assert!(notes.package.order);
            assert!(notes.package.names);
            assert!(notes.package.fields);
            assert!(notes.package.assets, "same path and size, different bytes");
            let items = &annex.review.as_ref().unwrap().items;
            assert_eq!(items.len(), 2);
            // The earlier text is what changes, unless it is proposed.
            let words = |index: usize| {
                let item = &items[index];
                let mut words = [item.before.as_deref(), item.after.as_deref()];
                words.sort();
                words
            };
            assert_eq!(words(0), [Some("seller"), Some("vendor")]);
            assert_eq!(words(1), [Some("contact"), Some("notify")]);
        });
    };

    cx.dispatch_action(window, commands::CompareLastSave);
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        let view = workspace.tabs.active().unwrap().read(cx);
        assert!(view.review.as_ref().unwrap().items.is_empty());
        assert!(view.review_notes.package.documents);
        assert!(view.review_notes.package.fields);
        assert!(!view.review_notes.package.order);
        assert!(!view.review_notes.package.assets);
    });

    cx.dispatch_action(window, commands::CompareHead);
    cx.run_until_parked();
    assert_package(cx);

    cx.dispatch_action(window, commands::CompareFile);
    cx.simulate_path_prompt_response(|_| Some(vec![returned]));
    cx.run_until_parked();
    cx.simulate_prompt_answer(&tr("review-direction-proposal"));
    cx.run_until_parked();
    assert_package(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.find("review-package-changes");
    })
    .unwrap();

    let check = |cx: &mut TestAppContext, source, changes| {
        assert_review(cx, &workspace, source, changes, true);
        cx.read(|cx| {
            let main = workspace.read(cx).tabs.get(main_id).unwrap().read(cx);
            assert_eq!(main.editor.read(cx).bytes(), main_draft.as_bytes());
        });
        assert_eq!(fs::read(&path).unwrap(), disk);
    };
    review_selection_at_end(cx, window, &workspace);
    check(cx, live, 2);
    let accepted = live.replacen("seller", "vendor", 1);
    for (command, source, changes) in [
        (commands::Command::AcceptChange, accepted.as_str(), 1),
        (commands::Command::RejectChange, accepted.as_str(), 0),
        (commands::Command::Undo, accepted.as_str(), 1),
        (commands::Command::Undo, live, 2),
        (commands::Command::Redo, accepted.as_str(), 1),
        (commands::Command::Redo, accepted.as_str(), 0),
    ] {
        update(cx, window, &workspace, |workspace, window, cx| {
            workspace.run(command, window, cx)
        });
        check(cx, source, changes);
    }

    cx.dispatch_action(window, commands::CompareFile);
    cx.simulate_path_prompt_response(|_| Some(vec![missing]));
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert!(workspace.panel_visible(Panel::Review, cx));
        let view = workspace.tabs.active().unwrap().read(cx);
        assert!(view.review_notes.missing_member);
        assert!(view.review.is_none());
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.find("review-missing-member");
    })
    .unwrap();
    cx.dispatch_action(window, commands::StopComparing);
    cx.read(|cx| {
        assert!(
            !workspace
                .read(cx)
                .tabs
                .active()
                .unwrap()
                .read(cx)
                .review_notes
                .missing_member
        );
    });
}

#[gpui_kit::test]
fn compares_a_loose_file_as_a_whole(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("Draft.txt");
    let other = temp.path().join("Earlier.fdoc");
    fs::write(&path, "The buyer shall notify the seller.\r\n").unwrap();
    fs::write(&other, "The buyer shall contact the seller.\r\n").unwrap();
    let (window, workspace) = open_workspace(cx, &temp.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::CompareFile);
    cx.simulate_path_prompt_response(|_| Some(vec![other]));
    cx.run_until_parked();
    cx.simulate_prompt_answer(&tr("review-direction-baseline"));
    cx.run_until_parked();
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        let items = &view.review.as_ref().unwrap().items;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].before.as_deref(), Some("contact"));
        assert_eq!(items[0].after.as_deref(), Some("notify"));
    });
    review_selection_at_end(cx, window, &workspace);
    cx.dispatch_action(window, commands::RejectChange);
    assert_review(
        cx,
        &workspace,
        "The buyer shall contact the seller.\r\n",
        0,
        true,
    );
    cx.dispatch_action(window, commands::Undo);
    assert_review(
        cx,
        &workspace,
        "The buyer shall notify the seller.\r\n",
        1,
        false,
    );
    cx.dispatch_action(window, commands::Redo);
    assert_review(
        cx,
        &workspace,
        "The buyer shall contact the seller.\r\n",
        0,
        true,
    );
}
