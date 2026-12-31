use folio_format::Currency;
use sheet_format::TabFile;

use super::*;

const SHEET: &str = "\
::: grid Calculation {rows=12 columns=3}
B1 {format=\"£#,##0\"}
B4 {format=\"d mmm yyyy\"}
B9:B10 {format=\"yyyy-mm-dd\"}
name Price = B1
name Tax = B1*0.2
name Both = B1:B2

| Price | 450000.125
| Rate | =1/0
| Empty |
| Day | 2027-03-01
| Yes | TRUE
| Buyer | Acme | Ltd
| Small | =0.1+0.2
| Minus | =-0.001
| Early | 45
| Late | 61.75
| Half | 1.005
| Blank | =\"\"
:::

::: table Payments
Day {date format=\"d mmmm yyyy\"}
Note {hidden}
Total {number format=\"£#,##0\"}

| 2027-03-01 | first | 150000
| 2027-06-01 | second | 300000
:::

::: table One
Total {number}

| 7
:::

::: grid Open by client {rows=9 columns=3}
2:2 {hidden}

| a\\|b | \\*x\\*
| hidden | row
| {{f}} | line
:::

::: report Wrong
select Nothing from Payments
:::
";

fn book(text: &str) -> Book {
    Book::open(&[TabFile {
        file: "Model.fsheet".into(),
        name: "Model".into(),
        text: text.into(),
        ..TabFile::default()
    }])
}

fn money(code: &str) -> FieldType {
    FieldType::Money(Currency::new(code).unwrap())
}

fn fields_of(json: &str) -> Fields {
    Fields::from_json(json.as_bytes()).unwrap()
}

fn json_of(fields: &Fields) -> String {
    String::from_utf8(fields.to_json()).unwrap()
}

#[test]
fn a_cell_gives_the_value_of_the_type_of_the_field() {
    use FieldType::{Date, Number, Text, YesNo};
    let book = book(SHEET);
    for (from, kind, expected) in [
        ("Calculation!Price", money("GBP"), "450000.13"),
        ("calculation!price", money("JPY"), "450000"),
        ("Calculation!$B$1", Number, "450000.125"),
        ("Calculation!Price", Text, "£450,000"),
        // 0.30000000000000004, and 1.00499999999999989.
        ("Calculation!B7", Number, "0.3"),
        ("Calculation!B11", money("USD"), "1.01"),
        ("Calculation!B8", Number, "-0.001"),
        ("Calculation!B8", money("EUR"), "0.00"),
        ("Calculation!B4", Date, "2027-03-01"),
        ("Calculation!B4", Text, "1 Mar 2027"),
        ("Calculation!B10", Date, "1900-03-01"),
        ("Calculation!B5", YesNo, "true"),
        ("Calculation!B6", Text, "Acme"),
        ("Payments!A2", Text, "1 March 2027"),
        ("One[Total]", Number, "7"),
    ] {
        let value = field_value(&book, from, &kind).unwrap();
        assert_eq!(value.canonical(), Some(expected), "{from} as {kind:?}");
        assert_eq!((value.source(), value.kind()), (Some(from), &kind));
    }
    for (from, kind, reason) in [
        ("Terms!B1", Number, "There is no section `Terms`."),
        ("Price", Number, "There is no section `Price`."),
        ("", Number, "There is no section ``."),
        (
            "Calculation!B99",
            Number,
            "There are no cells `Calculation!B99`.",
        ),
        (
            "Calculation!Cost",
            Number,
            "There is no name `Cost` in `Calculation`.",
        ),
        (
            "Calculation!Tax",
            Number,
            "The name `Tax` in `Calculation` does not stand for cells.",
        ),
        (
            "Calculation!Both",
            Number,
            "`Calculation!Both` is more than one cell.",
        ),
        (
            "Payments[Total]",
            Number,
            "`Payments[Total]` is more than one cell.",
        ),
        (
            "Payments[Sum]",
            Number,
            "There is no column `Sum` in `Payments`.",
        ),
        ("Payments", Number, "`Payments` is a section, not a cell."),
        (
            "Calculation!B2",
            Text,
            "`Calculation!B2` has an error: #DIV/0!.",
        ),
        ("Calculation!B3", Text, "`Calculation!B3` is empty."),
        ("Calculation!B12", Number, "`Calculation!B12` is empty."),
        (
            "Calculation!B6",
            Number,
            "`Calculation!B6` is not a number.",
        ),
        (
            "Calculation!B5",
            money("GBP"),
            "`Calculation!B5` is not a number.",
        ),
        ("Calculation!B6", Date, "`Calculation!B6` is not a date."),
        (
            "Calculation!B9",
            Date,
            "`Calculation!B9` is not a date from 1 March 1900 on.",
        ),
        (
            "Calculation!Price",
            YesNo,
            "`Calculation!Price` is neither TRUE nor FALSE.",
        ),
        (
            "Calculation!B7#REF!",
            Number,
            "The cells that it came from are gone.",
        ),
    ] {
        assert_eq!(
            field_value(&book, from, &kind),
            Err(reason.into()),
            "{from}"
        );
    }
}

#[test]
fn numbers_are_rounded_once_and_half_away_from_zero() {
    for (number, decimals, expected) in [
        (0.125, Some(2), "0.13"),
        (-0.125, Some(2), "-0.13"),
        (0.1249, Some(2), "0.12"),
        // Twice would give 0.13.
        (0.12499, Some(2), "0.12"),
        (0.995, Some(2), "1.00"),
        (999.9995, Some(3), "1000.000"),
        (0.5, Some(0), "1"),
        (0.004, Some(2), "0.00"),
        (1e-30, Some(2), "0.00"),
        (1.5e17, Some(2), "150000000000000000.00"),
        (1.5e17, None, "150000000000000000"),
        (1.25e-7, None, "0.000000125"),
        (120., None, "120"),
        (0., None, "0"),
    ] {
        assert_eq!(decimal(number, decimals), expected, "{number}");
    }
}

#[test]
fn a_source_gives_a_table_what_it_shows() {
    let book = book(SHEET);
    let rows = |from: &str| -> Result<Vec<String>> {
        let rows = table_rows(&book, from)?;
        Ok(rows.iter().map(|row| row.join(" / ")).collect())
    };
    let is = |from: &str, expected: &[&str]| {
        assert_eq!(rows(from).unwrap(), expected, "{from}");
    };
    is(
        "Payments",
        &[
            "Day / Total",
            "1 March 2027 / £150,000",
            "1 June 2027 / £300,000",
        ],
    );
    is("Payments[Total]", &["Total", "£150,000", "£300,000"]);
    is("Payments!A2:C2", &["1 March 2027 / £150,000"]);
    is("Open by client", &["a|b / *x*", "{{f}} / line"]);
    is("'Open by client'!A1:C1", &["a|b / *x* / "]);
    is("'Open by client'!B:C", &["*x*", "line"]);
    assert_eq!(
        rows("Calculation"),
        Err("`Calculation!B2` has an error: #DIV/0!.".into())
    );
    assert_eq!(
        rows("Calculation!C1:C3"),
        Err("`Calculation!C1:C3` is empty.".into())
    );
    let wrong = rows("Wrong").unwrap_err();
    assert!(wrong.starts_with("`Wrong` has no answer: "), "{wrong}");
}

#[test]
fn documents_show_what_the_sheets_have_and_change_nothing_else() {
    let mut book = book(SHEET);
    let deal = "fields/deal.json";
    let json = "{ \"price\" : {\"type\":\"money\", \"currency\":\"GBP\",\"from\":\"Calculation!Price\",\"value\":\"1.00\"},\n\"day\":{\"type\":\"date\",\"from\":\"Calculation!B4\",\"value\":\"2020-02-02\"},\"bad\":{\"type\":\"text\",\"from\":\"Calculation!B2\",\"value\":\"old\"}, \"own\":\"x\" }";
    let fields = Fields::from_entries([(deal, json.as_bytes())]).unwrap();
    let text = "# Sale\r\n1. Payments\r\n   |= Date {width=30% from=Payments} |= Amount {align=right} |\r\n   | 1 March 2027 | **£150,000** |\r\n\r\n| x {from=\"Open by client\"} |\r\n\r\n| y {from=Nothing} |\r\n| by hand |";
    let first = update(&book, &fields, &["No tables\n", text]);
    let files: std::collections::BTreeMap<_, _> =
        first.fields.as_ref().unwrap().entries().collect();
    assert_eq!(
        std::str::from_utf8(&files[deal]).unwrap(),
        json.replace("1.00", "450000.13")
            .replace("2020-02-02", "2027-03-01")
    );
    assert!(first.texts[0].is_empty());
    let new = with_edits(text, &first.texts[1]);
    assert_eq!(
        new,
        "# Sale\r\n1. Payments\r\n   |= Day {width=30% from=Payments} |= Total {align=right} |\r\n   | 1 March 2027 | **£150,000** |\r\n   | 1 June 2027 | £300,000 |\r\n\r\n| a\\|b {from=\"Open by client\"} | \\*x\\* |\r\n| \\{\\{f\\}\\} | line |\r\n\r\n| y {from=Nothing} |\r\n| by hand |"
    );
    let reasons = |problems: &[Problem]| -> Vec<String> {
        let problems = problems.iter();
        problems
            .map(|problem| {
                let at = match &problem.target {
                    Target::Repeat { .. } => panic!("nothing repeats"),
                    Target::Field(name) => name.clone(),
                    Target::Table { text, range } => format!("{text}:{}", range.start),
                };
                format!("{at}: {}", problem.reason)
            })
            .collect()
    };
    let error = "deal.bad: `Calculation!B2` has an error: #DIV/0!.";
    assert_eq!(
        reasons(&first.problems),
        [
            error.to_owned(),
            format!(
                "1:{}: There is no section `Nothing`.",
                text.find("| y").unwrap()
            ),
        ]
    );
    let stale = check(&book, &fields, &["No tables\n", text]);
    let place = |marker: &str| text.find(marker).unwrap();
    assert_eq!(
        reasons(&stale),
        [
            "deal.price: `Calculation!Price` is £450,000.13 now.".to_owned(),
            "deal.day: `Calculation!B4` is 1 March 2027 now.".to_owned(),
            error.to_owned(),
            format!(
                "1:{}: `Payments` shows something else now.",
                place("   |= Date")
            ),
            format!(
                "1:{}: `Open by client` shows something else now.",
                place("| x")
            ),
            format!("1:{}: There is no section `Nothing`.", place("| y")),
        ]
    );

    // Nothing is left to do.
    let fields = first.fields.unwrap();
    let second = update(&book, &fields, &["No tables\n", &new]);
    assert_eq!(
        (second.fields, &second.texts),
        (None, &vec![vec![], vec![]])
    );
    assert_eq!(second.problems.len(), 2);

    let payments = book.doc().named("Payments").unwrap().id;
    book.change("Delete", |book| book.delete_records(payments, 2, 2))
        .unwrap();
    let third = update(&book, &fields, &[&new]);
    let shorter = "   |= Day {width=30% from=Payments} |= Total {align=right} |\r\n\r\n";
    assert!(with_edits(&new, &third.texts[0]).contains(shorter));

    // One cell that has a source is enough to begin with.
    let small = "1. Payments\r\n   | {from=Payments} |\r\nEnd";
    book.undo();
    let whole = update(&book, &Fields::default(), &[small]);
    let whole = with_edits(small, &whole.texts[0]);
    assert_eq!(
        whole,
        "1. Payments\r\n   |= Day {from=Payments} |= Total {align=right} |\r\n   | 1 March 2027 | £150,000 |\r\n   | 1 June 2027 | £300,000 |\r\nEnd"
    );
    let again = update(&book, &Fields::default(), &[&whole]);
    assert_eq!(again.texts, [[]]);
}

#[test]
fn sources_stay_with_their_cells() {
    let mut book = book(SHEET);
    let id = |book: &Book, name: &str| book.doc().named(name).unwrap().id;
    let (calculation, client) = (id(&book, "Calculation"), id(&book, "Open by client"));
    let mut fields = fields_of(
        r#"{"a":{"type":"number","from":"calculation!price"},"b":{"type":"number","from":"Calculation!B7"},"c":{"type":"number","from":"Calculation!B8"}}"#,
    );
    let mut text =
        "| a {from=\"Open by client\"} |\n\n| b {from=\"'Open by client'!A1:B3\" align=right} |\n"
            .to_owned();
    let before = (json_of(&fields), text.clone());
    let mut follow = Follow::default();
    follow.watch(&mut book, &sources(&fields, &[&text]));
    // As the app does it after each step.
    let mut follows = |book: &mut Book| {
        let renames = follow.renames(book);
        let both = refresh(book, &renames, &fields, &[&text]);
        let refreshed = with_edits(&text, &both.texts[0]);
        fields.rename_sources(|from| renames.get(from).cloned());
        text = with_edits(&text, &rename_sources(&text, &renames));
        let values = update(book, &fields, &[&text]);
        assert_eq!(refreshed, with_edits(&text, &values.texts[0]));
        assert!(refreshed.contains("| line |"));
        assert!(both.fields.is_none() || both.fields == values.fields.or(Some(fields.clone())));
        let all = sources(&fields, &[&text]);
        follow.watch(book, &all);
        (json_of(&fields), text.clone())
    };
    assert_eq!(follows(&mut book), before);

    book.change("Rename", |book| {
        book.rename_name(calculation, "Price", "Consideration")?;
        book.rename_section(client, "Terms")?;
        book.insert_rows(calculation, 1, 1)
    })
    .unwrap();
    let renamed = follows(&mut book);
    assert_eq!(
        renamed,
        (
            before
                .0
                .replace("calculation!price", "Calculation!Consideration")
                .replace("B8", "B9")
                .replace("B7", "B8"),
            before
                .1
                .replace("\"Open by client\"", "Terms")
                .replace("\"'Open by client'!A1:B3\"", "Terms!A1:B3"),
        )
    );

    // Another cell comes in the place of one that was deleted.
    book.change("Delete", |book| book.delete_rows(calculation, 8, 1))
        .unwrap();
    let deleted = follows(&mut book);
    assert_eq!(
        deleted.0,
        renamed.0.replace("B8", "B8#REF!").replace("B9", "B8")
    );
    book.undo();
    assert_eq!(follows(&mut book), renamed);
    book.undo();
    let back = follows(&mut book);
    assert_eq!(back.1, before.1);
    assert_eq!(
        back.0,
        before.0.replace("calculation!price", "Calculation!Price")
    );
    book.redo();
    assert_eq!(follows(&mut book), renamed);
}

#[test]
fn a_bold_row_of_a_sheet_stays_the_bold_one_when_rows_come_before_it() {
    let sheet = |rows: &str| {
        book(&format!(
            "::: grid Fees {{rows=4 columns=2}}\nB1:B4 {{format=\"0%\"}}\n\n| Work | Share\n{rows}| **Total** | **1**\n:::\n"
        ))
    };
    let first = sheet("| Lease | 0.4\n");
    let made = update(&first, &fields_of("{}"), &["| {from=Fees} |"]);
    let text = with_edits("| {from=Fees} |", &made.texts[0]);
    assert!(
        text.ends_with("| Lease | 40% |\n| **Total** | **100%** |"),
        "{text}"
    );
    let more = sheet("| Lease | 0.4\n| Sale | 0.6\n");
    let made = update(&more, &fields_of("{}"), &[&text]);
    let text = with_edits(&text, &made.texts[0]);
    assert!(
        text.ends_with("| Lease | 40% |\n| Sale | 60% |\n| **Total** | **100%** |"),
        "{text}"
    );
    let share = fitting_value(&more, "Fees!B2").unwrap();
    assert_eq!(share.display().unwrap(), "40%");
    assert_eq!(*share.kind(), FieldType::Percent);
}

#[test]
fn a_field_gets_the_type_of_its_cell() {
    let book = book(
        "::: grid Terms\nB1 {money=EUR}\nB2 {percent}\nB3 {date}\nB4 {time}\nB5 {yesno}\nB6 {number}\n\n| | 1250.5\n| | 7.5%\n| | 2026-01-02\n| | 14:30\n| | TRUE\n| | 12\n| | Zoé\n| | $5.00\n:::\n\n::: table Fees\nFee {money=GBP}\n\n| 100\n:::\n",
    );
    let found = |from: &str| {
        let value = fitting_value(&book, from).unwrap();
        (value.kind().clone(), value.canonical().unwrap().to_owned())
    };
    let money = |code| FieldType::Money(Currency::new(code).unwrap());
    for (from, kind, value) in [
        ("Terms!B1", money("EUR"), "1250.50"),
        ("Terms!B2", FieldType::Percent, "0.075"),
        ("Terms!B3", FieldType::Date, "2026-01-02"),
        ("Terms!B4", FieldType::Time, "14:30"),
        ("Terms!B5", FieldType::YesNo, "true"),
        ("Terms!B6", FieldType::Number, "12"),
        ("Terms!B7", FieldType::Text, "Zoé"),
        ("Terms!B8", money("USD"), "5.00"),
        ("Fees[Fee]", money("GBP"), "100.00"),
    ] {
        assert_eq!(found(from), (kind, value.into()), "{from}");
    }
    let list = FieldType::choice(&["Zoé".into(), "Ana".into()]).unwrap();
    assert!(field_value(&book, "Terms!B7", &list).is_ok());
    assert!(field_value(&book, "Terms!B6", &list).is_err());
}

#[test]
fn text_repeats_for_the_records_that_the_sheets_have() {
    let sheet = "\
::: table Sellers
Name {key}
Shares {number total=sum}
Payment {money=GBP} = Shares * 750

| Ada | 600
| Bo | 400
:::

::: report Large
select Name, Shares from Sellers where Shares > 500
:::
";
    let text = "\
::: for each s in Sellers
| [[s.Name]] | [[s.Payment]] |
:::
::: for each s in Large
[[s.name]]: [[s.Shares]]
:::
";
    let mut book = book(sheet);
    let all = records(&book, "Sellers").unwrap();
    assert_eq!(all.names, ["Name", "Shares", "Payment"]);
    let row = |cells: [&str; 3]| cells.map(str::to_owned).to_vec();
    assert_eq!(
        all.rows,
        [
            row(["Ada", "600", "£450,000.00"]),
            row(["Bo", "400", "£300,000.00"])
        ]
    );
    let document = folio_format::parse(text);
    let lists = lists(&book, [&document]);
    let made = folio_format::expand(&document, &|from| lists.get(from).cloned()).unwrap();
    assert_eq!(
        made.document.source(),
        "| Ada | £450,000.00 |\n| Bo | £300,000.00 |\nAda: 600\n"
    );
    assert!(check(&book, &Fields::default(), &[text]).is_empty());

    let sources = sources(&Fields::default(), &[text]);
    assert_eq!(
        sources.iter().map(String::as_str).collect::<Vec<_>>(),
        [
            "Large",
            "Large[Shares]",
            "Large[name]",
            "Sellers",
            "Sellers[Name]",
            "Sellers[Payment]"
        ]
    );
    let mut follow = Follow::default();
    follow.watch(&mut book, &sources);
    let id = book.doc().named("Sellers").unwrap().id;
    book.change("Rename", |book| {
        book.rename_section(id, "Every seller")?;
        book.rename_column(id, 3, "What it gets")
    })
    .unwrap();
    let renames = follow.renames(&book);
    let now = with_edits(text, &rename_sources(text, &renames));
    let renamed = text.replace("in Sellers", "in Every seller");
    assert_eq!(now, renamed.replace("Payment", "What it gets"));
    let now = now.replace("What it gets", "Price");
    let problems = check(&book, &Fields::default(), &[&now]);
    assert_eq!(
        problems[0].reason,
        "There is no column `Price` for `[[s.Price]]`. The columns are `Name`, `Shares`, `What it gets`."
    );
}

#[test]
fn a_chart_of_a_report_leaves_out_its_totals() {
    let book = book(
        "::: table Paid\nClient\nWay\nTotal\n\n| Ana | Cash | 1\n| Ben | Card | 2\n:::\n\n\
         ::: report By client\nacross Way\ntotals below right\n\n\
         select Client, Way, sum(Total) as Total from Paid group by Client, Way\n:::\n\n\
         ::: chart Drawn\n[window By client] {show=column}\n:::\n",
    );
    let id = book.doc().named("Drawn").unwrap().id;
    let thing = &book.things(id)[0].thing;
    let made = crate::windows::made(&book, thing, crate::windows::ENGLISH);
    let chart = made.unwrap().unwrap().chart;
    assert_eq!(chart.labels, ["Ana", "Ben"]);
    let names: Vec<_> = chart.series.iter().map(|series| &series.name[..]).collect();
    assert_eq!(names, ["Cash", "Card"]);
}

#[test]
fn a_chart_of_a_report_has_the_rows_of_its_folded_groups() {
    let book = book(
        "::: table Paid\nClient\nWay\nTotal\n\n| Ana | Cash | 1\n| Ana | Card | 2\n| Ben | Card | 4\n:::\n\n\
         ::: report By client\ntotals groups\nfolded | Ana\n\n\
         select Client, Way, sum(Total) as Total from Paid group by Client, Way\n:::\n\n\
         ::: chart Drawn\n[window By client] {show=column}\n:::\n",
    );
    let id = book.doc().named("Drawn").unwrap().id;
    let thing = &book.things(id)[0].thing;
    let made = crate::windows::made(&book, thing, crate::windows::ENGLISH);
    let chart = made.unwrap().unwrap().chart;
    assert_eq!(chart.series[0].values, [Some(2.), Some(1.), Some(4.)]);
    // A table of it in a document has what one sees.
    let rows = table_rows(&book, "By client").unwrap();
    let rows: Vec<_> = rows.iter().map(|row| row.join(" ")).collect();
    assert_eq!(
        rows,
        [
            "Client Way Total",
            "Ana Total 3",
            "Ben Card 4",
            "Ben Total 4"
        ]
    );
}
