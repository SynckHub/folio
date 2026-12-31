//! Files of Word, Excel and PowerPoint that become folios and go back.
use std::io::{Cursor, Read as _, Write as _};

use folio_package::Folio;

use super::{tracking::replace, *};

/// A Word file with a hidden sentence, which Folio does not take.
pub(super) fn word_file() -> Vec<u8> {
    let directory = tempfile::tempdir().unwrap();
    let empty = Folio::create(&directory.path().join("Empty.folio"), "").unwrap();
    let text = folio_format::parse("The seller delivers.\n");
    let made = folio_docx::export(&text, &empty).unwrap();
    let mut from = zip::ZipArchive::new(Cursor::new(made.bytes)).unwrap();
    let mut to = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..from.len() {
        let mut part = from.by_index(index).unwrap();
        let mut bytes = Vec::new();
        part.read_to_end(&mut bytes).unwrap();
        let name = part.name().unwrap().into_owned();
        if name == "word/document.xml" {
            let hidden = "<w:p><w:r><w:rPr><w:vanish/></w:rPr><w:t>Secret.</w:t></w:r></w:p>";
            let xml = String::from_utf8(bytes).unwrap();
            let at = xml.find("<w:p>").unwrap();
            bytes = [&xml[..at], hidden, &xml[at..]].concat().into_bytes();
        }
        to.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        to.write_all(&bytes).unwrap();
    }
    to.finish().unwrap().into_inner()
}

#[gpui_kit::test]
fn a_word_file_is_saved_beside_itself_and_goes_back(cx: &mut TestAppContext) {
    // Not in the folder for temporary files, where nobody finds a folio again.
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    let directory = tempfile::tempdir_in(target).unwrap();
    let bytes = word_file();
    let word = fixture(directory.path(), "Contract.docx", &bytes);
    let folder = word.parent().unwrap().to_owned();
    let folio = folder.join("Contract.folio");
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));

    // Who only reads it is asked nothing.
    open_document(cx, window, &workspace, &word);
    cx.run_until_parked();
    let stage = cx.read(|cx| {
        let tab = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert!(tab.exchange_notice.is_some());
        tab.folio_path().unwrap()
    });
    cx.dispatch_action(window, commands::CloseTab);
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    assert!(!stage.exists() && !folio.exists());

    // Who changes it is.
    open_document(cx, window, &workspace, &word);
    cx.run_until_parked();
    replace(cx, window, &workspace, "seller", "vendor");
    cx.dispatch_action(window, commands::CloseTab);
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer(&tr("cancel"));
    cx.run_until_parked();

    let beside = |cx: &mut TestAppContext, file: &Path| {
        let (folder, file) = (folder.clone(), file.to_owned());
        cx.simulate_new_path_selection(move |proposed| {
            assert_eq!(proposed, folder);
            Some(file)
        });
        cx.run_until_parked();
    };
    // The Word file can be sent back before there is a folio.
    cx.dispatch_action(window, commands::ExportWord);
    beside(cx, &word);
    cx.simulate_prompt_answer(&tr("cancel"));
    cx.run_until_parked();
    assert_eq!(fs::read(&word).unwrap(), bytes);

    cx.dispatch_action(window, commands::Save);
    beside(cx, &folio);
    let saved = Folio::open(&folio).unwrap();
    assert!(saved.main_text().unwrap().contains("The vendor delivers."));
    assert_eq!(fs::read(&word).unwrap(), bytes);

    cx.dispatch_action(window, commands::ExportWord);
    beside(cx, &word);
    cx.simulate_prompt_answer(&tr("replace-anyway"));
    cx.run_until_parked();
    let sent = folio_docx::import(&fs::read(&word).unwrap()).unwrap();
    assert!(sent.documents[0].source.contains("The vendor delivers."));

    // Folio wrote this one, so nothing of it is lost.
    replace(cx, window, &workspace, "vendor", "maker");
    cx.dispatch_action(window, commands::ExportWord);
    beside(cx, &word);
    assert!(!cx.has_pending_prompt());
    let sent = folio_docx::import(&fs::read(&word).unwrap()).unwrap();
    assert!(sent.documents[0].source.contains("The maker delivers."));
}

#[gpui_kit::test]
fn quitting_asks_nothing_about_a_file_that_was_only_read(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let word = fixture(directory.path(), "Contract.docx", &word_file());
    let sheet = fixture(directory.path(), "Costs.csv", b"Item,Price\nPaper,3\n");
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    for file in [&word, &sheet] {
        open_document(cx, window, &workspace, file);
        cx.run_until_parked();
    }
    let recovery = cx.read(|cx| workspace.read(cx).recovery_directory());
    cx.dispatch_action(window, commands::Quit);
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    let left = fs::read_dir(recovery).unwrap().flatten();
    let left: Vec<_> = left.filter(|entry| entry.path().is_dir()).collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_folio_is_not_proposed_where_a_mail_program_puts_its_files() {
    use crate::documents::is_passing;

    let directory = tempfile::tempdir().unwrap();
    let place = directory.path().join("Containers");
    fs::create_dir_all(place.join("Mail Downloads")).unwrap();
    let places = [place.clone()];
    let real = dunce::canonicalize(&place).unwrap();
    assert!(is_passing(&place.join("Mail Downloads"), &places));
    assert!(is_passing(&real.join("Mail Downloads"), &places));
    assert!(!is_passing(directory.path(), &places));
}
