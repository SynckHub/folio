//! A workbook with everything there is, to Excel and back.

use std::io::{Cursor, Read as _, Write as _};

use sheet_core::Book;
use sheet_excel::{Loss, export, import};
use sheet_format::{Anchor, Cells, Comment, Input, Package, TabFile, Thread};

const MODEL: &str = "\
::: text About
# A loan

What the bank receives.
:::

::: grid Terms {rows=6 columns=3 freeze=B2 lines=no}
A {width=180}
C {hidden}
1:1 {bold fill=#f0f4fa}
5:6 {level=1 folded}
A2 {link=\"https://example.com/?a=1&b=2\"}
B2 {format=\"£#,##0\"}
A3 {link=\"#By client\"}
B3 {format=\"0.0%\"}
A4 {turn=-90}
A5 {turn=60}
A6:B6 {merge}
B4 {choice=\"Base, Upside\"}
B2:B4 {scale=\"#f8696b 0 #ffeb84 30% #63be7b\"}
A1:C6 {bold=no color=#9c0006} when AND($B1>Rate,$A1<>\"Case\")
B2:B3 {bottom=medium format=\"0.00\"} when B2=MAX(B$2:B$3)

name Loan = B2
name Rate = B3
print A1:B4 {fit=width paper=landscape break=\"3 B\"}

| Input | Value | Note
| Loan | 100000
| Rate | 0.05
| Case | Base
| Start | 2026-11-03
| Signed by both
:::

::: grid Schedule {rows=4 columns=5}
loop D2:D4

B2:B4 = E1
C2:C4 = 20000
D2:D4 = AVERAGE(B2,E2)*Rate
E2:E4 = B2-C2+D2

| Year | Opening | Paid | Interest | Closing
| 1 | =Loan
| 2
| 3
:::

::: grid Sensitivity {rows=3 columns=5}
vary B2:C3 {across=E1 down=E2}

| =E1*E2 | 1 | 2 | | 10
| 3 | | | | 20
| 4
:::
";

const WORDS: &str = "\
::: grid Words {rows=4 columns=3}
1:1 {bold}

| Item | *Cost* | Note
| **Rent** | __1240__ | Start with **Alder**, *who* knows
| Power | =B2/2 | ***Both** of them*
| Sum | ~~=SUM(B2:B3)~~ | 2\\*3\\*4
:::
";

const DATA: &str = "\
::: table Payments
Date {date}
Client {choice=\"=Clients[Name]\"}
Unit price {money=GBP total=average}
Units {number total=sum}
Total {format=\"£#,##0.00\" scale=\"#ffffff #63be7b\"} = [Unit price] * Units * (1+Terms!Rate)
Total {bold} when Total>AVERAGE(Payments[Total])
{fill=#fff2cc} when Client=\"Birch\"
check Units > 0

| 2026-11-03 | Alder | 12.5 | 4
| 2026-11-04 | Birch | 100 | 2
:::

::: table Clients
Name {link=\"#Payments\"}

| Alder
| Birch
:::

::: report By client
select Client, sum(Total) as Due from Payments group by Client
:::

::: chart Pictures
[window By client] {show=pie width=300 height=200}
[window Totals!A1:B3] {show=bar width=500 height=200 title=Totals}
:::

::: grid Totals {rows=4 columns=3}
name Rate = B4
array C1:C2 = {1;2}*2

| Total | =SUM(Payments[Total])
| Due | =SUM('By client'[Due])
| Both | =SUM(Payments[[Unit price]:[Units]])+Terms!Rate+Rate
| Rate | 2
:::

::: report Letter
? Write to the clients in [Clients].
---
# To all

Pay *now*.
:::
";

fn tabs() -> Vec<TabFile> {
    let comment = |author: &str, text: &str| {
        Comment::at(author.into(), "2026-11-03T10:00:00Z".into(), text.into()).unwrap()
    };
    let thread = Thread {
        id: "a1".into(),
        anchor: Anchor::Cells {
            section: "Terms".into(),
            cells: Cells::cell(3, 2),
        },
        resolved: false,
        comments: vec![comment("Ana", "Is this fixed?"), comment("Ben", "Yes & no")],
    };
    [("Model", MODEL, vec![thread]), ("Data", DATA, Vec::new())]
        .map(|(name, text, comments)| TabFile {
            file: format!("{name}.fsheet"),
            name: name.into(),
            text: text.into(),
            comments,
            ..Default::default()
        })
        .into()
}

fn part(bytes: &[u8], path: &str) -> String {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut text = String::new();
    let mut file = archive.by_name(path).unwrap();
    file.read_to_string(&mut text).unwrap();
    text
}

fn values(book: &Book, name: &str) -> Vec<Vec<Input>> {
    let section = book.doc().named(name).unwrap();
    let (rows, columns) = section.size();
    (1..=rows)
        .map(|row| {
            let row = (1..=columns).map(|column| book.value(section.id, row, column));
            row.collect()
        })
        .collect()
}

#[test]
fn a_workbook_goes_to_excel_and_comes_back() {
    let mut book = Book::open(&tabs());
    let wrong: Vec<_> = book.findings();
    assert!(wrong.iter().all(|f| !f.trouble.is_wrong()), "{wrong:?}");
    let file = export(&book, &Package::default(), &[]).unwrap();
    assert_eq!(
        file.losses,
        [
            Loss::RenamedName("Rate".into(), "Rate_2".into()),
            Loss::Checks(1),
        ]
    );
    let back = import(&file.bytes, &|_| false).unwrap();
    assert_eq!(back.report.different, []);
    // In Schedule, Sensitivity, Payments and Totals.
    assert_eq!(back.report.formulas, 12 + 5 + 2 + 4);
    let names: Vec<_> = back
        .book
        .doc()
        .tabs
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "About",
            "Terms",
            "Schedule",
            "Sensitivity",
            "Payments",
            "Clients",
            "By client",
            "Pictures",
            "Totals",
            "Letter"
        ]
    );
    // The text of a report is there as other texts are.
    let letter = values(&back.book, "Letter").concat();
    let words = [Input::Text("To all".into()), Input::Text("Pay now.".into())];
    assert!(words.iter().all(|word| letter.contains(word)), "{letter:?}");
    for name in &names[1..names.len() - 1] {
        let own = values(&book, name);
        let mut there = values(&back.book, name);
        for row in &mut there {
            row.truncate(own.first().map_or(0, Vec::len));
        }
        there.truncate(own.len());
        assert_eq!(there, own, "{name}");
    }

    // What a sheet cannot say in another way is as it was.
    let was = book.files().unwrap();
    let mut back = back.book;
    let now = back.files().unwrap();
    let text = |name: &str| &now.iter().find(|tab| tab.name == name).unwrap().text;
    assert!(text("Schedule").contains("\nB3:B4 = E2\nloop D2:D4\n"));
    for name in ["Terms", "Sensitivity"] {
        assert!(
            was[0].text.contains(text(name).trim_end()),
            "{}",
            text(name)
        );
    }
    assert_eq!(
        text("Pictures"),
        "\
::: chart Pictures
[window By client] {show=pie width=300 height=200}
[window Totals!A1:B3] {show=bar title=Totals width=500 height=200}
:::
"
    );
    assert_eq!(
        text("Payments"),
        "\
::: table Payments
Date {date}
Client {choice=\"=Clients!$A$2:$A$3\"}
Unit price {money=GBP total=average}
Units {number total=sum}
Total {scale=\"#ffffff #63be7b\" format=\"£#,##0.00\"} = [Unit price]*Units*(1+Rate)
Total {bold} when Total>AVERAGE(Payments[Total])
{fill=#fff2cc} when Client=\"Birch\"

| 2026-11-03 | Alder | 12.5 | 4
| 2026-11-04 | Birch | 100 | 2
:::
"
    );
    assert!(text("Clients").contains("\nName {link=\"#Payments\"}\n"));
    let threads = &now[1].comments;
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0].comments[0].author, "Ana");
    assert_eq!(
        threads[0].comments[0].text,
        "Is this fixed?\n\nBen:\nYes & no"
    );
}

#[test]
fn charts_in_cells_and_locks_come_back() {
    let text = "\
::: grid Months {rows=4 columns=6}
A1:F2 {lock}
E2 {color=#d93a4a}

| Jan | Feb | Mar | Apr
| 1 | 4 |  | -2 | =SPARKLINE(A2:D2) | =SPARKLINE(A2:D2,\"column\")
| 3 | 0 | 1 | -2 | =SPARKLINE(A3:D3,\"winloss\") | =SPARKLINE(A2:B3)
| | | | | =SPARKLINE(A1:D1,\"cake\")
:::
";
    let book = Book::open(&[TabFile {
        name: "Months".into(),
        file: "a.fsheet".into(),
        text: text.into(),
        ..TabFile::default()
    }]);
    let was = values(&book, "Months");
    let shown = |row: usize, column: usize| was[row][column].write();
    assert_eq!(shown(1, 4), "▅█ ▁");
    assert_eq!(shown(1, 5), "▅█ ▁");
    assert_eq!(shown(2, 4), "▀ ▀▄");
    assert_eq!(shown(3, 4), "#VALUE!");
    let file = export(&book, &Package::default(), &[]).unwrap();
    let mut back = import(&file.bytes, &|_| false).unwrap();
    assert_eq!(back.report.different, []);
    let text = &back.book.files().unwrap()[0].text;
    for formula in [
        "=SPARKLINE(A2:D2) |",
        "=SPARKLINE(A2:D2,\"column\")",
        "=SPARKLINE(A3:D3,\"winloss\")",
        "E2 {color=#d93a4a}",
        "A1:F2 {lock}",
    ] {
        assert!(text.contains(formula), "{formula}: {text}");
    }
    // Excel has none of several rows and columns, so that is its text.
    assert!(text.contains(&shown(2, 5)), "{text}");
}

const CHARTS: &str = "\
::: grid Months {rows=40 columns=20}
B {width=140}
2:2 {height=50}
[window A1:C5] {show=column at=E2:I14 inset=10,5,20,0}
[window A1:C5] {show=stacked-bar y=Dollars y-range=0,500 y-format=#,##0 legend=bottom title=\"Side by side\" fill=none border=none at=K2:P14}
  [series B2:B5] {color=#7d7d7d}
[window A1:C5] {show=column right-format=0% width=400 height=260 at=E16}
  [series C2:C5] {show=line axis=right color=#d93a4a border=\"3 dashed\" points}
[window] {show=scatter x=Size at=K16:P28}
  [series B2:B5] {name==A8 labels=C2:C5 trend}
  [series C2:C5] {labels=B2:B5 joined}
[window A1:B5] {show=pie at=A20:C30}
[window A1:B5] {show=doughnut legend=none numbers=no at=A32:C38}
[window A9:B13] {show=waterfall title==A8 at=E30:I40}

| Month | Sales | Costs | |
| Jan | 120 | 80
| Feb | 135 | 85
| Mar | 150 | 82
| Apr | 142 | 90
|
|
| The way
| Step | Value
| Start | 100
| Up | 50
| Down | -30
| End | 120
:::
";

fn things(name: &str, book: &Book) -> Vec<String> {
    let id = book.doc().named(name).unwrap().id;
    let all = book.things(id).into_iter();
    all.flat_map(|on| slide_format::write_thing(&on.thing))
        .collect()
}

/// Columns are as wide there as here, and one that nobody gave a width still has none when the file
/// comes back.
#[test]
fn columns_without_a_width_are_wide_enough_in_excel() {
    let text = "::: table Steps\nStep\nDue {date format=\"d mmmm yyyy\"}\nWho {width=200}\nNote {hidden}\n\n| Approval by the authority | 2027-09-22 | Us | x\n:::\n\n\
        ::: grid Plan {rows=1 columns=2}\n| 1 | A text goes on over the next cell\n:::\n";
    let tab = TabFile {
        file: "Plan.fsheet".into(),
        name: "Plan".into(),
        text: text.into(),
        ..Default::default()
    };
    let written = export(&Book::open(&[tab]), &Package::default(), &[]).unwrap();
    let widths = |path: &str| {
        let sheet = part(&written.bytes, path);
        let sheet = roxmltree::Document::parse(&sheet).unwrap();
        let cols = sheet.descendants().filter(|one| one.has_tag_name("col"));
        let cols = cols.map(|col| {
            let width: f64 = col.attribute("width").unwrap().parse().unwrap();
            (width, col.attribute("customWidth") == Some("1"))
        });
        cols.collect::<Vec<_>>()
    };
    let steps = widths("xl/worksheets/sheet1.xml");
    // A letter is about as wide as one there.
    assert!((22. ..30.).contains(&steps[0].0), "{steps:?}");
    assert!((17. ..25.).contains(&steps[1].0), "{steps:?}");
    assert_eq!(steps[2], (200. / 9., true));
    assert!(!steps[0].1 && !steps[1].1, "{steps:?}");
    assert_eq!(widths("xl/worksheets/sheet2.xml"), [(10., false); 2]);
    let mut back = import(&written.bytes, &|_| false).unwrap();
    let back = back.book.text(0).unwrap();
    assert_eq!(back.matches("width=").count(), 1, "{back}");
}

/// Excel has no timeline and no big number. Bars and texts show the same, and the texts are those
/// of the cells.
#[test]
fn a_timeline_and_a_big_number_are_bars_and_texts_there() {
    let text = "::: table Steps\nStep\nFrom {date}\nTo {date}\n\n| Draft | 2027-01-11 | 2027-02-05\n| Signing | 2027-02-19 | |\n:::\n\n\
        ::: grid Plan {rows=2 columns=3}\n[window Steps] {show=timeline title=Sale at=E1:K12}\n[window A1:C2] {show=number at=E14:G18}\n\n| This year | Last year\n| 184 | 164\n:::\n";
    let tab = TabFile {
        file: "Plan.fsheet".into(),
        name: "Plan".into(),
        text: text.into(),
        ..Default::default()
    };
    let written = export(&Book::open(&[tab]), &Package::default(), &[]).unwrap();
    let chart = part(&written.bytes, "xl/charts/chart1.xml");
    for words in [
        r#"<c:barDir val="bar"/><c:grouping val="stacked"/>"#,
        // From the first day until the last one is over.
        r#"<c:max val="46438"/><c:min val="46398"/>"#,
        "<c:v>26</c:v>",
    ] {
        assert!(chart.contains(words), "{words}: {chart}");
    }
    let drawing = part(&written.bytes, "xl/drawings/drawing1.xml");
    for cell in ["$A$1", "$A$2", "$B$2"] {
        let link = format!(r#"!{cell}""#);
        assert!(drawing.contains(&link), "{cell}: {drawing}");
    }
    // No cell says how much more it is.
    assert!(!drawing.contains('%'), "{drawing}");
    import(&written.bytes, &|_| false).unwrap();
}

#[test]
fn words_that_stand_out_come_back_as_they_were() {
    let words = TabFile {
        name: "Words".into(),
        file: "Words.fsheet".into(),
        text: WORDS.into(),
        ..Default::default()
    };
    let book = Book::open(&[words]);
    let written = export(&book, &Package::default(), &[]).unwrap();
    let texts = part(&written.bytes, "xl/sharedStrings.xml");
    assert!(texts.contains("<r><rPr><b/><sz"), "{texts}");
    let mut back = import(&written.bytes, &|_| false).unwrap();
    assert!(back.report.notes.is_empty(), "{:?}", back.report.notes);
    assert_eq!(back.book.text(0).unwrap(), WORDS);

    // A highlight is the fill of a cell there, and of some words there is none.
    let marks = "::: grid Marks {rows=3 columns=2}\n\n\
        | H~2~O | ^1^\n\
        | Write `=A1*2` *here* | **x^2^**\n\
        | ==Due== | ==New== item\n:::\n";
    let there = marks
        .replace("columns=2}\n", "columns=2}\nA3 {fill=#ffedac}\n")
        .replace("==", "");
    let marks = TabFile {
        file: "a.fsheet".into(),
        name: "Marks".into(),
        text: marks.into(),
        ..Default::default()
    };
    let written = export(&Book::open(&[marks]), &Package::default(), &[]).unwrap();
    let mut back = import(&written.bytes, &|_| false).unwrap();
    assert!(back.report.notes.is_empty(), "{:?}", back.report.notes);
    assert_eq!(back.book.text(0).unwrap(), there);
}

#[test]
fn sheets_in_support_are_hidden_in_excel() {
    let book = Book::open(&tabs());
    let hidden = |support: &[&str]| {
        let support: Vec<_> = support.iter().map(|file| (*file).to_owned()).collect();
        let written = export(&book, &Package::default(), &support).unwrap();
        let back = import(&written.bytes, &|_| false).unwrap();
        back.report.hidden_sheets().to_vec()
    };
    let files: Vec<_> = tabs().into_iter().map(|tab| tab.file).collect();
    assert_eq!(hidden(&[]), [""; 0]);
    let sections = book.doc().tabs[1]
        .sections()
        .map(|section| section.name.clone());
    assert_eq!(hidden(&[&files[1]]), sections.collect::<Vec<_>>());
    // Excel does not open a file that shows nothing.
    assert_eq!(hidden(&[&files[0], &files[1]]), [""; 0]);
}

#[test]
fn what_lies_on_the_cells_comes_back_as_it_was() {
    let book = Book::open(&[TabFile {
        file: "a.fsheet".into(),
        name: "Months".into(),
        text: CHARTS.into(),
        ..Default::default()
    }]);
    assert_eq!(things("Months", &book).len(), 11);
    let file = export(&book, &Package::default(), &[]).unwrap();
    assert_eq!(file.losses, []);
    let back = import(&file.bytes, &|_| false).unwrap();
    assert_eq!(back.report.notes, []);
    assert_eq!(things("Months", &back.book), things("Months", &book));
    // They read the cells, and do not only show what those said.
    let chart = part(&file.bytes, "xl/charts/chart1.xml");
    assert!(chart.contains("<c:f>Months!$B$2:$B$5</c:f>"), "{chart}");
    let steps = part(&file.bytes, "xl/charts/chartEx7.xml");
    assert!(steps.contains("<cx:f>Months!$B$10:$B$13</cx:f>"), "{steps}");
    // Excel does not open it without this.
    part(&file.bytes, "xl/charts/style7.xml");
}

/// Questions that Excel can ask in a pivot table, and the formulas that show one of them in the
/// middle of a grid, as they come from there.
const PIVOTS: &str = "\
::: table Data
Product
Region
Day {date}
Cost {number}

| Car | West | 2023-09-04 | 10
| Sofa | East | 2024-07-04 | 5
| Car | East | 2024-08-04 | 7
| Car | East | 2024-08-14 | 3
:::

::: report By product
select Product, sum(Cost) as \"Sum of Cost\"
from Data
where Region in ('East')
group by Product
order by \"Sum of Cost\" desc, Product
:::

::: report By month
select
  strftime('%Y', Day) as Year,
  substr('JanFebMarAprMayJunJulAugSepOctNovDec', strftime('%m', Day) * 3 - 2, 3) as Month,
  sum(Cost) as \"Sum of Cost\"
from Data
group by Year, Month
order by strftime('%Y', Day) + 0, strftime('%m', Day) + 0
:::

::: report By region
select Product, Region, sum(Cost) as \"Sum of Cost\"
from Data
group by Product, Region
order by Product, Region
:::

::: report Alone
select Product, Region, count(Cost) as Rows, avg(Cost) as Mean, max(Cost) as Most
from Data
where strftime('%Y', Day) + 0 in (2024)
group by Product, Region
order by Product desc, Region
:::

::: grid Flat {rows=8 columns=2}
| Region | East
|
| Row Labels | Sum of Cost
| =VSTACK('By product'[],HSTACK(\"Grand Total\",SUM('By product'[Sum of Cost])))
|
|
|
| =A4&B4
:::

::: grid Nested {rows=7 columns=2}
| Row Labels | Sum of Cost
| =VSTACK(DROP(REDUCE(\"\",UNIQUE('By month'[Year]),LAMBDA(rows,this,VSTACK(rows,HSTACK(this,SUM(FILTER('By month'[Sum of Cost],'By month'[Year]=this))),FILTER('By month'[[Month]:[Sum of Cost]],'By month'[Year]=this)))),1),HSTACK(\"Grand Total\",SUM('By month'[Sum of Cost])))
:::

::: grid Crossed {rows=5 columns=6}
| Sum of Cost | Column Labels | | | | A note
| =LET(rows,UNIQUE('By region'[Product]),columns,TRANSPOSE(SORT(UNIQUE('By region'[Region]))),values,IF(COUNTIFS('By region'[Product],rows,'By region'[Region],columns)=0,\"\",SUMIFS('By region'[Sum of Cost],'By region'[Product],rows,'By region'[Region],columns)),VSTACK(HSTACK(\"Row Labels\",columns,\"Grand Total\"),HSTACK(rows,values,BYROW(values,LAMBDA(row,SUM(row)))),HSTACK(\"Grand Total\",BYCOL(values,LAMBDA(column,SUM(column))),SUM(values))))
:::

::: grid Charts {rows=20 columns=6}
[window By product] {show=column at=B2:F10}
  [series 'By product'[Sum of Cost]] {color=red}
[window By month] {show=line at=B12:F20 columns=\"Month, Sum of Cost\"}
  [series 'By month'[Sum of Cost]] {color=blue}

| =SUM('By product'[Sum of Cost])
:::
";

#[test]
fn reports_are_pivot_tables_there() {
    // The same of a table and of a grid with something else beside its records.
    let (table, rest) = PIVOTS.split_once(":::\n").unwrap();
    let records = table.split_once("\n\n").unwrap().1;
    let grid = format!(
        "::: grid Data {{rows=5 columns=6}}\n| Product | Region | Day | Cost | | A note\n{records}:::\n{rest}"
    );
    for text in [PIVOTS, &grid] {
        pivots_come_back(text);
    }
}

fn pivots_come_back(text: &str) {
    let book = Book::open(&[TabFile {
        file: "a.fsheet".into(),
        name: "Sales".into(),
        text: text.into(),
        ..Default::default()
    }]);
    let wrong: Vec<_> = book.findings();
    assert!(wrong.iter().all(|f| !f.trouble.is_wrong()), "{wrong:?}");
    let file = export(&book, &Package::default(), &[]).unwrap();
    assert_eq!(file.losses, []);
    // The one with its own sheet moves down for what it leaves out.
    let alone = part(&file.bytes, "xl/pivotTables/pivotTable5.xml");
    assert!(alone.contains("<location ref=\"A3:E5\""), "{alone}");
    // The formulas in the cells are gone, and those that read them read the pivot table.
    let flat = part(&file.bytes, "xl/worksheets/sheet4.xml");
    assert_eq!(flat.matches("<f>").count(), 1, "{flat}");

    let mut back = import(&file.bytes, &|_| false).unwrap();
    assert_eq!(back.report.notes, []);
    assert_eq!(back.report.different, []);
    let now = back.book.files().unwrap();
    let now: String = now.iter().map(|tab| tab.text.as_str()).collect();
    for section in text.split(":::\n\n") {
        let section = section.trim_end_matches(":::\n").trim_end();
        // The cells that a formula fills are not written, and there a column is some cells.
        let lines = section.lines();
        let lines = lines.filter(|line| *line != "|" && !line.starts_with("| =SUM"));
        for line in lines {
            assert!(now.contains(line), "{line}\n---\n{now}");
        }
    }
    for name in ["Flat", "Nested", "Crossed", "Alone", "Charts"] {
        assert_eq!(values(&back.book, name), values(&book, name), "{name}");
    }
}

/// Reports with totals, columns from values, parts of all, running totals and only the first ones.
const TOTALS: &str = "\
::: report Costs
across Region
totals below right groups
folded | 2023

select strftime('%Y', Day) as Year, Product, Region, sum(Cost) as \"Sum of Cost\"
from Data
group by Year, Product, Region
order by strftime('%Y', Day) + 0, Product, Region
:::

::: report Parts
totals below

select
  Product,
  sum(Cost) as \"Sum of Cost\",
  sum(Cost) * 1.0 / sum(sum(Cost)) over () as Part
from Data
group by Product
order by \"Sum of Cost\" desc, Product
:::

::: report Groups
totals below groups
folded | West

select Region, Product, avg(Cost) as Mean, count(Cost) as Rows
from Data
where Product in ('Car', 'Sofa')
group by Region, Product
order by Region, Product
:::

::: report Running
select
  Region,
  Product,
  sum(sum(Cost)) over (partition by Region order by Product) as \"So far\"
from Data
group by Region, Product
order by Region, Product
:::

::: report Most
across Region
totals right

select Product, Region, sum(Cost) as \"Sum of Cost\"
from Data
where Product in (select Product from Data group by Product order by sum(Cost) desc limit 2)
group by Product, Region
order by sum(sum(Cost)) over (partition by Product) desc, Product, Region
:::
";

#[test]
fn totals_and_columns_of_reports_are_those_of_pivot_tables() {
    let (table, _) = PIVOTS.split_once(":::\n").unwrap();
    let text = format!("{table}| Lamp | West | 2023-10-02 | 1\n:::\n\n{TOTALS}");
    let book = Book::open(&[TabFile {
        file: "a.fsheet".into(),
        name: "Sales".into(),
        text: text.clone(),
        ..Default::default()
    }]);
    let wrong: Vec<_> = book.findings();
    assert!(wrong.iter().all(|f| !f.trouble.is_wrong()), "{wrong:?}");
    let file = export(&book, &Package::default(), &[]).unwrap();
    assert_eq!(file.losses, []);
    let mut back = import(&file.bytes, &|_| false).unwrap();
    assert_eq!(back.report.notes, []);
    let now = back.book.files().unwrap();
    let now: Vec<_> = now.iter().map(|tab| tab.text.trim_end()).collect();
    let was: Vec<_> = TOTALS
        .split_inclusive(":::\n\n")
        .map(str::trim_end)
        .collect();
    assert_eq!(now[1..].join("\n\n"), was.join("\n\n"));
    for name in ["Costs", "Parts", "Groups", "Running", "Most"] {
        assert_eq!(values(&back.book, name), values(&book, name), "{name}");
    }
}

#[test]
fn filter_buttons_are_slicers_there() {
    let (table, _) = PIVOTS.split_once(":::\n").unwrap();
    let rest = "\
::: report By region
select Region, sum(Cost) as \"Sum of Cost\"
from Data
group by Region
order by Region
:::

::: buttons Filter
Data[Product] = \"Car\"
Data[Day] by quarter
:::

::: report By year
totals below

select strftime('%Y', Day) as Year, count(Cost) as Rows
from Data
group by Year
order by strftime('%Y', Day) + 0
:::
";
    let book = Book::open(&[TabFile {
        file: "a.fsheet".into(),
        name: "Sales".into(),
        text: format!("{table}:::\n\n{rest}"),
        ..Default::default()
    }]);
    let file = export(&book, &Package::default(), &[]).unwrap();
    assert_eq!(file.losses, []);
    let cache = part(&file.bytes, "xl/slicerCaches/slicerCache1.xml");
    assert_eq!(cache.matches("<pivotTable ").count(), 2, "{cache}");
    assert!(cache.contains(r#"<i x="0" s="1"/><i x="1"/>"#), "{cache}");

    // They come back beside the first report, and the other one comes to them.
    let mut back = import(&file.bytes, &|_| false).unwrap();
    assert_eq!(back.report.notes, []);
    let now = back.book.files().unwrap();
    let (beside, _) = rest.split_once("::: report By year").unwrap();
    assert!(now[1].text.starts_with(beside), "{}", now[1].text);
    assert!(now[1].text.contains("::: report Rows by Year"));
    assert!(now[2].text.contains("| =VSTACK('Rows by Year'[],"));
    assert!(
        now[2].text.contains("{bold}"),
        "the total is bold: {}",
        now[2].text
    );
    for name in ["By region", "By year"] {
        assert_eq!(values(&back.book, name), values(&book, name), "{name}");
    }
}

#[test]
fn colors_of_tables_are_table_styles_there() {
    let text = "\
::: table Plain
Name

| One
| Two
:::

::: table Both {head=#1f4e79 bands=#e9edf2}
Name

| One
| Two
:::

::: table Bands {bands=#e9edf2}
Name

| One
| Two
:::

::: table Again {head=#1f4e79 bands=#e9edf2}
Name

| One
| Two
:::
";
    let book = Book::open(&[TabFile {
        file: "a.fsheet".into(),
        name: "Tables".into(),
        text: text.into(),
        ..Default::default()
    }]);
    let file = export(&book, &Package::default(), &[]).unwrap();
    assert_eq!(file.losses, []);
    let styles = part(&file.bytes, "xl/styles.xml");
    assert_eq!(styles.matches("<tableStyle ").count(), 2, "{styles}");
    let mut back = import(&file.bytes, &|_| false).unwrap();
    let now = back.book.files().unwrap();
    let now: Vec<_> = now.iter().map(|tab| tab.text.trim_end()).collect();
    assert_eq!(now.join("\n\n"), text.trim_end());
}

/// Pictures, words, a shape and lines, some of which keep their size.
const SHAPES: &str = "\
::: grid Notes {rows=40 columns=20}
![A plan](assets/plan.png) {width=206 height=100 at=B2 inset=10,5,0,0}
[text] {fill=#dfe8f7 border=#4a6fa5 at=E2:G6 inset=4,3,8,9}
  A **bold** word
  =B2*2
[text] {turn=-90 color=#c00000 size=14 width=149 height=40 at=I3 inset=6,4,0,0}
  On its side
[line] {border=\"2 #3366cc\" arrow at=C10 to=F14 inset=5,6,7,8}
[line] {border=\"medium #b1b5bb\" at=B20 to=E20 inset=45,13,45,13}

| 1
:::
";

#[test]
fn pictures_and_shapes_come_back_as_they_were() {
    let mut picture = Cursor::new(Vec::new());
    let pixels = image::RgbImage::from_pixel(20, 10, image::Rgb([200, 30, 30]));
    pixels
        .write_to(&mut picture, image::ImageFormat::Png)
        .unwrap();
    let picture = picture.into_inner();
    let mut folio = Package::default();
    folio.assets = vec![("assets/plan.png".into(), picture.clone().into())];
    let book = Book::open(&[TabFile {
        file: "a.fsheet".into(),
        name: "Notes".into(),
        text: SHAPES.into(),
        ..Default::default()
    }]);
    let was = things("Notes", &book).join("\n");
    let file = export(&book, &folio, &[]).unwrap();
    assert_eq!(file.losses, []);
    // A name that the folio has already is not taken again.
    let back = import(&file.bytes, &|path| path == "assets/image1.png").unwrap();
    assert_eq!(back.report.notes, []);
    let [(path, bytes)] = &back.pictures[..] else {
        panic!("{} pictures", back.pictures.len());
    };
    assert_ne!(path, "assets/image1.png");
    assert_eq!(*bytes, picture);
    let now = things("Notes", &back.book).join("\n");
    assert_eq!(now.replace(path, "assets/plan.png"), was);
    // Other programs than Excel write files without a theme.
    let mut parts = zip::ZipArchive::new(Cursor::new(file.bytes)).unwrap();
    let mut bare = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..parts.len() {
        let part = parts.by_index_raw(index).unwrap();
        if !part.name().unwrap().contains("theme") {
            bare.raw_copy_file(part).unwrap();
        }
    }
    let bare = bare.finish().unwrap().into_inner();
    let bare = import(&bare, &|_| false).unwrap();
    assert_eq!(bare.pictures.len(), 1);
    // What cannot be found is said, and the rest is there.
    let file = export(&book, &Package::default(), &[]).unwrap();
    assert!(!file.losses.is_empty());
}

#[test]
fn excel_finds_everything_in_its_own_words() {
    let file = export(&Book::open(&tabs()), &Package::default(), &[])
        .unwrap()
        .bytes;
    let workbook = part(&file, "xl/workbook.xml");
    assert!(workbook.contains("iterate=\"1\""));
    assert!(workbook.contains("<definedName name=\"Loan\">Terms!$B$2</definedName>"));
    let terms = part(&file, "xl/worksheets/sheet2.xml");
    assert!(terms.contains("<formula1>&quot;Base,Upside&quot;</formula1>"));
    assert!(terms.contains("<legacyDrawing r:id=\"drawing\"/>"));
    assert!(terms.contains("ySplit=\"1\""));
    assert!(terms.contains(
        "<cfRule type=\"expression\" dxfId=\"1\" priority=\"1\"><formula>B2=MAX(B$2:B$3)</formula></cfRule>"
    ));
    assert!(terms.contains("<hyperlink ref=\"A3\" location=\"&apos;By client&apos;!A1\"/>"));
    let sensitivity = part(&file, "xl/worksheets/sheet4.xml");
    assert!(sensitivity.contains(
        "<c r=\"B2\"><f t=\"dataTable\" ref=\"B2:C3\" dt2D=\"1\" dtr=\"1\" r1=\"E1\" r2=\"E2\"/><v>3</v></c>"
    ));
    let payments = part(&file, "xl/worksheets/sheet5.xml");
    assert!(payments.contains("<f>$C3*$D3*(1+Rate)</f>"), "{payments}");
    assert!(payments.contains("<formula1>Clients!$A$2:$A$3</formula1>"));
    let table = part(&file, "xl/tables/table1.xml");
    assert!(table.contains("displayName=\"Payments\" ref=\"A1:E4\" totalsRowCount=\"1\""));
    assert!(table.contains("<autoFilter ref=\"A1:E3\"></autoFilter>"));
    assert!(table.contains("name=\"Units\" totalsRowFunction=\"sum\"/>"));
    assert!(
        payments.contains("<f>SUBTOTAL(109,Payments[Units])</f>"),
        "{payments}"
    );
    let totals = part(&file, "xl/worksheets/sheet9.xml");
    assert!(totals.contains("<f>SUM(Payments[Total])</f>"));
    assert!(totals.contains("<f>SUM(Payments!$C$2:$D$3)+Rate+Rate_2</f>"));
    let text = part(&file, "xl/sharedStrings.xml");
    assert!(text.contains("What the bank receives."));
}

#[test]
fn names_that_excel_does_not_take_are_changed() {
    let long = "A name with a few more letters";
    let tab = TabFile {
        file: "a.fsheet".into(),
        name: long.into(),
        text: format!(
            "::: text About\nHello\n:::\n\n::: grid {long}\n| 1\n:::\n\n::: grid History\n| ='{long}'!A1\n:::\n"
        ),
        ..Default::default()
    };
    let file = export(&Book::open(&[tab]), &Package::default(), &[]).unwrap();
    assert_eq!(
        file.losses,
        [Loss::RenamedSheet("History".into(), "History 2".into())]
    );
    let back = import(&file.bytes, &|_| false).unwrap();
    assert_eq!(back.report.different, []);
    let names: Vec<_> = back
        .book
        .doc()
        .tabs
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert_eq!(names, ["About", long, "History 2"]);
}

#[test]
fn models_give_the_same_in_excel() {
    for (text, elsewhere) in [
        (
            include_str!("../../../crates/sheet-view/templates/three-statements.fsheet"),
            0,
        ),
        (
            include_str!("../../../crates/sheet-view/templates/buyout.fsheet"),
            1,
        ),
        (
            include_str!("../../../crates/sheet-view/templates/dcf.fsheet"),
            1,
        ),
        (
            include_str!("../../../crates/sheet-view/templates/merger.fsheet"),
            2,
        ),
        (
            include_str!("../../../crates/sheet-view/templates/solar-farm.fsheet"),
            0,
        ),
    ] {
        let mut book = Book::open(&[TabFile {
            file: "a.fsheet".into(),
            name: "About".into(),
            text: text.into(),
            ..Default::default()
        }]);
        let file = export(&book, &Package::default(), &[]).unwrap();
        let varied = file.losses.iter().find_map(|loss| match loss {
            Loss::VariedElsewhere(count) => Some(*count),
            _ => None,
        });
        assert_eq!(varied.unwrap_or(0), elsewhere);
        let back = import(&file.bytes, &|_| false).unwrap();
        assert_eq!(back.report.different, []);
        let sections = book.doc().sections();
        for section in sections.filter(|section| section.has_cells()) {
            let there = back.book.doc().named(&section.name).unwrap();
            let (rows, columns) = there.size();
            for (row, column) in (1..=rows).flat_map(|r| (1..=columns).map(move |c| (r, c))) {
                let was = book.value(section.id, row, column);
                let now = back.book.value(there.id, row, column);
                match (&was, &now) {
                    (Input::Number(a, _), Input::Number(b, _)) if (a - b).abs() < 1e-5 => {}
                    _ => assert_eq!(was, now, "{} {row} {column}", section.name),
                }
            }
        }
        assert!(book.files().is_ok());
    }
}

#[test]
fn a_text_goes_to_excel_as_it_reads() {
    let text = "::: text About\n# The *deal*\n\nPaid **twice**, see [the note](https://example.com).\n- One\n#. First\n\
                |= Who |= Part |\n| Ann | 10 |\n:::\n\n::: grid A {rows=1 columns=1}\n| 1\n:::\n";
    let tab = TabFile {
        file: "a.fsheet".into(),
        name: "Deal".into(),
        text: text.into(),
        ..Default::default()
    };
    let file = export(&Book::open(&[tab]), &Package::default(), &[])
        .unwrap()
        .bytes;
    let strings = part(&file, "xl/sharedStrings.xml");
    let words: Vec<_> = strings
        .split("<t")
        .filter_map(|item| Some(item.split_once('>')?.1.split_once("</t>")?.0))
        .collect();
    assert_eq!(
        words,
        [
            "The deal",
            "Paid twice, see the note.",
            "• One",
            "1. First",
            "Who",
            "Part",
            "Ann",
            "10"
        ]
    );
}

#[test]
fn amounts_have_their_currency_in_excel() {
    let text = "::: grid A {rows=1 columns=2}\nA {format=\"£#,##0;[$€-2]0\"}\nB {format=\"0 \\\"é\\\"\"}\n\n| 1 | 2\n:::\n";
    let tab = TabFile {
        file: "a.fsheet".into(),
        name: "Deal".into(),
        text: text.into(),
        ..Default::default()
    };
    let file = export(&Book::open(&[tab]), &Package::default(), &[])
        .unwrap()
        .bytes;
    let styles = part(&file, "xl/styles.xml");
    assert!(
        styles.contains("numFmtId=\"164\" formatCode=\"&quot;£&quot;#,##0;[$€-2]0\""),
        "{styles}"
    );
    assert!(
        styles.contains("formatCode=\"0 &quot;é&quot;\""),
        "{styles}"
    );
}

#[test]
fn a_cell_has_its_own_format_over_the_one_of_its_column() {
    let text = "::: grid Rates {rows=3 columns=3}\nA:B {format=\"d-mmm-yy\"}\nC {percent}\nB2 {percent format=none}\nC2 {text}\n3:3 {percent format=none}\n\n\
        | 2026-11-03 | 2026-11-04 | 5%\n| 2026-11-05 | 0.031 | 7\n| 0.02 | 0.04 | 0.06\n:::\n";
    let shown = |book: &Book| -> Vec<String> {
        let id = book.doc().named("Rates").unwrap().id;
        let cells = [(1, 1), (1, 3), (2, 2), (2, 3), (3, 1), (3, 3)];
        let cells = cells.map(|(row, column)| book.shown_text(id, row, column));
        cells.into()
    };
    let tab = TabFile {
        file: "a.fsheet".into(),
        name: "Rates".into(),
        text: text.into(),
        ..Default::default()
    };
    let book = Book::open(&[tab]);
    assert_eq!(
        shown(&book),
        ["3-Nov-26", "5%", "3.10%", "7", "2.00%", "6.00%"]
    );
    let file = export(&book, &Package::default(), &[]).unwrap().bytes;
    let mut back = import(&file, &|_| false).unwrap().book;
    assert_eq!(shown(&back), shown(&book), "{}", back.text(0).unwrap());
}

#[test]
fn a_formula_with_arrays_and_one_value_stays_one() {
    let text = "::: grid Data {rows=2 columns=3}\nname All = A1:A2\nname One = A2\n\n\
                | 1 | =SUM((A1:A2>1)*A1:A2) | =SUM((All>1)*All)\n\
                | 5 | =SUM(A1:A2) | =SUM(One*2)\n:::\n";
    let tab = TabFile {
        file: "Data.fsheet".into(),
        name: "Data".into(),
        text: text.into(),
        ..Default::default()
    };
    let book = Book::open(&[tab]);
    let file = export(&book, &Package::default(), &[]).unwrap().bytes;
    let sheet = part(&file, "xl/worksheets/sheet1.xml");
    // Without the array, Excel would take one cell of each range.
    let formula = r#" cm="1"><f t="array" ref="B1:B1">SUM((A1:A2&gt;1)*A1:A2)</f><v>5</v>"#;
    assert!(sheet.contains(formula), "{sheet}");
    let formula = r#" cm="1"><f t="array" ref="C1:C1">SUM((All&gt;1)*All)</f><v>5</v>"#;
    assert!(sheet.contains(formula), "{sheet}");
    assert!(sheet.contains("<f>SUM(A1:A2)</f><v>6</v>"), "{sheet}");
    assert!(sheet.contains("<f>SUM(One*2)</f><v>10</v>"), "{sheet}");
}

/// Excel has no fields, so each that a formula uses is a name of the workbook there.
#[test]
fn fields_are_names_in_excel() {
    let sheet = "::: grid Deal {rows=5 columns=2}\n| Price | 1000\n| Tax | =deal.price*rate.tax\n| All | =deal.total+1\n| Close | =deal.close+30\n| None | =deal.none+1\n:::\n";
    let fields = br#"{"price":{"type":"number","from":"Deal!B1","value":"1"},"fees":{"type":"number","formula":"deal.price * 0.1"},"total":{"type":"number","formula":"max(deal.price, 2) + deal.fees"},"close":{"type":"date","value":"2027-01-01"},"none":{"type":"number"}}"#;
    let rate = br#"{"tax":{"type":"percent","value":"0.2"}}"#;
    let entries = [
        ("fields/deal.json", &fields[..]),
        ("fields/rate.json", rate),
    ];
    let mut book = Book::open(&[TabFile {
        text: sheet.into(),
        name: "Money".into(),
        ..TabFile::default()
    }]);
    let mut documents = book.documents().clone();
    documents.fields = folio_format::Fields::from_entries(entries).unwrap();
    book.set_documents(documents);
    let shown = |book: &Book| -> Vec<String> {
        let id = book.doc().sections().next().unwrap().id;
        (1..=5).map(|row| book.shown_text(id, row, 2)).collect()
    };
    let there = ["1000", "200", "1101", "46418", "1"];
    assert_eq!(shown(&book), there);

    let bytes = export(&book, &Package::default(), &[]).unwrap().bytes;
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes.clone())).unwrap();
    let mut workbook = String::new();
    let mut part = archive.by_name("xl/workbook.xml").unwrap();
    part.read_to_string(&mut workbook).unwrap();
    for (name, formula) in [
        ("deal.price", "Deal!$B$1"),
        ("rate.tax", "0.2"),
        ("deal.total", "MAX(deal.price,2)+deal.price*0.1"),
        ("deal.close", "DATE(2027,1,1)"),
        ("deal.none", "0"),
    ] {
        let start = workbook.find(&format!("name=\"{name}\"")).expect(name);
        let there = &workbook[start..][..300.min(workbook.len() - start)];
        assert!(there.contains(&format!(">{formula}</")), "{there}");
    }

    // They come back as fields, with their types, cells and calculations.
    let back = import(&bytes, &|_| false).unwrap();
    assert_eq!(shown(&back.book), there);
    assert_eq!(all(&back.fields), all(&book.documents().fields));
    let mut back = back.book;
    assert!(!back.files().unwrap()[0].text.contains("name "));

    // Another value there is another value here, and another cell makes it a name.
    let changed = |old: &str, new: &str| {
        let mut parts = zip::ZipArchive::new(Cursor::new(bytes.clone())).unwrap();
        let mut made = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for index in 0..parts.len() {
            let mut part = parts.by_index(index).unwrap();
            let mut content = Vec::new();
            part.read_to_end(&mut content).unwrap();
            let name = part.name().unwrap().into_owned();
            if name == "xl/workbook.xml" {
                let text = String::from_utf8(content).unwrap();
                assert!(text.contains(old), "{text}");
                content = text.replace(old, new).into_bytes();
            }
            let options = zip::write::SimpleFileOptions::default();
            made.start_file(name, options).unwrap();
            made.write_all(&content).unwrap();
        }
        import(&made.finish().unwrap().into_inner(), &|_| false).unwrap()
    };
    let file = changed(">0.2</", ">0.25</");
    let tax = file.fields.get("rate.tax").unwrap();
    assert_eq!(
        (tax.canonical(), tax.display()),
        (Some("0.25"), Some("25%"))
    );
    assert_eq!(shown(&file.book)[1], "250");
    let mut file = changed(">Deal!$B$1</", ">Deal!$B$4</");
    assert!(file.fields.get("deal.price").is_none());
    assert!(file.fields.get("rate.tax").is_some());
    let text = &file.book.files().unwrap()[0].text;
    assert!(
        text.contains("name deal.price = Deal!B4") || text.contains("name deal.price = B4"),
        "{text}"
    );
}

/// A table of Excel has a style, of which its file says only the name, and a line around it.
/// Its bands do not count hidden rows. And cells can be joined further than the sheet goes.
#[test]
fn a_table_of_excel_keeps_its_style_and_its_frame() {
    let sheet = "::: table Sellers\nName\nClass\nPart\n\n| Ada | One | x\n| Ben | Two | y\n\
                 | Cid | Two | y\n| Dan | One | x\n:::\n";
    let tab = TabFile {
        file: "a.fsheet".into(),
        name: "People".into(),
        text: sheet.into(),
        ..Default::default()
    };
    let bytes = export(&Book::open(&[tab]), &Package::default(), &[])
        .unwrap()
        .bytes;
    let mut parts = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut made = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..parts.len() {
        let mut part = parts.by_index(index).unwrap();
        let mut text = String::new();
        part.read_to_string(&mut text).unwrap();
        let name = part.name().unwrap().into_owned();
        let changes: &[_] = match name.as_str() {
            "xl/tables/table1.xml" => &[
                ("<table ", r#"<table tableBorderDxfId="0" "#),
                ("TableStyleLight1", "TableStyleMedium2"),
            ],
            "xl/worksheets/sheet1.xml" => &[
                (r#"<row r="3""#, r#"<row r="3" hidden="1""#),
                (
                    "</sheetData>",
                    r#"</sheetData><mergeCells count="1"><mergeCell ref="B3:Z3"/></mergeCells>"#,
                ),
            ],
            "xl/styles.xml" => &[(
                "</cellStyles>",
                r#"</cellStyles><dxfs count="1"><dxf><border><left style="thin"/><right style="thin"/><top style="thin"/><bottom style="thin"/></border></dxf></dxfs>"#,
            )],
            _ => &[],
        };
        for (old, new) in changes {
            assert!(text.contains(old), "{text}");
            text = text.replacen(old, new, 1);
        }
        let options = zip::write::SimpleFileOptions::default();
        made.start_file(name, options).unwrap();
        made.write_all(text.as_bytes()).unwrap();
    }
    let bytes = made.finish().unwrap().into_inner();
    let mut book = import(&bytes, &|_| false).unwrap().book;
    let text = &book.files().unwrap()[0].text;
    let looks = [
        "A1:C1 {bold color=#ffffff fill=#4472c4 top=thin}",
        "A1:C4 {bottom=\"thin #8fabdc\"}",
        "A1:A5 {left=thin}",
        "C1:C5 {right=thin}",
        "A2:C2 {fill=#d8e2f3}",
        "A5:C5 {fill=#d8e2f3 bottom=thin}",
        "B3:C3 {merge}",
    ];
    assert!(text.contains(&looks.join("\n")), "{text}");
}

/// Every type, a table that names the records of another one, and fields: all of it comes back.
#[test]
fn what_tables_say_comes_back_from_excel() {
    let sheet = "::: table Sellers\nName {key width=190}\nClass {choice=\"Ordinary, Preference\"}\n\
        Shares {number total=sum}\nPayment {money=GBP total=sum} = Shares*price.per_share\n\
        Part {percent}\nSince {date}\nAt {time}\nSigned {yesno}\n\n\
        | Elin Voss | Ordinary | 600 | 60% | 2026-01-05 | 14:30 | TRUE\n\
        | Tomas Bellan | Preference | 400 | 40% | 2026-02-07 | 09:00 | FALSE\n:::\n\n\
        ::: table Accounts\nSeller {in=Sellers}\nBank\n\n| Tomas Bellan | North\n| Elin Voss | South\n:::\n";
    let price = br#"{"per_share":{"type":"money","currency":"GBP","value":"750.00"}}"#;
    let mut book = Book::open(&[TabFile {
        text: sheet.into(),
        name: "Money".into(),
        ..TabFile::default()
    }]);
    let mut documents = book.documents().clone();
    let entries = [("fields/price.json", &price[..])];
    documents.fields = folio_format::Fields::from_entries(entries).unwrap();
    book.set_documents(documents);
    let bytes = export(&book, &Package::default(), &[]).unwrap().bytes;
    let mut back = import(&bytes, &|_| false).unwrap();
    assert_eq!(all(&back.fields), all(&book.documents().fields));
    assert!(back.report.different.is_empty(), "{:?}", back.report);
    let files = back.book.files().unwrap();
    let text: Vec<_> = files.iter().map(|file| file.text.trim()).collect();
    assert_eq!(text.join("\n\n"), sheet.trim());
}

/// A calculation that is given something is a function of the workbook.
#[test]
fn calculations_with_inputs_are_functions_in_excel() {
    let sheet = "::: grid Late {rows=5 columns=2}\nname Double = LAMBDA(x, x*2)\n\n| Days | 30\n| Owed | =price.penalty(B1,price.total)\n| Twice | =Double(B1)\n| Least | =price.least(B1)\n| Price | 1000\n:::\n";
    let price = br#"{"total":{"type":"number","value":"750000"},"base":{"type":"number","from":"Late!B5"},"penalty":{"type":"number","inputs":{"days":"number","q1":"number"},"formula":"days * q1 * 0.001"},"least":{"type":"number","inputs":{"days":"number"},"formula":"min(price.base * days, 7)"}}"#;
    let mut book = Book::open(&[TabFile {
        text: sheet.into(),
        name: "Money".into(),
        ..TabFile::default()
    }]);
    let mut documents = book.documents().clone();
    documents.fields =
        folio_format::Fields::from_entries([("fields/price.json", &price[..])]).unwrap();
    book.set_documents(documents);
    let shown = |book: &Book| -> Vec<String> {
        let id = book.doc().sections().next().unwrap().id;
        (2..=4).map(|row| book.shown_text(id, row, 2)).collect()
    };
    assert_eq!(shown(&book), ["22500", "60", "7"]);
    let bytes = export(&book, &Package::default(), &[]).unwrap().bytes;
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes.clone())).unwrap();
    let mut workbook = String::new();
    let mut part = archive.by_name("xl/workbook.xml").unwrap();
    part.read_to_string(&mut workbook).unwrap();
    for formula in [
        "_xlfn.LAMBDA(_xlpm.days,_xlpm._q1,_xlpm.days*_xlpm._q1*0.001)",
        "_xlfn.LAMBDA(_xlpm.days,MIN(price.base*_xlpm.days,7))",
        "_xlfn.LAMBDA(_xlpm.x,_xlpm.x*2)",
    ] {
        assert!(workbook.contains(&format!(">{formula}</")), "{workbook}");
    }
    let back = import(&bytes, &|_| false).unwrap();
    assert!(back.report.different.is_empty(), "{:?}", back.report);
    assert_eq!(shown(&back.book), ["22500", "60", "7"]);
    assert_eq!(all(&back.fields), all(&book.documents().fields));
    let mut back = back.book;
    let text = &back.files().unwrap()[0].text;
    assert!(
        text.contains("name Double = LAMBDA(") && !text.contains("name price"),
        "{text}"
    );
}

/// The fields by their names: a workbook has them in another order.
fn all(
    fields: &folio_format::Fields,
) -> std::collections::BTreeMap<&str, &folio_format::FieldValue> {
    fields.of_files().collect()
}

/// Excel has no relation between tables, but a list with the names of the other one.
#[test]
fn a_column_that_names_records_has_their_list_in_excel() {
    let sheet = "::: table Clients\nEmail\nName {key}\n\n| ana@example.org | Alder\n:::\n\n\
        ::: table Pay\nClient {in=Clients}\n\n| Alder\n:::\n";
    let book = Book::open(&[TabFile {
        text: sheet.into(),
        name: "Money".into(),
        ..TabFile::default()
    }]);
    let bytes = export(&book, &Package::default(), &[]).unwrap().bytes;
    let mut back = import(&bytes, &|_| false).unwrap().book;
    let files = back.files().unwrap();
    let text: String = files.iter().map(|file| &*file.text).collect();
    assert!(
        text.contains("Client {in=Clients}") && text.contains("Name {key}"),
        "{text}"
    );
}

#[test]
fn filters_are_those_of_excel() {
    let text = "\
::: table Paid
Who
On {date}
Amount {number}
{hidden} when AND(Who<>\"Ana\",Who<>\"Ben\")
{hidden} when NOT(Amount>=100)

| Ana | 2026-11-03 | 400
| Ben | 2026-11-04 | 25
| Cid | 2026-12-01 | 100
| Dee | 2026-12-01 | 700
| ben | 2026-12-02 | 300
:::

::: grid Hours {rows=9 columns=4}
B {format=\"dd/mm/yyyy\"}
A3:C6 {hidden} when NOT(LEFT($A3,1)=\"A\")
A3:C6 {hidden} when $B3=DATE(2026,11,4)
9:9 {hidden}
C1 = SUBTOTAL(9,C3:C6)

| About
| Who | On | Hours
| Ana | 2026-11-03 | 4
| Ada | 2026-11-04 | 2.5
| Cid | 2026-12-02 | 3
| Ana | 2026-12-03 | 8
:::
";
    let book = Book::open(&[TabFile {
        name: "One".into(),
        text: text.into(),
        ..TabFile::default()
    }]);
    assert_eq!(values(&book, "Hours")[0][2], Input::Number(12., None));
    let bytes = export(&book, &Package::default(), &[]).unwrap().bytes;
    let sheet = part(&bytes, "xl/worksheets/sheet2.xml");
    for there in [
        "<autoFilter ref=\"A2:C6\">",
        "<filter val=\"03/11/2026\"/>",
        "<customFilter val=\"A*\"/>",
    ] {
        assert!(sheet.contains(there), "{there} in {sheet}");
    }
    assert!(!sheet.contains("<conditionalFormatting"), "{sheet}");
    let table = part(&bytes, "xl/tables/table1.xml");
    let own = "<customFilter operator=\"greaterThanOrEqual\" val=\"100\"/>";
    assert!(table.contains(own), "{table}");
    let back = import(&bytes, &|_| false).unwrap().book;
    for name in ["Paid", "Hours"] {
        let id = |book: &Book| book.doc().sections().find(|s| s.name == name).unwrap().id;
        assert_eq!(back.filters(id(&back)), book.filters(id(&book)), "{name}");
        assert_eq!(
            back.rows_left_out(id(&back)),
            book.rows_left_out(id(&book)),
            "{name}"
        );
    }
    assert_eq!(values(&back, "Hours")[0][2], Input::Number(12., None));
}
