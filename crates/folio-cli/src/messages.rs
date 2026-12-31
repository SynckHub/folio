//! What the command says by itself.

use std::{fmt::Display, io, path::Path};

use folio_package::{Damage, DiagnosticKind, FolioDocument, Harm, PartKind, Thing};
use folio_print::DiagnosticKind as PrintKind;
use sheet_excel::{Difference, Loss, Note, Report};
use slide_powerpoint::{ImportLoss, ImportLossKind};

pub const ABOUT: &str = "Read, change, check and convert folios (.folio), which hold documents, sheets and presentations, and single sheets (.fsheet) and presentations (.fslides)";
pub const GUIDE: &str = "Print what a folio is and how to work on it";
pub const GUIDE_ABOUT: &str = "How that kind of part is written, with an example";
pub const NEW: &str = "Make a folio with one document, one sheet or one presentation";
pub const TEXT: &str =
    "A file with the text of the document, sheet or presentation, or `-` for standard input";
pub const TITLE: &str = "The title of the document";
pub const SHEET: &str = "Make a sheet instead of a document";
pub const SLIDES: &str = "Make a presentation instead of a document";
pub const READ: &str = "Print the text of a folio, of one part, or of a section";
pub const NAME: &str = "The name or file of a document, a sheet or a presentation, a section of a sheet, settings.json, or fields for all fields";
/// Where a line is. Those of headers and footers have no number.
pub fn line_of(name: &str, line: Option<usize>) -> String {
    match line {
        Some(line) => format!("{name}, line {line}"),
        None => format!("{name}, header or footer"),
    }
}

pub const FROM_LINE: &str = "The line to go on from";
pub const SHOW: &str = "Print cells of sheets with their results, or a list of what the folio has";
pub const CELLS: &str = "A section (Sellers) or cells of it (Sellers!B2:D9, Payments[Total])";
pub const FORMULAS: &str = "Also print the formula of each result";
pub const FIND: &str = "Print where a text or a cell is used";
pub const ASK: &str =
    "Print the questions of sheets that wait for an answer, with what they are about";
pub const ALL: &str = "Also those that are answered";
pub const PART: &str = "Which part of its documents to read, for a table that asks for its records";
pub const PRINTED: &str =
    "A document as it prints, without its markup: the quotes of answers are words of this";
pub const EDIT: &str =
    "Change documents, fields, sheets and presentations, all or nothing, and print what it did";
pub const CHANGES: &str = "The changes as a JSON list, a file with it, or `-` for standard input";
pub const EACH_CHANGE: &str = "Each change is one of:";
pub const BY: &str = "Who makes the changes and gives the answers in it";
pub const CHECK: &str = "Print everything that is wrong; fails if anything is";
pub const QUERY: &str =
    "Print the answer to a SQL select over the tables and reports of the sheets";
pub const REPAIR: &str =
    "Make a folio of all that can be read of a damaged one, and say what is not as it was";
pub const REPAIRED: &str = "The .folio file to make; by default it is beside the damaged one";
pub const NOT_DAMAGED: &str = "This file is not damaged. `folio check` looks for mistakes in it.\n";
pub const IMPORT: &str =
    "Make a folio from a Word, PowerPoint, Excel or CSV file, and say what is different";
pub const EXPORT: &str = "Write the documents as PDF or Word, a presentation as PDF or PowerPoint, or the sheets as Excel or CSV";
pub const FROM: &str = "The .docx, .pptx, .xlsx, .xlsm, .csv or .tsv file";
pub const INTO: &str = "The .folio file to make; by default it is beside the other one";
pub const OUT: &str = "The .pdf, .docx, .pptx, .xlsx or .csv file to make";
pub const WHICH: &str =
    "The section to write as CSV, or the presentation to write as PDF or PowerPoint";
pub const REPLACE: &str = "Write over a file that is there";
pub const MERGE: &str =
    "Bring two versions of a file together that were both made of the same earlier one";
pub const MERGE_BASE: &str =
    "The version that both began with: a .folio, .fdoc, .fsheet or .fslides file";
pub const MERGE_MINE: &str = "My version";
pub const MERGE_THEIRS: &str = "Their version";
pub const MERGE_OUTPUT: &str =
    "The file to make, which must not be there; without it nothing is written";
pub const MERGE_TAKE: &str =
    "What stays in one case, by its id in the report of the same three files; can be given again";
pub const MERGE_MORE: &str = "It prints JSON: `changes` has what each side did, and `cases` what both changed, with what is in the result.
Where nobody chose, mine stays, and what one deleted and the other changed stays too.

