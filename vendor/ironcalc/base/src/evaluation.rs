//! Evaluation of every formula in the workbook.
//!
//! The algorithm in short:
//!
//! * A **pass** is the plain top-down recursion: to evaluate a cell, evaluate
//!   the cells it reads as it meets them. A cell met while it is already being
//!   evaluated closes a cycle. Dynamic array anchors are evaluated first, in a
//!   remembered order, then every formula of every sheet.
//! * A dynamic array writes cells other than its own, and which ones is only
//!   known once it has run. Anything that read one of those positions earlier
//!   in the pass read the wrong thing. So the pass records what formulas saw
//!   at the positions they read, and when an anchor is about to contradict a
//!   record, the pass is **abandoned and started again with that anchor
//!   before the cells that read it**. Each restart is a fact learned about
//!   the sheet, "this anchor runs before that reader"; the driver keeps the
//!   facts and orders the anchors by them. A restart can only happen when
//!   the order breaks a fact not yet known, so there are at most `n²` of
//!   them, and a loop of anchors reading each other's areas shows up as a
//!   cycle among the facts. An anchor whose own inputs read its area is
//!   contradicted by itself wherever it sits: it is circular.
//! * Spill cells left by a previous evaluation are never read as values
//!   before their anchor has run in the current pass; they still block other
//!   arrays, which is how the array that spilled first keeps its cells. The
//!   one thing they cannot do is stand in for the anchor's output: when an
//!   anchor gives them up and only its own inputs were blocked by them, they
//!   were history, not a dependency. They are dropped for the rest of the
//!   evaluation and the pass starts again without them.
//!
//! * The recursion is bounded, in formulas and in stack. When it would go
//!   deeper it **unwinds**: the formulas in progress end without storing
//!   anything but stay on the stack, still `Evaluating`. The outermost one
//!   then **replays** the stack from the top, the deepest cell first, as often
//!   as it takes. A long chain of formulas therefore costs memory and about
//!   one extra run per cell instead of overflowing the stack of the thread.
//!
//! The order of the anchors survives across evaluations, so a sheet that
//! needed restarts once evaluates in a single pass afterwards.
//!
//! Nothing here depends on the order in which cells are visited, only the
//! amount of work does.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::arithmetic::last_sum;
use crate::calc_result::CalcResult;
use crate::cell::CellValue;
use crate::columns::Columns;
use crate::constants::{LAST_COLUMN, LAST_ROW};
use crate::expressions::parser::{ArrayNode, Node};
use crate::expressions::token::{Error, OpSum};
use crate::expressions::types::{CellReferenceIndex, CellReferenceRC};
use crate::model::Model;
use crate::types::{ArrayKind, Cell, Worksheet};

/// The hasher of the maps the evaluation keeps about positions. Their keys are
/// three small integers and every formula looks several of them up, which
/// made the default hasher, built to resist chosen keys, a fifth of the cost
/// of an evaluation. This one multiplies and rotates, a word at a time.
#[derive(Default, Clone, Copy)]
pub(crate) struct KeyHasher(u64);

impl std::hash::Hasher for KeyHasher {
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.write_u32(*byte as u32);
        }
    }

    fn write_u32(&mut self, i: u32) {
        self.0 = (self.0.rotate_left(5) ^ i as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
    }

    fn write_i32(&mut self, i: i32) {
        self.write_u32(i as u32);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

pub(crate) type KeyBuild = std::hash::BuildHasherDefault<KeyHasher>;

/// `(sheet, row, column)`: a position in the workbook.
pub(crate) type CellKey = (u32, i32, i32);

fn reference((sheet, row, column): CellKey) -> CellReferenceIndex {
    CellReferenceIndex { sheet, row, column }
}

fn key(cell: CellReferenceIndex) -> CellKey {
    (cell.sheet, cell.row, cell.column)
}

/// What the evaluation needs to know about a formula cell in order to run it
/// and to store its result: everything but its value. A few numbers, copied
/// out of the cell, so that the sheet is not borrowed while the formula runs
/// and the cell does not have to be cloned.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct FormulaCell {
    /// Index of the formula in the parsed formulas of the sheet.
    pub(crate) f: i32,
    /// Style index.
    pub(crate) s: i32,
    /// For the anchor of an array: whether it is dynamic, and the area
    /// `(width, height)` it occupies now.
    pub(crate) array: Option<(bool, (i32, i32))>,
}

impl FormulaCell {
    /// `None` if the cell does not hold a formula.
    pub(crate) fn of(cell: &Cell) -> Option<FormulaCell> {
        match cell {
            Cell::CellFormula { f, s, .. } => Some(FormulaCell {
                f: *f,
                s: *s,
                array: None,
            }),
            Cell::ArrayFormula { f, s, r, kind, .. } => Some(FormulaCell {
                f: *f,
                s: *s,
                array: Some((matches!(kind, ArrayKind::Dynamic), *r)),
            }),
            _ => None,
        }
    }
}

/// The state of a formula cell within the current pass. Absent means it has
/// not been evaluated yet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CellState {
    Evaluating,
    Evaluated,
}

/// What a formula found at a position when it read it, as far as spills are
/// concerned. A spill written into a position seen `Empty`, or a spill cell
/// removed from a position seen `Occupied`, contradicts the reader.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Seen {
    Empty,
    Occupied,
}

/// What was seen at one position in the current pass: the root of the
/// recursion that first read it as empty, and the root of the recursion on
/// whose behalf an array was first blocked by it. Both can be set for the
/// same position: a leftover spill cell of the anchor being evaluated is read
/// as empty on its behalf, and then blocks an array evaluated on demand
/// inside it. Keeping only the first record would let the anchor remove the
/// cell without contradicting the blocked array.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct SeenRecord {
    pub(crate) empty: Option<CellReferenceIndex>,
    pub(crate) occupied: Option<CellReferenceIndex>,
}

/// A rectangle read as empty on behalf of `root`, in one go. A function that
/// walks a whole column or row visits only the sheet's used area; the rest of
/// the range holds nothing, and the formula depends on it all the same. That
/// remainder is one record, not one per cell, so a whole-column read costs a
/// single entry beyond the cells it visits.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct SeenRange {
    pub(crate) root: CellReferenceIndex,
    pub(crate) sheet: u32,
    pub(crate) row1: i32,
    pub(crate) column1: i32,
    pub(crate) row2: i32,
    pub(crate) column2: i32,
}

impl SeenRange {
    fn contains(&self, (sheet, row, column): CellKey) -> bool {
        sheet == self.sheet
            && (self.row1..=self.row2).contains(&row)
            && (self.column1..=self.column2).contains(&column)
    }
}

/// Why the current pass is abandoned. In every case the pass starts again,
/// after the driver has learned what the restart says about the order.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum Restart {
    /// A spill cell of this anchor was read, on behalf of `reader`, before the
    /// anchor had run. The word "stale" means is a leftover from a previous evaluation.
    /// Example:
    /// A1 = SEQUENCE(1,1,5)
    /// B1 = SEQUENCE(3)
    /// The evaluation order in A1, B1, no restarts
    /// Then we switch A1 = SEQUENCE(1,1,B3)
    /// Then A1 reads B3 which is a leftover from the previous evaluation of B1.
    StaleRead {
        anchor: CellReferenceIndex,
        reader: CellReferenceIndex,
    },
    /// What this anchor is about to write contradicts something read on behalf
    /// of `readers`, other cells: the anchor should have run before them.
    /// The same two formulas on a fresh sheet, with nothing spilled yet:
    /// A1 = SEQUENCE(1,1,B3)
    /// B1 = SEQUENCE(3)
    /// While evaluating natural order A1 reads B3 and takes note of that. When B1 evaluates it wants to write
    /// B3 and finds a conflict
    Conflict {
        anchor: CellReferenceIndex,
        readers: Vec<CellReferenceIndex>,
    },
    /// What this anchor is about to write contradicts only reads made on its
    /// own behalf: its inputs depend on its own output. It is circular.
    SelfContradiction(CellReferenceIndex),
    /// The spill cells this anchor is giving up, left by a previous
    /// evaluation, blocked an array evaluated on its own behalf and nothing
    /// else. The anchor's inputs depended on its history, not on its output:
    /// the cells are dropped for the rest of the evaluation.
    /// An example will be:
    ///   A1 = 1
    ///   B2 = IF(A1=1, SEQUENCE(2,2), IF(ISERROR(C1), 5, 7))
    ///   C1 = SEQUENCE(3)
    /// The evaluation order in A1, B2, C1, no restarts. C1 is #SPILL!
    /// Now we set A1 = 0. A2 will read C1 and force it's evaluation that will still be blocked by the stale spill from the previous C1 evaluation.
    /// The evaluation of B2 will want to delete C2 and C3 which are the stale cells.
    StaleCells(CellReferenceIndex, Vec<CellKey>),
}

impl Restart {
    fn anchor(&self) -> CellReferenceIndex {
        match self {
            Restart::StaleRead { anchor, .. }
            | Restart::Conflict { anchor, .. }
            | Restart::SelfContradiction(anchor)
            | Restart::StaleCells(anchor, _) => *anchor,
        }
    }
}

