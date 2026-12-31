use folio_format::Resources;
use folio_package::Folio;

use super::*;

pub(super) fn replace(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    workspace: &Entity<Workspace>,
    before: &str,
    after: &str,
) {
    update(cx, window, workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            let start = editor.snapshot().text().find(before).unwrap();
            assert!(editor.replace_source_range(start..start + before.len(), after, window, cx));
        });
    });
}

#[gpui_kit::test]
fn tracking_captures_unsaved_text_and_keeps_individual_decisions_across_reopen(
    cx: &mut TestAppContext,
) {
    // Folio says the language of this one itself, which is no change.
    cx.update(|cx| cx.set_global(crate::language::Known(["en-US".to_owned()].into())));
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Agreement.folio");
    let source = "The seller shall deliver.\n\nThe buyer shall notify the seller.\n";
    let folio = Folio::create(&path, source).unwrap();
    let id = String::from(folio.documents()[0].id());
    let path = dunce::canonicalize(path).unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.simulate_input(window, "Today, ");
    let snapshot = source.replace(
        "The seller shall deliver",
        "Today, The seller shall deliver",
    );
    cx.dispatch_action(window, commands::TrackChanges);
    review_selection_at_end(cx, window, &workspace);
    assert_review(cx, &workspace, &snapshot, 0, true);
    assert_eq!(super::folio_entry(&path, "text.fdoc"), source.as_bytes());
    assert_eq!(
        Folio::open(&path)
            .unwrap()
            .tracked()
            .unwrap()
            .unwrap()
            .document_text(&id)
            .unwrap()
            .as_deref(),
        Some(snapshot.as_str()),
    );

    cx.dispatch_action(window, commands::ShowPlainText);
    replace(cx, window, &workspace, "seller", "vendor");
    replace(cx, window, &workspace, "notify", "contact");
    let accepted = snapshot.replacen("seller", "vendor", 1);
    let revised = accepted.replace("notify", "contact");
    review_selection_at_end(cx, window, &workspace);
    assert_review(cx, &workspace, &revised, 2, true);
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        let marks = &view.review.as_ref().unwrap().items;
        assert!(marks[0].mark.deleted.as_ref().unwrap().contains("seller"));
        assert!(!marks[0].mark.range.is_empty());
    });

    cx.dispatch_action(window, commands::AcceptChange);
    assert_review(cx, &workspace, &revised, 1, true);
    assert_eq!(
        Folio::open(&path)
            .unwrap()
            .tracked()
            .unwrap()
            .unwrap()
            .document_text(&id)
            .unwrap()
            .as_deref(),
        Some(accepted.as_str()),
    );
    cx.dispatch_action(window, commands::Save);
    cx.dispatch_action(window, commands::CloseTab);
    open_document(cx, window, &workspace, &path);
    review_selection_at_end(cx, window, &workspace);
    assert_review(cx, &workspace, &revised, 1, false);
    cx.dispatch_action(window, commands::RejectChange);
    assert_review(cx, &workspace, &accepted, 0, true);
    cx.dispatch_action(window, commands::Undo);
    assert_review(cx, &workspace, &revised, 1, false);
    cx.dispatch_action(window, commands::Redo);
    assert_review(cx, &workspace, &accepted, 0, true);
    cx.dispatch_action(window, commands::TrackChanges);
    assert!(!cx.has_pending_prompt());
    assert!(Folio::open(&path).unwrap().tracked().unwrap().is_none());
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert!(view.tracking.is_none() && view.review.is_none());
    });
}

