//! Documents and sheets of one folio in the window.
use folio_package::Folio;
use sheet_format::{Cells, Package, TabFile};
use sheet_view::BookView;

use super::*;
use crate::{books::OpenBook, output::Place};

const TEXT: &str = "Price: {{price}}\n";
pub(super) const SHEET: &str = "\
::: grid Terms {rows=2 columns=2}
| Price | 12
| Twice | =B1*2
:::
";

pub(super) fn sheet(name: &str) -> TabFile {
    TabFile {
        file: format!("{name}.fsheet"),
        name: name.into(),
        text: SHEET.into(),
        ..TabFile::default()
    }
}

/// A folio with a document and a sheet.
fn deal(directory: &Path) -> PathBuf {
    let path = dunce::canonicalize(directory).unwrap().join("Deal.folio");
    Folio::create(&path, TEXT).unwrap();
    let mut package = Package::open(&path).unwrap();
    package.tabs.push(sheet("Price"));
    package.save(Default::default()).unwrap();
    path
}

fn view(cx: &TestAppContext, workspace: &Entity<Workspace>) -> Entity<BookView> {
    cx.read(|cx| workspace.read(cx).active_view().unwrap().clone())
}

pub(super) fn show(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    workspace: &Entity<Workspace>,
    root: &Path,
    file: &str,
) -> TabId {
    update(cx, window, workspace, |workspace, window, cx| {
        workspace.open_sheet(root, file, window, cx).unwrap()
    })
}

/// Types in the cell with the price.
fn type_price(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    workspace: &Entity<Workspace>,
    price: &str,
) {
    let view = view(cx, workspace);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            let grid = view.book.doc().tabs[0].sections().next().unwrap().id;
            view.go_to(grid, Cells::cell(1, 2), window, cx);
            view.focus_view(window, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    cx.simulate_input(window, price);
    cx.simulate_keystrokes(window, "enter");
}

fn sheet_text(path: &Path, name: &str) -> String {
    let tabs = Package::open(path).unwrap().tabs;
    tabs.iter()
        .find(|tab| tab.name == name)
        .unwrap()
        .text
        .clone()
}

pub(super) fn is_dirty(cx: &TestAppContext, workspace: &Entity<Workspace>) -> bool {
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        let books = workspace.books.iter().any(|book| book.is_dirty(cx));
        let mut documents = workspace.tabs.entries().iter();
        books || documents.any(|tab| tab.read(cx).dirty)
    })
}

#[gpui_kit::test]
fn save_writes_the_documents_and_the_sheets_of_a_folio(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = deal(directory.path());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.simulate_input(window, "Draft. ");
    show(cx, window, &workspace, &path, "Price.fsheet");
    type_price(cx, window, &workspace, "15");
    assert!(is_dirty(cx, &workspace));
    cx.dispatch_action(window, commands::Save);
    cx.run_until_parked();
    assert!(!is_dirty(cx, &workspace));
    let document = Folio::open(&path).unwrap().main_text().unwrap();
    assert_eq!(document, format!("Draft. {TEXT}"));
    assert_eq!(sheet_text(&path, "Price"), SHEET.replace("12", "15"));

    // Undo is for what is in front.
    cx.dispatch_action(window, commands::Undo);
    cx.dispatch_action(window, commands::Save);
    cx.run_until_parked();
    assert_eq!(sheet_text(&path, "Price"), SHEET);
    let document = Folio::open(&path).unwrap().main_text().unwrap();
    assert_eq!(document, format!("Draft. {TEXT}"));
}

