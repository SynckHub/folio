//! Finds the number in one cell for which another one shows a result.

use sheet_format::{Area, Input, cell_name};

use crate::{
    book::{Book, Result},
    doc::Id,
    formula::quote,
};

/// How many numbers are tried before it gives up.
const TRIES: usize = 120;

impl Book {
    /// Changes the number in the cell `input` until the formula in a cell gives
    /// `target`, and says what that number is. The input is written as a formula
    /// there would write it. A book where no number does it stays as it was.
    pub fn seek(&mut self, at: (Id, u32, u32), target: f64, input: &str) -> Result<f64> {
        let (id, row, column) = at;
        let here = quote(&self.section(id)?.name);
        if !matches!(self.input(id, row, column), Input::Formula(_)) {
            let cell = cell_name(row, column);
            return Err(format!("{cell} has no formula whose result could change"));
        }
        let place = self.place_of(&format!("{here}!{input}"));
        let place = match place.or_else(|_| self.place_of(input)) {
            Ok((of, Some(Area::Cells(cells)))) if cells.is_single() => {
                (of, cells.row, cells.column)
            }
            _ => return Err(format!("`{input}` is not one cell")),
        };
        let (start, format) = match self.input(place.0, place.1, place.2) {
            Input::Number(number, format) => (number, format),
            Input::Empty => (0., None),
            Input::Formula(_) => {
                return Err(format!("{input} has a formula, so no number is put there"));
            }
            _ => return Err(format!("{input} has no number")),
        };
        self.change("", |book| {
            let mut result = |number: f64| -> Result<Option<f64>> {
                book.change("", |book| {
                    let number = Input::Number(number, format.clone());
                    book.set_input(place.0, place.1, place.2, number)
                })?;
                Ok(match book.value(id, row, column) {
                    Input::Number(result, _) => Some(result),
                    _ => None,
                })
            };
            let found = solve(start, target, &mut result)?;
            found.ok_or_else(|| {
                let cell = cell_name(row, column);
                format!("no number in {input} was found for which {cell} gives that")
            })
        })
    }
}

/// The number for which a function gives `target`, near `start`. The last one
/// that it tries is the one that it finds.
fn solve(
    start: f64,
    target: f64,
    result: &mut impl FnMut(f64) -> Result<Option<f64>>,
) -> Result<Option<f64>> {
    let close = 1e-9 * target.abs().max(1e-3);
    let mut tries = 0;
    let mut off = |number: f64| -> Result<Option<f64>> {
        tries += 1;
        if tries > TRIES || !number.is_finite() {
            return Ok(None);
        }
        let result = result(number)?;
        Ok(result
            .map(|result| result - target)
            .filter(|off| off.is_finite()))
    };
    let Some(first) = off(start)? else {
        return Ok(None);
    };
    if first.abs() <= close {
        return Ok(Some(start));
    }
    // Steps away on both sides, each longer, until the target is between two.
    let mut step = if start == 0. { 1. } else { start.abs() / 100. };
    let mut ends = [(start, first); 2];
    let mut stuck = [false; 2];
    let mut between = None;
    while between.is_none() && stuck != [true; 2] {
        for (side, sign) in [(0, 1.), (1, -1.)] {
            if stuck[side] {
                continue;
            }
            let (last, last_off) = ends[side];
            let mut reach = step;
            // Not past the place where the formula has no result any more.
            let next = loop {
                let number = last + sign * reach;
                match off(number)? {
                    Some(off) => break Some((number, off)),
                    None if reach > step / 1e3 => reach /= 4.,
                    None => break None,
                }
            };
            let Some(next) = next else {
                stuck[side] = true;
                continue;
            };
            ends[side] = next;
            if next.1.abs() <= close || next.1.signum() != last_off.signum() {
                between = Some(((last, last_off), next));
                break;
            }
        }
        step *= 2.;
    }
    let Some((mut low, mut high)) = between else {
        return Ok(None);
    };
    // Between the two: along the line that joins them, and by halves where that
    // does not come closer.
    let mut best = if low.1.abs() < high.1.abs() {
        low
    } else {
        high
    };
    let mut by_half = false;
    while best.1.abs() > close {
        let line = low.0 - low.1 * (high.0 - low.0) / (high.1 - low.1);
        let half = low.0 + (high.0 - low.0) / 2.;
        let next = if by_half { half } else { line };
        by_half = !by_half;
        if next == low.0 || next == high.0 {
            if next == half {
                break;
            }
            continue;
        }
        let Some(there) = off(next)? else { break };
        if there.abs() < best.1.abs() {
            best = (next, there);
        }
        if there.signum() == low.1.signum() {
            low = (next, there);
        } else {
            high = (next, there);
        }
    }
    // A jump over the target is no answer.
    if best.1.abs() > close.max(1e-7 * target.abs()) {
        return Ok(None);
    }
    // The shortest number that does it, such as 5 and not 5.0000000001.
    for digits in 0..15 {
        let short: f64 = format!("{:.digits$e}", best.0).parse().expect("a number");
        if (short - best.0).abs() <= 1e-6 * best.0.abs().max(1e-9) {
            let there = result(short)?;
            if there.is_some_and(|there| (there - target).abs() <= close) {
                return Ok(Some(short));
            }
        }
    }
    result(best.0)?;
    Ok(Some(best.0))
}

#[cfg(test)]
mod tests {
    use sheet_format::TabFile;

    use super::*;

    #[test]
    fn it_finds_the_number_for_a_result_as_one_step() {
        let text = "\
::: grid Loan {rows=8 columns=2}
name Rate = B1

| Rate | 5%
| Years | 20
| Sum | 100000
| Payment | =-PMT(Rate/12,B2*12,B3)
| Square | =B7*B7
| Step | =IF(B7>3,10,0)
| Side |
| Root | =SQRT(B7)
:::

::: grid Other {rows=2 columns=1}
| =Loan!B3/4
:::
";
        let mut book = Book::open(&[TabFile {
            text: text.into(),
            name: "Loan".into(),
            file: "Loan.fsheet".into(),
            ..TabFile::default()
        }]);
        let loan = book.place_of("Loan").unwrap().0;
        let other = book.place_of("Other").unwrap().0;
        let before = book.text(0).unwrap();

        let rate = book.seek((loan, 4, 2), 700., "Rate").unwrap();
        assert!((rate - 0.0569).abs() < 0.001, "{rate}");
        let Input::Number(shown, _) = book.value(loan, 4, 2) else {
            panic!("a number")
        };
        assert!((shown - 700.).abs() < 1e-6, "{shown}");
        book.undo();
        assert_eq!(book.text(0).unwrap(), before);

        // From an empty cell, in another grid, and where one side has no result.
        assert_eq!(book.seek((loan, 5, 2), 144., "$B$7"), Ok(12.));
        assert_eq!(book.seek((other, 1, 1), 30000., "Loan!B3"), Ok(120000.));
        assert_eq!(book.seek((loan, 8, 2), 0.5, "B7"), Ok(0.25));
        let now = book.text(0).unwrap();
        for (at, target, input) in [
            ((loan, 5, 2), -1., "B7"),
            ((loan, 6, 2), 5., "B7"),
            ((loan, 5, 2), 4., "B2"),
            ((loan, 2, 2), 4., "B7"),
            ((loan, 5, 2), 4., "B4"),
            ((loan, 5, 2), 4., "B1:B2"),
            ((loan, 5, 2), 4., "A1"),
        ] {
            book.seek(at, target, input).unwrap_err();
            assert_eq!(book.text(0).unwrap(), now);
        }
    }
}
