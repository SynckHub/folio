//! Opens Excel files as workbooks of ours and prints what differs:
//! `convert [-v] [-o folder] file.xlsx…`

use std::{fs, panic::AssertUnwindSafe, path::Path, time::Instant};

fn main() {
    let mut files: Vec<String> = std::env::args().skip(1).collect();
    let verbose = files.first().is_some_and(|file| file == "-v");
    if verbose {
        files.remove(0);
    }
    let folder = (files.first().is_some_and(|file| file == "-o")).then(|| {
        files.remove(0);
        files.remove(0)
    });
    for file in &files {
        let short = Path::new(file).file_name().unwrap().to_string_lossy();
        let bytes = fs::read(file).unwrap();
        let start = Instant::now();
        let result =
            std::panic::catch_unwind(AssertUnwindSafe(|| sheet_excel::import(&bytes, &|_| false)));
        let time = start.elapsed();
        match result {
            Ok(Ok(import)) => {
                let sheet_excel::Import {
                    mut book,
                    report,
                    pictures,
                    ..
                } = import;
                println!(
                    "{short}: {} formulas: {} differ; {time:.1?}",
                    report.formulas,
                    report.different.len()
                );
                for note in &report.notes {
                    println!(
                        "    {}",
                        format!("{note:?}").chars().take(200).collect::<String>()
                    );
                }
                let most = if verbose { 1000 } else { 5 };
                for d in report.different.iter().take(most) {
                    println!("    {} {}: {} -> {}", d.place, d.formula, d.excel, d.here);
                }
                let start = Instant::now();
                let tabs = book.files().unwrap();
                let size: usize = tabs.iter().map(|tab| tab.text.len()).sum();
                let again = sheet_core::Book::open(&tabs);
                println!(
                    "    {size} bytes of text, written and read in {:.1?}",
                    start.elapsed()
                );
                let broken = again.doc().tabs.iter().flat_map(|tab| &tab.blocks);
                for block in broken {
                    if let sheet_core::Block::Broken(_, problem) = block {
                        println!("    BROKEN line {}: {}", problem.line, problem.message);
                    }
                }
                // To Excel and back.
                let start = Instant::now();
                let mut folio = sheet_format::Package::default();
                let pictures = pictures.into_iter();
                folio.assets = pictures.map(|(path, bytes)| (path, bytes.into())).collect();
                let there = sheet_excel::export(&book, &folio, &[]).unwrap();
                let time = start.elapsed();
                let back = sheet_excel::import(&there.bytes, &|_| false).unwrap();
                println!(
                    "    BACK {} differ; exported in {time:.1?}",
                    back.report.different.len()
                );
                for loss in &there.losses {
                    println!(
                        "    {}",
                        format!("{loss:?}").chars().take(200).collect::<String>()
                    );
                }
                for d in back.report.different.iter().take(5) {
                    println!(
                        "    back {} {}: {} -> {}",
                        d.place, d.formula, d.excel, d.here
                    );
                }
                let mut back = back.book;
                for (a, b) in tabs.iter().zip(back.files().unwrap()) {
                    let lines = a.text.lines().zip(b.text.lines());
                    let other: Vec<_> = lines.filter(|(a, b)| a != b).collect();
                    if a.text != b.text {
                        println!("    BACK {} is other text: {} lines", a.name, other.len());
                        for (a, b) in other.iter().take(3) {
                            println!("      was {}", a.chars().take(150).collect::<String>());
                            println!("      now {}", b.chars().take(150).collect::<String>());
                        }
                    }
                }
                if let Some(folder) = &folder {
                    let path = Path::new(folder).join(format!("{short}.xlsx"));
                    fs::write(path, &there.bytes).unwrap();
                    for tab in &tabs {
                        let path = Path::new(folder).join(&tab.file);
                        fs::write(path, &tab.text).unwrap();
                    }
                }
            }
            Ok(Err(error)) => println!("{short}: NOT OPENED: {error}"),
            Err(_) => println!("{short}: CRASHED"),
        }
    }
}
