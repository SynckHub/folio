//! Calculates Excel files again and compares every formula with the result that
//! Excel saved: `compare [-v] file.xlsx…`

use std::{
    collections::BTreeMap,
    panic::AssertUnwindSafe,
    time::{Duration, Instant},
};

use ironcalc::import::{Imported, read_xlsx};
use ironcalc_base::{Model, cell::CellValue, clock::at_time, expressions::utils::number_to_column};

struct Report {
    formulas: usize,
    /// Cells that differ after calculating the whole file, and by how much.
    different: Vec<String>,
    /// Formulas that differ on the values Excel saved.
    disagree: Vec<String>,
    kinds: BTreeMap<&'static str, usize>,
    text: String,
}

fn close(a: f64, b: f64, tolerance: f64) -> bool {
    (a - b).abs() <= tolerance * a.abs().max(b.abs()).max(1.)
}

fn same(a: &CellValue, b: &CellValue, tolerance: f64) -> bool {
    match (a, b) {
        (CellValue::Number(a), CellValue::Number(b)) => close(*a, *b, tolerance),
        // An empty text and an empty cell look the same.
        (CellValue::None, CellValue::String(s)) | (CellValue::String(s), CellValue::None) => {
            s.is_empty()
        }
        (CellValue::String(a), CellValue::String(b)) => a.trim() == b.trim(),
        _ => a == b,
    }
}

fn compare(path: &str) -> Result<Report, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let start = Instant::now();
    let file = read_xlsx(&bytes, "file", "en", "UTC").map_err(|e| e.to_string())?;
    let read = start.elapsed();
    let time = chrono::DateTime::parse_from_rfc3339(&file.workbook.metadata.last_modified);
    match time {
        Ok(time) => at_time(time.timestamp_millis(), || compare_file(file, read)),
        Err(_) => compare_file(file, read),
    }
}