#[gpui_kit::test]
fn tracking_moves_existing_redlines_through_typing_undo_and_redo(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Agreement.folio");
    let original =
        "The buyer shall give notice.\n# Payment\nThe seller shall pay supplier costs.\n";
    Folio::create(&path, original).unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::TrackChanges);
    cx.dispatch_action(window, commands::ShowPlainText);
    replace(cx, window, &workspace, "supplier", "vendor");
    cx.dispatch_action(window, commands::Save);

    let before = original.replace("supplier", "vendor");
    let offset = before.find("notice").unwrap();
    update(cx, window, &workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            editor.set_selections(vec![Selection::caret(offset)], window, cx);
        });
    });
    let after = before.replace("notice", "written notice");
    let check = |cx: &mut TestAppContext, text: &str, inserted| {
        let caret = offset + usize::from(inserted) * "written ".len();
        super::assert_document(
            cx,
            &workspace,
            text.as_bytes(),
            Selection::caret(caret),
            inserted,
        );
        let text = folio_editor::normalized_source(text.as_bytes()).unwrap();
        let vendor = text.find("vendor").unwrap();
        cx.read(|cx| {
            let view = workspace.read(cx).tabs.active().unwrap().read(cx);
            let items = &view.review.as_ref().unwrap().items;
            assert_eq!(items.len(), 1 + usize::from(inserted));
            assert_eq!(
                items.last().unwrap().mark.range,
                vendor..vendor + "vendor".len()
            );
        });
    };
    check(cx, &before, false);
    cx.simulate_input(window, "written ");
    check(cx, &after, true);
    cx.dispatch_action(window, commands::Undo);
    check(cx, &before, false);
    cx.dispatch_action(window, commands::Redo);
    check(cx, &after, true);
}

#[gpui_kit::test]
fn stopping_tracking_and_accepting_all_confirm_pending_changes(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Agreement.folio");
    Folio::create(&path, "Agreement\n").unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::TrackChanges);
    cx.simulate_input(window, "Draft ");
    assert!(Folio::open(&path).unwrap().tracked().unwrap().is_some());
    cx.dispatch_action(window, commands::TrackChanges);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer(&tr("cancel"));
    cx.run_until_parked();
    assert!(Folio::open(&path).unwrap().tracked().unwrap().is_some());
    cx.dispatch_action(window, commands::AcceptAllChanges);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer(&tr("accept-all-changes"));
    cx.run_until_parked();
    assert!(Folio::open(&path).unwrap().tracked().unwrap().is_none());
    assert_eq!(super::folio_entry(&path, "text.fdoc"), b"Agreement\n");
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert!(view.tracking.is_none() && view.review.is_none());
        assert_eq!(view.editor.read(cx).bytes(), b"Draft Agreement\n");
    });
}

#[gpui_kit::test]
fn tracking_accepts_and_rejects_fields_and_referenced_assets(cx: &mut TestAppContext) {
    use crate::tracking::ResourceChange;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Agreement.folio");
    let asset = "assets/diagram.png";
    let fields = folio_format::Fields::from_json(br#"{"client":"A"}"#).unwrap();
    Folio::create_with_fields(
        &path,
        "![Diagram](assets/diagram.png)\n",
        &fields,
        &[(asset.into(), b"original".to_vec())],
    )
    .unwrap();
    let path = dunce::canonicalize(path).unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::TrackChanges);
    Folio::open(&path)
        .unwrap()
        .add_asset(asset, b"revised")
        .unwrap();
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.check_documents(window, cx);
        let tab = workspace.tabs.active().unwrap().clone();
        tab.update(cx, |view, cx| {
            assert!(view.commit_field("client", "B", cx));
        });
    });

    let changes = cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        view.tracking
            .as_ref()
            .unwrap()
            .resource_changes(&view.field_values(cx))
    });
    let field = ResourceChange::Field {
        name: "client".into(),
        before: Some(folio_format::FieldValue::text("A")),
        after: Some(folio_format::FieldValue::text("B")),
    };
    let picture = ResourceChange::Asset(asset.into());
    assert_eq!(changes, [field.clone(), picture.clone()]);
    update(cx, window, &workspace, |workspace, window, cx| {
        let tab = workspace.tabs.active().unwrap().clone();
        workspace.decide_tracking_resource(&tab, &field, false, window, cx);
        workspace.decide_tracking_resource(&tab, &picture, true, window, cx);
    });
    let package = Folio::open(&path).unwrap();
    let version = package.tracked().unwrap().unwrap();
    assert_eq!(version.fields().value("client"), Some("A"));
    assert_eq!(version.asset(asset).unwrap(), b"revised");
    cx.dispatch_action(window, commands::Undo);
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert_eq!(view.field_values(cx).value("client"), Some("B"));
    });
    cx.dispatch_action(window, commands::Redo);
    Folio::open(&path).unwrap().remove_asset(asset).unwrap();
    update(cx, window, &workspace, |workspace, window, cx| {
        let tab = workspace.tabs.active().unwrap().clone();
        workspace.decide_tracking_resource(&tab, &picture, false, window, cx);
    });
    assert_eq!(
        Folio::open(&path).unwrap().asset(asset).unwrap(),
        b"revised"
    );
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert!(
            view.tracking
                .as_ref()
                .unwrap()
                .resource_changes(&view.field_values(cx))
                .is_empty()
        );
    });
    update(cx, window, &workspace, |workspace, window, cx| {
        let tab = workspace.tabs.active().unwrap().clone();
        tab.update(cx, |view, cx| {
            assert!(view.commit_field("client", "B", cx));
        });
        workspace.decide_tracking_resource(&tab, &field, true, window, cx);
    });
    assert_eq!(
        Folio::open(&path)
            .unwrap()
            .tracked()
            .unwrap()
            .unwrap()
            .fields()
            .value("client"),
        Some("B"),
    );
}

