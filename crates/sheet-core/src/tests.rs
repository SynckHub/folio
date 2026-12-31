use sheet_format::{Area, Attribute, ButtonColumn, ChartKind, Input, Look, TabFile, Totals};

use crate::{
    Book, Filling, Id,
    pivot::{Field, Of, Order, Part, Show, Sum, Value},
};

pub(crate) fn tab(text: &str) -> TabFile {
    TabFile {
        file: "Model.fsheet".into(),
        name: "Model".into(),
        text: text.into(),
        ..Default::default()
    }
}

pub(crate) fn book(text: &str) -> Book {
    Book::open(&[tab(text)])
}

/// What a cell shows, `Terms!B2`, before its number format.
pub(crate) fn value(book: &Book, name: &str) -> String {
    let (section, cell) = name.rsplit_once('!').expect("a section");
    let section = book.doc().named(section).expect("the section");
    let cells = sheet_format::Cells::parse(cell).expect("a cell");
    let sheet = book.worksheet(section.id);
    match sheet.cell(cells.row as i32, cells.column as i32) {
        Some(cell) => match book.value_of(&cell) {
            Input::Number(number, _) => format!("{number}"),
            input => input.write(),
        },
        None => String::new(),
    }
}

/// Writes everything anew, as if every section had changed.
fn rewritten(book: &mut Book) -> String {
    for section in book.doc_mut().sections_mut() {
        section.written = None;
        section.earlier = None;
    }
    book.text(0).unwrap()
}

const EXAMPLE: &str = "\
::: text Introduction
# Completion statement

Payments due on completion.
:::

::: grid Terms {rows=2 columns=2}
name Rate = B1

| Rate | 0.1
| Escrow | =Rate*2
:::

