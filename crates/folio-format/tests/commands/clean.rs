use folio_format::{
    Fields,
    commands::{Selection, clean_up},
    parse,
};

fn clean(source: &str, fields: &[(&str, &str)], range: (usize, usize)) -> (String, String) {
    let mut all = Fields::default();
    for (name, value) in fields {
        all.set(name, value).unwrap();
    }
    let (anchor, head) = range;
    let at = [Selection { anchor, head }];
    let done = clean_up(&parse(source), &all, &at, true, true);
    let text = done.change.apply(source);
    // What is clean stays as it is.
    let again = clean_up(
        &parse(&text),
        &done.fields,
        &[Selection { anchor: 0, head: 0 }],
        true,
        true,
    );
    if anchor == head {
        assert_eq!(again.change.apply(&text), text);
        assert_eq!(again.fields, done.fields);
    }
    let said = done
        .fields
        .iter()
        .filter_map(|(name, _)| Some(format!("{name}: {}", done.fields.value(name)?)));
    (text, said.collect::<Vec<_>>().join("\n"))
}

const NONE: (usize, usize) = (0, 0);

#[test]
fn a_document_loses_the_looks_that_nobody_chose() {
    let fields = [
        ("font_size", "11"),
        ("paragraph_spacing", "8"),
        ("line_spacing", "1.15"),
        ("paragraph", "align=justify"),
    ];
    for (source, clean_one) in [
        // Another font, almost the size, almost black, almost the space.
        ("Pay {font=Verdana size=10.5 color=#1d2021}", "Pay"),
        ("Pay {below=6 line-spacing=1.08 align=left}", "Pay"),
        ("Pay {indent=0.4 fill=#ffffff}", "Pay"),
        (
            "[Pay]{font=Calibri} [**now**]{size=11 color=#111}",
            "Pay **now**",
        ),
        ("**Pay** [**now**]{font=Calibri}", "**Pay now**"),
        ("~~***x***~~", "***~~x~~***"),
        // What one sees at once.
        (
            "[Late]{color=red font=Calibri} {below=0}",
            "[Late]{color=red} {below=0}",
        ),
        (
            "Title {size=24 align=center above=30 font=Calibri}",
            "Title {size=24 align=center above=30}",
        ),
        (
            "Quoted {indent=2,2 line-spacing=2}",
            "Quoted {indent=2,2 line-spacing=2}",
        ),
        (
            "let x {font=\"Courier New\"}",
            "let x {font=\"Courier New\"}",
        ),
        (
            "Black in [red]{color=red}, [not]{color=black} {color=red}",
            "Black in red, [not]{color=black} {color=red}",
        ),
        (
            "#. Due {start=3 #due font=Verdana}",
            "#. Due {start=3 #due}",
        ),
        (
            "Name	Date {tabs=\"8 center\"}",
            "Name	Date {tabs=\"8 center\"}",
        ),
        // Without the piece this would be a number.
        ("[1. Pay]{font=Verdana}", "[1. Pay]{font=Verdana}"),
    ] {
        let (text, said) = clean(&format!("{source}\r\n"), &fields, NONE);
        assert_eq!(text, format!("{clean_one}\r\n"), "{source}");
        assert_eq!(said.lines().count(), 4, "{source}: {said}");
    }
}

#[test]
fn a_table_keeps_its_lines_and_colors() {
    let source = "| [**Term**]{size=11 font=Arial} {lines=rows padding=2,5 font=Calibri size=10} | **To** {fill=#1f4e79 color=#ffffff}\n\
                  | One {color=#222222 fill=#ffffff} | [two]{color=red} {align=right vertical=middle}\n\
                  | Dark {color=#222222} | | {fill=black}\n";
    let (text, _) = clean(source, &[], NONE);
    assert_eq!(
        text,
        "| **Term** {lines=rows padding=2,5 size=10} | **To** {fill=#1f4e79 color=#ffffff}\n\
         | One | [two]{color=red} {align=right vertical=middle}\n\
         | Dark {color=#222222} | | {fill=black}\n"
    );
}

#[test]
fn what_most_lines_have_is_said_once() {
    let line = |words: &str| {
        format!(
            "{} {{font=Georgia size=11 below=6{words}}}\n",
            "Word ".repeat(9).trim()
        )
    };
    let source = format!(
        "# One {{size=20 color=blue}}\n{}{}{}# Two {{size=20 color=blue}}\nLast\n",
        line(""),
        line(" color=red"),
        line("")
    );
    let words = "Word ".repeat(9);
    let words = words.trim();
    let (text, said) = clean(&source, &[], NONE);
    assert_eq!(
        text,
        format!("# One\n{words}\n{words} {{color=red}}\n{words}\n# Two\nLast\n")
    );
    assert_eq!(
        said,
        "font: Georgia\nfont_size: 11\nparagraph_spacing: 6\nheading_1: color=blue size=20"
    );
}

#[test]
fn only_the_selected_lines_are_cleaned() {
    let source = "One {font=Georgia}\nTwo {font=Georgia}\nThree {font=Georgia}\n";
    let two = source.find("Two").unwrap();
    let (text, said) = clean(source, &[], (two, two + 3));
    assert_eq!(text, "One {font=Georgia}\nTwo\nThree {font=Georgia}\n");
    assert_eq!(said, "");
}