#[gpui_kit::test]
fn tracking_uses_each_open_documents_text_after_a_rename(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Agreement.folio");
    let mut folio = Folio::create(&path, "Agreement\n").unwrap();
    let path = dunce::canonicalize(path).unwrap();
    let id = String::from(folio.documents()[0].id());
    let mut documents = folio.documents().to_vec();
    let mut schedule = folio_package::FolioDocument::new("fees.fdoc".into()).unwrap();
    schedule.rename("Fees").unwrap();
    documents.push(schedule.clone());
    folio
        .write_documents(&documents, &[("fees.fdoc", b"The fee is fixed.\n")], None)
        .unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let open_schedule = |cx: &mut TestAppContext| {
        update(cx, window, &workspace, |workspace, window, cx| {
            let id = workspace
                .open_folio_document(&path, "fees.fdoc", window, cx)
                .unwrap();
            workspace.activate_tab(TabId::Document(id), window, cx);
        });
    };
    open_schedule(cx);
    replace(cx, window, &workspace, "fixed", "variable");
    cx.dispatch_action(window, commands::TrackChanges);
    let tracked = Folio::open(&path).unwrap().tracked().unwrap().unwrap();
    assert_eq!(
        tracked.document_text(&id).unwrap().as_deref(),
        Some("Agreement\n")
    );
    assert_eq!(
        tracked.document_text(schedule.id()).unwrap().as_deref(),
        Some("The fee is variable.\n"),
    );
    replace(cx, window, &workspace, "variable", "negotiable");
    cx.dispatch_action(window, commands::Save);
    cx.dispatch_action(window, commands::CloseTab);

    schedule.rename("Fees and expenses").unwrap();
    documents[1] = schedule.clone();
    let mut folio = Folio::open(&path).unwrap();
    folio.write_documents(&documents, &[], None).unwrap();
    open_schedule(cx);
    review_selection_at_end(cx, window, &workspace);
    assert_review(cx, &workspace, "The fee is negotiable.\n", 1, false);
    cx.dispatch_action(window, commands::AcceptChange);
    assert_review(cx, &workspace, "The fee is negotiable.\n", 0, false);
    assert_eq!(
        Folio::open(&path)
            .unwrap()
            .tracked()
            .unwrap()
            .unwrap()
            .document_text(schedule.id())
            .unwrap()
            .as_deref(),
        Some("The fee is negotiable.\n"),
    );
}

