#![allow(clippy::unwrap_used)]

//! Formulas of real financial models.

use crate::test::util::new_empty_model;

fn results(cells: &[(&str, &str)], formulas: &[(&str, &str)]) {
    let mut model = new_empty_model();
    for (cell, input) in cells {
        model._set(cell, input);
    }
    for (row, (formula, _)) in formulas.iter().enumerate() {
        model._set(&format!("Z{}", row + 1), formula);
    }
    model.evaluate();
    for (row, (formula, result)) in formulas.iter().enumerate() {
        let got = model._get_text(&format!("Z{}", row + 1));
        assert_eq!(got, *result, "{formula}");
    }
}

const DEBT: &[(&str, &str)] = &[
    ("A1", "2026"),
    ("A2", "2026"),
    ("A3", "2031"),
    ("B1", "1"),
    ("B2", "2"),
    ("B3", "1"),
    ("C1", "10"),
    ("C2", "20"),
    ("C3", "30"),
    ("D1", "100"),
    ("D2", "200"),
    ("D3", "300"),
];

#[test]
fn lookups() {
    results(
        DEBT,
        &[
            ("=XLOOKUP(2026&2,A1:A3&B1:B3,C1:C3)", "20"),
            ("=XLOOKUP(1,(A1:A3=2031)*(B1:B3=1),C1:C3)", "30"),
            ("=INDEX(C1:C3,MATCH(1,(A1:A3=2026)*(B1:B3=2),0))", "20"),
            ("=SUM(XLOOKUP(20,C1:C3,C1:D3))", "220"),
            ("=SUM(XLOOKUP({10,30},C1:C3,D1:D3))", "400"),
            (
                "=SUM(XLOOKUP(10,C1:C3,D1:D3):XLOOKUP(20,C1:C3,D1:D3))",
                "300",
            ),
            ("=XLOOKUP(25,C1:C3,D1:D3,,-1)", "200"),
            ("=XLOOKUP(25,C1:C3,D1:D3,,1)", "300"),
            ("=XLOOKUP(25,C1:C3,D1:D3,\"none\")", "none"),
            ("=XLOOKUP(20,C1:C3,D1:D2)", "#VALUE!"),
            ("=XLOOKUP(20,C1:C3,D1:D3,,0,2)", "200"),
        ],
    );
}

#[test]
fn lists_as_criteria() {
    results(
        DEBT,
        &[
            ("=SUM(SUMIFS(C1:C3,B1:B3,{1,2}))", "60"),
            ("=SUM(SUMIFS(C1:C3,A1:A3,2026,B1:B3,{1,2}))", "30"),
            ("=SUM(COUNTIFS(B1:B3,{1,2}))", "3"),
            ("=MAX(MAXIFS(D1:D3,B1:B3,{1;2}))", "300"),
            ("=SUM(SUMIFS(C1:C3,A1:A3,{2026,2031},B1:B3,{1;2}))", "60"),
            (
                "=SUMPRODUCT(1*(FREQUENCY(MATCH(A1:A3,A1:A3,0),MATCH(A1:A3,A1:A3,0))>0))",
                "2",
            ),
        ],
    );
}

#[test]
fn a_difference_that_is_only_noise_is_zero() {
    results(
        &[],
        &[
            ("=0.1+0.2-0.3", "0"),
            // Only the last sum is rid of its noise.
            ("=IF(0.1+0.2-0.3=0,\"balanced\",\"off\")", "off"),
            ("=ROUND((0.1+0.2-0.3)*1E+17,2)", "5.55"),
            ("=1-0.9999999999", "1E-10"),
        ],
    );
}

#[test]
fn numbers_compare_by_fifteen_digits() {
    results(
        &[
            ("A1", "0.9999999999999998"),
            ("A2", "0.5"),
            ("A3", "1234567.1"),
        ],
        &[
            ("=AVERAGEIF(A1:A2,\"<1\")", "0.5"),
            ("=COUNTIF(A1:A2,1)", "1"),
            ("=A1=1", "TRUE"),
            ("=MATCH(1234567+0.1,A1:A3,0)", "3"),
            ("=1E-17=2E-17", "FALSE"),
        ],
    );
}
