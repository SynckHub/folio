#![allow(clippy::unwrap_used)]

//! What formulas read from a column that is kept (`columns.rs`) is what they
//! read from its cells.

use crate::{
    columns::KEEPS, expressions::utils::relative_text, test::util::new_empty_model, Model,
};

/// Everything a column can hold, with formulas and a loop among it.
fn model() -> Model<'static> {
    let mut model = new_empty_model();
    let values = [
        "Apple",
        "apple",
        "APPLE ",
        "Pear",
        "7",
        "'7",
        "7.0",
        "'007",
        "0.3",
        "=0.1+0.2",
        "TRUE",
        "'TRUE",
        "",
        "=1/0",
        "#N/A",
        "44000",
        "2020-06-18",
        "'2020-06-18",
        "straße",
        "STRASSE",
        "'",
        "a*c",
        "abc",
        "a~c",
        "=\"Pe\"&\"ar\"",
        "-7",
        "1E3",
        "'1e3",
        "=B1",
        "0",
        "=\"\"",
        "'<5",
        "'Jan-5-2020",
        "43835",
        "'1/5/2020",
        "' 7",
        "'jan-5-2020 ",
    ];
    let mut random = 7u64;
    let mut next = |most: usize| {
        random = random
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (random >> 33) as usize % most
    };
    for row in 1..=200 {
        model._set(&format!("A{row}"), values[next(values.len())]);
        model._set(&format!("B{row}"), values[next(6)]);
        model._set(&format!("C{row}"), &next(50).to_string());
        model._set(&format!("D{row}"), &(row * 3).to_string());
        // Read from below, and by the ones above.
        model._set(
            &format!("E{row}"),
            &format!("=C{row}+COUNTIF(C$1:C{row},C{row})"),
        );
    }
    model._set("C50", "=1/0");
    model._set("C120", "=C121");
    model._set("C121", "=C120");
    for row in 1..=80 {
        let what = values[next(values.len())];
        model._set(&format!("G{row}"), what);
        let formulas = [
            format!("=MATCH(G{row},A$1:A$200,0)"),
            format!("=VLOOKUP(G{row},A$1:D$150,4,FALSE)"),
            format!("=XLOOKUP(G{row},A$1:A$200,D$1:D$200,\"-\",0,-1)"),
            format!("=XMATCH(G{row},A$20:A$200)"),
            format!("=COUNTIF(A:A,G{row})"),
            format!("=COUNTIF(A$1:A${},G{row})", row + 20),
            format!("=COUNTIFS(A$1:A$200,G{row},B$1:B$200,\"apple\")"),
            format!("=SUMIFS(D$1:D$200,B$1:B$200,\"<>Pear\",A$1:A$200,G{row})"),
            format!("=SUMIFS(D:D,A:A,\"=\"&G{row},D:D,\">90\")"),
            format!("=SUMIF(A$3:A$180,G{row},D$1)"),
            format!("=AVERAGEIFS(D$1:D$200,A$1:A$200,G{row})"),
            format!("=SUMIF(A$1:A$200,G{row},C$1:C$200)"),
            format!("=MATCH({},D$1:D$200,1)", row * 7),
            format!("=VLOOKUP({},D$1:E$200,2)", row * 7),
            format!("=SUM(D$1:D{})", row + 100),
            format!("=SUM(E$1:E{row})"),
            format!("=SUM(E$51:E{})", row + 60),
            format!("=SUM(C$60:C{})", row + 60),
            format!("=COUNTIF(E$1:E$200,{row})"),
        ];
        for (column, formula) in (8..).zip(formulas) {
            model.set_user_input(0, row, column, formula).unwrap();
        }
    }
    model
}

fn results(model: &Model) -> Vec<String> {
    let cells = model.workbook.worksheets[0].sheet_data.cells();
    let cells: Vec<_> = cells.map(|(row, column, _)| (row, column)).collect();
    let show = |(row, column)| {
        let value = model.get_cell_value_by_index(0, row, column).unwrap();
        format!("{row},{column}: {value:?}")
    };
    cells.into_iter().map(show).collect()
}

fn compare(prepare: impl Fn(&mut Model)) {
    let give = |keeps| {
        KEEPS.set(keeps);
        let mut model = model();
        prepare(&mut model);
        model.evaluate();
        let evaluated = results(&model);
        let disagree = format!("{:?}", model.formulas_that_disagree());
        KEEPS.set(true);
        (evaluated, disagree)
    };
    let (kept, read) = (give(true), give(false));
    for (kept, read) in kept.0.iter().zip(&read.0) {
        assert_eq!(kept, read);
    }
    assert_eq!(kept, read);
}

#[test]
fn a_formula_filled_from_another_has_the_same_relative_text() {
    let same = |a: &str, b: &str| {
        let (a, b) = (relative_text(a, 2, 2), relative_text(b, 5, 3));
        a.is_some() && a == b
    };
    assert!(same("A1+$A$1*B$7&\"A1\"", "B4+$A$1*C$7&\"A1\""));
    assert!(same("SUM(a1:B2)+'A1'!A1", "SUM(B4:c5)+'A1'!B4"));
    assert!(same("LOG10(A1)+1E5+S1!A1", "LOG10(B4)+1E5+S1!B4"));
    // What moves is not only what looks like a reference.
    assert!(!same("\"A1\"", "\"B4\""));
    assert!(!same("LOG10(A1)", "MOG13(B4)"));
    for formula in ["SUM(A:A)", "SUM(1:3)", "SUM(A1:A)", "T[a]", "SUM(A : A)"] {
        assert_eq!(relative_text(formula, 2, 2), None);
    }
}

#[test]
fn a_kept_column_gives_the_same() {
    compare(|_| ());
}

#[test]
fn a_kept_column_gives_the_same_beside_arrays_that_spill() {
    compare(|model| {
        model._set("A201", "=C1:C5*1");
        model._set("AC1", "=COUNTIF(A:A,3)+COUNTIF(A1:A230,4)");
        model._set("AD1", "=SEQUENCE(AC1+2)");
        model._set("AE1", "=COUNTIF(AD1:AD40,2)+SUM(AD1:AD40)");
        model._set("AE2", "=COUNTIF(AD1:AD40,2)+SUM(AD1:AD40)");
    });
}

#[test]
fn a_kept_column_gives_the_same_in_loops_that_are_repeated() {
    compare(|model| {
        model._set("C10", "=SUM(D1:D20)*0.001+C11");
        model._set("C11", "=C10*0.5+COUNTIF(C20:C60,3)");
        model.set_loop_cells(&[((0, 10, 3), None)]);
    });
}
