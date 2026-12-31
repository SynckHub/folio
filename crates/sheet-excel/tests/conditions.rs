//! Conditional formatting, links and limits of Excel, here and back.

use std::io::{Cursor, Read as _, Write as _};

use ironcalc::{export::save_xlsx_to_writer, import::read_xlsx};
use ironcalc_base::{
    Model,
    cf_types::{CfRuleInput, Cfvo, ColorScaleThreshold, PeriodType, TextOperator, ValueOperator},
    types::{BorderItem, BorderStyle, Color, Dxf, DxfFont, Fill, Link},
};
use sheet_core::{Book, Sign};
use sheet_excel::{Export, Import, Loss, Note};
use sheet_format::{Attribute, Cells, Icon};

fn import(bytes: &[u8]) -> Result<Import, String> {
    sheet_excel::import(bytes, &|_| false)
}

fn export(book: &Book) -> Result<Export, String> {
    sheet_excel::export(book, &sheet_format::Package::default(), &[])
}

const VENDOR: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../vendor/ironcalc/xlsx/tests/"
);

fn fill(color: &str) -> Dxf {
    Dxf {
        fill: Some(Fill {
            color: Color::Rgb(color.into()),
        }),
        ..Dxf::default()
    }
}

/// Where the engine, which knows the rules of Excel, and our formulas do not
/// give a cell the same colours.
fn differences(bytes: &[u8], book: &Book) -> Vec<String> {
    // It is the same day in both.
    let zone = &book.engine().workbook.settings.tz;
    let file = read_xlsx(bytes, "file", "en", zone).unwrap();
    let mut model = Model::from_workbook(file.workbook, "en").unwrap();
    model.evaluate();
    let theme = model.get_theme();
    let mut found = Vec::new();
    for (sheet, worksheet) in (0u32..).zip(&model.workbook.worksheets) {
        let section = book.doc().sections().nth(sheet as usize).unwrap();
        let (rows, columns) = section.size();
        let all = Cells {
            row: 1,
            column: 1,
            last_row: rows,
            last_column: columns,
        };
        for (row, column) in all.iter() {
            let at = (row as i32, column as i32);
            let style = model.get_extended_style_for_cell(sheet, at.0, at.1);
            let style = style.unwrap().style;
            let plain = model.get_style_for_cell(sheet, at.0, at.1).unwrap();
            let look = book.look_over(section.id, row, column);
            let look = look.as_deref().cloned().unwrap_or_default();
            for (attribute, was, now) in [
                (Attribute::Fill, &plain.fill.color, &style.fill.color),
                (Attribute::Color, &plain.font.color, &style.font.color),
            ] {
                let is_changed = was != now;
                let there = is_changed.then(|| now.to_rgb(&theme).to_lowercase());
                let here = look.get(attribute).map(str::to_string);
                if there != here && here.as_deref() != Some(&*now.to_rgb(&theme).to_lowercase()) {
                    let cell = Cells::cell(row, column);
                    found.push(format!(
                        "{}!{cell} {} there {there:?} here {here:?}",
                        worksheet.name,
                        attribute.name()
                    ));
                }
            }
        }
    }
    found
}

fn written(import: &mut Import) -> String {
    let files = import.book.files().unwrap();
    files.into_iter().map(|file| file.text).collect()
}

