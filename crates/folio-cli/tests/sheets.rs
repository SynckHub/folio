//! The `folio` command on sheets, as an agent uses it.

use std::{
    fs,
    io::Write as _,
    path::Path,
    process::{Command, Output, Stdio},
};

use serde_json::{Value, json};

fn folio(arguments: &[&str], input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_folio-cli"))
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // It may have ended before it read everything.
    _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    child.wait_with_output().unwrap()
}

fn said(arguments: &[&str]) -> String {
    let output = folio(arguments, "");
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{arguments:?}: {error}");
    String::from_utf8(output.stdout).unwrap()
}

fn refused(arguments: &[&str]) -> String {
    let output = folio(arguments, "");
    assert!(!output.status.success(), "{arguments:?}");
    String::from_utf8(output.stderr).unwrap()
}

/// The example that `folio guide sheets` prints.
fn example() -> &'static str {
    let guide = sheet_tools::GUIDE;
    let start = guide.find("::: text Introduction").unwrap();
    &guide[start..guide.find("WHICH KIND").unwrap()]
}

fn made(folder: &Path, name: &str) -> String {
    let file = folder.join(name).to_str().unwrap().to_owned();
    let output = folio(&["new", &file, "--sheet", "--text", "-"], example());
    assert!(output.status.success());
    file
}

#[test]
fn the_example_of_the_guide_is_right() {
    let folder = tempfile::tempdir().unwrap();
    let file = &made(folder.path(), "deal.folio");
    assert_eq!(said(&["check", file]), "Nothing is wrong.\n");
    assert_eq!(said(&["read", file]).trim_end(), example().trim_end());
    assert_eq!(
        said(&["show", file, "Sellers"]),
        "Sellers (grid, 4 rows, 4 columns)
   | A | B | C | D
1 | Seller | Share | Price | Escrow
2 | Anna Ruiz | 40% | £480,000.00 | £48,000.00
3 | Ben Cole | 60% | £720,000.00 | £70,000.00
4 | Total | 100.00% | £1,200,000.00 | £118,000.00
"
    );
    let shown = said(&["show", file, "Payments"]);
    assert!(
        shown.ends_with("\ntotal |  |  |  | sum £1,730.00\n"),
        "{shown}"
    );
    assert_eq!(
        said(&[
            "query",
            file,
            "select Client, Total from Payments where Date > '2026-11-03'"
        ]),
        "| Client | Total\n| Birch | 576\n"
    );
}

#[test]
fn every_line_of_the_guide_about_reports_is_right() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("deal.folio");
    let file = file.to_str().unwrap();
    let reports = "
::: report By month
Due {format=\"£#,##0\"}
across Month

select Client, strftime('%Y-%m', Date) as Month, sum(Total) as Due
from Payments
group by Client, Month
:::

::: chart Shares
[window Sellers!A1:B3] {show=pie title=Shares height=240}
[window By month] {show=pie}
:::
";
    let text = example().trim_end().to_owned() + "\n" + reports;
    let output = folio(&["new", file, "--sheet", "--text", "-"], &text);
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{error}");
    assert_eq!(said(&["check", file]), "Nothing is wrong.\n");
    assert_eq!(
        said(&["show", file, "By month"]),
        "By month (report, 2 records, 2 columns)
   | A | B
1 | Client | 2026-11
2 | Alder | £1,500
3 | Birch | £576
"
    );
    let shown = said(&["show", file, "Shares"]);
    let first = "1. [window Sellers!A1:B3] {show=pie title=Shares height=240} draws Share\n";
    assert!(shown.starts_with("Shares (chart, 2 charts)\n"), "{shown}");
    assert!(shown.contains(first), "{shown}");
}

#[test]
fn every_line_of_the_guide_about_a_grid_is_right() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("a.fsheet");
    let grid = "::: grid One {rows=24 columns=8 freeze=B2 lines=no}
