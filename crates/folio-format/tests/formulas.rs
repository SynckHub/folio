use folio_format::{
    Evaluation, FieldType, FieldValue, Fields, FormulaError, FormulaResult, Kind, SETTINGS, parse,
    read_inputs,
};

fn fields() -> Fields {
    Fields::from_json(
        br#"{
            "gbp":{"type":"money","currency":"GBP","value":"1.00"},
            "eur":{"type":"money","currency":"EUR","value":"2.00"},
            "bhd":{"type":"money","currency":"BHD","value":"-1234.125"},
            "jpy":{"type":"money","currency":"JPY","value":"1"},
            "end":{"type":"date","value":"2024-01-31"},
            "leap":{"type":"date","value":"2024-02-29"},
            "non_leap":{"type":"date","value":"2023-01-31"},
            "missing":{"type":"number"},
            "missing_date":{"type":"date"},
            "text":"hello",
            "yes":{"type":"yesno","value":true},
            "rate":{"type":"percent","value":"0.075"},
            "double":{"type":"percent","formula":"rate * 2"},
            "third":{"type":"money","currency":"GBP","formula":"gbp / 3"},
            "whole":{"type":"money","currency":"GBP","formula":"third * 3"},
            "a":{"type":"number","formula":"b + 1"},
            "b":{"type":"number","formula":"a + 1"},
            "wrong":{"type":"date","formula":"1"},
            "absent":{"type":"number","formula":"missing + 1"}
        }"#,
    )
    .unwrap()
}

fn expect(evaluation: &mut Evaluation<'_>, expression: &str, text: &str) {
    assert_eq!(
        evaluation.inline(expression),
        FormulaResult::Filled(text.into()),
        "{expression}"
    );
}

#[test]
fn arithmetic_exactness_and_precedence() {
    let fields = fields();
    let mut evaluation = Evaluation::new(&fields);
    for (expression, text) in [
        ("0.1 + 0.2", "0.3"),
        ("gbp * rate * 100", "£7.50"),
        ("double | percent", "15%"),
        ("10-3-2", "5"),
        ("2+3*4", "14"),
        ("(2+3)*4", "20"),
        ("-(2+3)*--4", "-20"),
        ("20/2/5", "2"),
        ("1/3", "0.3333333333333333333333333333"),
        ("2/3", "0.6666666666666666666666666667"),
        (
            "1/300000000000000000000000000000000",
            "0.000000000000000000000000000000003333333333333333333333333333",
        ),
        (
            "12345678901234567890123456785/1",
            "12,345,678,901,234,567,890,123,456,790",
        ),
        (
            "-12345678901234567890123456785/1",
            "-12,345,678,901,234,567,890,123,456,790",
        ),
        (
            "10000000000000000000000000000000000000+1",
            "10,000,000,000,000,000,000,000,000,000,000,000,001",
        ),
        (
            "0.00000000000000000000000000000000000001 * 0.1",
            "0.000000000000000000000000000000000000001",
        ),
        ("round(1.235,2)", "1.24"),
        ("round(-1.235, 2)", "-1.24"),
        ("round(125,-1)", "130"),
        ("round(1.2, 20)", "1.2"),
        ("min(10, -2, 0.2)", "-2"),
        ("max(-10, -2, 0.2)", "0.2"),
    ] {
        expect(&mut evaluation, expression, text);
    }
}

