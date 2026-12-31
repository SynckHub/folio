use folio_package::{Comment, CommentAnchor, CommentThread, Folio, FolioDocument};

use super::*;
use crate::sending::CommentCount;

const MAIN_TEXT: &str = "#. Sale to {{deal.buyer}}\n#. See [](#gone).\n\nSigned by {{deal.buyer}} and {{deal.seller}}.\n";
const NOTE: &str = "Intro.\n\nDue on {{due}}.\n";

fn thread(text: &str, words: &str, shared: bool) -> CommentThread {
    let at = text.find(words).unwrap();
    let mut thread = CommentThread::new(
        CommentAnchor::at(text, at..at + words.len()).unwrap(),
        Comment::new("Alex".into(), "Confirm this.".into()).unwrap(),
    )
    .unwrap();
    thread.shared = shared;
    thread
}

/// A folio with problems in an open document, a closed one and the page setup.
fn agreement(directory: &Path) -> PathBuf {
    let path = directory.join("Agreement.folio");
    let fields = folio_format::Fields::from_json(
        br#"{"deal.seller": "Elin Voss", "footer": "{{ref}}", "watermark": "DRAFT"}"#,
    )
    .unwrap();
    let mut folio = Folio::create_with_comments(
        &path,
        MAIN_TEXT,
        &fields,
        &[],
        &[
            thread(MAIN_TEXT, "Sale", false),
            thread(MAIN_TEXT, "Signed", true),
        ],
    )
    .unwrap();
    let mut documents = folio.documents().to_vec();
    let mut note = FolioDocument::new("note.fdoc".into()).unwrap();
    note.rename("Side Letter").unwrap();
    documents.push(note.clone());
    folio
        .write_documents_with_comments(
            &documents,
            &[("note.fdoc", NOTE.as_bytes())],
            None,
            &[(note.id(), &[thread(NOTE, "Intro", false)])],
        )
        .unwrap();
    dunce::canonicalize(path).unwrap()
}

fn messages(cx: &mut TestAppContext, workspace: &Entity<Workspace>) -> Vec<(String, usize)> {
    cx.run_until_parked();
    cx.read(|cx| {
        let report = workspace.read(cx).send_report().expect("finished check");
        report
            .problems
            .iter()
            .map(|problem| (problem.message.to_string(), problem.places))
            .collect()
    })
}

#[gpui_kit::test]
fn ready_to_send_lists_every_documents_problems_and_shows_them(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = agreement(directory.path());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    // The check reads unsaved text.
    cx.simulate_input(window, "{{ extra }} ");
    cx.dispatch_action(window, commands::Undo);
    cx.dispatch_action(window, commands::ReadyToSend);
    let problems = [
        ("Unfilled field “deal.buyer”.", 2),
        ("Unresolved cross-reference “gone”.", 1),
        ("Unfilled field “due”.", 1),
        ("Unfilled field “ref”.", 1),
    ]
    .map(|(message, places)| (message.to_owned(), places));
    assert_eq!(messages(cx, &workspace), problems);
    cx.read(|cx| {
        let report = workspace.read(cx).send_report().unwrap();
        assert_eq!(
            report.comments,
            CommentCount {
                sendable: 1,
                internal: 2,
                omitted: 0
            }
        );
        assert_eq!(report.watermark.as_deref(), Some("DRAFT"));
        assert!(report.tracked.is_none());
    });

    // The closed document opens at the blank field, past its BOM and CRLFs.
    click(cx, window, ("send-show", 2_usize));
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert!(workspace.overlay.is_none());
        let view = workspace.tabs.active().unwrap().read(cx);
        assert_eq!(view.document_file().as_deref(), Some("note.fdoc"));
        let editor = view.editor.read(cx);
        assert_eq!(editor.bytes(), NOTE.as_bytes());
        let selection = editor.selections()[0];
        let text = editor.snapshot().text();
        assert_eq!(
            &text[selection.anchor..selection.head.max(selection.anchor)],
            "{{due}}"
        );
    });
}

