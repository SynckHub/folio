//! Another time than now, to calculate a workbook as it was then, and random numbers that are
//! the same each time.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
};

use crate::expressions::types::CellReferenceIndex;

/// What the random numbers come from, and how many each cell has drawn.
struct Chance {
    seed: u64,
    drawn: HashMap<(u32, i32, i32), u64>,
}

thread_local! {
    static CHANCE: RefCell<Option<Chance>> = const { RefCell::new(None) };
    static TIME: Cell<Option<i64>> = const { Cell::new(None) };
}

pub(crate) fn fixed() -> Option<i64> {
    TIME.with(Cell::get)
}

/// Does something as if it was this time, in milliseconds since 1970: `NOW()`
/// and `TODAY()` give it on this thread.
pub fn at_time<T>(milliseconds: i64, act: impl FnOnce() -> T) -> T {
    struct Before(Option<i64>);
    impl Drop for Before {
        fn drop(&mut self) {
            TIME.with(|time| time.set(self.0));
        }
    }
    let _before = Before(TIME.with(|time| time.replace(Some(milliseconds))));
    act()
}

/// Does something with random numbers that come from a seed: `RAND()` and the others give the
/// same on this thread for the same seed, name of the sheet and place of the cell. In which
/// order the cells are evaluated does not matter.
pub fn with_seed<T>(seed: u64, act: impl FnOnce() -> T) -> T {
    struct Before(Option<Chance>);
    impl Drop for Before {
        fn drop(&mut self) {
            CHANCE.with(|chance| chance.replace(self.0.take()));
        }
    }
    let chance = Chance {
        seed,
        drawn: HashMap::new(),
    };
    let _before = Before(CHANCE.with(|there| there.replace(Some(chance))));
    act()
}

/// A cell is evaluated again, from its first random number.
pub(crate) fn starts(cell: CellReferenceIndex) {
    CHANCE.with(|chance| {
        if let Some(chance) = chance.borrow_mut().as_mut() {
            chance.drawn.remove(&(cell.sheet, cell.row, cell.column));
        }
    });
}

/// The next random number of a cell, if they come from a seed.
pub(crate) fn random_of(cell: CellReferenceIndex, sheet: &str) -> Option<f64> {
    CHANCE.with(|chance| {
        let mut chance = chance.borrow_mut();
        let chance = chance.as_mut()?;
        let place = (cell.sheet, cell.row, cell.column);
        let drawn = chance.drawn.entry(place).or_default();
        *drawn += 1;
        let mut state = mixed(chance.seed);
        for byte in sheet.bytes() {
            state = mixed(state ^ u64::from(byte));
        }
        for part in [cell.row as u64, cell.column as u64, *drawn] {
            state = mixed(state ^ part);
        }
        // The 53 bits that a number has after its point.
        Some((state >> 11) as f64 / (1u64 << 53) as f64)
    })
}

/// The step of SplitMix64, which is in the public domain.
fn mixed(state: u64) -> u64 {
    let state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let state = (state ^ (state >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let state = (state ^ (state >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    state ^ (state >> 31)
}
