use std::{fs, io::Write as _, path::Path};

use folio_package::Folio;
use gpui_kit::TestAppContext;
#[cfg(debug_assertions)]
use gpui_kit::{AppContext as _, Focusable as _, test::TestWindowExt as _};

#[cfg(any(unix, debug_assertions))]
use crate::commands;
use crate::{diagnostics::file_diagnostic, documents::Location, l10n::tr};

use super::{fixture, open_document, open_workspace, update};

fn corrupt_archive(path: &Path, replacement_fields: Option<&[u8]>) {
    let source = fs::File::open(path).unwrap();
    let mut source = zip::ZipArchive::new(source).unwrap();
    let temporary = tempfile::NamedTempFile::new_in(path.parent().unwrap()).unwrap();
    let mut writer = zip::ZipWriter::new(temporary.reopen().unwrap());
    for index in 0..source.len() {
        let mut entry = source.by_index(index).unwrap();
        let name = entry.name().unwrap();
        if replacement_fields.is_none() && name == "text.fdoc" {
            continue;
        }
        writer
            .start_file(name.as_ref(), zip::write::SimpleFileOptions::default())
            .unwrap();
        if let Some(fields) = replacement_fields.filter(|_| name == "settings.json") {
            writer.write_all(fields).unwrap();
        } else {
            std::io::copy(&mut entry, &mut writer).unwrap();
        }
    }
    drop(writer.finish().unwrap());
    // Windows does not replace a file that is still open.
    drop(source);
    temporary.persist(path).unwrap();
}

#[gpui_kit::test]
fn archive_open_errors_show_localised_member_and_location(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    for (name, fields, key, detail) in [
        (
            "Missing.folio",
            None,
            "package-missing-file",
            "Package file “text.fdoc” is missing.",
        ),
        (
            "Invalid.folio",
            Some(b"{\n  nope\n}".as_slice()),
            "package-invalid-fields",
            "Invalid settings.json at line 2, column 3.",
        ),
    ] {
        let path = fixture(directory.path(), name, b"Agreement");
        corrupt_archive(&path, fields);
        let location = Location::folio_document(path.clone(), "text.fdoc");
        let Err(error) = location.load() else {
            panic!("corrupt package opened");
        };
        let diagnostic = file_diagnostic(&error);
        assert_eq!(diagnostic.key, key);
        assert_eq!(diagnostic.render().as_ref(), detail);

        update(cx, window, &workspace, |workspace, window, cx| {
            workspace.open_path(path.clone(), window, cx);
            assert_eq!(
                workspace.status.as_deref(),
                Some(format!("{} · {detail}", path.display()).as_str()),
            );
        });
    }
}