#[gpui_kit::test]
fn ready_to_send_writes_a_folio_without_internal_comments(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = agreement(directory.path());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.simulate_input(window, "Final ");
    let before = fs::read(&path).unwrap();
    let send = |cx: &mut TestAppContext, name: &str, comments: bool| {
        cx.dispatch_action(window, commands::ReadyToSend);
        cx.run_until_parked();
        click(cx, window, "send-format-folio");
        if !comments {
            click(cx, window, "send-comments");
        }
        click(cx, window, "send-export");
        let copy = directory.path().join(name);
        cx.simulate_new_path_selection(|_| Some(copy.clone()));
        cx.run_until_parked();
        copy
    };
    let shared = |copy: &Path| {
        let folio = Folio::open(copy).unwrap();
        let text = folio.document_text("text.fdoc").unwrap();
        assert!(text.contains("Final "), "unsaved text is sent");
        assert_eq!(folio.document_bytes("note.fdoc").unwrap(), NOTE.as_bytes());
        folio
            .documents()
            .iter()
            .flat_map(|document| folio.comments(document.id()).unwrap())
            .map(|thread| (thread.shared, thread.anchor.quote))
            .collect::<Vec<_>>()
    };
    let copy = send(cx, "To send.folio", true);
    assert_eq!(shared(&copy), [(true, "Signed".to_owned())]);
    let copy = send(cx, "Clean.folio", false);
    assert_eq!(shared(&copy), []);
    // Saving over the working folio would delete the internal comments.
    send(cx, "Agreement.folio", true);
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[gpui_kit::test]
fn mail_merge_makes_one_copy_for_each_row(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Letter.folio");
    let fields = folio_format::Fields::from_json(
        br#"{"client.name": "", "fee": {"type": "number", "value": "5"}, "sender": "Elin"}"#,
    )
    .unwrap();
    let text = "Dear {{client.name}}: {{deal.fee}}, {{sender}}\n";
    Folio::create_with_comments(&path, text, &fields, &[], &[]).unwrap();
    let path = dunce::canonicalize(path).unwrap();
    let saved = fs::read(&path).unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);

    // Without a table it says what is missing.
    cx.dispatch_action(window, commands::MailMerge);
    cx.run_until_parked();
    click(cx, window, "letters-cancel");
    assert_eq!(fs::read(&path).unwrap(), saved);

    let table = "::: table Clients\nName\nFee {number}\n\n| Ana/Eva | 10\n| Ana/Eva | \n:::\n";
    let mut package = sheet_format::Package::open(&path).unwrap();
    package.tabs = vec![sheet_format::TabFile {
        file: "clients.fsheet".into(),
        name: "Clients".into(),
        text: table.into(),
        ..Default::default()
    }];
    package.save(Default::default()).unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("other"));
    open_document(cx, window, &workspace, &path);
    let saved = fs::read(&path).unwrap();

    let folder = directory.path().join("Letters");
    fs::create_dir(&folder).unwrap();
    cx.dispatch_action(window, commands::MailMerge);
    cx.run_until_parked();
    click(cx, window, "letters-words");
    click(cx, window, "letters-make");
    cx.simulate_path_prompt_response(|_| Some(vec![folder.clone()]));
    cx.run_until_parked();
    let words = |name: &str| {
        let bytes = fs::read(folder.join(name)).unwrap();
        let import = folio_docx::import(&bytes).unwrap();
        import.documents[0].source.clone()
    };
    assert!(words("Letter - Ana-Eva.docx").contains("Dear Ana/Eva: 10, Elin"));
    // An empty cell is blank, and not what the document had.
    let second = words("Letter - Ana-Eva 2.docx");
    assert!(
        second.contains("Dear Ana/Eva: ") && !second.contains('5'),
        "{second}"
    );

    cx.dispatch_action(window, commands::MailMerge);
    cx.run_until_parked();
    click(cx, window, "letters-make");
    let pdf = folder.join("All.pdf");
    cx.simulate_new_path_selection(|_| Some(pdf.clone()));
    cx.run_until_parked();
    assert!(fs::read(pdf).unwrap().starts_with(b"%PDF"));
    // The document stays as it was.
    assert_eq!(fs::read(&path).unwrap(), saved);
}
