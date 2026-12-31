use folio_package::{Folio, FolioDocument};

use super::*;

const MAIN_TEXT: &str = "#. Definitions\n   #. **“Sale Shares”** means the shares.\n   \
    #. **“Buyer”** means {{deal.buyer}}.\n#. The Buyer takes a Security Interest.\n";
const NOTE: &str = "Intro.\n\n**“Buyer”** means A. **“Seller”** means B.\n\
    The Sellers give no Security Interest.\n";

fn agreement(directory: &Path) -> PathBuf {
    let path = directory.join("Agreement.folio");
    let mut folio = Folio::create(&path, MAIN_TEXT).unwrap();
    let mut documents = folio.documents().to_vec();
    let mut note = FolioDocument::new("note.fdoc".into()).unwrap();
    note.rename("Side Letter").unwrap();
    documents.push(note);
    folio
        .write_documents(&documents, &[("note.fdoc", NOTE.as_bytes())], None)
        .unwrap();
    dunce::canonicalize(path).unwrap()
}

/// The document in front and the words selected in it.
fn selected(cx: &mut TestAppContext, workspace: &Entity<Workspace>) -> (String, String) {
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        let editor = view.editor.read(cx);
        let selection = editor.selections()[0];
        let text = editor.snapshot().text();
        (
            view.document_file().unwrap(),
            text[selection.anchor..selection.head].to_owned(),
        )
    })
}

fn caret(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    workspace: &Entity<Workspace>,
    at: &str,
) {
    update(cx, window, workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            let at = editor.snapshot().text().find(at).unwrap();
            editor.set_selections(vec![Selection::caret(at)], window, cx);
        });
    });
}

#[gpui_kit::test]
fn terms_are_followed_across_the_documents_of_a_folio(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = agreement(directory.path());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let bytes = fs::read(&path).unwrap();

    // A use leads to its definition.
    caret(cx, window, &workspace, "Buyer takes");
    cx.dispatch_action(window, commands::GoToDefinition);
    assert_eq!(
        selected(cx, &workspace),
        ("text.fdoc".to_owned(), "Buyer".to_owned())
    );
    // At the definition, the panel lists the uses. Its second definition is in
    // a closed document with a BOM and CRLFs.
    cx.dispatch_action(window, commands::GoToDefinition);
    cx.run_until_parked();
    cx.read(|cx| assert!(workspace.read(cx).panel_visible(Panel::Terms, cx)));
    click(cx, window, "term-definition-1");
    assert_eq!(
        selected(cx, &workspace),
        ("note.fdoc".to_owned(), "Buyer".to_owned())
    );
    click(cx, window, "term-use-0");
    assert_eq!(
        selected(cx, &workspace),
        ("text.fdoc".to_owned(), "Buyer".to_owned())
    );
    // Phrases without a definition are listed with their uses.
    click(cx, window, "term-false-Security Interest");
    click(cx, window, "term-use-1");
    assert_eq!(
        selected(cx, &workspace),
        ("note.fdoc".to_owned(), "Security Interest".to_owned())
    );
    // Nothing is stored.
    assert_eq!(fs::read(&path).unwrap(), bytes);

    caret(cx, window, &workspace, "Intro");
    cx.dispatch_action(window, commands::GoToDefinition);
    cx.read(|cx| assert_eq!(workspace.read(cx).status, Some(tr("term-none-here"))));
}

#[gpui_kit::test]
fn terms_follow_typing_once_it_rests(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = agreement(directory.path());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let uses = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            let terms = &workspace.read(cx).found_terms(&path).terms;
            terms
                .iter()
                .map(|term| (term.name.clone(), term.uses.len()))
                .collect::<Vec<_>>()
        })
    };
    let before = uses(cx);
    assert_eq!(
        before,
        [("Buyer", 1), ("Sale Shares", 0), ("Seller", 1)].map(|(name, uses)| (name.into(), uses))
    );
    caret(cx, window, &workspace, "takes a");
    cx.simulate_input(window, "or a Seller ");
    assert_eq!(uses(cx), before);
    cx.executor().advance_clock(Duration::from_millis(400));
    cx.run_until_parked();
    assert_eq!(uses(cx)[2], ("Seller".to_owned(), 2));
}

#[gpui_kit::test]
fn ready_to_send_lists_unused_and_repeated_terms(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = agreement(directory.path());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::ReadyToSend);
    cx.run_until_parked();
    let problems: Vec<_> = cx.read(|cx| {
        let report = workspace.read(cx).send_report().unwrap();
        let problems = report.problems.iter();
        problems
            .map(|problem| problem.message.replace(['\u{2068}', '\u{2069}'], ""))
            .collect()
    });
    assert_eq!(
        problems,
        [
            "Unfilled field “deal.buyer”.",
            "“Buyer” is defined more than once.",
            "“Sale Shares” is defined but never used.",
        ]
    );
    click(cx, window, ("send-show", 1_usize));
    assert_eq!(
        selected(cx, &workspace),
        ("note.fdoc".to_owned(), "Buyer".to_owned())
    );
}