#[gpui_kit::test]
fn a_damaged_folio_opens_as_a_repaired_copy(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    // Without anything to read there is nothing to offer.
    let empty = fixture(directory.path(), "Empty.folio", b"Agreement");
    corrupt_archive(&empty, None);
    let path = fixture(directory.path(), "Deal.folio", b"The Buyer pays 450,000.");
    let mut bytes = fs::read(&path).unwrap();
    let place = bytes.windows(7).position(|place| place == b"450,000");
    bytes[place.unwrap()..][..3].fill(0xff);
    fs::write(&path, &bytes).unwrap();
    for (path, is_offered) in [(empty, false), (path.clone(), true)] {
        update(cx, window, &workspace, |workspace, window, cx| {
            workspace.open_path(path, window, cx);
        });
        cx.run_until_parked();
        assert_eq!(cx.has_pending_prompt(), is_offered);
    }
    cx.simulate_prompt_answer(&tr("repair-open"));
    cx.run_until_parked();
    update(cx, window, &workspace, |workspace, _, cx| {
        let view = workspace.tabs.active().unwrap().read(cx);
        let text = String::from_utf8(view.editor.read(cx).bytes()).unwrap();
        assert_eq!(text, "The Buyer pays \u{fffd}\u{fffd}\u{fffd},000.");
        let messages = &view.exchange_notice.as_ref().unwrap().messages;
        assert_eq!(messages[..], ["Document 1: damaged, first at line 1."]);
        // It is a new folio, to be saved where the user wants.
        assert!(
            view.folio_path()
                .unwrap()
                .ends_with("Deal (repaired).folio")
        );
        assert!(
            !view
                .folio_path()
                .unwrap()
                .starts_with(directory.path().join("Deal"))
        );
        assert_eq!(workspace.status, None);
    });
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[gpui_kit::test]
fn stale_archive_write_has_localised_status(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Draft.folio", b"Original");
    let mut stale = Folio::open(&path).unwrap();
    Folio::open(&path)
        .unwrap()
        .write_main_text(b"Replaced on disk")
        .unwrap();
    let error = stale.write_main_text(b"Stale write").unwrap_err();
    let diagnostic = file_diagnostic(&error);
    assert_eq!(diagnostic.key, "package-changed-on-disk");
    assert_eq!(diagnostic.render().as_ref(), "The folio changed on disk.");

    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    update(cx, window, &workspace, |workspace, _, cx| {
        workspace.file_error(&path, error, cx);
        assert_eq!(
            workspace.status.as_deref(),
            Some(format!("{} · The folio changed on disk.", path.display()).as_str()),
        );
    });
    assert_eq!(
        Folio::open(&path).unwrap().main_text().unwrap(),
        "Replaced on disk"
    );
}

#[cfg(unix)]
#[gpui_kit::test]
fn word_export_rejects_link_with_localised_path(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Draft.folio", b"Agreement");
    let target = directory.path().join("Original.docx");
    let link = directory.path().join("Link.docx");
    fs::write(&target, b"Existing Word file").unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let error = folio_package::write_file(&link, b"New Word file").unwrap_err();
    let diagnostic = file_diagnostic(&error);
    let detail = format!("Package paths cannot use links: “{}”.", link.display());
    assert_eq!(diagnostic.key, "package-link-path");
    assert_eq!(diagnostic.render().as_ref(), detail);

    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::ExportWord);
    cx.simulate_new_path_selection(|_| Some(link.clone()));
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(
            workspace.read(cx).status.as_deref(),
            Some(format!("{} · {detail}", link.display()).as_str()),
        );
    });
    assert_eq!(fs::read(&target).unwrap(), b"Existing Word file");
}

#[test]
fn word_loss_localises_location_and_group() {
    let loss = folio_docx::Loss {
        location: folio_docx::LossLocation::TableParagraph {
            table: 2,
            row: 3,
            cell: 4,
            paragraph: 5,
        },
        other_places: 1,
        kind: folio_docx::LossKind::HiddenTextOmitted,
    };
    assert_eq!(
        crate::diagnostics::word_loss(&loss).as_ref(),
        "Table 2, row 3, cell 4, paragraph 5 and 1 other place — Hidden text was left out."
    );
}