#[gpui_kit::test]
fn tracked_text_and_fields_export_as_word_revisions(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Agreement.folio");
    Folio::create(&path, "The seller shall deliver.\n").unwrap();
    let path = dunce::canonicalize(path).unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);

    // Without a tracked version there is nothing to mark.
    let enabled = |cx: &mut TestAppContext, expected: bool| {
        cx.dispatch_action(window, commands::ShowFileRibbon);
        cx.update_window(window, |_, window, cx| {
            window.within("ribbon").click("ribbon-export", cx);
            let item = window
                .within("popup-menu")
                .find_by_label("Word with Tracked Changes…");
            assert_eq!(item.disabled() != Some(true), expected);
            window.press("escape", cx);
        })
        .unwrap();
    };
    enabled(cx, false);
    cx.dispatch_action(window, commands::ExportWordChanges);
    cx.run_until_parked();
    assert!(!cx.did_prompt_for_new_path());

    cx.dispatch_action(window, commands::TrackChanges);
    cx.run_until_parked();
    enabled(cx, true);
    replace(cx, window, &workspace, "seller", "vendor");
    let word = directory.path().join("Redline.docx");
    cx.dispatch_action(window, commands::ExportWordChanges);
    cx.simulate_new_path_selection(|_| Some(word.clone()));
    cx.run_until_parked();

    let imported = folio_docx::import(&fs::read(word).unwrap()).unwrap();
    assert_eq!(imported.documents[0].source, "The vendor shall deliver.\n");
    assert_eq!(
        imported.earlier.unwrap().documents[0].source,
        "The seller shall deliver.\n"
    );
    assert!(Folio::open(&path).unwrap().tracked().unwrap().is_some());
}

#[gpui_kit::test]
fn a_word_file_with_tracked_changes_opens_with_them_to_decide(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let before = "The seller shall pay £50.\nThe buyer shall notify the seller.\n";
    let after = "The vendor shall pay £50.\nThe buyer shall notify the seller today.\n";
    let resources = Folio::create(&directory.path().join("Empty.folio"), "").unwrap();
    let word = folio_docx::export_redline(
        &[(None, &folio_format::parse(after))],
        &resources,
        &[],
        &folio_docx::Original {
            documents: &[(None, &folio_format::parse(before))],
            resources: &resources,
            added: &[],
            removed: &[],
            author: "Dana Lee",
            date: "2026-12-01T09:00:00Z",
        },
    )
    .unwrap();
    let word = fixture(directory.path(), "Returned.docx", &word.bytes);
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    cx.dispatch_action(window, commands::OpenFile);
    cx.simulate_path_prompt_response(|_| Some(vec![word.clone()]));
    cx.run_until_parked();

    let path = cx.read(|cx| {
        let tab = workspace.read(cx).tabs.active().unwrap().read(cx);
        tab.folio_path().unwrap()
    });
    assert!(!word.with_extension("folio").exists());
    let tracked = |path: &Path| Folio::open(path).unwrap().tracked().unwrap();
    assert_eq!(tracked(&path).unwrap().label(), "Changes by Dana Lee");
    review_selection_at_end(cx, window, &workspace);
    assert_review(cx, &workspace, after, 2, false);

    // The changes that go back to Word are of who made them.
    replace(cx, window, &workspace, "£50", "£60");
    let word_again = directory.path().join("Again.docx");
    cx.dispatch_action(window, commands::ExportWordChanges);
    cx.simulate_new_path_selection(|_| Some(word_again.clone()));
    cx.run_until_parked();
    let again = folio_docx::import(&fs::read(&word_again).unwrap()).unwrap();
    let names = |document: &folio_docx::ImportedDocument| -> Vec<(String, String)> {
        let spans = document.added.iter();
        spans
            .map(|span| {
                let words = document.source[span.range.clone()].to_owned();
                (words, span.author.name().to_owned())
            })
            .collect()
    };
    let me = cx.read(|cx| {
        let settings = cx.global::<shell::settings::Interface>();
        settings.comment_author().to_string()
    });
    let [dana, me] = ["Dana Lee", &me].map(|name| move |word: &str| (word.into(), name.into()));
    assert_eq!(
        names(&again.documents[0]),
        [dana("vendor"), me("60"), dana(" today")]
    );
    assert_eq!(
        names(&again.earlier.unwrap().documents[0]),
        [dana("seller"), me("50")]
    );
    cx.dispatch_action(window, commands::Undo);
    assert_review(cx, &workspace, after, 2, false);

    // Keep the first change and refuse the second.
    cx.dispatch_action(window, commands::AcceptChange);
    assert_review(cx, &workspace, after, 1, false);
    cx.dispatch_action(window, commands::RejectChange);
    let decided = "The vendor shall pay £50.\nThe buyer shall notify the seller.\n";
    assert_review(cx, &workspace, decided, 0, true);
    cx.dispatch_action(window, commands::Undo);
    assert_review(cx, &workspace, after, 1, false);

    // Importing again and refusing everything gives the text before the changes.
    cx.dispatch_action(window, commands::OpenFile);
    cx.simulate_path_prompt_response(|_| Some(vec![word.clone()]));
    cx.run_until_parked();
    review_selection_at_end(cx, window, &workspace);
    assert_review(cx, &workspace, after, 2, false);
    cx.dispatch_action(window, commands::RejectAllChanges);
    cx.run_until_parked();
    assert_review(cx, &workspace, before, 0, true);
}