It ends with 0 if nothing is left to choose, with 1 if there are cases that nobody chose yet (the file is written all the same), and with 2 if it could not be done and nothing is written.";
pub const TREE: &str = "Print the syntax tree of the first document";
pub const PLAIN: &str = "Print everything as plain text, for git diff";
pub const MCP: &str = "Serve these commands to an agent over the Model Context Protocol";

pub const EXPECTED_FOLIO_TEXT: &str = "expected a .folio or .fdoc file";
pub const USE_SHEET: &str = "make a sheet, with `--sheet` or \"sheet\": true";
pub const ONE_PRESENTATION: &str =
    "the file is one presentation by itself, and can have nothing else in it";

pub fn failed(message: &dyn Display) {
    eprintln!("folio: {message}");
}

/// The kinds of these parts that a file made from a folio has not, where it has all of one
/// kind, or only one presentation.
pub fn left_out(parts: &[FolioDocument], but: PartKind) -> String {
    let kinds = [
        (PartKind::Document, "documents"),
        (
            PartKind::Slides,
            match but {
                PartKind::Other => "other presentations",
                _ => "presentations",
            },
        ),
        (PartKind::Sheet, "sheets"),
    ];
    let has = |kind| kind != but && parts.iter().any(|part| part.kind() == kind);
    let names = kinds.into_iter().filter(|(kind, _)| has(*kind));
    let names: Vec<_> = names.map(|(_, name)| name).collect();
    let is_with_slides = has(PartKind::Slides) && but == PartKind::Document;
    let more = match is_with_slides {
        true => " A presentation goes in a PDF of its own: `--name`, or \"name\", says which.",
        false => "",
    };
    match names.is_empty() {
        true => String::new(),
        false => format!(
            "The {} are not in it, and go in files of their own.{more}\n",
            names.join(" and the ")
        ),
    }
}

pub const ALL_IN_SUPPORT: &str = "all the documents are in Support, which stays out of this: say which one with `--name` or \"name\", or take one out with {\"move\": \"Agreement\", \"to\": \"main\"}";

pub fn support_left_out(names: &[&str]) -> String {
    match names.is_empty() {
        true => String::new(),
        false => format!(
            "What is in Support is not in it: {}. `--name`, or \"name\", writes one of them on its own.\n",
            names.join(", ")
        ),
    }
}

pub fn in_support(names: &[String]) -> String {
    match names.is_empty() {
        true => String::new(),
        false => format!(
            "In Support, which works as before and is not printed with the others: {}\n",
            names.join(", ")
        ),
    }
}

pub fn which_presentation(names: &[&str]) -> String {
    format!(
        "say which presentation to write, with `--name` or \"name\": {}",
        names.join(", ")
    )
}

pub fn nothing_named(name: &str, names: &str) -> String {
    format!("nothing here is called `{name}`; {names}")
}

pub fn no_take(text: &str) -> String {
    format!("`{text}` does not say what to take: write the id of a case, and `=mine` or `=theirs`")
}

pub fn no_merge_kind(path: &Path) -> String {
    format!(
        "{}: only .folio, .fdoc, .fsheet and .fslides files can be merged",
        path.display()
    )
}

pub fn other_merge_kind(one: &Path, other: &Path) -> String {
    format!(
        "{} and {} are not the same kind of file",
        one.display(),
        other.display()
    )
}

pub fn file_failed(path: &Path, error: &dyn Display) -> String {
    let (path, error) = (path.display().to_string(), error.to_string());
    // Some errors say the file themselves.
    match error.starts_with(&path) {
        true => error,
        false => format!("{path}: {error}"),
    }
}

/// A folio that does not open, and what to do about it.
pub fn open_failed(path: &Path, error: &io::Error) -> String {
    let failed = file_failed(path, error);
    match error.kind() {
        io::ErrorKind::InvalidData => format!(
            "{failed}\nThe file is damaged. `folio repair`, or opening it in Folio, makes a copy with all that can still be read."
        ),
        _ => failed,
    }
}

