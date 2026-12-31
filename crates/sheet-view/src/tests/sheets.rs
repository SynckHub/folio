//! The sheets of a book: one view shows them, one at a time.
use gpui_kit::TestAppContext;
use sheet_format::{Package, TabFile};

use super::Desk;
use crate::Command;

const DEAL: &[(&str, &str)] = &[
    (
        "Terms",
        "::: grid Terms {rows=2 columns=2}\n| Price | 12\n| Shares | =Sellers!B2\n:::\n",
    ),
    (
        "Sellers",
        "::: grid Sellers {rows=2 columns=2}\n| Name | Shares\n| Anna | 40\n:::\n",
    ),
    ("Notes", "To be agreed.\n"),
];

fn deal(cx: &mut TestAppContext) -> Desk<'_> {
    let mut package = Package::default();
    let tabs = DEAL.iter().map(|(name, text)| TabFile {
        file: Package::file_for(name, &[]),
        name: (*name).into(),
        text: (*text).into(),
        ..Default::default()
    });
    package.tabs = tabs.collect();
    Desk::open_in(cx, tempfile::tempdir().unwrap(), package)
}

impl Desk<'_> {
    /// The names of the sheets, with `*` at the one that is shown.
    fn sheets(&mut self) -> Vec<String> {
        self.view(|view, _, _| {
            let tabs = view.book.doc().tabs.iter();
            let names = tabs.map(|tab| match tab.key == view.sheet() {
                true => format!("*{}", tab.name),
                false => tab.name.clone(),
            });
            names.collect()
        })
    }

    fn show_sheet(&mut self, place: usize) {
        self.view(|view, window, cx| view.show_sheet(view.sheets()[place], window, cx));
        self.wait(0);
    }
}

#[gpui_kit::test]
fn one_view_shows_the_sheets_and_takes_steps_back_where_they_were(cx: &mut TestAppContext) {
    let mut desk = deal(cx);
    desk.select("Sellers!B2");
    assert_eq!(desk.sheets(), ["Terms", "*Sellers", "Notes"]);
    desk.write("50");
    desk.keys("enter");
    desk.run(Command::PreviousSheet);
    desk.select("Terms!B2");
    assert_eq!(desk.at(), "Terms!B2 50");
    desk.run(Command::Undo);
    assert_eq!(desk.sheets(), ["Terms", "*Sellers", "Notes"]);
    assert_eq!(desk.at(), "Sellers!B2 40");
    desk.run(Command::NextSheet);
    desk.run(Command::NextSheet);
    assert_eq!(desk.sheets(), ["*Terms", "Sellers", "Notes"]);
    assert_eq!(desk.at(), "Terms!B2 40");

    // A formula goes on in another sheet, and its cell is there after it.
    desk.select("Terms!B1");
    desk.write("=");
    desk.show_sheet(1);
    desk.write("B2*2");
    desk.keys("enter");
    assert_eq!(desk.sheets(), ["*Terms", "Sellers", "Notes"]);
    desk.select("Terms!B1");
    assert_eq!(desk.at(), "Terms!B1 80");
}

#[gpui_kit::test]
fn each_change_of_the_sheets_is_one_step(cx: &mut TestAppContext) {
    let mut desk = deal(cx);
    let [terms, sellers] = desk.view(|view, _, _| [view.sheets()[0], view.sheets()[1]]);
    let start = ["*Terms", "Sellers", "Notes"];

    assert!(desk.view(|view, _, cx| view.rename_sheet(sellers, "Owners", cx)));
    assert_eq!(desk.sheets(), ["*Terms", "Owners", "Notes"]);
    assert!(!desk.view(|view, _, cx| view.rename_sheet(sellers, "Terms", cx)));
    assert!(desk.notice().unwrap().contains("Terms"));
    desk.run(Command::Undo);
    assert_eq!(desk.sheets(), start);

    desk.view(|view, _, cx| view.move_sheet(terms, 2, cx));
    assert_eq!(desk.sheets(), ["Sellers", "Notes", "*Terms"]);
    desk.run(Command::Undo);
    assert_eq!(desk.sheets(), start);

    let copy = desk.view(|view, window, cx| view.duplicate_sheet(terms, window, cx));
    let more = ["Terms", "*Terms 2", "Sellers", "Notes"];
    assert_eq!(desk.sheets(), more);
    desk.view(|view, _, cx| view.delete_sheet(copy.unwrap(), cx));
    // The one after it is shown.
    assert_eq!(desk.sheets(), ["Terms", "*Sellers", "Notes"]);
    desk.run(Command::Undo);
    assert_eq!(desk.sheets().len(), 4);
    desk.run(Command::Undo);
    assert_eq!(desk.sheets().len(), 3);

    desk.view(|view, window, cx| view.new_sheet(Some(terms), window, cx));
    assert_eq!(desk.sheets(), ["Terms", "*Sheet 4", "Sellers", "Notes"]);
    assert_eq!(desk.at(), "Grid!A1 ");
    desk.run(Command::Undo);
    desk.view(|view, window, cx| view.new_sheet(None, window, cx));
    assert_eq!(desk.sheets()[3], "*Sheet 4");
}

/// A folio of documents has no sheet until one makes the first.
#[gpui_kit::test]
fn the_first_sheet_comes_to_an_empty_book(cx: &mut TestAppContext) {
    let mut desk = Desk::open_in(cx, tempfile::tempdir().unwrap(), Package::default());
    desk.run(Command::NextSheet);
    desk.run(Command::Bold);
    assert_eq!(desk.sheets(), [""; 0]);
    desk.view(|view, window, cx| view.new_sheet(None, window, cx));
    assert_eq!(desk.sheets(), ["*Sheet 1"]);
    desk.write("7");
    desk.keys("enter");
    desk.select("A1");
    assert_eq!(desk.at(), "Grid!A1 7");
}

#[gpui_kit::test]
fn tables_that_are_related(cx: &mut TestAppContext) {
    let text = "::: table Clients\nName\nCity\n\n| Alder | Madrid\n| Birch | Porto\n:::\n\n\
        ::: table Payments\nClient\nAmount {number}\n\n| Birch | 5\n| Alder | 7\n:::\n";
    let mut desk = Desk::open(cx, text);
    // Whoever says that a column names clients says which column has their names.
    desk.view(|view, _, cx| {
        let id = |name: &str| view.book.doc().named(name).unwrap().id;
        let (clients, payments) = (id("Clients"), id("Payments"));
        view.edit("step-kind", cx, |book| {
            book.relate(payments, 1, Some(clients))
        });
    });
    let related = text
        .replace("Name\n", "Name {key}\n")
        .replace("Client\n", "Client {in=Clients}\n");
    assert_eq!(desk.text(), related);
    desk.select("Payments!A3");
    desk.run(Command::OpenRecord);
    assert_eq!(desk.at(), "Clients!A2 Alder");

    // Another name is offered to the others, as a step of its own.
    desk.write("Alder Ltd");
    desk.keys("enter");
    desk.cx.simulate_prompt_answer("Change Them Too");
    desk.cx.run_until_parked();
    assert_eq!(desk.text(), related.replace("Alder", "Alder Ltd"));
    desk.run(Command::Undo);
    desk.run(Command::Undo);
    assert_eq!(desk.text(), related);

    desk.select("Clients!A3");
    desk.run(Command::DeleteRows);
    let notice = desk.notice().unwrap();
    assert!(notice.contains("Payments[Client]"), "{notice}");
}