#[test]
fn money_type_rules_and_unrounded_dependencies() {
    let fields = fields();
    let mut evaluation = Evaluation::new(&fields);
    for (expression, text) in [
        ("gbp * 0.125", "£0.13"),
        ("0.125 * gbp", "£0.13"),
        ("gbp / 4", "£0.25"),
        ("gbp + gbp", "£2.00"),
        ("gbp - gbp", "£0.00"),
        ("gbp / (gbp + gbp)", "0.5"),
        ("-gbp", "-£1.00"),
        ("-gbp * 0.125", "-£0.13"),
        ("round(gbp / 8, 2) * 8", "£1.04"),
        ("min(gbp, gbp / 4)", "£0.25"),
        ("max(gbp, gbp * 4)", "£4.00"),
        ("whole", "£1.00"),
        ("third * 3 - gbp | money", "£0.00"),
    ] {
        expect(&mut evaluation, expression, text);
    }
    assert_eq!(evaluation.field("third").display(), Some("£0.33"));
    for expression in [
        "gbp + eur",
        "gbp - eur",
        "gbp / eur",
        "gbp * gbp",
        "gbp + 1",
        "1 - gbp",
        "1 / gbp",
        "end + 1",
        "end - end",
        "end * 1",
        "end / end",
        "-end",
        "min(gbp, eur)",
        "max(gbp, 1)",
        "round(end, 2)",
        "add_days(1, 1)",
        "days_between(gbp, end)",
        "text + 1",
        "yes",
        "missing_date + 1",
    ] {
        assert!(
            matches!(
                evaluation.inline(expression),
                FormulaResult::Error(FormulaError::Type(_))
            ),
            "{expression}"
        );
    }
}

#[test]
fn dates_clamp_at_month_ends_and_leap_years() {
    let fields = fields();
    let mut evaluation = Evaluation::new(&fields);
    for (expression, text) in [
        ("add_days(end, 29)", "29 February 2024"),
        ("add_days(leap, -29)", "31 January 2024"),
        ("add_months(end, 1)", "29 February 2024"),
        ("add_months(non_leap, 1)", "28 February 2023"),
        ("add_months(end, -2)", "30 November 2023"),
        ("add_years(leap, 1)", "28 February 2025"),
        ("add_years(leap, 4)", "29 February 2028"),
        ("add_years(leap, -1)", "28 February 2023"),
        ("days_between(end, leap)", "29"),
        ("days_between(leap, end)", "-29"),
        ("min(leap, end, non_leap)", "31 January 2023"),
        ("max(non_leap, end)", "31 January 2024"),
    ] {
        expect(&mut evaluation, expression, text);
    }
}

#[test]
fn formats_and_english_words() {
    let fields = fields();
    let mut evaluation = Evaluation::new(&fields);
    for (expression, text) in [
        ("gbp * 450000 | money", "£450,000.00"),
        ("bhd | money", "-BHD 1,234.125"),
        ("1000.250 | number", "1,000.25"),
        ("0.25 | percent", "25%"),
        ("-0.12345|percent", "-12.345%"),
        ("600 | words", "six hundred"),
        ("600 | words_and_figures", "six hundred (600)"),
        ("0 | words", "zero"),
        ("1001 | words", "one thousand and one"),
        (
            "-112.03 | words",
            "minus one hundred and twelve point zero three",
        ),
        (
            "999999999999 | words",
            "nine hundred and ninety-nine billion nine hundred and ninety-nine million nine hundred and ninety-nine thousand nine hundred and ninety-nine",
        ),
        (
            "gbp*450000 | words_and_figures",
            "four hundred and fifty thousand pounds (£450,000.00)",
        ),
        ("gbp*1.5 | words", "one pound and 50 pence"),
        ("gbp*1.01 | words", "one pound and 1 penny"),
        ("eur/4 | words", "zero euros and 50 cents"),
        ("jpy | words", "one yen"),
        (
            "bhd | words",
            "minus one thousand two hundred and thirty-four point one two five BHD",
        ),
        ("end | date", "31 January 2024"),
    ] {
        expect(&mut evaluation, expression, text);
    }
}