/// What is not as it was in a repaired folio.
pub fn repaired(found: &[Damage]) -> String {
    if found.is_empty() {
        return "Everything in it is as it was.\n".into();
    }
    let lines = found.iter().map(|damage| match damage {
        Damage::List => {
            "- The list of its parts was damaged: look at their names and their order.\n".into()
        }
        Damage::Fields(names) if names.is_empty() => {
            "- The fields were damaged: look at their values.\n".into()
        }
        Damage::Fields(names) => {
            format!("- These fields lost their value: {}.\n", names.join(", "))
        }
        Damage::In(thing, harm) => {
            let thing = match thing {
                Thing::Part(name) => name.clone(),
                Thing::Comments(name) => format!("Comments of {name}"),
                Thing::Answers(name) => format!("Answers in {name}"),
                Thing::Picture(name) => format!("Picture {name}"),
                Thing::File(path) => path.clone(),
            };
            let harm = match harm {
                Harm::Mended => "a small damage is repaired, and nothing is missing".into(),
                Harm::Wrong(Some(line)) => format!("damaged, first at line {line}"),
                Harm::Wrong(None) => "damaged, and nothing shows where: compare it".into(),
                Harm::Cut => "its end is missing".into(),
                Harm::Lost => "lost".into(),
                Harm::Unlisted => "was not in the list of parts, and is now its last".into(),
                Harm::Twice => "was there twice, with differences: this is the first".into(),
            };
            format!("- {thing}: {harm}.\n")
        }
    });
    lines.collect()
}

pub fn made(path: &Path) -> String {
    format!("Created {}.\n", path.display())
}

pub fn expected_folio(path: &Path) -> String {
    match sheet_format::is_tab(path) {
        true => format!("{}: a .fsheet file has no documents", path.display()),
        false => format!(
            "{}: expected a .folio, .fsheet or .fslides file",
            path.display()
        ),
    }
}

pub fn there_already(path: &Path) -> String {
    format!(
        "{}: there is a file with that name already; `--replace`, or \"replace\": true, writes over it",
        path.display()
    )
}

pub fn expected_import(path: &Path) -> String {
    format!(
        "{}: expected a .docx, .pptx, .xlsx, .xlsm, .csv or .tsv file",
        path.display()
    )
}

pub fn expected_export(path: &Path) -> String {
    format!(
        "{}: expected a .pdf, .docx, .pptx, .xlsx or .csv file",
        path.display()
    )
}

/// The name of the version before the tracked changes in a Word file.
pub fn word_changes(earlier: Option<&folio_docx::Earlier>) -> String {
    match earlier {
        Some(earlier) if !earlier.authors.is_empty() => {
            format!("Changes by {}", earlier.authors.join(", "))
        }
        _ => "Changes in the Word file".into(),
    }
}

/// What the documents of a Word file are called where nothing in them says it.
pub fn word_documents() -> folio_docx::DocumentNames<'static> {
    folio_docx::DocumentNames {
        cover: "Cover",
        contents: "Contents",
        other: &|number| format!("Document {number}"),
    }
}

pub fn losses(losses: &[folio_docx::Loss]) -> String {
    let lines = losses
        .iter()
        .map(|loss| format!("{}: {}\n", loss.location(), loss.kind));
    lines.collect()
}

/// What of a PowerPoint file is not the same in the folio.
pub fn from_powerpoint(losses: &[ImportLoss]) -> String {
    let lines = losses.iter().map(|loss| {
        let numbers: Vec<_> = loss.slides.iter().map(usize::to_string).collect();
        let slides = match numbers.len() {
            1 => format!("Slide {}", numbers[0]),
            _ => format!("Slides {}", numbers.join(", ")),
        };
        match &loss.kind {
            ImportLossKind::Charts => format!("{slides}: charts are tables with their numbers.\n"),
            ImportLossKind::Pictures => {
                format!("{slides}: pictures of a kind that cannot be shown are missing.\n")
            }
            ImportLossKind::Media => {
                format!("{slides}: only the pictures of videos and sounds are there.\n")
            }
            ImportLossKind::Objects => format!(
                "{slides}: things made with other programs are pictures, or missing if they had none.\n"
            ),
            ImportLossKind::Movement => {
                format!("{slides}: animations or transitions that Folio does not have are similar ones, or missing.\n")
            }
            ImportLossKind::Comments => "The comments could not be read.\n".into(),
            ImportLossKind::Paper => {
                "The slides have an unusual size, so there is free space at their sides.\n".into()
            }
            ImportLossKind::Font(font, own) => format!("Words in {font} are in {own}.\n"),
        }
    });
    lines.collect()
}