#[gpui_kit::test]
fn the_session_and_the_order_of_the_tabs_have_the_sheets(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let path = deal(directory.path());
    let (window, workspace) = open_workspace(cx, &data);
    update(cx, window, &workspace, Workspace::restore_session);
    open_document(cx, window, &workspace, &path);
    let price = show(cx, window, &workspace, &path, "Price.fsheet");
    update(cx, window, &workspace, |workspace, _, _| {
        let document = workspace.tabs.main_order()[0];
        assert!(workspace.tabs.move_to(price, document));
    });
    super::session::restart(cx, window, &workspace);
    let (window, workspace) = open_workspace(cx, &data);
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.restore_session(window, cx);
        let order = workspace.tabs.main_order();
        assert!(matches!(order, [TabId::Sheet(..), TabId::Document(_)]));
        assert_eq!(workspace.tabs.active_tab(), Some(order[0]));
        assert_eq!(workspace.view_tab_title(order[0], cx).as_ref(), "Price");
    });

    // One that is gone is not in the way of the others.
    super::session::restart(cx, window, &workspace);
    let mut package = Package::open(&path).unwrap();
    package.tabs.clear();
    package.save(Default::default()).unwrap();
    let (window, workspace) = open_workspace(cx, &data);
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.restore_session(window, cx);
        assert!(matches!(workspace.tabs.main_order(), [TabId::Document(_)]));
        assert!(workspace.books.is_empty());
        assert!(workspace.status.is_some());
    });
}

#[gpui_kit::test]
fn a_new_folio_has_one_of_each_and_is_saved_with_them(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let (window, workspace) = open_workspace(cx, &data);
    cx.dispatch_action(window, commands::NewFolio);
    cx.run_until_parked();
    let (root, front) = cx.read(|cx| {
        let tab = workspace.read(cx).tabs.active().unwrap().read(cx);
        (tab.folio_path().unwrap(), tab.document_file())
    });
    assert_eq!(front.as_deref(), Some("text.fdoc"));

    show(cx, window, &workspace, &root, "Sheet 1.fsheet");
    type_price(cx, window, &workspace, "77");
    let saved = directory.path().join("Loan.folio");
    cx.dispatch_action(window, commands::Save);
    cx.simulate_new_path_selection(|_| Some(saved.clone()));
    cx.run_until_parked();
    assert!(sheet_text(&saved, "Sheet 1").contains("| | 77"));
    let folio = Folio::open(&saved).unwrap();
    let names: Vec<_> = folio.parts().iter().map(|part| part.name()).collect();
    assert_eq!(names, ["Document 1", "Sheet 1", "Presentation 1"]);
}

#[gpui_kit::test]
fn a_new_sheet_comes_back_from_its_draft(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let (window, workspace) = open_workspace(cx, &data);
    cx.dispatch_action(window, commands::NewSheet);
    type_price(cx, window, &workspace, "77");
    for _ in 0..3 {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
    }

    let (window, workspace) = open_workspace(cx, &data);
    update(cx, window, &workspace, Workspace::prompt_for_recovery);
    click(cx, window, ("restore-draft", 0_usize));
    let restored = view(cx, &workspace);
    let mut files = cx.update(|cx| restored.update(cx, |view, _| view.book.files().unwrap()));
    assert!(files.remove(0).text.contains("| | 77"));
    assert!(is_dirty(cx, &workspace));

    // Saved where the person says, and nothing is left to recover.
    let saved = directory.path().join("Loan.folio");
    cx.dispatch_action(window, commands::Save);
    cx.simulate_new_path_selection(|_| Some(saved.clone()));
    cx.run_until_parked();
    assert!(!is_dirty(cx, &workspace));
    assert!(sheet_text(&saved, "Sheet 1").contains("| | 77"));
    let (window, workspace) = open_workspace(cx, &data);
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.prompt_for_recovery(window, cx);
        assert!(workspace.overlay.is_none());
    });
}