#[test]
fn unfilled_values_and_distinct_errors_are_reported() {
    let fields = fields();
    let mut evaluation = Evaluation::new(&fields);
    for formula in [
        "missing",
        "missing+1",
        "gbp * missing | money",
        "min(3, missing, 5)",
        "round(1, missing)",
        "add_days(missing_date, 1)",
        "add_months(end, missing)",
        "days_between(end, missing_date)",
        "absent",
    ] {
        assert_eq!(
            evaluation.inline(formula),
            FormulaResult::Unfilled,
            "{formula}"
        );
    }
    for (formula, expected) in [
        ("x+1", FormulaError::UnknownName("x".into())),
        ("sum(1, 2)", FormulaError::UnknownFunction("sum".into())),
        ("round(1)", FormulaError::Arguments("round".into())),
        ("min()", FormulaError::Arguments("min".into())),
        (
            "add_days(end, 0.5)",
            FormulaError::Arguments("add_days".into()),
        ),
        ("1 /(2-2)", FormulaError::DivisionByZero),
        ("gbp / 0", FormulaError::DivisionByZero),
        ("gbp / (gbp-gbp)", FormulaError::DivisionByZero),
        ("1 +", FormulaError::Syntax(3)),
        ("1 > 0", FormulaError::Syntax(2)),
        ("(1", FormulaError::Syntax(2)),
        ("é", FormulaError::Syntax(0)),
        ("1 |", FormulaError::Format(String::new())),
        ("1 | date", FormulaError::Format("date".into())),
        ("1 | bogus", FormulaError::Format("bogus".into())),
        ("1000000000000 | words", FormulaError::Range),
        ("add_years(end, -3000)", FormulaError::Range),
        ("wrong", FormulaError::Type("wrong".into())),
        ("a", FormulaError::Cycle("a".into())),
    ] {
        assert!(!expected.to_string().is_empty());
        assert_eq!(
            evaluation.inline(formula),
            FormulaResult::Error(expected),
            "{formula}"
        );
    }
    assert_eq!(
        evaluation.draft(
            "new",
            &FieldValue::calculated(FieldType::Number, "new + 1").unwrap()
        ),
        FormulaResult::Error(FormulaError::Cycle("new".into()))
    );
}

#[test]
fn edits_to_calculated_fields_preserve_bytes_outside_the_expression() {
    let source = b"{ \"g_b\": { \"formula\" : \"1 + 2\", \"type\":\"number\" },\r\n \"x\":\"\\u00e9\", \"other\":{\"type\":\"date\",\"formula\":\"today\"}}";
    let mut fields = Fields::from_entries([(SETTINGS, &source[..])]).unwrap();
    let one = |fields: &Fields| fields.entries().next().unwrap().1.into_owned();
    assert_eq!(one(&fields), source);
    let value = FieldValue::calculated(FieldType::Number, "100*20").unwrap();
    assert!(fields.set_field("g_b", value).unwrap());
    assert_eq!(
        Evaluation::new(&fields).field("g_b").display(),
        Some("2,000")
    );
    let expected = b"{ \"g_b\": { \"formula\" : \"100*20\", \"type\":\"number\" },\r\n \"x\":\"\\u00e9\", \"other\":{\"type\":\"date\",\"formula\":\"today\"}}";
    assert_eq!(one(&fields), expected);
    assert_eq!(fields, Fields::from_json(expected).unwrap());
    fields.rename_formula_references(|key| (key == "today").then(|| "date.today".into()));
    assert_eq!(
        one(&fields),
        std::str::from_utf8(expected)
            .unwrap()
            .replace("today", "date.today")
            .as_bytes(),
    );
    let mut written = Fields::default();
    for (name, field) in fields.iter() {
        written.set_field(name, field.clone()).unwrap();
    }
    assert_eq!(fields, Fields::from_json(&written.to_json()).unwrap());

    for json in [
        r#"{"x":{"type":"number","value":"2","formula":"1"}}"#,
        r#"{"x":{"type":"money","currency":"GBP","value":null,"formula":"1"}}"#,
        r#"{"x":{"type":"text","formula":"1"}}"#,
        r#"{"x":{"type":"yesno","formula":"1"}}"#,
        r#"{"x":{"type":"number","formula":null}}"#,
        r#"{"x":{"type":"money","formula":"1"}}"#,
    ] {
        assert!(Fields::from_json(json.as_bytes()).is_err(), "{json}");
    }
}

