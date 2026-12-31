//! What an application needs that keeps earlier states of a workbook and
//! builds its sheets from a file format of its own.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use crate::calc_result::Range;
use crate::cf_types::CfCellResult;
use crate::evaluation::{Evaluation, SensitivityTable};
use crate::expressions::parser::{static_analysis::StaticResult, NamedVariable, Node};
use crate::expressions::types::CellReferenceIndex;
use crate::expressions::utils::relative_text;
use crate::functions::text::sparkline::Sparkline;
use crate::model::{build_shared_formula_lookup, Model};
use crate::names::ParsedDefinedName;
use crate::types::{
    Cell, DefinedName, FormulaValue, Link, NamedFunction, SheetData, StoredFormula, Styles, Table,
    Worksheet,
};
use crate::user_model::sequence_detector::detect_progression;

type Parsed = Vec<(Arc<Node>, StaticResult)>;
type ParsedNames = HashMap<(Option<u32>, String), ParsedDefinedName>;
type ParsedFunctions = HashMap<(Option<u32>, String), (Vec<NamedVariable>, Node)>;

/// A state of the workbook with all its results. Taking one costs little: what
/// is the same as in an earlier one is shared with it. The texts of the cells
/// are not in it, since a model only ever adds to them.
#[derive(Clone)]
pub struct Snapshot {
    sheets: Vec<SheetSnapshot>,
    names: Arc<Names>,
    styles: Arc<Styles>,
    links: Arc<HashMap<(u32, i32, i32), Link>>,
    sparklines: Arc<HashMap<(u32, i32, i32), Sparkline>>,
    formats: Arc<HashMap<(u32, i32, i32), Vec<CfCellResult>>>,
    evaluation: Arc<Evaluation>,
}

#[derive(Clone)]
struct SheetSnapshot {
    /// Without its cells and its formulas.
    sheet: Arc<Worksheet>,
    cells: SheetData,
    formulas: Arc<Vec<StoredFormula>>,
    parsed: Arc<Parsed>,
}

struct Names {
    sheets: Vec<String>,
    names: Vec<DefinedName>,
    functions: Vec<NamedFunction>,
    tables: HashMap<String, Table>,
    parsed: ParsedNames,
    parsed_functions: ParsedFunctions,
}

fn shared<T: Clone + PartialEq>(value: &T, earlier: Option<&Arc<T>>) -> Arc<T> {
    match earlier {
        Some(earlier) if **earlier == *value => Arc::clone(earlier),
        _ => Arc::new(value.clone()),
    }
}

impl Snapshot {
    pub fn sheet_count(&self) -> usize {
        self.sheets.len()
    }

    /// A sheet without its cells and its formulas.
    pub fn sheet(&self, sheet: u32) -> Option<&Worksheet> {
        Some(&self.sheets.get(sheet as usize)?.sheet)
    }

    pub fn cells(&self, sheet: u32) -> Option<&SheetData> {
        Some(&self.sheets.get(sheet as usize)?.cells)
    }

    pub fn formulas(&self, sheet: u32) -> Option<&[StoredFormula]> {
        Some(&self.sheets.get(sheet as usize)?.formulas)
    }

    /// Whether nothing at all was done since `earlier`, from which this one was
    /// taken.
    pub fn is_same(&self, earlier: &Snapshot) -> bool {
        self.sheets.len() == earlier.sheets.len()
            && Arc::ptr_eq(&self.names, &earlier.names)
            && self.sheets.iter().zip(&earlier.sheets).all(|(a, b)| {
                Arc::ptr_eq(&a.sheet, &b.sheet)
                    && Arc::ptr_eq(&a.formulas, &b.formulas)
                    && a.cells.differences(&b.cells).next().is_none()
            })
    }