::: grid Sellers {rows=4 columns=4}
A {width=180}
C:D {format=\"£#,##0.00\" width=140}
1:1 {bold fill=#f0f4fa}
A2:A3 {link=\"#Payments\"}
B2:B3 {scale=\"#f8696b #ffeb84 50% #63be7b\"}
B2:C4 {color=#ff0000} when $B2<5000
D {bold} when AND(D2>D1,D2>Rate)

C2:C3 = B2*Terms!$B$1
check C4=SUM(C2:C3)

| Seller | Shares | Payment | Escrow
| Anna Ruiz | 4000 | | =C2*Terms!$B$2
| Ben Cole | 6000 | | 7000
| Total | =SUM(B2:B3) | =SUM(C2:C3) | =SUM(D2:D3)+SUM(Payments[Total])
:::

::: table Payments
Date {date}
Client
Status {choice=\"Open, Paid\"}
Amount {number format=\"£#,##0.00\"}
Tax = Amount*Rate*2
Total = Amount+Tax
Amount {color=#ff0000} when Amount<Rate*2000
{fill=#fff2cc} when Status=\"Open\"
check Amount>0

| 2026-11-03 | Alder | Paid | 1250
| 2026-11-04 | Birch | Open | 480
| 2026-11-05 | Alder | Open | 100
:::

::: report Open by client
Due {format=\"£#,##0.00\"}
Due {bold} when Due>200

select Client, sum(Total) as Due, count(*) as Payments, min(Date) as First
from Payments
where Status = 'Open'
group by Client
order by Due desc
:::

::: grid Uses {rows=2 columns=2}
| =SUM('Open by client'[Due]) | =SUM(Payments[[Amount]:[Tax]])
| =XLOOKUP(\"Alder\",'Open by client'[Client],'Open by client'[First])
:::
";

/// Reports whose columns are only known with what they show.
const REPORTS: &str = "
::: report By status {pages=2}
Amount {format=\"0.0\"}
Alder {bold}
Gone {fill=#ffee00}
[across] {italic}
Amount {color=#ff0000} when Amount<500
Alder {strike} when Alder>Birch
Gone {bold} when Gone>1
[across] {bold} when 1
{italic} when Status=\"Open\"
across Client

select Status, Client, sum(Amount) as Amount
from Payments
group by Status, Client
:::

::: report Shares
Shares {bold} when Shares>5000

= Sellers!A1:C3
:::

::: report Turned
Escrow {scale=\"#ffffff #ff0000\"}
Escrow {bold} when Escrow>7000
across Shares

= HSTACK(Sellers!A1:B4,Sellers!D1:D4)
:::

::: report Both
select \"Sellers!A1\", Seller, \"4000\" from Shares left join Turned using (Seller)
:::

::: grid Reads {rows=2 columns=3}
| =SUM('By status'[Alder]) | =Turned!B2 | =SUM(Shares[Shares])
| =SUM(Turned[[4000]:[6000]]) | =COUNTA(Both!A1:C9)
:::

::: chart Drawn
[window By status] {show=column title=\"Payments {all}\"}
[window Sellers!A1:C4] {show=line width=300}
    [series Sellers!B2:B4] {color=red}
    [series Payments[Amount]] {right}
:::

::: buttons Which
Payments[Date] by quarter
Both[Seller] = \"Ana\", \"\"
:::
";

#[test]
fn a_file_calculates_and_is_written_the_same() {
    let mut book = book(EXAMPLE);
    assert_eq!(book.text(0).unwrap(), EXAMPLE);
    for (cell, expected) in [
        ("Terms!B2", "0.2"),
        ("Sellers!C2", "400"),
        ("Sellers!C4", "1000"),
        ("Sellers!D2", "80"),
        ("Payments!E2", "250"),
        ("Payments!F3", "576"),
        ("Open by client!A2", "Birch"),
        ("Open by client!B2", "576"),
        ("Open by client!C3", "1"),
        ("Open by client!D3", "46331"),
        ("Uses!A1", "696"),
        ("Uses!B1", "2196"),
        ("Uses!A2", "46331"),
        ("Sellers!D4", "9276"),
    ] {
        assert_eq!(value(&book, cell), expected, "{cell}");
    }
    assert_eq!(rewritten(&mut book), EXAMPLE);
}

/// The same cells written in other ways give the same standard text.
#[test]
fn looks_are_written_with_the_fewest_lines() {
    let mut book = book(
        "::: grid A {rows=5 columns=4 freeze=B2 lines=no}\n\
         2:2 {italic height=40 level=1 folded}\n\
         B:B {bold width=90}\n\
         B2 {bold=no}\n\
         A1:C1 {merge align=center}\n\
         D1:D5 {choice=\"x, y\"}\n\
         D3 {format=\"0.0%\"}\n\n\
         | '007 | | | 12%\n\
         | 2026-01-31 | TRUE | #N/A\n\
         | a\\|b\\nc | | | 0.5\n\
         :::\n",
    );
    assert_eq!(
        rewritten(&mut book),
        "::: grid A {rows=5 columns=4 freeze=B2 lines=no}\n\
         B {bold width=90}\n\
         2:2 {italic height=40 level=1 folded}\n\
         A1:C1 {align=center merge}\n\
         B2 {bold=no}\n\
         D3 {format=\"0.0%\"}\n\
         D1:D5 {choice=\"x, y\"}\n\n\
         | 007 | | | 12%\n\
         | 2026-01-31 | TRUE | #N/A\n\
         | a\\|b\\nc | | | 0.5\n\
         :::\n"
    );
}

#[test]
fn loops_and_tables_of_results() {
    let mut book = book(
        "::: grid Loan {rows=7 columns=5}\n\
         array E1:E2 = A1:A2*2\n\
         loop B3 {start=5}\n\
         vary B6:C7 {across=B1 down=B2}\n\n\
         | Rate | 0.1\n\
         | Start | 100\n\
         | Interest | =(B2+B4)/2*B1\n\
         | End | =B2+B3\n\
         | =B4 | 0 | 0.1\n\
         | 100\n\
         | 200\n\
         :::\n",
    );
    let text = book.text(0).unwrap();
    assert_eq!(rewritten(&mut book), text);
    assert_eq!(
        value(&book, "Loan!B4").parse::<f64>().unwrap().round(),
        111.0
    );
    assert_eq!(value(&book, "Loan!B7"), "200");
    assert!(value(&book, "Loan!C7").starts_with("221.05"));
    let loan = book.doc().named("Loan").unwrap().id;
    let input = |cell: &str, value: &str| (cell.to_owned(), value.to_owned());
    assert_eq!(
        book.trial(loan, 7, 3),
        Some(crate::Trial {
            formula: "=B4".into(),
            inputs: vec![input("B1", "0.1"), input("B2", "200")],
        })
    );
    assert_eq!(book.trial(loan, 7, 1), None);
    assert_eq!(value(&book, "Loan!E1"), "#VALUE!");
}

#[test]
fn what_is_wrong_stays_as_it_was_typed() {
    let mut book = book(
        "::: grid A {rows=1 columns=6}\n\
         | =Nope[x]+1 | =Gone!B2 | =Rat*2 | =SUM(( | =T[Y] | =B1:\n\
         :::\n\
         ::: table T\nX\nY = X+Z\n\n| a\n:::\n\
         ::: report O\nselect Nope from T\n:::\n\
         ::: report P\nselect * from O\n:::\n",
    );
    let text = book.text(0).unwrap();
    assert_eq!(rewritten(&mut book), text);
    let problem = |name: &str| {
        let section = book.doc().named(name).unwrap();
        section.report().unwrap().problem.clone().unwrap()
    };
    assert_eq!(problem("O"), "there is no column called `Nope`");
}

pub(crate) mod edits {
    use proptest::prelude::*;
    use sheet_format::{Area, Attribute, Cells, Look};

    use super::*;
    use crate::edit::{rename_column_in, rename_table_in};
    use crate::{
        Book, Conditional, Edge, Id, Kind, Limit, LimitKind, Math, NewAnswer, Of, Paste, Result,
        State, What,
    };
    use crate::{By, Series};

    pub(super) fn id(book: &Book, name: &str) -> Id {
        book.doc().named(name).expect("the section").id
    }

    fn cells(text: &str) -> Cells {
        Cells::parse(text).unwrap()
    }

    fn typed(book: &mut Book, at: &str, text: &str) -> Result<()> {
        let (section, cell) = at.rsplit_once('!').unwrap();
        let (id, cell) = (id(book, section), cells(cell));
        book.change("Type", |book| {
            book.set_input(id, cell.row, cell.column, Input::parse(text))
        })
    }

    #[test]
    fn typing_changes_what_depends_on_it() {
        let mut book = book(EXAMPLE);
        typed(&mut book, "Terms!B1", "0.2").unwrap();
        assert_eq!(value(&book, "Sellers!C2"), "800");
        assert_eq!(value(&book, "Open by client!B2"), "672");
        // Only the section that was changed is written anew.
        assert_eq!(
            book.text(0).unwrap(),
            EXAMPLE.replace("| Rate | 0.1", "| Rate | 0.2")
        );
        assert_eq!(book.undo().as_deref(), Some("Type"));
        assert_eq!(value(&book, "Open by client!B2"), "576");
        assert_eq!(book.text(0).unwrap(), EXAMPLE);
        assert_eq!(book.redo().as_deref(), Some("Type"));
        assert_eq!(value(&book, "Uses!A1"), "812");

        // A record right after the last one, and a grid that grows.
        typed(&mut book, "Payments!D5", "1000").unwrap();
        assert_eq!(value(&book, "Payments!F5"), "1400");
        typed(&mut book, "Terms!D5", "£1,200").unwrap();
        let text = book.text(0).unwrap();
        assert!(text.contains("| | | | 1000\n"), "{text}");
        assert!(
            text.contains("::: grid Terms {rows=5 columns=4}\nname")
                && text.contains("| | | | £1,200\n"),
            "{text}"
        );
        for at in ["Payments!E2", "Payments!Z2", "Open by client!A2"] {
            assert!(typed(&mut book, at, "1").is_err(), "{at}");
        }
        assert_eq!(book.text(0).unwrap(), text);
    }

    #[test]
    fn rows_and_columns_move_everything_that_refers_to_them() {
        let mut book = book(
            "::: grid A {rows=5 columns=3 freeze=A2}\n\
             B4 {choice=\"x\"}\n\
             1:1 {bold}\n\
             C3 {fill=#ff0000}\n\n\
             name Rate = B2\n\
             loop C4\n\
             check B5=SUM(B2:B4)\n\
             print A2:B4 {fit=width break=\"3 C\"}\n\n\
             | Name | Value\n\
             | One | 1\n\
             | Two | 2\n\
             | Three | 3 | =C4\n\
             | Total | =SUM(B2:B4) | =Rate\n\
             :::\n\
             ::: table T\nX {number}\nY = X*A!B3\ncheck X>A!$B$2\n\n| 5\n:::\n",
        );
        let a = id(&book, "A");
        book.change("Insert", |book| book.insert_rows(a, 3, 2))
            .unwrap();
        book.change("Insert", |book| book.insert_columns(a, 1, 1))
            .unwrap();
        let text = book.text(0).unwrap();
        assert_eq!(
            text,
            "::: grid A {rows=7 columns=4 freeze=A2}\n\
             1:1 {bold}\n\
             D5 {fill=#ff0000}\n\
             C6 {choice=x}\n\n\
             name Rate = C2\n\
             loop D6\n\
             check C7=SUM(C2:C6)\n\
             print B2:C6 {fit=width break=\"5 D\"}\n\n\
             | | Name | Value\n\
             | | One | 1\n|\n|\n\
             | | Two | 2\n\
             | | Three | 3 | =D6\n\
             | | Total | =SUM(C2:C6) | =Rate\n\
             :::\n\
             ::: table T\nX {number}\nY = X*A!$C$5\ncheck X>A!$C$2\n\n| 5\n:::\n"
                .replace("choice=x", "choice=\"x\"")
        );
        assert_eq!(value(&book, "T!B2"), "10");
        book.change("Delete", |book| book.delete_rows(a, 5, 2))
            .unwrap();
        assert_eq!(value(&book, "T!B2"), "#REF!");
        let text = book.text(0).unwrap();
        assert!(!text.contains("loop") && !text.contains("choice"), "{text}");
        assert!(
            text.contains("Y = X*A!#REF!") || text.contains("Y = X*#REF!"),
            "{text}"
        );
        for _ in 0..3 {
            book.undo().unwrap();
        }
        assert_eq!(value(&book, "T!B2"), "10");
    }

    #[test]
    fn a_page_cannot_start_after_the_end_of_the_sheet() {
        let mut book = book(
            "::: grid A {rows=2 columns=2}\nprint {break=\"2 1048576 C XFD\"}\n\n| 1\n| 2\n:::\n",
        );
        let a = id(&book, "A");
        book.change("Insert", |book| {
            book.insert_rows(a, 2, 1)?;
            book.insert_columns(a, 2, 1)
        })
        .unwrap();
        let text = book.text(0).unwrap();
        assert!(text.contains("print {break=\"3 D\"}"), "{text}");
    }

    #[test]
    fn a_name_changes_everywhere() {
        let mut book = book(EXAMPLE);
        let (terms, payments) = (id(&book, "Terms"), id(&book, "Payments"));
        let report = id(&book, "Open by client");
        book.change("Rename", |book| book.rename_section(terms, "Deal's terms"))
            .unwrap();
        book.change("Rename", |book| book.rename_section(payments, "Money"))
            .unwrap();
        book.change("Rename", |book| book.rename_section(report, "Open"))
            .unwrap();
        book.change("Rename", |book| book.rename_column(payments, 6, "With tax"))
            .unwrap();
        book.change("Rename", |book| book.rename_column(payments, 4, "Net"))
            .unwrap();
        book.change("Name", |book| book.set_name(terms, "Rate", "B1*2"))
            .unwrap();
        let text = book.text(0).unwrap();
        for expected in [
            "::: grid 'Deal's terms",
            "C2:C3 = B2*'Deal''s terms'!$B$1",
            "SUM(Money[With tax])",
            "Net {number",
            "Tax = Net*Rate*2",
            "With tax = Net+Tax",
            "check Net>0",
            "sum(\"With tax\") as Due",
            "from Money",
            "SUM(Open[Due])",
            "SUM(Money[[Net]:[Tax]])",
            "name Rate = B1*2",
        ] {
            assert!(
                text.contains(expected.trim_start_matches("::: grid '")),
                "{expected}\n{text}"
            );
        }
        assert_eq!(value(&book, "Money!E2"), "500");
        assert_eq!(value(&book, "Open!A2"), "Birch");
        assert!(book.findings().is_empty(), "{:?}", book.findings());
        while book.undo().is_some() {}
        assert_eq!(book.text(0).unwrap(), EXAMPLE);
    }

    #[test]
    fn a_question_follows_the_names_of_its_tables() {
        let sql = "select T.Net, x.Net, Net as Net, sum(net) Total, T as T, 'Net' -- Net\n\
                   from T x, (select Net from U) as y join \"T\" on T.Net = y.Net order by Net";
        assert_eq!(
            rename_table_in(sql, "T", "All of it"),
            "select \"All of it\".Net, x.Net, Net as Net, sum(net) Total, T as T, 'Net' -- Net\n\
             from \"All of it\" x, (select Net from U) as y join \"All of it\" \
             on \"All of it\".Net = y.Net order by Net"
        );
        assert_eq!(
            rename_column_in(sql, "T", "Net", "Sum", true),
            "select T.Sum, x.Sum, Sum as Net, sum(Sum) Total, T as T, 'Net' -- Net\n\
             from T x, (select Sum from U) as y join \"T\" on T.Sum = y.Net order by Net"
        );
        assert_eq!(
            rename_column_in(sql, "T", "Net", "Sum", false),
            "select T.Sum, x.Sum, Net as Net, sum(net) Total, T as T, 'Net' -- Net\n\
             from T x, (select Net from U) as y join \"T\" on T.Sum = y.Net order by Net"
        );
    }

    #[test]
    fn what_goes_away_leaves_errors_that_say_so() {
        let mut book = book(EXAMPLE);
        let (terms, payments) = (id(&book, "Terms"), id(&book, "Payments"));
        book.change("Delete", |book| book.delete_column(payments, 5))
            .unwrap();
        let text = book.text(0).unwrap();
        assert!(text.contains("Total = Amount+Tax"), "{text}");
        assert!(text.contains("SUM(Payments[[Amount]:[Tax]])"), "{text}");
        assert_eq!(value(&book, "Payments!E2"), "#NAME?");
        let found: Vec<_> = book
            .findings()
            .into_iter()
            .map(|f| (f.name, f.message))
            .collect();
        let has = |name: &str, part: &str| {
            assert!(
                found.iter().any(|(n, m)| n == name && m.contains(part)),
                "{name} {found:#?}"
            );
        };
        has("Payments!E2:E4", "there is no name `Tax`");
        has("Uses!B1", "`Payments` has no column `Tax`");
        has("'Open by client'", "has #NAME? in row 2");
        // It comes back when the column does.
        book.change("Add", |book| book.add_column(payments, 5, Some("tax")))
            .unwrap();
        assert_eq!(value(&book, "Payments!F2"), "1250");
        assert_eq!(value(&book, "Uses!B1"), "1830");
        book.change("Delete", |book| book.delete_section(terms))
            .unwrap();
        assert_eq!(value(&book, "Sellers!C2"), "#REF!");
        assert!(book.text(0).unwrap().contains("C2:C3 = B2*Terms!$B$1"));
        while book.undo().is_some() {}
        assert_eq!(book.text(0).unwrap(), EXAMPLE);
    }

    /// What each cell of some says, with a `|` between each two.
    fn rows(book: &Book, id: Id, area: &str) -> Vec<String> {
        let area = cells(area);
        let row = |row| {
            let cells = (area.column..=area.last_column).map(|c| book.input(id, row, c).write());
            cells.collect::<Vec<_>>().join("|")
        };
        (area.row..=area.last_row).map(row).collect()
    }

    #[test]
    fn cells_are_pasted_in_every_way() {
        let text = "::: grid A {rows=3 columns=8}\nA1:A2 {fill=yellow bottom=thin}\n\n\
                    | 10% | =A1*2+$D$1 | | 5\n| 3 | x | | =D1*2\n| 7\n:::\n";
        for (what, to, changes, shown) in [
            (What::Values, "F1", "", ["0.1|5.2|", "3|x|"]),
            (What::Formulas, "F1", "", ["0.1|=F1*2+$D$1|", "3|x|"]),
            (What::Looks, "F1", "", ["||", "||"]),
            // With what is there.
            (What::Values, "D1", "add", ["5.1|5.2|", "=D1*2+3||"]),
            (
                What::Formulas,
                "D1",
                "multiply",
                ["0.5|=0*(D1*2+$D$1)|", "=D1*2*3||"],
            ),
            // A row for each column.
            (What::Formulas, "F1", "turned", ["0.1|3|", "=F1*2+$D$1|x|"]),
            (What::Links, "F1", "", ["=A1|=B1|", "=A2|=B2|"]),
        ] {
            let mut book = book(text);
            let a = id(&book, "A");
            let clip = book.copy(a, cells("A1:C2")).unwrap();
            let how = Paste {
                what,
                math: match changes {
                    "add" => Some(Math::Add),
                    "multiply" => Some(Math::Multiply),
                    _ => None,
                },
                skips_empty: false,
                turned: changes == "turned",
            };
            let pasted = book.change("Paste", |book| book.paste(a, cells(to), &clip, how));
            let area = pasted.unwrap().cells;
            let area = Cells {
                last_row: area.row + 1,
                last_column: area.column + 2,
                ..area
            };
            let there = rows(&book, a, &area.to_string());
            let there: Vec<_> = there.iter().map(|row| row.replace("10%", "0.1")).collect();
            assert_eq!(there, shown, "{what:?} {changes}");
            let look = book.look(a, 1, area.column);
            let has_look = look.get(Attribute::Fill).is_some();
            assert_eq!(has_look, what == What::Looks, "{what:?}");
            book.undo();
            assert_eq!(book.text(0).unwrap(), text);
        }
    }

    #[test]
    fn cells_of_another_workbook_bring_what_they_need() {
        let model = "::: grid Model {rows=5 columns=5 plain}\n\
                     A:A {width=200}\nB:B {level=1 hidden}\nC:C {level=1}\n3:3 {height=40}\n\
                     C2 {choice=\"Low, High\"}\n\
                     C2:C3 {bold} when C2>$B$2\n\n\
                     name Growth = B2\nname Rate = Inputs!B1\n\n\
                     | | 2024 | 2025\n| Sales | 100 | =B2*(1+$B$3)\n| Up | 0.5 | =Growth*2\n\
                     | Tax | =B2*Rate | =Inputs!$B$1*C2\n:::\n";
        let other = book(&format!(
            "{model}\n::: grid Inputs {{rows=2 columns=2}}\n| Rate | 0.2\n| x | =B1\n:::\n\
             ::: grid Apart {{rows=1 columns=1}}\n| 1\n:::\n"
        ));
        let from = id(&other, "Model");
        let clip = other.copy_outside(from, cells("A1:C4")).unwrap();

        // Without the sheet that they read, those formulas have their values.
        let mut here = book("::: grid Here {rows=2 columns=2}\n:::\n");
        let to = id(&here, "Here");
        let paste = |book: &mut Book, to: Id, at: &str| {
            book.change("Paste", |book| {
                book.paste(to, cells(at), &clip, Paste::default())
            })
            .unwrap()
        };
        let pasted = paste(&mut here, to, "B2");
        assert_eq!((pasted.values, pasted.cells), (2, cells("B2:D5")));
        assert_eq!(pasted.missing.iter().collect::<Vec<_>>(), ["Inputs"]);
        assert_eq!(
            rows(&here, to, "B2:D5"),
            [
                "|2024|2025",
                "Sales|100|=C3*(1+$C$4)",
                "Up|0.5|=Growth*2",
                "Tax|20|30"
            ]
        );
        assert_eq!(value(&here, "Here!D4"), "200");
        let written = here.text(0).unwrap();
        for line in [
            "B {width=200}",
            "C {hidden}",
            "C:D {level=1}",
            "4:4 {height=40}",
            "D3 {choice=\"Low, High\"}",
            "D3:D4 {bold} when D3>$C$3",
            "name Growth = C3",
        ] {
            assert!(written.contains(line), "{line} is not in {written}");
        }
        here.undo();

        // With it, all of them are formulas.
        let sheets = other.sheets_for(&pasted.missing);
        assert_eq!(sheets.into_iter().collect::<Vec<_>>(), [0]);
        let mut here = book(
            "::: grid Here {rows=1 columns=1}\n:::\n::: grid Inputs {rows=1 columns=2}\n| Rate | 0.3\n:::\n",
        );
        let to = id(&here, "Here");
        assert_eq!(paste(&mut here, to, "A1").values, 0);
        assert_eq!(
            rows(&here, to, "B4:C4"),
            ["=B2*Inputs!$B$1|=Inputs!$B$1*C2"]
        );
        assert_eq!(value(&here, "Here!B4"), "30");
        assert!(
            here.text(0)
                .unwrap()
                .contains("::: grid Here {rows=4 columns=3}")
        );
        // Beside other cells the columns stay as they are.
        paste(&mut here, to, "A7");
        assert!(!here.text(0).unwrap().contains("7:7"));
    }

    #[test]
    fn cells_are_copied_moved_and_filled() {
        let mut book = book(
            "::: grid A {rows=4 columns=4}\nA1:B1 {bold merge}\n\n\
             name First = A2\n\n\
             | Title\n| 1 | =A2*2 | =$A$2+B2 | Jan\n| 3 | =A3*2 | | 2026-01-31\n| 5 | | | 2026-02-28\n:::\n\
             ::: grid B {rows=1 columns=1}\n| =SUM(A!A2:A3)+A!B2+First\n:::\n",
        );
        let (a, b) = (id(&book, "A"), id(&book, "B"));
        let clip = book.copy(a, cells("A1:C2")).unwrap();
        book.change("Paste", |book| {
            book.paste(b, cells("B3"), &clip, Paste::default())
        })
        .unwrap();
        assert_eq!(book.input(b, 4, 3).write(), "=B4*2");
        assert_eq!(book.input(b, 4, 4).write(), "=$A$2+C4");
        assert_eq!(book.merges(b), [cells("B3:C3")]);
        book.undo();
        book.change("Fill", |book| {
            book.fill(a, cells("A2:D2"), cells("A2:D4"), Filling::Usual)
        })
        .unwrap();
        assert_eq!(book.input(a, 4, 3).write(), "=$A$2+B4");
        assert_eq!(book.input(a, 4, 4).write(), "Mar");
        assert_eq!(value(&book, "A!A4"), "1");
        book.undo();
        book.change("Fill", |book| {
            book.fill(a, cells("A2:A4"), cells("A2:A6"), Filling::Usual)
        })
        .unwrap();
        book.change("Fill", |book| {
            book.fill(a, cells("D3:D4"), cells("D3:D6"), Filling::Usual)
        })
        .unwrap();
        assert_eq!(
            (value(&book, "A!A6"), book.input(a, 6, 4).write()),
            ("9".into(), "2026-04-30".into())
        );
        book.undo();
        book.undo();
        // Everything that refers to the cells follows them to the other grid.
        book.change("Move", |book| book.move_cells(a, cells("A2:B3"), b, (5, 2)))
            .unwrap();
        assert_eq!(book.input(b, 1, 1).write(), "=SUM(B5:B6)+C5+First");
        assert_eq!(book.input(b, 5, 3).write(), "=B5*2");
        assert_eq!(book.input(a, 2, 3).write(), "=B!$B$5+B!C5");
        assert_eq!(book.names(b), [("First".to_string(), "B5".to_string())]);
        assert_eq!(value(&book, "B!A1"), "7");
        assert_eq!(value(&book, "A!C2"), "3");
        book.undo();
        book.change("Sort", |book| book.sort(a, cells("A2:B4"), &[(1, true)]))
            .unwrap();
        assert_eq!(
            (value(&book, "A!A2"), value(&book, "A!B3")),
            ("5".into(), "6".into())
        );
        assert_eq!(book.input(a, 3, 2).write(), "=A3*2");
    }

    #[test]
    fn cells_are_put_in_and_taken_away_and_the_others_move() {
        let text = "::: grid A {rows=6 columns=4}\nB2:B4 {bold}\n\
             B1:B4 {color=#ff0000} when B1>2\n\nname Rate = B3\n\n\
             | Jan | 1 | x | =SUM(B1:B4)\n| Feb | 2 | | =Rate*2\n\
             | Mar | 3 | | =SUM(A3:B3)\n| Apr | =B3+1 | y | =$B$4\n:::\n";
        let mut book = book(text);
        let a = id(&book, "A");
        let mut after = |what: &dyn Fn(&mut Book) -> crate::Result<()>, lines: &str| {
            book.change("", what).unwrap();
            let new = book.text(0).unwrap();
            let size = new.lines().next().unwrap();
            let body = new
                .split_once("rows=")
                .unwrap()
                .1
                .split_once("}\n")
                .unwrap();
            assert_eq!(body.1, format!("{lines}\n:::\n"), "{size}");
            assert_eq!(super::book(&new).text(0).unwrap(), new);
            book.undo();
            assert_eq!(book.text(0).unwrap(), text);
        };
        // What reads the whole column reads the new ones too, and what reads across does not move.
        after(
            &|b| b.insert_cells(a, cells("B3"), true),
            "B2:B5 {bold}\nB1:B5 {color=#ff0000} when B1>2\n\nname Rate = B4\n\n\
             | Jan | 1 | x | =SUM(B1:B5)\n| Feb | 2 | | =Rate*2\n\
             | Mar | | | =SUM(A3:B3)\n| Apr | 3 | y | =$B$5\n| | =B4+1",
        );
        after(
            &|b| b.delete_cells(a, cells("B3"), true),
            "B2:B3 {bold}\nB1:B3 {color=#ff0000} when B1>2\n\nname Rate = #REF!\n\n\
             | Jan | 1 | x | =SUM(B1:B3)\n| Feb | 2 | | =Rate*2\n\
             | Mar | =#REF!+1 | | =SUM(A3:B3)\n| Apr | | y | =$B$3",
        );
        after(
            &|b| b.insert_cells(a, cells("B3:B4"), false),
            "B2 {bold}\nC3:C4 {bold}\nB1:B4 {color=#ff0000} when B1>2\n\nname Rate = C3\n\n\
             | Jan | 1 | x | =SUM(B1:B4)\n| Feb | 2 | | =Rate*2\n\
             | Mar | | 3 | | =SUM(A3:C3)\n| Apr | | =C3+1 | y | =$C$4",
        );
    }

    #[test]
    fn a_series_goes_on_by_its_step_until_its_end() {
        let mut book = book("::: grid A {rows=2 columns=2}\n\n| 1\n:::\n");
        let a = id(&book, "A");
        let series = |by, step, until| Series { by, step, until };
        let mut after = |first: &str, area: &str, how: Series, expected: &str| {
            let state = book.text(0);
            book.change("", |book| {
                book.set_input(a, 1, 1, Input::parse(first))?;
                let to = book.fill_series(a, cells(area), true, how)?;
                let shown = to
                    .iter()
                    .map(|(row, column)| book.input(a, row, column).write());
                assert_eq!(shown.collect::<Vec<_>>().join(" "), expected, "{how:?}");
                Ok(())
            })
            .unwrap();
            book.undo();
            assert_eq!(book.text(0), state);
        };
        after("1", "A1:A4", series(By::Add, 0.1, None), "1 1.1 1.2 1.3");
        after("3", "A1", series(By::Multiply, 2., Some(30.)), "3 6 12 24");
        after("10", "A1", series(By::Add, -4., Some(0.)), "10 6 2");
        // One that comes to its end leaves the rest as it was.
        after("5", "A1:A4", series(By::Add, 5., Some(10.)), "5 10  ");
        after(
            "2026-01-31",
            "A1:A4",
            series(By::Months, 1., None),
            "2026-01-31 2026-02-28 2026-03-31 2026-04-30",
        );
        after(
            "2024-02-29",
            "A1:A3",
            series(By::Years, 1., None),
            "2024-02-29 2025-02-28 2026-02-28",
        );
        // A Thursday, and no Saturday or Sunday.
        after(
            "2026-01-01",
            "A1:A4",
            series(By::Workdays, 1., None),
            "2026-01-01 2026-01-02 2026-01-05 2026-01-06",
        );
        for (first, how) in [
            ("x", series(By::Add, 1., None)),
            ("1", series(By::Add, 0., Some(5.))),
            ("1", series(By::Add, 1., None)),
        ] {
            let done = book.change("", |book| {
                book.set_input(a, 1, 1, Input::parse(first))?;
                book.fill_series(a, cells("A1"), true, how)
            });
            assert!(done.is_err(), "{first} {how:?}");
        }
    }

    #[test]
    fn cells_are_filled_in_the_way_that_one_chooses() {
        let mut book = book("::: grid A {rows=4 columns=2}\nA1 {bold}\nA2 {italic}\n\n| 1\n:::\n");
        let a = id(&book, "A");
        for (how, expected) in [
            (Filling::Usual, ["1 bold", "1 bold"]),
            (Filling::GoOn, ["2 bold", "3 bold"]),
            (Filling::Looks, [" bold", " bold"]),
            (Filling::Contents, ["1 italic", "1 "]),
        ] {
            book.change("", |book| book.fill(a, cells("A1"), cells("A1:A3"), how))
                .unwrap();
            let shown = [2, 3].map(|row| {
                let look = book.look(a, row, 1);
                let looks = [("bold", Attribute::Bold), ("italic", Attribute::Italic)];
                let looks = looks.iter().filter(|(_, look_of)| look.has(*look_of));
                let looks: String = looks.map(|(name, _)| *name).collect();
                format!("{} {looks}", book.input(a, row, 1).write())
            });
            assert_eq!(shown, expected, "{how:?}");
            book.undo();
        }
    }

    #[test]
    fn a_column_is_filled_from_an_example() {
        let text = "::: table T\nName\nMail\nYear\n\n\
             | Smith, John | john@smith.com | 2024\n| Ruiz, Ana | | \n| | | 2020\n| Holt, Eve | | \n:::\n";
        let mut book = book(text);
        let t = id(&book, "T");
        let count = book.change("", |book| book.fill_from_example(t, cells("A2:A5"), 2));
        assert_eq!(count.unwrap(), 2);
        let mail = |book: &Book, row| book.input(t, row, 2).write();
        assert_eq!(mail(&book, 3), "ana@ruiz.com");
        assert_eq!(mail(&book, 4), "", "nothing is beside it");
        assert_eq!(mail(&book, 5), "eve@holt.com");
        book.undo();
        assert_eq!(book.text(0).unwrap(), text);
        let unclear = book.change("", |book| book.fill_from_example(t, cells("A2:A5"), 3));
        assert!(unclear.is_err());
        // The names of columns are no example, though they are texts like all others.
        let text = "::: grid A {rows=3 columns=2}\n| Client | Short\n| Anna Ruiz | A. Ruiz\n| Ben Lowe\n:::\n";
        let mut book = self::book(text);
        let a = id(&book, "A");
        let count = book.change("", |book| book.fill_from_example(a, cells("A1:B3"), 2));
        assert_eq!(count.unwrap(), 1);
        assert_eq!(book.input(a, 3, 2).write(), "B. Lowe");
    }

    #[test]
    fn whole_lines_move_with_what_belongs_to_them() {
        let mut book = book(
            "::: grid A {rows=4 columns=4}\nname Rate = B1\nB {width=140}\nC2 {bold}\n\n\
             | One | 2 | 3 | =B1+C1\n| 5 | 6 | 7 | =SUM(A2:C2)\n| 8 | =Rate*2 | 9 | =B3\n| x | | | =SUM(C1:C3)\n:::\n",
        );
        let a = id(&book, "A");
        let before = book.text(0).unwrap();
        let to = book.change("Move", |book| book.move_columns(a, 2, 1, 4));
        assert_eq!(to.unwrap(), 3);
        assert_eq!(book.input(a, 1, 4).write(), "=C1+B1");
        assert_eq!(book.input(a, 4, 4).write(), "=SUM(B1:B3)");
        assert_eq!(book.names(a), [("Rate".to_string(), "C1".to_string())]);
        assert_eq!(value(&book, "A!C3"), "4");
        assert!(book.text(0).unwrap().contains("\nC {width=140}\n"));
        assert_eq!(book.look(a, 2, 2).get(Attribute::Bold), Some("yes"));
        book.undo();
        assert_eq!(book.text(0).unwrap(), before);
        // A range has what it had in another order, and loses what is taken out of it.
        book.change("Move", |book| book.move_columns(a, 1, 1, 3))
            .unwrap();
        assert_eq!(book.input(a, 2, 4).write(), "=SUM(A2:C2)");
        book.undo();
        book.change("Move", |book| book.move_columns(a, 1, 1, 5))
            .unwrap();
        assert_eq!(book.input(a, 2, 3).write(), "=SUM(A2:B2)");
        book.undo();
        let to = book.change("Move", |book| book.move_rows(a, 3, 2, 1));
        assert_eq!(to.unwrap(), 1);
        assert_eq!(value(&book, "A!B1"), "4");
        assert_eq!(book.input(a, 3, 4).write(), "=B3+C3");
        book.undo();
        // Joined cells stay together, and nothing is changed.
        book.change("Merge", |book| book.merge(a, cells("A4:B4")))
            .unwrap();
        let joined = book.text(0).unwrap();
        let split = book.change("Move", |book| book.move_columns(a, 2, 1, 4));
        assert!(split.unwrap_err().contains("joined"));
        assert_eq!(book.text(0).unwrap(), joined);
    }

    #[test]
    fn rows_that_repeat_go_and_texts_are_split() {
        let mut book = book(
            "::: grid A {rows=5 columns=3}\n| Ann Lee | 1 | x\n| Bo Ray | 2 | x\n| ann lee | 1 | y\n\
             | Cy | 1 | =B1\n| Total | =SUM(B1:B4)\n:::\n\n\
             ::: table T\nName\nCity\n\n| Ann, 3, 2026-01-02 | X\n| Bo, 4, 2026-01-03 | Y\n| Ann, 3, 2026-01-02 | X\n:::\n",
        );
        let (a, t) = (id(&book, "A"), id(&book, "T"));
        let before = book.text(0).unwrap();
        let gone = book.change("", |book| {
            book.remove_duplicates(a, cells("A1:C4"), &[1, 2])
        });
        assert_eq!(gone.unwrap(), 1);
        assert_eq!(book.shown_text(a, 3, 1), "Cy");
        assert_eq!(book.shown_text(a, 4, 1), "");
        assert_eq!(value(&book, "A!B5"), "4");
        book.undo();
        let gone = book.change("", |book| {
            book.remove_duplicates(t, cells("A1:B4"), &[1, 2])
        });
        assert_eq!(
            (gone.unwrap(), book.section(t).unwrap().size()),
            (1, (3, 2))
        );
        // What stands beside a text is not written over.
        let count = book.change("", |book| book.split_text(a, cells("A1:A4"), " "));
        assert_eq!(count.unwrap(), 2);
        assert_eq!(value(&book, "A!B1"), "Lee");
        assert_eq!(book.input(a, 5, 3).write(), "=SUM(C1:C4)");
        let count = book.change("", |book| book.split_text(t, cells("A1:A3"), ","));
        assert_eq!(count.unwrap(), 3);
        let text = book.text(0).unwrap();
        assert!(
            text.contains("Name 2 {number}\nName 3 {date}\nCity\n\n| Ann | 3 | 2026-01-02 | X\n"),
            "{text}"
        );
        for _ in 0..3 {
            book.undo();
        }
        assert_eq!(book.text(0).unwrap(), before);
    }

    #[test]
    fn a_limit_is_a_check_that_can_be_read_again() {
        let mut book = book(
            "::: grid A {rows=3 columns=2}\ncheck B1 = 1\n\n| 5 | 1\n| 12\n|\n:::\n\n\
             ::: table T\nDay {date}\n\n| 2026-01-02\n:::\n",
        );
        let (a, t) = (id(&book, "A"), id(&book, "T"));
        let column = Area::Columns { first: 1, last: 1 };
        let limit = |kind, from: &str, to: &str| Limit {
            kind,
            from: from.into(),
            to: to.into(),
        };
        for (of, limit, check) in [
            (
                a,
                limit(LimitKind::Number, "1", "10"),
                "IF(A1:A3=\"\",TRUE,ISNUMBER(A1:A3)*(A1:A3>=1)*(A1:A3<=10))",
            ),
            (
                a,
                limit(LimitKind::Whole, "", "B1"),
                "IF(A1:A3=\"\",TRUE,(A1:A3=INT(A1:A3))*(A1:A3<=B1))",
            ),
            (
                a,
                limit(LimitKind::Length, "", "1"),
                "IF(A1:A3=\"\",TRUE,LEN(A1:A3)<=1)",
            ),
            (
                t,
                limit(LimitKind::Date, "2026-02-01", ""),
                "IF(Day=\"\",TRUE,ISNUMBER(Day)*(Day>=DATE(2026,2,1)))",
            ),
        ] {
            book.change("", |book| book.set_limit(of, column, Some(&limit)))
                .unwrap();
            assert_eq!(book.checks(of).last().unwrap(), check);
            assert_eq!(book.limit(of, column), Some(limit));
            assert!(!book.findings().is_empty(), "{check}");
        }
        book.change("", |book| book.set_limit(a, column, None))
            .unwrap();
        assert_eq!(book.checks(a), ["B1=1"]);
    }

    #[test]
    fn a_table_can_be_shaped() {
        let mut book = book(EXAMPLE);
        let payments = id(&book, "Payments");
        book.change("Sort", |book| {
            book.sort(payments, cells("A2:F9"), &[(2, false), (1, true)])
        })
        .unwrap();
        assert_eq!(book.input(payments, 2, 1).write(), "2026-11-05");
        book.change("Move", |book| book.move_columns(payments, 4, 1, 1))
            .unwrap();
        assert_eq!(value(&book, "Payments!F3"), "1500");
        let mut look = Look::default();
        look.set(Attribute::Type, "number");
        book.change("Kind", |book| book.set_column_look(payments, 3, &look))
            .unwrap();
        assert!(
            book.findings()
                .iter()
                .any(|f| f.message.contains("does not fit `Client`"))
        );
        book.change("Formula", |book| {
            book.set_column_formula(payments, 6, Some("[@Amount]*3"))
        })
        .unwrap();
        assert_eq!(value(&book, "Payments!F2"), "300");
        book.change("Typed", |book| book.set_column_formula(payments, 6, None))
            .unwrap();
        assert!(
            book.text(0)
                .unwrap()
                .contains("| 1250 | 2026-11-03 | Alder | Paid | 3750\n")
        );
        book.change("Delete", |book| book.delete_records(payments, 2, 3))
            .unwrap();
        assert_eq!(value(&book, "Open by client!A2"), "");
        assert_eq!(value(&book, "Sellers!D4"), "7080");
        typed(&mut book, "Payments!A2", "7").unwrap();
        assert_eq!(value(&book, "Payments!E2"), "1.4000000000000001");
        let sellers = id(&book, "Sellers");
        let new = book
            .change("Table", |book| {
                book.table_from(sellers, cells("A1:B3"), "People")
            })
            .unwrap();
        let columns = book.section(new).unwrap().columns();
        assert_eq!(
            (columns[1].name.as_str(), columns[1].look.write()),
            ("Shares", "{number}".into())
        );
    }

    #[test]
    fn a_circle_through_a_report_is_named() {
        let book = book(
            "::: table T\nX {number}\nShare = X/SUM(O[Sum])\n\n| 1\n| 3\n:::\n\
             ::: report O\nselect sum(X) as Sum from T\n:::\n\
             ::: table U\nX {number}\nY = X+SUM(P[Sum])\n\n| 1\n:::\n\
             ::: report P\nselect sum(Y) as Sum from U\n:::\n\
             ::: grid G {rows=1 columns=1}\n| =SUM(P[Sum])\n:::\n",
        );
        // Another column of the same table is no circle.
        assert_eq!(value(&book, "T!B3"), "0.75");
        assert_eq!(value(&book, "G!A1"), "#CIRC!");
        let found = book.findings();
        assert!(
            found
                .iter()
                .any(|f| f.name == "P" && f.message.contains("depends on itself"))
        );
        assert!(!found.iter().any(|f| f.name == "O"), "{found:#?}");
    }

    #[test]
    fn a_loop_is_named() {
        let book = book(
            "::: grid A {rows=1 columns=4}\n| =B!A1 | =A1+1 | =D1 | =C1\n:::\n\
             ::: grid B {rows=1 columns=1}\n| =A!A1*2\n:::\n",
        );
        let found: Vec<_> = book.findings().into_iter().map(|f| f.message).collect();
        assert_eq!(
            found,
            [
                "these need each other: A!A1 → B!A1 → A!A1",
                "these need each other: A!C1 → A!D1 → A!C1",
                "these need each other: B!A1 → A!A1 → B!A1",
            ]
        );
    }

    /// A table that asks, after the others.
    const ASKED: &str = "\
::: table Contracts
Title
Value {number}
Risk {choice=\"Low, High\"} ? How risky is [Title] with [Value]?
Next = Value+1
Law ? Which law, for [Next] and [Risk], {when} = said?
Law {color=#ff0000} when Law=\"\"
{italic} when Next>8

| Lease | 40 | Low | Spanish
| Loan | 7 | High |
| Sale | | | English
:::
";
    /// Texts that an AI writes, from sections and from each other.
    const NOTES: &str = "
::: report  Note
?  Who owes, from [By status]
and [ Sellers ]?
---
# Alder

\\::: owes £1,320 --- of  \t

::: 
::: report Short
? Make [Note] short, with ['Shares'] and [By status].
:::
";
    pub(crate) const KINDS: u8 = 58;
    pub(crate) type Edit = (u8, u32, u32, u32);

    /// The edits in groups that are one change each.
    fn parts(edits: &[Edit]) -> impl Iterator<Item = &[Edit]> {
        edits.split_inclusive(|edit| edit.0 < KINDS)
    }

    fn act_together(book: &mut Book, edits: &[Edit]) {
        let _ = book.change("Random", |book| {
            for (what, a, b, c) in edits {
                act(book, (what % KINDS, *a, *b, *c));
            }
            Ok(())
        });
    }

    /// One random edit. Most can fail, and then nothing may change.
    pub(crate) fn act(book: &mut Book, (what, a, b, c): (u8, u32, u32, u32)) {
        let sections: Vec<Id> = book.doc().sections().map(|section| section.id).collect();
        if sections.is_empty() {
            return;
        }
        let id = sections[a as usize % sections.len()];
        let (rows, columns) = book.section(id).unwrap().size();
        let (row, column) = (b % (rows + 2) + 1, c % (columns + 2) + 1);
        let area = Cells {
            row,
            column,
            last_row: row + a % 3,
            last_column: column + b % 3,
        };
        let inputs = [
            "",
            "5",
            "text",
            "=A1+1",
            "=SUM(Payments[Total])",
            "=Rate*2",
            "2026-05-01",
            "12%",
            "=Sellers!B2:B3*2",
            "£3.50",
            "TRUE",
            "=SUM(A1:B2)",
            "'007",
            "=Nope",
            "=IF(",
        ];
        let input = Input::parse(inputs[(a + b + c) as usize % inputs.len()]);
        let values = [
            (Attribute::Bold, "yes"),
            (Attribute::Fill, "#ffee00"),
            (Attribute::Format, "0.00"),
            (Attribute::Align, "center"),
            (Attribute::Bold, "no"),
            (Attribute::Fill, "none"),
        ];
        let mut look = Look::default();
        let (attribute, new) = values[(b + c) as usize % values.len()];
        look.set(attribute, new);
        let other = sections[c as usize % sections.len()];
        let names = ["Rate", "Total", "New name", "It's", "Q1", "Amount"];
        let name = names[(a + c) as usize % names.len()];
        let _ = book.change("Random", |book| match what {
            0..=5 => book.set_input(id, row, column, input),
            6 => book.set_look(id, Area::Cells(area), &look),
            7 => book.set_look(
                id,
                Area::Rows {
                    first: row,
                    last: row,
                },
                &look,
            ),
            8 => book.set_look(
                id,
                Area::Columns {
                    first: column,
                    last: column,
                },
                &look,
            ),
            9 => book.insert_rows(id, row, a % 3 + 1),
            10 => book.insert_columns(id, column, 1),
            11 => book.delete_rows(id, row, a % 2 + 1),
            12 => book.delete_columns(id, column, 1),
            13 => book.merge(id, area),
            14 => book.clear(id, area),
            15 => book.set_border(id, area, Edge::Outside, "thin"),
            16 => {
                let clip = book.copy(id, area)?;
                book.paste(other, Cells::cell(row, column), &clip, Paste::default())
                    .map(|_| ())
            }
            17 => book.move_cells(id, area, other, (column, row)).map(|_| ()),
            18 => book.fill(
                id,
                area,
                Cells {
                    last_row: area.last_row + 3,
                    ..area
                },
                [Filling::Usual, Filling::GoOn, Filling::Looks, Filling::Contents][c as usize % 4],
            ),
            19 => book.sort(id, area, &[(column, a % 2 == 0)]),
            20 => book.rename_section(id, name),
            21 => book.rename_column(id, column, name),
            22 => book.set_name(id, name, "B1"),
            23 => book.duplicate_section(id).map(|_| ()),
            24 => book.move_block((0, b as usize % 9), (0, c as usize % 9)),
            25 => {
                let lists = [
                    "5, text",
                    "=Sellers!$A$2:$A$3",
                    "=Payments[Client]",
                    "=Rate",
                ];
                let list = lists[(a / 2) as usize % lists.len()];
                book.set_choice(id, Area::Cells(area), Some(list))
            }
            26 => book.set_loop(id, area, a % 2 == 0),
            27 => book.set_column_formula(id, column, Some("Amount*2")),
            28 => book.set_column_formula(id, column, None),
            29 => book.delete_section(id),
            30 => book.move_columns(id, column, a % 2 + 1, b % 5 + 1).map(|_| ()),
            31 => book.set_checks(id, &["B2>0".into(), "SUM(Payments[Amount])>0".into()]),
            32 => book.set_width(id, column, column, Some(77.0)),
            33 => book.set_height(id, row, row, Some(44.0)),
            34 => book.group(
                id,
                Area::Rows {
                    first: row,
                    last: row + 1,
                },
                b % 3 > 0,
            ),
            35 => book.fold(
                id,
                Area::Rows {
                    first: row,
                    last: row + 1,
                },
                b % 2 > 0,
            ),
            36 => book.hide(
                id,
                Area::Columns {
                    first: column,
                    last: column,
                },
                b % 2 > 0,
            ),
            37 => {
                let inputs = ["A1", "Rate", "Terms!B2", "Sellers!B2"];
                let input = |n: u32| inputs.get(n as usize % 5).copied();
                book.set_vary(id, area, input(a + c), input(b))
            }
            38 => {
                let new = NewAnswer {
                    value: (b % 4 > 0).then(|| ["Low", "high", "5"][a as usize % 3].into()),
                    note: Some(format!("{a} {b}")),
                    by: "Haiku".into(),
                    replace: c % 2 == 0,
                    ..Default::default()
                };
                book.put_answer(id, row, column, new)
            }
            39 => book.confirm(id, row, column, "Jo"),
            40 => {
                let questions = [Some("How is [Title]?"), Some("Why?"), None];
                book.set_column_question(id, column, questions[b as usize % 3])
            }
            41 => {
                let questions = [
                    "= Sellers!A1:C4",
                    "= TRANSPOSE(Sellers!A1:C4)",
                    "across Client\nselect Status, Client, Total from Payments",
                    "across Status\nselect Client, Status, sum(Amount) as Amount from Payments group by 1, 2",
                    "select * from Shares",
                    "across Seller\n= Sellers!A1:C3",
                    "= Reads!A1:C2",
                    "= Payments",
                    "= Nope!A1:B2",
                    "Amount {bold}\nselect * from Payments",
                    "? Who owes, from [Payments] and [Short]?",
                    "across Client\n? Sum up [Sellers].\n---\nIt is\n\n\\:::\n",
                    "? Nothing [there].",
                    "Amount {bold} when Amount>99\nacross Status\nselect Client, Status, sum(Amount) as Amount from Payments group by 1, 2",
                    "across Status\ntotals below right\nselect Client, Status, sum(Amount) as Amount from Payments group by 1, 2",
                    "totals below\nselect Client, sum(Amount) as Amount from Payments group by Client",
                ];
                let which = book.doc().named("Which").map(|section| section.id);
                if let Some(which) = which.filter(|_| b % 4 == 0) {
                    let lines = [
                        "Payments[Status] = \"Open\"",
                        "Payments[Date] by quarter = 4",
                        "Payments[Client] = \"Birch\", \"\"",
                    ];
                    let some = [&lines[..1], &lines[1..], &lines[2..], &[]][c as usize % 4];
                    let some = some.iter().map(|line| ButtonColumn::parse(line).unwrap());
                    return book.set_buttons(which, some.collect());
                }
                let question = questions[(b + c) as usize % questions.len()];
                book.set_question(id, question)
            }
            42 => {
                let chart = book.chart_of((0, b as usize % 5), (id, area), "Report", None)?;
                let there = book.doc().sections().find(|section| section.is_charts());
                match there.map(|section| section.id).filter(|_| b % 3 != 0) {
                    Some(charts) => {
                        let first = book.things(charts).first().map(|on| on.key);
                        let new = book.add_thing(charts, chart)?;
                        book.move_things(charts, &[new], first.filter(|_| c % 2 == 0))
                    }
                    None => {
                        let charts = sheet_format::Charts {
                            name: "Charts".into(),
                            charts: vec![chart],
                            ..Default::default()
                        };
                        let charts = sheet_format::Section::Charts(charts);
                        book.add_section(0, 99, charts).map(|_| ())
                    }
                }
            }
            43 => book.set_column_look(id, column, &look),
            44 => {
                let of = match book.section(id)?.columns().get(column as usize - 1) {
                    Some(_) if b % 5 == 0 => Of::Record,
                    Some(there) => Of::Column(there.name.clone()),
                    None => Of::Cells(Area::Cells(area)),
                };
                let formulas = [
                    "B2>5",
                    "$B2<B$3",
                    "Amount>Rate",
                    "Nope",
                    "SUM($A$1:A2)>9",
                    "IF(",
                    "C1<C2",
                ];
                let when = formulas[(a + c) as usize % formulas.len()];
                look.set(attribute, new);
                let mut all = book.conditionals(id);
                all.push(Conditional {
                    of,
                    look: look.clone(),
                    when: Some(when.into()),
                });
                book.set_conditionals(id, &all)
            }
            45 => {
                let of = match book.section(id)?.columns().get(column as usize - 1) {
                    Some(there) => Of::Column(there.name.clone()),
                    None => Of::Cells(Area::Cells(area)),
                };
                let mut scale = Look::default();
                scale.set(
                    Attribute::Scale,
                    ["red blue", "red 0 white 50% green"][a as usize % 2],
                );
                let mut all = book.conditionals(id);
                all.insert(
                    0,
                    Conditional {
                        of,
                        look: scale,
                        when: None,
                    },
                );
                book.set_conditionals(id, &all)
            }
            46 => {
                let links = ["https://example.com/a", "#Payments", "#Sellers", "none"];
                let mut look = Look::default();
                look.set(Attribute::Link, links[(b + c) as usize % links.len()]);
                book.set_look(id, Area::Cells(area), &look)
            }
            47 => book.clear_looks(id, Area::Cells(area)),
            48 => {
                let new = NewAnswer {
                    value: Some(["Ann.\r\n\n:::\n", "\\::: x\n---", "Ben  owes 7."][a as usize % 3].into()),
                    replace: c % 2 == 0,
                    ..Default::default()
                };
                book.put_note(id, new)
            }
            49 => book.confirm_note(id, "Jo"),
            50 => book.move_rows(id, row, a % 2 + 1, c % 9 + 1).map(|_| ()),
            51 => book.remove_duplicates(id, area, &[column]).map(|_| ()),
            52 => book.split_text(id, area, [" ", "a", ","][a as usize % 3]).map(|_| ()),
            53 => book.insert_cells(id, area, b % 2 == 0),
            54 => book.delete_cells(id, area, b % 2 == 0),
            55 => book.cells_from_table(id).map(|_| ()),
            56 => {
                let look = ["{}", "{head=red}", "{bands=#eeeeee}", "{head=blue bands=#eeeeee}"];
                let look = sheet_format::Table::read_look(look[a as usize % 4])?;
                book.set_table_look(id, look)
            }
            _ => {
                // By hand, and in another spelling than ours.
                let replaced = [
                    ("Rate", "Speed"),
                    ("Amount", "Net"),
                    ("across ", "across   "),
                    ("show=column", " show=pie width=300"),
                    (" = ", " =  "),
                    ("|", "|  "),
                    ("Terms", "Deal"),
                    ("Shares", "Rate"),
                    ("SUM(", "sum( "),
                    ("Speed", "Rate"),
                    ("Net", "Amount"),
                    ("Deal", "Terms"),
                    ("| Loan | 7 | High |\n", ""),
                    ("| Sale", "| New | 1 | Low |\n| Sale"),
                    ("Risk", "Danger"),
                    ("table Contracts", "table Deals"),
                    ("owes", "paid"),
                    ("report Short", "report Brief"),
                    ("---\n", "--- \n\n"),
                    ("::: grid", ":::  grid"),
                    ("} when ", "}  WHEN  ="),
                    ("scale=", "italic scale="),
                    ("\n| ", "\n|7|"),
                    ("{bold", "{glow=3 bold"),
                    ("::: table Payments\n", "::: table Payments {pages=2}\n"),
                ];
                let (old, new) = replaced[a as usize % replaced.len()];
                let times = if b % 2 == 0 { 99 } else { b as usize % 7 };
                let text = book.text(0)?.replacen(old, new, times);
                book.set_tab_text(0, &text)?;
                let blocks = &book.doc().tabs[0].blocks;
                match blocks.iter().any(|b| matches!(b, crate::Block::Broken(..))) {
                    true => Err("it cannot be read".into()),
                    false => Ok(()),
                }
            }
        });
    }

    /// The records that have answers: what is in each, with what is said of it.
    fn records(book: &Book) -> Vec<Vec<(String, Option<String>)>> {
        let mut all = Vec::new();
        for section in book.doc().sections().filter(|s| s.table().is_some()) {
            for row in 2..=section.size().0 {
                let columns = (1u32..).zip(section.columns());
                let typed = columns.filter(|(_, column)| !column.is_calculated());
                let mut record: Vec<_> = typed
                    .map(|(number, column)| {
                        let answer = section.answers.get(&(row, column.key));
                        let note = answer.map(|answer| format!("{:?}", answer.note));
                        let typed = match book.input(section.id, row, number) {
                            // What it refers to can move.
                            Input::Formula(_) => "a formula".into(),
                            input => input.write(),
                        };
                        (typed, note)
                    })
                    .collect();
                record.sort();
                if record.iter().any(|(_, note)| note.is_some()) {
                    all.push(record);
                }
            }
        }
        all.sort();
        all
    }

    /// How things are with each answer.
    fn states(book: &Book) -> Vec<(String, u32, u32, State)> {
        let mut all = Vec::new();
        for section in book.doc().sections() {
            for question in book.questions(section.id) {
                for row in 2..=section.size().0 {
                    let state = book.answered(&question, row).state;
                    all.push((section.name.clone(), row, question.column, state));
                }
            }
            if let Some(noted) = book.noted(section.id) {
                all.push((section.name.clone(), 0, 0, noted.state));
            }
        }
        all
    }

    /// What each cell shows, how because of its value, and where it leads.
    pub(crate) fn values(book: &Book) -> Vec<(String, u32, u32, String)> {
        let mut all = Vec::new();
        for section in book.doc().sections() {
            let (rows, columns) = section.size();
            for row in 1..=rows {
                for column in 1..=columns {
                    let shown = book.shown(section.id, row, column);
                    let mut text = shown.text;
                    if let Some(look) = shown.by_value {
                        text += &look.write();
                    }
                    if let Some(link) = book.link(section.id, row, column) {
                        text += &link;
                    }
                    all.push((section.name.clone(), row, column, text));
                }
            }
        }
        all
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: std::env::var("CASES").map_or(200, |cases| cases.parse().unwrap()), max_shrink_iters: 3000, failure_persistence: None, ..Default::default() })]
        #[test]
        fn any_edits_are_saved_and_undone(
            miscounted in proptest::bool::ANY,
            edits in proptest::collection::vec((0u8..2 * KINDS, 0u32..50, 0u32..50, 0u32..50), 1..16),
            reports: bool,
        ) {
            let mut book = start(miscounted, reports);
            let mut texts = vec![book.files().unwrap().remove(0)];
            for edit in parts(&edits) {
                let steps = book.undo.len();
                let before = records(&book);
                act_together(&mut book, edit);
                // Records that go somewhere take their answers with them.
                if let [(what, ..)] = edit {
                    let after = records(&book);
                    match what % KINDS {
                        9 | 19 | 20 | 21 | 24 | 30 | 50 => prop_assert_eq!(&before, &after, "{:?}", edit),
                        11 | 23 | 29 => for record in &after {
                            prop_assert!(before.contains(record), "{:?} {:?}", edit, record);
                        },
                        _ => {}
                    }
                }
                let file = book.files().unwrap().remove(0);
                let text = file.text.clone();
                if book.undo.len() > steps {
                    texts.push(file.clone());
                } else {
                    prop_assert_eq!(&file, texts.last().unwrap(), "{:?} failed and left something", edit);
                }
                // Opening what is saved gives the same, in the same words.
                let mut again = Book::open(std::slice::from_ref(&file));
                prop_assert_eq!(&again.files().unwrap()[0], &file);
                prop_assert_eq!(states(&again), states(&book));
                prop_assert!(!again.doc().tabs[0].blocks.iter().any(|b| matches!(b, crate::Block::Broken(..))), "{}", text);
                let (saved, now) = (values(&again), values(&book));
                let differ: Vec<_> = saved.iter().zip(&now).filter(|(a, b)| a != b).take(5).collect();
                // A loop that does not settle has no results to compare.
                let is_open = !again.settled && !book.settled;
                prop_assert!((is_open || differ.is_empty()) && saved.len() == now.len(), "{:?} {:?}\n{}", edit, differ, text);
                prop_assert_eq!(miscounted_in(&again), miscounted_in(&book), "{:?}\n{}", edit, text);
                let fresh = rewritten(&mut again);
                prop_assert_eq!(&fresh, &rewritten(&mut super::book(&fresh)));
                let copy = rewritten_copy(&mut book);
                // A formula that cannot be read has the words it was typed in.
                let (fresh, copy) = (fresh.replace("sum( ", "SUM("), copy.replace("sum( ", "SUM("));
                let differ: Vec<_> = fresh.lines().zip(copy.lines()).filter(|(a, b)| a != b).take(5).collect();
                prop_assert!(fresh == copy, "{:?} {:?}", edit, differ);
            }
            for text in texts.iter().rev().skip(1) {
                prop_assert!(book.undo().is_some());
                prop_assert_eq!(&book.files().unwrap()[0], text);
            }
            for text in texts.iter().skip(1) {
                prop_assert!(book.redo().is_some());
                prop_assert_eq!(&book.files().unwrap()[0], text);
            }
        }
    }

    /// Also as if rows, columns and values were put in or left out in the text.
    pub(crate) fn start(miscounted: bool, reports: bool) -> Book {
        let mut text = format!("{EXAMPLE}{ASKED}");
        if reports {
            text += REPORTS;
            text += NOTES;
        }
        if miscounted {
            for (old, new) in [
                ("Sellers {rows=4 columns=4}", "Sellers {rows=3 columns=2}"),
                ("| Birch | Open | 480", "| Birch"),
            ] {
                assert!(text.contains(old));
                text = text.replace(old, new);
            }
        }
        let mut book = book(&text);
        let id = book.doc().named("Contracts").unwrap().id;
        for (row, column) in [(2, 3), (3, 3), (2, 5), (4, 5)] {
            let new = NewAnswer {
                value: Some("Low".into()),
                note: Some(format!("{row} {column}")),
                replace: true,
                ..Default::default()
            };
            book.change("Answer", |book| book.put_answer(id, row, column, new))
                .unwrap();
        }
        book.undo.clear();
        book
    }

    fn miscounted_in(book: &Book) -> Vec<String> {
        let findings = book.findings().into_iter();
        let miscounted = findings.filter(|f| f.trouble == crate::Trouble::Miscounted);
        miscounted
            .map(|f| format!("{}: {}", f.name, f.message))
            .collect()
    }

    /// Everything anew, without forgetting the texts that are there.
    pub(crate) fn rewritten_copy(book: &mut Book) -> String {
        let doc = book.doc.clone();
        let text = rewritten(book);
        book.doc = doc;
        text
    }

    /// The columns of a report about a grid are known only once the grid is calculated.
    #[test]
    fn a_formula_shows_all_of_a_report_about_a_grid() {
        let text = "::: grid Data {rows=3 columns=2}\n| Who | Cost\n| Ann | 10\n| Bob | =2+3\n:::\n\n\
                    ::: report Costs\nselect Who, sum(Cost) as Cost\nfrom Data\ngroup by Who\n:::\n\n\
                    ::: grid Shown {rows=4 columns=4}\n\
                    | =Costs[] | | =Costs[#All]\n:::\n";
        let book = book(text);
        let shown = values(&book).into_iter();
        let shown = shown.filter(|(name, ..)| name == "Shown");
        let shown: Vec<_> = shown.map(|(_, _, _, text)| text).collect();
        assert!(
            !shown.iter().any(|text| text.contains("#NAME")),
            "{shown:?}"
        );
        for text in ["Ann", "Bob", "Who"] {
            assert!(shown.iter().any(|there| there.contains(text)), "{shown:?}");
        }
    }

    #[test]
    fn probe() {
        let Ok(edits) = std::env::var("EDITS") else {
            return;
        };
        let is = |name: &str| std::env::var(name).is_ok();
        let mut book = start(is("MISCOUNTED"), !is("PLAIN"));
        let edits = edits.split(';').map(|edit| {
            let n: Vec<u32> = edit.split(',').map(|n| n.trim().parse().unwrap()).collect();
            (n[0] as u8, n[1], n[2], n[3])
        });
        for edit in parts(&edits.collect::<Vec<_>>()) {
            act_together(&mut book, edit);
            println!("=== {edit:?}\n{}", book.text(0).unwrap());
            let (saved, now) = (values(&super::book(&book.text(0).unwrap())), values(&book));
            for (saved, now) in saved.iter().zip(&now).filter(|(a, b)| a != b) {
                println!("opened again {saved:?}, here {now:?}");
            }
        }
        let text = book.text(0).unwrap();
        println!("=== again\n{}", rewritten(&mut super::book(&text)));
        println!("=== copy\n{}", rewritten(&mut book));
    }

    #[test]
    fn a_number_keeps_the_signs_it_was_written_with() {
        let text = "::: grid A {rows=3 columns=3}\nC1:C2 {format=\"0%\"}\n\n\
             | 10% | 2026-11-03 | 0.1\n| -£2.50 | 5,000 | 0.2\n:::\n";
        let mut book = super::book(text);
        typed(&mut book, "A!B3", "12.5%").unwrap();
        assert_eq!(
            book.text(0).unwrap(),
            text.replace(":::\n", "| | 12.5%\n:::\n")
                .replace("| | 12.5%\n:::\n:::", ":::"),
        );
        // Another number keeps the format, which the number can no longer say.
        typed(&mut book, "A!A1", "0.123").unwrap();
        let text = book.text(0).unwrap();
        assert!(text.contains("A1 {format=\"0%\"}"), "{text}");
        assert!(text.contains("| 0.123 | 2026-11-03 | 0.1\n"), "{text}");
        // Those who ask for a format get it said.
        let a = book.doc().named("A").unwrap().id;
        let mut look = Look::default();
        look.set(Attribute::Format, "0.0%");
        book.change("", |book| {
            book.set_look(a, sheet_format::Area::Cells(Cells::cell(3, 2)), &look)
        })
        .unwrap();
        let text = book.text(0).unwrap();
        assert!(text.contains("B3 {format=\"0.0%\"}"), "{text}");
        assert!(text.contains("| | 0.125\n"), "{text}");
    }

    #[test]
    fn results_go_with_the_values_that_they_try() {
        let mut book = super::book(
            "::: grid A {rows=4 columns=3}\nvary B4:C4 {across=B1}\n\n| Rate | 1\n|\n| =B1*2 | 3 | 4\n:::\n",
        );
        let a = book.doc().named("A").unwrap().id;
        let text = book.text(0).unwrap();
        book.change("", |book| book.delete_columns(a, 1, 1))
            .unwrap();
        assert!(!book.text(0).unwrap().contains("vary"));
        book.undo();
        assert_eq!(book.text(0).unwrap(), text);
    }

    #[test]
    fn kinds_are_what_they_seem() {
        let book = book(EXAMPLE);
        let kinds = book.doc().sections().map(|section| match section.kind {
            Kind::Text(_) => 'x',
            Kind::Grid(_) => 'g',
            Kind::Table(_) => 't',
            Kind::Report(_) => 'o',
            Kind::Charts(_) => 'c',
            Kind::Buttons(_) => 'b',
        });
        assert_eq!(kinds.collect::<String>(), "xggtog");
    }
}

mod screen {
    use sheet_format::Cells;

    use super::*;
    use crate::{Line, Way};

    #[test]
    fn a_jump_ends_where_cells_end() {
        let book = book(
            "::: grid A {rows=9 columns=4}\nC {width=120}\n3:4 {hidden}\n\n| 1 | 2 | | 4\n| 1\n|\n|\n| 5\n:::\n",
        );
        let a = book.doc().named("A").unwrap().id;
        assert_eq!(book.jump(a, (1, 1), Way::Right), (1, 2));
        assert_eq!(book.jump(a, (1, 2), Way::Right), (1, 4));
        assert_eq!(book.jump(a, (1, 1), Way::Down), (2, 1));
        assert_eq!(book.jump(a, (2, 1), Way::Down), (5, 1));
        assert_eq!(book.jump(a, (5, 1), Way::Down), (9, 1));
        assert_eq!(book.jump(a, (9, 1), Way::Up), (5, 1));
        assert_eq!(book.jump(a, (1, 1), Way::Left), (1, 1));
        assert_eq!(book.region(a, 1, 1).to_string(), "A1:B2");
        assert_eq!(book.used(a), (5, 4));
        let hidden = |row| Line {
            first: row,
            last: row,
            size: None,
            hidden: true,
            level: 0,
            folded: false,
        };
        assert_eq!(book.row_lines(a), [hidden(3), hidden(4)]);
        assert_eq!(book.column_lines(a)[0].size, Some(120.));
        let totals = book.totals(a, &["A1:B2", "B1:D9"].map(|c| Cells::parse(c).unwrap()));
        assert_eq!((totals.filled, totals.sum, totals.most), (4, 8., 4.));
    }
}

#[test]
fn typing_in_a_text_is_one_step_while_it_goes_on() {
    let text = |words: &str| {
        format!("::: text Notes\n{words}\n:::\n\n::: grid A {{rows=1 columns=1}}\n\n| 1\n:::\n")
    };
    let mut book = book(&text("One"));
    let before = book.state();
    let id = book.doc().named("Notes").unwrap().id;
    for (words, goes_on) in [
        ("One t", false),
        ("One tw", true),
        ("One two", true),
        ("One two!\n::: grid B", false),
    ] {
        book.type_words("typing", id, words, goes_on).unwrap();
    }
    let after = book.state();
    // A line that would end the section is written so that it does not.
    assert_eq!(book.text(0).unwrap(), text("One two!\n\\::: grid B"));
    assert_eq!(book.undo().as_deref(), Some("typing"));
    assert_eq!(book.text(0).unwrap(), text("One two"));
    book.undo();
    assert_eq!(book.text(0).unwrap(), text("One"));
    assert_eq!(book.state(), before);
    assert_eq!(book.undo(), None);
    book.redo();
    book.redo();
    assert_eq!(book.state(), after);
}

#[test]
fn a_table_adds_up_its_columns() {
    let book = book(
        "::: table Payments\nClient {total=count}\nAmount {number format=\"£#,##0.00\" total=sum}\n\
         Paid {date total=max}\nRate {number total=average}\nNote\n\n\
         | Alder | 100.5 | 2026-11-03 | 1\n| Birch | 50 | 2026-12-01 | 2\n| | | | x\n:::\n",
    );
    let id = book.doc().named("Payments").unwrap().id;
    let total = |column, left_out: &[u32]| {
        let left_out = left_out.iter().copied().collect();
        book.column_total(id, column, &left_out, book.numbers())
            .map(|(which, text)| format!("{which} {text}"))
    };
    let all: Vec<_> = (1..=5).map(|column| total(column, &[])).collect();
    let all: Vec<_> = all.iter().map(Option::as_deref).collect();
    assert_eq!(
        all,
        [
            Some("count 2"),
            Some("sum £150.50"),
            Some("max 2026-12-01"),
            Some("average 1.5"),
            None
        ]
    );
    // Without the records that a filter leaves out.
    assert_eq!(total(2, &[2]).unwrap(), "sum £50.00");
    assert_eq!(total(2, &[2, 3]).unwrap(), "sum ");
}

#[test]
fn a_column_reads_the_same_cells_of_a_grid_for_every_record() {
    let text = "::: grid Rates\n\n| Ana | 200\n| Ben | 100\n:::\n\n::: table T\nWho\nFee = XLOOKUP(Who, Rates!A1:A2, Rates!B1:B2)\ncheck Fee >= Rates!B2\n\n| Ben\n| Ana\n| Ana\n:::\n";
    let mut book = book(text);
    let fees = ["T!B2", "T!B3", "T!B4"].map(|cell| value(&book, cell));
    assert_eq!(fees, ["100", "200", "200"]);
    assert_eq!(problems(&book), Vec::<String>::new());
    // Written as it was, until the cells move.
    let rates = book.doc().named("Rates").unwrap().id;
    book.change("Insert", |book| book.insert_rows(rates, 1, 1))
        .unwrap();
    assert_eq!(value(&book, "T!B4"), "200");
    assert!(rewritten(&mut book).contains("XLOOKUP(Who,Rates!$A$2:$A$3,Rates!$B$2:$B$3)"));
}

#[test]
fn numbers_that_a_sum_leaves_out_are_told() {
    let said = |rows: &str| -> Vec<String> {
        let book = book(&format!("::: grid G\n\n{rows}:::\n"));
        let findings = book.findings().into_iter();
        findings
            .map(|f| format!("{}: {}", f.name, f.message))
            .collect()
    };
    assert_eq!(
        said("| 2026 | 5\n| 4 | '7200\n| 5 | '00123\n| =SUM(A1:A2)\n"),
        [
            "G!B2: `'7200` is a text and sums leave it out: write `7200` if it is a number",
            "G!A4: `=SUM(A1:A2)` stops before A3, which has numbers too",
        ]
    );
    assert_eq!(
        said("| 1 | 2 | 3 | 4 | =SUM(A1:B1)\n"),
        ["G!E1: `=SUM(A1:B1)` stops before C1:D1, which has numbers too"]
    );
    // A heading above numbers, a tax of the same cells, a space, and other sums.
    for fine in [
        "| '2026\n| 5\n| 6\n| =SUM(A2:A3)\n",
        "| 5\n| 6\n| =SUM(A1:A2)*0.2\n| =SUM(A1:A2)\n",
        "| 5\n| 6\n|\n| 9\n| =SUM(A1:A2)\n",
        "| 5\n| 6\n| =SUM(A1:A2)\n| 7\n| =SUM(A4:A4)\n",
    ] {
        assert_eq!(said(fine), Vec::<String>::new(), "{fine}");
    }
}

#[test]
fn a_check_does_not_count_what_nobody_can_see() {
    let text = "::: grid A {rows=3 columns=3}\ncheck A1=0\ncheck A1=B1+0\ncheck C1=\"a=b\"\n\
                check A2=0.5\ncheck A1<1\ncheck IF(A1=B1,1,0)=0\n\
                check A1:A2<1\ncheck A1:A2=B1:B2\ncheck AND(A1:A2<2)\ncheck A1:A2<0.5\n\n\
                | =(0.1+0.2-0.3)*1000000 | 0 | a=b\n| 0.50001\n:::\n\n\
                ::: table T\nA {number}\nB {number}\ncheck A*3=B\n\n| 0.1 | 0.3\n| 1 | 2\n:::\n";
    let mut book = book(text);
    let said: Vec<_> = book.findings().into_iter().map(|f| f.message).collect();
    // Of several results, each must be true.
    assert_eq!(
        said,
        [
            "A2=0.5 is not true",
            "A1:A2=B1:B2 is not true",
            "A1:A2<0.5 is not true",
            "A*3=B is not true in row 3"
        ]
    );
    assert_eq!(rewritten(&mut book), text);
}

#[test]
fn a_sensitivity_table_goes_with_the_name_of_its_input() {
    let text = "::: grid A {rows=3 columns=4}\nname Rate = D1\nvary B2:C3 {across=Rate}\n\n\
                | =D1*2 | 1 | 2 | 5\n| =D1*3\n| =D1*4\n:::\n";
    let mut book = book(text);
    let id = book.doc().named("A").unwrap().id;
    assert_eq!(value(&book, "A!C2"), "6");
    for formula in ["", "D1*2"] {
        book.change("Name", |book| book.set_name(id, "Rate", formula))
            .unwrap();
        let now = book.text(0).unwrap();
        assert!(!now.contains("vary"), "{now}");
        assert_eq!(rewritten(&mut book), now);
        book.undo();
        assert_eq!(book.text(0).unwrap(), text);
        assert_eq!(value(&book, "A!C2"), "6");
    }
}

#[test]
fn a_table_is_made_from_cells_with_all_that_they_say() {
    let mut book = book(
        "::: grid A {rows=5 columns=4}\nC2:C3 = B2*(1+$D$1)\nD2:D3 = B2/2\n\n\
         | Who | Fee | More | 0.2\n| Ann | 10\n| Ben | 20\n| All | =SUM(B2:B3) | =MAX(C2:C3)\n:::\n",
    );
    let id = book.doc().named("A").unwrap().id;
    let cells = sheet_format::Cells::parse("A1:D4").unwrap();
    book.change("Table", |book| book.table_from(id, cells, "T"))
        .unwrap();
    // A formula that reads a cell apart from its record gives its values.
    assert_eq!(
        book.text(0).unwrap(),
        "::: table T\nWho\nFee {number total=sum}\nMore {number total=max}\n0.2 = Fee/2\n\n\
         | Ann | 10 | 12\n| Ben | 20 | 24\n:::\n"
    );
}

#[test]
fn a_table_has_a_heading_and_every_second_record_that_is_seen_in_a_color() {
    let text = "::: table T\nWho\nFee {number fill=#fff2cc}\n{hidden} when Fee=20\n\n\
         | Ann | 10\n| Ben | 20\n| Cat | 30\n| Dan | 40\n:::\n";
    let mut book = book(text);
    let id = book.doc().named("T").unwrap().id;
    let look = sheet_format::Table::read_look("{head=#1f4e79 bands=#eef3f8}").unwrap();
    book.change("Look", |book| book.set_table_look(id, look))
        .unwrap();
    let first = "::: table T {head=#1f4e79 bands=#eef3f8}\n";
    assert_eq!(
        book.text(0).unwrap(),
        text.replacen("::: table T\n", first, 1)
    );
    let over = |book: &Book, row, column| {
        let look = book.look_over(id, row, column);
        look.map_or(String::new(), |look| look.write())
    };
    assert_eq!(over(&book, 1, 2), "{color=#ffffff fill=#1f4e79}");
    // Ben is left out, so Cat is the second one. The column says its own color.
    let whos = [2, 3, 4, 5].map(|row| over(&book, row, 1));
    assert_eq!(whos, ["", "", "{fill=#eef3f8}", ""]);
    assert_eq!(over(&book, 4, 2), "");
    book.undo();
    assert_eq!(book.text(0).unwrap(), text);
    assert_eq!(over(&book, 1, 2), "");
}

#[test]
fn a_table_becomes_cells_and_what_reads_it_follows() {
    let text = "::: table T {head=#1f4e79 bands=#eef3f8}\nWho {key}\nUnit price {number total=sum}\n\
         Tax {format=0.00 total=max} = [Unit price]*Rate!A1\n[Unit price] {color=#c00000} when [Unit price]<0\n\
         check [Unit price] < 100\n\n| Ann | 10\n| Ben | 20\n| Cat | 30\n:::\n\n\
         ::: table Other\nWho {in=T}\nShare = 1/SUM(T[Unit price])\n\n| Ann\n:::\n\n\
         ::: report Sums\nselect sum(\"Unit price\") as Price from T\n:::\n\n\
         ::: grid Rate {rows=1 columns=3}\n| 0.5 | =T!B3 | =SUM(T[Tax])\n:::\n";
    let mut book = book(text);
    let of = |book: &Book, name: &str| book.doc().named(name).unwrap().id;
    let id = of(&book, "T");
    let new = book
        .change("Cells", |book| book.cells_from_table(id))
        .unwrap();
    assert_eq!(
        book.text(0).unwrap(),
        "::: grid T {rows=5 columns=3 freeze=A2}\nA1:C1 {bold color=#ffffff fill=#1f4e79}\n\
         B1:C1 {align=right}\nB2:B5 {number}\nC2:C5 {format=\"0.00\"}\n\
         A5:C5 {bold top=thin}\nA2:C4 {fill=#eef3f8} when ISODD(ROW())\n\
         B2:B4 {color=#c00000} when $B2<0\n\nC2:C4 = B2*Rate!$A$1\n\
         check MAP(B2:B4,LAMBDA(value_2,value_2<100))\n\n| Who | Unit price | Tax\n\
         | Ann | 10\n| Ben | 20\n| Cat | 30\n| | =SUM(B2:B4) | =MAX(C2:C4)\n:::\n\n\
         ::: table Other\nWho {choice=\"=T!$A$2:$A$4\"}\nShare = 1/SUM(T!$B$2:$B$4)\n\n\
         | Ann\n:::\n\n::: report Sums\nselect sum(\"Unit price\") as Price from T\n:::\n\n\
         ::: grid Rate {rows=1 columns=3}\n| 0.5 | =T!B3 | =SUM(T!$C$2:$C$4)\n:::\n"
    );
    assert_eq!(book.shown_text(new, 5, 2), "60");
    let (rate, sums) = (of(&book, "Rate"), of(&book, "Sums"));
    assert_eq!(book.shown_text(rate, 1, 2), "20");
    assert_eq!(book.shown_text(rate, 1, 3), "30");
    // The row that adds up is no record.
    assert_eq!(book.shown_text(sums, 2, 1), "60");
    assert!(
        book.findings().iter().all(|f| !f.trouble.is_wrong()),
        "{:?}",
        book.findings()
    );
    book.undo();
    assert_eq!(book.text(0).unwrap(), text);
}

#[test]
fn a_section_goes_with_one_of_the_empty_lines_around_it() {
    let grid = |name: &str| format!("::: grid {name} {{rows=1 columns=1}}\n| 1\n:::\n");
    let (a, b) = (grid("A"), grid("B"));
    for (text, left) in [
        (format!("{a}\n{b}"), b.clone()),
        (format!("{b}\n{a}"), b.clone()),
        (format!("One.\n\n{a}\nTwo.\n"), "One.\n\nTwo.\n".into()),
        (format!("{a}Two.\n"), "Two.\n".into()),
        (format!("One.\n{a}Two.\n"), "One.\nTwo.\n".into()),
        (a.clone(), String::new()),
    ] {
        let mut book = book(&text);
        let id = book.doc().named("A").unwrap().id;
        book.change("Delete", |book| book.delete_section(id))
            .unwrap();
        assert_eq!(book.text(0).unwrap(), left, "{text}");
        book.undo();
        assert_eq!(book.text(0).unwrap(), text);
    }
}

#[test]
fn the_examples_of_the_format_say_what_they_mean() {
    let doc = include_str!("../../../docs/format/sheets.md");
    let mut examples = doc.split("```sheet\n").skip(1);
    let mut text = |_: &str| examples.next().unwrap().split_once("```\n").unwrap().0;
    let names = [
        "sale",
        "loan",
        "sales",
        "payments",
        "invoices",
        "contracts",
        "obligations",
        "open",
        "across",
        "totals",
        "shares",
        "note",
        "charts",
        "buttons",
    ];
    let whole = names.map(&mut text).concat();
    let mut book = book(&whole);
    let documents = ["Agreement", "Schedule 1 · Fees"].map(|name| sheet_format::DocumentText {
        file: format!("{name}.fdoc"),
        name: name.into(),
        text: "The Client pays.".into(),
    });
    book.set_documents(sheet_format::Documents {
        list: documents.into(),
        ..Default::default()
    });
    let findings = book.findings();
    let is_wrong = findings.iter().any(|finding| finding.trouble.is_wrong());
    assert!(!is_wrong, "{findings:?}");
    for section in book.doc().sections() {
        let written = section.written.clone().unwrap();
        let read = sheet_format::Tab::parse(&written);
        let again = read.sections().next().unwrap().write("\n");
        assert_eq!(again, *written);
    }
    let shown = |book: &Book, name: &str, row, column| {
        book.shown_text(book.doc().named(name).unwrap().id, row, column)
    };
    assert_eq!(shown(&book, "Loan", 6, 2), "6000");
    assert_eq!(shown(&book, "Open by client", 2, 2), "£576.00");
    // The filter buttons leave out those of Alder, which are paid.
    assert_eq!(shown(&book, "Payments by client", 1, 2), "Birch");
    assert_eq!(shown(&book, "Payments by client", 2, 2), "£576.00");
    assert_eq!(shown(&book, "Shares", 3, 2), "0.6");
    let file = book.files().unwrap().remove(0);
    assert_eq!(file.text, whole);
    assert_eq!(examples.next(), None);
}

/// The end of a grid goes back when what was last in it is emptied, in the same
/// step.
#[test]
fn a_grid_ends_where_what_is_in_it_ends() {
    let small = "::: grid A {rows=2 columns=2}\n| 1 | 2\n| 3 | 4\n:::\n";
    let write = |book: &mut Book, cell: &str, text: &str| {
        let id = book.doc().named("A").unwrap().id;
        let cell = sheet_format::Cells::parse(cell).unwrap();
        let input = Input::parse(text);
        book.change("Write", |b| b.set_input(id, cell.row, cell.column, input))
            .unwrap();
    };
    let clear = |book: &mut Book, cells: &str| {
        let id = book.doc().named("A").unwrap().id;
        let cells = sheet_format::Cells::parse(cells).unwrap();
        book.change("Clear", |b| b.clear(id, cells)).unwrap();
    };
    // Also with a format that came with what was written.
    for text in ["4", "$4", "5%", "2026-01-31", "x", "=A1*2", "=SUM(A1:A2)"] {
        for by_clearing in [true, false] {
            let mut book = book(small);
            write(&mut book, "D32", text);
            let far = book.text(0).unwrap();
            assert!(far.contains("rows=32 columns=4"), "{far}");
            if by_clearing {
                clear(&mut book, "D32");
            } else {
                write(&mut book, "D32", "");
            }
            assert_eq!(book.text(0).unwrap(), small, "{text}");
            assert_eq!(rewritten(&mut book), small, "{text}");
            book.undo().unwrap();
            assert_eq!(book.text(0).unwrap(), far);
            book.redo().unwrap();
            assert_eq!(book.text(0).unwrap(), small);
        }
    }
    // It goes to the last one that is left.
    let mut book = book(small);
    write(&mut book, "A9", "9");
    write(&mut book, "F5", "5");
    clear(&mut book, "A9");
    assert!(book.text(0).unwrap().contains("rows=5 columns=6"));
    // What was typed in the file itself goes too.
    let mut book = self::book("::: grid A {rows=5 columns=2}\n| 1\n|\n|\n|\n| 5\n:::\n");
    clear(&mut book, "A5");
    assert_eq!(
        book.text(0).unwrap(),
        "::: grid A {rows=1 columns=2}\n| 1\n:::\n"
    );
}

/// What someone wants at the end of a grid stays, also while it is empty.
#[test]
fn an_end_that_someone_wants_stays() {
    let ends = |text: &str| {
        let mut book = book(text);
        assert_eq!(book.text(0).unwrap(), text);
        let id = book.doc().named("A").unwrap().id;
        let of = |row, column| sheet_format::Cells::cell(row, column);
        // Something else changes, and the end is written in and emptied.
        for cell in [of(1, 1), of(6, 5)] {
            book.change("Write", |b| {
                b.set_input(id, cell.row, cell.column, Input::parse("7"))
            })
            .unwrap();
        }
        let size = book.doc().named("A").unwrap().size();
        assert_eq!(size, (6, 5), "{text}");
        book.change("Clear", |b| b.clear(id, of(6, 5))).unwrap();
        book.doc().named("A").unwrap().size()
    };
    let with = |line: &str, last: &str| {
        format!("::: grid A {{rows=5 columns=4}}\n{line}\n\n| 1\n|\n|\n|\n{last}:::\n")
    };
    // A size that is larger than what is in it was given to it.
    assert_eq!(ends("::: grid A {rows=5 columns=4}\n| 1\n:::\n"), (5, 4));
    // These are looks, names and so on, at the last cell or before it.
    for line in [
        "D5 {bold}",
        "D5 {fill=yellow}",
        "D5 {format=\"0%\"}",
        "C4:D5 {merge}",
        "name Rate = D5",
        "D5 {choice=\"a, b\"}",
    ] {
        let text = with(line, "| 5\n");
        assert_eq!(ends(&text), (5, 4), "{line}");
        let mut book = book(&text);
        let id = book.doc().named("A").unwrap().id;
        let last = sheet_format::Cells::cell(5, 1);
        book.change("Clear", |b| b.clear(id, last)).unwrap();
        assert_eq!(book.doc().named("A").unwrap().size(), (5, 4), "{line}");
    }
    // Rows that were put in at the end, and a size that was chosen.
    let small = "::: grid A {rows=2 columns=2}\n| 1 | 2\n| 3 | 4\n:::\n";
    let mut book = book(small);
    let id = book.doc().named("A").unwrap().id;
    let size = |book: &Book| book.doc().named("A").unwrap().size();
    book.change("Insert", |b| b.insert_rows(id, 3, 2)).unwrap();
    assert_eq!(size(&book), (4, 2));
    book.change("Resize", |b| b.resize(id, 6, 5)).unwrap();
    assert_eq!(size(&book), (6, 5));
    let all = sheet_format::Cells::parse("A1:E6").unwrap();
    book.change("Clear", |b| b.clear(id, all)).unwrap();
    assert_eq!(size(&book), (6, 5));
    book.change("Delete", |b| b.delete_rows(id, 5, 2)).unwrap();
    assert_eq!(size(&book), (4, 5));
}

/// A formula that reads after the end of a grid goes on reading there.
#[test]
fn formulas_read_after_the_end_of_a_grid() {
    let text = "::: grid A {rows=1 columns=2}\n| 1 | =SUM(A1:A40)\n:::\n\n\
                ::: grid B {rows=1 columns=1}\n| =A!A32\n:::\n";
    let mut book = book(text);
    let id = book.doc().named("A").unwrap().id;
    let four = Input::parse("4");
    book.change("Write", |b| b.set_input(id, 32, 1, four.clone()))
        .unwrap();
    assert_eq!((&*value(&book, "A!B1"), &*value(&book, "B!A1")), ("5", "4"));
    let cell = sheet_format::Cells::cell(32, 1);
    book.change("Clear", |b| b.clear(id, cell)).unwrap();
    assert_eq!(book.text(0).unwrap(), text);
    assert_eq!((&*value(&book, "A!B1"), &*value(&book, "B!A1")), ("1", "0"));
    book.change("Write", |b| b.set_input(id, 32, 1, four))
        .unwrap();
    assert_eq!((&*value(&book, "A!B1"), &*value(&book, "B!A1")), ("5", "4"));
}

/// The looks keep their lines when a grid gets larger and smaller.
#[test]
fn the_lines_of_the_looks_stay_when_a_grid_grows() {
    let text = "::: grid A {rows=3 columns=3}\nB:C {width=90 format=\"0.0\"}\n1:1 {bold format=none}\n\
                B2:B3 {color=#0000ff}\nB3 {color=none}\n\n| | 2025 | 2026\n| x | 1 | 2\n| y | 3 | 4\n:::\n";
    let mut book = book(text);
    let id = book.doc().named("A").unwrap().id;
    let four = Input::parse("4");
    book.change("Write", |b| b.set_input(id, 5, 2, four))
        .unwrap();
    let far = text
        .replace("rows=3", "rows=5")
        .replace("4\n:::", "4\n|\n| | 4\n:::");
    assert_eq!(book.text(0).unwrap(), far);
    // Also when the file was closed and opened in between.
    let mut book = self::book(&far);
    let id = book.doc().named("A").unwrap().id;
    let cell = sheet_format::Cells::cell(5, 2);
    book.change("Clear", |b| b.clear(id, cell)).unwrap();
    assert_eq!(book.text(0).unwrap(), text);
}

/// Every block of a tab goes to every place, and only the blocks move: each has
/// the same words, with one empty line before and after it.
#[test]
fn a_block_moves_with_the_empty_line_around_it() {
    let a = "::: grid A {rows=1 columns=1}\n| 1\n:::\n";
    let b = "::: grid B {rows=1 columns=1}\n| =A!A1\n:::\n";
    let text = "::: text First\nFirst.\n\nMore of it.\n:::\n";
    let last = "::: text Last\nLast.\n:::\n";
    let whole = [text, a, b, last].join("\n");
    let moved = |from, to| {
        let mut changed = book(&whole);
        assert_eq!(changed.doc().tabs[0].blocks.len(), 7);
        let done = changed.change("Move", |book| book.move_block((0, from), (0, to)));
        done.unwrap();
        let now = changed.text(0).unwrap();
        assert!(changed.doc().sections().any(|section| section.name == "B"));
        changed.undo();
        assert_eq!(changed.text(0).unwrap(), whole);
        changed.redo();
        assert_eq!(changed.text(0).unwrap(), now);
        now
    };
    // Between two of them there is an empty line, which is a block too.
    for (from, to, blocks) in [
        (4, 2, [text, b, a, last]),
        (2, 5, [text, b, a, last]),
        (2, 0, [a, text, b, last]),
        (4, 0, [b, text, a, last]),
        (4, 7, [text, a, last, b]),
        (2, 7, [text, b, last, a]),
        (0, 3, [a, text, b, last]),
        (0, 4, [a, text, b, last]),
        (0, 6, [a, b, text, last]),
        (0, 7, [a, b, last, text]),
        (6, 3, [text, a, last, b]),
        (6, 1, [text, last, a, b]),
        (6, 0, [last, text, a, b]),
        (2, 2, [text, a, b, last]),
        (2, 3, [text, a, b, last]),
        (2, 4, [text, a, b, last]),
        (4, 3, [text, a, b, last]),
        (3, 0, [text, a, b, last]),
    ] {
        assert_eq!(moved(from, to), blocks.join("\n"), "{from} to {to}");
    }
    // The other line ends of a file stay.
    let mut windows = book(&whole.replace('\n', "\r\n"));
    windows.move_block((0, 6), (0, 3)).unwrap();
    let expected = [text, a, last, b].join("\n").replace('\n', "\r\n");
    assert_eq!(windows.text(0).unwrap(), expected);
    assert!(windows.move_block((0, 9), (0, 0)).is_err());
}

/// Words that stand outside of the sections are kept until somebody corrects or deletes them.
#[test]
fn words_outside_of_the_sections_can_be_corrected_or_deleted() {
    let a = "::: grid A {rows=1 columns=1}\n| 1\n:::\n";
    let b = "::: grid B {rows=1 columns=1}\n| 2\n:::\n";
    let whole = ["First.\n", a, "Between.\n\nMore.\n", b, "Last.\n"].join("\n");
    for (block, left) in [
        (0, vec![a, "Between.\n\nMore.\n", b, "Last.\n"]),
        (4, vec!["First.\n", a, b, "Last.\n"]),
        (8, vec!["First.\n", a, "Between.\n\nMore.\n", b]),
    ] {
        let mut changed = book(&whole);
        assert_eq!(said(&changed).len(), 3);
        let done = changed.change("Delete", |book| book.delete_broken(0, block));
        done.unwrap();
        assert_eq!(changed.text(0).unwrap(), left.join("\n"));
        changed.undo();
        assert_eq!(changed.text(0).unwrap(), whole);
        assert!(changed.delete_broken(0, 2).is_err());
    }
    let mut changed = book(&whole);
    let right = "::: text Between\nBetween.\n:::\n";
    let done = changed.change("Correct", |book| book.write_broken(0, 4, right));
    done.unwrap();
    let expected = ["First.\n", a, right, b, "Last.\n"].join("\n");
    assert_eq!(changed.text(0).unwrap(), expected);
    let between = changed.doc().named("Between").unwrap();
    assert_eq!(between.words(), Some("Between."));
    changed.undo();
    assert_eq!(changed.text(0).unwrap(), whole);
}

/// One text after another, each with its own name.
#[test]
fn texts_come_go_and_get_names_as_the_others_do() {
    let mut book = book("::: grid A {rows=1 columns=1}\n| 1\n:::\n");
    let new = || {
        sheet_format::Section::Text(sheet_format::Text {
            name: "Text".into(),
            ..Default::default()
        })
    };
    let first = book
        .change("Add", |book| book.add_section(0, 1, new()))
        .unwrap();
    let second = book
        .change("Add", |book| book.add_section(0, 3, new()))
        .unwrap();
    book.type_words("typing", second, "Two\r\nlines", false)
        .unwrap();
    let grid = "::: grid A {rows=1 columns=1}\n| 1\n:::\n";
    let both = [
        grid,
        "::: text Text\n:::\n",
        "::: text Text 2\nTwo\nlines\n:::\n",
    ]
    .join("\n");
    assert_eq!(book.text(0).unwrap(), both);
    assert!(book.rename_section(first, "text 2").is_err());
    book.change("Rename", |book| book.rename_section(first, "Terms"))
        .unwrap();
    assert_eq!(
        book.text(0).unwrap(),
        both.replace("text Text\n", "text Terms\n")
    );
    book.change("Delete", |book| book.delete_section(first))
        .unwrap();
    let left = [grid, "::: text Text 2\nTwo\nlines\n:::\n"].join("\n");
    assert_eq!(book.text(0).unwrap(), left);
    book.undo();
    book.undo();
    assert_eq!(book.text(0).unwrap(), both);
    let input = Input::parse("=Text!A1");
    let id = book.doc().named("A").unwrap().id;
    book.change("Type", |book| book.set_input(id, 1, 1, input))
        .unwrap();
    assert_eq!(value(&book, "A!A1"), "#VALUE!");
}

fn said(book: &Book) -> Vec<String> {
    let findings = book.findings().into_iter();
    findings.map(|finding| finding.message).collect()
}

/// What someone changed in the text of a file, and may have put out of place.
#[test]
fn what_is_counted_wrong_in_the_text_is_said_until_it_is_settled() {
    let text = "::: grid A {rows=2 columns=1}\n| 1 | 2\n| 3\n| 4\n:::\n\n\
                ::: table T\nX\nY\n\n| 1 | 2\n| 3\n| 4\n| 4\n:::\n";
    let mut book = book(text);
    let all = said(&book);
    assert_eq!(all.len(), 3, "{all:?}");
    for (message, part) in all.iter().zip([
        "says 2 rows and has 3: rows were added in the text",
        "says 1 column and has 2: columns were added",
        "record 2 has 1 value for 2 columns, and 2 more are so",
    ]) {
        assert!(message.contains(part), "{message}");
    }
    assert_eq!(book.text(0).unwrap(), text);
    let (a, t) = (edits::id(&book, "A"), edits::id(&book, "T"));
    let mut texts = vec![text.to_string()];
    let mut act = |book: &mut Book, change: &dyn Fn(&mut Book) -> crate::Result<()>, new: &str| {
        book.change("Change", change).unwrap();
        let text = book.text(0).unwrap();
        assert!(text.contains(new), "{new}\n{text}");
        // Whoever opens it is told the same, and sees as many rows.
        let again = self::book(&text);
        assert_eq!(said(&again), said(book), "{text}");
        let size = |book: &Book| book.doc().named("A").unwrap().size();
        assert_eq!(size(&again), size(book), "{text}");
        texts.push(text);
    };
    // Another edit does not make it right.
    let write = |id, row, column, text: &'static str| {
        move |b: &mut Book| b.set_input(id, row, column, Input::parse(text))
    };
    let b = &mut book;
    act(
        b,
        &write(a, 1, 1, "5"),
        "A {rows=2 columns=1}\n| 5 | 2\n| 3\n| 4\n",
    );
    act(b, &write(t, 2, 1, "5"), "| 5 | 2\n| 3\n| 4\n| 4\n");
    assert_eq!(said(b), all);
    // What the program adds it also counts, also where nothing is in it.
    act(
        b,
        &|b| b.insert_rows(a, 1, 1),
        "A {rows=3 columns=1}\n|\n| 5 | 2",
    );
    act(b, &write(a, 6, 1, "7"), "A {rows=5 columns=1}\n");
    act(
        b,
        &write(a, 6, 1, ""),
        "A {rows=3 columns=1}\n|\n| 5 | 2\n| 3\n| 4\n:::",
    );
    act(
        b,
        &|b| b.resize(a, 6, 4),
        "A {rows=5 columns=3}\n| | | | |\n| 5 | 2\n| 3\n| 4\n|\n|\n:::",
    );
    act(
        b,
        &|b| b.delete_rows(a, 5, 2),
        "A {rows=3 columns=3}\n| | | | |\n",
    );
    // The last one of those that were there is the one too many.
    act(
        b,
        &|b| b.delete_columns(a, 2, 1),
        "A {rows=3 columns=3}\n|\n| 5\n| 3\n| 4\n:::",
    );
    assert_eq!(said(b).len(), 2);
    // Or somebody says that it is right.
    act(b, &|b| b.accept_size(a), "A {rows=4 columns=3}\n|\n| 5\n");
    // Only a record that was edited has a place for each column.
    act(b, &write(t, 3, 1, "8"), "| 5 | 2\n| 8 | |\n| 4\n| 4\n");
    act(
        b,
        &|b| b.insert_records(t, 5, 1),
        "| 8 | |\n| 4\n| | |\n| 4\n",
    );
    act(
        b,
        &|b| b.rename_column(t, 1, "Z"),
        "Z\nY\n\n| 5 | 2\n| 8 | |\n| 4\n",
    );
    b.change("Copy", |b| b.duplicate_tab(0)).unwrap();
    let copy = b.text(1).unwrap();
    assert!(copy.contains("| 4\n| | |\n| 4\n"), "{copy}");
    assert_eq!(said(b).len(), 2);
    b.undo();
    act(
        b,
        &|b| b.add_column(t, 3, None).map(drop),
        "| 4 | | |\n| | | |\n| 4 | | |\n",
    );
    assert_eq!(said(b), Vec::<String>::new());
    for text in texts.iter().rev().skip(1) {
        b.undo();
        assert_eq!(&b.text(0).unwrap(), text);
        assert_eq!(said(b).len(), said(&self::book(text)).len());
    }
    assert_eq!(said(b), all);
    for text in &texts[1..] {
        b.redo();
        assert_eq!(&b.text(0).unwrap(), text);
    }
    assert_eq!(said(b), Vec::<String>::new());
}

/// The name of a column changes in the text, but not in a formula that uses
/// several columns: it stays as it was written.
#[test]
fn a_formula_keeps_the_name_of_a_column_that_the_text_renames() {
    let text = "::: table T\nX {number}\nY {number}\n\n| 1 | 2\n:::\n\n\
                ::: grid A {rows=1 columns=1}\n| =SUM(T[[X]:[Y]])\n:::\n";
    let mut book = book(text);
    assert_eq!(value(&book, "A!A1"), "3");
    let renamed = text.replacen("Y {", "Z {", 1);
    book.set_tab_text(0, &renamed).unwrap();
    assert_eq!(book.text(0).unwrap(), renamed);
    let a = edits::id(&book, "A");
    book.change("Write", |b| b.set_input(a, 2, 1, Input::parse("5")))
        .unwrap();
    assert!(book.text(0).unwrap().contains("| =SUM(T[[X]:[Y]])\n| 5\n"));
}

/// Words about looks that are not known stay with their cells and do nothing.
#[test]
fn words_that_are_not_known_are_kept_and_said() {
    let text = "::: grid A {rows=3 columns=2 pages=2}\nA2:A3 {bold glow=3}\n\n| 1\n| 2\n| 3\n:::\n\n\
                ::: table T {pages=2}\nX {number shine}\n\n| 1\n:::\n";
    let mut book = book(text);
    let findings = book.findings();
    let places: Vec<_> = findings.iter().map(|f| (f.trouble, &*f.name)).collect();
    let unknown = crate::Trouble::Unknown;
    assert_eq!(
        places,
        [
            (unknown, "A"),
            (unknown, "A!A2:A3"),
            (unknown, "T"),
            (unknown, "T!A1"),
        ]
    );
    assert!(findings[1].message.contains("`glow=3` is not known here"));
    let (a, t) = (edits::id(&book, "A"), edits::id(&book, "T"));
    book.change("Insert", |b| b.insert_rows(a, 1, 1)).unwrap();
    book.change("Write", |b| b.set_input(t, 2, 1, Input::parse("5")))
        .unwrap();
    let now = "::: grid A {rows=4 columns=2 pages=2}\nA3:A4 {bold glow=3}\n\n|\n| 1\n| 2\n| 3\n:::\n\n\
               ::: table T {pages=2}\nX {number shine}\n\n| 5\n:::\n";
    assert_eq!(book.text(0).unwrap(), now);
    let area = sheet_format::Area::parse("A3:A4").unwrap();
    book.change("Clear", |b| b.clear_looks(a, area)).unwrap();
    assert!(!book.text(0).unwrap().contains("glow"));
}

/// Rows put within the cells of a formula get it, and no others.
#[test]
fn new_rows_get_the_formula_that_goes_through_them() {
    let grid =
        |rows: u32, lines: &str| format!("::: grid A {{rows={rows} columns=5}}\n{lines}\n:::\n");
    for (before, at, count, after) in [
        ("C2:C5 = B2*$E$1", 4, 1, "C2:C6 = B2*$E$1"),
        ("C2:C5 = B2*$E$9", 3, 2, "C2:C7 = B2*$E$11"),
        ("C2:C5 = B2*$E$1", 3, 1, "C2:C6 = B2*$E$1"),
        // Not at the ends.
        ("C2:C5 = B2*$E$1", 2, 1, "C3:C6 = B3*$E$1"),
        ("C2:C5 = B2*$E$1", 6, 1, "C2:C5 = B2*$E$1"),
        // A balance reads the row above.
        ("C3:C6 = C2+B3", 5, 2, "C3:C8 = C2+B3"),
        ("C2:C5 = C3+B2", 4, 1, "C2:C6 = C3+B2"),
        ("C2:C6 = SUM($B$2:B2)", 4, 1, "C2:C7 = SUM($B$2:B2)"),
        ("C3:C7 = AVERAGE(B2:B4)", 5, 1, "C3:C8 = AVERAGE(B2:B4)"),
        // It reads other rows than those next to its own.
        ("C2:C4 = B7", 3, 1, "C2:C3 = B8\nC4:C5 = B9"),
    ] {
        let mut book = book(&grid(10, before));
        let start = book.text(0).unwrap();
        let a = edits::id(&book, "A");
        book.change("Insert", |b| b.insert_rows(a, at, count))
            .unwrap();
        let expected = grid(10 + count, after);
        assert_eq!(book.text(0).unwrap(), expected, "{before} at {at}");
        book.undo();
        assert_eq!(book.text(0).unwrap(), start);
    }
}

#[test]
fn a_column_can_be_called_as_a_word_of_the_format_or_of_sql() {
    let names = [
        "Select",
        "With",
        "check",
        "across",
        "totals",
        "chart",
        "Order",
        "name",
        "loop",
        "TRUE",
        "A1",
        "sum",
        "Unit price",
    ];
    for name in names {
        let quoted = format!("\"{name}\"");
        let text = format!(
            "::: table T\n{} {{number}}\nDouble = [{name}]*2\ncheck [{name}]>0\n\n| 3\n| 4\n:::\n\n\
             ::: report R\n{0} {{bold}}\n\nselect {quoted}, Double from T order by {quoted}\n:::\n\n\
             ::: grid G {{rows=1 columns=2}}\n| =SUM(T[{name}]) | =SUM(R[{name}])\n:::\n",
            if name == "check" { "[check]" } else { name }
        );
        let mut book = book(&text);
        assert_eq!(book.findings(), [], "{name}");
        assert_eq!((&*value(&book, "G!A1"), &*value(&book, "G!B1")), ("7", "7"));
        let as_we_write = rewritten(&mut book);
        let again = self::book(&as_we_write);
        assert_eq!(again.findings(), [], "{as_we_write}");
        assert_eq!(value(&again, "G!B1"), "7");
    }
    let mut book = book("::: table T\nOrder\nUnit price\n\n| 1 | 2\n:::\n");
    for (sql, name) in [
        ("select Order from T", "Order"),
        ("select sum(Order) from T", "Order"),
        ("select T.Order from T", "Order"),
        ("select Unit price from T", "Unit price"),
        ("select sum(Unit price) from T", "Unit price"),
    ] {
        let problem = book.query(sql).unwrap_err();
        let expected = format!("write the column \"{name}\" in double quotes");
        assert!(problem.contains(&expected), "{sql}: {problem}");
    }
    let problem = book.query("select 1 +, 2 from T").unwrap_err();
    assert!(!problem.contains("quotes"), "{problem}");
}

#[test]
fn a_question_reads_a_grid_by_the_names_in_its_first_row() {
    let text = "\
::: grid Hours {rows=8 columns=6}
B2:B6 {format=\"d mmm\"}
D2:D6 {format=\"£#,##0\"}
D2:D4 = C2*Rate!$A$1

| Who | On | =\"Ho\"&\"urs\" | Due | | a note
| Ana | 2026-11-03 | 4
| Ben | 2026-11-04 | 2.5
| Ana | 2026-12-01 | 1
|
| Ben | 2026-12-02 | | 7
:::

::: grid Rate
| 100
:::

::: grid Bare {rows=3 columns=2}

| 1
:::

::: report By person
select Who, sum(Hours) as Hours, sum(Due) as Due, count(*) as Times
from Hours group by Who
:::

::: report Months
select strftime('%m', \"On\") as Month, sum(Due) as Due from Hours group by 1
:::
";
    let typed = |book: &mut Book, at: &str, text: &str| {
        let (id, area) = book.place_of(at).unwrap();
        let Some(Area::Cells(cell)) = area else {
            panic!("{at}");
        };
        let input = Input::parse(text);
        book.change("Type", |book| {
            book.set_input(id, cell.row, cell.column, input)
        })
        .unwrap();
    };
    let shown = |book: &Book, name: &str| {
        let (id, _) = book.place_of(name).unwrap();
        let (rows, columns) = book.section(id).unwrap().size();
        let row = |row| (1..=columns).map(move |column| (row, column));
        let rows = (2..=rows).map(|at| {
            let cells = row(at).map(|(row, column)| book.shown_text(id, row, column));
            cells.collect::<Vec<_>>().join(" ")
        });
        rows.collect::<Vec<_>>()
    };
    let mut book = book(text);
    assert_eq!(book.findings(), []);
    assert_eq!(
        shown(&book, "By person"),
        ["Ana 5 £500 2", "Ben 2.5 £257 2"]
    );
    assert_eq!(shown(&book, "Months"), ["11 £650", "12 £107"]);
    let as_it_was = rewritten(&mut book);
    let mut set = |place: &str, text: &str| {
        typed(&mut book, place, text);
        shown(&book, "By person")
    };
    // A value, a record in an empty row, one that goes, and the name of a column.
    assert_eq!(set("Hours!C3", "3"), ["Ana 5 £500 2", "Ben 3 £307 2"]);
    assert_eq!(set("Hours!A5", "Cid")[2], "Cid   1");
    assert_eq!(set("Hours!A5", ""), ["Ana 5 £500 2", "Ben 3 £307 2"]);
    assert_eq!(set("Hours!C2", "=1/0"), ["#VALUE! #VALUE! #VALUE! #VALUE!"]);
    let problem = |book: &Book| {
        let report = book.doc().named("By person").unwrap().report().unwrap();
        report.problem.clone().unwrap_or_default()
    };
    set("Hours!C2", "4");
    assert_eq!(set("Hours!A1", "Person"), [""]);
    assert!(
        problem(&book).contains("there is no column called `Who`"),
        "{}",
        problem(&book)
    );
    for _ in 0..6 {
        book.undo();
    }
    assert_eq!(rewritten(&mut book), as_it_was);
    assert_eq!(shown(&book, "Months"), ["11 £650", "12 £107"]);
    // It cannot read what it makes.
    typed(&mut book, "Hours!C2", "=SUM('By person'[Times])");
    assert!(
        problem(&book).contains("depends on itself"),
        "{}",
        problem(&book)
    );
}

/// The results are beside the text, and what differs from them is found, unless
/// somebody changed the text.
#[test]
fn results_are_saved_and_compared() {
    use sheet_format::{Package, Results};
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a.folio");
    let mut book = Book::open(&[
        tab(EXAMPLE),
        TabFile {
            file: "Chance.fsheet".into(),
            name: "Chance".into(),
            text: "::: grid Dice\n| =RAND() | 5\n:::\n\n::: grid Uses\n| =Dice!B1\n:::\n".into(),
            ..Default::default()
        },
    ]);
    let mut package = Package::default();
    book.put_in(&mut package).unwrap();
    package.save_as(&path, false, Default::default()).unwrap();
    let bytes = std::fs::read(&path).unwrap();

    let mut package = Package::open(&path).unwrap();
    let saved = Results::read(&package.results[&package.tabs[0].id]).unwrap();
    let names: Vec<_> = saved
        .sections
        .iter()
        .map(|s| (&*s.name, s.cells.len()))
        .collect();
    // What was typed is not there, and nor is what changes by chance.
    let expected = [
        ("Terms", 1),
        ("Sellers", 6),
        ("Payments", 6),
        ("Open by client", 8),
        ("Uses", 3),
    ];
    assert_eq!(names, expected);
    let chance = Results::read(&package.results[&package.tabs[1].id]).unwrap();
    assert_eq!(chance.sections, []);

    // The same text is saved as the same bytes.
    let mut book = Book::open_package(&package);
    assert_eq!(book.differences(), []);
    book.put_in(&mut package).unwrap();
    package.save(Default::default()).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), bytes);

    // An engine with a mistake.
    let mut wrong = saved.clone();
    let of = |results: &mut Results, name: &str| {
        results
            .sections
            .iter()
            .position(|s| s.name == name)
            .unwrap()
    };
    let sellers = of(&mut wrong, "Sellers");
    wrong.sections[sellers].cells[0].1 = Input::Number(401.0, None);
    wrong.sections[sellers].cells[1].1 = Input::Number(80.0 + 1e-9, None);
    wrong.sections[sellers].cells.pop();
    let payments = of(&mut wrong, "Payments");
    wrong.sections[payments]
        .cells
        .push(((9, 9), Input::Text("x".into())));
    let model = package.tabs[0].id.clone();
    let results = wrong.write().into();
    package.results.insert(model.clone(), results);
    let mut book = Book::open_package(&package);
    let findings = book.findings().into_iter();
    let findings: Vec<_> = findings
        .filter(|finding| finding.trouble == crate::Trouble::Saved)
        .map(|finding| (finding.name, finding.message))
        .collect();
    let said: Vec<_> = findings
        .iter()
        .map(|(name, message)| (&**name, message.split(", and nobody").next().unwrap()))
        .collect();
    assert_eq!(
        said,
        [
            ("Sellers!C2", "saved as £401.00, now £400.00"),
            ("Sellers!D4", "saved as empty, now £9,276.00"),
            ("Payments!I9", "saved as x, now empty"),
        ]
    );
    // It is over with a change, and comes back with undo until it is saved.
    let id = book.doc().named("Terms").unwrap().id;
    book.change("Write", |b| b.set_input(id, 1, 2, Input::parse("0.3")))
        .unwrap();
    assert_eq!(book.differences(), []);
    book.undo();
    assert_eq!(book.differences().len(), 3);
    book.redo();
    book.put_in(&mut package).unwrap();
    assert_eq!(Book::open_package(&package).differences(), []);

    // Somebody changed a tab, and the other ones may read it.
    package.results.insert(model, wrong.write().into());
    assert_eq!(Book::open_package(&package).differences(), []);
}

/// The text renames the grid that an input is in, and the results go.
#[test]
fn a_sensitivity_table_without_its_input_shows_nothing() {
    let text = "::: grid Terms\n| 2\n:::\n\n::: grid A {rows=3 columns=2}\n\
                vary B2:B3 {down=Terms!A1}\n\n| | =Terms!A1*3\n| 5\n| 6\n:::\n";
    let mut book = book(text);
    assert_eq!(value(&book, "A!B3"), "18");
    let renamed = text.replacen("grid Terms", "grid Deal", 1);
    book.set_tab_text(0, &renamed).unwrap();
    assert_eq!(value(&book, "A!B3"), "");
    assert_eq!(book.text(0).unwrap(), renamed);
    book.undo();
    assert_eq!(value(&book, "A!B3"), "18");
}

/// The list goes from one cell, also in the text and after it is opened again.
#[test]
fn a_cell_without_the_list_of_its_column_takes_anything() {
    let text = "::: grid A {rows=3 columns=1}\nA {choice=\"Open, Paid\"}\nA1 {choice=none}\n\n\
                | Status\n| Open\n| Paid\n:::\n";
    let book = book(text);
    let a = book.doc().named("A").unwrap().id;
    assert_eq!(book.choices(a, 1, 1), None);
    assert_eq!(book.choices(a, 2, 1).unwrap(), ["Open", "Paid"]);
}

mod rules {
    use sheet_format::{Area, Attribute, Cells, Input, Look};

    use super::{edits::id, *};
    use crate::{Conditional, Edge, NewAnswer, Of, Paste, What};

    /// The look that a cell has because of its value.
    fn mark(book: &Book, at: &str) -> String {
        let (section, cell) = at.rsplit_once('!').unwrap();
        let at = Cells::parse(cell).unwrap();
        let look = book.look_over(id(book, section), at.row, at.column);
        look.map_or(String::new(), |look| look.write())
    }

    fn marked(book: &Book, section: &str) -> String {
        let id = id(book, section);
        let (rows, columns) = book.section(id).unwrap().size();
        let cells = (1..=rows).flat_map(|row| (1..=columns).map(move |column| (row, column)));
        let marked = cells.filter(|(row, column)| book.look_over(id, *row, *column).is_some());
        let names = marked.map(|(row, column)| Cells::cell(row, column).to_string());
        names.collect::<Vec<_>>().join(" ")
    }

    /// The lines about looks with a condition, and with links.
    fn lines(book: &mut Book) -> String {
        let text = book.text(0).unwrap();
        let lines = text.lines().filter(|line| {
            [" when ", "scale=", "link="]
                .iter()
                .any(|word| line.contains(word))
        });
        lines.collect::<Vec<_>>().join("\n")
    }

    const GRID: &str = "::: grid A {rows=5 columns=4}\nB2:B4 {color=#ff0000} when B2<B1\n\n\
                        | n | 5 | 1\n| a | 3 | 2\n| b | 4 | 3\n| c | 1 | 4\n| d | 0 | 5\n:::\n";

    #[test]
    fn a_later_look_wins_and_all_win_over_plain_ones() {
        let text = "::: grid A {rows=3 columns=2}\nA1:A3 {bold fill=#ffffff scale=\"#ff0000 0 #0000ff 100%\"}\n\
                    A1:A3 {bold=no fill=#00ff00} when A1=2\nA:B {fill=#123456} when A1=3\n\n\
                    | 1 | 1\n| 2 | 2\n| 3 | x\n:::\n";
        let mut book = book(text);
        assert_eq!(mark(&book, "A!A1"), "{fill=#aa0055}");
        assert_eq!(mark(&book, "A!A2"), "{bold=no fill=#00ff00}");
        assert_eq!(mark(&book, "A!A3"), "{fill=#123456}");
        assert_eq!(mark(&book, "A!B3"), "");
        assert_eq!(rewritten(&mut book), text);
        assert_eq!(book.findings(), []);
    }

    #[test]
    fn a_condition_that_hides_is_a_filter() {
        let text = "::: table T\nState\nDue {number total=sum}\n{hidden} when State<>\"Open\"\n\
                    Due {color=#ff0000 hidden} when Due>50\n\n| Open | 5\n| Void | 7\n| open | 90\n| Open | 1\n:::\n\n\
                    ::: grid G {rows=6 columns=3}\nA3:C6 {hidden} when B3<>\"\"\n\n| =SUBTOTAL(9,T[Due]) | =SUM(T[Due])\n\
                    | n | m | =SUBTOTAL(109,A3:A6)\n| 1 | x\n| 2\n| 3 | x\n| 4\n:::\n\n\
                    ::: report R\n{hidden} when Rows=1\n\nselect State, count(*) as Rows from T group by lower(State)\n:::\n";
        let mut book = book(text);
        assert_eq!(book.findings(), []);
        let out = |book: &Book, name: &str| {
            let rows = book.rows_left_out(id(book, name));
            rows.iter().copied().collect::<Vec<_>>()
        };
        assert_eq!(out(&book, "T"), [3, 4]);
        assert_eq!(out(&book, "G"), [3, 5]);
        assert_eq!(out(&book, "R"), [3]);
        assert_eq!(mark(&book, "T!B4"), "{color=#ff0000}");
        assert_eq!(mark(&book, "T!A4"), "");
        // What reads all of the values has them all.
        let [subtotal, sum, own] = ["G!A1", "G!B1", "G!C2"].map(|at| value(&book, at));
        assert_eq!([&*subtotal, &*sum, &*own], ["6", "103", "6"]);
        let table = id(&book, "T");
        let total = book.column_total(table, 2, book.rows_left_out(table), book.numbers());
        assert_eq!(total, Some(("sum".into(), "6".into())));
        // Another value can bring a row back.
        book.change("Type", |book| {
            book.set_input(table, 3, 1, Input::parse("Open"))
        })
        .unwrap();
        assert_eq!(out(&book, "T"), [4]);
        assert_eq!(value(&book, "G!A1"), "13");
        book.undo();
        assert_eq!(out(&book, "T"), [3, 4]);
        assert_eq!(value(&book, "G!A1"), "6");
        assert_eq!(rewritten(&mut book), text);
    }

    #[test]
    fn a_filter_is_one_condition_of_its_column() {
        use crate::{Ask, Filter, Period};
        let text = "::: table T\nState\nIt''s due {date}\nDue {number}\n{hidden} when State<>\"Open\"\n\
                    Due {color=#ff0000} when Due>50\n\n| Open | 2026-01-02 | 5\n| Void | 2026-02-03 | 7\n\
                    | Paid | | 90\n:::\n\n::: grid G {rows=6 columns=3}\n| about\n|\n| n | m\n| 1 | x\n| 2 | y\n| 3 | x\n:::\n"
            .replace("It''s", "It's");
        let mut book = book(&text);
        assert_eq!(book.findings(), []);
        let (table, grid) = (id(&book, "T"), id(&book, "G"));
        let out = |book: &Book, id| book.rows_left_out(id).iter().copied().collect::<Vec<_>>();
        let only = |values: &[&str], is_out| Filter::Values {
            values: values.iter().map(|value| value.to_string()).collect(),
            is_out,
        };
        let filters = |book: &Book, id| {
            let filters = book.filters(id).into_iter();
            filters
                .map(|there| (there.column, there.filter))
                .collect::<Vec<_>>()
        };
        assert_eq!(filters(&book, table), [(1, only(&["\"Open\""], false))]);
        assert_eq!(
            book.in_formula(table, 2, 2).as_deref(),
            Some("DATE(2026,1,2)")
        );
        let steps = [
            (
                table,
                1,
                Some(only(&["\"Void\"", "\"Paid\""], true)),
                &[3, 4][..],
            ),
            (
                table,
                2,
                Some(only(&["\"\"", "DATE(2026,1,2)"], false)),
                &[3, 4],
            ),
            (table, 1, None, &[3]),
            (
                table,
                2,
                Some(Filter::Ask(
                    Ask::During(Period::ThisYear),
                    Default::default(),
                )),
                &[2, 3, 4],
            ),
            (
                table,
                2,
                Some(Filter::Ask(Ask::Highest, ["1".into(), String::new()])),
                &[2, 4],
            ),
            (table, 2, None, &[]),
            (
                table,
                3,
                Some(Filter::Ask(Ask::Between, ["6".into(), "50".into()])),
                &[2, 4],
            ),
            (grid, 2, Some(only(&["\"x\""], false)), &[5]),
            (
                grid,
                1,
                Some(Filter::Ask(Ask::AboveAverage, Default::default())),
                &[4, 5],
            ),
        ];
        for (id, column, filter, hidden) in &steps {
            let cells = book.rows_to_filter(*id, 4, *column).unwrap();
            book.change("Filter", |book| {
                book.set_filter(*id, *column, cells, filter.as_ref())
            })
            .unwrap();
            assert_eq!(out(&book, *id), *hidden, "{filter:?}");
            let there = filters(&book, *id).into_iter().find(|(of, _)| of == column);
            assert_eq!(there.map(|(_, there)| there), *filter);
            assert_eq!(book.findings(), []);
        }
        assert_eq!(
            lines(&mut book),
            "Due {color=#ff0000} when Due>50\n\
             {hidden} when NOT(AND(Due>=6,Due<=50))\n\
             A4:B6 {hidden} when $B4<>\"x\"\n\
             A4:B6 {hidden} when NOT(AND(ISNUMBER($A4),$A4>AVERAGE($A$4:$A$6)))"
        );
        book.change("Filter", |book| book.clear_filters(grid))
            .unwrap();
        assert!(out(&book, grid).is_empty());
        for _ in 0..=steps.len() {
            book.undo();
        }
        assert_eq!(rewritten(&mut book), text);
        assert_eq!(out(&book, table), [3, 4]);
    }

    #[test]
    fn a_format_with_a_condition_changes_what_is_shown() {
        let book = book(
            "::: table T\nA {number format=\"0.0\"}\nA {format=\"0%\"} when A<1\n\n| 0.5\n| 2\n:::\n",
        );
        let t = id(&book, "T");
        assert_eq!(book.shown_text(t, 2, 1), "50%");
        assert_eq!(book.shown_text(t, 3, 1), "2.0");
    }

    #[test]
    fn rows_and_columns_move_the_area_and_the_formula() {
        let mut book = book(GRID);
        let a = id(&book, "A");
        assert_eq!(marked(&book, "A"), "B2 B4");
        let mut after = |what: &dyn Fn(&mut Book) -> crate::Result<()>, line: &str, cells: &str| {
            book.change("", what).unwrap();
            assert_eq!(lines(&mut book), line);
            assert_eq!(marked(&book, "A"), cells);
            assert_eq!(super::book(&book.text(0).unwrap()).text(0), book.text(0));
            book.undo();
            assert_eq!(book.text(0).unwrap(), GRID);
        };
        let line = |area: &str, when: &str| format!("{area} {{color=#ff0000}} when {when}");
        after(
            &|b| b.insert_rows(a, 1, 1),
            &line("B3:B5", "B3<B2"),
            "B3 B5",
        );
        after(&|b| b.insert_rows(a, 2, 1), &line("B3:B5", "B3<B2"), "B5");
        after(
            &|b| b.insert_rows(a, 3, 2),
            &line("B2:B6", "B2<B1"),
            "B2 B3 B6",
        );
        after(
            &|b| b.insert_columns(a, 1, 1),
            &line("C2:C4", "C2<C1"),
            "C2 C4",
        );
        after(
            &|b| b.delete_rows(a, 2, 1),
            &line("B2:B3", "B2<B1"),
            "B2 B3",
        );
        after(&|b| b.delete_rows(a, 1, 1), &line("B1:B3", "B1<#REF!"), "");
        after(&|b| b.delete_rows(a, 2, 3), "", "");
        after(&|b| b.delete_columns(a, 2, 1), "", "");
        // Only what moves whole goes along.
        let cells = |text: &str| Cells::parse(text).unwrap();
        after(
            &|b| b.move_cells(a, cells("B1:B4"), a, (1, 4)).map(|_| ()),
            &line("D2:D4", "D2<D1"),
            "D2 D4",
        );
        after(
            &|b| b.move_cells(a, cells("B2:B4"), a, (2, 4)).map(|_| ()),
            &line("D2:D4", "D2<B1"),
            "D2",
        );
        after(
            &|b| b.move_cells(a, cells("B2:B3"), a, (2, 4)).map(|_| ()),
            &line("B2:B4", "B2<B1"),
            "B2",
        );
    }

    #[test]
    fn copies_have_the_condition_too() {
        let mut book = book(GRID);
        let a = id(&book, "A");
        let cells = |text: &str| Cells::parse(text).unwrap();
        let clip = book.copy(a, cells("B2:B4")).unwrap();
        let line = |area: &str, when: &str| format!("{area} {{color=#ff0000}} when {when}");
        for (to, how, expected) in [
            ("C2", What::All, line("B2:C4", "B2<B1")),
            ("B5", What::All, line("B2:B7", "B2<B1")),
            (
                "D3",
                What::Looks,
                [line("B2:B4", "B2<B1"), line("D3:D5", "D3<D2")].join("\n"),
            ),
            ("D3", What::Values, line("B2:B4", "B2<B1")),
        ] {
            book.change("", |book| book.paste(a, cells(to), &clip, how.into()))
                .unwrap();
            assert_eq!(lines(&mut book), expected, "{to}");
            book.undo();
            assert_eq!(book.text(0).unwrap(), GRID);
        }
        book.change("", |book| {
            book.fill(a, cells("B4:B4"), cells("B4:B9"), Filling::Usual)
        })
        .unwrap();
        assert_eq!(lines(&mut book), line("B2:B9", "B2<B1"));
        book.undo();
        book.change("", |book| book.clear_looks(a, Area::Cells(cells("B3"))))
            .unwrap();
        let left = [line("B2", "B2<B1"), line("B4", "B4<B3")].join("\n");
        assert_eq!(lines(&mut book), left);
    }

    #[test]
    fn a_table_and_a_report_name_their_columns() {
        let text = "::: table T\nWhen {number}\nDone\nWhen {bold} when When>1\n\
                    {strike} when Done=\"yes\"\n\n| 1 | yes\n| 2 | no\n:::\n\n\
                    ::: report R\nSum {bold} when Sum>Least\nSum {italic} when Sum>0\n\
                    Gone {bold} when 1\n\n\
                    select Done, sum(\"When\") as Sum, 1 as Least from T group by Done\n:::\n";
        let mut book = book(text);
        assert_eq!(rewritten(&mut book), text);
        assert_eq!(marked(&book, "T"), "A2 B2 A3");
        assert_eq!(mark(&book, "R!B2"), "{bold italic}");
        assert_eq!(mark(&book, "R!B3"), "{italic}");
        let found: Vec<_> = book.findings().into_iter().map(|f| f.message).collect();
        assert_eq!(found, ["there is no column `Gone` for its look"]);
        let t = id(&book, "T");
        book.change("", |book| book.rename_column(t, 1, "Is when"))
            .unwrap();
        assert!(
            lines(&mut book).contains("Is when {bold} when [Is when]>1\n"),
            "{}",
            lines(&mut book)
        );
        assert_eq!(marked(&book, "T"), "A2 B2 A3");
        book.undo();
        book.change("", |book| book.delete_column(t, 1)).unwrap();
        assert!(lines(&mut book).starts_with("{strike} when Done=\"yes\"\n"));
        book.undo();
        assert_eq!(book.text(0).unwrap(), text);
        // The question gives the column another name.
        let r = id(&book, "R");
        let sql = "select Done, sum(\"When\") as Total, 1 as Least from T group by Done";
        book.change("", |book| book.set_question(r, sql)).unwrap();
        assert!(lines(&mut book).contains("Sum {bold} when Sum>Least"));
        assert_eq!(marked(&book, "R"), "");
        book.undo();
        assert_eq!(mark(&book, "R!B2"), "{bold italic}");
    }

    fn found(book: &Book) -> Vec<String> {
        let findings = book.findings().into_iter();
        findings.map(|finding| finding.message).collect()
    }

    #[test]
    fn answers_get_the_looks_of_their_values() {
        let text = "::: table T\nSite {link=\"https://example.org/all\"}\n\
                    Law {bold} ? Which law, {if any}, when = \"it\" is {not} said\n\
                    Risk {number scale=\"#ffffff #ff0000\"} ? How risky?\nLate = Risk>5\n\
                    Law {color=#ff0000} when Law=\"\"\n{italic} when Late\n\
                    Site {strike} when RIGHT(Site,3)=\"doc\"\n\n\
                    | a.pdf | Spanish | 1\n| b.doc | | 3\n:::\n\n\
                    ::: table U\nPaper {file link=\"#T\"}\nPaper {bold} when RIGHT(Paper,3)=\"pdf\"\n\n| a.pdf\n| b.doc\n:::\n";
        let mut book = book(text);
        assert_eq!(rewritten(&mut book), text);
        let t = id(&book, "T");
        let asked: Vec<u32> = book.questions(t).iter().map(|q| q.column).collect();
        assert_eq!(asked, [2, 3]);
        assert_eq!(book.link(t, 2, 1).unwrap(), "https://example.org/all");
        assert_eq!(
            (mark(&book, "T!B2"), mark(&book, "T!B3")),
            ("".into(), "{color=#ff0000}".into())
        );
        assert_eq!(mark(&book, "T!A3"), "{strike}");
        assert_eq!(marked(&book, "U"), "A2");
        assert_eq!(book.link(id(&book, "U"), 2, 1).unwrap(), "#T");
        assert_eq!(mark(&book, "T!C3"), "{fill=#ff0000}");
        let answer = |value: &str| NewAnswer {
            value: Some(value.into()),
            by: "Haiku".into(),
            replace: true,
            ..Default::default()
        };
        book.change("Answer", |book| {
            book.put_answer(t, 3, 2, answer("English"))?;
            book.put_answer(t, 2, 3, answer("9"))
        })
        .unwrap();
        assert_eq!(marked(&book, "T"), "A2 B2 C2 D2 A3 C3");
        assert_eq!(mark(&book, "T!C2"), "{italic fill=#ff0000}");
        assert_eq!(mark(&book, "T!C3"), "{fill=#ffffff}");
        let cells = Cells::parse("A2:D3").unwrap();
        book.change("Sort", |book| book.sort(t, cells, &[(3, false)]))
            .unwrap();
        assert_eq!(marked(&book, "T"), "A2 C2 A3 B3 C3 D3");
        assert_eq!(mark(&book, "T!C3"), "{italic fill=#ff0000}");
        while book.undo().is_some() {}
        assert_eq!(book.text(0).unwrap(), text);
        assert_eq!(marked(&book, "T"), "C2 A3 B3 C3");
    }

    #[test]
    fn a_look_on_the_values_is_for_all_that_go_across() {
        let text = "::: table T\nMonth\nWho\nNet {number}\n\n\
                    | Jan | Alder | -1\n| Jan | Birch | 4\n| Feb | Alder | 7\n| Feb | Birch | -5\n:::\n\n\
                    ::: report R\nNet {scale=\"#000000 #ffffff\"}\n\
                    Month {bold} when Alder>Birch\nNet {color=#ff0000} when Net<0\n\
                    Alder {strike} when Alder<0\nCedar {bold} when Cedar<0\n\
                    across Who\n\nselect Month, Who, Net from T\n:::\n";
        let mut book = book(text);
        assert_eq!(rewritten(&mut book), text);
        assert_eq!(marked(&book, "R"), "B2 C2 A3 B3 C3");
        assert_eq!(mark(&book, "R!A3"), "{bold}");
        // The colours go from the lowest of all the values to the highest.
        assert_eq!(mark(&book, "R!B2"), "{strike color=#ff0000 fill=#555555}");
        assert_eq!(mark(&book, "R!C3"), "{color=#ff0000 fill=#000000}");
        assert_eq!(mark(&book, "R!B3"), "{fill=#ffffff}");
        assert_eq!(found(&book), ["there is no column `Cedar` for its look"]);
        let r = id(&book, "R");
        let placed = book.placed_conditionals(r);
        let placed: Vec<String> = placed
            .iter()
            .map(|(cells, there)| {
                let cells: Vec<_> = cells.iter().map(Cells::to_string).collect();
                format!(
                    "{} {}",
                    cells.join(" "),
                    there.when.as_deref().unwrap_or("-")
                )
            })
            .collect();
        assert_eq!(
            placed,
            [
                "B2:B3 C2:C3 -",
                "A2:A3 Alder>Birch",
                "B2:B3 Alder<0",
                "C2:C3 Birch<0",
                "B2:B3 Alder<0"
            ]
        );
        // All are put back as they were, and one more.
        let mut all = book.conditionals(r);
        let mut look = Look::default();
        look.set(Attribute::Scale, "#000000 #ff0000");
        all.push(Conditional {
            of: Of::Column("Birch".into()),
            look,
            when: None,
        });
        book.change("", |book| book.set_conditionals(r, &all))
            .unwrap();
        assert!(lines(&mut book).contains("\nBirch {scale=\"#000000 #ff0000\"}\n"));
        assert_eq!(mark(&book, "R!C2"), "{fill=#ff0000}");
        all.pop();
        book.change("", |book| book.set_conditionals(r, &all))
            .unwrap();
        assert_eq!(book.text(0).unwrap(), text);

        // Another value, one that goes away, and other names.
        let t = id(&book, "T");
        book.change("", |book| {
            book.set_input(t, 2, 2, Input::Text("Cedar".into()))
        })
        .unwrap();
        assert_eq!(mark(&book, "R!B2"), "{bold color=#ff0000 fill=#555555}");
        assert_eq!(
            rewritten(&mut book).replace("Jan | Cedar", "Jan | Alder"),
            text
        );
        assert_eq!(found(&book), [""; 0]);
        book.undo();
        book.change("", |book| book.rename_column(t, 3, "Q1"))
            .unwrap();
        assert!(
            lines(&mut book).contains("\nQ1 {color=#ff0000} when [Q1]<0\n"),
            "{}",
            lines(&mut book)
        );
        assert_eq!(marked(&book, "R"), "B2 C2 A3 B3 C3");
        book.undo();
        // Without `across`, the values are a column again.
        let sql = "select Month, Who, Net from T";
        book.change("", |book| book.set_question(r, sql)).unwrap();
        assert_eq!(marked(&book, "R"), "C2 C3 C4 C5");
        assert_eq!(mark(&book, "R!C5"), "{color=#ff0000 fill=#000000}");
        while book.undo().is_some() {}
        assert_eq!(book.text(0).unwrap(), text);
        assert_eq!(marked(&book, "R"), "B2 C2 A3 B3 C3");
    }

    #[test]
    fn the_results_of_a_formula_and_a_miscounted_grid_have_looks_too() {
        let text = "::: grid A {rows=2 columns=2}\nB2:B3 {color=#ff0000} when B2<0\n\
                    B2:B3 {scale=\"#000000 #ffffff\"}\n\n| Who | Net\n| Ann | 5\n| Ben | -5\n:::\n\n\
                    ::: report R\nNet {bold} when Net<0\nGone {bold} when Net<0\n\n= A!A1:B3\n:::\n";
        let mut book = book(text);
        assert_eq!(mark(&book, "A!B3"), "{color=#ff0000 fill=#000000}");
        assert_eq!(marked(&book, "R"), "B3");
        assert_eq!(found(&book).len(), 2, "{:?}", found(&book));
        assert!(found(&book).contains(&"there is no column `Gone` for its look".into()));
        let a = id(&book, "A");
        book.change("", |book| book.set_input(a, 2, 2, Input::Number(-9., None)))
            .unwrap();
        assert_eq!(marked(&book, "R"), "B2 B3");
        assert_eq!(book.text(0).unwrap(), text.replace("Ann | 5", "Ann | -9"));
        book.change("", |book| book.insert_rows(a, 2, 1)).unwrap();
        assert!(
            lines(&mut book).starts_with(
                "B3:B4 {scale=\"#000000 #ffffff\"}\nB3:B4 {color=#ff0000} when B3<0\n"
            )
        );
        assert_eq!(marked(&book, "R"), "B3 B4");
        while book.undo().is_some() {}
        assert_eq!(book.text(0).unwrap(), text);
    }

    #[test]
    fn a_condition_that_fails_is_said_and_stops_nothing() {
        let text = "::: grid A {rows=3 columns=2}\nA1:A3 {bold align=left} when A1<\n\
                    A1:A3 {bold} when Nope\nA1:A3 {bold} when 1/A1\nA1 {bold} when \"yes\"\n\
                    A1:A3 {italic} when A1=0\nB1 {bold} when B1>1\n\n| 0 | #N/A\n| 1\n| 2\n:::\n";
        let mut book = book(text);
        assert_eq!(rewritten(&mut book), text);
        let found: Vec<_> = book.findings().into_iter().map(|f| f.message).collect();
        assert_eq!(
            found,
            [
                "#ERROR! from the condition A1<: it cannot be read as a formula, and in 2 more",
                "#NAME? from the condition Nope: there is no name `Nope`, and in 2 more",
                "#DIV/0! from the condition 1/A1",
                "the condition \"yes\" gives neither yes nor no",
                "`align=left` does nothing with a condition: write `bold`, `italic`, `underline`, `strike`, `color=…`, `fill=…`, `format=…`, `border=…` or `hidden`",
            ]
        );
        assert_eq!(mark(&book, "A!A1"), "{italic}");
        assert_eq!(mark(&book, "A!A2"), "{bold}");
    }

    #[test]
    fn conditions_are_set_whole_and_undone() {
        let mut book = book(GRID);
        let a = id(&book, "A");
        let mut look = Look::default();
        look.set(Attribute::Fill, "#fff2cc");
        let mut all = book.conditionals(a);
        assert_eq!(all[0].when.as_deref(), Some("B2<B1"));
        all[0].when = Some("$C2>2".into());
        all.push(Conditional {
            of: Of::Cells(Area::Cells(Cells::parse("C1:C5").unwrap())),
            look: look.clone(),
            when: Some("C1>=AVERAGE(C$1:C$5)".into()),
        });
        book.change("", |book| book.set_conditionals(a, &all))
            .unwrap();
        assert_eq!(
            lines(&mut book),
            "B2:B4 {color=#ff0000} when $C2>2\nC1:C5 {fill=#fff2cc} when C1>=AVERAGE(C$1:C$5)"
        );
        assert_eq!(marked(&book, "A"), "B3 C3 B4 C4 C5");
        book.undo();
        assert_eq!(book.text(0).unwrap(), GRID);
        assert_eq!(marked(&book, "A"), "B2 B4");
        look.set(Attribute::Size, "20");
        all[1].look = look;
        assert!(
            book.change("", |book| book.set_conditionals(a, &all))
                .is_err()
        );
        // A border is one of the looks that a condition can give.
        book.change("", |book| {
            book.set_border(a, Cells::cell(1, 1), Edge::All, "thin")
        })
        .unwrap();
        assert_eq!(marked(&book, "A"), "B2 B4");
    }

    #[test]
    fn links_go_with_their_cells_and_with_the_name_of_a_section() {
        let text = "::: grid A {rows=3 columns=3}\nA1 {link=\"https://example.org/a?b=1&c=2\"}\n\
                    B1 {link=\"#Nobody\"}\nA2 {link=\"#T\"}\n\n\
                    | one | two | https://example.org\n| three | =HYPERLINK(\"https://x.org\",\"x\") | see https://example.org\n:::\n\n\
                    ::: table T\nSite\nName {link=\"#A\"}\n\n| http://a.org | Ann\n| none | Ben\n:::\n";
        let mut book = book(text);
        assert_eq!(rewritten(&mut book), text);
        let (a, t) = (id(&book, "A"), id(&book, "T"));
        let link = |book: &Book, id, row, column| book.link(id, row, column).unwrap_or_default();
        assert_eq!(link(&book, a, 1, 1), "https://example.org/a?b=1&c=2");
        assert_eq!(link(&book, a, 1, 3), "https://example.org");
        assert_eq!(link(&book, a, 2, 2), "https://x.org");
        assert_eq!(link(&book, a, 2, 3), "");
        assert_eq!(link(&book, t, 2, 1), "http://a.org");
        assert_eq!(link(&book, t, 3, 1), "");
        assert_eq!(link(&book, t, 3, 2), "#A");
        let found: Vec<_> = book.findings().into_iter().map(|f| f.message).collect();
        assert_eq!(
            found,
            ["the link leads to `Nobody`, and there is no such section"]
        );

        book.change("", |book| book.rename_section(t, "People"))
            .unwrap();
        assert!(lines(&mut book).contains("A2 {link=\"#People\"}"));
        book.change("", |book| book.rename_section(a, "First"))
            .unwrap();
        assert!(lines(&mut book).contains("Name {link=\"#First\"}"));
        book.change("", |book| book.insert_rows(a, 1, 1)).unwrap();
        assert_eq!(link(&book, a, 3, 1), "#People");
        let cells = |text: &str| Cells::parse(text).unwrap();
        book.change("", |book| book.sort(a, cells("A2:C3"), &[(1, true)]))
            .unwrap();
        assert_eq!(link(&book, a, 2, 1), "#People");
        let clip = book.copy(a, cells("A2")).unwrap();
        book.change("", |book| {
            book.paste(a, cells("C4"), &clip, Paste::default())
        })
        .unwrap();
        assert_eq!(link(&book, a, 4, 3), "#People");
        book.change("", |book| book.move_cells(a, cells("C4"), a, (4, 1)))
            .unwrap();
        assert_eq!(
            (link(&book, a, 4, 3), link(&book, a, 4, 1)),
            ("".into(), "#People".into())
        );
        book.change("", |book| {
            book.set_input(a, 4, 1, Input::Text("new".into()))
        })
        .unwrap();
        assert_eq!(link(&book, a, 4, 1), "#People");
        book.change("", |book| book.clear(a, cells("A4"))).unwrap();
        assert_eq!(link(&book, a, 4, 1), "");
        while book.undo().is_some() {}
        assert_eq!(book.text(0).unwrap(), text);
    }
}
/// Any example says at the end which cells it is about.
fn check(text: &str, cells: &[(&str, &str)]) -> Book {
    let mut book = book(text);
    assert_eq!(book.text(0).unwrap(), text);
    for (cell, expected) in cells {
        assert_eq!(value(&book, cell), *expected, "{cell}");
    }
    assert_eq!(rewritten(&mut book), text);
    book
}

fn problems(book: &Book) -> Vec<String> {
    let found = book.findings().into_iter();
    found
        .map(|f| format!("{}: {}", f.name, f.message))
        .collect()
}

/// Totals are found by asking the same of fewer fields, so an average is of all the rows. Neither
/// other questions nor the names of the columns have them.
#[test]
fn a_report_has_totals_beside_its_answer() {
    let text = "\
::: table Sales
Region
Client
Month
Total {money=GBP}

| North | Ana | Feb | 10
| North | Ana | Jan | 20
| North | Ben | Feb | 60
| South | Cid | Feb | 5
| South | Cid | Feb | 15
:::

::: report Months
across Month
totals below right groups

select Region, Client, Month, avg(Total) as Mean
from Sales
group by Region, Client, Month
order by Region, Client desc, Month desc
:::

::: report Parts
Part {percent}
totals below

select Client, sum(Total) as Total, sum(Total) * 1.0 / sum(sum(Total)) over () as Part, sum(sum(Total)) over (order by Client) as So
from Sales
where Client in (select Client from Sales group by Client order by sum(Total) desc limit 2)
group by Client
order by Client
:::

::: report Of the parts
select count(*) as Clients, sum(Total) as Total from Parts
:::

::: grid Reads {rows=1 columns=2}
| =SUM(Parts[Total]) | =ROWS(Months[Client])
:::
";
    let mut book = book(text);
    let shown = |book: &Book, name: &str| {
        let (id, _) = book.place_of(name).unwrap();
        let (rows, columns) = book.section(id).unwrap().size();
        let row = |row| (1..=columns).map(move |column| (row, column));
        let rows = (1..=rows).map(|r| {
            let cells = row(r).map(|(row, column)| {
                let is_bold = book.look(id, row, column).has(Attribute::Bold);
                book.shown_text(id, row, column) + if is_bold { "!" } else { "" }
            });
            cells.collect::<Vec<_>>().join(" | ")
        });
        rows.collect::<Vec<_>>()
    };
    let months = [
        "Region | Client | Jan | Feb | Total",
        "North | Ben |  | 60 | 60!",
        "North | Ana | 20 | 10 | 15!",
        "North! | Total! | 20! | 35! | 30!",
        "South | Cid |  | 10 | 10!",
        "South! | Total! | ! | 10! | 10!",
        "Total! | ! | 20! | 22.5! | 22!",
    ];
    assert_eq!(rewritten(&mut book), text);
    let months_shown = shown(&book, "Months").join("\n");
    assert_eq!(
        months_shown.replace("£", "").replace(".00", ""),
        months.join("\n")
    );
    assert_eq!(
        shown(&book, "Parts"),
        [
            "Client | Total | Part | So",
            "Ana | £30.00 | 33.33% | £30.00",
            "Ben | £60.00 | 66.67% | £90.00",
            "Total! | £90.00! | 100.00%! | !",
        ]
    );
    assert_eq!(shown(&book, "Of the parts"), ["Clients | Total", "2 | 90"]);
    assert_eq!(shown(&book, "Reads"), ["90 | 5"]);
    let (id, _) = book.place_of("Parts").unwrap();
    let own = book.report_question(id).unwrap();
    assert!(own.starts_with("totals below\nselect "), "{own}");
    let without = own.replace("totals below\n", "");
    book.change("Question", |book| book.set_question(id, &without))
        .unwrap();
    assert_eq!(shown(&book, "Parts").len(), 3);
    let bad = "totals below\nselect Client, Total * 2 as Total from Sales";
    book.change("Question", |book| book.set_question(id, bad))
        .unwrap();
    let found = book.findings();
    assert!(
        found
            .iter()
            .any(|found| found.message.contains("totals need")),
        "{found:?}"
    );
    while book.undo().is_some() {}
    assert_eq!(rewritten(&mut book), text);
    assert_eq!(shown(&book, "Parts").len(), 4);
}

/// What one chooses in the panel of a report is its question, and what its columns look like stays
/// with them. The rows behind a number are found by what stands beside and above it.
#[test]
fn a_report_is_made_of_choices() {
    let text = "\
::: table Sales
Client
Day {date}
Paid {boolean}
Total {money=GBP}

| Ana | 2026-01-05 | TRUE | 10
| Ana | 2026-02-07 | FALSE | 20
| | 2026-02-09 | TRUE | 60
| Cid | 2025-12-01 | TRUE | 5
:::

::: report Due
Total {bold}
Total {fill=#c62828} when Total>50

select Client, sum(Total) as Total
from Sales
group by Client
:::
";
    let mut book = book(text);
    let id = book.place_of("Due").unwrap().0;
    let sales = book.place_of("Sales").unwrap().0;
    let first = book.first_question(sales, None, "Count").unwrap();
    let mut pivot = book.pivot(id).unwrap();
    assert_eq!(pivot.question, first);
    let of = |column: &str, part, has_blanks| Of {
        column: column.into(),
        part,
        has_blanks,
    };
    pivot.question.values[0].name = "Due".into();
    book.change("Report", |book| book.set_pivot(id, &pivot))
        .unwrap();
    pivot.question.fields[0].of.has_blanks = true;
    pivot.question.fields.push(Field {
        of: of("Day", Part::MonthOfYear, false),
        name: "Month".into(),
    });
    pivot.question.order = vec![Order::default(); 2];
    pivot.is_across = true;
    pivot.totals = Totals {
        below: true,
        right: true,
        groups: false,
    };
    book.change("Report", |book| book.set_pivot(id, &pivot))
        .unwrap();
    assert_eq!(book.pivot(id).unwrap(), pivot);
    let written = rewritten(&mut book);
    let new = "Due {bold}\nDue {fill=#c62828} when Due>50\nacross Month\ntotals below right\n\n\
               select\n  coalesce(Client, '(blank)') as Client,\n  strftime('%Y-%m', Day) as Month,\n  sum(Total) as Due\n\
               from Sales\ngroup by Client, Month\norder by Client is null, Client, Month\n";
    assert!(written.contains(new), "{written}");
    let mut behind = |row, column| {
        let question = book.behind(id, row, column)?.write();
        let answer = book.query(&question).unwrap();
        let totals = answer
            .rows
            .iter()
            .map(|row| row[3].write())
            .collect::<Vec<_>>();
        Some(totals.join(" "))
    };
    // Client, 2025-12, 2026-01, 2026-02, Total.
    let found = [
        (2, 3),
        (2, 5),
        (4, 4),
        (5, 4),
        (5, 5),
        (3, 3),
        (2, 1),
        (1, 2),
    ];
    let found = found.map(|(row, column)| behind(row, column));
    let some = |text: &str| Some(text.to_owned());
    assert_eq!(
        found,
        [
            some("10"),
            some("10 20"),
            some("60"),
            some("20 60"),
            some("10 20 60 5"),
            some(""),
            None,
            None
        ]
    );
    let values = book
        .values_to_leave("Sales", &of("Day", Part::Month, true))
        .unwrap();
    let shown: Vec<_> = values
        .iter()
        .map(|value| value.shown(Part::Month))
        .collect();
    assert_eq!(shown, ["Jan", "Feb", "Dec"]);
    pivot.question.values.push(Value {
        column: Some("Total".into()),
        sum: Sum::Sum,
        show: Show::Share,
        name: "Part".into(),
    });
    pivot.is_across = false;
    pivot.question.fields.pop();
    pivot.question.order.pop();
    book.change("Report", |book| book.set_pivot(id, &pivot))
        .unwrap();
    assert!(rewritten(&mut book).contains("Part {percent}\n"));
    book.undo();
    assert_eq!(rewritten(&mut book), written);
    book.undo();
    book.undo();
    assert_eq!(rewritten(&mut book), text);
}

#[test]
fn the_values_of_a_column_go_across() {
    let text = EXAMPLE.to_owned() + REPORTS;
    let mut book = check(
        &text,
        &[
            ("By status!A1", "Status"),
            ("By status!B1", "Alder"),
            ("By status!C1", "Birch"),
            ("By status!A2", "Open"),
            ("By status!B2", "100"),
            ("By status!C2", "480"),
            ("By status!B3", "1250"),
            ("By status!C3", ""),
            ("Shares!C3", "600"),
            ("Turned!B1", "'4000"),
            ("Turned!B2", "80"),
            ("Turned!D4", "9276"),
            ("Reads!A1", "1350"),
            ("Reads!B1", "80"),
            ("Reads!C1", "10000"),
            ("Reads!A2", "7080"),
        ],
    );
    let id = |book: &Book, name: &str| book.doc().named(name).unwrap().id;
    let by_status = id(&book, "By status");
    assert_eq!(book.shown_text(by_status, 2, 2), "100.0");
    // One of the new columns has more than the others.
    let mut look = sheet_format::Look::default();
    look.set(sheet_format::Attribute::Format, "0.00");
    look.set(sheet_format::Attribute::Bold, "yes");
    book.change("Look", |book| book.set_column_look(by_status, 3, &look))
        .unwrap();
    let new = book.text(0).unwrap();
    let line = "Alder {bold}\nBirch {bold format=\"0.00\"}\n";
    assert_eq!(new, text.replace("Alder {bold}\n", line));
    assert_eq!(book.shown_text(by_status, 2, 3), "480.00");
    book.undo();
    assert_eq!(book.text(0).unwrap(), text);
    // The names of the columns are values, and what reads one that is not there
    // any more says so.
    let payments = id(&book, "Payments");
    for row in [2, 4] {
        let input = Input::Text("Cedar".into());
        book.change("Type", |book| book.set_input(payments, row, 2, input))
            .unwrap();
    }
    assert_eq!(value(&book, "By status!B1"), "Birch");
    assert_eq!(value(&book, "By status!C3"), "1250");
    assert!(
        problems(&book).contains(
            &"Reads!A1: #ERROR! from =SUM('By status'[Alder]): `By status` has no column `Alder`"
                .into()
        ),
        "{:?}",
        problems(&book)
    );
    book.undo();
    book.undo();
    assert_eq!(value(&book, "Reads!A1"), "1350");
    // A column with another name is the same column.
    book.change("Name", |book| book.rename_column(payments, 2, "Buyer"))
        .unwrap();
    assert!(book.text(0).unwrap().contains("\nacross Buyer\n"));
    assert_eq!(value(&book, "Reads!A1"), "1350");
}

#[test]
fn what_cannot_go_across_says_why() {
    for (question, why) in [
        (
            "across Client\nselect Status, Client, Amount from Payments union all select Status, Client, 1 from Payments",
            "there are two values of `Amount` for `Alder` of `Paid`: add them up in the question, with `sum(…) as Amount` and `group by`",
        ),
        (
            "across Nope\nselect Status, Client, Amount from Payments",
            "there is no column `Nope` to go across: it has Status, Client, Amount",
        ),
        (
            "across Amount\nselect Status, Client, Amount from Payments",
            "`Amount` cannot go across, because it is the last column, which has the values: put it before them",
        ),
        (
            "across N\nwith recursive T(N) as (select 1 union all select N + 1 from T where N < 201) select N, N from T",
            "`N` has 201 values, and 200 can go across at most: ask for fewer, or without `across`",
        ),
        (
            "select 1\nacross Client",
            "a line `across …` goes above the question",
        ),
        (
            "= SUM(Payments[Amount])",
            "`= SUM(Payments[Amount])` gives one value",
        ),
        (
            "= Nope!A1:B3",
            "gives #REF!: there is no section called `Nope`",
        ),
        ("= Copy!A1:B2", "it depends on itself"),
    ] {
        let text = format!("{EXAMPLE}\n::: report Copy\n{question}\n:::\n");
        let book = book(&text);
        let report = book.doc().named("Copy").unwrap().report().unwrap().clone();
        let problem = report.problem.unwrap_or_default();
        assert!(problem.contains(why), "{question}: {problem}");
        assert!(report.columns.is_empty(), "{question}");
    }
}

#[test]
fn a_report_can_show_the_results_of_a_formula() {
    let text = "\
::: grid Plan {rows=5 columns=4}
2:2 {format=\"£#,##0\"}
B1:D1 {format=\"0\"}

| | 2025 | 2026 | 2026
| Revenue | 100 | =B2*2 | =C2*2
| Revenue | 5 | 6 | 7
| [Paid] on | 2026-01-31 | 2026-02-28 | =1/0
| | =SUM(Years[Revenue]) | =SUM('By year'[2026])
:::

::: report Years
= TRANSPOSE(Plan!A1:D4)
:::

::: report By year
= Plan!A1:C3
:::

::: report Asked
select \"Column 1\" as Year, Revenue from Years where \"(Paid) on\" is not null
:::
";
    // A cell that the reports show would be a circle.
    let text = text
        .replace("| | =SUM(Years[Revenue]) | =SUM('By year'[2026])\n", "")
        .replace("rows=5", "rows=4")
        + "\n::: grid Sums {rows=1 columns=3}\n| =SUM(Years[Revenue]) | =SUM('By year'[2026]) | =Asked!B3\n:::\n";
    let mut book = check(
        &text.replace(
            "| [Paid] on | 2026-01-31 | 2026-02-28 | =1/0",
            "| [Paid] on | 2026-01-31 | 2026-02-28",
        ),
        &[
            ("Years!A1", "Column 1"),
            ("Years!B1", "Revenue"),
            ("Years!C1", "Revenue 2"),
            ("Years!D1", "(Paid) on"),
            ("Years!A3", "2026"),
            ("Years!B4", "400"),
            ("By year!C1", "'2026"),
            ("Sums!A1", "700"),
            ("Sums!B1", "206"),
            ("Sums!C1", "200"),
        ],
    );
    let id = |book: &Book, name: &str| book.doc().named(name).unwrap().id;
    let (years, plan) = (id(&book, "Years"), id(&book, "Plan"));
    assert_eq!(book.shown_text(years, 2, 2), "£100");
    assert_eq!(book.shown_text(years, 2, 4), "2026-01-31");
    let names = book.section(years).unwrap().columns().iter();
    let names: Vec<_> = names.map(|column| column.name.as_str()).collect();
    assert_eq!(names, ["Column 1", "Revenue", "Revenue 2", "(Paid) on"]);
    // The formula goes with its cells.
    book.change("Insert", |book| {
        book.insert_columns(plan, 2, 1)?;
        book.rename_section(plan, "The plan")
    })
    .unwrap();
    let new = book.text(0).unwrap();
    assert!(new.contains("= TRANSPOSE('The plan'!A1:E4)"), "{new}");
    assert_eq!(value(&book, "Years!A2"), "");
    assert_eq!(value(&book, "Sums!A1"), "700");
    book.undo();
    assert_eq!(value(&book, "Sums!A1"), "700");
    // An error is said where it starts.
    let error = Input::Formula("1/0".into());
    book.change("Type", |book| book.set_input(plan, 4, 4, error))
        .unwrap();
    let found = problems(&book);
    assert_eq!(
        found.iter().filter(|p| p.starts_with("Years!")).count(),
        0,
        "{found:?}"
    );
    assert!(
        found.contains(&"Asked: a column of `Years` has".into())
            || found
                .iter()
                .any(|p| p.starts_with("Asked: `Years[(Paid) on]` has #DIV/0!")),
        "{found:?}"
    );
}

#[test]
fn a_report_gets_the_new_columns_of_what_it_reads() {
    let mut book = book(
        "::: grid G {rows=2 columns=2}\n| A | B\n| 1 | 2\n:::\n\n\
         ::: report Part\n= G!A1:B2\n:::\n\n::: report All\nselect * from Part\n:::\n",
    );
    let id = |book: &Book, name: &str| book.doc().named(name).unwrap().id;
    let grid = id(&book, "G");
    book.change("Insert", |book| book.insert_columns(grid, 2, 1))
        .unwrap();
    let all = id(&book, "All");
    assert_eq!(book.section(all).unwrap().size(), (2, 3));
    assert_eq!(book.shown_text(all, 2, 3), "2");
}

#[test]
fn a_chart_is_made_from_what_is_selected() {
    let mut book = book(EXAMPLE);
    let id = |name: &str| book.doc().named(name).unwrap().id;
    let cells = |text: &str| sheet_format::Cells::parse(text).unwrap();
    let (sellers, payments) = (id("Sellers"), id("Payments"));
    let mut made = |id, at: &str| match book.change("Chart", |book| {
        book.chart_of((0, 99), (id, cells(at)), "Report", None)
    }) {
        Ok(chart) => slide_format::write_thing(&chart).join("\n"),
        Err(why) => why,
    };
    assert_eq!(
        made(sellers, "A1:C4"),
        "[window Sellers!A1:C4] {show=column}"
    );
    assert_eq!(
        made(sellers, "A1:C2"),
        "[window Sellers!A1:C2] {show=column}"
    );
    assert!(made(sellers, "B2:B4").starts_with("select the numbers"));
    assert_eq!(made(payments, "A1:C4"), "[window Report] {show=line}");
    let report = "::: report Report\nselect Date, sum(Amount) as Amount\nfrom Payments\ngroup by Date\norder by Date\n:::\n";
    assert!(book.text(0).unwrap().ends_with(report));
    let report = book.doc().named("Report").unwrap().id;
    let made = book.change("Chart", |book| {
        book.chart_of((0, 99), (report, cells("A1")), "Report", None)
    });
    assert_eq!(
        slide_format::write_thing(&made.unwrap()),
        ["[window Report] {show=line}"]
    );
}

/// A timeline and a big number read what they can draw, also when a chart becomes one of them.
#[test]
fn a_chart_of_another_kind_reads_what_it_can_draw() {
    let steps = "::: table Steps\nStep\nFrom {date}\nTo {date}\n\n| Draft | 2027-01-11 | 2027-02-05\n| Signing | 2027-02-19 |\n:::\n\n";
    let grid = "::: grid Plan {rows=2 columns=3}\n| Fees | 184 | 164\n| Step | 2027-01-11 |\n:::\n";
    let mut book = book(&format!("{EXAMPLE}\n{steps}{grid}"));
    let id = |book: &Book, name: &str| book.doc().named(name).unwrap().id;
    let cells = |text: &str| sheet_format::Cells::parse(text).unwrap();
    let mut made = |name: &str, at: &str, kind| {
        let id = id(&book, name);
        let chart = book.change("Chart", |book| {
            book.chart_of((0, 99), (id, cells(at)), "Report", kind)
        });
        let written = slide_format::write_thing(&chart.unwrap()).join("\n");
        let sql = book.doc().sections().last().unwrap().report();
        let sql = sql.map(|report| report.sql.clone()).unwrap_or_default();
        while book.undo().is_some() {}
        (written, sql)
    };
    let number = Some(ChartKind::Number);
    let days = Some(ChartKind::Timeline);
    // Records with days and without numbers are a timeline by themselves.
    let own = "[window Steps] {show=timeline}";
    assert_eq!(made("Steps", "A2", None).0, own);
    assert_eq!(made("Steps", "A2", days).0, own);
    let (chart, sql) = made("Payments", "A1:C4", number);
    assert_eq!(chart, "[window Report] {show=number}");
    assert_eq!(sql, "select sum(Amount) as Amount\nfrom Payments");
    assert_eq!(
        made("Payments", "A1", days).0,
        "[window Payments] {show=timeline}"
    );
    assert_eq!(
        made("Plan", "B1", number).0,
        "[window Plan!A1:B1] {show=number}"
    );
    assert_eq!(
        made("Plan", "C1", number).0,
        "[window Plan!C1] {show=number}"
    );

    // From one kind to the other, and back with one step.
    let report = "::: report Fees\nselect Client, sum(Amount) as Fees\nfrom Payments\ngroup by Client\n:::\n";
    let chart = "[window Fees] {show=column title=Fees}\n  [series Fees[Fees]] {color=red}\n";
    let source = format!("{EXAMPLE}\n{report}\n::: chart Pictures\n{chart}:::\n");
    let mut book = self::book(&source);
    let charts = id(&book, "Pictures");
    let key = book.things(charts)[0].key;
    for (kind, expected) in [
        (
            ChartKind::Number,
            "[window Report] {show=number title=Fees}",
        ),
        (
            ChartKind::Timeline,
            "[window Payments] {show=timeline title=Fees}",
        ),
        (
            ChartKind::Bar,
            "[window Fees] {show=bar title=Fees}\n  [series Fees[Fees]] {color=red}",
        ),
    ] {
        book.change("Chart", |book| {
            let place = book.doc().place(charts).unwrap();
            let mut chart = book.thing(charts, key).unwrap();
            book.show_as(place, &mut chart, kind, "Report")?;
            book.set_thing(charts, key, chart)
        })
        .unwrap();
        let text = book.text(0).unwrap();
        assert!(text.contains(expected), "{expected}\n{text}");
        assert_eq!(
            text.contains("::: report Report"),
            kind == ChartKind::Number
        );
        assert!(book.undo().is_some());
        assert_eq!(book.text(0).unwrap(), source);
    }
}

/// A section of them says no places. Each edit changes only its own bytes.
#[test]
fn charts_stand_side_by_side() {
    let first =
        "[window Plan!A1:B3]  {show=line title=Units}\n    [series Plan!B2:B3] {color=red}\n";
    let second = "[window By month] {width=300}\n";
    let grid = "::: grid Plan {rows=3 columns=2}\n| M | T\n| a | 1\n| b | 2\n:::\n\n";
    let report = "::: report By month\n= Plan!A1:B3\n:::\n\n";
    let source = format!("{grid}{report}::: chart Sales\n{first}{second}:::\n");
    let mut book = book(&source);
    let id = |book: &Book, name: &str| book.doc().named(name).expect("there").id;
    let (plan, sales) = (id(&book, "Plan"), id(&book, "Sales"));
    assert_eq!(book.text(0).unwrap(), source);
    assert_eq!(problems(&book), Vec::<String>::new());
    let there = |book: &Book| -> Vec<String> {
        let things = book.things(sales).into_iter();
        let words = ["inset", "width", "height", "show"];
        let said = things.map(|on| words.map(|name| on.thing.attributes.get(name).unwrap().into()));
        said.map(|said: [String; 4]| said.join(" ")).collect()
    };
    assert_eq!(
        there(&book),
        ["0,0,0,0 480 288 line", "496,0,0,0 300 288 column"]
    );
    // One more has no room beside them.
    let chart = book.chart_of(
        (0, 0),
        (plan, sheet_format::Cells::parse("A1:B2").unwrap()),
        "",
        None,
    );
    let new = book
        .change("", |book| book.add_thing(sales, chart?))
        .unwrap();
    assert_eq!(there(&book)[2], "0,304,0,0 480 288 column");
    let third = "[window Plan!A1:B2] {show=column}\n";
    let with = source.replace(second, &format!("{second}{third}"));
    assert_eq!(book.text(0).unwrap(), with);
    // It goes before the first one.
    let key = book.things(sales)[0].key;
    book.change("", |book| book.move_things(sales, &[new], Some(key)))
        .unwrap();
    let moved = source.replace(first, &format!("{third}{first}"));
    assert_eq!(book.text(0).unwrap(), moved);
    // Its cells and the names go on.
    book.change("", |book| {
        book.insert_rows(plan, 1, 1)?;
        let report = id(book, "By month");
        book.rename_section(report, "Months")
    })
    .unwrap();
    let text = book.text(0).unwrap();
    for part in [
        "[window Plan!A2:B4] {show=line title=Units}\n    [series Plan!B3:B4] {color=red}",
        "[window Months] {width=300}",
    ] {
        assert!(text.contains(part), "{part}\n{text}");
    }
    for expected in [&moved, &with, &source] {
        assert!(book.undo().is_some());
        assert_eq!(book.text(0).unwrap(), *expected);
    }
    // Only its size is said of where it is.
    let mut chart = book.things(sales).remove(0);
    chart.thing.attributes.set("width", Some("600"));
    book.change("", |book| book.set_thing(sales, chart.key, chart.thing))
        .unwrap();
    let text = book.text(0).unwrap();
    assert!(
        text.contains("{show=line title=Units width=600 height=288}"),
        "{text}"
    );
    let word = book.change("", |book| {
        book.add_thing(sales, slide_format::Thing::new(slide_format::Kind::Text))
    });
    assert!(word.unwrap_err().starts_with("only charts"));
    let wrong = source.replace("{width=300}", "{width=300 at=B2 show=donut}");
    let wrong = problems(&Book::open(&[tab(&wrong)]));
    assert!(
        wrong.iter().any(|of| of.contains("`at` does nothing here")),
        "{wrong:?}"
    );
    assert!(
        wrong.iter().any(|of| of.contains("`show` must be")),
        "{wrong:?}"
    );
}

/// A total looks as the numbers it adds up. An average has other digits, and yes
/// and dates that are added up are only numbers.
#[test]
fn a_total_has_the_format_of_its_column() {
    let book = book(
        "::: table Work\nClient\nDue {number format=\"£#,##0\"}\nPaid {yesno}\nDay {date}\n\n| A | 1000 | yes | 2026-01-02\n| A | 501 | yes | 2026-01-03\n:::\n\n::: report R\nPlain {format=\"0.0\"}\n\nselect Client, sum(Due) as Due, MAX (\"Due\") as Most, avg(Due) as Mean, sum(Paid) as Paid, sum(Due)*2 as Twice, sum(Due) as Plain, max(Day) as Last from Work group by Client having sum(Due) > 1\n:::\n\n::: report Q\nselect sum(Due) as All_ from (select Client, max(Due) as Due from Work group by Client)\n:::\n\n::: report X\nacross Client\nselect Paid, Client, sum(Due) as Due from Work group by Paid, Client\n:::\n",
    );
    let shown = |cell: &str| {
        let (name, cell) = cell.split_once('!').unwrap();
        let at = sheet_format::Cells::parse(cell).unwrap();
        book.shown_text(book.doc().named(name).unwrap().id, at.row, at.column)
    };
    let row = ["B2", "C2", "D2", "E2", "F2", "G2", "H2"].map(|cell| shown(&format!("R!{cell}")));
    assert_eq!(
        row,
        [
            "£1,501",
            "£1,000",
            "750.5",
            "2",
            "3002",
            "1501.0",
            "2026-01-03"
        ]
    );
    assert_eq!(shown("Q!A2"), "£1,000");
    assert_eq!(shown("X!B2"), "£1,501");
}

#[test]
fn a_column_of_text_with_a_number_format_is_told() {
    let text = "::: table T\nCode {format=\"@\"}\nDue {format=\"£#,##0\" bold}\nDay {format=\"d mmm\"}\nTwice {format=\"0\"} = 2\n\n| 001 | 1000 | 2026-01-02\n:::\n";
    assert_eq!(
        problems(&book(text)),
        [
            "T!B1: `Due` is a column of text, although it has a format of numbers: write `Due {number bold format=\"£#,##0\"}`",
            "T!C1: `Day` is a column of text, although it has a format of dates: write `Day {date format=\"d mmm\"}`",
        ]
    );
}

#[test]
fn a_watched_place_is_followed_as_a_formula_follows_it() {
    let mut book = book(
        "::: grid Terms {rows=6 columns=3}\nname Rate = B2\n\n| Price | 5\n| Rate | 0.1\n| c | 3\n| b | 2\n| a | 1\n:::\n\n\
         ::: grid Two words {rows=2 columns=2}\nname Rate = A1\n\n| 7\n:::\n\n\
         ::: table Payments\nDay\nTotal {number}\n\n| x | 5\n| y | 4\n:::\n",
    );
    let id = |book: &Book, name: &str| book.doc().named(name).unwrap().id;
    let (terms, two, payments) = (
        id(&book, "Terms"),
        id(&book, "Two words"),
        id(&book, "Payments"),
    );
    let places = [
        "Terms!B1",
        "Terms!Rate",
        "'Two words'!Rate",
        "Terms!A3:B5",
        "Terms!B3",
        "Payments[Total]",
        "Payments",
        "Two words",
        "Payments!B2",
    ];
    let state = book.state();
    let keys = places.map(|place| book.watch(place));
    let now = |book: &Book| keys.map(|key| book.watched(key).unwrap_or_default());
    assert_eq!(now(&book), places);
    assert_eq!((book.state(), book.steps().0), (state, None));

    let mut change = |label: &str, change: &dyn Fn(&mut Book) -> crate::Result<()>| {
        book.change(label, |book| change(book)).unwrap();
        now(&book)
    };
    change("Rows", &|book| book.insert_rows(terms, 2, 1));
    change("Name", &|book| book.rename_name(terms, "Rate", "VAT"));
    change("Section", &|book| book.rename_section(two, "Three words"));
    change("Table", &|book| book.rename_section(payments, "Plan"));
    change("Column", &|book| book.rename_column(payments, 2, "Sum"));
    let cells = |text: &str| sheet_format::Cells::parse(text).unwrap();
    // The row of 3 becomes the last one.
    change("Sort", &|book| {
        book.sort(terms, cells("A4:B6"), &[(2, false)])
    });
    let sorted = [
        "Terms!B1",
        "Terms!VAT",
        "'Three words'!Rate",
        "Terms!A4:B6",
        "Terms!B6",
        "Plan[Sum]",
        "Plan",
        "Three words",
        "Plan!B2",
    ];
    assert_eq!(
        change("Records", &|book| book.sort(
            payments,
            cells("A2:B3"),
            &[(2, false)]
        )),
        sorted.map(|place| place.replace("Plan!B2", "Plan!B3"))
    );
    let moved = change("Move", &|book| {
        book.move_cells(terms, cells("B1"), two, (2, 2)).map(|_| ())
    });
    assert_eq!(moved[0], "'Three words'!B2");
    let gone = change("Delete", &|book| {
        book.delete_section(payments)?;
        book.set_name(terms, "VAT", "")?;
        book.delete_rows(terms, 6, 1)
    });
    assert_eq!(
        gone,
        [
            "'Three words'!B2",
            "",
            "'Three words'!Rate",
            "Terms!A4:B5",
            "#REF!",
            "",
            "",
            "Three words",
            ""
        ]
    );

    while book.undo().is_some() {}
    assert_eq!(now(&book), places);
    while book.redo().is_some() {}
    assert_eq!(now(&book), gone);
    for key in keys {
        book.unwatch(key);
    }
    assert_eq!(now(&book), [""; 9]);
}

/// Its places follow the cells through every edit, and what nobody changed keeps its bytes.
#[test]
fn what_lies_on_the_cells_goes_with_them() {
    let chart = "[window Sales!A1:B4]  {show=line at=D2:H9 title=\"=A1\"}\n    [series B2:B4] {color=red name=\"=Other!A1\"}\n    [series Pays[Total]]\n";
    let photo = "![Photo](assets/a.png) {at=D11 width=200 height=100}\n[line] {at=A1 to=B2}\n";
    let whole = "[window Pays] {show=table at=A12:B14}\n";
    let source = format!(
        "::: grid Sales {{rows=14 columns=8}}\n{chart}{photo}{whole}\n| M | T\n| a  | 1\n| b | 2\n| c | 3\n:::\n\n::: grid Other\n| x\n:::\n\n::: table Pays\nTotal\n\n| 1\n:::\n"
    );
    let mut book = book(&source);
    let id = |book: &Book, name: &str| book.doc().named(name).expect("there").id;
    let sales = id(&book, "Sales");
    assert_eq!(book.text(0).unwrap(), source);
    let troubles: Vec<_> = book.findings().into_iter().map(|of| of.message).collect();
    assert_eq!(troubles, Vec::<String>::new());
    // Another cell changes: the things keep their spelling.
    book.change("", |book| {
        book.set_input(sales, 2, 2, Input::Number(7., None))
    })
    .unwrap();
    assert_eq!(book.text(0).unwrap(), source.replace("| a  | 1", "| a | 7"));
    assert!(book.undo().is_some());
    assert_eq!(book.text(0).unwrap(), source);
    // Rows above and columns on the left.
    book.change("", |book| {
        book.insert_rows(sales, 1, 2)?;
        book.insert_columns(sales, 1, 1)
    })
    .unwrap();
    let text = book.text(0).unwrap();
    for part in [
        "[window B3:C6] {show=line at=E4:I11 title=\"=B3\"}\n",
        "[series C4:C6] {color=red name=\"=Other!A1\"}\n    [series Pays[Total]]\n",
        "{at=E13 width=200",
        "{at=B3 to=C4}",
    ] {
        assert!(text.contains(part), "{part}\n{text}");
    }
    assert!(book.undo().is_some());
    // The names of sections and columns.
    let (other, pays) = (id(&book, "Other"), id(&book, "Pays"));
    book.change("", |book| {
        book.rename_section(other, "My own")?;
        book.rename_section(pays, "Payments")?;
        book.rename_section(sales, "Sold")
    })
    .unwrap();
    let text = book.text(0).unwrap();
    for part in [
        "name=\"='My own'!A1\"",
        "[series Payments[Total]]",
        "[window Payments] {show=table",
    ] {
        assert!(text.contains(part), "{part}\n{text}");
    }
    assert!(book.undo().is_some());
    assert_eq!(book.text(0).unwrap(), source);
    // Without its cells it stays, and it says what is gone.
    book.change("", |book| book.delete_columns(sales, 2, 7))
        .unwrap();
    let text = book.text(0).unwrap();
    assert!(text.contains("at=B2:F9"), "{text}");
    assert!(text.contains("[series B2:B4#REF!]"), "{text}");
    assert_eq!(Book::open(&[tab(&text)]).text(0).unwrap(), text);
    assert!(book.undo().is_some());
    // Another place, another look, and away.
    let mut things = book.things(sales);
    assert_eq!(things.len(), 4);
    let mut first = things.remove(0);
    first.thing.attributes.set("at", Some("J20:L22"));
    book.change("", |book| {
        book.set_thing(sales, first.key, first.thing.clone())?;
        book.delete_things(sales, &[things[0].key])?;
        book.order_things(sales, &[things[2].key], false)
    })
    .unwrap();
    assert_eq!(book.things(sales)[1].key, first.key);
    let text = book.text(0).unwrap();
    let expected = format!("{whole}[window Sales!A1:B4] {{show=line at=J20:L22 title=\"=A1\"}}\n");
    assert!(text.contains(&expected), "{text}");
    assert!(!text.contains("a.png"));
    assert!(book.undo().is_some());
    assert_eq!(book.text(0).unwrap(), source);
    assert!(book.redo().is_some());
    assert_eq!(book.text(0).unwrap(), text);
}

#[test]
fn marks_without_a_line_are_typed() {
    use sheet_format::{Area, Cells, Emphasis, Look, read_typed};
    let text = "::: grid Lab {rows=3 columns=3}\n\
        | ==Name== | ==1,240== | H~2~O and **`x`**\n\
        | **==a==** | `=B1` | ===LEN(A1)==\n\
        | m^2^\n:::\n\n\
        ::: table T\nName\nPaid {number}\n\n\
        | ==Alder== | 5\n| Birch | ^7^\n:::\n";
    let mut book = book(text);
    assert_eq!(rewritten(&mut book), text);
    for (cell, is) in [
        ("Lab!B1", "1240"),
        ("Lab!B2", "'=B1"),
        ("Lab!C2", "4"),
        ("T!B3", "7"),
    ] {
        assert_eq!(value(&book, cell), is, "{cell}");
    }
    let id = book.doc().named("Lab").unwrap().id;
    let table = book.doc().named("T").unwrap().id;
    // Typing the same again changes nothing, and what is not typed again is gone.
    let value = |text: &str| Input::parse(text);
    for (id, row, column, typed) in [
        (id, 1, 1, "==Name=="),
        (id, 1, 2, "==1240=="),
        (id, 1, 3, "H~2~O and **`x`**"),
        (id, 2, 1, "==a=="),
        (id, 2, 2, "`=B1`"),
        (id, 2, 3, "=LEN(A1)"),
        (id, 3, 1, "m^2^"),
        (table, 2, 1, "==Alder=="),
    ] {
        assert_eq!(book.text_to_edit(id, row, column), typed);
        let has_marks = matches!(book.input(id, row, column), Input::Marked(_));
        let input = read_typed(typed, has_marks, &value);
        book.change("Type", |book| book.set_typed(id, row, column, input))
            .unwrap();
    }
    assert_eq!(rewritten(&mut book), text);
    book.change("Type", |book| {
        book.set_typed(id, 2, 1, (Input::Text("b".into()), Emphasis::NONE))
    })
    .unwrap();
    assert_eq!(book.text(0).unwrap(), text.replace("**==a==**", "**b**"));
    book.undo().unwrap();
    assert_eq!(rewritten(&mut book), text);
    // Several cells get them each, and lose them with the rest of their look.
    let area = Area::Cells(Cells::parse("A1:B3").unwrap());
    let mut look = Look::default();
    look.mark(Emphasis::HIGHLIGHT);
    book.change("Mark", |book| book.set_look(id, area, &look))
        .unwrap();
    let marked = text
        .replace("`=B1`", "==`=B1`==")
        .replace("| m^2^", "| ==m^2^==");
    assert_eq!(rewritten(&mut book), marked);
    book.change("Clear", |book| book.clear_looks(id, area))
        .unwrap();
    let cleared = text
        .replace("| ==Name== | ==1,240==", "| Name | 1240")
        .replace("| **==a==** | `=B1`", "| a | '=B1")
        .replace("m^2^", "m2");
    assert_eq!(rewritten(&mut book), cleared);
}

#[test]
fn marks_around_the_words_of_a_cell_are_its_look() {
    use sheet_format::{Area, Attribute, Cells, Look};
    let text = "::: grid Costs {rows=6 columns=3}\n1:1 {bold}\nB5 {bold}\n\n\
        | *Item* | Cost | **Note**\n\
        | **Rent** | **1,240** | Start with **Alder**, who\n\
        | **Power** | 60\n\
        | a \\*b\\* | 2\\*3\\*4\n\
        | **Total** | =SUM(B2:B3)\n\
        | __Same__ | *=B5*1*\n:::\n\n\
        ::: table T\nName\nPaid {number}\n\n\
        | **Alder** | **5**\n| Birch and *Cedar* | 7\n| **2026** | 9\n:::\n";
    let mut book = book(text);
    assert_eq!(book.text(0).unwrap(), text);
    assert_eq!(rewritten(&mut book), text);
    for (cell, is) in [
        ("Costs!B2", "1240"),
        ("Costs!B5", "1300"),
        ("Costs!B6", "1300"),
        ("Costs!B4", "2*3*4"),
        ("Costs!C2", "Start with Alder, who"),
        ("T!B2", "5"),
        ("T!A4", "'2026"),
    ] {
        assert_eq!(value(&book, cell), is, "{cell}");
    }
    let id = book.doc().named("Costs").unwrap().id;
    let table = book.doc().named("T").unwrap().id;
    let words = |book: &Book, id, row, column| book.look(id, row, column).write();
    assert_eq!(words(&book, id, 1, 1), "{bold italic}");
    assert_eq!(words(&book, table, 2, 1), "{bold}");
    assert_eq!(words(&book, table, 3, 1), "{}");
    let look = |bold: &str| {
        let mut look = Look::default();
        look.set(Attribute::Bold, bold);
        look
    };
    let area = |cells: &str| Area::Cells(Cells::parse(cells).unwrap());
    let change = |book: &mut Book, id, cells: &str, bold: &str| {
        book.change("Bold", |book| book.set_look(id, area(cells), &look(bold)))
            .unwrap();
        book.text(0).unwrap()
    };
    // One cell gets marks, and many one line, which takes the place of theirs.
    let now = change(&mut book, id, "A4", "yes");
    let one = text.replace("| a \\*b\\* |", "| **a \\*b\\*** |");
    assert_eq!(now, one);
    let now = change(&mut book, id, "A2:A4", "yes");
    let many = text
        .replace("B5 {bold}", "B5 {bold}\nA2:A4 {bold}")
        .replace("**Rent**", "Rent")
        .replace("**Power**", "Power");
    assert_eq!(now, many);
    let now = change(&mut book, id, "C2", "no");
    assert_eq!(now, many.replace("**Alder**, who", "Alder, who"));
    for step in [&many, &one, text] {
        book.undo().unwrap();
        assert_eq!(book.text(0).unwrap(), *step);
    }
    // They go along with their cells.
    book.change("Insert", |book| book.insert_rows(id, 2, 1))
        .unwrap();
    let inserted = text
        .replace("rows=6", "rows=7")
        .replace("1:1 {bold}", "1:2 {bold}")
        .replace("B5 {bold}", "B6 {bold}")
        .replace("SUM(B2:B3)", "SUM(B3:B4)")
        .replace("=B5*1", "=B6*1")
        .replace("| **Rent**", "|\n| **Rent**");
    assert_eq!(book.text(0).unwrap(), inserted);
    book.undo().unwrap();
    // A record can have them too, and the look of a column is for all of them.
    let now = change(&mut book, table, "A3:A4", "yes");
    let records = text.replace("| Birch and *Cedar* |", "| **Birch and *Cedar*** |");
    assert_eq!(now, records);
    let now = change(&mut book, table, "A2:A4", "yes");
    let column = records
        .replace("Name\n", "Name {bold}\n")
        .replace("**Alder** | **5**", "Alder | **5**")
        .replace("**Birch and *Cedar***", "Birch and *Cedar*")
        .replace("| **2026** |", "| 2026 |");
    assert_eq!(now, column);
    book.undo().unwrap();
    // What is typed again stays bold.
    book.change("Type", |book| {
        book.set_input(id, 2, 2, Input::parse("1,300"))?;
        book.set_input(table, 2, 1, Input::parse("Elm"))
    })
    .unwrap();
    let typed = records.replace("**1,240**", "**1,300**");
    assert_eq!(
        book.text(0).unwrap(),
        typed.replace("**Alder** | **5**", "**Elm** | **5**")
    );
}

#[test]
fn locked_cells_stay_as_they_are() {
    let text = "::: grid Plan {rows=4 columns=3}\nB {lock}\nB3 {lock=no}\n\n| 1 | =A1*2 | 3\n| 2 | =A2*2\n| 3 | 5\n:::\n";
    let tab = TabFile {
        file: "a.fsheet".into(),
        name: "a".into(),
        text: text.into(),
        ..TabFile::default()
    };
    let mut book = Book::open(&[tab]);
    let id = book.doc().named("Plan").unwrap().id;
    let cells = |text: &str| match Area::parse(text) {
        Some(Area::Cells(cells)) => cells,
        _ => panic!("{text}"),
    };
    let one = || Input::Number(1., None);
    let refused = |book: &mut Book, change: &dyn Fn(&mut Book) -> crate::Result<()>| {
        let error = book.change("Try", |book| change(book)).unwrap_err();
        assert!(error.contains("is locked"), "{error}");
        assert_eq!(book.files().unwrap()[0].text, text);
    };
    refused(&mut book, &|book| book.set_input(id, 1, 2, one()));
    refused(&mut book, &|book| book.clear(id, cells("A1:C2")));
    refused(&mut book, &|book| {
        book.fill(id, cells("A1:A1"), cells("A1:B1"), Filling::Usual)
    });
    refused(&mut book, &|book| book.delete_rows(id, 2, 1));
    refused(&mut book, &|book| book.delete_columns(id, 2, 1));
    refused(&mut book, &|book| {
        book.sort(id, cells("A1:B3"), &[(1, true)])
    });
    refused(&mut book, &|book| {
        book.move_cells(id, cells("A1:A2"), id, (1, 2)).map(|_| ())
    });
    refused(&mut book, &|book| {
        let clip = book.copy(id, cells("A1:A1"))?;
        let to = cells("B2:B2");
        book.paste(id, to, &clip, crate::What::Values.into())
            .map(|_| ())
    });
    // The rest changes, a copy is free, and rows between take the lock with them.
    book.change("Edit", |book| {
        book.set_input(id, 3, 2, one())?;
        book.fill(id, cells("B1:B1"), cells("B1:C1"), Filling::Usual)?;
        book.set_input(id, 1, 3, one())?;
        book.insert_rows(id, 2, 1)
    })
    .unwrap();
    refused_at(&mut book, id, 3, 2);
    book.change("Unlock", |book| {
        let mut look = Look::default();
        look.set(Attribute::Lock, "no");
        book.set_look(id, Area::Cells(cells("B3:B3")), &look)?;
        book.set_input(id, 3, 2, one())
    })
    .unwrap();
}

fn refused_at(book: &mut Book, id: Id, row: u32, column: u32) {
    let done = book.change("Try", |book| book.set_input(id, row, column, Input::Empty));
    assert!(done.is_err());
}

#[test]
fn numbers_look_as_the_folio_says_and_an_assistant_reads_them_plain() {
    let mut book = book(
        "::: table Work\nDue {number format=\"#,##0.00 €\"}\nFree {number}\nDay {date}\n\n| 1234.5 | 0.25 | 2026-01-02\n:::\n",
    );
    let id = book.doc().sections().next().unwrap().id;
    let row = |book: &Book| [1, 2, 3].map(|column| book.shown_text(id, 2, column));
    assert_eq!(row(&book), ["1,234.50 €", "0.25", "2026-01-02"]);
    let (saved, mut documents) = (book.files().unwrap(), book.documents().clone());
    documents.fields.set("language", "es-ES").unwrap();
    book.set_documents(documents);
    assert_eq!(row(&book), ["1.234,50 €", "0,25", "02/01/2026"]);
    let plain = book.shown_with(id, 2, 1, folio_format::NumberFormat::ENGLISH);
    assert_eq!(plain.text, "1,234.50 €");
    assert_eq!(book.files().unwrap(), saved);
}

/// The type of a cell is one of its own, a format wins over the one that it brings, and the
/// language only changes how it shows.
#[test]
fn cells_and_columns_have_the_same_types() {
    let grid = "::: grid Work\nA {yesno}\nB1 {money=EUR}\nB2 {percent}\nB3 {date}\nB4 {time}\nB5 {money=EUR format=\"0.0\"}\nA4 {yesno=box}\nB6 {number}\n\n| Paid? | 1250.5\n| TRUE | 7.50%\n| no | 2026-01-02\n| =1>2 | 14:30\n| TRUE | 2\n| maybe | 1,250\n:::\n";
    let table = "::: table Same\nPaid {yesno=box}\nPrice {money=EUR total=sum}\nRate {percent}\nAt {time}\n\n| yes | 1250.5 | 7.5% | 14:30\n| no | | | |\n| | 0 | | |\n:::\n";
    let mut book = book(&format!("{grid}\n{table}"));
    let mut ids = book.doc().sections().map(|section| section.id);
    let [work, same] = [ids.next().unwrap(), ids.next().unwrap()];
    drop(ids);
    let column = |book: &Book, id, column, rows: u32| -> Vec<String> {
        (1..=rows)
            .map(|row| book.shown_text(id, row, column))
            .collect()
    };
    let second = |book: &Book| column(book, work, 2, 6);
    assert_eq!(
        column(&book, work, 1, 6),
        ["Paid?", "Yes", "No", "No", "Yes", "maybe"]
    );
    assert_eq!(
        second(&book),
        ["€1,250.50", "7.50%", "2026-01-02", "14:30", "2.0", "1,250"]
    );
    assert_eq!(book.shown(work, 4, 1).is_ticked, Some(false));
    assert_eq!(book.shown(work, 2, 1).is_ticked, None);
    let row = |book: &Book| [1, 2, 3, 4].map(|column| book.shown_text(same, 2, column));
    assert_eq!(row(&book), ["Yes", "€1,250.50", "7.50%", "14:30"]);
    assert_eq!(book.shown(same, 2, 1).is_ticked, Some(true));
    assert_eq!(book.shown(same, 4, 1).is_ticked, Some(false));
    assert_eq!(
        book.column_total(same, 2, &Default::default(), book.numbers())
            .unwrap()
            .1,
        "€1,250.50"
    );
    let findings = book.findings();
    let found: Vec<_> = findings.iter().map(|f| &*f.message).collect();
    assert_eq!(
        found,
        ["`maybe` does not fit `{yesno}`, which takes yes or no"]
    );

    let saved = book.text(0).unwrap();
    let mut documents = book.documents().clone();
    documents.fields.set("language", "es-ES").unwrap();
    book.set_documents(documents);
    assert_eq!(
        column(&book, work, 1, 6),
        ["Paid?", "Sí", "No", "No", "Sí", "maybe"]
    );
    assert_eq!(
        second(&book),
        ["1.250,50 €", "7,50%", "02/01/2026", "14:30", "2,0", "1.250"]
    );
    assert_eq!(row(&book), ["Sí", "1.250,50 €", "7,50%", "14:30"]);
    let of_files = folio_format::NumberFormat::ENGLISH;
    assert_eq!(book.shown_with(work, 3, 2, of_files).text, "2026-01-02");
    assert_eq!(book.shown_with(same, 2, 2, of_files).text, "€1,250.50");
    assert_eq!(book.text(0).unwrap(), saved);
    for line in [
        "| Paid? | 1250.5",
        "| TRUE | 7.50%",
        "| no | 2026-01-02",
        "| yes | 1250.5 | 7.5% | 14:30",
    ] {
        assert!(saved.contains(line), "{line}: {saved}");
    }

    // Words become answers, another type takes the place of the one that is there, and all of it
    // can be undone.
    let mut look = Look::default();
    look.set_kind(sheet_format::Kind::YesNo);
    book.change("Type", |book| {
        book.set_input(work, 1, 4, Input::Text("sí".into()))?;
        book.set_look(work, Area::parse("B6:D6").unwrap(), &look)?;
        book.set_look(work, Area::parse("D1").unwrap(), &look)
    })
    .unwrap();
    assert_eq!(book.value(work, 1, 4), Input::Boolean(true));
    let text = book.text(0).unwrap();
    assert!(text.contains("B6:D6 {yesno}"), "{text}");
    assert!(text.contains("| Paid? | 1250.5 | | TRUE"), "{text}");
    book.undo();
    assert_eq!(book.text(0).unwrap(), saved);
    assert_eq!(second(&book)[0], "1.250,50 €");
}
#[test]
fn a_new_row_in_a_filled_formula_looks_as_its_column() {
    let mut book = book(
        "::: grid Shares\nB {format=\"£#,##0.00\"}\n\nB2:B3 = A2*2\n\n| Number | Value\n| 60\n| 40\n:::\n",
    );
    let id = book.doc().sections().next().unwrap().id;
    book.change("Insert", |book| book.insert_rows(id, 3, 1))
        .unwrap();
    assert_eq!(book.shown_text(id, 3, 2), "£0.00");
    let text = book.text(0).unwrap();
    assert!(!text.contains("none"), "{text}");
}

/// A formula names a field as a document does, and one that comes from a cell is that cell.
#[test]
fn formulas_use_the_fields_of_the_folio() {
    let grid = "::: grid Deal {rows=8 columns=2}\nB1 {money=EUR}\n\n| Price | 1000.004\n| Fee | =price.total*10%\n| Later | =price.start+30\n| Full | =price.full+B1\n| Name | =\"For \"&price.client\n| None | =price.nothing*2\n| Same | =price.total\n| Wrong | =price.totl\n:::\n";
    let table = "::: table Parts\nShare {percent}\nAmount {money=EUR} = price.total * Share\n\n| 25%\n| 75%\n:::\n";
    let fields = |rest: &str| {
        let text = format!(
            r#"{{"total":{{"type":"money","currency":"EUR","from":"Deal!B1","value":"1.00"}},"full":{{"type":"money","currency":"EUR","formula":"round(price.total * 1.21, 1) + price.extra"}},"extra":{{"type":"money","currency":"EUR","value":"2.50"}},"start":{{"type":"date","value":"2026-01-05"}},"client":"Alder \"A\" Ltd","nothing":{{"type":"money","currency":"EUR"}}{rest}}}"#
        );
        folio_format::Fields::from_entries([("fields/price.json", text.as_bytes())]).unwrap()
    };
    let text = format!("{grid}\n{table}");
    let mut book = book(&text);
    let deal = book.doc().sections().next().unwrap().id;
    let parts = book.doc().sections().nth(1).unwrap().id;
    let shown =
        |book: &Book| -> Vec<String> { (1..=8).map(|row| book.shown_text(deal, row, 2)).collect() };
    let give = |book: &mut Book, fields| {
        let documents = sheet_format::Documents {
            fields,
            ..book.documents().clone()
        };
        book.set_documents(documents);
    };
    give(&mut book, fields(""));
    // Money is rounded once, as it goes into the field.
    assert_eq!(
        shown(&book),
        [
            "€1,000.00",
            "100",
            "46057",
            "2212.504",
            "For Alder \"A\" Ltd",
            "0",
            "1000",
            "#NAME?"
        ]
    );
    assert_eq!(book.value(deal, 7, 2), Input::Number(1000., None));
    assert_eq!(book.shown_text(parts, 3, 2), "€750.00");
    assert_eq!(book.text(0).unwrap(), text);
    let messages = |book: &Book| -> Vec<String> {
        let found = book.findings().into_iter();
        found.map(|finding| finding.message).collect()
    };
    assert_eq!(
        messages(&book),
        ["#NAME? from =price.totl: there is no field `price.totl`"]
    );
    // One that is typed shows what it is calculated from: money is money.
    book.change("", |book| {
        for (row, formula) in [
            (2, "=price.total*10%"),
            (3, "=price.start+30"),
            (4, "=price.full+B1"),
        ] {
            book.set_input(deal, row, 2, Input::parse(formula))?;
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(shown(&book)[1..4], ["€100.00", "2026-02-04", "€2,212.50"]);
    let text = text.replace(
        "B1 {money=EUR}",
        "B1:B2 {money=EUR}\nB3 {date}\nB4 {money=EUR}",
    );
    assert_eq!(book.text(0).unwrap(), text);

    // One calculation: what a cell has goes through the fields to other cells, also undone.
    let set = |book: &mut Book, row: u32, value: &str| {
        let input = Input::parse(value);
        book.change("", |book| book.set_input(deal, row, 2, input))
            .unwrap();
    };
    set(&mut book, 1, "2000");
    assert_eq!(shown(&book)[1..4], ["€200.00", "2026-02-04", "€4,422.50"]);
    give(&mut book, fields(r#","more":"1""#));
    book.undo();
    assert_eq!(shown(&book)[1], "€100.00");
    book.redo();
    assert_eq!(shown(&book)[1], "€200.00");

    // Its cell moves with the name that the field has for it.
    set(&mut book, 1, "=price.full");
    assert_eq!(shown(&book)[0], "#CIRC!");
    let circle = "these need each other: Deal!B1 → price.full → price.total → Deal!B1";
    assert!(
        messages(&book).contains(&circle.to_owned()),
        "{:?}",
        messages(&book)
    );
    book.undo();

    let uses = book.uses_of_fields();
    let found: Vec<_> = uses.iter().map(|of| (&*of.names[0], &*of.place)).collect();
    assert_eq!(found[0], ("price.total", "Deal!B2"));
    assert_eq!(found[7], ("price.total", "Parts[Amount]"));
    let renamed = |name: &str| (name == "price.total").then(|| "terms.price".to_owned());
    book.change("Rename", |book| book.rename_fields(renamed))
        .unwrap();
    let new = book.text(0).unwrap();
    assert_eq!(
        new,
        text.replace("1000.004", "2000")
            .replace("price.total*", "terms.price*")
            .replace("price.total * ", "terms.price*")
            .replace("=price.total\n", "=terms.price\n")
    );
    book.undo();
    assert_eq!(book.text(0).unwrap(), text.replace("1000.004", "2000"));
}

/// A calculation of the fields, or a name of a grid that stands for a `LAMBDA`, is a function.
#[test]
fn formulas_use_calculations_with_what_they_are_given() {
    let text = "::: grid Late {rows=9 columns=2}\nname Double = LAMBDA(x, x*2)\nname Endless = LAMBDA(x, Endless(x)+1)\nB3 {money=EUR}\n\n| Days | 30\n| Penalty | =price.penalty(B1, price.total)\n| Base | 1000\n| Twice | =Double(price.penalty(10, B3)) + 1\n| Capped | =price.capped(1000)\n| Deep | =LET(f, LAMBDA(g, g(g)), f(f))\n| Endless | =Endless(1)\n| None | =price.none(1)\n| Wrong | =price.penalty(1)\n:::\n";
    let json = r#"{"total":{"type":"money","currency":"EUR","value":"750000.00"},"rate":{"type":"percent","value":"0.001"},"base":{"type":"money","currency":"EUR","from":"Late!B3"},
        "penalty":{"type":"money","currency":"EUR","inputs":{"days":"number","q1":"money"},"formula":"days * q1 * price.rate"},
        "capped":{"type":"money","currency":"EUR","inputs":{"days":"number"},"formula":"min(price.penalty(days, price.base), price.base / 3)"}}"#;
    let mut book = book(text);
    let id = book.doc().sections().next().unwrap().id;
    let documents = sheet_format::Documents {
        fields: folio_format::Fields::from_entries([("fields/price.json", json.as_bytes())])
            .unwrap(),
        ..book.documents().clone()
    };
    book.set_documents(documents);
    let shown =
        |book: &Book| -> Vec<String> { (2..=9).map(|row| book.shown_text(id, row, 2)).collect() };
    assert_eq!(
        shown(&book),
        [
            "22500",
            "€1,000.00",
            "21",
            "333.33",
            "#NUM!",
            "#CIRC!",
            "#NAME?",
            "#VALUE!"
        ]
    );
    assert_eq!(book.text(0).unwrap(), text);
    let messages: Vec<String> = book.findings().into_iter().map(|f| f.message).collect();
    let says = |words: &str| messages.iter().any(|message| message.contains(words));
    assert!(says("there is no field `price.none`"), "{messages:?}");

    // What it calculates with is another, also through its cell and undone.
    book.change("", |book| book.set_input(id, 3, 2, Input::parse("3000")))
        .unwrap();
    assert_eq!(shown(&book)[3], "1000");
    book.undo();
    assert_eq!(shown(&book)[3], "333.33");
    // One that is typed shows what it is.
    book.change("", |book| {
        let formula = Input::parse("=price.penalty(B1, price.total)");
        book.set_input(id, 2, 2, formula)
    })
    .unwrap();
    assert_eq!(shown(&book)[0], "€22,500.00");
    let uses = book.uses_of_fields();
    assert_eq!(uses[0].names, ["price.penalty", "price.total"]);
    book.change("Rename", |book| {
        book.rename_fields(|name| (name == "price.penalty").then(|| "terms.late".to_owned()))
    })
    .unwrap();
    assert!(
        book.text(0)
            .unwrap()
            .contains("=Double(terms.late(10,B3))+1")
    );
}

const RELATED: &str = "::: table Clients\nName {key}\nEmail\n\n\
    | Alder | ana@example.org\n| Birch | ben@example.org\n:::\n\n\
    ::: table Payments\nDate {date}\nClient {in=Clients}\nAmount {number}\n\n\
    | 2026-11-03 | Alder | 100\n| 2026-11-04 | birch | 200\n| 2026-11-05 | Alder | 300\n:::\n";

#[test]
fn tables_name_the_records_of_others() {
    let says = |book: &Book| -> Vec<String> {
        let findings = book.findings().into_iter();
        findings
            .filter(|finding| finding.trouble.is_wrong())
            .map(|finding| format!("{}: {}", finding.name, finding.message))
            .collect()
    };
    let id = |book: &Book, name: &str| book.doc().named(name).unwrap().id;
    let mut book = book(RELATED);
    assert_eq!(rewritten(&mut book), RELATED);
    assert_eq!(says(&book), Vec::<String>::new());
    let (clients, payments) = (id(&book, "Clients"), id(&book, "Payments"));
    assert_eq!(book.choices(payments, 2, 2).unwrap(), ["Alder", "Birch"]);
    assert_eq!(book.record_of(payments, 3, 2), Some((clients, 3, 1)));

    // Another name in the table alone is kept, and said.
    let text = |text: &str| Input::Text(text.into());
    book.change("Type", |book| {
        book.set_input(clients, 2, 1, text("Alder Ltd"))
    })
    .unwrap();
    assert_eq!(
        says(&book),
        ["Payments!B2: `Alder` is not in `Clients`, and 1 more"]
    );
    let uses = book.uses_of_gone(clients, &[text("Alder")]);
    assert_eq!(uses.len(), 1);
    assert_eq!(
        (uses[0].place.as_str(), &uses[0].rows[..]),
        ("Payments[Client]", &[2, 4][..])
    );
    book.undo();
    assert_eq!(book.text(0).unwrap(), RELATED);

    // Or everywhere at once.
    book.change("Rename", |book| {
        book.rename_record(clients, 2, text("Alder Ltd"))?;
        book.rename_section(clients, "All clients")
    })
    .unwrap();
    let after = book.text(0).unwrap();
    assert_eq!(says(&book), Vec::<String>::new());
    assert_eq!(
        after,
        RELATED
            .replace("Alder", "Alder Ltd")
            .replace("table Clients", "table All clients")
            .replace("{in=Clients}", "{in=\"All clients\"}")
    );
    book.undo();
    assert_eq!(book.text(0).unwrap(), RELATED);
    book.redo();
    assert_eq!(book.text(0).unwrap(), after);

    let wrong = RELATED
        .replace("| Birch | ben", "| ALDER | ben")
        .replace("Email\n\n", "Email\n\n| | none@example.org\n");
    assert_eq!(
        says(&self::book(&wrong)),
        [
            "Clients!A2: a record has no `Name`, which names it",
            "Clients!A4: `Alder` names 2 records of `Clients`, and it must name only one",
            "Payments!B3: `birch` is not in `Clients`",
        ]
    );
    let without = RELATED.replace("Name {key}", "Name");
    let gone = RELATED.replace("{in=Clients}", "{in=Buyers}");
    assert!(says(&self::book(&without))[0].contains("no column of `Clients` names its records"));
    assert!(says(&self::book(&gone))[0].contains("there is no table `Buyers`"));
}

/// Whether typing this in a cell calculates. A debug build also compares what
/// was not calculated with what a calculation gives.
fn calculates(text: &str, name: &str, input: &str) -> bool {
    let mut book = book(text);
    let (section, cell) = name.rsplit_once('!').expect("a section");
    let id = book.doc().named(section).expect("the section").id;
    let cell = sheet_format::Cells::parse(cell).expect("a cell");
    book.moment = Some(crate::Moment {
        seconds: 7,
        zone: "UTC".into(),
        seed: 7,
    });
    let input = Input::parse(input);
    book.change("Type", |book| {
        book.set_input(id, cell.row, cell.column, input)
    })
    .expect("it can be typed");
    book.calculated == 7
}

#[test]
fn what_no_formula_reads_calculates_nothing() {
    let grid = |lines: &str| format!("::: grid A {{rows=9 columns=6}}\n{lines}\n:::\n");
    let sums = grid("| 1 | =A1*2 | =SUM(A1:A3)\n| 2\n| 3 | =SUMIF(A1:A2,1,D1)");
    for (cell, input) in [
        ("A!E5", "a note"),
        ("A!B9", "5"),
        // A date also gives the cell a format, and this one makes it larger.
        ("A!E5", "2026-12-29"),
        ("A!Z40", "far away"),
        ("A!A4", "4"),
        ("A!D3", "4"),
    ] {
        assert!(!calculates(&sums, cell, input), "{cell}");
    }
    for (cell, input) in [
        ("A!A1", "5"),
        // In the middle of a range, and where `SUMIF` goes beyond what it says
        ("A!A2", ""),
        ("A!D2", "4"),
        ("A!B1", "5"),
        ("A!E5", "=1+1"),
    ] {
        assert!(calculates(&sums, cell, input), "{cell}");
    }

    // Whatever cannot be known before it is calculated
    for formula in [
        "INDIRECT(\"E\"&5)",
        "SUM(OFFSET(A1,4,4))",
        "SUM(A1:INDEX(A1:E9,5,5))",
        "RAND()",
        "NOW()",
        "SUM(E:E)",
        "SUM(5:5)",
    ] {
        let text = grid(&format!("| 1 | ={formula}"));
        assert!(calculates(&text, "A!E5", "3"), "{formula}");
    }

    // In the way of a list, beside it, and where one has no place
    let list = grid("| =SEQUENCE(3)");
    assert!(!calculates(&list, "A!A5", "x"));
    assert!(calculates(&list, "A!A2", "x"));
    let blocked = grid("| =SEQUENCE(3)\n|\n| x");
    assert!(calculates(&blocked, "A!A3", ""));

    // By a name, by a sensitivity table, by looks
    let name = "name Rate = E5\n\n| =Rate*2";
    assert!(calculates(&grid(name), "A!E5", "3"));
    let vary = "vary B2:C3 {across=E1 down=E2}\n\n| =E1+E2 | 1 | 2\n| 3\n| 4";
    assert!(calculates(&grid(vary), "A!B1", "5"));
    assert!(calculates(&grid(vary), "A!A3", "5"));
    assert!(!calculates(&grid(vary), "A!F9", "5"));
    let look = "A1:A3 {bold} when $D1>1\n\n| 1";
    assert!(calculates(&grid(look), "A!D3", "5"));
    assert!(!calculates(&grid(look), "A!D4", "5"));
    let scale = "B1:B3 {scale=\"#ff0000 #00ff00\"}\n\n| 1 | 2\n|| 3";
    assert!(calculates(&grid(scale), "A!B3", "5"));
    assert!(!calculates(&grid(scale), "A!C3", "5"));

    // The columns of a table, by a formula and by a question
    let table = "::: table Costs\nName\nNote\nAmount {number}\n\n| a | b | 1\n:::\n";
    let total = format!("{table}\n::: grid A {{rows=1 columns=1}}\n| =SUM(Costs[Amount])\n:::\n");
    assert!(!calculates(&total, "Costs!B2", "c"));
    assert!(calculates(&total, "Costs!C2", "2"));
    assert!(calculates(&total, "Costs!C3", "2"));
    let asked = format!("{table}\n::: report R\nselect Note from Costs\n:::\n");
    assert!(calculates(&asked, "Costs!B2", "c"));
}

#[test]
fn buttons_choose_what_the_reports_of_their_sheet_read() {
    let text = "\
::: buttons Which
Sales[Status] = \"Open\", \"\"
Sales[Day] by year
:::

::: table Sales
Client
Day {date}
Status
Total {number}

| Ana | 2025-01-05 | Open | 10
| Ben | 2026-02-07 | Paid | 20
| Ana | 2026-02-09 | | 5
| Ben | 2026-03-01 | Open | 7
:::

::: report By client
totals below

select Client, sum(Total) as Due, sum(Total) * 1.0 / sum(sum(Total)) over () as Share
from Sales
group by Client
:::

::: report Total of these
select sum(Due) as Due from \"By client\"
:::
";
    let mut book = book(text);
    let shown = |book: &Book, name: &str| {
        let section = book.doc().named(name).unwrap();
        let (rows, columns) = section.size();
        let row = |row| {
            let cells = (1..=columns).map(|column| book.shown_text(section.id, row, column));
            cells.collect::<Vec<_>>().join(" ")
        };
        (2..=rows).map(row).collect::<Vec<_>>().join(", ")
    };
    assert_eq!(book.findings(), []);
    let wanted = "Ana 15 0.681818182, Ben 7 0.318181818, Total 22 1";
    assert_eq!(shown(&book, "By client"), wanted);
    assert_eq!(shown(&book, "Total of these"), "22");

    let which = book.doc().named("Which").unwrap().id;
    let mut columns = book.section(which).unwrap().buttons().to_vec();
    let years = [2025.0, 2026.0].map(|year| Input::Number(year, None));
    assert_eq!(book.button_values(&columns[1]).unwrap(), years);
    let text_of = |text: &str| Input::Text(text.into());
    let states = [text_of("Open"), text_of("Paid"), Input::Empty];
    assert_eq!(book.button_values(&columns[0]).unwrap(), states);
    columns[1].on = vec![years[1].clone()];
    let was = book.files().unwrap().remove(0).text;
    book.change("filter", |book| book.set_buttons(which, columns.clone()))
        .unwrap();
    assert_eq!(
        shown(&book, "By client"),
        "Ana 5 0.416666667, Ben 7 0.583333333, Total 12 1"
    );
    let now = text.replace("by year", "by year = 2026");
    assert_eq!(book.files().unwrap().remove(0).text, now);
    // The table has all of its records, and so has what is on another sheet.
    assert_eq!(
        book.query("select count(*) from Sales").unwrap().rows[0][0],
        Input::Number(4.0, None)
    );

    // The names follow, and a value that is gone can still be let go.
    let sales = book.doc().named("Sales").unwrap().id;
    book.change("names", |book| {
        book.rename_section(sales, "All sales")?;
        book.rename_column(sales, 3, "State")
    })
    .unwrap();
    let line = "All sales[State] = \"Open\", \"\"\nAll sales[Day] by year = 2026\n";
    assert!(book.files().unwrap().remove(0).text.contains(line));
    assert_eq!(
        shown(&book, "By client"),
        "Ana 5 0.416666667, Ben 7 0.583333333, Total 12 1"
    );
    columns = book.section(which).unwrap().buttons().to_vec();
    columns[0].on = vec![text_of("Gone")];
    assert_eq!(
        book.button_values(&columns[0]).unwrap().last(),
        Some(&text_of("Gone"))
    );
    for _ in 0..2 {
        assert!(book.undo().is_some());
    }
    assert_eq!(book.files().unwrap().remove(0).text, was);

    book.change("gone", |book| book.delete_section(sales))
        .unwrap();
    let findings = book.findings();
    let message = "`Sales[Status]`: there is no section `Sales`";
    assert!(
        findings.iter().any(|finding| finding.message == message),
        "{findings:?}"
    );
}

/// A folded group is said by what it is of, so it stays folded when the rows change.
#[test]
fn groups_of_a_report_fold() {
    let mut book = book(
        "::: table Sales
Year
Client
Month
Total

| 2025 | Alder | Jan | 10
| 2025 | Alder | Feb | 20
| 2025 | Yes | Jan | 5
| 2026 | Alder | Jan | 7
:::

::: report By year
totals below groups

select Year, Client, Month, sum(Total) as Sum
from Sales
group by Year, Client, Month
:::
",
    );
    let id = book.place_of("By year").unwrap().0;
    // Each row with its level, and whether it is seen.
    let lines = |book: &Book| {
        let lines = book.row_lines(id).into_iter();
        let lines = lines.map(|l| (l.first, l.last, l.level, l.hidden));
        lines.collect::<Vec<_>>()
    };
    let rows = |last: u32| Area::Rows { first: 2, last };
    let open = [
        (2, 3, 2, false),
        (4, 4, 1, false),
        (5, 5, 2, false),
        (6, 6, 1, false),
        (8, 8, 2, false),
        (9, 9, 1, false),
    ];
    assert_eq!(lines(&book), open);
    let before = book.text(0).unwrap();
    let fold = |book: &mut Book, last: u32, folded: bool| {
        book.change("Fold", |book| book.fold(id, rows(last), folded))
            .unwrap();
    };
    fold(&mut book, 3, true);
    fold(&mut book, 9, true);
    let text = book.text(0).unwrap();
    let folded = "totals below groups\nfolded | 2025 | Alder\nfolded | 2026\n\nselect";
    assert_eq!(
        text,
        before.replace("totals below groups\n\nselect", folded)
    );
    let hidden = |book: &Book| {
        let lines = lines(book).into_iter().filter(|line| line.3);
        lines.map(|line| (line.0, line.1)).collect::<Vec<_>>()
    };
    assert_eq!(hidden(&book), [(2, 3), (8, 8), (9, 9)]);
    // One step back, and forward again.
    book.undo().unwrap();
    assert_eq!(hidden(&book), [(2, 3)]);
    book.redo().unwrap();
    assert_eq!(book.text(0).unwrap(), text);
    // The same after opening the file, and when there is one more row.
    let mut again = self::book(&text);
    assert_eq!(rewritten(&mut again), text);
    assert_eq!(hidden(&again), hidden(&book));
    let more = text.replace("| Feb | 20", "| Feb | 20\n| 2025 | Alder | Mar | 1");
    assert_eq!(hidden(&self::book(&more)), [(2, 4), (9, 9), (10, 10)]);
    // The total of everything is not one of a group.
    fold(&mut book, 10, true);
    assert_eq!(book.text(0).unwrap(), text);
    // Other values, with the same groups, leave them as they are. Other groups do not.
    let question = book.report_question(id).unwrap();
    let mut ask = |question: &str| {
        book.change("Question", |book| book.set_question(id, question))
            .unwrap();
        book.text(0).unwrap()
    };
    let other = ask(&question.replace("sum(Total)", "max(Total)"));
    assert!(other.contains(folded));
    let other = ask(&question.replace("Year, Client", "Client, Year"));
    assert!(!other.contains("folded"));
    fold(&mut book, 3, true);
    fold(&mut book, 3, false);
    // A date is as one writes it.
    let days = text.replace("2025 | Alder", "2025-03-01 | Alder");
    let mut days = self::book(&days);
    fold(&mut days, 7, true);
    assert!(days.text(0).unwrap().contains("\nfolded | 2025-03-01\n"));
    assert!(!book.text(0).unwrap().contains("folded"));
}
