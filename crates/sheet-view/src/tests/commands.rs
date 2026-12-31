//! Each command, by what it does to the text of a file.
use gpui_kit::TestAppContext;

use super::Desk;
use crate::commands::Command;

const BOOK: &str = "\
::: text About
About the shares.
:::

::: grid Shares {rows=5 columns=4}
C {format=\"£#,##0.00\"}

C2:C3 = B2*2

| Name | Number | Value
| Ben | 60 | | x
| Anna | 40 | | y
| Total | =SUM(B2:B3)
:::

::: table Paid
When {date}
Who
Amount {number}
Tax = Amount*0.2

| 2026-11-04 | Ben | 480
| 2026-11-03 | Anna | 1250
| 2026-11-05 | Ben | 100
:::
";

/// The lines that went, with `-`, and those that came, with `+`.
fn difference(before: &str, after: &str) -> String {
    let (a, b): (Vec<_>, Vec<_>) = (before.lines().collect(), after.lines().collect());
    // The longest lines in common from each place on.
    let mut same = vec![vec![0; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            same[i][j] = match a[i] == b[j] {
                true => same[i + 1][j + 1] + 1,
                false => same[i + 1][j].max(same[i][j + 1]),
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut text = String::new();
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            (i, j) = (i + 1, j + 1);
        } else if i < a.len() && (j == b.len() || same[i + 1][j] >= same[i][j + 1]) {
            text += &format!("  - {}\n", a[i]);
            i += 1;
        } else {
            text += &format!("  + {}\n", b[j]);
            j += 1;
        }
    }
    text
}

/// What each command does to one or more cells of a grid and to one of a table.
/// It is one step, and undo and redo bring back the text and the place.
#[gpui_kit::test]
fn every_command_changes_only_what_it_says(cx: &mut TestAppContext) {
    use Command::*;
    // They show the book in another way, or depend on the clock or the place where
    // one is.
    const OTHERS: &[Command] = &[
        Undo,
        Redo,
        ShowPage,
        ShowPlainText,
        AsMoney,
        AsDate,
        InsertDate,
        InsertTime,
        ShowFormulas,
        SplitView,
        PrintLines,
    ];
    let mut desk = Desk::open(cx, BOOK);
    // All tabs, one after the other.
    let all = |desk: &mut Desk| {
        desk.view(|view, _, _| {
            let tabs = 0..view.book.doc().tabs.len();
            tabs.map(|tab| view.book.text(tab).unwrap())
                .collect::<String>()
        })
    };
    let place = |desk: &mut Desk| {
        desk.view(|view, _, _| {
            let cells: Vec<_> = view
                .selected_cells()
                .iter()
                .map(|c| c.to_string())
                .collect();
            view.active()
                .map(|place| (view.book.place_name(place), cells))
        })
    };
    let mut said = String::new();
    for start in ["Shares!B2:B3", "Shares!B3", "Paid!C3"] {
        for command in Command::ALL
            .iter()
            .filter(|command| !OTHERS.contains(command))
        {
            desk.select(start);
            let before = place(&mut desk);
            desk.run(*command);
            let (text, notice) = (all(&mut desk), desk.notice());
            let after = place(&mut desk);
            if text != BOOK || notice.is_some() || after != before {
                said += &format!("{start} {command:?}");
                if after != before {
                    let (at, cells) = after.clone().unwrap_or_default();
                    said += &format!(" > {at} {}", cells.join(" "));
                }
                said += "\n";
                said += &notice
                    .iter()
                    .map(|n| format!("  {n}\n"))
                    .collect::<String>();
                said += &difference(BOOK, &text);
            }
            desk.keys("escape escape");
            if text != BOOK {
                desk.run(Undo);
                assert_eq!(all(&mut desk), BOOK, "{start} {command:?}");
                assert_eq!(place(&mut desk), before, "{start} {command:?}");
                desk.run(Redo);
                assert_eq!(all(&mut desk), text, "{start} {command:?}");
                desk.run(Undo);
            }
        }
    }
    let known = include_str!("commands.txt");
    if said != known {
        let file = std::env::temp_dir().join("sheet-commands.txt");
        std::fs::write(&file, &said).unwrap();
        panic!(
            "{}\n(all of it is in {})",
            difference(known, &said),
            file.display()
        );
    }
}
