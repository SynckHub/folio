//! Sheets on paper.
use folio_print::layout_sheet;
use gpui_kit::TestAppContext;

use super::Desk;

struct Paper;

impl folio_format::Resources for Paper {
    fn asset(&self, path: &str) -> std::io::Result<Vec<u8>> {
        Err(std::io::Error::other(path.to_owned()))
    }
}

fn printed(cx: &mut TestAppContext, text: &str) -> folio_print::PrintLayout {
    let mut desk = Desk::open(cx, text);
    let parts = desk.view(|view, window, cx| view.for_print(window, cx));
    layout_sheet(&parts, &Paper).unwrap()
}

#[gpui_kit::test]
fn what_is_wider_than_a_page_is_divided_and_keeps_its_names(cx: &mut TestAppContext) {
    let columns = 1..=30;
    let names: String = columns.clone().map(|at| format!("M{at}\n")).collect();
    let record = |row| {
        let cells: String = columns.clone().map(|at| format!(" | {row}.{at}")).collect();
        format!("| Client {row}{cells}\n")
    };
    let records: String = (1..=45).map(record).collect();
    let layout = printed(
        cx,
        &format!("# Accounts\n\n::: table All\nClient\n{names}\n{records}:::\n"),
    );
    let pages: Vec<Vec<_>> = (0..layout.page_count())
        .map(|page| layout.lines(page).iter().map(|line| line.text.as_str()))
        .map(Iterator::collect)
        .collect();
    let (width, height) = layout.page_size(0);
    assert!(width > height && pages.len() > 2);
    // A page says whose records it has, and of which columns.
    for page in &pages {
        assert!(page.contains(&"Client"), "{page:?}");
        assert!(page.iter().any(|text| text.starts_with("Client ")));
        assert!(page.iter().any(|text| text.starts_with('M')));
    }
    // Each value is on paper once.
    for row in 1..=45 {
        for column in columns.clone() {
            let value = format!("{row}.{column}");
            let count = pages.iter().flatten().filter(|text| **text == value);
            assert_eq!(count.count(), 1, "{value}");
        }
    }
}

#[gpui_kit::test]
fn paper_has_what_one_sees_and_not_what_is_hidden(cx: &mut TestAppContext) {
    let layout = printed(
        cx,
        "::: grid G {rows=9 columns=9}\nB {hidden}\n3:3 {hidden}\nC1 {format=\"0.0%\"}\n\n\
         | Rate | secret | 0.125\n| A text that goes on over the empty cells\n| gone\n| =1/0\n:::\n",
    );
    let texts: Vec<_> = layout.lines(0).iter().map(|line| &line.text).collect();
    let text = "A text that goes on over the empty cells";
    assert_eq!(texts[..5], ["G", "Rate", "12.5%", text, "#DIV/0!"]);
}

/// What lies on the cells is on the page of its cells, and nothing else is in its place.
#[gpui_kit::test]
fn what_lies_on_the_cells_is_on_the_page_of_its_cells(cx: &mut TestAppContext) {
    let layout = printed(
        cx,
        "::: grid G {rows=9 columns=24}\n[window A1:B3] {show=column at=C2:F8 title=Near}\n\
         [window A1:B3] {show=pie at=T2:W8 title=Far}\n[text] {at=C9:D9}\n  Below\n\
         [text] {at=T9:U9}\n  Beside\n\n| Name | Units\n| Alder | 3\n| Birch | 5\n:::\n",
    );
    let has = |page: usize, text: &str| layout.lines(page).iter().any(|line| line.text == text);
    assert_eq!(layout.page_count(), 2);
    for (page, texts) in [["Near", "Below"], ["Far", "Beside"]].iter().enumerate() {
        for text in texts {
            assert!(has(page, text) && !has(1 - page, text), "{text}");
        }
    }
}

#[gpui_kit::test]
fn a_grid_goes_on_paper_as_its_line_says(cx: &mut TestAppContext) {
    let rows: String = (2..=30)
        .map(|row| {
            let cells: String = (1..=30).map(|at| format!(" | x{row}.{at}")).collect();
            format!("|{}\n", cells.trim_start_matches(" |"))
        })
        .collect();
    let mut pages = |paper: &str| -> (Vec<Vec<String>>, (f32, f32)) {
        let text = format!(
            "# Title\n\n::: grid G {{rows=30 columns=30 freeze=A2}}\n{paper}\n\n| Head\n{rows}:::\n"
        );
        let layout = printed(cx, &text);
        let lines = |page| {
            layout
                .lines(page)
                .iter()
                .map(|line| line.text.clone())
                .collect()
        };
        let pages = (0..layout.page_count()).map(lines).collect();
        (pages, layout.page_size(0))
    };
    let has = |page: &Vec<String>, text: &str| page.iter().any(|line| line == text);

    assert!(pages("").0.len() > 1);
    // However small they get.
    let (all, size) = pages("print {fit=page paper=portrait break=\"9 F\"}");
    assert!(all.len() == 1 && size.0 < size.1);
    assert!(has(&all[0], "x2.1") && has(&all[0], "x30.30"));

    // Each page has the names again, and nothing else is printed.
    let (all, _) = pages("print A1:F20 {fit=width break=\"9 15 25 C\"}");
    assert_eq!(all.len(), 3, "{all:?}");
    assert!(
        all.iter()
            .all(|page| has(page, "Head") && !has(page, "Title"))
    );
    for (page, row) in [(0, 8), (1, 9), (1, 14), (2, 15), (2, 20)] {
        assert!(has(&all[page], &format!("x{row}.6")), "{row}");
    }
    assert!(
        !all.iter()
            .any(|page| has(page, "x21.1") || has(page, "x2.7"))
    );

    // A column that starts a page. Without more, an area has no names above it.
    let (all, _) = pages("print B3:F9 {break=D}");
    assert_eq!(all.len(), 2);
    assert!(has(&all[0], "x3.3") && !has(&all[0], "x3.4") && has(&all[1], "x3.4"));
    assert!(
        !all.iter()
            .any(|page| has(page, "Head") || has(page, "x3.1"))
    );
}

#[gpui_kit::test]
fn paper_can_have_the_letters_and_numbers_of_the_cells(cx: &mut TestAppContext) {
    let rows: String = (1..=90).map(|row| format!("| {row}00 | x\n")).collect();
    let text = format!("::: grid G\nprint {{letters}}\n\n{rows}:::\n");
    let layout = printed(cx, &text);
    assert!(layout.page_count() > 1);
    for page in 0..layout.page_count() {
        let lines: Vec<_> = layout
            .lines(page)
            .iter()
            .map(|line| line.text.clone())
            .collect();
        for letter in ["A", "B"] {
            assert_eq!(
                lines.iter().filter(|line| *line == letter).count(),
                1,
                "{lines:?}"
            );
        }
        // The number of each row stands beside what it has.
        for value in lines.iter().filter(|line| line.ends_with("00")) {
            let row = value.trim_end_matches("00");
            let row = if row.is_empty() { value } else { row };
            assert!(lines.iter().any(|line| line == row), "{value} in {lines:?}");
        }
    }
}