#[test]
fn each_rule_of_excel_is_a_formula_with_the_same_result() {
    let mut model = Model::new_empty("A", "en", "UTC", "en").unwrap();
    let numbers = [
        "5",
        "-2",
        "5",
        "0",
        "12",
        "7.5",
        "=TODAY()",
        "=TODAY()-1",
        "=TODAY()+8",
        "100",
        "-40",
    ];
    // The engine only compares numbers, and Excel also texts, which are more than
    // any number.
    let mixed = [
        "5",
        "",
        "word",
        "#DIV/0!",
        "A Word",
        "=1/0",
        "a",
        "100",
        "TRUE",
        "in a word.",
    ];
    let format = |index: usize| fill(["#FFC7CE", "#C6EFCE", "#FFEB9C"][index % 3]);
    let cell_is = |operator, formula: &str, second: Option<&str>| CfRuleInput::CellIs {
        operator,
        formula: formula.into(),
        formula2: second.map(Into::into),
        format: format(0),
        stop_if_true: false,
    };
    let text = |operator, value: &str| CfRuleInput::Text {
        operator,
        value: value.into(),
        format: format(1),
        stop_if_true: false,
    };
    let period = |time_period| CfRuleInput::TimePeriod {
        time_period,
        date1: None,
        date2: None,
        format: format(2),
        stop_if_true: false,
    };
    let format = format(1);
    let stop_if_true = false;
    use PeriodType::*;
    let mut rules = vec![
        cell_is(ValueOperator::LessThan, "=0", None),
        cell_is(ValueOperator::GreaterThan, "=$A$1", None),
        cell_is(ValueOperator::Between, "=1", Some("=A$9")),
        cell_is(ValueOperator::NotBetween, "=1", Some("=10")),
        cell_is(ValueOperator::Equal, "=5", None),
        cell_is(ValueOperator::NotEqual, "=5", None),
        text(TextOperator::Contains, "word"),
        text(TextOperator::BeginsWith, "a"),
        text(TextOperator::EndsWith, "RD"),
        CfRuleInput::DuplicateValues {
            format: format.clone(),
            stop_if_true,
        },
        CfRuleInput::UniqueValues {
            format: format.clone(),
            stop_if_true,
        },
        CfRuleInput::Blanks {
            format: format.clone(),
            stop_if_true,
        },
        CfRuleInput::NotBlanks {
            format: format.clone(),
            stop_if_true,
        },
        CfRuleInput::Errors {
            format: format.clone(),
            stop_if_true,
        },
        CfRuleInput::NoErrors {
            format: format.clone(),
            stop_if_true,
        },
        CfRuleInput::AboveAverage {
            format: format.clone(),
            stop_if_true,
        },
        CfRuleInput::BelowAverage {
            format: format.clone(),
            stop_if_true,
        },
        CfRuleInput::Formula {
            formula: "=AND(ISNUMBER(A1),MOD(A1,2)=1)".into(),
            format: format.clone(),
            stop_if_true,
        },
        CfRuleInput::ColorScale {
            thresholds: [
                ("#F8696B", Cfvo::Min),
                ("#FFEB84", Cfvo::Percentile(50.)),
                ("#63BE7B", Cfvo::Max),
            ]
            .map(|(color, cfvo)| ColorScaleThreshold {
                cfvo,
                color: Color::Rgb(color.into()),
            })
            .into(),
        },
        CfRuleInput::ColorScale {
            thresholds: [
                ("#FFFFFF", Cfvo::Number(0.)),
                ("#63BE7B", Cfvo::Percent(80.)),
            ]
            .map(|(color, cfvo)| ColorScaleThreshold {
                cfvo,
                color: Color::Rgb(color.into()),
            })
            .into(),
        },
    ];
    for (rank, percent) in [(3, false), (100, true), (1, true)] {
        let format = format.clone();
        rules.push(CfRuleInput::Top10 {
            rank,
            percent,
            format: format.clone(),
            stop_if_true,
        });
        rules.push(CfRuleInput::Bottom10 {
            rank,
            percent,
            format,
            stop_if_true,
        });
    }
    rules.extend(
        [
            Yesterday, Today, Tomorrow, Last7Days, Next7Days, LastWeek, ThisWeek, NextWeek,
            LastMonth, ThisMonth, NextMonth, LastYear, ThisYear, NextYear,
        ]
        .map(period),
    );
    // Each in a sheet of its own.
    for (index, rule) in rules.into_iter().enumerate() {
        if index > 0 {
            model.new_sheet();
        }
        let sheet = index as u32;
        let is_mixed = matches!(
            rule,
            CfRuleInput::Text { .. }
                | CfRuleInput::Blanks { .. }
                | CfRuleInput::Errors { .. }
                | CfRuleInput::NoErrors { .. }
                | CfRuleInput::Formula { .. }
        );
        let column = if is_mixed { &mixed[..] } else { &numbers };
        for (row, value) in (1..).zip(column) {
            model
                .set_user_input(sheet, row, 1, value.to_string())
                .unwrap();
        }
        let rows = column.len();
        model
            .add_conditional_formatting(sheet, &format!("A1:A{rows}"), rule)
            .unwrap();
    }
    model.evaluate();
    let bytes = save_xlsx_to_writer(&model, Cursor::new(Vec::new()));
    let bytes = bytes.unwrap().into_inner();
    let mut back = import(&bytes).unwrap();
    println!("{}", written(&mut back));
    assert_eq!(back.report.notes, []);
    assert_eq!(differences(&bytes, &back.book), [""; 0]);
    let again = export(&back.book).unwrap();
    assert_eq!(differences(&again.bytes, &back.book), [""; 0]);
}