A {width=140 level=1}
2:2 {height=30 hidden}
B2:C5 {font=\"Arial\" size=11 indent=1 align=right vertical=middle color=#1f4e79}
B3 {border=thin bottom=\"thin #888888\" format=\"#,##0;(#,##0);-\"}
B4 {choice=\"Base, Upside, Downside\"}
A6:C6 {merge}

name Growth = B4
C2:C9 = B2*Growth
array F2:F4 = SEQUENCE(3)
loop D2:D9 {start=1}
vary B20:C21 {across=A2 down=A3}
check TRUE

| '00123 | a \\| b | one\\ntwo
:::
";
    fs::write(&file, grid).unwrap();
    let file = file.to_str().unwrap();
    assert_eq!(said(&["check", file]), "Nothing is wrong.\n");
    assert_eq!(said(&["read", file]), grid);
}

#[test]
fn an_edit_answers_with_what_it_did() {
    let folder = tempfile::tempdir().unwrap();
    let file = &made(folder.path(), "deal.folio");
    let edits = json!([
        {"set": "Terms!B2", "to": "20%"},
        {"add": "Payments", "rows": "| 2026-12-01 | Cedar | Open | 900"},
    ]);
    assert_eq!(
        said(&["edit", file, &edits.to_string()]),
        "Done. Results that changed:
Open by client: 1 record -> 2 records
Sellers!D2: £48,000.00 -> £96,000.00
Sellers!D4: £118,000.00 -> £166,000.00
Payments!E4: empty -> £180.00
Payments!F4: empty -> £1,080.00
"
    );
    let edit = json!({"old": "= Amount * 0.2", "new": "= Amonut * 0.2"});
    let answer = said(&["edit", file, &edit.to_string()]);
    assert!(answer.contains("Wrong since this edit:"), "{answer}");
    assert!(answer.contains("there is no name `Amonut`"), "{answer}");
}

/// Rows that are added in the text move no formula. It is said once, and it stays
/// in the list.
#[test]
fn rows_added_in_the_text_are_said() {
    let folder = tempfile::tempdir().unwrap();
    let file = &made(folder.path(), "deal.folio");
    let edit = |old: &str, new: &str| {
        let edit = json!({"old": old, "new": new}).to_string();
        said(&["edit", file, &edit])
    };
    let part = "Sellers: says 4 rows and has 5: rows were added in the text";
    let answer = edit("| Total |", "| Cy Dunn | 0\n| Total |");
    assert_eq!(answer.matches(part).count(), 1, "{answer}");
    // Each edit there says it again, whoever makes it, and no other one.
    let answer = edit("Cy Dunn", "Cy Dune");
    assert_eq!(answer.matches(part).count(), 1, "{answer}");
    let set = |place: &str| {
        let edit = json!({"set": place, "to": "3"}).to_string();
        said(&["edit", file, &edit])
    };
    let answer = set("Sellers!A4");
    assert_eq!(answer.matches(part).count(), 1, "{answer}");
    assert!(!answer.contains("Wrong since"), "{answer}");
    let answer = set("Terms!A2");
    assert!(!answer.contains(part), "{answer}");
    assert!(
        answer.contains("earlier problems are still there"),
        "{answer}"
    );
    let checked = || {
        let output = folio(&["check", file], "");
        assert!(!output.status.success());
        String::from_utf8(output.stdout).unwrap()
    };
    assert_eq!(checked().matches(part).count(), 1);
    // The right number in the text settles it.
    let answer = edit("{rows=4 ", "{rows=5 ");
    assert!(!answer.contains("rows were added"), "{answer}");
    assert!(!checked().contains("were added"));
    // The last record without its places is said once more when it gets them.
    let part = "record 2 has 3 values for 4 columns";
    let answer = edit("| Birch | Open | 480", "| Birch | Open");
    assert_eq!(answer.matches(part).count(), 1, "{answer}");
    let answer = set("Payments!D4");
    assert_eq!(answer.matches(part).count(), 1, "{answer}");
    let answer = set("Payments!D3");
    assert!(answer.contains("Settled by this edit"), "{answer}");
    assert_eq!(answer.matches(part).count(), 1, "{answer}");
    assert!(!checked().contains(part));
    // A formula that goes through the place fills it.
    let file = &made(folder.path(), "other.folio");
    said(&["edit", file, &json!({"insert": "Sellers!3:3"}).to_string()]);
    let text = said(&["read", file]);
    assert!(text.contains("C2:C4 = B2*Terms!$B$1"), "{text}");
    assert_eq!(said(&["check", file]), "Nothing is wrong.\n");
}

#[test]
fn an_edit_that_cannot_be_made_changes_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let path = made(folder.path(), "deal.folio");
    let before = fs::read(&path).unwrap();
    for (edit, reason) in [
        (
            json!([{"set": "Terms!B2", "to": "1"}, {"delete": "Nobody"}]),
            "change 2 of 2",
        ),
        (
            json!({"old": "Alder", "new": "a | b | c | d | e | f"}),
            "line 40 of the text",
        ),
        (json!({"old": "nowhere", "new": ""}), "not in the text"),
        (json!({"old": "Open", "new": "Due"}), "is there"),
        (
            json!({"old": "::: report", "new": "::: answer"}),
            "is not a kind of section",
        ),
        (
            json!({"add": "Payments", "rows": "| 1 | 2 | 3 | 4 | 5"}),
            "4 values",
        ),
        (json!({"rename": "Terms", "to": "Sellers"}), "Sellers"),
        (json!({"set": "Open by client!A2", "to": "1"}), ""),
    ] {
        let said = refused(&["edit", &path, &edit.to_string()]);
        assert!(said.contains(reason), "{edit}: {said}");
        assert!(said.contains("Nothing was changed."), "{said}");
        assert_eq!(fs::read(&path).unwrap(), before, "{edit}");
    }
}

#[test]
fn references_follow_what_moves() {
    let folder = tempfile::tempdir().unwrap();
    let file = &made(folder.path(), "deal.folio");
    let edits = json!([
        {"insert": "Terms!1:1"},
        {"rename": "Terms", "to": "Deal terms"},
        {"rename": "'Deal terms'!Escrow", "to": "Held_back"},
        {"rename": "Payments[Total]", "to": "With tax"},
        {"set": "Terms2", "to": "x"},
    ]);
    refused(&["edit", file, &edits.to_string()]);
    let edits = json!(edits.as_array().unwrap()[..4]);
    assert_eq!(
        said(&["edit", file, &edits.to_string()]),
        "Done. No result changed, only what was typed.\n"
    );
    let text = said(&["read", file]);
    for line in [
        "name Held_back = B3",
        "C2:C3 = B2*'Deal terms'!$B$2",
        "| Anna Ruiz | 40% | | =C2*Held_back",
        "select Client, sum(\"With tax\") as Due",
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }
    assert_eq!(said(&["check", file]), "Nothing is wrong.\n");
}

#[test]
fn comments_are_answered_and_closed() {
    let folder = tempfile::tempdir().unwrap();
    let file = &made(folder.path(), "deal.folio");
    said(&[
        "edit",
        file,
        r#"{"comment": "Sellers!C4", "text": "Is this net?", "by": "Ana"}"#,
    ]);
    let list = said(&["show", file]);
    let line = list
        .lines()
        .find(|line| line.starts_with("comment "))
        .unwrap();
    assert!(line.ends_with(" on Sellers!C4"), "{line}");
    let id = line.split(' ').nth(1).unwrap();
    // It goes along with its cell.
    said(&[
        "edit",
        file,
        &json!([{"insert": "Sellers!2:2"}, {"reply": id, "text": "Yes"}]).to_string(),
    ]);
    let shown = said(&["show", file, "Sellers!C5"]);
    assert!(
        shown.ends_with("on Sellers!C5\n  Ana: Is this net?\n  Assistant: Yes\n"),
        "{shown}"
    );
    said(&["edit", file, &json!({"resolve": id}).to_string()]);
    assert!(!said(&["show", file]).contains("comment "));
}

#[test]
fn a_long_table_is_read_in_parts() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("long.fsheet");
    let mut text =
        String::from("::: text A\nBefore\n:::\n\n::: table List\nName\nAmount {number}\n\n");
    for index in 1..=5000 {
        text += &format!("| Name {index} | {index}\n");
    }
    text += ":::\n\n::: text B\nAfter\n:::\n";
    fs::write(&file, &text).unwrap();
    let file = file.to_str().unwrap();
    let read = said(&["read", file]);
    assert!(read.contains("[4960 more records of List"), "{read}");
    assert!(read.ends_with("::: text B\nAfter\n:::\n"), "{read}");
    let (mut from, mut whole) = (1, String::new());
    loop {
        let part = said(&["read", file, "List", "--from", &from.to_string()]);
        assert!(part.len() < 25_000);
        match part.split_once("\n[Lines") {
            Some((lines, note)) => {
                whole += lines;
                let next = note.rsplit_once('=').unwrap().1;
                from = next.trim_end_matches([']', '.', '\n']).parse().unwrap();
            }
            None => {
                whole += &part;
                break;
            }
        }
    }
    assert_eq!(
        format!("::: text A\nBefore\n:::\n\n{whole}\n::: text B\nAfter\n:::\n"),
        text
    );
    let shown = said(&["show", file, "List!4001:5001"]);
    assert!(shown.contains("4001 | Name 4000 | 4000"), "{shown}");
    assert!(
        shown.contains("[801 more rows; go on with List!4201:5001]"),
        "{shown}"
    );
}