#[gpui_kit::test]
fn each_change_says_who_made_it_also_after_undo_decisions_and_reopening(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Agreement.folio");
    let earlier = "The seller shall deliver.\nThe buyer shall notify.\nThe fee is £50.\n";
    let mut folio = Folio::create(&path, earlier).unwrap();
    let documents = folio.documents().to_vec();
    folio
        .create_tracked(
            folio_package::VersionSource::Tracking,
            "Tracked version",
            &documents,
            &Default::default(),
            &Default::default(),
        )
        .unwrap();
    folio.set_author("Ana");
    let of_ana = earlier.replace("seller", "vendor").replace("£50", "£70");
    folio.write_main_text(of_ana.as_bytes()).unwrap();
    let path = dunce::canonicalize(path).unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.change_settings(
            |settings| settings.interface.author = "Alex Counsel".into(),
            window,
            cx,
        );
    });
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::ShowPlainText);
    let who = |cx: &mut TestAppContext| -> Vec<String> {
        cx.run_until_parked();
        cx.read(|cx| {
            let view = workspace.read(cx).tabs.active().unwrap().read(cx);
            let items = 0..view.review.as_ref().unwrap().items.len();
            items
                .map(|item| view.change_by(item).unwrap_or_default().to_string())
                .collect()
        })
    };
    let [ana, alex] = ["Ana · Just now", "Alex Counsel · Just now"].map(str::to_owned);
    assert_eq!(who(cx), [&ana, &ana].map(Clone::clone));

    replace(cx, window, &workspace, "notify", "contact");
    assert_eq!(who(cx), [&ana, &alex, &ana].map(Clone::clone));
    // Undo gives back the words with the name of who wrote them.
    replace(cx, window, &workspace, "vendor", "");
    assert_eq!(who(cx)[0], ana);
    cx.dispatch_action(window, commands::Undo);
    assert_eq!(who(cx), [&ana, &alex, &ana].map(Clone::clone));
    replace(cx, window, &workspace, "vendor", "vendor and its agent");
    let both = "Ana, Alex Counsel · Just now";
    assert_eq!(who(cx)[0], both);

    // The others keep their names when one is accepted or rejected.
    let names = who(cx);
    let fee = names.len() - 1;
    let decide = |cx: &mut TestAppContext, accept: bool, item: usize| {
        update(cx, window, &workspace, |workspace, window, cx| {
            let tab = workspace.tabs.active().unwrap().clone();
            workspace.decide_tracking_text(&tab, accept, false, Some(item), window, cx);
        });
    };
    decide(cx, true, fee);
    assert_eq!(who(cx), names[..fee]);
    decide(cx, false, fee - 1);
    let left = who(cx);
    assert_eq!(left, names[..fee - 1]);
    cx.dispatch_action(window, commands::Save);
    cx.dispatch_action(window, commands::CloseTab);
    open_document(cx, window, &workspace, &path);
    assert_eq!(who(cx), left);
}

