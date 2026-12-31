//! Which loops of formulas an Excel file means to have.

use ironcalc_base::{Model, cell::CellValue};

/// A cell where a loop is intended, `(sheet, row, column)`, and what the loop
/// starts from if that is not zero.
pub type Loop = ((u32, i32, i32), Option<f64>);

/// Finds the loops of a model that holds the values its file was saved with.
/// `repeats` is what the file says about calculating them. Excel takes that
/// setting from the first file opened, so a file may hold calculated loops and
/// say no.
///
/// Some models have more than one solution, or none that can be reached from
/// zero. These start from the value that was saved.
pub fn intended_loops(saved: &Model, model: &mut Model, repeats: bool) -> Vec<Loop> {
    let number = |model: &Model, (sheet, row, column): (u32, i32, i32)| match model
        .get_cell_value_by_index(sheet, row, column)
    {
        Ok(CellValue::Number(number)) => Some(number),
        _ => None,
    };
    let cells = model.find_loops();
    if !repeats
        && !cells
            .iter()
            .any(|cell| number(saved, *cell).is_some_and(|number| number != 0.))
    {
        return Vec::new();
    }
    let mut loops: Vec<Loop> = cells.into_iter().map(|cell| (cell, None)).collect();
    model.set_loop_cells(&loops);
    model.evaluate();
    let same = loops.iter().all(
        |(cell, _)| match (number(saved, *cell), number(model, *cell)) {
            // Excel stops at a change of 0.001.
            (Some(before), Some(now)) => {
                (before - now).abs() <= 1e-5 * before.abs().max(now.abs()).max(100.)
            }
            (None, None) => true,
            _ => false,
        },
    );
    if !same {
        for (cell, start) in &mut loops {
            *start = number(saved, *cell).filter(|number| *number != 0.);
        }
        model.set_loop_cells(&loops);
        model.evaluate();
    }
    loops
}