/// The driver's memory of one evaluation: the facts learned about the order,
/// and the anchors marked circular.
///
/// Every pass starts from the same sheet, so a pass is a function of the
/// anchor order and of the circular set. A restart says that some readers
/// read an anchor's area before it ran: a fact, "the anchor runs before each
/// of them", that the current order breaks. The driver records the fact and
/// repairs the order so that every fact holds, moving the anchor and what
/// must precede it to just before the reader (`learn`). Since the order
/// always respects the known facts, every restart adds a fact that was not
/// known; there are at most `n(n-1)` of them. When a fact would close a
/// cycle, the anchors on the cycle read each other's areas and no order can
/// serve them: they are marked circular, at most `n` times.
/// A marked anchor runs no formula and, its stale cells dropped, writes and
/// blocks nothing, so it never restarts again. Stale-cell restarts drop at
/// least one cell each. Hence the loop ends, with no cap needed.
struct RestartLog {
    /// Anchors marked circular so far; passed to every pass.
    circular: Vec<CellKey>,
    /// `(a, r)`: `a` runs before `r`. Learned from restarts; never broken by
    /// the order; acyclic.
    facts: Vec<(CellReferenceIndex, CellReferenceIndex)>,
    /// Every restart of this evaluation.
    restarts: u32,
}

impl RestartLog {
    fn new() -> Self {
        RestartLog {
            circular: Vec::new(),
            facts: Vec::new(),
            restarts: 0,
        }
    }

    /// Records a restart: learns its facts, marks what it proves circular and
    /// reorders `order` to respect the facts. Returns the anchors newly
    /// marked circular.
    fn record(
        &mut self,
        restart: &Restart,
        order: &mut Vec<CellReferenceIndex>,
    ) -> Vec<CellReferenceIndex> {
        self.restarts += 1;
        let anchor = restart.anchor();
        let readers: Vec<CellReferenceIndex> = match restart {
            Restart::StaleRead { reader, .. } => vec![*reader],
            Restart::Conflict { readers, .. } => readers.clone(),
            Restart::SelfContradiction(_) => vec![],
            Restart::StaleCells(..) => return Vec::new(),
        };
        let mut newly_circular: Vec<CellReferenceIndex> = Vec::new();
        if let Restart::SelfContradiction(_) = restart {
            self.mark(anchor, &mut newly_circular);
        }
        for reader in readers {
            if self.circular.contains(&key(anchor)) {
                break;
            }
            if self.circular.contains(&key(reader)) {
                // Marked while an earlier reader was learned: on a loop,
                // nothing to order it against.
                continue;
            }
            self.learn(anchor, reader, order, &mut newly_circular);
        }
        newly_circular
    }

    /// Learns that `anchor` runs before `reader`, one restart's fact. If the
    /// facts already place `reader` before `anchor`, the two are on a loop of
    /// anchors reading each other's areas, with everything the facts place
    /// between them: all of it is marked. Otherwise the fact is kept and the
    /// order repaired: `anchor`, and whatever the facts place before it, move
    /// from behind `reader` to just before it, in their present order.
    fn learn(
        &mut self,
        anchor: CellReferenceIndex,
        reader: CellReferenceIndex,
        order: &mut Vec<CellReferenceIndex>,
        newly_circular: &mut Vec<CellReferenceIndex>,
    ) {
        if reader == anchor {
            return;
        }
        let before_anchor = self.reachable(anchor, |a, r| (r, a));
        if before_anchor.contains(&reader) {
            let after_reader = self.reachable(reader, |a, r| (a, r));
            for cell in before_anchor {
                if after_reader.contains(&cell) {
                    self.mark(cell, newly_circular);
                }
            }
            return;
        }
        self.facts.push((anchor, reader));
        let Some(reader_position) = order.iter().position(|c| *c == reader) else {
            return;
        };
        let moved: Vec<CellReferenceIndex> = order[reader_position + 1..]
            .iter()
            .copied()
            .filter(|cell| before_anchor.contains(cell))
            .collect();
        order.retain(|cell| !moved.contains(cell));
        order.splice(reader_position..reader_position, moved);
    }

    /// Marks an anchor circular. A marked anchor neither writes nor reads:
    /// its facts are spent.
    fn mark(&mut self, cell: CellReferenceIndex, newly_circular: &mut Vec<CellReferenceIndex>) {
        if self.circular.contains(&key(cell)) {
            return;
        }
        self.circular.push(key(cell));
        newly_circular.push(cell);
        self.facts.retain(|(a, r)| *a != cell && *r != cell);
    }

    /// Everything reachable from `start` along the facts, `start` included,
    /// with `edge` giving the direction to follow.
    fn reachable(
        &self,
        start: CellReferenceIndex,
        edge: fn(
            CellReferenceIndex,
            CellReferenceIndex,
        ) -> (CellReferenceIndex, CellReferenceIndex),
    ) -> Vec<CellReferenceIndex> {
        let mut seen = vec![start];
        let mut todo = vec![start];
        while let Some(cell) = todo.pop() {
            for (a, r) in &self.facts {
                let (from, to) = edge(*a, *r);
                if from == cell && !seen.contains(&to) {
                    seen.push(to);
                    todo.push(to);
                }
            }
        }
        seen
    }
}

/// Everything the evaluation needs besides the workbook itself.
pub(crate) struct Evaluation {
    /// The dynamic anchors, in the order in which they are evaluated. Kept
    /// across evaluations: the order the restarts arrived at stays, so the
    /// next evaluation needs no restart. New anchors are appended in natural
    /// `(sheet, row, column)` order.
    pub(crate) anchor_order: Vec<CellReferenceIndex>,
    /// Formula cells touched in the current pass, and their state.
    pub(crate) cells: HashMap<CellKey, CellState, KeyBuild>,
    /// Cells being evaluated, innermost last.
    pub(crate) stack: Vec<CellReferenceIndex>,
    /// The cell the driver is evaluating: the root of the current recursion,
    /// on whose behalf every read of the pass is recorded.
    pub(crate) root: Option<CellReferenceIndex>,
    /// Cells known to be circular. Marked on the stack when a read closes a
    /// loop, or by the driver when an anchor's spill contradicts its own inputs;
    /// the latter survive restarts within one evaluation.
    pub(crate) circular: HashSet<CellKey, KeyBuild>,
    /// What formulas saw at the positions they read in the current pass, and
    /// the root of the recursion the read was made in (the cell the driver was
    /// evaluating at the time), one record per kind.
    pub(crate) seen: HashMap<CellKey, SeenRecord, KeyBuild>,
    /// Rectangles read as empty in one go, with their root (`SeenRange`).
    pub(crate) seen_ranges: Vec<SeenRange>,
    /// The used area of each sheet a whole column or row was clipped to in the
    /// current pass, as its last row and last column (`Model::used_area`).
    /// Finding it walks every cell of the sheet, so it is found once a pass,
    /// and kept up to date as the pass writes cells (`note_cells_written`).
    pub(crate) used_areas: HashMap<u32, (i32, i32)>,
    /// The values of columns that many formulas read.
    pub(crate) columns: Columns,
    /// Set when the current pass must be abandoned. Every evaluation in
    /// progress then returns without storing anything.
    pub(crate) restart: Option<Restart>,
    /// True while `evaluate()` is running a pass. Outside a pass (conditional
    /// formatting at load time, formula helpers) there is no driver to restart
    /// anything, so cells are simply evaluated on demand.
    pub(crate) in_pass: bool,
    /// Whether the reads of the current pass are put on record (`seen`,
    /// `seen_ranges`). They are recorded for an anchor's spill to be checked
    /// against, so a pass with no dynamic anchor records none.
    pub(crate) record_reads: bool,
    /// Number of restarts the last `evaluate()` needed. For tests and tuning.
    pub(crate) restarts_in_last_evaluation: u32,
    /// Number of formulas running right now, that is the depth of the
    /// recursion. It can be smaller than `stack.len()`: see `unwinding`.
    pub(crate) depth: usize,
    /// The deepest the recursion is allowed to go, in formulas.
    pub(crate) max_depth: usize,
    /// The most stack the recursion is allowed to use, in bytes, measured from
    /// the outermost formula. How much one formula needs varies a lot, with
    /// the formula and with the build, so a number of formulas alone does not
    /// bound the stack.
    pub(crate) max_stack: usize,
    /// Where the stack was when the outermost formula started.
    pub(crate) stack_base: usize,
    /// Set when the recursion got too deep. Like a pending restart, every
    /// evaluation in progress then returns without storing anything; unlike a
    /// restart, the cells stay on `stack`, still `Evaluating`, to be run again
    /// from the top once the recursion has unwound.
    pub(crate) unwinding: bool,
    /// Cells where a loop is intended. A loop through one of them is repeated
    /// until it settles; any other loop is an error.
    pub(crate) loop_cells: HashSet<CellKey, KeyBuild>,
    /// Every loop is intended, as in an Excel file with repeated calculation on.
    pub(crate) every_loop: bool,
    /// What a loop starts from at a cell, where that is not zero.
    pub(crate) loop_starts: HashMap<CellKey, f64, KeyBuild>,
    /// What the loops start from where nothing else is said.
    pub(crate) loop_start: f64,
    /// What each cell that closed an intended loop held in the previous round.
    pub(crate) loop_values: HashMap<CellKey, CalcResult, KeyBuild>,
    /// The cells that closed an intended loop in the current pass.
    pub(crate) loops_closed: Vec<CellReferenceIndex>,
    /// Rounds the last evaluation took, and whether its loops settled.
    pub(crate) loop_rounds: u32,
    pub(crate) loops_settled: bool,
    pub(crate) sensitivity_tables: Vec<SensitivityTable>,
    /// The inputs that the sensitivity tables vary.
    pub(crate) inputs: Vec<CellKey>,
    /// The formulas that read an input or are on a loop, or read one that
    /// does. Kept only when there are any.
    pub(crate) unsteady: HashSet<CellKey, KeyBuild>,
    /// The formulas that are not: the first pass gave their value for good.
    pub(crate) steady: HashSet<CellKey, KeyBuild>,
    /// Which formulas read an input, a loop or an unsteady formula, as
    /// `(read, reader)`. Kept while everything is evaluated for sensitivity
    /// tables, to know what depends on their inputs.
    reads: Option<HashSet<(CellKey, CellKey), KeyBuild>>,
    /// The formulas that were not steady after the first pass, in natural
    /// order. None if everything has to be repeated.
    repeated: Vec<CellReferenceIndex>,
    /// A sensitivity table read a cell of a sensitivity table.
    pub(crate) table_read: bool,
}

