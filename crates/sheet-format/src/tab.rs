use crate::section::{Problem, Section};

/// A tab: its sections, one after another.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tab {
    pub parts: Vec<Part>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    /// The empty lines before a section or after it.
    Space(String),
    /// A section, and its text as it is in the file. A change to the section
    /// writes it anew.
    Section(Box<Section>, String),
    /// What cannot be read as a section stays as it is, also words outside of
    /// the sections.
    Broken(String, Problem),
}

impl Tab {
    pub fn parse(text: &str) -> Self {
        let mut parts = Vec::new();
        // Where what is outside of the sections starts, and its line.
        let mut plain = 0;
        let mut first_line = 0;
        let mut start = None;
        let lines = lines(text);
        for (index, &(from, line)) in lines.iter().enumerate() {
            let trimmed = line.trim();
            match start {
                None if line.starts_with(":::") && line.trim_end().len() > 3 => {
                    outside(&text[plain..from], first_line, &mut parts);
                    start = Some((index, from));
                }
                Some((first, begin)) => {
                    let ends = trimmed == ":::";
                    // The next section starts where this one forgot to end.
                    let next = line.starts_with(":::") && !ends;
                    if ends || next {
                        let end = if ends { from + line.len() } else { from };
                        let last = if ends { index + 1 } else { index };
                        parts.push(section(&lines[first..last], first, &text[begin..end]));
                        start = next.then_some((index, from));
                        plain = end;
                        first_line = last;
                    }
                }
                None => {}
            }
        }
        if let Some((first, begin)) = start {
            parts.push(section(&lines[first..], first, &text[begin..]));
        } else {
            outside(&text[plain..], first_line, &mut parts);
        }
        Self { parts }
    }

    pub fn text(&self) -> String {
        self.parts.iter().map(Part::text).collect()
    }

    pub fn sections(&self) -> impl Iterator<Item = &Section> {
        self.parts.iter().filter_map(|part| match part {
            Part::Section(section, _) => Some(&**section),
            _ => None,
        })
    }

    pub fn problems(&self) -> impl Iterator<Item = &Problem> {
        self.parts.iter().filter_map(|part| match part {
            Part::Broken(_, problem) => Some(problem),
            _ => None,
        })
    }
}

impl Part {
    pub fn text(&self) -> &str {
        match self {
            Part::Space(text) | Part::Section(_, text) | Part::Broken(text, _) => text,
        }
    }

    /// A section in the standard spelling.
    pub fn new(section: Section, newline: &str) -> Self {
        let text = section.write(newline);
        Part::Section(Box::new(section), text)
    }

    /// What reading a new section from its text would give, without the text. The cells, which
    /// are most of it, are not in the text that this makes.
    pub fn read_back(mut section: Section) -> Self {
        let read = |section: &Section| Tab::parse(&section.write("\n")).parts.remove(0);
        #[cfg(debug_assertions)]
        let whole = read(&section);
        let cells = section.take_cells();
        let mut part = read(&section);
        if let Part::Section(there, text) = &mut part {
            text.clear();
            there.put_cells(cells);
            there.read_values_back();
            #[cfg(debug_assertions)]
            assert!(matches!(&whole, Part::Section(whole, _) if whole == there));
        } else {
            // It cannot be read, and its text, with all that it holds, says so.
            section.put_cells(cells);
            part = read(&section);
        }
        part
    }
}

/// Adds what stands outside of the sections from this line on, from 0.
fn outside(text: &str, first: usize, parts: &mut Vec<Part>) {
    let is_blank = |line: &&str| line.trim().is_empty();
    let before = text.split_inclusive('\n').take_while(is_blank);
    let (count, start) = before.fold((0, 0), |(count, at), line| (count + 1, at + line.len()));
    let words = &text[start..];
    let after = words.split_inclusive('\n').rev().take_while(is_blank);
    let end = words.len() - after.map(str::len).sum::<usize>();
    let mut space = |text: &str| {
        if !text.is_empty() {
            parts.push(Part::Space(text.into()));
        }
    };
    space(&text[..start]);
    if words.is_empty() {
        return;
    }
    let message =
        "this is outside of the sections: write `::: text Name` above it and `:::` under it";
    let problem = Problem {
        line: first + count + 1,
        message: message.into(),
    };
    parts.push(Part::Broken(words[..end].into(), problem));
    if end < words.len() {
        parts.push(Part::Space(words[end..].into()));
    }
}