#[test]
fn an_agent_uses_it_as_tools() {
    let folder = tempfile::tempdir().unwrap();
    let file = &made(folder.path(), "deal.folio");
    let path = |name: &str| folder.path().join(name).to_str().unwrap().to_owned();
    let requests = [
        json!({"id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}),
        json!({"method": "notifications/initialized"}),
        json!({"id": 2, "method": "tools/list"}),
        json!({"id": 3, "method": "tools/call", "params": {"name": "edit", "arguments":
            {"file": file, "changes": [{"set": "Terms!B1", "to": 2400000}]}}}),
        json!({"id": 4, "method": "tools/call", "params": {"name": "show", "arguments":
            {"file": file, "name": "Sellers!C4"}}}),
        json!({"id": 5, "method": "tools/call", "params": {"name": "show", "arguments":
            {"file": "nowhere.folio"}}}),
        json!({"id": 6, "method": "tools/call", "params": {"name": "remove", "arguments": {}}}),
        json!({"id": 7, "method": "tools/call", "params": {"name": "export", "arguments":
            {"file": file, "to": path("deal.xlsx")}}}),
        json!({"id": 8, "method": "tools/call", "params": {"name": "import", "arguments":
            {"file": path("back.folio"), "from": path("deal.xlsx")}}}),
        json!({"id": 9, "method": "tools/call", "params": {"name": "new", "arguments":
            {"file": path("new.fsheet"), "text": "::: grid A {rows=1 columns=1}\n| =1/0\n:::\n"}}}),
        json!({"id": 10, "method": "tools/call", "params": {"name": "new", "arguments":
            {"file": file, "text": ""}}}),
        json!({"id": 11, "method": "tools/call", "params": {"name": "merge", "arguments":
            {"base": file, "mine": file, "theirs": file, "output": path("both.folio")}}}),
    ];
    let input: String = requests
        .iter()
        .map(|request| format!("{request}\n"))
        .collect();
    let output = folio(&["mcp"], &input);
    let answers: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(answers.len(), 11);
    let names: Vec<_> = answers[1]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "guide", "read", "show", "find", "edit", "ask", "check", "query", "new", "import",
            "export", "merge"
        ]
    );
    let text = |index: usize| {
        answers[index]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
    };
    let merged: Value = serde_json::from_str(text(10)).unwrap();
    assert_eq!(merged["cases"], json!([]));
    assert!(folder.path().join("both.folio").exists());
    assert!(
        text(2).contains("Sellers!C4: £1,200,000.00 -> £2,400,000.00"),
        "{}",
        text(2)
    );
    assert!(text(3).contains("4 | £2,400,000.00"), "{}", text(3));
    assert_eq!(answers[4]["result"]["isError"], true);
    assert_eq!(answers[5]["error"]["code"], -32602);
    assert!(text(6).contains("Created"), "{}", text(6));
    assert!(text(7).contains("grid Sellers"), "{}", text(7));
    assert!(text(8).contains("#DIV/0!"), "{}", text(8));
    assert_eq!(answers[9]["result"]["isError"], true);
}