/// A range that shows what a formula would give for other inputs: a "data
/// table" of Excel. With both inputs the formula is at the corner, above and to
/// the left of the range. With `across` alone there is one at the left of each
/// row, and with `down` alone one above each column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SensitivityTable {
    pub sheet: u32,
    pub row: i32,
    pub column: i32,
    pub last_row: i32,
    pub last_column: i32,
    /// The input `(sheet, row, column)` that takes the values above the range.
    pub across: Option<(u32, i32, i32)>,
    /// The input that takes the values to the left of the range.
    pub down: Option<(u32, i32, i32)>,
}

fn same_value(a: &CalcResult, b: &CalcResult) -> bool {
    match (a, b) {
        (CalcResult::Number(a), CalcResult::Number(b)) => a == b,
        (CalcResult::String(a), CalcResult::String(b)) => a == b,
        (CalcResult::Boolean(a), CalcResult::Boolean(b)) => a == b,
        (CalcResult::Error { error: a, .. }, CalcResult::Error { error: b, .. }) => a == b,
        (CalcResult::EmptyCell, CalcResult::EmptyCell) => true,
        _ => false,
    }
}

/// How deep the recursion may go when nobody has said otherwise, in formulas
/// and in bytes of stack. Measured on a chain of `=A2+1`: a formula takes about
/// 3 KB of stack in a release build and 16 KB in a debug build, and three to
/// four times that when it nests a few functions. The limits are far below
/// what the smallest common stacks hold (1 MB in WebAssembly, 2 MB for a
/// thread) and cost nothing to workbooks that never reach them.
const DEFAULT_MAX_DEPTH: usize = 64;
const DEFAULT_MAX_STACK: usize = 256 * 1024;

/// Roughly where the stack is: the address of a local.
#[inline(never)]
fn stack_address() -> usize {
    let marker = 0u8;
    std::hint::black_box(&marker) as *const u8 as usize
}

/// The limit a new model starts with. Under test it can be set from outside,
/// `IRONCALC_MAX_DEPTH=1 cargo test`, so that every test of the crate runs
/// through the unwind and the replay.
fn default_max_depth() -> usize {
    #[cfg(test)]
    if let Some(max_depth) = std::env::var("IRONCALC_MAX_DEPTH")
        .ok()
        .and_then(|value| value.parse().ok())
    {
        return max_depth;
    }
    DEFAULT_MAX_DEPTH
}

impl Default for Evaluation {
    fn default() -> Self {
        Evaluation {
            anchor_order: Vec::new(),
            cells: HashMap::default(),
            stack: Vec::new(),
            root: None,
            circular: HashSet::default(),
            seen: HashMap::default(),
            seen_ranges: Vec::new(),
            used_areas: HashMap::new(),
            columns: Columns::default(),
            restart: None,
            in_pass: false,
            record_reads: false,
            restarts_in_last_evaluation: 0,
            depth: 0,
            max_depth: default_max_depth(),
            max_stack: DEFAULT_MAX_STACK,
            stack_base: 0,
            unwinding: false,
            loop_cells: HashSet::default(),
            every_loop: false,
            loop_starts: HashMap::default(),
            loop_start: 0.0,
            loop_values: HashMap::default(),
            loops_closed: Vec::new(),
            loop_rounds: 0,
            loops_settled: true,
            sensitivity_tables: Vec::new(),
            inputs: Vec::new(),
            unsteady: HashSet::default(),
            steady: HashSet::default(),
            reads: None,
            repeated: Vec::new(),
            table_read: false,
        }
    }
}

impl Evaluation {
    /// A sheet is not there any more, and those after it have another index.
    pub(crate) fn forget_sheet(&mut self, gone: u32) {
        let moved = |(sheet, row, column): CellKey| {
            (sheet != gone).then_some((sheet - u32::from(sheet > gone), row, column))
        };
        self.loop_cells = self.loop_cells.drain().filter_map(moved).collect();
        let starts = self.loop_starts.drain();
        self.loop_starts = starts
            .filter_map(|(cell, start)| Some((moved(cell)?, start)))
            .collect();
        self.sensitivity_tables.retain_mut(|table| {
            let Some((sheet, _, _)) = moved((table.sheet, 1, 1)) else {
                return false;
            };
            table.sheet = sheet;
            table.across = table.across.and_then(moved);
            table.down = table.down.and_then(moved);
            table.across.is_some() || table.down.is_some()
        });
    }

    /// See `Model::record_seen`. Here so that a read can be put on record
    /// while the sheet it was made in is still borrowed.
    pub(crate) fn record_seen(&mut self, position: CellReferenceIndex, seen: Seen) {
        if !self.in_pass || !self.record_reads {
            return;
        }
        if let Some(root) = self.root {
            let record = self.seen.entry(key(position)).or_default();
            let slot = match seen {
                Seen::Empty => &mut record.empty,
                Seen::Occupied => &mut record.occupied,
            };
            if slot.is_none() {
                *slot = Some(root);
            }
        }
    }
}

/// What `Model::survey` finds
#[derive(Default)]
struct Survey {
    formulas: Vec<CellReferenceIndex>,
    dynamic_anchors: Vec<CellReferenceIndex>,
    dynamic_spills: Vec<(CellReferenceIndex, Cell)>,
}

impl Evaluation {
    /// What outlives an evaluation.
    pub(crate) fn settings(&self) -> Evaluation {
        Evaluation {
            anchor_order: self.anchor_order.clone(),
            max_depth: self.max_depth,
            max_stack: self.max_stack,
            loop_cells: self.loop_cells.clone(),
            loop_starts: self.loop_starts.clone(),
            loop_rounds: self.loop_rounds,
            loops_settled: self.loops_settled,
            sensitivity_tables: self.sensitivity_tables.clone(),
            inputs: self.inputs.clone(),
            ..Default::default()
        }
    }
}

impl<'a> Model<'a> {
    /// Evaluates every formula in the workbook.
    ///
    /// Runs passes until one completes without a restart. `RestartLog` learns
    /// from each restart, reorders the anchors and marks what it proves
    /// circular; see there for why the loop ends. A marked anchor stores
    /// `#CIRC!` and keeps no spill cells: its stale cells are dropped when it
    /// is marked, so there is nothing of it to read or to contradict.
    ///
    /// Intended loops are repeated until they settle. Every evaluation starts
    /// them from the same values, so a result depends on the workbook alone and
    /// never on what it held before. An error is not carried from round to
    /// round, so a loop can get over one that only its first values caused. A
    /// loop that cannot start from zero, because it divides by its result, is
    /// tried from one. If an error is still there at the end, a last round
    /// carries it to the whole loop.
    pub fn evaluate(&mut self) {
        self.evaluation.table_read = false;
        // A table can read its own results. As they start empty, what it holds
        // depends on the workbook alone.
        for table in self.evaluation.sensitivity_tables.clone() {
            for row in table.row..=table.last_row {
                for column in table.column..=table.last_column {
                    let cell = CellReferenceIndex {
                        sheet: table.sheet,
                        row,
                        column,
                    };
                    self.store_constant(cell, &CalcResult::EmptyCell);
                }
            }
        }
        self.evaluate_loops(None);
        // A table may read another, which is then ready one time later. What
        // reads it is found by the evaluation of everything: a formula that
        // needs no input is not evaluated again for each result.
        for _ in 0..self.evaluation.sensitivity_tables.len() {
            let mut changed = false;
            self.settle_what_needs_no_input();
            for table in self.evaluation.sensitivity_tables.clone() {
                changed |= self.evaluate_sensitivity_table(&table);
            }
            let again = changed && self.evaluation.table_read;
            self.evaluate_loops(None);
            if !again {
                break;
            }
        }
        self.evaluation.steady.clear();
        self.evaluation.reads = None;
        self.evaluate_conditional_formatting();
    }

    /// Once the workbook is evaluated, a loop that needs no input of the
    /// sensitivity tables has its value for good, as any formula that needs
    /// none. Without this it is solved again for each of their results.
    fn settle_what_needs_no_input(&mut self) {
        let evaluation = &mut self.evaluation;
        let reads = evaluation.reads.take().unwrap_or_default();
        let mut readers: HashMap<CellKey, Vec<CellKey>, KeyBuild> = HashMap::default();
        for (read, reader) in reads {
            readers.entry(read).or_default().push(reader);
        }
        let mut reached = evaluation.inputs.clone();
        let mut need_input: HashSet<CellKey, KeyBuild> = HashSet::default();
        while let Some(cell) = reached.pop() {
            for reader in readers.remove(&cell).unwrap_or_default() {
                if need_input.insert(reader) {
                    reached.push(reader);
                }
            }
        }
        // There are none if a dynamic array is repeated, and everything with it.
        let others = evaluation.repeated.iter().copied().map(key);
        evaluation
            .steady
            .extend(others.filter(|cell| !need_input.contains(cell)));
    }

    /// Whether what a formula reads has to be followed: only for loops and
    /// sensitivity tables, which are what repeats an evaluation.
    fn follows_reads(&self) -> bool {
        self.evaluation.every_loop
            || !self.evaluation.loop_cells.is_empty()
            || !self.evaluation.inputs.is_empty()
    }