    /// Where values were typed over others since `earlier`, from which this one
    /// was taken: one range for each sheet, around all of them. `None` if
    /// something else was done, also with a formula.
    pub fn typed_since(&self, earlier: &Snapshot) -> Option<Vec<Range>> {
        if self.sheets.len() != earlier.sheets.len() || !Arc::ptr_eq(&self.names, &earlier.names) {
            return None;
        }
        let is_value = |cell: &Option<Cow<Cell>>| {
            !matches!(
                cell.as_deref(),
                Some(Cell::CellFormula { .. } | Cell::ArrayFormula { .. } | Cell::SpillCell { .. })
            )
        };
        let mut typed = Vec::new();
        for (sheet, (now, before)) in (0..).zip(self.sheets.iter().zip(&earlier.sheets)) {
            if !Arc::ptr_eq(&now.sheet, &before.sheet)
                || !Arc::ptr_eq(&now.formulas, &before.formulas)
            {
                return None;
            }
            let mut around: Option<Range> = None;
            for (row, column, a, b) in now.cells.differences(&before.cells) {
                if !is_value(&a) || !is_value(&b) {
                    return None;
                }
                let cell = CellReferenceIndex { sheet, row, column };
                let range = around.get_or_insert(Range {
                    left: cell,
                    right: cell,
                });
                range.left.row = range.left.row.min(row);
                range.left.column = range.left.column.min(column);
                range.right.row = range.right.row.max(row);
                range.right.column = range.right.column.max(column);
            }
            typed.extend(around);
        }
        Some(typed)
    }

    pub fn styles(&self) -> &Styles {
        &self.styles
    }
}

impl<'a> Model<'a> {
    /// The state as it is now. What it has in common with `earlier` is kept
    /// once.
    pub fn snapshot(&mut self, earlier: Option<&Snapshot>) -> Snapshot {
        let mut sheets = Vec::with_capacity(self.workbook.worksheets.len());
        for (index, worksheet) in self.workbook.worksheets.iter_mut().enumerate() {
            let earlier = earlier.and_then(|earlier| {
                let same = |s: &&SheetSnapshot| s.sheet.sheet_id == worksheet.sheet_id;
                earlier
                    .sheets
                    .get(index)
                    .filter(same)
                    .or_else(|| earlier.sheets.iter().find(same))
            });
            if let Some(earlier) = earlier {
                worksheet.sheet_data.share_with(&earlier.cells);
            }
            let cells = std::mem::take(&mut worksheet.sheet_data);
            let formulas = std::mem::take(&mut worksheet.shared_formulas);
            let sheet = shared(worksheet, earlier.map(|earlier| &earlier.sheet));
            let kept = shared(&formulas, earlier.map(|earlier| &earlier.formulas));
            let parsed = &self.parsed_formulas[index];
            let parsed = match earlier.map(|earlier| &earlier.parsed) {
                Some(earlier)
                    if earlier.len() == parsed.len()
                        && earlier
                            .iter()
                            .zip(parsed)
                            .all(|(a, b)| Arc::ptr_eq(&a.0, &b.0)) =>
                {
                    Arc::clone(earlier)
                }
                _ => Arc::new(parsed.clone()),
            };
            sheets.push(SheetSnapshot {
                sheet,
                cells: cells.clone(),
                formulas: kept,
                parsed,
            });
            worksheet.sheet_data = cells;
            worksheet.shared_formulas = formulas;
        }
        let names = match earlier.map(|earlier| &earlier.names) {
            Some(names)
                if names.names == self.workbook.defined_names
                    && names.functions == self.workbook.named_functions
                    && names.tables == self.workbook.tables
                    && names.sheets == self.workbook.get_worksheet_names() =>
            {
                Arc::clone(names)
            }
            _ => Arc::new(Names {
                sheets: self.workbook.get_worksheet_names(),
                names: self.workbook.defined_names.clone(),
                functions: self.workbook.named_functions.clone(),
                tables: self.workbook.tables.clone(),
                parsed: self.parsed_defined_names.clone(),
                parsed_functions: self.parsed_named_functions.clone(),
            }),
        };
        Snapshot {
            sheets,
            names,
            styles: shared(
                &self.workbook.styles,
                earlier.map(|earlier| &earlier.styles),
            ),
            links: shared(&self.links, earlier.map(|earlier| &earlier.links)),
            sparklines: shared(&self.sparklines, earlier.map(|earlier| &earlier.sparklines)),
            formats: Arc::new(self.cf_cache.clone()),
            evaluation: Arc::new(self.evaluation.settings()),
        }
    }