fn compare_file(file: Imported, read: Duration) -> Result<Report, String> {
    let names: Vec<_> = file
        .workbook
        .worksheets
        .iter()
        .map(|s| s.name.clone())
        .collect();
    let tables: Vec<_> = file
        .sheets
        .iter()
        .flat_map(|s| s.sensitivity_tables.clone())
        .collect();
    let saved = Model::from_workbook(file.workbook.clone(), "en")?;
    let mut model = Model::from_workbook(file.workbook, "en")?;
    let name = |(sheet, row, column): (u32, i32, i32)| {
        format!(
            "{}!{}{row}",
            names[sheet as usize],
            number_to_column(column).unwrap()
        )
    };
    let get = |model: &Model, (sheet, row, column): (u32, i32, i32)| {
        model.get_cell_value_by_index(sheet, row, column).unwrap()
    };
    let show = |value: &CellValue| match value {
        CellValue::None => "nothing".into(),
        CellValue::Number(n) => format!("{n}"),
        CellValue::String(s) => format!("{s:?}"),
        CellValue::Boolean(b) => format!("{b}"),
    };
    let disagree = model
        .formulas_that_disagree()
        .into_iter()
        .filter(|(cell, now)| !same(&get(&saved, *cell), now, 1e-9))
        .map(|(cell, now)| {
            let formula = saved
                .get_cell_formula(cell.0, cell.1, cell.2)
                .unwrap()
                .unwrap();
            format!(
                "{} {formula}: saved {}, now {}",
                name(cell),
                show(&get(&saved, cell)),
                show(&now)
            )
        })
        .collect();
    let start = Instant::now();
    let loops = sheet_excel::intended_loops(&saved, &mut model, file.repeats_loops);
    let started = loops.iter().filter(|(_, start)| start.is_some()).count();
    let loops = loops.len();
    let kept: usize = file.sheets.iter().map(|s| s.kept_values.len()).sum();
    model.set_sensitivity_tables(tables.clone());
    model.evaluate();
    let evaluate = start.elapsed();
    // What was calculated must agree with itself, loops too.
    let unsettled: Vec<_> = model
        .formulas_that_disagree()
        .into_iter()
        .filter(|(cell, now)| !same(&get(&model, *cell), now, 1e-9))
        .map(|(cell, now)| {
            format!(
                "{} holds {}, gives {}",
                name(cell),
                show(&get(&model, cell)),
                show(&now)
            )
        })
        .collect();
    let mut report = Report {
        formulas: 0,
        different: Vec::new(),
        disagree,
        kinds: BTreeMap::new(),
        text: format!(
            "read {read:.1?}, calculated {evaluate:.1?}, {loops} loops ({started} from saved) {:?}, {kept} kept, {} sensitivity tables",
            model.loop_result(),
            tables.len()
        ) + &if unsettled.is_empty() {
            String::new()
        } else {
            format!(
                "; NOT SETTLED {}: {:?}",
                unsettled.len(),
                &unsettled[..unsettled.len().min(3)]
            )
        },
    };
    for cell in saved.get_all_cells() {
        let at = (cell.index, cell.row, cell.column);
        let formula = saved.get_cell_formula(at.0, at.1, at.2).unwrap();
        let in_table = tables.iter().any(|t| {
            t.sheet == at.0
                && (t.row..=t.last_row).contains(&at.1)
                && (t.column..=t.last_column).contains(&at.2)
        });
        if formula.is_none() && !in_table {
            continue;
        }
        report.formulas += 1;
        let (before, now) = (get(&saved, at), get(&model, at));
        // Excel stops repeating at a change of 0.001, and what is left of large
        // numbers that cancel each other is rounding.
        if same(&before, &now, if loops > 0 { 1e-5 } else { 1e-7 }) {
            continue;
        }
        let kind = match &now {
            CellValue::String(s) if s.starts_with('#') => "error now",
            _ if in_table => "sensitivity table",
            _ => "value",
        };
        *report.kinds.entry(kind).or_default() += 1;
        report.different.push(format!(
            "{} {}: saved {}, now {}",
            name(at),
            formula.unwrap_or_else(|| "(table)".into()),
            show(&before),
            show(&now)
        ));
    }
    Ok(report)
}

fn main() {
    let mut files: Vec<String> = std::env::args().skip(1).collect();
    let verbose = files.first().is_some_and(|f| f == "-v");
    if verbose {
        files.remove(0);
    }
    let (mut whole, mut formulas, mut different, mut failed, mut disagree) = (0, 0, 0, 0, 0);
    for file in &files {
        let short = file.rsplit('/').next().unwrap();
        match std::panic::catch_unwind(AssertUnwindSafe(|| compare(file))) {
            Ok(Ok(report)) => {
                formulas += report.formulas;
                different += report.different.len();
                disagree += report.disagree.len();
                whole += usize::from(report.different.is_empty());
                if verbose || !report.different.is_empty() || !report.disagree.is_empty() {
                    println!(
                        "{short}: {} of {} differ {:?}, {} disagree; {}",
                        report.different.len(),
                        report.formulas,
                        report.kinds,
                        report.disagree.len(),
                        report.text
                    );
                }
                let most = if verbose { 40 } else { 3 };
                for line in report.disagree.iter().take(most) {
                    println!(
                        "    disagrees: {}",
                        line.chars().take(300).collect::<String>()
                    );
                }
                if report.disagree.is_empty() || verbose {
                    for line in report.different.iter().take(most) {
                        println!("    {}", line.chars().take(300).collect::<String>());
                    }
                }
            }
            Ok(Err(error)) => {
                failed += 1;
                println!("{short}: NOT OPENED: {error}");
            }
            Err(_) => {
                failed += 1;
                println!("{short}: CRASHED");
            }
        }
    }
    println!(
        "{} files: {whole} agree in full, {failed} failed. {formulas} formulas: {different} differ, \
         {disagree} disagree on the saved values",
        files.len()
    );
}