/// What of a presentation is not in the PowerPoint file.
pub fn to_powerpoint(losses: &[slide_powerpoint::Loss]) -> String {
    use slide_powerpoint::Loss;
    let lines = losses.iter().map(|loss| match loss {
        Loss::Window(slide, name) => {
            format!("Slide {slide}: the window `{name}` is only its name there.\n")
        }
        Loss::Picture(slide, path) => format!("Slide {slide}: not written: the picture {path}.\n"),
        Loss::Comments(count) => format!(
            "Not written: {} that are resolved or whose words are gone.\n",
            plural(*count, "comment")
        ),
    });
    lines.collect()
}

pub fn problem(kind: &DiagnosticKind) -> String {
    match kind {
        DiagnosticKind::UndefinedReference(label) => format!("Undefined cross-reference {label:?}"),
        DiagnosticKind::DuplicateLabel(label) => format!("Duplicate label {label:?}"),
        DiagnosticKind::UnfilledField(name) => format!("Unfilled field {name:?}"),
        DiagnosticKind::UnfilledFormula(expression) => {
            format!(
                "{} {expression:?}",
                folio_format::FormulaResult::unfilled_label()
            )
        }
        DiagnosticKind::FormulaError { expression, error } => {
            format!(
                "{} in {expression:?}: {error}",
                folio_format::FormulaResult::error_label()
            )
        }
        DiagnosticKind::UnknownWord(why) => why.clone(),
        DiagnosticKind::WrongPages(name, value) => {
            format!("The {name} of a document cannot be {value:?}")
        }
        DiagnosticKind::InvalidFieldName(name) => format!("Invalid field name {name:?}"),
        DiagnosticKind::UnreadableDocument { file, error } => {
            format!("Cannot read document {file:?}: {error}")
        }
        DiagnosticKind::UnlistedDocument(file) => format!("Unlisted document {file:?}"),
        DiagnosticKind::UnlistedComments => "Comments for an unlisted document".into(),
        DiagnosticKind::LineEndings => {
            "Its lines end with CR LF, or it starts with a byte order mark; a folio has only LF, \
             and the next change writes it so"
                .into()
        }
        DiagnosticKind::MalformedComments(error) => format!("Invalid comments: {error}"),
        DiagnosticKind::MalformedAuthors(error) => {
            format!("Invalid names of who made the changes: {error}")
        }
        DiagnosticKind::LostAuthors => {
            "It was changed without Folio, and who made some of its changes is not known any more"
                .into()
        }
        DiagnosticKind::DuplicateDocumentId(id) => format!("Duplicate document identifier {id:?}"),
        DiagnosticKind::DuplicateDocumentFile(file) => format!("Duplicate document file {file:?}"),
        DiagnosticKind::MissingAsset { path, error } => {
            format!("Cannot read asset {path:?}: {error}")
        }
    }
}

pub fn print_problem(kind: &PrintKind) -> String {
    match kind {
        PrintKind::MissingAsset { path, error } => format!("Missing asset: {path}: {error}"),
        PrintKind::UnresolvedCrossReference(target) => {
            format!("Unresolved cross-reference: {target}")
        }
        PrintKind::UnfilledField(name) => format!("Unfilled field: {name}"),
        PrintKind::NotRepeated(written) => format!("No records from the sheets: {written}"),
        PrintKind::UnfilledFormula(expression) => format!(
            "{}: {expression}",
            folio_format::FormulaResult::unfilled_label()
        ),
        PrintKind::FormulaError(error) => {
            format!("{}: {error}", folio_format::FormulaResult::error_label())
        }
        PrintKind::TallTableRow => {
            "Tall table row: scaled to fit on one page with its header and footnotes".into()
        }
        PrintKind::MissingGlyph(text) => format!("Missing glyph: {text}"),
    }
}

pub fn missing_font(name: &str) -> String {
    format!("This computer does not have the font {name}, so one like it is shown and printed.")
}

pub fn no_section(name: &str) -> String {
    format!("there is no section called `{name}`")
}

pub const WHICH_SECTION: &str = "say which section to write, with `--name` or \"name\"";

fn list(names: &[String]) -> String {
    const MOST: usize = 12;
    let mut text = names[..names.len().min(MOST)].join(", ");
    if names.len() > MOST {
        text += &format!(" and {} more", names.len() - MOST);
    }
    text
}

fn plural(count: usize, one: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        count => format!("{count} {one}s"),
    }
}