#[test]
fn parser_keeps_formula_names_and_table_pipes_local() {
    let source = "A {{= max(seller.share, other) - seller.share | number}}.\r\n\n|= Result |= Other |\n| {{= 1 | words}} | {{=}} |\n\n`{{= 1}}`\n{{= 1\n+ 2}}";
    let document = parse(source);
    let formulas: Vec<_> = document.formulas().collect();
    assert_eq!(formulas.len(), 3);
    assert_eq!(
        formulas[0].body,
        " max(seller.share, other) - seller.share | number"
    );
    assert_eq!(formulas[1].body, " 1 | words");
    assert_eq!(formulas[2].body, "");
    let uses: Vec<_> = formulas[0].references().collect();
    assert_eq!(
        uses.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
        ["seller.share", "other", "seller.share"]
    );
    for (name, span) in uses {
        assert_eq!(&source[span], name);
    }
    let table = document
        .blocks()
        .find(|block| block.kind() == Kind::Table)
        .unwrap();
    let row = table
        .children()
        .find(|row| row.kind() == Kind::Row)
        .unwrap();
    assert_eq!(
        row.children()
            .filter(|cell| cell.kind() == Kind::Cell)
            .count(),
        2
    );
    assert_eq!(document.source(), source);
}

#[test]
fn formula_delimiters_in_table_code_and_link_targets_stay_literal() {
    let source = "|= A |= B |\n| `{{= 1 \\| words}}` | end |\n| `{{= 1 | words}}` | end |\n| [a](https://example.test/{{=1|words}}) | end |\n| [{{= 1 | words}}](target) | end |";
    let document = parse(source);
    let formulas: Vec<_> = document.formulas().collect();
    assert_eq!(formulas.len(), 1);
    assert_eq!(formulas[0].body.trim(), "1 | words");
    let rows = document
        .blocks()
        .next()
        .unwrap()
        .children()
        .filter(|row| row.kind() == Kind::Row)
        .map(|row| {
            row.children()
                .filter(|cell| cell.kind() == Kind::Cell)
                .count()
        });
    assert_eq!(rows.collect::<Vec<_>>(), [2, 3, 3, 2]);
}

#[test]
fn cached_dependencies_do_not_bypass_the_formula_depth_limit() {
    let mut fields = Fields::default();
    let nested = format!("{}1{}", "(".repeat(40), ")".repeat(40));
    let value = FieldValue::calculated(FieldType::Number, &nested).unwrap();
    fields.set_field("a", value).unwrap();
    let too_deep = format!("{}a{}", "(".repeat(40), ")".repeat(40));
    let mut evaluation = Evaluation::new(&fields);
    assert_eq!(
        evaluation.inline(&too_deep),
        FormulaResult::Error(FormulaError::Range)
    );
    assert_eq!(evaluation.field("a").display(), Some("1"));
    assert_eq!(
        evaluation.inline(&too_deep),
        FormulaResult::Error(FormulaError::Range)
    );
}

