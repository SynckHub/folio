#![allow(clippy::unwrap_used)]

use crate::test::util::new_empty_model;
use crate::types::{Cell, Outline};

#[test]
fn a_model_goes_back_to_an_earlier_state() {
    let mut model = new_empty_model();
    model._set("A1", "2");
    model._set("A2", "=A1*10");
    model._set("C700", "=A2+1");
    model._set("E1", "=SEQUENCE(3)");
    model.evaluate();
    let first = model.snapshot(None);

    model._set("A1", "3");
    model._set("B1", "new");
    model.insert_rows(0, 1, 2).unwrap();
    model.add_sheet("Other").unwrap();
    model.rename_sheet("Sheet1", "First").unwrap();
    model.evaluate();
    assert_eq!(model._get_formula("A4"), "=A3*10");
    let second = model.snapshot(Some(&first));

    model.restore(&first);
    assert_eq!(model.workbook.get_worksheet_names(), ["Sheet1"]);
    assert_eq!(model._get_text("A2"), "20");
    assert_eq!(model._get_text("E3"), "3");
    assert_eq!(model._get_formula("C700"), "=A2+1");
    model._set("A1", "5");
    model.evaluate();
    assert_eq!(model._get_text("C700"), "51");

    model.restore(&second);
    assert_eq!(model.workbook.get_worksheet_names(), ["First", "Other"]);
    assert_eq!(model._get_text("B3"), "new");
    assert_eq!(model._get_text("A4"), "30");
    assert_eq!(model._get_text("C702"), "31");
}

#[test]
fn only_what_changed_differs() {
    let mut model = new_empty_model();
    for row in 1..=600 {
        model._set(&format!("A{row}"), &row.to_string());
        model._set(&format!("B{row}"), "=$D$1*2");
        model._set(&format!("C{row}"), &format!("=A{row}*2"));
    }
    model.evaluate();
    let before = model.snapshot(None);
    model._set("A300", "7");
    model.evaluate();
    let after = model.snapshot(Some(&before));
    let differences: Vec<_> = before
        .cells(0)
        .unwrap()
        .differences(after.cells(0).unwrap())
        .map(|(row, column, _, _)| (row, column))
        .collect();
    assert_eq!(differences, [(300, 1), (300, 3)]);
    // Evaluating again changes nothing.
    model.evaluate();
    assert_eq!(
        after
            .cells(0)
            .unwrap()
            .differences(&model.workbook.worksheets[0].sheet_data)
            .count(),
        0
    );
}

#[test]
fn a_name_follows_its_range() {
    let mut model = new_empty_model();
    model._set("A1", "1");
    model._set("A2", "2");
    model._set("A3", "4");
    model
        .new_defined_name(crate::DefinedNameEntry::new("List", "Sheet1!$A$1:$A$2"))
        .unwrap();
    model._set("B1", "=SUM(List)");
    model.evaluate();
    assert_eq!(model._get_text("B1"), "3");
    model.put_name("List", "Sheet1!$A$1:$A$3");
    model.evaluate();
    assert_eq!(model._get_text("B1"), "7");
    model._set("B2", "=SUM(List)*2");
    model.evaluate();
    assert_eq!(model._get_text("B2"), "14");
    model.remove_name("List");
    model.evaluate();
    assert_eq!(model._get_text("B2"), "#NAME?");
}

#[test]
fn sheets_and_formulas_are_put_directly() {
    let mut model = new_empty_model();
    let other = model.push_sheet("Other");
    model.parse_again();
    model.workbook.worksheets[1]
        .sheet_data
        .set_cell(1, 1, Cell::new_number(4.0, 0));
    assert!(model.put_formula(0, 1, 1, "Other!A1*2", 0).unwrap());
    model.copy_formula(0, (1, 1), (2, 1), 0).unwrap();
    assert!(!model.put_formula(other, 5, 5, "1+*", 0).unwrap());
    model.evaluate();
    assert_eq!(model._get_text("A1"), "8");
    assert_eq!(model._get_formula("A2"), "=Other!A2*2");
}