#[test]
fn a_workbook_goes_to_excel_and_back() {
    let folder = tempfile::tempdir().unwrap();
    let file = &made(folder.path(), "deal.folio");
    let path = |name: &str| folder.path().join(name).to_str().unwrap().to_owned();
    let excel = &path("deal.xlsx");
    let answer = said(&["export", file, excel]);
    assert!(
        answer.ends_with("deal.xlsx.\nNot written: 2 checks.\n"),
        "{answer}"
    );
    assert!(refused(&["export", file, excel]).contains("already"));
    let back = &path("back.folio");
    let answer = said(&["import", excel, back]);
    assert!(
        answer.contains("10 formulas calculated again, all with the results of Excel.\nSheet "),
        "{answer}"
    );
    assert_eq!(
        said(&["show", back, "Sellers"]),
        said(&["show", file, "Sellers"])
    );
    let list = &path("payments.csv");
    said(&["export", file, list]);
    let text = fs::read_to_string(list).unwrap();
    assert!(
        text.starts_with(
            "Date,Client,Status,Amount,Tax,Total\n2026-11-03,Alder,Paid,1250,250,1500\n"
        )
    );
    said(&["import", list]);
    let list = path("payments.folio");
    assert!(said(&["read", &list]).contains("Total {number}\n"));
    assert!(refused(&["export", file, &path("a.txt")]).contains("expected a .pdf"));
}