    /// The formula on top of the stack read these cells of a row.
    pub(crate) fn note_constants_read(&mut self, sheet: u32, row: i32, first: i32, last: i32) {
        let inside =
            |cell: &CellKey| cell.0 == sheet && cell.1 == row && (first..=last).contains(&cell.2);
        if let Some(reader) = self.evaluation.stack.last().copied().map(key) {
            for input in self.evaluation.inputs.iter().filter(|cell| inside(cell)) {
                self.evaluation.unsteady.insert(reader);
                if let Some(reads) = &mut self.evaluation.reads {
                    reads.insert((*input, reader));
                }
            }
        }
        if !self.evaluation.table_read {
            self.evaluation.table_read = self.evaluation.sensitivity_tables.iter().any(|table| {
                table.sheet == sheet
                    && (table.row..=table.last_row).contains(&row)
                    && first <= table.last_column
                    && last >= table.column
            });
        }
    }

    /// Evaluates every formula, or only what the cell `target` needs.
    fn evaluate_loops(&mut self, target: Option<CellReferenceIndex>) {
        let target = target.map(|cell| vec![cell]);
        self.evaluation.loop_start = 0.0;
        self.evaluation.loop_values.clear();
        if target.is_none() {
            self.evaluation.steady.clear();
            self.evaluation.repeated.clear();
            let has_inputs = !self.evaluation.inputs.is_empty();
            self.evaluation.reads = has_inputs.then(HashSet::default);
        }
        if self.evaluate_loops_once(target.as_deref()) {
            return;
        }
        self.evaluation.loop_start = 1.0;
        self.evaluation.loop_values.clear();
        if !self.evaluate_loops_once(target.as_deref()) {
            // No better. Zero is the start that people expect.
            self.evaluation.loop_start = 0.0;
            self.evaluation.loop_values.clear();
            self.evaluate_loops_once(target.as_deref());
        }
    }

    /// Goes on from `loop_values`. Returns whether the loops are free of errors.
    fn evaluate_loops_once(&mut self, target: Option<&[CellReferenceIndex]>) -> bool {
        const MAX_ROUNDS: u32 = 1000;
        const MAX_CHANGE: f64 = 1e-12;
        self.evaluation.loop_rounds = 1;
        self.evaluate_round(target);
        // What a spill covers depends on the order of the pass, so if a dynamic
        // array has to be repeated, everything is.
        if target.is_none()
            && self.follows_reads()
            && self
                .evaluation
                .anchor_order
                .iter()
                .all(|anchor| !self.evaluation.unsteady.contains(&key(*anchor)))
        {
            let Evaluation {
                cells,
                unsteady,
                steady,
                repeated,
                ..
            } = &mut self.evaluation;
            steady.extend(cells.keys().filter(|cell| !unsteady.contains(*cell)));
            let mut cells: Vec<_> = unsteady.iter().copied().collect();
            cells.sort_unstable();
            *repeated = cells.into_iter().map(reference).collect();
        }
        let mut change = f64::INFINITY;
        loop {
            let (mut now, mut errors) = self.end_round();
            // Only the loops are repeated. What reads them follows once. They
            // are as good as they get when the last digits move no less than
            // before.
            while self.evaluation.loop_rounds < MAX_ROUNDS
                && now > 0.0
                && !(now <= MAX_CHANGE && now >= change)
            {
                change = now;
                let mut cells: Vec<_> = self.evaluation.loop_values.keys().copied().collect();
                cells.sort_unstable();
                let cells: Vec<_> = cells.into_iter().map(reference).collect();
                self.evaluation.loop_rounds += 1;
                self.evaluate_round(Some(&cells));
                (now, errors) = self.end_round();
            }
            let settled = now <= MAX_CHANGE;
            self.evaluation.loops_settled = settled;
            if self.evaluation.loop_rounds == 1 {
                return true;
            }
            let failed = !errors.is_empty();
            // What an error reaches may be where another loop closes.
            let mut carried = errors;
            loop {
                self.evaluation.loop_values.extend(carried.iter().cloned());
                self.evaluate_round(target);
                if !failed {
                    break;
                }
                let known = carried.len();
                for &(sheet, row, column) in self.evaluation.loop_values.keys() {
                    let value = self.stored_value(CellReferenceIndex { sheet, row, column });
                    let cell = (sheet, row, column);
                    if matches!(value, CalcResult::Error { .. })
                        && !carried.iter().any(|(known, _)| *known == cell)
                    {
                        carried.push((cell, value));
                    }
                }
                if carried.len() == known {
                    break;
                }
            }
            if failed || !settled {
                self.evaluation.loops_closed.clear();
                return !failed;
            }
            // Reached from elsewhere, a loop may close at a cell not seen yet.
            if self
                .evaluation
                .loops_closed
                .iter()
                .all(|cell| self.evaluation.loop_values.contains_key(&key(*cell)))
            {
                self.evaluation.loops_closed.clear();
                return true;
            }
        }
    }

    fn loop_start(&self, cell: &CellKey) -> CalcResult {
        let start = self.evaluation.loop_starts.get(cell);
        CalcResult::Number(*start.unwrap_or(&self.evaluation.loop_start))
    }

    /// Notes what every cell that ever closed a loop holds now: one that did
    /// not in this round may in the next. Returns the largest change, as a part
    /// of the value, and those that hold an error.
    fn end_round(&mut self) -> (f64, Vec<(CellKey, CalcResult)>) {
        let mut change: f64 = 0.0;
        let mut errors = Vec::new();
        let closed = std::mem::take(&mut self.evaluation.loops_closed);
        let cells: HashSet<CellKey, KeyBuild> = closed
            .into_iter()
            .map(key)
            .chain(self.evaluation.loop_values.keys().copied())
            .collect();
        for cell in cells {
            let (sheet, row, column) = cell;
            let value = match self.stored_value(CellReferenceIndex { sheet, row, column }) {
                error @ CalcResult::Error { .. } => {
                    errors.push((cell, error));
                    self.loop_start(&cell)
                }
                value => value,
            };
            let before = self.evaluation.loop_values.insert(cell, value.clone());
            change = change.max(match (before, value) {
                (Some(CalcResult::Number(a)), CalcResult::Number(b)) => {
                    (a - b).abs() / b.abs().max(1.0)
                }
                (Some(before), value) if same_value(&before, &value) => 0.0,
                _ => f64::INFINITY,
            });
        }
        (change, errors)
    }

    /// Says where loops are intended, and what they start from.
    pub fn set_loop_cells(&mut self, cells: &[((u32, i32, i32), Option<f64>)]) {
        self.evaluation.loop_cells = cells.iter().map(|(cell, _)| *cell).collect();
        self.evaluation.loop_starts = cells
            .iter()
            .filter_map(|(cell, start)| Some((*cell, (*start)?)))
            .collect();
    }

    /// Evaluates with every loop intended, and returns the cells where the
    /// loops there are close.
    pub fn find_loops(&mut self) -> Vec<(u32, i32, i32)> {
        self.evaluation.every_loop = true;
        self.evaluate_loops(None);
        self.evaluation.every_loop = false;
        self.evaluation.steady.clear();
        let mut cells: Vec<_> = self.evaluation.loop_values.keys().copied().collect();
        cells.sort_unstable();
        cells
    }

