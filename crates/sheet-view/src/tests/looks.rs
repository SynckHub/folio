//! Looks that depend on a value, and links.
use gpui_kit::{Modifiers, TestAppContext};

use super::Desk;
use crate::commands::Command;

const BOOK: &str = "\
::: grid Shares {rows=3 columns=2}
| Name | Number
| Ben | 60
| Anna | 40
:::

::: table Paid
Who
Amount {number}

| Ben | 480
| https://example.com/a?b=1&c=2 | -5
:::
";

#[gpui_kit::test]
fn conditional_formatting_is_added_changed_and_removed(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, BOOK);
    desk.select("Shares!B2:B3");
    desk.run(Command::ConditionalFormatting);
    desk.keys("enter");
    assert!(desk.notice().is_some(), "a value is missing");
    desk.write("50");
    desk.keys("enter");
    let rule = "\nB2:B3 {color=#9c0006 fill=#ffc7ce} when B2>50\n";
    let first = desk.text();
    assert!(first.contains(rule), "{first}");
    desk.run(Command::Undo);
    assert_eq!(desk.text(), BOOK);
    desk.run(Command::Redo);
    assert_eq!(desk.text(), first);

    desk.run(Command::ConditionalFormatting);
    desk.view(|view, window, cx| view.edit_condition(0, window, cx));
    desk.write("=B3");
    desk.keys("enter");
    let changed = rule.replace("50", "B3");
    assert_eq!(desk.text(), first.replace(rule, &changed));

    desk.run(Command::ConditionalFormatting);
    desk.view(|view, _, cx| view.remove_condition(0, cx));
    assert_eq!(desk.text(), BOOK);
    desk.keys("escape");

    desk.select("Paid!B2");
    desk.run(Command::ConditionalFormatting);
    desk.write("0");
    desk.keys("enter");
    let text = desk.text();
    let rule = "\nAmount {color=#9c0006 fill=#ffc7ce} when Amount>0\n";
    assert!(text.contains(rule), "{text}");
}

#[gpui_kit::test]
fn links_are_written_and_opened(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, BOOK);
    let click = |desk: &mut Desk, cell: &str| {
        desk.select(cell);
        desk.draw();
        let at = desk.view(|view, _, _| {
            let (id, row, column) = view.active().unwrap();
            view.cell_rect(id, (row, column)).unwrap().center()
        });
        let modifiers = desk.cx.update(|cx| Modifiers::secondary_key(cx));
        let mut cx = gpui_kit::VisualTestContext::from_window(desk.window, desk.cx);
        cx.simulate_click(at, modifiers);
        desk.draw();
    };
    // A text that is an address is a link by itself.
    click(&mut desk, "Paid!A3");
    let opened = desk.cx.opened_url();
    assert_eq!(opened.as_deref(), Some("https://example.com/a?b=1&c=2"));

    desk.select("Shares!A2");
    desk.run(Command::InsertLink);
    desk.write("Paid");
    desk.keys("enter");
    let text = desk.text();
    assert!(text.contains("\nA2 {link=\"#Paid\"}\n"), "{text}");
    click(&mut desk, "Shares!A2");
    assert!(desk.at().starts_with("Paid!A1 "));

    // One that the cell does not show opens as well.
    desk.select("Shares!A3");
    desk.run(Command::InsertLink);
    desk.write("example.org/x");
    desk.keys("enter");
    click(&mut desk, "Shares!A3");
    let opened = desk.cx.opened_url();
    assert_eq!(opened.as_deref(), Some("https://example.org/x"));

    // Written in an empty cell, the address is what it shows.
    desk.select("Shares!C1");
    desk.run(Command::InsertLink);
    desk.write("example.net");
    desk.keys("enter");
    let text = desk.text();
    assert!(
        text.contains("| Name | Number | https://example.net\n"),
        "{text}"
    );
    desk.run(Command::Undo);
    desk.run(Command::Undo);
    desk.run(Command::Undo);
    assert_eq!(desk.text(), BOOK);
}