#[gpui_kit::test]
fn numbers_that_follow_a_new_clause_are_counted_and_not_listed(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Agreement.folio");
    let before = "1. Supply\n1.1 Goods\n2. Price\n2.1 Tax\n3. Law\n";
    let after =
        "1. Supply\n1.1 Goods\n2. New delivery\n3. Price\n3.1 Tax\n4. New notices\n5. Law\n";
    let mut folio = Folio::create(&path, after).unwrap();
    let documents = folio.documents().to_vec();
    let fields = folio.fields().cloned().unwrap_or_default();
    let texts = [(documents[0].file().to_owned(), before.as_bytes().to_vec())].into();
    folio
        .create_tracked(
            folio_package::VersionSource::Word,
            "Changes by Dana Lee",
            &documents,
            &texts,
            &fields,
        )
        .unwrap();
    let path = dunce::canonicalize(path).unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let state = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        cx.read(|cx| {
            let view = workspace.read(cx).tabs.active().unwrap().read(cx);
            let tracked = Folio::open(&path).unwrap().tracked().unwrap().unwrap();
            (
                String::from_utf8(view.editor.read(cx).bytes()).unwrap(),
                tracked.document_text(documents[0].id()).unwrap().unwrap(),
                view.review.as_ref().unwrap().count().to_string(),
            )
        })
    };
    let both = |live: &str, earlier: &str, count: &str| {
        (live.to_owned(), earlier.to_owned(), count.to_owned())
    };
    let opened = both(after, before, "2 changes · 3 changed numbers");
    assert_eq!(state(cx), opened);

    // Without the first new clause, the others move back by one.
    let decide = |cx: &mut TestAppContext, accept: bool, item: usize| {
        update(cx, window, &workspace, |workspace, window, cx| {
            let tab = workspace.tabs.active().unwrap().clone();
            workspace.decide_tracking_text(&tab, accept, false, Some(item), window, cx);
        });
    };
    decide(cx, false, 0);
    let rejected = "1. Supply\n1.1 Goods\n2. Price\n2.1 Tax\n3. New notices\n4. Law\n";
    assert_eq!(
        state(cx),
        both(rejected, before, "1 change · 1 changed number")
    );
    cx.dispatch_action(window, commands::Undo);
    assert_eq!(state(cx), opened);
    cx.dispatch_action(window, commands::Redo);
    cx.dispatch_action(window, commands::Undo);

    // Accepting it moves them in the earlier version too.
    decide(cx, true, 0);
    let accepted = "1. Supply\n1.1 Goods\n2. New delivery\n3. Price\n3.1 Tax\n4. Law\n";
    assert_eq!(
        state(cx),
        both(after, accepted, "1 change · 1 changed number")
    );
    decide(cx, false, 0);
    assert_eq!(state(cx), both(accepted, accepted, "0 changes"));
}

#[gpui_kit::test]
fn rejecting_every_change_gives_the_original_numbers(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Agreement.folio");
    let source = "8. Supply\n9. Price\n   9.1 Tax\n10. Law\n";
    Folio::create(&path, source).unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::TrackChanges);
    replace(
        cx,
        window,
        &workspace,
        "9. Price\n   9.1 Tax\n10. Law",
        "9. Delivery\n10. Price\n    10.1 Tax\n11. Law",
    );
    cx.run_until_parked();
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        let review = view.review.as_ref().unwrap();
        assert_eq!(review.items.len(), 1, "{}", review.count());
        assert_eq!(review.renumbered(), 3);
    });
    cx.dispatch_action(window, commands::RejectAllChanges);
    cx.run_until_parked();
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert_eq!(view.editor.read(cx).bytes(), source.as_bytes());
    });
}