#[gpui_kit::test]
fn a_person_says_which_sheets_stay_when_two_programs_changed_them(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = deal(directory.path());
    let theirs = |text: &str| {
        let mut package = Package::open(&path).unwrap();
        package.tabs[0].text = SHEET.replace("12", text);
        package.save(Default::default()).unwrap();
    };
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    show(cx, window, &workspace, &path, "Price.fsheet");
    // Nothing was changed here, so the others come in.
    theirs("20");
    update(cx, window, &workspace, Workspace::check_books);
    type_price(cx, window, &workspace, "30");
    theirs("40");
    cx.dispatch_action(window, commands::Save);
    cx.run_until_parked();
    assert_eq!(sheet_text(&path, "Price"), SHEET.replace("12", "40"));
    click(cx, window, "keep-my-sheets");
    cx.dispatch_action(window, commands::Save);
    cx.run_until_parked();
    assert_eq!(sheet_text(&path, "Price"), SHEET.replace("12", "30"));

    type_price(cx, window, &workspace, "50");
    theirs("60");
    update(cx, window, &workspace, Workspace::check_books);
    click(cx, window, "take-other-sheets");
    assert!(!is_dirty(cx, &workspace));
    let taken = view(cx, &workspace);
    let files = cx.update(|cx| taken.update(cx, |view, _| view.book.files().unwrap()));
    assert_eq!(files[0].text, SHEET.replace("12", "60"));
}

#[gpui_kit::test]
fn the_explorer_makes_renames_copies_and_removes_sheets(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = deal(directory.path());
    let names = || -> Vec<_> {
        let folio = Folio::open(&path).unwrap();
        folio
            .parts()
            .iter()
            .map(|part| part.name().to_owned())
            .collect()
    };
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    update(cx, window, &workspace, |workspace, window, cx| {
        let made = workspace.new_sheet(&path, None, window, cx).unwrap();
        assert_eq!(names()[1..], ["Price", "Sheet 2"]);
        workspace.rename_sheet(&path, &made, "Loan", window, cx);
        assert_eq!(names()[1..], ["Price", "Loan"]);
        workspace
            .duplicate_sheet(&path, "Price.fsheet", window, cx)
            .unwrap();
        assert_eq!(names().len(), 4);
        // The copy is beside the one that it is of.
        assert_eq!(names()[3], "Loan");
        assert_eq!(workspace.tabs.main_order().len(), 3);
        let mut kept = Vec::new();
        let keep = |_: &str, text: &[u8]| {
            kept = text.to_vec();
            Ok(())
        };
        assert!(workspace.delete_sheet(&path, "Price.fsheet", keep, window, cx));
        assert_eq!(kept, SHEET.as_bytes());
        assert!(!names().contains(&"Price".to_owned()));
        assert!(
            !workspace
                .books
                .iter()
                .any(|book| OpenBook::is_dirty(book, cx))
        );
    });
}

