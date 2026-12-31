#![allow(clippy::unwrap_used)]

use crate::{cell::CellValue, test::util::new_empty_model, Model, SensitivityTable};

fn model(cells: &[(&str, &str)]) -> Model<'static> {
    let mut model = new_empty_model();
    for (cell, input) in cells {
        model._set(cell, input);
    }
    model
}

fn number(model: &Model, row: i32, column: i32) -> f64 {
    match model.get_cell_value_by_index(0, row, column).unwrap() {
        CellValue::Number(number) => number,
        other => panic!("{other:?}"),
    }
}

/// Interest on the average balance, which it changes.
const LOAN: &[(&str, &str)] = &[
    ("A1", "1000"),
    ("A2", "10%"),
    ("A3", "300"),
    ("B1", "=A1-A3+B2"),
    ("B2", "=A2*(A1+B1)/2"),
];

#[test]
fn a_loop_that_is_not_intended_is_an_error() {
    let mut model = model(LOAN);
    model.evaluate();
    assert_eq!(model._get_text("B1"), "#CIRC!");
    assert_eq!(model.find_loops().len(), 1);
}

#[test]
fn an_intended_loop_settles() {
    let mut model = model(LOAN);
    model.set_loop_cells(&[((0, 2, 2), None)]);
    model.evaluate();
    // b = 700 + 0.05 (1000 + b)
    assert!((number(&model, 1, 2) - 750.0 / 0.95).abs() < 1e-9);
    assert!(model.loop_result().1);
}

#[test]
fn an_error_in_a_loop_shows_and_goes_when_it_is_repaired() {
    let mut model = model(LOAN);
    model.set_loop_cells(&[((0, 2, 2), None)]);
    model.evaluate();
    let before = number(&model, 1, 2);
    model._set("A2", "=1/0");
    model.evaluate();
    assert_eq!(model._get_text("B1"), "#DIV/0!");
    model._set("A2", "10%");
    model.evaluate();
    assert_eq!(number(&model, 1, 2), before);
}

#[test]
fn a_loop_starts_where_it_is_told_to() {
    // x = x² has two solutions, 0 and 1. Its root is slow, so use Newton's.
    let mut model = model(&[("A1", "=(A1+9/A1)/2")]);
    model.set_loop_cells(&[((0, 1, 1), Some(-2.0))]);
    model.evaluate();
    assert!((number(&model, 1, 1) + 3.0).abs() < 1e-12);
    // It cannot start from zero, so without a start it starts from one.
    model.set_loop_cells(&[((0, 1, 1), None)]);
    model.evaluate();
    assert!((number(&model, 1, 1) - 3.0).abs() < 1e-12);
}

#[test]
fn a_sensitivity_table_solves_the_loop_for_each_input() {
    let mut cells = LOAN.to_vec();
    cells.extend([
        ("D5", "=B1"),
        ("E5", "10%"),
        ("F5", "20%"),
        ("D6", "300"),
        ("D7", "500"),
        // Neither on the loop nor reading it
        ("H1", "=SEQUENCE(3)"),
        ("H9", "=SUM(H1:H3)*2"),
        // A range that holds an input
        ("H10", "=SUM(A1:A3)"),
    ]);
    let mut model = model(&cells);
    model.set_loop_cells(&[((0, 2, 2), None)]);
    model.set_sensitivity_tables(vec![SensitivityTable {
        sheet: 0,
        row: 6,
        column: 5,
        last_row: 7,
        last_column: 6,
        across: Some((0, 2, 1)),
        down: Some((0, 3, 1)),
    }]);
    model.evaluate();
    let balance = |rate: f64, paid: f64| (1000.0 - paid + rate * 500.0) / (1.0 - rate / 2.0);
    for (row, paid) in [(6, 300.0), (7, 500.0)] {
        for (column, rate) in [(5, 0.1), (6, 0.2)] {
            let value = number(&model, row, column);
            assert!((value - balance(rate, paid)).abs() < 1e-9, "{value}");
        }
    }
    // The model itself is as it was.
    assert_eq!(number(&model, 2, 1), 0.1);
    assert!((number(&model, 1, 2) - balance(0.1, 300.0)).abs() < 1e-9);
    assert_eq!(number(&model, 9, 8), 12.0);
    assert_eq!(number(&model, 10, 8), 1300.1);
    // And changing it changes the table.
    model._set("A1", "2000");
    model.evaluate();
    let value = number(&model, 6, 5);
    assert!((value - (1700.0 + 100.0) / 0.95).abs() < 1e-9, "{value}");
}

/// The loop of the loan reads no input of the table. Another loop does, and one
/// only through a formula between them.
#[test]
fn a_sensitivity_table_repeats_only_the_loops_that_need_its_input() {
    let mut cells = LOAN.to_vec();
    cells.extend([
        // The input, and a loop that needs it: c = 700 + rate c
        ("A9", "10%"),
        ("C1", "=700+C2"),
        ("C2", "=A9*C1"),
        // A loop that needs that one: g = c + g / 2
        ("G1", "=C1+G2"),
        ("G2", "=G1/2"),
        // Reads all of them
        ("D6", "=B1+C1+G1"),
        ("E5", "20%"),
        ("F5", "50%"),
    ]);
    let mut model = model(&cells);
    model.set_loop_cells(&[((0, 2, 2), None), ((0, 2, 3), None), ((0, 2, 7), None)]);
    let table_of = |input| SensitivityTable {
        sheet: 0,
        row: 6,
        column: 5,
        last_row: 6,
        last_column: 6,
        across: Some(input),
        down: None,
    };
    model.set_sensitivity_tables(vec![table_of((0, 9, 1))]);
    let loan = |rate: f64| (700.0 + rate * 500.0) / (1.0 - rate / 2.0);
    let rest = |rate: f64| 3.0 * 700.0 / (1.0 - rate);
    let is = |model: &Model, row, column, wanted: f64| {
        let value = number(model, row, column);
        assert!((value - wanted).abs() < 1e-8, "{value}, not {wanted}");
    };
    model.evaluate();
    is(&model, 6, 5, loan(0.1) + rest(0.2));
    is(&model, 6, 6, loan(0.1) + rest(0.5));
    is(&model, 6, 4, loan(0.1) + rest(0.1));
    // What the loan needs changes, and then what is asked.
    model._set("A2", "30%");
    model.evaluate();
    is(&model, 6, 5, loan(0.3) + rest(0.2));
    model.set_sensitivity_tables(vec![table_of((0, 2, 1))]);
    model.evaluate();
    is(&model, 6, 6, loan(0.5) + rest(0.1));
    is(&model, 6, 4, loan(0.3) + rest(0.1));
}

/// Root of 9 by a loop that has two solutions, 3 and -3. Solved again from the
/// formula of the table, it closes at another cell, which has another start.
#[test]
fn a_sensitivity_table_keeps_the_solution_of_the_model() {
    let mut model = model(&[
        ("A1", "=B1"),
        ("B1", "=(A1+9/A1)/2"),
        ("A9", "1"),
        ("D6", "=B1*A9"),
        ("E5", "2"),
    ]);
    model.set_loop_cells(&[((0, 1, 1), Some(-2.0)), ((0, 1, 2), Some(5.0))]);
    model.set_sensitivity_tables(vec![SensitivityTable {
        sheet: 0,
        row: 6,
        column: 5,
        last_row: 6,
        last_column: 5,
        across: Some((0, 9, 1)),
        down: None,
    }]);
    model.evaluate();
    assert!((number(&model, 1, 2) + 3.0).abs() < 1e-12);
    assert!((number(&model, 6, 5) + 6.0).abs() < 1e-12);
}