#[test]
fn sheets_are_named_so() {
    let folder = tempfile::tempdir().unwrap();
    let file = &made(folder.path(), "deal.folio");
    let edits = json!([
        {"new_sheet": "Notes", "text": "::: text A\nFirst.\n:::\n"},
        {"old": "", "new": "\n::: text B\nSecond.\n:::\n", "sheet": "Notes"},
        {"rename": "Notes", "to": "Remarks"},
    ]);
    said(&["edit", file, &edits.to_string()]);
    assert_eq!(
        said(&["read", file, "Remarks"]),
        "::: text A\nFirst.\n:::\n\n::: text B\nSecond.\n:::\n"
    );
    assert!(said(&["read", file]).contains("=== sheet Remarks ===\n"));
    assert!(said(&["show", file]).contains("Sheet Remarks\n"));
}

#[test]
fn changes_together_do_what_they_do_one_after_another() {
    let changes = [
        json!({"set": "Terms!B1", "to": 2400000}),
        json!({"set": "Terms!B2", "to": "0.25"}),
        json!({"set": "Sellers!B2:B3", "to": "0.5"}),
        json!({"old": "Anna", "new": "Anne", "all": true}),
        json!({"old": "", "new": "More.\n"}),
        json!({"old": "| 1200000", "new": "| 1300000"}),
        json!({"insert": "Sellers!2:2"}),
        json!({"delete": "Sellers!3:3"}),
        json!({"rename": "Terms", "to": "Deal"}),
        json!({"rename": "Deal", "to": "Terms"}),
        json!({"add": "Terms", "rows": "| More | 7"}),
        json!({"old": "", "new": "::: grid New {rows=1 columns=1}\n| =Terms!B2\n:::\n"}),
        json!({"set": "New!A2", "to": "=A1*2"}),
        json!({"delete": "New"}),
    ];
    let folder = tempfile::tempdir().unwrap();
    let mut chance = 7_u32;
    let mut one_of = |count: usize| {
        chance = chance.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (chance >> 16) as usize % count
    };
    // What it holds and shows. The spelling can depend on the way there.
    let whole = |file: &str| {
        let sections = said(&["show", file]);
        let names = sections.lines().filter_map(|line| {
            let (_, name) = line.strip_prefix("- ")?.split_once(' ')?;
            Some(name.split_once(": ")?.0)
        });
        let shown = names.map(|name| said(&["show", file, name, "--formulas"]));
        sections.clone() + &shown.collect::<String>()
    };
    let mut done = 0;
    for turn in 0..60 {
        let one = &made(folder.path(), &format!("one{turn}.folio"));
        let many = &made(folder.path(), &format!("many{turn}.folio"));
        // What cannot be done alone is left out.
        let mut together = Vec::new();
        for _ in 0..2 + one_of(4) {
            let change = &changes[one_of(changes.len())];
            let output = folio(&["edit", one, &json!([change]).to_string()], "");
            if output.status.success() {
                together.push(change);
            }
        }
        if together.is_empty() {
            continue;
        }
        said(&["edit", many, &json!(together).to_string()]);
        assert_eq!(whole(many), whole(one), "{together:?}");
        done += together.len();
    }
    assert!(done > 120, "{done}");
}