#[gpui_kit::test]
fn the_window_has_the_tools_and_panels_of_a_sheet(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = deal(directory.path());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    show(cx, window, &workspace, &path, "Price.fsheet");
    for command in [
        Command::ShowHomeRibbon,
        Command::ShowFileRibbon,
        Command::ShowInsertRibbon,
        Command::ShowFormulasRibbon,
        Command::ShowDataRibbon,
        Command::ShowViewRibbon,
        Command::ShowOutline,
        Command::ShowComments,
        Command::ShowAgent,
        Command::ShowAnswers,
        Command::ShowChecks,
        Command::ShowReport,
        Command::ShowNames,
        Command::ShowPlainText,
        Command::ShowRichText,
        Command::ShowFind,
        Command::Palette,
    ] {
        cx.update_window(window, |_, window, cx| {
            window.dispatch_action(command.action(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
    }
    // A command of the sheet is among those of the window.
    cx.simulate_input(window, "autosum");
    cx.read(|cx| assert!(workspace.read(cx).overlay.is_some()));
    cx.simulate_keystrokes(window, "escape");

    // Cells are gone to by what someone writes.
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.focus_document(window, cx);
    });
    cx.simulate_keystrokes(window, "f5");
    cx.simulate_input(window, "B2");
    cx.simulate_keystrokes(window, "enter");
    let shown = view(cx, &workspace);
    cx.read(|cx| {
        let (_, cells) = shown.read(cx).range().unwrap();
        assert_eq!(cells.to_string(), "B2");
    });
}

const LINKED: &str = "\
::: grid Terms {rows=3 columns=2}
name Price = B1

| Price | 450000
| Buyer | Acme
| Close | 2027-04-15
:::

::: table Payments
Payment
Amount

| Deposit | 100000
| Rest | 350000
:::
";

/// A folio with two documents that have values and tables of its sheet.
fn linked(directory: &Path) -> PathBuf {
    let path = deal(directory);
    let mut package = Package::open(&path).unwrap();
    package.tabs[0].text = LINKED.into();
    package.save(Default::default()).unwrap();
    path
}

fn insert_from(cx: &mut TestAppContext, window: AnyWindowHandle, what: &str) {
    cx.dispatch_action(window, commands::InsertFromSheet);
    cx.simulate_input(window, what);
    cx.simulate_keystrokes(window, "enter");
    cx.run_until_parked();
}

fn document(folio: &Path, index: usize) -> String {
    let folio = Folio::open(folio).unwrap();
    folio
        .document_text(folio.documents()[index].file())
        .unwrap()
}

fn price_of(folio: &Path) -> Option<String> {
    let folio = Folio::open(folio).unwrap();
    let value = folio.fields()?.get("terms.price")?.clone();
    assert_eq!(value.source(), Some("Terms!Price"));
    value.display().map(str::to_owned)
}

#[gpui_kit::test]
fn text_that_repeats_has_its_records_from_the_start(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = dunce::canonicalize(directory.path())
        .unwrap()
        .join("Sale.folio");
    let text = "::: for each line in Payments\n[[line.Payment]]\n:::\n";
    Folio::create(&path, text).unwrap();
    let mut package = Package::open(&path).unwrap();
    let mut tab = sheet("Price");
    tab.text = LINKED.into();
    package.tabs.push(tab);
    package.save(Default::default()).unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.run_until_parked();
    let first = cx.read(|cx| {
        let tab = workspace.read(cx).tabs.active().unwrap().read(cx);
        let records = tab.editor.read(cx).records().clone();
        records.get("Payments").map(|list| list.rows[0][0].clone())
    });
    assert_eq!(first.as_deref(), Some("Deposit"));
}

#[gpui_kit::test]
fn changes_can_be_thrown_away_when_the_file_is_gone(cx: &mut TestAppContext) {
    // Text that repeats keeps the sheets open without a tab.
    let repeats = "::: for each line in Terms\n[[line.Price]]\n:::\n";
    for text in [TEXT, repeats] {
        let directory = tempfile::tempdir().unwrap();
        let path = deal(directory.path());
        let mut folio = Folio::open(&path).unwrap();
        folio.write_main_text(text.as_bytes()).unwrap();
        let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
        open_document(cx, window, &workspace, &path);
        cx.simulate_input(window, "Draft. ");
        show(cx, window, &workspace, &path, "Price.fsheet");
        type_price(cx, window, &workspace, "15");
        fs::remove_file(&path).unwrap();
        super::session::restart(cx, window, &workspace);
        // One question for the document, and one for the sheets.
        for _ in 0..2 {
            assert!(cx.has_pending_prompt());
            cx.simulate_prompt_answer(&tr("discard"));
            cx.run_until_parked();
        }
        assert!(!cx.has_pending_prompt());
        assert!(!is_dirty(cx, &workspace));
        assert!(!path.exists());
    }
}

#[gpui_kit::test]
fn what_a_document_has_from_a_sheet_follows_it(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = linked(directory.path());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let editor = cx.read(|cx| {
        workspace
            .read(cx)
            .tabs
            .active()
            .unwrap()
            .read(cx)
            .editor
            .clone()
    });
    let text = |cx: &TestAppContext| cx.read(|cx| editor.read(cx).snapshot().text());
    let price = |cx: &TestAppContext| {
        cx.read(|cx| {
            let fields = editor.read(cx).package_fields().unwrap().clone();
            fields.value("terms.price").map(str::to_owned)
        })
    };
    insert_from(cx, window, "Terms!Price");
    insert_from(cx, window, "Payments");
    let table = "|= Payment {from=Payments} |= Amount {align=right} |\n| Deposit | 100000 |\n| Rest | 350000 |\n";
    let start = format!("{{{{terms.price}}}}\n{table}Price");
    assert!(text(cx).starts_with(&start), "{}", text(cx));
    assert_eq!(price(cx).as_deref(), Some("450,000"));

    // The sheet changes, and the document with it, as one step of the sheet.
    let sheet = show(cx, window, &workspace, &path, "Price.fsheet");
    type_price(cx, window, &workspace, "460000");
    assert_eq!(price(cx).as_deref(), Some("460,000"));
    let view = view(cx, &workspace);
    let edit = |cx: &mut TestAppContext, change: &dyn Fn(&mut sheet_core::Book)| {
        cx.update_window(window, |_, _, cx| {
            view.update(cx, |view, cx| {
                view.edit("step-assistant", cx, |book| {
                    change(book);
                    Ok(())
                })
            });
        })
        .unwrap();
        cx.run_until_parked();
    };
    let payments = |book: &sheet_core::Book| book.doc().named("Payments").unwrap().id;
    edit(cx, &|book| {
        let id = payments(book);
        book.set_input(id, 2, 2, sheet_format::Input::Number(90000., None))
            .unwrap();
    });
    assert!(text(cx).contains("| Deposit | 90000 |"));
    edit(cx, &|book| {
        book.rename_section(payments(book), "Instalments").unwrap()
    });
    assert!(text(cx).contains("{from=Instalments}"), "{}", text(cx));

    // Undo in the document takes back what was written there, and leaves what
    // the sheet has.
    show_document(cx, window, &workspace);
    cx.dispatch_action(window, commands::Undo);
    assert!(!text(cx).contains("Deposit"), "{}", text(cx));
    cx.dispatch_action(window, commands::Redo);
    cx.run_until_parked();
    assert!(text(cx).contains("|= Payment {from=Instalments} |"));
    assert!(text(cx).contains("| Deposit | 90000 |"), "{}", text(cx));

    // The sheets read the document with what is not saved yet.
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.activate_tab(sheet, window, cx);
    });
    let file = cx.read(|cx| {
        let documents = view.read(cx).book.documents();
        assert_eq!(documents.list[0].text, editor.read(cx).snapshot().text());
        assert_eq!(documents.fields.value("terms.price"), Some("460,000"));
        documents.list[0].file.clone()
    });
    cx.update_window(window, |_, _, cx| {
        view.update(cx, |_, cx| {
            cx.emit(sheet_view::BookEvent::OpenDocument(file))
        });
    })
    .unwrap();
    cx.run_until_parked();
    assert!(cx.read(|cx| workspace.read(cx).active_view().is_none()));

    // One save writes both.
    cx.dispatch_action(window, commands::Save);
    cx.run_until_parked();
    assert!(!is_dirty(cx, &workspace));
    assert_eq!(document(&path, 0), text(cx));
    assert_eq!(price_of(&path).as_deref(), Some("460,000"));
}