fn section(lines: &[(usize, &str)], first: usize, text: &str) -> Part {
    let lines: Vec<_> = lines
        .iter()
        .map(|(_, line)| line.trim_end_matches(['\r', '\n']))
        .collect();
    match Section::parse(&lines) {
        Ok(section) => Part::Section(Box::new(section), text.into()),
        Err((line, message)) => Part::Broken(
            text.into(),
            Problem {
                line: first + line + 1,
                message,
            },
        ),
    }
}

/// The lines with where they start, each with its ending.
fn lines(text: &str) -> Vec<(usize, &str)> {
    let mut at = 0;
    text.split_inclusive('\n')
        .map(|line| {
            let start = at;
            at += line.len();
            (start, line)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Attribute, Input, Look};

    const SALE: &str = r##"::: text Introduction
# Completion statement

Payments due to the sellers on completion.
:::

::: grid Sellers {rows=4 columns=4 freeze=A2}
A {width=180}
C:D {format="£#,##0.00" width=140}
1:1 {bold fill=#f0f4fa}
B2:B3 {scale="#f8696b #ffeb84 50% #63be7b"}
A2 {link="https://example.org/?a=b"}
C2:C4 {color=#ff0000} when C2<0
2:4 {bold} when $A2="when"

name Price = C2
C2:C3 = B2*Terms!$B$1
array D2:D3 = B2:B3*2
loop C2:C3 {start=5}
vary B3:C4 {across=B1}
check C4 = SUM(Payments[Amount])

| Seller | Shares | Payment | Escrow
| Anna Ruiz | 4000 | | =C2*Terms!$B$2
|
| Total | =SUM(B2:B3) | '12 | a\|b\\c\nd
:::

::: table Payments
Date {date}
Client
Status {choice="Open, Paid"}
Amount {number format="£#,##0.00"}
Tax = Amount * 0.2
Total {format="0.00"} = Amount + Tax
Risk {choice="Low, High"} ? How "risky" is {it} = [Client]?  Say why | not.
Law {bold} ? Which law, {if any} when it is not said?
Paper {file}
Law {color=#ff0000} when Law=""
Amount {color=#ff0000} when Amount<0
{fill=#fff2cc} when Status="Open"
check Amount > 0

| 2026-11-03 | Alder | Paid | 1250 | Low | | a/b.pdf
| 2026-11-05 | '=x | | 96.4 | | | |
:::
::: report Open by client
Due {format="£#,##0.00"}
Due {bold} when Due>1000
[across] {bold} when across=1
[Yes / no?] {italic} when 1
{strike} when Due=0
across Month

select Client, sum(Total) as Due
from Payments
group by Client
:::

::: chart Sales
[window Open by client] {show=stacked title="Due"}
[window Sale!A1:C4] {width=600 height=300}
  [series C2:C4] {show=line}
:::

::: buttons Which
Sales[Day] by year = 2026
Sales[Client]
:::
"##;

    #[test]
    fn a_tab_in_the_standard_spelling_is_written_the_same() {
        for text in [SALE.to_string(), SALE.replace('\n', "\r\n")] {
            let tab = Tab::parse(&text);
            assert_eq!(tab.problems().next(), None);
            assert_eq!(tab.sections().count(), 6);
            assert_eq!(tab.text(), text);
            let newline = if text.contains('\r') { "\r\n" } else { "\n" };
            let again: String = tab
                .parts
                .iter()
                .map(|part| match part {
                    Part::Section(section, _) => section.write(newline),
                    part => part.text().into(),
                })
                .collect();
            assert_eq!(again, text);
        }
    }

    #[test]
    fn what_a_section_holds() {
        let tab = Tab::parse(SALE);
        let sections: Vec<_> = tab.sections().collect();
        let (Section::Grid(grid), Section::Table(table)) = (sections[1], sections[2]) else {
            panic!()
        };
        assert_eq!((grid.rows, grid.columns, grid.freeze), (4, 4, Some((2, 1))));
        assert_eq!(grid.cells[3][3], Input::Text("a|b\\c\nd".into()));
        assert_eq!(grid.cells[3][2], Input::Text("12".into()));
        assert_eq!(grid.loops[0].1, Some(5.0));
        assert_eq!(grid.rules[1].when, "$A2=\"when\"");
        // A question can hold any of the words.
        assert_eq!(
            table.columns[7].question.as_deref(),
            Some("Which law, {if any} when it is not said?")
        );
        assert_eq!(table.rules[0].of.as_deref(), Some("Law"));
        assert_eq!(table.rules[2].of, None);
        assert_eq!(table.records[1][1], Input::Text("=x".into()));
        assert_eq!(
            table.records[0][0],
            Input::Number(46329.0, Some("yyyy-mm-dd".into()))
        );
        assert_eq!(table.columns[5].look.get(Attribute::Format), Some("0.00"));
        assert_eq!(table.columns[5].formula.as_deref(), Some("Amount + Tax"));
    }

    #[test]
    fn a_section_that_cannot_be_read_stays_as_it_is() {
        for (text, line, part) in [
            ("\n::: grid\n| 1\n:::\n", 2, "name"),
            ("a\n\n:::\n", 1, "outside of the sections"),
            ("::: text X\na\n", 1, "no end"),
            ("::: chart X\nline\n:::\n", 2, "`line` is not a chart"),
            ("::: buttons X\nStatus\n:::\n", 2, "names no column"),
            ("::: chart X\n[text]\n  A\n:::\n", 2, "is not a chart"),
            ("::: grid X\nloop B2 {stat=1}\n:::\n", 2, "`stat=1`"),
            ("::: grid X\n| 1\n", 1, "no end"),
            ("::: grid X\nhello\n:::\n", 2, "`hello`"),
            ("::: table T\nA\nB\n\n| 1 | 2 | 3\n:::\n", 5, "3 values"),
            ("::: table T\nA\na\n:::\n", 3, "two columns"),
            ("::: report O\nfrom X\n:::\n", 2, "`select`"),
            (
                "::: report O\n? \n---\nWhy\n:::\n",
                2,
                "question is missing",
            ),
            (
                "::: report O\nchart pie\nselect 1\n:::\n",
                2,
                "a section of its own",
            ),
            ("::: report O\nacross\nselect 1\n:::\n", 2, "across Month"),
            ("::: report O\n= A!B2\n+ 1\n:::\n", 3, "one line"),
            ("::: grid X\nA1 = \n:::\n", 2, "missing"),
            ("::: grid X\nA1 {bold} when\n:::\n", 2, "missing"),
            ("::: grid X\nA1 {bold} whenever A1\n:::\n", 2, "whenever"),
            (
                "::: table T\nA\nB {number} ? \n:::\n",
                3,
                "question is missing",
            ),
            ("::: table T\nA {file} ? B\n:::\n", 2, "holds files"),
            ("::: table T\n?\nA\n:::\n", 2, "question is missing"),
            (
                "::: table T\n? All, in [B]\n? More\nA\n:::\n",
                3,
                "one question",
            ),
            (
                "::: table T\nA\n? All, in [B]\n:::\n",
                3,
                "before the columns",
            ),
        ] {
            let tab = Tab::parse(text);
            let problem = tab.problems().next().expect(text);
            assert_eq!(problem.line, line, "{text}: {problem:?}");
            assert!(problem.message.contains(part), "{text}: {problem:?}");
            assert_eq!(tab.text(), text);
        }
    }

    #[test]
    fn a_record_has_a_place_for_each_column() {
        use crate::Miscount;
        // Two columns to type in.
        let table = |record: &str| {
            let text = format!("::: table T\nA\nB = A\nC {{number}}\n\n| x | 1\n{record}\n:::\n");
            let tab = Tab::parse(&text);
            let Some(Section::Table(table)) = tab.sections().next().cloned() else {
                panic!("{tab:?}")
            };
            let written = Section::Table(table.clone()).write("\n");
            assert!(
                !format!("{:?}", Tab::parse(&written)).contains("Record"),
                "{written}"
            );
            let written = written.lines().rev().nth(1).unwrap().to_string();
            let places = table.miscounts.first().map(|miscount| match miscount {
                Miscount::Record {
                    record: 2,
                    places,
                    columns: 2,
                    more: 0,
                } => *places,
                miscount => panic!("{miscount:?}"),
            });
            (places, written)
        };
        for (record, places, written) in [
            ("| a | 2", None, "| a | 2"),
            ("|a|2|", None, "| a | 2"),
            ("| a | |", None, "| a | |"),
            ("| | |", None, "| | |"),
            ("| | 2", None, "| | 2"),
            ("| a\\  |", Some(1), "| a\\  | |"),
            ("| \u{a0}a | 2\u{a0}", None, "| \u{a0}a | 2\u{a0}"),
            ("| a", Some(1), "| a | |"),
            ("| a |", Some(1), "| a | |"),
            ("|", Some(0), "| | |"),
            ("| a | 2 | |", Some(3), "| a | 2"),
        ] {
            assert_eq!(table(record), (places, written.to_string()), "{record}");
        }
        // The questions at the end need none before they are answered.
        for (record, is_right) in [("| a", false), ("| a | b", true), ("| a | b | c | d", true)] {
            let text = format!("::: table T\nQ ? 1?\nA\nR ? 2?\nS ? 3?\n\n{record}\n:::\n");
            let tab = Tab::parse(&text);
            let miscounts = tab.sections().next().unwrap().miscounts();
            assert_eq!(miscounts.is_empty(), is_right, "{record}");
        }
    }

    #[test]
    fn more_than_the_size_says_is_noted() {
        use crate::Miscount::{Columns, Rows};
        for (options, expected) in [
            ("", vec![]),
            (" {rows=3 columns=2}", vec![]),
            (" {rows=9 columns=9}", vec![]),
            (" {rows=2 columns=2}", vec![Rows { said: 2, has: 3 }]),
            (" {columns=1}", vec![Columns { said: 1, has: 2 }]),
        ] {
            let tab = Tab::parse(&format!("::: grid X{options}\n| 1\n| 2 | 3 |\n|\n:::\n"));
            let Some(Section::Grid(grid)) = tab.sections().next() else {
                panic!("{tab:?}")
            };
            assert_eq!(grid.miscounts, expected, "{options}");
        }
    }

    /// Lines begin with words that names can begin with too.
    #[test]
    fn a_column_can_have_any_name() {
        let names = [
            "Select",
            "select",
            "With",
            "check",
            "check digit",
            "Check",
            "across",
            "across all",
            "chart",
            "chart line",
            "loop",
            "name",
            "table",
            "Order",
            "when",
            "a when b",
        ];
        for name in names {
            let look = Look::parse("{bold}", |_| true).unwrap();
            let rules: Vec<_> = [Some(name.to_string()), None]
                .into_iter()
                .map(|of| crate::Rule {
                    of,
                    look: look.clone(),
                    when: "when=1".into(),
                })
                .collect();
            let column = |formula: Option<&str>, look: &Look| crate::Column {
                name: name.into(),
                look: look.clone(),
                formula: formula.map(Into::into),
                question: None,
            };
            let asked = |look: &Look| crate::Column {
                question: Some("Is 1 = {2} or |3? [A]".into()),
                ..column(None, look)
            };
            for column in [
                column(None, &look),
                column(None, &Look::default()),
                column(Some("1+1"), &look),
                column(Some("1+1"), &Look::default()),
                asked(&look),
                asked(&Look::default()),
            ] {
                let table = Section::Table(crate::Table {
                    name: "T".into(),
                    columns: vec![column],
                    rules: rules.clone(),
                    checks: vec!["1=1".into()],
                    ..Default::default()
                });
                assert_eq!(
                    Tab::parse(&table.write("\n")).sections().next(),
                    Some(&table)
                );
            }
            let report = crate::Report {
                name: "R".into(),
                columns: vec![(name.into(), look)],
                rules,
                sql: "select \"Select\"\nfrom T".into(),
                ..Default::default()
            };
            let drawn = crate::Report {
                across: Some(name.into()),
                sql: String::new(),
                formula: Some("A!A1:B2".into()),
                ..report.clone()
            };
            for report in [report, drawn].map(Section::Report) {
                assert_eq!(
                    Tab::parse(&report.write("\n")).sections().next(),
                    Some(&report)
                );
            }
        }
        let tab = Tab::parse("::: table T\ncheck {number}\ncheck Amount>{0}\n:::\n");
        let Some(Section::Table(table)) = tab.sections().next() else {
            panic!("{tab:?}")
        };
        assert_eq!((table.columns.len(), table.checks.len()), (1, 1));
    }

    #[test]
    fn a_section_without_an_end_leaves_the_next_one_whole() {
        let tab = Tab::parse("::: grid X\n| 1\n::: grid Y\n| 2\n:::\nafter");
        assert!(matches!(tab.parts[0], Part::Broken(..)));
        assert!(matches!(&tab.parts[1], Part::Section(section, _) if section.name() == "Y"));
        assert_eq!(tab.parts[2].text(), "after");
    }

    #[test]
    fn spelling_is_forgiven() {
        let tab = Tab::parse("::: grid X\n  |a|b |\n\n| 1,5 |\nc3 {bold}\n| =1 |2 | 3||\n:::");
        let Some(Section::Grid(grid)) = tab.sections().next() else {
            panic!("{tab:?}")
        };
        assert_eq!((grid.rows, grid.columns), (3, 3));
        let written =
            "::: grid X {rows=3 columns=3}\nC3 {bold}\n\n| a | b\n| 1,5\n| =1 | 2 | 3\n:::\n";
        assert_eq!(Section::Grid(grid.clone()).write("\n"), written);
    }

    fn input() -> impl proptest::strategy::Strategy<Value = Input> {
        use proptest::prelude::*;
        prop_oneof![
            3 => Just(Input::Empty),
            3 => "[-=' \\\\|0-9a-zé\n\t.,%£*_~^`]{0,8}".prop_map(|text| match text.as_str() {
                "" => Input::Empty,
                _ => Input::Text(text),
            }),
            2 => any::<i32>().prop_map(|n| Input::Number(f64::from(n) / 100.0, None)),
            1 => any::<bool>().prop_map(Input::Boolean),
            1 => "[A-Z(][-+*A-Z0-9(),\"\\\\| ]{0,8}[0-9)]".prop_map(Input::Formula),
        ]
    }

    proptest::proptest! {
        #[test]
        fn any_text_is_kept(text in "([:`|{} a-z=\r]{0,8}\n){0,8}(::: grid X|:::)?") {
            proptest::prop_assert_eq!(Tab::parse(&text).text(), text);
        }

        #[test]
        fn cells_are_read_as_they_were_written(
            cells in proptest::collection::vec(proptest::collection::vec(input(), 0..5), 0..5),
            marks in proptest::collection::vec((0usize..5, 0usize..5, 1u8..=255), 0..4),
        ) {
            let mut grid = crate::Grid { name: "X".into(), cells, ..Default::default() };
            for row in &mut grid.cells {
                while row.last() == Some(&Input::Empty) { row.pop(); }
            }
            while grid.cells.last().is_some_and(Vec::is_empty) { grid.cells.pop(); }
            for (row, column, bits) in marks {
                let cell = grid.cells.get(row).and_then(|row| row.get(column));
                let has_words = |cell: &&Input| cell.as_text().is_none_or(|t| !t.trim().is_empty());
                if cell.filter(has_words).is_some_and(|cell| *cell != Input::Empty) {
                    let place = (row as u32 + 1, column as u32 + 1);
                    let mut marks = crate::Emphasis::from_bits(bits) - crate::Emphasis::SUPERSCRIPT;
                    if cell.is_some_and(|cell| cell.as_text().is_none_or(|t| t.contains(['`', ' ', '\n', '\t']))) {
                        marks = marks - crate::Emphasis::CODE;
                    }
                    if !marks.is_none() { grid.marks.insert(place, marks); }
                }
            }
            grid.rows = grid.cells.len().max(1) as u32;
            grid.columns = grid.cells.iter().map(Vec::len).max().unwrap_or(0).max(1) as u32;
            let section = Section::Grid(grid);
            let text = section.write("\n");
            let tab = Tab::parse(&text);
            proptest::prop_assert_eq!(tab.sections().next(), Some(&section), "{}", text);
            proptest::prop_assert_eq!(tab.sections().next().unwrap().write("\n"), text);
        }
    }
}