/// What depends on the time is compared as it was when it was saved.
#[test]
fn results_are_compared_at_the_time_they_were_saved() {
    use sheet_format::{Input, Package, Publisher, Results};
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a.folio");
    let file = path.to_str().unwrap();
    let text = "::: grid A\n| =TODAY() | =A1-B2\n| | 43830\n:::\n";
    assert!(
        folio(&["new", file, "--sheet", "--text", "-"], text)
            .status
            .success()
    );
    let save = |day: f64| {
        let mut package = Package::open(&path).unwrap();
        let (tab, bytes) = package.results.first_key_value().unwrap();
        let (tab, mut results) = (tab.clone(), Results::read(bytes).unwrap());
        results.calculated = "2020-01-01T23:30:00-10:00".into();
        results.sections[0].cells[0].1 = Input::Number(day, None);
        results.sections[0].cells[1].1 = Input::Number(day - 43830.0, None);
        package.results.insert(tab, results.write().into());
        package.save(Publisher::default()).unwrap();
    };
    save(43831.0);
    let list = said(&["check", file]);
    assert!(!list.contains("saved as"), "{list}");
    // And what is shown is of today.
    assert!(!said(&["show", file, "A"]).contains("2020"));
    save(43832.0);
    let output = folio(&["check", file], "");
    let list = String::from_utf8(output.stdout).unwrap();
    assert!(list.contains("A!B1: saved as 2, now 1"), "{list}");
    let answer = said(&["edit", file, &json!({"set": "A!B2", "to": 1}).to_string()]);
    assert!(
        answer.contains("not as they were saved:\n- A!A1"),
        "{answer}"
    );
    assert!(!said(&["check", file]).contains("saved as"));
}

#[test]
fn an_agent_writes_bold_cells_as_in_a_document() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("costs.folio");
    let file = file.to_str().unwrap();
    let text = "::: grid Costs {rows=3 columns=2}\n| Rent | **1,240**\n| Power | 60\n| Sum | **=SUM(B1:B2)**\n:::\n";
    let output = folio(&["new", file, "--sheet", "--text", "-"], text);
    assert!(output.status.success());
    let shown = said(&["show", file, "Costs"]);
    assert!(shown.contains("3 | Sum | 1300"), "{shown}");
    let edits = json!([
        {"set": "Costs!B2", "to": "**75**"},
        {"set": "Costs!A2:B2", "to": "| Power and *water* | 80"},
        {"add": "Costs", "rows": "| **Paid** | ~~5~~"},
    ]);
    let output = folio(&["edit", file, "-"], &edits.to_string());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{error}");
    let now = text
        .replace("| Power | 60", "| Power and *water* | **80**")
        .replace("rows=3", "rows=4")
        .replace("B2)**\n", "B2)**\n| **Paid** | ~~5~~\n");
    assert_eq!(said(&["read", file]).trim_end(), now.trim_end());
}