pub fn imported(report: &Report) -> String {
    let mut text = String::new();
    let count = plural(report.formulas, "formula");
    if report.without_result > 0 {
        let count = plural(report.without_result, "formula");
        text += &format!("{count} had no result in the file, and nothing to compare with.\n");
    }
    match report.different.len() {
        0 if report.formulas == 0 => {}
        0 => text += &format!("{count} calculated again, all with the results of Excel.\n"),
        different => {
            text +=
                &format!("{count} calculated again, {different} with another result than Excel:\n");
            for Difference {
                place,
                formula,
                excel,
                here,
            } in report.different.iter().take(20)
            {
                text += &format!("  {place} {formula}: Excel {excel}, here {here}\n");
            }
            if different > 20 {
                text += &format!("  and {} more\n", different - 20);
            }
        }
    }
    for note in &report.notes {
        text += &note_text(note);
        text += "\n";
    }
    text
}

fn note_text(note: &Note) -> String {
    match note {
        Note::Macros => "Not imported: macros.".into(),
        Note::LostCharts(cells) => format!(
            "Charts with numbers that are not in the file, and are left out or not whole, on {}.",
            list(cells)
        ),
        Note::OtherCharts(cells) => format!(
            "Charts of a kind that Folio does not have, drawn as another one, on {}.",
            list(cells)
        ),
        Note::LostThings(cells) => format!(
            "Pictures and drawings that Folio cannot show, on {}.",
            list(cells)
        ),
        Note::Controls(count) => format!("Not imported: {}.", plural(*count, "form control")),
        Note::PivotTables(cells) => format!(
            "Pivot tables that ask more than a report can, now plain values, in {}.",
            list(cells)
        ),
        Note::Bars(cells) => format!("Not imported: bars in {}.", list(cells)),
        Note::Icons(cells) => format!(
            "Not imported: icons that depend on a value, in {}.",
            list(cells)
        ),
        Note::Conditions(cells) => format!(
            "These looks with a condition are not quite the same, or could not be read: {}.",
            list(cells)
        ),
        Note::Limits(count) => format!(
            "Limits on what can be typed are now checks: {count}. They say what is wrong, and do not stop it."
        ),
        Note::LostLimits(cells) => format!(
            "Limits on what can be typed that are left out: {}.",
            list(cells)
        ),
        Note::SeveralLooks(cells) => format!(
            "These cells had words with different looks, and now have one: {}.",
            list(cells)
        ),
        Note::KeptValues(cells) => format!(
            "These cells keep their value without a formula, which needs another file, a macro or a pivot table: {}.",
            list(cells)
        ),
        Note::HiddenSheets(sheets) => format!(
            "These sheets were hidden, and are now in Support: {}.",
            list(sheets)
        ),
        Note::RenamedSheet(old, new) => format!("The sheet `{old}` is called `{new}`."),
        Note::RenamedName(old, new) => format!("The name `{old}` is now `{new}`."),
        Note::DroppedNames(count) => {
            format!("Left out: {} that nothing uses.", plural(*count, "name"))
        }
        Note::Links(count) => {
            format!("Links to files, or to places that are not there, are now plain text: {count}.")
        }
        Note::LostLists(count) => {
            format!("Lists to choose from that could not be read: {count}.")
        }
    }
}

pub fn questions_left_out(columns: &[String]) -> String {
    format!(
        "Not written: the questions of {}, and where the answers come from.\n",
        list(columns)
    )
}

pub fn exported(losses: &[Loss]) -> String {
    let lines = losses.iter().map(|loss| match loss {
        Loss::Reports(names) => format!("Reports are values there: {}.\n", list(names)),
        Loss::Things(cells) => format!("Not written: what lies on {}.\n", list(cells)),
        Loss::Checks(count) => format!("Not written: {}.\n", plural(*count, "check")),
        Loss::Questions(tables) => format!(
            "Questions are notes on the names of their columns there. Not written: where their answers come from, in {}.\n",
            list(tables)
        ),
        Loss::TextComments(count) => {
            format!("Not written: {} on text.\n", plural(*count, "comment"))
        }
        Loss::LongLists(count) => {
            format!("Lists to choose from too long for Excel: {count}.\n")
        }
        Loss::RenamedSheet(old, new) => format!("The section `{old}` is the sheet `{new}`.\n"),
        Loss::RenamedName(old, new) => format!("The name `{old}` is `{new}` there.\n"),
        Loss::LoopStarts(count) => {
            format!("Loops start from zero there: {count}.\n")
        }
        Loss::VariedElsewhere(count) => format!(
            "Sensitivity tables that vary an input of another section are values there: {count}.\n"
        ),
        Loss::Links(count) => format!("Links that are plain text there: {count}.\n"),
    });
    lines.collect()
}