#[test]
fn a_group_stays_with_its_columns() {
    let mut model = new_empty_model();
    let sheet = &mut model.workbook.worksheets[0];
    sheet.set_column_width(2, 50.0).unwrap();
    sheet.cols[0].outline = Outline {
        level: 1,
        folded: false,
    };
    model.insert_columns(0, 1, 2).unwrap();
    let col = &model.workbook.worksheets[0].cols;
    let grouped: Vec<_> = col
        .iter()
        .filter(|c| c.outline.level == 1)
        .map(|c| (c.min, c.max))
        .collect();
    assert_eq!(grouped, [(4, 4)]);
}

#[test]
fn a_shorter_result_leaves_nothing_behind() {
    for (sheet, formula) in [(0, "=A2:A3*2"), (1, "=Sheet1!A2:A3*2")] {
        for (row, count) in [(3, 1), (1, 2)] {
            let mut model = new_empty_model();
            model.new_sheet();
            model._set("A2", "4");
            model._set("A3", "6");
            model
                .set_user_input(sheet, 5, 3, formula.to_string())
                .unwrap();
            model.evaluate();
            assert_eq!(model.get_formatted_cell_value(sheet, 6, 3).unwrap(), "12");
            model.delete_rows(0, row, count).unwrap();
            model.evaluate();
            let above = if sheet == 0 && row == 1 { 2 } else { 0 };
            let next = model.get_formatted_cell_value(sheet, 6 - above, 3).unwrap();
            assert_eq!(next, "", "{formula} {row}");
        }
    }
}

#[test]
fn a_text_like_a_number_moves_as_a_text() {
    let mut model = new_empty_model();
    model._set("B2", "'007");
    model.move_columns_action(0, 2, 1, 1).unwrap();
    model.move_columns_action(0, 4, 1, -1).unwrap();
    model.move_rows_action(0, 2, 1, 2).unwrap();
    model.move_rows_action(0, 5, 1, -1).unwrap();
    model._set("A1", "=ISTEXT(D5)&D5");
    model.evaluate();
    assert_eq!(model._get_text("A1"), "TRUE007");
}

#[test]
fn a_formula_gives_its_results_without_a_cell() {
    let mut model = new_empty_model();
    for (cell, text) in [
        ("B1", "2025"),
        ("C1", "2026"),
        ("A2", "Sales"),
        ("B2", "=C2/2"),
        ("C2", "$30"),
        ("A3", "Margin"),
        ("B3", "10%"),
        ("C3", "=1/0"),
    ] {
        model._set(cell, text);
    }
    model.evaluate();
    let before = model.snapshot(None);
    let mut shown = |formula: &str| -> Vec<Vec<String>> {
        let results = model.results_of(formula);
        let show = |cell: Option<Cell>| match cell {
            Some(Cell::NumberCell { v, s }) => {
                format!(
                    "{v} {}",
                    model.workbook.styles.get_style(s).unwrap().num_fmt
                )
            }
            Some(Cell::SharedString { si, .. }) => {
                model.workbook.shared_strings[si as usize].clone()
            }
            Some(Cell::ErrorCell { ei, .. }) => ei.to_string(),
            _ => String::new(),
        };
        let rows = results.into_iter();
        let mut all = Vec::new();
        for row in rows {
            all.push(row.into_iter().map(show).collect());
        }
        all
    };
    let turned = [
        vec!["", "Sales", "Margin"],
        vec!["2025 general", "15 general", "0.1 #,##0%"],
        vec!["2026 general", "30 $#,##0", "#DIV/0!"],
    ];
    assert_eq!(shown("TRANSPOSE(Sheet1!A1:C3)"), turned);
    // Whole columns end with what is in them.
    assert_eq!(shown("Sheet1!C:C").len(), 3);
    assert_eq!(shown("Sheet1!2:2")[0].len(), 3);
    assert_eq!(
        shown("HSTACK(Sheet1!C2:C2*2,Sheet1!C2)"),
        [["60 general", "30 $#,##0"]]
    );
    assert_eq!(shown("1/0"), [["#DIV/0!"]]);
    assert_eq!(shown("SUM(("), [["#ERROR!"]]);
    assert!(model.snapshot(Some(&before)).is_same(&before));
}