    /// Goes back to a state of this model, with its results.
    pub fn restore(&mut self, snapshot: &Snapshot) {
        self.workbook.worksheets = snapshot
            .sheets
            .iter()
            .map(|sheet| Worksheet {
                sheet_data: sheet.cells.clone(),
                shared_formulas: sheet.formulas.to_vec(),
                ..(*sheet.sheet).clone()
            })
            .collect();
        self.parsed_formulas = snapshot
            .sheets
            .iter()
            .map(|sheet| sheet.parsed.to_vec())
            .collect();
        self.shared_formula_lookup = snapshot
            .sheets
            .iter()
            .map(|sheet| build_shared_formula_lookup(&sheet.formulas))
            .collect();
        let names = &snapshot.names;
        self.workbook.defined_names.clone_from(&names.names);
        self.workbook.named_functions.clone_from(&names.functions);
        self.workbook.tables.clone_from(&names.tables);
        self.parsed_defined_names.clone_from(&names.parsed);
        self.parsed_named_functions
            .clone_from(&names.parsed_functions);
        self.set_parser_names();
        self.workbook.styles.clone_from(&snapshot.styles);
        self.links.clone_from(&snapshot.links);
        self.sparklines.clone_from(&snapshot.sparklines);
        self.cf_cache.clone_from(&snapshot.formats);
        self.evaluation = snapshot.evaluation.settings();
    }

    fn set_parser_names(&mut self) {
        self.parser.set_worksheets_and_names(
            self.workbook.get_worksheet_names(),
            self.workbook.get_defined_names_with_scope(),
        );
        self.parser
            .set_named_functions(self.workbook.get_named_functions_with_scope());
    }

    /// Reads all formulas and names again, after the sheets or the names of the
    /// workbook changed. Nothing is evaluated.
    pub fn parse_again(&mut self) {
        self.set_parser_names();
        self.parsed_formulas.clear();
        self.parse_formulas();
        self.parse_defined_names();
        self.parse_named_functions();
    }

    /// Adds an empty sheet at the end. `parse_again` makes formulas find it.
    pub fn push_sheet(&mut self, name: &str) -> u32 {
        let id = self.get_new_sheet_id();
        self.workbook
            .worksheets
            .push(Self::new_empty_worksheet(name, id));
        self.parsed_formulas.push(Vec::new());
        self.shared_formula_lookup.push(Default::default());
        self.workbook.worksheets.len() as u32 - 1
    }

    /// Gives a name of the workbook to a formula, in place of what it stood
    /// for. Formulas that use a name already defined need not be read again.
    pub fn put_name(&mut self, name: &str, formula: &str) {
        let sheet = self
            .workbook
            .worksheets
            .first()
            .map(|sheet| sheet.get_name())
            .unwrap_or_default();
        let parsed = self.parse_defined_name(formula, sheet);
        self.parsed_defined_names
            .insert((None, name.to_lowercase()), parsed);
        let names = &mut self.workbook.defined_names;
        match names
            .iter_mut()
            .find(|defined| defined.sheet_id.is_none() && defined.name == name)
        {
            Some(defined) => defined.formula = formula.to_string(),
            None => {
                names.push(DefinedName {
                    name: name.to_string(),
                    formula: formula.to_string(),
                    sheet_id: None,
                    hidden: true,
                    comment: String::new(),
                });
                self.set_parser_names();
            }
        }
    }

    /// The number formats of what names stand for, by the names. Says whether they are others.
    pub fn give_names_formats(&mut self, formats: HashMap<String, String>) -> bool {
        let is_other = self.formats_of_names != formats;
        self.formats_of_names = formats;
        is_other
    }

    /// Has FORMULATEXT write something else in the place of these names.
    pub fn write_names_as(&mut self, names: HashMap<String, String>) {
        self.names_in_texts = names;
    }

    pub(crate) fn with_names_as_written(&self, formula: String) -> String {
        if self.names_in_texts.is_empty() {
            return formula;
        }
        let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '.';
        let mut text = String::with_capacity(formula.len());
        let mut rest = formula.as_str();
        while let Some(start) = rest.find(is_word) {
            let (before, word) = rest.split_at(start);
            let end = word.find(|c| !is_word(c)).unwrap_or(word.len());
            let (word, after) = word.split_at(end);
            text += before;
            text += self.names_in_texts.get(word).map_or(word, String::as_str);
            rest = after;
        }
        text + rest
    }

    /// Formulas that use the name go on as they are, without a value.
    pub fn remove_name(&mut self, name: &str) {
        self.workbook
            .defined_names
            .retain(|defined| defined.sheet_id.is_some() || defined.name != name);
        self.parsed_defined_names
            .remove(&(None, name.to_lowercase()));
        self.set_parser_names();
    }