    /// Runs each formula alone, on the values the other cells hold, and returns
    /// those that hold something else than they give, with what they give.
    /// Nothing is changed. On a file as another program left it, these are the
    /// formulas on which the two disagree, without all that depends on them.
    pub fn formulas_that_disagree(&mut self) -> Vec<((u32, i32, i32), CellValue)> {
        let formulas = self.survey().formulas;
        self.evaluation.stack.clear();
        self.evaluation.circular.clear();
        self.evaluation.steady.clear();
        self.evaluation.restart = None;
        self.evaluation.record_reads = false;
        self.evaluation.used_areas.clear();
        self.evaluation.columns.clear();
        self.evaluation.columns.are_kept = true;
        self.evaluation.cells = formulas
            .iter()
            .map(|cell| (key(*cell), CellState::Evaluated))
            .collect();
        let mut found = Vec::new();
        for cell in formulas {
            let Some(before) = self.fetch_cell(cell).map(|cell| cell.into_owned()) else {
                continue;
            };
            if matches!(before, Cell::ArrayFormula { .. }) {
                continue;
            }
            let held = self.stored_value(cell);
            self.evaluation.cells.remove(&key(cell));
            self.evaluation.columns.except = Some(cell);
            self.evaluate_cell(cell);
            let gives = self.stored_value(cell);
            let same = match (&held, &gives) {
                (CalcResult::Number(a), CalcResult::Number(b)) => {
                    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1e-3)
                }
                _ => same_value(&held, &gives),
            };
            if !same {
                let value = self.get_cell_value_by_index(cell.sheet, cell.row, cell.column);
                found.push((key(cell), value.unwrap_or(CellValue::None)));
            }
            if let Ok(sheet) = self.workbook.worksheet_mut(cell.sheet) {
                let _ = sheet.update_cell(cell.row, cell.column, before);
            }
        }
        self.evaluation.cells.clear();
        self.evaluation.used_areas.clear();
        self.evaluation.columns = Columns::default();
        found
    }

    /// The rounds the last evaluation took, and whether its loops settled.
    pub fn loop_result(&self) -> (u32, bool) {
        (self.evaluation.loop_rounds, self.evaluation.loops_settled)
    }

    pub fn set_sensitivity_tables(&mut self, tables: Vec<SensitivityTable>) {
        self.evaluation.inputs = tables
            .iter()
            .flat_map(|table| [table.across, table.down])
            .flatten()
            .collect();
        self.evaluation.sensitivity_tables = tables;
    }

    /// Fills in a table. Its inputs are replaced one combination after the
    /// other, and only what the formula needs is evaluated.
    fn evaluate_sensitivity_table(&mut self, table: &SensitivityTable) -> bool {
        let at = |row, column| CellReferenceIndex {
            sheet: table.sheet,
            row,
            column,
        };
        let input = |cell: Option<(u32, i32, i32)>| {
            cell.map(|(sheet, row, column)| CellReferenceIndex { sheet, row, column })
        };
        let (across, down) = (input(table.across), input(table.down));
        // What the inputs take is read first: it may depend on them.
        let above: Vec<_> = (table.column..=table.last_column)
            .map(|column| self.stored_value(at(table.row - 1, column)))
            .collect();
        let left: Vec<_> = (table.row..=table.last_row)
            .map(|row| self.stored_value(at(row, table.column - 1)))
            .collect();
        let kept: Vec<_> = [across, down]
            .into_iter()
            .flatten()
            .map(|cell| (cell, self.fetch_cell(cell).map(|cell| cell.into_owned())))
            .collect();
        let solved = self.evaluation.loop_values.clone();
        let mut results = Vec::with_capacity(above.len() * left.len());
        for (row, left) in (table.row..).zip(&left) {
            for (column, above) in (table.column..).zip(&above) {
                if let Some(cell) = across {
                    self.store_constant(cell, above);
                }
                if let Some(cell) = down {
                    self.store_constant(cell, left);
                }
                let formula = at(
                    if down.is_some() { table.row - 1 } else { row },
                    if across.is_some() {
                        table.column - 1
                    } else {
                        column
                    },
                );
                // The loops go on from the solved model, which is close.
                self.evaluation.loop_values.clone_from(&solved);
                if !self.evaluate_loops_once(Some(&[formula])) {
                    self.evaluate_loops(Some(formula));
                }
                results.push((at(row, column), self.stored_value(formula)));
            }
        }
        for (cell, before) in kept {
            if let Ok(sheet) = self.workbook.worksheet_mut(cell.sheet) {
                match before {
                    Some(before) => sheet.sheet_data.set_cell(cell.row, cell.column, before),
                    None => sheet.sheet_data.remove_cell(cell.row, cell.column),
                };
            }
        }
        self.evaluation.loop_values = solved;
        let mut changed = false;
        for (cell, value) in results {
            changed |= !same_value(&self.stored_value(cell), &value);
            self.store_constant(cell, &value);
        }
        changed
    }

    /// Puts a value in a cell in place of what it holds, and keeps its style.
    fn store_constant(&mut self, cell: CellReferenceIndex, value: &CalcResult) {
        let text = match value {
            CalcResult::String(text) => Some(self.shared_string(text)),
            _ => None,
        };
        let Ok(sheet) = self.workbook.worksheet_mut(cell.sheet) else {
            return;
        };
        let (row, column) = (cell.row, cell.column);
        let style = sheet.get_style(row, column);
        let _ = match value {
            CalcResult::Number(number) => sheet.set_cell_with_number(row, column, *number, style),
            CalcResult::Boolean(boolean) => {
                sheet.set_cell_with_boolean(row, column, *boolean, style)
            }
            CalcResult::Error { error, .. } => {
                sheet.set_cell_with_error(row, column, error.clone(), style)
            }
            CalcResult::String(_) => {
                sheet.set_cell_with_string(row, column, text.unwrap_or_default(), style)
            }
            _ => sheet.cell_clear_contents(row, column),
        };
    }

    /// Evaluates every formula, or those in `only` and what they need.
    fn evaluate_round(&mut self, only: Option<&[CellReferenceIndex]>) {
        if !self.evaluation.steady.is_empty() {
            // Every dynamic array is steady, so nothing can restart the pass.
            let repeated = std::mem::take(&mut self.evaluation.repeated);
            self.run_pass(&[], only.unwrap_or(&repeated));
            self.evaluation.repeated = repeated;
            return;
        }
        let Survey {
            formulas,
            dynamic_anchors,
            dynamic_spills,
        } = self.survey();
        self.sync_anchor_order(dynamic_anchors);
        // Every pass starts from the same sheet: what an abandoned pass wrote
        // is undone. This is what makes a pass a function of the anchor order.
        // The only changes to that sheet within an evaluation are the dropping
        // of stale spill cells: an anchor's own when it gave them up, a marked
        // anchor's when it is marked. The formula cells stay where they are
        // throughout, so they are found once.
        let mut spills_before = dynamic_spills;
        let mut log = RestartLog::new();
        let formulas = only.unwrap_or(&formulas);
        while let Some(restart) = self.run_pass(&log.circular, formulas) {
            let marked = log.record(&restart, &mut self.evaluation.anchor_order);
            spills_before.retain(|(position, cell)| {
                let dropped = match &restart {
                    Restart::StaleCells(_, cells) => cells.contains(&key(*position)),
                    _ => false,
                };
                let of_marked = match cell {
                    Cell::SpillCell { a, .. } => marked
                        .iter()
                        .any(|m| m.sheet == position.sheet && (m.row, m.column) == *a),
                    _ => false,
                };
                !dropped && !of_marked
            });
            self.restore_dynamic_spills(&spills_before);
        }
        self.evaluation.restarts_in_last_evaluation = log.restarts;
    }

    /// Sets how many formulas deep the evaluation may recurse. A formula that
    /// reads a formula that reads a formula, and so on, uses the stack of the
    /// thread for every step. Beyond this limit the evaluation unwinds and
    /// carries on from where it stopped instead of going deeper, so the limit
    /// bounds the stack used and never changes a result. Lower it where the
    /// stack is small. The least it can be is 1. See also
    /// `set_max_evaluation_stack`: whichever limit is reached first applies.
    pub fn set_max_evaluation_depth(&mut self, max_depth: usize) {
        self.evaluation.max_depth = max_depth.max(1);
    }

    /// The limit set by `set_max_evaluation_depth`.
    pub fn get_max_evaluation_depth(&self) -> usize {
        self.evaluation.max_depth
    }

    /// Sets how many bytes of stack the evaluation may use before it unwinds,
    /// counted from the first formula of the recursion. The evaluation can
    /// overshoot by what one formula needs, so leave room: a quarter of the
    /// stack is a reasonable value.
    pub fn set_max_evaluation_stack(&mut self, bytes: usize) {
        self.evaluation.max_stack = bytes;
    }

    /// The limit set by `set_max_evaluation_stack`.
    pub fn get_max_evaluation_stack(&self) -> usize {
        self.evaluation.max_stack
    }

    /// The sheets that can hold a formula, with their index. A formula cell
    /// points into the shared formulas of its sheet, so a sheet that has none
    /// holds only constants: no formula, no anchor, and no spill cell that
    /// still has one. Such a sheet is not walked at all. In a workbook that is
    /// mostly data, walking the constants cost more than running the formulas.
    fn sheets_with_formulas(&self) -> impl Iterator<Item = (u32, &Worksheet)> {
        self.workbook
            .worksheets
            .iter()
            .enumerate()
            .filter(|(_, worksheet)| !worksheet.shared_formulas.is_empty())
            .map(|(sheet, worksheet)| (sheet as u32, worksheet))
    }

    /// What an evaluation needs to know about the sheet before it starts,
    /// found in one walk over the cells: every formula cell, in natural
    /// `(sheet, row, column)` order (the other cells are left out: there is
    /// nothing to evaluate in a constant, and a spill cell holds what its
    /// anchor, a formula, writes); the dynamic anchors among them, in the same
    /// order; and the dynamic anchors with their spill cells as they are now,
    /// what `dynamic_spills` finds. On a sheet of a million constants the
    /// walk costs more than the formulas do, so it is made once, not three
    /// times.
    fn survey(&self) -> Survey {
        let mut survey = Survey::default();
        for (sheet, worksheet) in self.sheets_with_formulas() {
            for (row, column, cell) in worksheet.sheet_data.cells() {
                let position = CellReferenceIndex { sheet, row, column };
                match &*cell {
                    Cell::CellFormula { .. } => survey.formulas.push(position),
                    Cell::ArrayFormula { kind, .. } => {
                        survey.formulas.push(position);
                        if matches!(kind, ArrayKind::Dynamic) {
                            survey.dynamic_anchors.push(position);
                            survey.dynamic_spills.push((position, cell.into_owned()));
                        }
                    }
                    Cell::SpillCell { .. } if self.belongs_to_a_dynamic_array(position, &cell) => {
                        survey.dynamic_spills.push((position, cell.into_owned()));
                    }
                    _ => {}
                }
            }
        }
        survey
    }

    /// Every dynamic anchor and every spill cell of a dynamic anchor, as they
    /// are now, in natural order, which is the order the sheets give their
    /// cells in.
    fn dynamic_spills(&self) -> Vec<(CellReferenceIndex, Cell)> {
        let mut found = Vec::new();
        for (sheet, worksheet) in self.sheets_with_formulas() {
            for (row, column, cell) in worksheet.sheet_data.cells() {
                if !matches!(*cell, Cell::ArrayFormula { .. } | Cell::SpillCell { .. }) {
                    continue;
                }
                let position = CellReferenceIndex { sheet, row, column };
                if self.belongs_to_a_dynamic_array(position, &cell) {
                    found.push((position, cell.into_owned()));
                }
            }
        }
        found
    }

    /// Puts the dynamic anchors and their spill cells back to `snapshot`,
    /// removing the spill cells written since.
    fn restore_dynamic_spills(&mut self, snapshot: &[(CellReferenceIndex, Cell)]) {
        let written_since: Vec<CellReferenceIndex> = self
            .dynamic_spills()
            .into_iter()
            .filter(|(_, cell)| matches!(cell, Cell::SpillCell { .. }))
            .map(|(position, _)| position)
            .collect();
        for position in written_since {
            if let Ok(worksheet) = self.workbook.worksheet_mut(position.sheet) {
                let _ = worksheet.cell_clear_contents(position.row, position.column);
            }
        }
        for (position, cell) in snapshot {
            if let Ok(worksheet) = self.workbook.worksheet_mut(position.sheet) {
                let _ = worksheet.update_cell(position.row, position.column, cell.clone());
            }
        }
    }

    fn belongs_to_a_dynamic_array(&self, position: CellReferenceIndex, cell: &Cell) -> bool {
        match cell {
            Cell::ArrayFormula {
                kind: ArrayKind::Dynamic,
                ..
            } => true,
            Cell::SpillCell { a, .. } => matches!(
                self.fetch_cell(CellReferenceIndex {
                    sheet: position.sheet,
                    row: a.0,
                    column: a.1,
                })
                .as_deref(),
                Some(Cell::ArrayFormula {
                    kind: ArrayKind::Dynamic,
                    ..
                })
            ),
            _ => false,
        }
    }

    /// Brings `anchor_order` in line with the dynamic anchors that exist now,
    /// given in natural order: anchors that are gone are dropped, new ones are
    /// appended in natural order, the rest keep their relative order.
    fn sync_anchor_order(&mut self, current: Vec<CellReferenceIndex>) {
        let current_set: HashSet<CellReferenceIndex> = current.iter().copied().collect();
        let order = &mut self.evaluation.anchor_order;
        order.retain(|anchor| current_set.contains(anchor));
        let known: HashSet<CellReferenceIndex> = order.iter().copied().collect();
        order.extend(current.into_iter().filter(|a| !known.contains(a)));
    }

    /// One pass over the workbook: anchors first, then every formula, given
    /// in natural order. Returns the reason the pass had to be abandoned, if
    /// any.
    fn run_pass(
        &mut self,
        circular_anchors: &[CellKey],
        formulas: &[CellReferenceIndex],
    ) -> Option<Restart> {
        let state = &mut self.evaluation;
        state.cells.clear();
        state.stack.clear();
        state.seen.clear();
        state.seen_ranges.clear();
        // What an abandoned pass wrote is undone before the next one starts.
        state.used_areas.clear();
        state.columns.clear();
        state.columns.are_kept = true;
        state.restart = None;
        state.depth = 0;
        state.unwinding = false;
        state.loops_closed.clear();
        state.unsteady.clear();
        state.circular = circular_anchors.iter().copied().collect();
        state.in_pass = true;
        // What a formula read is put on record to be contradicted by an
        // anchor's spill. With no dynamic anchor in the workbook nothing
        // spills and nothing can contradict a read, so none is recorded: on a
        // large sheet the records were a good part of the pass.
        state.record_reads = !state.anchor_order.is_empty();
        // Dynamic links (HYPERLINK) are rebuilt on every evaluation. A round
        // that skips the steady formulas keeps theirs.
        if self.evaluation.steady.is_empty() {
            self.links.clear();
            self.sparklines.clear();
        }
        self.clear_variable_stack();
        self.clear_lambdas();

        let anchors = self.evaluation.anchor_order.clone();
        let mut restart = None;
        for cell in anchors.into_iter().chain(formulas.iter().copied()) {
            self.evaluation.root = Some(cell);
            self.evaluate_cell(cell);
            if self.evaluation.restart.is_some() {
                restart = self.evaluation.restart.take();
                break;
            }
        }
        debug_assert!(
            self.evaluation
                .used_areas
                .iter()
                .all(|(&sheet, &area)| self.used_area_covers(sheet, area)),
            "a used area kept in the pass misses a cell the pass wrote"
        );
        self.evaluation.in_pass = false;
        self.evaluation.root = None;
        self.evaluation.columns = Columns::default();
        restart
    }

    /// The value of a cell, evaluating it first if it is a formula that has
    /// not been evaluated in this pass. Reads are performed on behalf of the
    /// cell on top of the stack.
    pub(crate) fn evaluate_cell(&mut self, cell_reference: CellReferenceIndex) -> CalcResult {
        if self.evaluation.restart.is_some() || self.evaluation.unwinding {
            // The pass is being abandoned, or the recursion is unwinding;
            // nothing computed now is kept. This comes before anything is put
            // on record: a read that was not made is nobody's dependency.
            return CalcResult::EmptyCell;
        }
        // The cell is looked at, not cloned: what is needed of it is copied
        // out, and the sheet is free again before anything else is evaluated.
        enum Found {
            Nothing,
            Spill((i32, i32)),
            Formula(FormulaCell),
            Constant(CalcResult),
        }
        let follow = self.follows_reads();
        let found = match self.fetch_cell(cell_reference).as_deref() {
            None | Some(Cell::EmptyCell { .. }) => Found::Nothing,
            Some(Cell::SpillCell { a, .. }) => Found::Spill(*a),
            Some(cell) => match FormulaCell::of(cell) {
                Some(formula_cell) => Found::Formula(formula_cell),
                None => Found::Constant(self.get_cell_value(cell, cell_reference)),
            },
        };
        // The formula, if any, whose value this is.
        let source = match &found {
            Found::Formula(_) => Some(key(cell_reference)),
            Found::Spill(anchor) => Some((cell_reference.sheet, anchor.0, anchor.1)),
            _ => None,
        };
        let value = match found {
            Found::Nothing => {
                self.record_seen(cell_reference, Seen::Empty);
                CalcResult::EmptyCell
            }
            Found::Spill(anchor) => self.evaluate_spill_cell(cell_reference, anchor),
            Found::Formula(formula_cell) => {
                self.evaluate_formula_cell(cell_reference, formula_cell)
            }
            Found::Constant(value) => value,
        };
        if follow {
            let (sheet, row, column) = key(cell_reference);
            self.note_constants_read(sheet, row, column, column);
            let evaluation = &mut self.evaluation;
            if let (Some(source), Some(reader)) = (source, evaluation.stack.last()) {
                if evaluation.unsteady.contains(&source)
                    || evaluation.cells.get(&source) == Some(&CellState::Evaluating)
                {
                    evaluation.unsteady.insert(key(*reader));
                    if let Some(reads) = &mut evaluation.reads {
                        reads.insert((source, key(*reader)));
                    }
                }
            }
        }
        value
    }

    /// A spill cell holds what its anchor wrote. Only a value written by the
    /// anchor in the current pass is a value; anything else is either the
    /// anchor's business (a CSE area is fixed and forwards to its anchor) or a
    /// leftover of a previous evaluation, which is read as empty or triggers a
    /// restart so that the anchor runs first.
    fn evaluate_spill_cell(
        &mut self,
        cell_reference: CellReferenceIndex,
        anchor: (i32, i32),
    ) -> CalcResult {
        let anchor_reference = CellReferenceIndex {
            sheet: cell_reference.sheet,
            row: anchor.0,
            column: anchor.1,
        };
        let kind = match self.fetch_cell(anchor_reference).as_deref() {
            Some(Cell::ArrayFormula { kind, .. }) => Some(kind.clone()),
            _ => None,
        };
        let Some(kind) = kind else {
            // An orphan: its anchor is gone. Nothing will ever write it again.
            self.record_seen(cell_reference, Seen::Empty);
            return CalcResult::EmptyCell;
        };
        if self.evaluation.steady.contains(&key(anchor_reference)) {
            return self.stored_value(cell_reference);
        }
        let anchor_state = self.evaluation.cells.get(&key(anchor_reference)).copied();
        match (kind, anchor_state) {
            // Written by the anchor in this pass.
            (_, Some(CellState::Evaluated)) => self.stored_value(cell_reference),
            // A CSE area is fixed: its anchor is evaluated first and the cell
            // holds what it wrote. If the anchor is running, this read closes a
            // cycle, which `evaluate_cell` reports.
            (ArrayKind::Cse, Some(CellState::Evaluating)) => self.evaluate_cell(anchor_reference),
            (ArrayKind::Cse, None) => {
                self.evaluate_cell(anchor_reference);
                self.stored_value(cell_reference)
            }
            // The anchor is running and this read is on its behalf: the area
            // counts as empty until the anchor commits. If the anchor then
            // writes this position, its inputs depended on its own output.
            (ArrayKind::Dynamic, Some(CellState::Evaluating)) => {
                self.record_seen(cell_reference, Seen::Empty);
                CalcResult::EmptyCell
            }
            // Left over from a previous evaluation: the anchor should have run
            // before anyone read its cells. Restart with it before the reader.
            // Outside a pass there is no driver, so the anchor is simply
            // evaluated now.
            (ArrayKind::Dynamic, None) => {
                if self.evaluation.in_pass {
                    // Inside a pass the driver has always set the root.
                    let reader = self.evaluation.root.unwrap_or(anchor_reference);
                    self.evaluation.restart = Some(Restart::StaleRead {
                        anchor: anchor_reference,
                        reader,
                    });
                    CalcResult::EmptyCell
                } else {
                    self.evaluate_cell(anchor_reference);
                    self.stored_value(cell_reference)
                }
            }
        }
    }

    fn evaluate_formula_cell(
        &mut self,
        cell_reference: CellReferenceIndex,
        cell: FormulaCell,
    ) -> CalcResult {
        let key = key(cell_reference);
        match self.evaluation.cells.get(&key) {
            Some(CellState::Evaluating) => {
                if self.is_intended_loop(cell_reference) {
                    self.evaluation.loops_closed.push(cell_reference);
                    return match self.evaluation.loop_values.get(&key) {
                        Some(value) => value.clone(),
                        None => self.loop_start(&key),
                    };
                }
                self.mark_cycle(cell_reference);
                return circular_reference(cell_reference);
            }
            Some(CellState::Evaluated) => return self.stored_value(cell_reference),
            None if self.evaluation.steady.contains(&key) => {
                return self.stored_value(cell_reference);
            }
            None => {}
        }
        self.evaluation.cells.insert(key, CellState::Evaluating);
        // Everything above this length is this cell and what it needs.
        let base = self.evaluation.stack.len();
        self.evaluation.stack.push(cell_reference);
        if self.too_deep() {
            // Too deep. The cell is not run: it stays on the stack, still
            // `Evaluating`, and so will every cell above it as the recursion
            // unwinds. They are run again from the top once it has.
            self.evaluation.unwinding = true;
            return CalcResult::EmptyCell;
        }
        let result = self.run_top(cell_reference, cell);
        if self.evaluation.depth > 0 || !self.evaluation.unwinding {
            return result;
        }
        // This is the outermost formula and the recursion below it got too
        // deep. It has unwound: nothing is running, and the stack holds this
        // cell and the cells it is waiting for, the deepest on top, none of
        // them evaluated. Run them from the top. A cell that completes leaves
        // the stack and the one below finds it evaluated. A cell that reads
        // further down than the limit allows unwinds again, with more cells on
        // the stack, and the replay carries on from the new top. Every cell is
        // pushed once in a pass, so this ends.
        self.replay(base);
        if self.evaluation.restart.is_some() {
            return CalcResult::EmptyCell;
        }
        self.stored_value(cell_reference)
    }

    /// Whether the recursion has gone as deep as it is allowed to, in formulas
    /// or in stack. Never true for the outermost formula, which has to run.
    fn too_deep(&mut self) -> bool {
        let here = stack_address();
        if self.evaluation.depth == 0 {
            self.evaluation.stack_base = here;
            return false;
        }
        self.evaluation.depth >= self.evaluation.max_depth
            || self.evaluation.stack_base.abs_diff(here) >= self.evaluation.max_stack
    }

    /// Runs the cells left on the stack above `base` by an unwind, from the
    /// top, until they are all evaluated or the pass is abandoned.
    fn replay(&mut self, base: usize) {
        while self.evaluation.unwinding {
            self.evaluation.unwinding = false;
            while self.evaluation.stack.len() > base
                && !self.evaluation.unwinding
                && self.evaluation.restart.is_none()
            {
                let Some(&top) = self.evaluation.stack.last() else {
                    break;
                };
                let formula_cell = self.fetch_cell(top).as_deref().and_then(FormulaCell::of);
                match formula_cell {
                    Some(cell) => {
                        self.run_top(top, cell);
                    }
                    None => {
                        // Not expected: nothing replaces a formula during a
                        // pass. Let go of it rather than loop on it.
                        self.evaluation.stack.pop();
                        self.evaluation.cells.insert(key(top), CellState::Evaluated);
                    }
                }
            }
        }
    }

    /// Runs the formula of the cell on top of the stack, stores the result and
    /// takes the cell off the stack. If the pass is being abandoned nothing is
    /// stored. If the recursion is unwinding nothing is stored either, and the
    /// cell stays on the stack, `Evaluating`: it has not been evaluated yet.
    /// A read that closes a loop through it is then still a cycle.
    fn run_top(&mut self, cell_reference: CellReferenceIndex, cell: FormulaCell) -> CalcResult {
        let key = key(cell_reference);
        // A formula can attach a link to its cell as it runs (HYPERLINK). A
        // run that was abandoned to an unwind may have attached one on the
        // strength of values it never really read; this run decides afresh.
        if !self.sparklines.is_empty() {
            self.sparklines.remove(&key);
        }
        if !self.links.is_empty() {
            self.links.remove(&key);
        }
        crate::clock::starts(cell_reference);
        self.evaluation.depth += 1;
        let result = if self.evaluation.circular.contains(&key) {
            circular_reference(cell_reference)
        } else {
            self.compute_formula(cell_reference, cell.f)
        };
        self.evaluation.depth -= 1;
        if self.evaluation.unwinding {
            return CalcResult::EmptyCell;
        }
        // The cell may have been found on a cycle while it ran.
        let result = if self.evaluation.circular.contains(&key) {
            circular_reference(cell_reference)
        } else {
            result
        };
        let stored = if self.evaluation.restart.is_some() {
            // Abandoned pass: store nothing.
            Ok(())
        } else {
            self.set_cells_with_result(cell_reference, cell, &result)
        };
        self.evaluation.stack.pop();
        if let Err(message) = stored {
            // Not expected to happen; keep the cell from being evaluated again.
            self.evaluation.cells.insert(key, CellState::Evaluated);
            return CalcResult::new_error(Error::ERROR, cell_reference, message);
        }
        if self.evaluation.restart.is_some() {
            return CalcResult::EmptyCell;
        }
        self.evaluation.cells.insert(key, CellState::Evaluated);
        // Return what was stored, so that a dependent evaluated in this pass
        // sees the same value it would read from the sheet later: the first
        // element of a spilled array, or the error the result was turned into.
        self.stored_value(cell_reference)
    }

    /// Runs the parsed formula and turns a reference into a value or an array.
    fn compute_formula(&mut self, cell_reference: CellReferenceIndex, formula: i32) -> CalcResult {
        // Shares the formula, it does not copy it.
        let node =
            Arc::clone(&self.parsed_formulas[cell_reference.sheet as usize][formula as usize].0);
        self.compute_node(&node, cell_reference)
    }

    fn compute_node(&mut self, node: &Node, cell_reference: CellReferenceIndex) -> CalcResult {
        let result = match node {
            // What the last sum of a formula gives is all that the cell shows
            Node::OpSumKind { kind, left, right } => {
                let sign = if matches!(kind, OpSum::Minus) {
                    -1.0
                } else {
                    1.0
                };
                self.handle_arithmetic(left, right, cell_reference, &|a, b| {
                    Ok(last_sum(a, sign * b))
                })
            }
            node => self.evaluate_node_in_context(node, cell_reference),
        };
        match result {
            CalcResult::Range { left, right } => {
                if left == right {
                    self.evaluate_cell(left)
                } else {
                    let height = right.row - left.row + 1;
                    let width = right.column - left.column + 1;
                    if cell_reference.row + height - 1 > LAST_ROW
                        || cell_reference.column + width - 1 > LAST_COLUMN
                    {
                        CalcResult::new_error(
                            Error::SPILL,
                            cell_reference,
                            "Spill would exceed worksheet bounds".to_string(),
                        )
                    } else {
                        CalcResult::Array(self.evaluate_range(left, right))
                    }
                }
            }
            CalcResult::Lambda(_) => CalcResult::new_error(
                Error::CALC,
                cell_reference,
                "A LAMBDA was returned but not called".to_string(),
            ),
            result => result,
        }
    }

    /// What a formula, without `=`, gives once everything is calculated, by row.
    /// It is in no cell. Each result has the style of the cell that it comes
    /// from, where the formula only puts cells in other places, and otherwise
    /// the plain one. An empty one is `None`.
    pub fn results_of(&mut self, formula: &str) -> Vec<Vec<Option<Cell>>> {
        let cell = CellReferenceIndex {
            sheet: 0,
            row: 1,
            column: 1,
        };
        let context = CellReferenceRC {
            sheet: self.workbook.worksheets[0].get_name(),
            row: 1,
            column: 1,
        };
        let node = self.parser.parse(formula, &context);
        let area = |model: &Self, left: CellReferenceIndex, right: CellReferenceIndex| {
            // Whole columns and rows end with what is in them.
            let used = model.workbook.worksheet(left.sheet).ok()?.dimension();
            let end = |at: i32, last: i32, used: i32, first: i32| match at == last {
                true => used.max(first),
                false => at,
            };
            Some(CellReferenceIndex {
                sheet: left.sheet,
                row: end(right.row, LAST_ROW, used.max_row, left.row),
                column: end(right.column, LAST_COLUMN, used.max_column, left.column),
            })
        };
        let values = match self.evaluate_node_with_reference(&node, cell) {
            CalcResult::Range { left, right } => match area(self, left, right) {
                Some(right) => self.evaluate_range(left, right),
                None => Vec::new(),
            },
            _ => match self.compute_node(&node, cell) {
                CalcResult::Array(values) => values,
                CalcResult::Number(number) => vec![vec![ArrayNode::Number(number)]],
                CalcResult::String(text) => vec![vec![ArrayNode::String(text)]],
                CalcResult::Boolean(value) => vec![vec![ArrayNode::Boolean(value)]],
                CalcResult::Error { error, .. } => vec![vec![ArrayNode::Error(error)]],
                _ => vec![vec![ArrayNode::Empty]],
            },
        };
        let styles = self
            .styles_in_place(&node, cell)
            .map(|styles| self.compute_node(&styles, cell));
        let style = |row: usize, column: usize| match &styles {
            Some(CalcResult::Array(styles)) => match styles.get(row).and_then(|r| r.get(column)) {
                Some(ArrayNode::Number(style)) => *style as i32,
                _ => 0,
            },
            _ => 0,
        };
        let mut results = Vec::with_capacity(values.len());
        for (row, values) in values.into_iter().enumerate() {
            let mut cells = Vec::with_capacity(values.len());
            for (column, value) in values.into_iter().enumerate() {
                let s = style(row, column);
                cells.push(match value {
                    ArrayNode::Empty => None,
                    ArrayNode::Boolean(v) => Some(Cell::BooleanCell { v, s }),
                    ArrayNode::Number(v) => Some(Cell::NumberCell { v, s }),
                    ArrayNode::Error(ei) => Some(Cell::ErrorCell { ei, s }),
                    ArrayNode::String(text) => Some(Cell::SharedString {
                        si: self.shared_string(&text),
                        s,
                    }),
                });
            }
            results.push(cells);
        }
        results
    }

    /// The formula with the styles of cells, as numbers, in place of the cells,
    /// if it only puts them in other places. So they go where the cells go.
    fn styles_in_place(&mut self, node: &Node, cell: CellReferenceIndex) -> Option<Node> {
        use crate::functions::Function::*;
        let styles_of = |model: &Self, left: CellReferenceIndex, right: CellReferenceIndex| {
            let sheet = model.workbook.worksheet(left.sheet).ok()?;
            let used = sheet.dimension();
            // Beyond it there is nothing to look like.
            let rows = left.row..=right.row.min(used.max_row.max(left.row));
            let columns = left.column..=right.column.min(used.max_column.max(left.column));
            let row = |row: i32| {
                let styles = columns.clone();
                let styles = styles.map(|column| sheet.get_style(row, column));
                styles
                    .map(|style| ArrayNode::Number(style.into()))
                    .collect()
            };
            Some(Node::ArrayKind(rows.map(row).collect()))
        };
        let (kind, args) = match node {
            Node::FunctionKind { kind, args } => (kind, args),
            node => {
                return match self.evaluate_node_with_reference(node, cell) {
                    CalcResult::Range { left, right } => styles_of(self, left, right),
                    _ => None,
                }
            }
        };
        let of_cells = match kind {
            Hstack | Vstack => args.len(),
            Transpose | Choosecols | Chooserows | Take | Drop | Expand | Filter | Sortby
            | Tocol | Torow | Wrapcols | Wraprows => 1,
            _ => 0,
        };
        if of_cells == 0 || args.is_empty() {
            return None;
        }
        let mut args = args.clone();
        for arg in &mut args[..of_cells] {
            *arg = match self.styles_in_place(arg, cell) {
                Some(styles) => styles,
                // What is calculated beside cells has the plain style.
                None => match self.compute_node(arg, cell) {
                    CalcResult::Array(values) => {
                        let plain = |row: &Vec<_>| vec![ArrayNode::Number(0.0); row.len()];
                        Node::ArrayKind(values.iter().map(plain).collect())
                    }
                    _ => Node::NumberKind(0.0),
                },
            };
        }
        Some(Node::FunctionKind {
            kind: kind.clone(),
            args,
        })
    }

    /// The value currently stored at a position, empty if there is no cell.
    fn stored_value(&self, cell_reference: CellReferenceIndex) -> CalcResult {
        match self.fetch_cell(cell_reference) {
            Some(cell) => self.get_cell_value(&cell, cell_reference),
            None => CalcResult::EmptyCell,
        }
    }

    /// Whether the loop that a read closes at `from` goes through a cell where
    /// a loop is intended.
    fn is_intended_loop(&self, from: CellReferenceIndex) -> bool {
        if self.evaluation.every_loop {
            return true;
        }
        !self.evaluation.loop_cells.is_empty()
            && self
                .evaluation
                .stack
                .iter()
                .rev()
                .take_while(|cell| **cell != from)
                .chain([&from])
                .any(|cell| self.evaluation.loop_cells.contains(&key(*cell)))
    }

    /// A read closed a loop at `from`: every cell on the stack from `from` to the
    /// top is on the loop. They all store `#CIRC!`, whatever their formula would
    /// have made of the error, so that the verdict does not depend on where the
    /// recursion entered the loop.
    fn mark_cycle(&mut self, from: CellReferenceIndex) {
        let Some(start) = self.evaluation.stack.iter().rposition(|c| *c == from) else {
            return;
        };
        for cell in &self.evaluation.stack[start..] {
            self.evaluation.circular.insert(key(*cell));
        }
    }

    /// Records what the formula being evaluated found at a position, together
    /// with the root of the current recursion, the cell the driver is
    /// evaluating. The first record of each kind is kept. Reads made outside
    /// a pass are nobody's dependency.
    pub(crate) fn record_seen(&mut self, position: CellReferenceIndex, seen: Seen) {
        self.evaluation.record_seen(position, seen);
    }

    /// Records that the formula being evaluated depends on every position of a
    /// rectangle and found them all empty, on behalf of the root. Used for the
    /// part of a whole-column or whole-row range that a walk skips because it
    /// lies outside the sheet's used area (`clip_to_used_area`).
    pub(crate) fn record_seen_empty_range(
        &mut self,
        sheet: u32,
        row1: i32,
        column1: i32,
        row2: i32,
        column2: i32,
    ) {
        if !self.evaluation.in_pass
            || !self.evaluation.record_reads
            || row1 > row2
            || column1 > column2
        {
            return;
        }
        if let Some(root) = self.evaluation.root {
            self.evaluation.seen_ranges.push(SeenRange {
                root,
                sheet,
                row1,
                column1,
                row2,
                column2,
            });
        }
    }

    /// Clips a whole-column or whole-row range to the sheet's used area, so
    /// that a function walking it visits only the cells that can hold
    /// something. Returns the bottom-right corner to walk to. The cells the
    /// walk will skip are put on record as read empty first: the formula
    /// depends on them, and a spill into them must restart the pass, however
    /// the used area changes while the walk runs.
    pub(crate) fn clip_to_used_area(
        &mut self,
        sheet: u32,
        row1: i32,
        column1: i32,
        row2: i32,
        column2: i32,
    ) -> Result<(i32, i32), String> {
        let whole_rows = row1 == 1 && row2 == LAST_ROW;
        let whole_columns = column1 == 1 && column2 == LAST_COLUMN;
        if !whole_rows && !whole_columns {
            return Ok((row2, column2));
        }
        let (max_row, max_column) = self.used_area(sheet)?;
        let last_row = if whole_rows { max_row } else { row2 };
        let last_column = if whole_columns { max_column } else { column2 };
        // The remainder: the rows below the used area over the whole width,
        // and the columns beyond it within the rows that are walked.
        self.record_seen_empty_range(sheet, last_row + 1, column1, row2, column2);
        self.record_seen_empty_range(sheet, row1, last_column + 1, last_row, column2);
        Ok((last_row, last_column))
    }

    /// The last row and the last column of the sheet's used area. Finding it
    /// walks every cell of the sheet. Inside a pass it is found once and kept,
    /// and every cell the pass writes, an array formula's or a spill's, is
    /// added to it (`note_cells_written`). A cell the pass removes is not
    /// taken away: an area that is too large only makes a walk visit cells
    /// that are empty. Outside a pass it is found every time.
    pub(crate) fn used_area(&mut self, sheet: u32) -> Result<(i32, i32), String> {
        let is_kept = self.evaluation.in_pass || self.evaluation.columns.are_kept;
        if is_kept {
            if let Some(&area) = self.evaluation.used_areas.get(&sheet) {
                return Ok(area);
            }
        }
        let dimension = self
            .workbook
            .worksheet(sheet)
            .map_err(|_| format!("Invalid worksheet index: '{sheet}'"))?
            .dimension();
        let area = (dimension.max_row, dimension.max_column);
        if is_kept {
            self.evaluation.used_areas.insert(sheet, area);
        }
        Ok(area)
    }

    /// Whether `area` reaches every cell of the sheet. Checked for every used
    /// area kept when a pass ends, not each time one is used: finding out
    /// walks every cell of the sheet, once per lookup over a whole column.
    fn used_area_covers(&self, sheet: u32, (max_row, max_column): (i32, i32)) -> bool {
        match self.workbook.worksheet(sheet) {
            Ok(worksheet) => {
                let dimension = worksheet.dimension();
                dimension.max_row <= max_row && dimension.max_column <= max_column
            }
            Err(_) => true,
        }
    }

    /// Adds cells the pass wrote, up to (`last_row`, `last_column`), to the
    /// used area kept for the sheet, if one is (see `used_area`).
    pub(crate) fn note_cells_written(&mut self, sheet: u32, last_row: i32, last_column: i32) {
        self.evaluation.columns.forget_sheet(sheet);
        if let Some((max_row, max_column)) = self.evaluation.used_areas.get_mut(&sheet) {
            *max_row = (*max_row).max(last_row);
            *max_column = (*max_column).max(last_column);
        }
    }

    /// Checks, on behalf of the dynamic anchor about to commit, whether writing
    /// spill cells at `writes` and removing its own spill cells at `clears` would
    /// contradict what a formula read earlier in this pass. If so, the pass is
    /// abandoned so that it can start again with the anchor first, and `true`
    /// is returned: the anchor must not write anything. When every contradicted
    /// read was made on the anchor's own behalf, the anchor is circular, unless
    /// only the removals contradict: then the cells were stale, and they go.
    pub(crate) fn spill_contradicts_a_read(
        &mut self,
        anchor: CellReferenceIndex,
        writes: &[CellKey],
        clears: &[CellKey],
    ) -> bool {
        if !self.evaluation.in_pass {
            return false;
        }
        let seen = &self.evaluation.seen;
        let ranges = &self.evaluation.seen_ranges;
        let contradicted_by_writes: Vec<CellReferenceIndex> = writes
            .iter()
            .filter_map(|p| seen.get(p).and_then(|record| record.empty))
            .chain(writes.iter().flat_map(|p| {
                ranges
                    .iter()
                    .filter(move |range| range.contains(*p))
                    .map(|range| range.root)
            }))
            .collect();
        let contradicted_by_clears: Vec<CellReferenceIndex> = clears
            .iter()
            .filter_map(|p| seen.get(p).and_then(|record| record.occupied))
            .collect();
        if contradicted_by_writes.is_empty() && contradicted_by_clears.is_empty() {
            return false;
        }
        let mut readers: Vec<CellReferenceIndex> = Vec::new();
        for root in contradicted_by_writes.iter().chain(&contradicted_by_clears) {
            if *root != anchor && !readers.contains(root) {
                readers.push(*root);
            }
        }
        self.evaluation.restart = Some(if !readers.is_empty() {
            Restart::Conflict { anchor, readers }
        } else if contradicted_by_writes.is_empty() {
            Restart::StaleCells(anchor, clears.to_vec())
        } else {
            Restart::SelfContradiction(anchor)
        });
        true
    }
}

fn circular_reference(cell_reference: CellReferenceIndex) -> CalcResult {
    CalcResult::new_error(
        Error::CIRC,
        cell_reference,
        "Circular reference detected".to_string(),
    )
}