#[test]
fn guarded_document_write_preserves_text_and_comment_sidecars() {
    use folio_package::{Comment, CommentAnchor, CommentThread};

    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Draft.folio", b"Original");
    let folio = Folio::open(&path).unwrap();
    let id = folio.documents()[0].id().to_owned();
    let stamp = folio.file_stamp();
    let location = Location::folio_document(path.clone(), "text.fdoc");

    let edited = "Edited";
    let thread = CommentThread::new(
        CommentAnchor::at(edited, 0..edited.len()).unwrap(),
        Comment::new("Editor".into(), "Review.".into()).unwrap(),
    )
    .unwrap();
    let saved = location
        .write(
            Some(edited.as_bytes()),
            None,
            Some(std::slice::from_ref(&thread)),
            None,
            Some(stamp),
            publish::Publisher::default(),
        )
        .unwrap()
        .map(|saved| saved.stamp);
    let folio = Folio::open(&path).unwrap();
    assert_eq!(saved, Some(folio.file_stamp()));
    assert_eq!(folio.main_text().unwrap(), edited);
    assert_eq!(
        folio.comments(&id).unwrap().as_slice(),
        std::slice::from_ref(&thread)
    );

    let before = fs::read(&path).unwrap();
    let error = location
        .write(
            Some(b"Stale write"),
            None,
            Some(&[]),
            None,
            Some(stamp),
            publish::Publisher::default(),
        )
        .unwrap_err();
    let diagnostic = file_diagnostic(&error);
    assert_eq!(diagnostic.key, "disk-changed");
    assert_eq!(diagnostic.render().as_ref(), "This file changed on disk.");
    assert_eq!(fs::read(&path).unwrap(), before);

    let mut invalid = thread;
    invalid.comments[0].created = "invalid timestamp".into();
    let error = location
        .write(
            None,
            None,
            Some(&[invalid]),
            None,
            saved,
            publish::Publisher::default(),
        )
        .unwrap_err();
    let diagnostic = file_diagnostic(&error);
    assert_eq!(diagnostic.key, "package-invalid-comment");
    assert_eq!(
        diagnostic.render().as_ref(),
        format!("Invalid comment identifier or timestamp in “comments/{id}.json”."),
    );
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn history_diagnostics_localise_invalid_json_and_command_status() {
    use crate::history::HistoryError;

    let source = serde_json::from_str::<serde_json::Value>("{\n  nope\n}").unwrap_err();
    let error = std::io::Error::other(HistoryError::SynckResponse(Some(source)));
    let diagnostic = file_diagnostic(&error);
    assert_eq!(diagnostic.key, "history-invalid-synck-json");
    assert_eq!(
        diagnostic.render().as_ref(),
        "Synck returned invalid JSON at line 2, column 3.",
    );

    let error = std::io::Error::other(HistoryError::CommandFailed(Some(7)));
    let diagnostic = file_diagnostic(&error);
    assert_eq!(diagnostic.key, "history-command-exited");
    assert_eq!(
        diagnostic.render().as_ref(),
        "The history command exited with status 7.",
    );
}
#[cfg(debug_assertions)]
#[gpui_kit::test]
fn missing_reference_pills_and_diagnostics_follow_edits_and_undo(cx: &mut TestAppContext) {
    use folio_format::commands::NumberingIssueKind::UnknownLabel;

    let dir = tempfile::tempdir().unwrap();
    let source = b"#. Payment {#pay}\nSee [](#due) and [**the date**](#due).";
    let fixed = b"#. Payment {#due}\nSee [](#due) and [**the date**](#due).";
    let path = fixture(dir.path(), "Draft.folio", source);
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::CheckNumbering);
    let check = |cx: &mut TestAppContext, missing: bool| {
        cx.read(|cx| {
            let view = workspace.read(cx).tabs.active().unwrap().read(cx);
            let editor = view.editor.read(cx);
            assert_eq!(editor.bytes(), if missing { source } else { fixed });
            let source = editor.snapshot().text();
            let start = source.find("[](#due)").unwrap();
            let label = source.find("the date").unwrap();
            assert_eq!(
                editor.feedback_formatted_line(start),
                if missing {
                    "See [due] and the date."
                } else {
                    "See 1 and the date."
                }
            );
            assert_eq!(
                editor
                    .feedback_inline_tooltip(start..start + "[](#due)".len())
                    .as_deref(),
                if missing {
                    Some("No block has the label #due.")
                } else {
                    Some("#due\nPayment")
                }
            );
            if missing {
                assert_eq!(
                    editor
                        .feedback_inline_tooltip(label..label + "the date".len())
                        .as_deref(),
                    Some("No block has the label #due.")
                );
            }
            let issues = view.syntax.numbering_issues(&Default::default());
            assert_eq!(issues.len(), if missing { 2 } else { 0 });
            assert!(issues.iter().all(|issue| issue.kind == UnknownLabel));
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.try_find(("numbering-issue", 0_usize)).is_some(),
                missing
            );
        })
        .unwrap();
    };
    check(cx, true);
    let offset = "#. Payment {#".len();
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace
            .tabs
            .active()
            .unwrap()
            .read(cx)
            .editor
            .clone()
            .update(cx, |editor, cx| {
                editor.replace_source_range(offset..offset + 3, "due", window, cx);
                editor.focus_handle(cx).focus(window, cx);
            });
    });
    check(cx, false);
    cx.dispatch_action(window, commands::Undo);
    check(cx, true);
    cx.dispatch_action(window, commands::Redo);
    check(cx, false);
}
