//! Sheets that come from a file of another program, and that go to one.
use std::{fs, path::Path, sync::Arc};

use fluent_bundle::FluentArgs;
use folio_format::Fields;
use gpui_kit::SharedString;
use sheet_core::Book;
use sheet_excel::{Loss, Note};
use sheet_format::{Package, TabFile};
use shell::{l10n::key, statistics};

use crate::{
    book_view::BookView,
    l10n::{tr, tr_args, tr_with},
    sheets::add_sheet,
};

/// The files whose sheets can come into a folio.
pub const SHEET_FILES: [&str; 5] = ["fsheet", "xlsx", "xlsm", "csv", "tsv"];

fn ends_in(path: &Path, extensions: &[&str]) -> bool {
    let of = path.extension().and_then(|extension| extension.to_str());
    of.is_some_and(|of| extensions.iter().any(|one| of.eq_ignore_ascii_case(one)))
}

pub fn is_sheet_file(path: &Path) -> bool {
    ends_in(path, &SHEET_FILES)
}

/// One new sheet, for a folio that begins with it.
pub fn new_sheets() -> Vec<TabFile> {
    let mut book = Book::open(&[]);
    book.change("", |book| add_sheet(book, 0))
        .and_then(|_| book.files())
        .expect("an empty book")
}

/// What a file has for a folio.
#[derive(Default)]
pub struct ReadSheets {
    pub tabs: Vec<TabFile>,
    /// The pictures on their cells, by their paths in the folio.
    pub pictures: Vec<(String, Arc<[u8]>)>,
    /// The names of those that were hidden there, which go to Support.
    pub support: Vec<String>,
    /// The fields of a folio that they use, if they come from one.
    pub fields: Fields,
    /// What is not the same here.
    pub notice: Option<SharedString>,
}

/// The sheets of a file, whose pictures take none of the names that the folio has already.
pub fn read_sheets(path: &Path, is_taken: &dyn Fn(&str) -> bool) -> Result<ReadSheets, String> {
    let with = |tabs| ReadSheets {
        tabs,
        ..Default::default()
    };
    if sheet_format::is_tab(path) {
        let package = Package::open(path).map_err(|error| error.to_string())?;
        return Ok(with(package.tabs));
    }
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    if ends_in(path, &["csv", "tsv"]) {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let tab = sheet_excel::read_csv(&bytes, &name)?;
        return Ok(with(vec![tab]));
    }
    let mut file = sheet_excel::import(&bytes, is_taken)?;
    let pictures = file.pictures.into_iter();
    Ok(ReadSheets {
        tabs: file.book.files()?,
        support: file.report.hidden_sheets().to_vec(),
        pictures: pictures.map(|(path, bytes)| (path, bytes.into())).collect(),
        fields: file.fields,
        notice: import_notice(&file.report),
    })
}

/// What an Excel file has that a folio does not take from it.
pub fn not_taken(path: &Path) -> Vec<SharedString> {
    let bytes = fs::read(path)
        .ok()
        .filter(|_| ends_in(path, &["xlsx", "xlsm"]));
    let file = bytes.and_then(|bytes| sheet_excel::import(&bytes, &|_| false).ok());
    let lost = file.map(|file| lost(&file.report)).unwrap_or_default();
    lost.into_iter().map(tr).collect()
}

fn lost(report: &sheet_excel::Report) -> Vec<&'static str> {
    let name = |note: &Note| {
        Some(match note {
            Note::Macros => key("lost-macros"),
            Note::LostCharts(_) => key("lost-charts"),
            Note::OtherCharts(_) => key("other-charts"),
            Note::LostThings(_) => key("lost-things"),
            Note::Controls(_) => key("lost-controls"),
            Note::PivotTables(_) => key("lost-pivot-tables"),
            Note::Bars(_) => key("lost-bars"),
            Note::Icons(_) => key("lost-icons"),
            Note::Conditions(_) => key("lost-conditions"),
            Note::LostLimits(_) => key("lost-limits"),
            Note::SeveralLooks(_) => key("lost-several-looks"),
            Note::Links(_) => key("lost-links"),
            Note::KeptValues(_) => key("lost-formulas"),
            Note::LostLists(_) => key("lost-lists"),
            _ => return None,
        })
    };
    report.notes.iter().filter_map(name).collect()
}

fn import_notice(report: &sheet_excel::Report) -> Option<SharedString> {
    let lost = lost(report);
    for name in &lost {
        statistics::count(&["lost", "xlsx", "import", name]);
    }
    if !report.different.is_empty() {
        statistics::count(&["lost", "xlsx", "import", "other-results"]);
    }
    if report.different.is_empty() && lost.is_empty() {
        return None;
    }
    let mut args = FluentArgs::new();
    args.set("different", report.different.len());
    args.set(
        "lost",
        lost.iter()
            .map(|name| tr(name))
            .collect::<Vec<_>>()
            .join(", "),
    );
    args.set("count", lost.len());
    Some(tr_args("import-notice", &args))
}

/// A file for another program.
pub struct Exported {
    pub bytes: Vec<u8>,
    losses: Vec<Loss>,
}

impl Exported {
    /// What is said once the file is there under this name.
    pub fn notice(&self, name: &str) -> SharedString {
        let things = self.losses.iter().find_map(|loss| match loss {
            Loss::Things(cells) => Some(cells.join(", ")),
            _ => None,
        });
        match things {
            Some(cells) => {
                let mut args = FluentArgs::new();
                args.set("file", name.to_owned());
                args.set("cells", cells);
                tr_args("exported-without-things", &args)
            }
            None if self.losses.is_empty() => tr_with("exported", "file", name),
            None => tr_with("exported-as-values", "file", name),
        }
    }
}

impl BookView {
    /// All the sheets as a workbook of Excel, where those in Support, by their files, are hidden.
    pub fn for_excel(&self, support: &[String]) -> Result<Exported, String> {
        let file = sheet_excel::export(&self.book, self.resources(), support)?;
        for loss in &file.losses {
            let name = match loss {
                Loss::Reports(_) => "reports",
                Loss::Things(_) => "things",
                Loss::Checks(_) => "checks",
                Loss::Questions(_) => "questions",
                Loss::TextComments(_) => "text-comments",
                Loss::LongLists(_) => "long-lists",
                Loss::RenamedSheet(..) => "renamed-sheet",
                Loss::RenamedName(..) => "renamed-name",
                Loss::LoopStarts(_) => "loop-starts",
                Loss::VariedElsewhere(_) => "varied-elsewhere",
                Loss::Links(_) => "links",
            };
            statistics::count(&["lost", "xlsx", "export", name]);
        }
        Ok(Exported {
            bytes: file.bytes,
            losses: file.losses,
        })
    }

    /// The section one is in, or the only one. There is none in some sheets.
    pub fn as_csv(&self) -> Option<Result<Exported, String>> {
        let here = self.active().map(|(id, ..)| id);
        let section = here.or_else(|| sheet_excel::section_for_csv(&self.book))?;
        let text = sheet_excel::write_csv(&self.book, section);
        Some(text.map(|text| Exported {
            bytes: text.into_bytes(),
            losses: Vec::new(),
        }))
    }

    /// That the results are not those that the folio of this name was saved
    /// with, and the words that show which ones.
    pub fn differing(&self, folio: &str) -> [SharedString; 2] {
        let mut args = FluentArgs::new();
        args.set("count", self.book.differences().len());
        args.set("file", folio.to_owned());
        [tr_args("results-differ", &args), tr("show-differences")]
    }
}