#[gpui_kit::test]
fn documents_that_are_closed_follow_when_the_sheets_are_saved(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = linked(directory.path());
    let table = "|= Payment {from=Payments} |= Amount {align=right} |\n| Deposit | 1 |\n";
    let mut folio = Folio::open(&path).unwrap();
    let documents = folio.documents().to_vec();
    let fields =
        br#"{"terms.price":{"type":"money","currency":"GBP","from":"Terms!Price","value":"1.00"}}"#;
    let fields = folio_format::Fields::from_json(fields).unwrap();
    let texts = [(documents[0].file(), table.as_bytes())];
    folio
        .write_documents_with_comments(&documents, &texts, Some(&fields), &[])
        .unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    show(cx, window, &workspace, &path, "Price.fsheet");
    type_price(cx, window, &workspace, "470000");
    assert_eq!(document(&path, 0), table);
    cx.dispatch_action(window, commands::Save);
    cx.run_until_parked();
    let whole = "|= Payment {from=Payments} |= Amount {align=right} |\n| Deposit | 100000 |\n| Rest | 350000 |\n";
    assert_eq!(document(&path, 0), whole);
    assert_eq!(price_of(&path).as_deref(), Some("£470,000.00"));

    // A tab that is closed without saving leaves the documents as they were.
    open_document(cx, window, &workspace, &path);
    let price = show(cx, window, &workspace, &path, "Price.fsheet");
    type_price(cx, window, &workspace, "480000");
    assert!(is_dirty(cx, &workspace));
    update(cx, window, &workspace, |workspace, window, cx| {
        let TabId::Sheet(book, _) = price else {
            unreachable!()
        };
        workspace.forget_tab(book, window, cx);
    });
    cx.run_until_parked();
    assert!(!is_dirty(cx, &workspace));
    assert_eq!(price_of(&path).as_deref(), Some("£470,000.00"));
}