#[test]
fn a_calculation_with_inputs_is_used_with_what_it_is_given() {
    let source = br#"{
        "price.total":{"type":"money","currency":"GBP","value":"750000.00"},
        "price.rate":{"type":"percent","value":"0.001"},
        "price.penalty":{ "type":"money", "currency":"GBP", "inputs":{"days":"number","amount":"money"}, "formula":"days * amount * price.rate" },
        "price.capped":{"type":"money","currency":"GBP","inputs":{"days":"number"},"formula":"min(price.penalty(days, price.total), price.total / 10)"},
        "price.late":{"type":"money","currency":"GBP","formula":"price.capped(30)"},
        "price.end":{"type":"date","inputs":{"from":"date","months":"number"},"formula":"add_months(from, months)"},
        "price.signed":{"type":"date","value":"2027-01-31"},
        "price.unfilled":{"type":"number"},
        "price.wrong":{"type":"number","inputs":{"days":"number"},"formula":"days * price.total"},
        "price.outside":{"type":"number","formula":"days + 1"},
        "price.round":{"type":"number","inputs":{"n":"number"},"formula":"price.back(n)"},
        "price.back":{"type":"number","inputs":{"n":"number"},"formula":"price.round(n)"}
    }"#;
    let fields = Fields::from_json(source).unwrap();
    let mut evaluation = Evaluation::new(&fields);
    for (expression, text) in [
        ("price.penalty(30, price.total)", "£22,500.00"),
        (
            "price.penalty(2 * 5, price.penalty(30, price.total))",
            "£225.00",
        ),
        ("price.capped(1000) + price.late", "£97,500.00"),
        ("price.end(price.signed, 1)", "28 February 2027"),
    ] {
        expect(&mut evaluation, expression, text);
    }
    assert_eq!(
        evaluation.inline("price.penalty(price.unfilled, price.total)"),
        FormulaResult::Unfilled
    );
    let taken = "price.penalty(days: number, amount: money)";
    for (expression, error) in [
        ("price.penalty(30)", FormulaError::Arguments(taken.into())),
        ("price.penalty", FormulaError::Arguments(taken.into())),
        (
            "price.penalty(30, 5)",
            FormulaError::Arguments(taken.into()),
        ),
        (
            "price.total(3)",
            FormulaError::UnknownFunction("price.total".into()),
        ),
        (
            "price.none(3)",
            FormulaError::UnknownFunction("price.none".into()),
        ),
        ("price.outside", FormulaError::UnknownName("days".into())),
        ("price.round(1)", FormulaError::Cycle("price.round".into())),
    ] {
        assert_eq!(
            evaluation.inline(expression),
            FormulaResult::Error(error),
            "{expression}"
        );
    }
    assert_eq!(evaluation.check("price.penalty"), Ok(()));
    assert_eq!(
        evaluation.check("price.wrong"),
        Err(FormulaError::Type("price.wrong".into()))
    );
    assert!(matches!(
        evaluation.check("price.back"),
        Err(FormulaError::Cycle(_))
    ));

    // The inputs are no fields, and a calculation is one where it is used.
    let penalty = fields.get("price.penalty").unwrap();
    let names = |field: &FieldValue| -> Vec<String> {
        field
            .references()
            .map(|(name, _)| name.to_owned())
            .collect()
    };
    assert_eq!(names(penalty), ["price.rate"]);
    assert_eq!(names(fields.get("price.late").unwrap()), ["price.capped"]);
    assert_eq!(
        penalty.outline().unwrap(),
        "(days, amount) = days * amount * price.rate"
    );
    assert_eq!(
        read_inputs(&penalty.written_inputs()).unwrap(),
        penalty.inputs()
    );

    // Another name, or another formula, changes only those bytes.
    let entry = br#"{ "penalty":{ "type":"money", "currency":"GBP", "inputs":{"days":"number"}, "formula":"days * price.day" } }"#;
    let mut one = Fields::from_entries([("fields/price.json", entry.as_slice())]).unwrap();
    one.rename_formula_references(|name| match name {
        "price.day" => Some("price.daily".into()),
        "days" => panic!("an input is no field"),
        _ => None,
    });
    let written = one.entries().last().unwrap().1.into_owned();
    let expected = str::from_utf8(entry)
        .unwrap()
        .replace("price.day\"", "price.daily\"");
    assert_eq!(String::from_utf8(written).unwrap(), expected);
}

#[test]
fn calculations_that_use_each_other_come_to_an_end() {
    let mut source = r#"{"a.f0":{"type":"number","inputs":{"n":"number"},"formula":"n""#.to_owned();
    for index in 1..60 {
        let last = index - 1;
        source += &format!(
            r#"}},"a.f{index}":{{"type":"number","inputs":{{"n":"number"}},"formula":"a.f{last}(n) + a.f{last}(n)""#
        );
    }
    let fields = Fields::from_json((source + "}}").as_bytes()).unwrap();
    let mut evaluation = Evaluation::new(&fields);
    expect(&mut evaluation, "a.f5(1)", "32");
    assert_eq!(
        evaluation.inline("a.f59(1)"),
        FormulaResult::Error(FormulaError::Range)
    );
}

#[test]
fn inputs_that_cannot_be_ones_are_errors() {
    for field in [
        r#""inputs":{"n":"number"}"#,
        r#""inputs":{},"formula":"1""#,
        r#""inputs":{"n":"text"},"formula":"1""#,
        r#""inputs":{"n":"number","n":"date"},"formula":"1""#,
        r#""inputs":{"a.n":"number"},"formula":"1""#,
        r#""inputs":{"N":"number"},"formula":"1""#,
    ] {
        let source = format!(r#"{{"a.f":{{"type":"number",{field}}}}}"#);
        assert!(Fields::from_json(source.as_bytes()).is_err(), "{field}");
    }
}
