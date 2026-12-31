use std::cell::{Cell, RefCell};

use folio_package::{Folio, FolioDocument};
use gpui_kit::{App, Global, Task};

use super::*;
use crate::printing::{PrintSink, Printout};
use shell::printing::{Outcome, PrintJob, Printable as _, Submission};

#[derive(Default)]
struct Printed {
    jobs: RefCell<Vec<PrintJob<Printout>>>,
    result: Cell<Option<std::io::Result<Outcome>>>,
}

impl Global for Printed {}

fn capture(job: PrintJob<Printout>, _: &mut Window, cx: &App) -> Submission {
    let printed = cx.global::<Printed>();
    printed.jobs.borrow_mut().push(job);
    Ok(Task::ready(printed.result.take().expect("print outcome")))
}

fn inject(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Printed::default());
        cx.set_global(PrintSink(capture));
    });
}

#[gpui_kit::test]
fn print_from_shortcut_and_preview_uses_the_exported_live_folio(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Agreement.folio");
    let mut folio = Folio::create(&path, "Agreement\n").unwrap();
    folio
        .write_documents(
            &[
                folio.documents()[0].clone(),
                FolioDocument::new("annex.fdoc".into()).unwrap(),
            ],
            &[("annex.fdoc", b"Annex\n")],
            None,
        )
        .unwrap();
    folio
        .write_fields(&folio_format::Fields::from_json(br#"{"paper":"letter"}"#).unwrap())
        .unwrap();
    let saved = fs::read(&path).unwrap();
    let path = dunce::canonicalize(path).unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    inject(cx);
    update(cx, window, &workspace, |workspace, window, cx| {
        let id = workspace
            .open_folio_document(&path, "annex.fdoc", window, cx)
            .unwrap();
        workspace.activate(id, window, cx);
    });
    cx.dispatch_action(window, commands::ShowPlainText);
    cx.simulate_input(window, "Live ");
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::ShowPlainText);
    cx.simulate_input(window, "Unsaved ");
    let active = b"Unsaved Agreement\n";
    let selection = Selection { anchor: 7, head: 0 };
    update(cx, window, &workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            editor.set_selections(vec![selection], window, cx)
        });
    });
    assert_document(cx, &workspace, active, selection, true);

    cx.read(|cx| {
        cx.global::<Printed>()
            .result
            .set(Some(Ok(Outcome::Cancelled)))
    });
    let shortcut = if cfg!(target_os = "macos") {
        "cmd-p"
    } else {
        "ctrl-p"
    };
    cx.simulate_keystrokes(window, shortcut);
    cx.run_until_parked();
    assert_document(cx, &workspace, active, selection, true);
    cx.read(|cx| {
        assert_eq!(
            workspace.read(cx).tabs.active().unwrap().read(cx).mode,
            Mode::PlainText
        );
        assert!(!workspace.read(cx).printing);
    });

    let pdf = dir.path().join("Export.pdf");
    cx.dispatch_action(window, commands::ExportPdf);
    cx.simulate_new_path_selection(|_| Some(pdf.clone()));
    cx.run_until_parked();
    let exported = fs::read(pdf).unwrap();

    cx.dispatch_action(window, commands::ExpandOutput);
    cx.read(|cx| {
        cx.global::<Printed>()
            .result
            .set(Some(Ok(Outcome::Printed)))
    });
    cx.dispatch_action(window, commands::Print);
    cx.run_until_parked();
    assert_document(cx, &workspace, active, selection, true);
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert!(!workspace.printing);
        assert!(workspace.status.is_none());
        assert_eq!(workspace.tabs.active().unwrap().read(cx).mode, Mode::Output);
        let printed = cx.global::<Printed>().jobs.borrow();
        assert_eq!(printed.len(), 2);
        for job in &*printed {
            assert_eq!(job.title.as_ref(), "Agreement");
            assert_eq!(job.document.pdf_bytes().unwrap(), exported);
            assert_eq!(job.document.page_size(0), (612., 792.));
            assert_eq!(job.document.page_count(), 2);
            assert_eq!(
                job.document.layouts[0].lines(0)[0].text,
                "Unsaved Agreement"
            );
            assert_eq!(job.document.layouts[0].lines(1)[0].text, "Live Annex");
        }
    });
    assert_eq!(fs::read(path).unwrap(), saved);
}

#[gpui_kit::test]
fn prints_and_exports_loose_files_as_literal_text_and_reports_failures(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let original = b"**Literal**\r\n[page break]\r\n";
    let path = fixture(dir.path(), "Draft.txt", original);
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    inject(cx);
    cx.simulate_input(window, "# ");
    let source = b"# **Literal**\r\n[page break]\r\n";
    let caret = Selection::caret(2);
    cx.read(|cx| {
        cx.global::<Printed>()
            .result
            .set(Some(Err(std::io::Error::other("Printer unavailable"))));
    });
    cx.dispatch_action(window, commands::Print);
    cx.run_until_parked();
    assert_document(cx, &workspace, source, caret, true);
    assert_eq!(fs::read(path).unwrap(), original);

    let pdf = dir.path().join("Export.pdf");
    cx.dispatch_action(window, commands::ExportPdf);
    cx.simulate_new_path_selection(|_| Some(pdf.clone()));
    cx.run_until_parked();
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert!(!workspace.printing);
        let status = workspace.status.as_ref().unwrap();
        assert!(status.starts_with("Could not print"));
        assert!(status.contains("Printer unavailable"));
        let printed = cx.global::<Printed>().jobs.borrow();
        let [job] = printed.as_slice() else {
            panic!("expected one print job")
        };
        assert_eq!(job.document.pdf_bytes().unwrap(), fs::read(pdf).unwrap());
        assert_eq!(job.document.page_count(), 1);
        assert_eq!(job.document.layouts[0].lines(0)[0].text, "# **Literal**");
        assert_eq!(job.document.layouts[0].lines(0)[1].text, "[page break]");
    });
}