#[gpui_kit::test]
fn a_slide_shows_a_part_of_a_sheet_and_follows_it(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = linked(directory.path());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    let sheet = show(cx, window, &workspace, &path, "Price.fsheet");
    let view = view(cx, &workspace);
    let on_slide = |cx: &mut TestAppContext, name: &str, cells: Cells| {
        update(cx, window, &workspace, |workspace, window, cx| {
            workspace.activate_tab(sheet, window, cx);
        });
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| {
                let id = view.book.doc().named(name).unwrap().id;
                view.go_to(id, cells, window, cx);
            });
            window.render_frame(cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.dispatch_action(sheet_view::Command::ShowOnSlide.action(), cx);
        })
        .unwrap();
        cx.run_until_parked();
    };
    let text = |cx: &TestAppContext| {
        cx.read(|cx| {
            let tab = workspace.read(cx).tabs.active().unwrap().read(cx);
            assert!(tab.shows_slides());
            tab.editor.read(cx).snapshot().text()
        })
    };

    // The folio has no presentation yet, so it gets one.
    on_slide(cx, "Payments", Cells::cell(2, 1));
    let first = "::: slide\n# Payments\n[window Payments]\n:::\n";
    assert!(text(cx).ends_with(first), "{}", text(cx));
    // The next one goes on a slide of its own, and only the chosen cells do.
    let cells = Cells {
        row: 1,
        column: 1,
        last_row: 2,
        last_column: 2,
    };
    on_slide(cx, "Terms", cells);
    let second = "\n::: slide\n# Terms\n[window Terms!A1:B2]\n:::\n";
    assert!(
        text(cx).ends_with(&format!("{first}{second}")),
        "{}",
        text(cx)
    );
    cx.dispatch_action(window, commands::Undo);
    assert!(text(cx).ends_with(first), "{}", text(cx));
    cx.dispatch_action(window, commands::Redo);
    assert!(text(cx).ends_with(second), "{}", text(cx));

    // What the sheet has now is on the slide, though the text says nothing of it.
    let price = |cx: &TestAppContext| {
        cx.read(|cx| {
            let tabs = &workspace.read(cx).tabs;
            let mut tabs = tabs.entries().iter().map(|tab| tab.read(cx));
            let slides = tabs.find(|tab| tab.shows_slides()).unwrap();
            let windows = slides.windows().unwrap();
            let window = folio_format::Window {
                from: "Terms!A1:B2".into(),
                ..Default::default()
            };
            let shown = windows.get(&window).unwrap().as_ref().unwrap().clone();
            let folio_format::ShownBody::Table(rows) = &shown.body else {
                panic!("a table");
            };
            rows.clone()
        })
    };
    assert!(price(cx).contains("450000") || price(cx).contains("450,000"));

    // A double-click on it goes to the cells.
    for _ in 0..2 {
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
    }
    let at = cx.read(|cx| {
        let tab = workspace.read(cx).tabs.active().unwrap().read(cx);
        tab.on_window(1, 200., 100.)
    });
    let mut mouse = gpui_kit::VisualTestContext::from_window(window, cx);
    for click_count in [1, 2] {
        mouse.simulate_event(MouseDownEvent {
            position: at,
            button: MouseButton::Left,
            click_count,
            ..Default::default()
        });
        mouse.simulate_event(MouseUpEvent {
            position: at,
            button: MouseButton::Left,
            click_count,
            ..Default::default()
        });
        mouse.run_until_parked();
    }
    cx.read(|cx| {
        let shown = workspace.read(cx).active_view().unwrap().read(cx);
        assert_eq!(shown.range().unwrap().1.to_string(), "A1");
    });
    type_price(cx, window, &workspace, "460000");
    cx.run_until_parked();
    let rows = price(cx);
    assert!(
        rows.contains("460000") || rows.contains("460,000"),
        "{rows}"
    );

    // A new name of a section is in the text of the slides, and in the file after saving.
    cx.update_window(window, |_, _, cx| {
        view.update(cx, |view, cx| {
            view.edit("step-assistant", cx, |book| {
                let id = book.doc().named("Terms").unwrap().id;
                book.rename_section(id, "Deal terms").unwrap();
                Ok(())
            })
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.dispatch_action(window, commands::Save);
    cx.run_until_parked();
    let folio = Folio::open(&path).unwrap();
    let mut parts = folio.parts().iter();
    let slides = parts.find(|part| part.kind() == folio_package::PartKind::Slides);
    let saved = folio.document_text(slides.unwrap().file()).unwrap();
    assert!(saved.contains("[window 'Deal terms'!A1:B2]"), "{saved}");
}

fn show_document(cx: &mut TestAppContext, window: AnyWindowHandle, workspace: &Entity<Workspace>) {
    update(cx, window, workspace, |workspace, window, cx| {
        let documents = workspace.tabs.main_order().iter();
        let document = *documents
            .clone()
            .find(|tab| matches!(tab, TabId::Document(_)))
            .unwrap();
        workspace.activate_tab(document, window, cx);
    });
}

#[gpui_kit::test]
fn a_sheet_shows_its_printed_pages(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = deal(directory.path());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    show(cx, window, &workspace, &path, "Price.fsheet");
    let settle = |cx: &mut TestAppContext| {
        for _ in 0..4 {
            cx.update_window(window, |_, window, cx| window.render_frame(cx))
                .unwrap();
            cx.run_until_parked();
        }
    };
    let printed = |cx: &TestAppContext| {
        cx.read(|cx| {
            let (output, place) = workspace.read(cx).output_in_front(cx).unwrap();
            let shown = output.shown.as_ref().map(|shown| {
                let layout = &shown.layout;
                let pages = 0..layout.page_count();
                let lines = pages.flat_map(|page| layout.lines(page));
                lines
                    .map(|line| line.text.clone() + "\n")
                    .collect::<String>()
            });
            (place, shown)
        })
    };
    assert_eq!(printed(cx), (None, None));
    cx.dispatch_action(window, commands::ToggleOutput);
    settle(cx);
    let (place, text) = printed(cx);
    assert_eq!(place, Some(Place::Beside));
    assert!(text.unwrap().contains("24"));

    // What is typed is there without saving.
    type_price(cx, window, &workspace, "500");
    settle(cx);
    let text = printed(cx).1.unwrap();
    assert!(text.contains("1000") || text.contains("1,000"), "{text}");

    // It can have the whole room, where the zoom is its own, and give it back.
    cx.dispatch_action(window, commands::ExpandOutput);
    settle(cx);
    assert_eq!(printed(cx).0, Some(Place::Window));
    let text_zoom = |cx: &TestAppContext| cx.read(|cx| cx.global::<Settings>().text_zoom);
    let before = text_zoom(cx);
    cx.dispatch_action(window, commands::ActualSize);
    cx.read(|cx| {
        let (output, _) = workspace.read(cx).output_in_front(cx).unwrap();
        assert_eq!(output.zoom, Some(100));
    });
    assert_eq!(text_zoom(cx), before);
    cx.dispatch_action(window, commands::ShowRichText);
    settle(cx);
    assert_eq!(printed(cx).0, Some(Place::Beside));

    // Closed, it keeps no pages.
    cx.dispatch_action(window, commands::ToggleOutput);
    settle(cx);
    assert_eq!(printed(cx), (None, None));
}

/// Alt by itself, or Option on a Mac, and then each letter.
fn type_letters(cx: &mut TestAppContext, window: AnyWindowHandle, letters: &str) {
    let mut of_window = gpui_kit::VisualTestContext::from_window(window, cx);
    of_window.simulate_modifiers_change(Modifiers::alt());
    of_window.simulate_modifiers_change(Modifiers::none());
    cx.simulate_keystrokes(window, letters);
}

#[gpui_kit::test]
fn letters_after_alt_work_in_the_ribbon_without_a_look_at_it(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = deal(directory.path());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    show(cx, window, &workspace, &path, "Price.fsheet");
    type_price(cx, window, &workspace, "15");
    cx.simulate_keystrokes(window, "up");
    let keys_show = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            shell::ribbon_keys::is_on(window, cx)
        })
        .unwrap()
    };
    // The black one is the first, and blue is beside it.
    type_letters(cx, window, "h f c right right enter");
    assert!(!keys_show(cx));
    type_letters(cx, window, "h b a");
    type_letters(cx, window, "h 1");
    // The arrows go back to the cells, and a letter is text again.
    cx.simulate_keystrokes(window, "down");
    cx.simulate_input(window, "h");
    cx.simulate_keystrokes(window, "enter");
    // What is no letter of anything does nothing, and Esc goes back a step.
    type_letters(cx, window, "h q v escape");
    assert!(keys_show(cx));
    cx.simulate_keystrokes(window, "escape");
    assert!(keys_show(cx));
    cx.simulate_keystrokes(window, "escape");
    assert!(!keys_show(cx));
    cx.dispatch_action(window, commands::Save);
    cx.run_until_parked();
    let text = sheet_text(&path, "Price");
    let look = "B1 {color=#0000ff border=thin}";
    assert!(text.contains(look), "{text}");
    let cells = "| Price | **15**\n| Twice | h\n";
    assert!(text.contains(cells), "{text}");

    // Alt that was down for the mouse asks for nothing.
    let mut of_window = gpui_kit::VisualTestContext::from_window(window, cx);
    of_window.simulate_modifiers_change(Modifiers::alt());
    of_window.simulate_click(gpui_kit::point(px(400.), px(400.)), Modifiers::alt());
    of_window.simulate_modifiers_change(Modifiers::none());
    assert!(!keys_show(cx));

    // The ribbon of a document in the same window has those of Word, and its folded row comes.
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.change_settings(|settings| settings.ribbon_collapsed = true, window, cx);
        workspace.open_path(path.clone(), window, cx);
    });
    cx.run_until_parked();
    type_letters(cx, window, "h l 2");
    cx.dispatch_action(window, commands::Save);
    cx.run_until_parked();
    assert_eq!(
        folio_package::Folio::open(&path)
            .unwrap()
            .main_text()
            .unwrap(),
        "## Price: {{price}}\n"
    );
    cx.read(|cx| assert!(cx.global::<Settings>().ribbon_collapsed));
}