#[test]
fn a_file_with_many_rules_looks_the_same() {
    let path = format!("{VENDOR}conditional_formatting/cf_tests.xlsx");
    let bytes = std::fs::read(path).unwrap();
    let mut back = import(&bytes).unwrap();
    println!("{:?}", back.report.notes);
    println!("{}", written(&mut back));
    let mut different = differences(&bytes, &back.book);
    // One of its colours is at the value of a cell, which the report says. The
    // engine takes the middle of eight values as one of them.
    different.retain(|place| {
        !["Sheet1!G", "stop-if-true!A"]
            .iter()
            .any(|at| place.starts_with(at))
    });
    assert_eq!(different, [""; 0]);
}

#[test]
fn looks_of_answers_and_of_values_that_go_across_go_to_excel() {
    let text = "::: table T\nMonth\nWho\nNet {number}\nRisk {scale=\"#ffffff #ff0000\" number} ? How risky?\n\
                Risk {color=#0000ff} when Risk>Net\n\n\
                | Jan | Alder | -1 | 3\n| Jan | Birch | 4\n| Feb | Alder | 7 | 5\n| Feb | Birch | -5 | 1\n:::\n\n\
                ::: report R\nNet {scale=\"#000000 #ffffff\"}\nNet {color=#ff0000} when Net<0\n\
                Birch {fill=#00ff00} when Birch>Alder\nMonth {fill=#0000ff} when Alder>0\n\
                across Who\n\nselect Month, Who, Net from T\n:::\n\n\
                ::: report F\nNet {fill=#ff0000} when Net<0\nGone {fill=#ff0000} when 1\n\n= T[#All]\n:::\n";
    let book = Book::open(&[sheet_format::TabFile {
        file: "T.fsheet".into(),
        name: "T".into(),
        text: text.into(),
        ..Default::default()
    }]);
    let file = export(&book).unwrap();
    assert_eq!(differences(&file.bytes, &book), [""; 0]);
    let read = read_xlsx(&file.bytes[..], "file", "en", "UTC").unwrap();
    let rules = &read.workbook.worksheets[1].conditional_formatting;
    let ranges: Vec<_> = rules.iter().map(|rule| rule.range.as_str()).collect();
    assert_eq!(ranges, ["B2:B3 C2:C3", "B2:B3", "C2:C3", "C2:C3", "A2:A3"]);
}

/// Boxes to fill in after the last value stay. The looks of whole columns, which
/// go on to the end of the sheet, do not make it larger.
#[test]
fn empty_cells_with_a_fill_or_a_border_stay() {
    let mut model = Model::new_empty("A", "en", "UTC", "en").unwrap();
    model.set_user_input(0, 1, 1, "Sign here".into()).unwrap();
    let plain = model.get_style_for_cell(0, 1, 1).unwrap();
    let mut filled = plain.clone();
    filled.fill.color = Color::Rgb("#FFF2CC".into());
    let mut boxed = plain.clone();
    boxed.border.bottom = Some(BorderItem {
        style: BorderStyle::Thin,
        color: Color::Rgb("#000000".into()),
    });
    let mut bold = plain;
    bold.font.b = true;
    model.set_cell_style(0, 4, 3, &filled).unwrap();
    model.set_cell_style(0, 6, 2, &boxed).unwrap();
    model.set_cell_style(0, 7, 2, &bold).unwrap();
    model.set_column_style(0, 5, &filled).unwrap();
    model.set_cell_style(0, 9, 5, &filled).unwrap();
    model.set_cell_style(0, 9, 6, &filled).unwrap();
    model.set_cell_style(0, 1_048_576, 6, &filled).unwrap();
    let bytes = save_xlsx_to_writer(&model, Cursor::new(Vec::new()));
    let mut back = import(&bytes.unwrap().into_inner()).unwrap();
    assert_eq!(
        written(&mut back),
        "::: grid Sheet1 {rows=6 columns=3}\nC4 {fill=#fff2cc}\nB6 {bottom=thin}\n\n| Sign here\n:::\n"
    );
}