#[gpui_kit::test]
fn accepting_a_suggestion_in_a_tracked_document_is_one_step_that_stays_unsaved(
    cx: &mut TestAppContext,
) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Agreement.folio");
    let source = "1. The buyer pays the fee.\n2. The seller insures the goods.\n3. The seller delivers the goods.\n4. The seller insures the goods.\n5. Either party may end this agreement.\n";
    Folio::create(&path, source).unwrap();
    let path = dunce::canonicalize(path).unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::TrackChanges);
    cx.dispatch_action(window, commands::ShowPlainText);
    replace(cx, window, &workspace, "fee.", "fee in euros.");
    replace(
        cx,
        window,
        &workspace,
        "4. The seller insures the goods.",
        "",
    );
    cx.dispatch_action(window, commands::Save);
    let saved = source
        .replace("fee.", "fee in euros.")
        .replace("4. The seller insures the goods.", "");
    let accepted = saved.replace("delivers", "ships");
    let text = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            let view = workspace.read(cx).tabs.active().unwrap().read(cx);
            (
                String::from_utf8(view.editor.read(cx).bytes()).unwrap(),
                view.dirty,
            )
        })
    };
    assert_eq!(text(cx), (saved.clone(), false));

    update(cx, window, &workspace, |workspace, window, cx| {
        let tab = workspace.tabs.active().unwrap().clone();
        tab.update(cx, |view, cx| {
            super::agent::connect_fake("", cx);
            let editor = view.editor.read(cx);
            let sent = view.suggestions.working_copy(editor);
            let mut new = sent.clone();
            new.text = new.text.replace("delivers", "ships");
            let mut given = crate::agent_ui::Given::new(editor, sent);
            view.show_agent_copy(&mut given, new, window, cx);
            view.decide_agent(Some(0), true, window, cx);
        });
    });
    cx.run_until_parked();
    assert_eq!(text(cx), (accepted.clone(), true));
    cx.dispatch_action(window, commands::Undo);
    cx.run_until_parked();
    assert_eq!(text(cx), (saved.clone(), false));
    cx.dispatch_action(window, commands::Redo);
    cx.run_until_parked();
    assert_eq!(text(cx), (accepted, true));
}

#[gpui_kit::test]
fn a_change_far_down_the_list_shows_its_card_when_gone_to(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Agreement.folio");
    let clauses = |verb: &str| -> String {
        (1..=60)
            .map(|clause| format!("#. The seller {verb} deliver lot {clause}.\n"))
            .collect()
    };
    Folio::create(&path, &clauses("must")).unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::TrackChanges);
    let editor = cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        view.editor.clone()
    });
    update(cx, window, &workspace, |_, window, cx| {
        editor.update(cx, |editor, cx| {
            let length = editor.snapshot().text().len();
            assert!(editor.replace_source_range(0..length, &clauses("shall"), window, cx));
        });
    });
    cx.run_until_parked();
    cx.dispatch_action(window, commands::ToggleReview);
    let shown = |cx: &mut TestAppContext, index: usize| {
        cx.update_window(window, |_, window, cx| {
            for _ in 0..3 {
                window.render_frame(cx);
            }
            window
                .try_find(("review-select", index))
                .is_some_and(|card| card.visible())
        })
        .unwrap()
    };
    assert!(shown(cx, 0) && !shown(cx, 59));
    // Before the first change comes the last one.
    cx.dispatch_action(window, commands::PreviousChange);
    cx.run_until_parked();
    assert!(shown(cx, 59) && !shown(cx, 0));
}

#[gpui_kit::test]
fn the_change_at_the_caret_is_the_one_that_is_decided(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Lease.folio");
    Folio::create(&path, "The rent is 1,600 euros a month.\n").unwrap();
    let path = dunce::canonicalize(path).unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::TrackChanges);
    replace(cx, window, &workspace, " euros", "");
    replace(cx, window, &workspace, "month.", "month. Paid early.");
    let now = "The rent is 1,600 a month. Paid early.\n";
    let tab = cx.read(|cx| workspace.read(cx).tabs.active().unwrap().clone());
    let editor = cx.read(|cx| tab.read(cx).editor.clone());
    let at = now.find("early").unwrap();
    cx.update_window(window, |_, window, cx| {
        editor.update(cx, |editor, cx| {
            editor.set_selections(vec![Selection::caret(at)], window, cx);
        });
    })
    .unwrap();
    let left = |cx: &TestAppContext| {
        cx.read(|cx| {
            let view = tab.read(cx);
            let items = &view.review.as_ref().unwrap().items;
            (view.editor.read(cx).snapshot().text(), items.len())
        })
    };
    cx.dispatch_action(window, commands::RejectChange);
    let decided = "The rent is 1,600 a month.\n".to_owned();
    assert_eq!(left(cx), (decided.clone(), 1));
    // With the caret on no change, it is the one that is left.
    cx.dispatch_action(window, commands::AcceptChange);
    assert_eq!(left(cx), (decided, 0));
}
