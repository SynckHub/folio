//! How long everyday things take in a workbook: `speed file.xlsx…`
//! Run it with `--profile daily`, or the numbers say nothing.

use sheet_core::Book;
use sheet_format::{Cells, Input};
use std::{fs, path::Path, time::Instant};

fn main() {
    for file in std::env::args().skip(1) {
        println!("{}", Path::new(&file).file_name().unwrap().display());
        let bytes = fs::read(&file).unwrap();
        let import = timed("open the Excel file", || {
            sheet_excel::import(&bytes, &|_| false).unwrap()
        });
        println!("    {} formulas", import.report.formulas);
        let mut book = import.book;
        let folio = sheet_format::Package::default();
        let tabs = timed("write it as text", || book.files().unwrap());
        let size: usize = tabs.iter().map(|tab| tab.text.len()).sum();
        println!("    {} MB", size / 1_000_000);
        let mut book = timed("open that text", || Book::open(&tabs));
        let id = book.doc().sections().next().unwrap().id;
        for (what, row, column) in [
            ("type in B3", 3, 2),
            ("type in B3 again", 3, 2),
            ("type in a cell that nothing reads", 7, 200),
        ] {
            timed(what, || {
                book.change("Type", |book| {
                    book.set_input(
                        id,
                        row,
                        column,
                        Input::Number(43.5 + f64::from(column), None),
                    )
                })
                .unwrap()
            });
        }
        timed("undo", || book.undo());
        timed("write it after that", || book.files().unwrap());
        timed("insert a row", || {
            book.change("Insert", |book| book.insert_rows(id, 5, 1))
                .unwrap()
        });
        timed("undo", || book.undo());
        let (rows, columns) = book.used(id);
        let all = Cells {
            row: 2,
            column: 1,
            last_row: rows,
            last_column: columns,
        };
        timed("sort all of it", || {
            book.change("Sort", |book| book.sort(id, all, &[(1, true)]))
                .err()
        });
        timed("undo", || book.undo());
        timed("save as Excel", || {
            sheet_excel::export(&book, &folio, &[]).unwrap()
        });
    }
}

fn timed<T>(what: &str, act: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let done = act();
    println!("  {:>9.1?}  {what}", start.elapsed());
    done
}