    /// The number format that the result of a formula takes from what it is
    /// calculated from: money times two is money.
    pub fn implied_format(&self, sheet: u32, row: i32, column: i32) -> Option<String> {
        let index = self
            .workbook
            .worksheet(sheet)
            .ok()?
            .cell(row, column)?
            .get_formula()?;
        let node = &self
            .parsed_formulas
            .get(sheet as usize)?
            .get(index as usize)?
            .0;
        let units = self.compute_node_units(node, &CellReferenceIndex { sheet, row, column })?;
        Some(units.get_num_fmt())
    }

    /// Puts a formula, without `=`, in a cell. It must not be in an array or
    /// covered by a merged cell: see [`Model::clear_for_input`]. Returns whether
    /// the formula could be read.
    pub fn put_formula(
        &mut self,
        sheet: u32,
        row: i32,
        column: i32,
        formula: &str,
        style: i32,
    ) -> Result<bool, String> {
        self.workbook
            .worksheet_mut(sheet)?
            .drop_spill(row, column)?;
        let index = self.set_cell_with_formula(sheet, row, column, formula, style)?;
        let node = &self.parsed_formulas[sheet as usize][index as usize].0;
        Ok(!matches!(**node, Node::ParseErrorKind(_)))
    }

    /// The same for many formulas, of which most are filled from another one.
    /// Each is read once: `known` has where. Nothing else may change what they
    /// mean while it is used, such as a new name.
    pub fn put_one_of_many(
        &mut self,
        known: &mut HashMap<String, (i32, i32)>,
        sheet: u32,
        (row, column): (i32, i32),
        formula: &str,
        style: i32,
    ) -> Result<(), String> {
        let text = relative_text(formula, row, column);
        if let Some(from) = text.as_ref().and_then(|text| known.get(text)) {
            self.workbook
                .worksheet_mut(sheet)?
                .drop_spill(row, column)?;
            return self.copy_formula(sheet, *from, (row, column), style);
        }
        let is_read = self.put_formula(sheet, row, column, formula, style)?;
        if let Some(text) = text.filter(|_| is_read) {
            known.insert(text, (row, column));
        }
        Ok(())
    }

    /// Puts a formula in a range that it fills as one.
    #[allow(clippy::too_many_arguments)]
    pub fn put_array_formula(
        &mut self,
        sheet: u32,
        row: i32,
        column: i32,
        formula: &str,
        style: i32,
        width: i32,
        height: i32,
    ) -> Result<(), String> {
        self.set_cell_with_array_formula(sheet, row, column, formula, style, width, height)
            .map(|_| ())
    }

    /// Puts the formula of a cell in another one of the sheet, where its
    /// relative references point as far away as before.
    pub fn copy_formula(
        &mut self,
        sheet: u32,
        from: (i32, i32),
        (row, column): (i32, i32),
        style: i32,
    ) -> Result<(), String> {
        let worksheet = self.workbook.worksheet_mut(sheet)?;
        let cell = match worksheet.cell(from.0, from.1).as_deref() {
            Some(Cell::CellFormula { f, .. }) => Cell::CellFormula {
                f: *f,
                s: style,
                v: FormulaValue::Unevaluated,
            },
            Some(Cell::ArrayFormula { f, kind, .. }) => Cell::ArrayFormula {
                f: *f,
                s: style,
                r: (1, 1),
                kind: kind.clone(),
                v: FormulaValue::Unevaluated,
            },
            _ => return Err("There is no formula to copy".to_string()),
        };
        worksheet.update_cell(row, column, cell)
    }

    /// Makes room for something new in a cell: takes back what an array that is
    /// in it wrote. Fails within a fixed array and under a merged cell.
    pub fn clear_for_input(&mut self, sheet: u32, row: i32, column: i32) -> Result<(), String> {
        self.prepare_cell_for_user_input(sheet, row, column)
    }

    /// What comes after these texts, when they are the start of a series that
    /// is known: `Jan, Feb`, `Item 1`, `Q3`.
    pub fn continue_series(&self, texts: &[String], count: usize) -> Option<Vec<String>> {
        let first = texts.first()?;
        let series = detect_progression(texts, self.locale, first)?;
        Some((0..count).map(|index| series.next(index)).collect())
    }

    /// The number that stands for a text in a cell.
    pub fn intern(&mut self, text: &str) -> i32 {
        self.shared_string(text)
    }

    pub fn sensitivity_tables(&self) -> &[SensitivityTable] {
        &self.evaluation.sensitivity_tables
    }
}