#[test]
fn links_limits_and_stops_come_from_excel() {
    let mut model = Model::new_empty("A", "en", "UTC", "en").unwrap();
    for (row, column, value) in [
        (1, 1, "Site"),
        (2, 1, "The site"),
        (3, 1, "https://example.com/a"),
        (4, 1, "There"),
        (5, 1, "File"),
        (1, 2, "Units"),
        (2, 2, "5"),
        (3, 2, "7"),
        (4, 2, "12"),
    ] {
        model.set_user_input(0, row, column, value.into()).unwrap();
    }
    model.new_sheet();
    model.set_user_input(1, 1, 1, "=A2".into()).unwrap();
    let external = |target: &str| Link::External {
        target: target.into(),
        tooltip: None,
    };
    let sheet = &mut model.workbook.worksheets[0];
    for (row, link) in [
        (2, external("https://example.com/?a=1&b=2#part")),
        (3, external("https://example.com/a")),
        (5, external("file:///C:/a.xlsx")),
        (
            4,
            Link::Internal {
                location: "Sheet2!B7".into(),
                tooltip: None,
            },
        ),
    ] {
        sheet.links.insert((row, 1), link);
    }
    let rule = |formula: &str, color: &str, stop_if_true| CfRuleInput::Formula {
        formula: formula.into(),
        format: fill(color),
        stop_if_true,
    };
    let bold = CfRuleInput::Formula {
        formula: "=B2>4".into(),
        format: Dxf {
            font: Some(DxfFont {
                b: Some(true),
                ..DxfFont::default()
            }),
            ..Dxf::default()
        },
        stop_if_true: false,
    };
    model.add_conditional_formatting(0, "B2:B4", bold).unwrap();
    let over = rule("=B2>Sheet2!$A$1+10", "#FFC7CE", true);
    model.add_conditional_formatting(0, "B2:B4", over).unwrap();
    model.evaluate();
    let bytes = save_xlsx_to_writer(&model, Cursor::new(Vec::new()));
    let bytes = bytes.unwrap().into_inner();
    let limits = "<dataValidations count=\"3\">\
        <dataValidation type=\"whole\" allowBlank=\"1\" sqref=\"B1:B1048576\">\
        <formula1>1</formula1><formula2>10</formula2></dataValidation>\
        <dataValidation type=\"textLength\" operator=\"lessThanOrEqual\" sqref=\"A2:A5\">\
        <formula1>30</formula1></dataValidation>\
        <dataValidation type=\"custom\" sqref=\"A2:A5\">\
        <formula1>COUNTIF($A$2:$A$5,A2)=1</formula1></dataValidation></dataValidations>";
    let bytes = with_part(&bytes, "xl/worksheets/sheet1.xml", |xml| {
        let (start, end) = xml.split_at(xml.find("<hyperlinks>").unwrap());
        let protection = "<sheetProtection sheet=\"1\"/>";
        let (cells, rules) = start.split_at(start.find("</sheetData>").unwrap() + 12);
        format!("{cells}{protection}{rules}{limits}{end}")
    });
    let mut back = import(&bytes).unwrap();
    assert_eq!(
        back.report.notes,
        [
            Note::LostLimits(vec!["Sheet1!A2:A5".into()]),
            Note::Limits(2),
            Note::Links(1),
        ]
    );
    let text = written(&mut back);
    let expected = "\
::: grid Sheet1 {rows=5 columns=2}
A1:B5 {lock}
A2 {link=\"https://example.com/?a=1&b=2#part\"}
A4 {link=\"#Sheet2\"}
B2:B4 {bold} when AND(NOT(B2>Sheet2!$A$1+10),B2>4)
B2:B4 {fill=#ffc7ce} when B2>Sheet2!$A$1+10

check IF(B2:B5=\"\",TRUE,(B2:B5=INT(B2:B5))*(B2:B5>=1)*(B2:B5<=10))
check LEN(A2:A5)<=30

| Site";
    assert!(text.contains(expected), "{text}");
    let wrong = back.book.findings();
    let wrong: Vec<_> = wrong.iter().map(|finding| &finding.message).collect();
    assert_eq!(
        wrong,
        ["IF(B2:B5=\"\",TRUE,(B2:B5=INT(B2:B5))*(B2:B5>=1)*(B2:B5<=10)) is not true"]
    );
}

/// What Excel lets nobody type is a check here, and a limit again in the file for Excel.
#[test]
fn limits_come_back_from_excel() {
    let text = "\
::: grid Model {rows=9 columns=3}
check LEN(A2:A5)<=30
check IF(B2:B5=\"\",TRUE,(B2:B5=INT(B2:B5))*(B2:B5>=1)*(B2:B5<=10))
check IF(B7=\"\",TRUE,ISNUMBER(B7)*(B7>DATE(2000,1,1)))
check IF(C2:C5=\"\",TRUE,ISNUMBER(C2:C5)*(C2:C5>$C$7))
check IF(C8=\"\",TRUE,ISNUMBER(C8)*((C8<1)+(C8>5)))
check SUM(B2:B5)<100

| A | 1 | 2
| A | 1 | 2
| A | 1 | 2
| A | 1 | 2
| A | 1 | 2
| A | 1 | 2
| A | 2001-01-01 | 0
| A | 1 | 0
| A | 1 | 2
:::

::: table Payments
Client
Total amount {number}
check LEN(Client)<=20
check IF([Total amount]=\"\",TRUE,ISNUMBER([Total amount])*([Total amount]>0))

| Ana | 5
:::
";
    let tab = sheet_format::TabFile {
        file: "Model.fsheet".into(),
        name: "Model".into(),
        text: text.into(),
        ..sheet_format::TabFile::default()
    };
    let file = export(&Book::open(&[tab])).unwrap();
    // The sum is about all of them, not about what is typed in one.
    assert_eq!(file.losses, [Loss::Checks(1)]);
    let checks = |text: &str| -> Vec<String> {
        let lines = text.lines().filter(|line| line.starts_with("check"));
        lines.map(str::to_owned).collect()
    };
    let mut before = checks(text);
    before.retain(|check| !check.contains("SUM"));
    let mut back = import(&file.bytes).unwrap();
    assert_eq!(checks(&written(&mut back)), before);
}

#[test]
fn bars_and_icons_come_from_excel_and_go_back() {
    let mut model = Model::new_empty("file", "en", "UTC", "en").unwrap();
    for row in 1..=5 {
        for column in 1..=6 {
            let value = (row * 10 - 20).to_string();
            model.set_user_input(0, row, column, value).unwrap();
        }
    }
    model.evaluate();
    let bytes = save_xlsx_to_writer(&model, Cursor::new(Vec::new())).unwrap();
    let rule = |cells: &str, kind: &str, inside: &str| {
        format!(
            "<conditionalFormatting sqref=\"{cells}\"><cfRule type=\"{kind}\" priority=\"1\">\
             {inside}</cfRule></conditionalFormatting>"
        )
    };
    let percents = |places: &[&str]| {
        let places = places.iter();
        let places = places.map(|place| format!("<cfvo type=\"percent\" val=\"{place}\"/>"));
        places.collect::<String>()
    };
    let rules = [
        rule(
            "A1:A5",
            "dataBar",
            "<dataBar><cfvo type=\"num\" val=\"-20\"/><cfvo type=\"max\"/>\
             <color rgb=\"FF638EC6\"/></dataBar>",
        ),
        rule(
            "B1:B5",
            "iconSet",
            &format!(
                "<iconSet iconSet=\"3Flags\">{}</iconSet>",
                percents(&["0", "33", "67"])
            ),
        ),
        rule(
            "C1:C5",
            "iconSet",
            &format!(
                "<iconSet iconSet=\"5Arrows\" reverse=\"1\">{}</iconSet>",
                percents(&["0", "20", "40", "60", "80"])
            ),
        ),
        rule(
            "D1:D5",
            "iconSet",
            &format!(
                "<iconSet iconSet=\"3ArrowsGray\">{}</iconSet>",
                percents(&["0", "50", "75"])
            ),
        ),
        rule(
            "E1:E5",
            "iconSet",
            &format!(
                "<iconSet iconSet=\"5Rating\">{}</iconSet>",
                percents(&["0", "20", "40", "60", "80"])
            ),
        ),
    ]
    .concat();
    let bytes = with_part(&bytes.into_inner(), "xl/worksheets/sheet1.xml", |xml| {
        let (cells, end) = xml.split_at(xml.find("</sheetData>").unwrap() + 12);
        format!("{cells}{rules}{end}")
    });
    let mut file = import(&bytes).unwrap();
    assert_eq!(
        file.report.notes,
        [Note::Icons(vec![
            "Sheet1!D1:D5".into(),
            "Sheet1!E1:E5".into()
        ])]
    );
    let looks = "\
A1:A5 {scale=\"bar #638ec6 -20 100%\"}
B1:B5 {scale=flags}
C1:C5 {scale=\"arrows 20% 40% 60% 80% reversed\"}
D1:D5 {scale=\"arrows 50% 75%\"}
";
    let text = written(&mut file);
    assert!(text.contains(looks), "{text}");
    let id = file.book.doc().sections().next().unwrap().id;
    let bar = |row| file.book.sign(id, row, 1).cloned();
    let Some(Sign::Bar { color, from, to }) = bar(1) else {
        panic!("{:?}", bar(1));
    };
    assert_eq!((&*color, from, to), ("#f8696b", 0.2, 0.4));
    assert_eq!(bar(2), None, "zero has none");
    let icon = file.book.sign(id, 5, 3);
    assert!(matches!(icon, Some(Sign::Icon(Icon::Down, _))), "{icon:?}");
    let mut back = import(&export(&file.book).unwrap().bytes).unwrap();
    let text = written(&mut back);
    assert!(text.contains(looks), "{text}");
}

/// A file with another text in one of its parts.
fn with_part(bytes: &[u8], path: &str, change: impl Fn(&str) -> String) -> Vec<u8> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut new = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).unwrap();
        let mut text = Vec::new();
        file.read_to_end(&mut text).unwrap();
        let name = file.name().unwrap().to_string();
        if name == path {
            text = change(&String::from_utf8(text).unwrap()).into_bytes();
        }
        let options = zip::write::SimpleFileOptions::default();
        new.start_file(name, options).unwrap();
        new.write_all(&text).unwrap();
    }
    new.finish().unwrap().into_inner()
}

/// Programs that write files without calculating leave no results.
#[test]
fn a_formula_without_a_saved_result_is_not_another_result() {
    let mut model = Model::new_empty("file", "en", "UTC", "en").unwrap();
    model.set_user_input(0, 1, 1, "5".into()).unwrap();
    model.set_user_input(0, 2, 1, "=A1*2".into()).unwrap();
    model.evaluate();
    let bytes = save_xlsx_to_writer(&model, Cursor::new(Vec::new())).unwrap();
    let bytes = with_part(&bytes.into_inner(), "xl/worksheets/sheet1.xml", |text| {
        text.replace("<v>10</v>", "<v></v>")
    });
    let file = import(&bytes).unwrap();
    assert_eq!((file.report.formulas, file.report.without_result), (0, 1));
    assert_eq!(file.report.different, []);
}
