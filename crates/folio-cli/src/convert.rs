//! Folios made from nothing or from another file, and other files from them.

use std::{
    fs,
    path::{Path, PathBuf},
};

use folio_format::{Fields, NumberedLines, parse};
use folio_package::{Container, Entries, Folio, FolioDocument, PartKind, write_file};
use sheet_core::Book;
use sheet_format::{Package, Publisher, TabFile, is_tab};
use sheet_links::windows::{Windows, WithSheets};

use crate::{
    edit::refuse_sections,
    messages,
    parts::{self, Open, Result, is_folio, is_slides, kind_name, name_of},
};

fn ends_in(path: &Path, extensions: &[&str]) -> bool {
    path.extension().is_some_and(|extension| {
        extensions
            .iter()
            .any(|known| extension.eq_ignore_ascii_case(known))
    })
}

/// Makes a file with one document, one sheet or one presentation, never in the
/// place of another file.
pub fn new(path: &Path, text: String, title: Option<&str>, kind: PartKind) -> Result<String> {
    let kind = match () {
        _ if is_tab(path) => PartKind::Sheet,
        _ if is_slides(path) => PartKind::Slides,
        _ if is_folio(path) => kind,
        _ => return Err(messages::expected_folio(path)),
    };
    if title.is_some() && kind != PartKind::Document {
        return Err("only a document has a title".into());
    }
    let failed = |error: &dyn std::fmt::Display| messages::file_failed(path, error);
    let mut answer = messages::made(path);
    let is_empty = text.trim().is_empty();
    if kind == PartKind::Slides {
        let text = if is_empty { slide_format::NEW } else { &text };
        if is_slides(path) {
            if path.exists() {
                return Err(failed(&"there is a file with that name already"));
            }
            write_file(path, text.as_bytes()).map_err(|error| failed(&error))?;
        } else {
            let mut entries = Entries::new();
            Container::add_slides(&mut entries, "Presentation 1", text.as_bytes())
                .and_then(|_| Container::write(path, &entries, None, Publisher::default()))
                .and_then(|saved| saved.finish())
                .map_err(|error| failed(&error))?;
        }
    } else if kind == PartKind::Sheet {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let name = if is_tab(path) { &name } else { "Sheet 1" };
        let tab = TabFile {
            file: Package::file_for(name, &[]),
            name: name.into(),
            text,
            ..Default::default()
        };
        save(
            path,
            &mut Book::open(&[tab]),
            Vec::new(),
            &Fields::default(),
        )?;
    } else {
        refuse_sections(&text).map_err(|problem| format!("{problem}: {}", messages::USE_SHEET))?;
        let mut fields = Fields::default();
        if let Some(title) = title {
            fields.set("title", title).expect("a valid name");
        }
        Folio::create_with_fields(path, &text, &fields, &[]).map_err(|error| failed(&error))?;
    }
    if !is_empty {
        answer += &parts::check(path)?.0;
    }
    Ok(answer)
}

fn save(
    path: &Path,
    book: &mut Book,
    pictures: Vec<(String, Vec<u8>)>,
    fields: &Fields,
) -> Result<()> {
    let mut package = Package::default();
    let failed = |error: std::io::Error| messages::file_failed(path, &error);
    package.add_fields(fields).map_err(failed)?;
    let pictures = pictures.into_iter();
    package.assets = pictures.map(|(path, bytes)| (path, bytes.into())).collect();
    book.put_in(&mut package)?;
    package
        .save_as(path, false, Publisher::default())
        .map(|_| ())
        .map_err(failed)
}

/// Makes a folio from a Word, PowerPoint, Excel or CSV file, and says what is different.
pub fn import(from: &Path, into: &Path) -> Result<String> {
    let is_word = ends_in(from, &["docx", "docm", "dotx", "dotm"]);
    let is_excel = ends_in(from, &["xlsx", "xlsm"]);
    let is_slides = ends_in(from, &["pptx", "pptm", "potx", "potm", "ppsx", "ppsm"]);
    if !is_word && !is_excel && !is_slides && !ends_in(from, &["csv", "tsv"]) {
        return Err(messages::expected_import(from));
    }
    if !is_folio(into) && (is_word || is_slides || !is_tab(into)) {
        return Err(messages::expected_folio(into));
    }
    let failed = |error: &dyn std::fmt::Display| messages::file_failed(from, error);
    let bytes = fs::read(from).map_err(|error| failed(&error))?;
    let report = if is_word {
        let imported = folio_docx::import(&bytes).map_err(|error| failed(&error))?;
        let label = messages::word_changes(imported.earlier.as_ref());
        imported
            .create(into, &messages::word_documents(), &label)
            .map_err(|error| messages::file_failed(into, &error))?;
        messages::losses(&imported.losses)
    } else if is_slides {
        let imported = slide_powerpoint::import(&bytes, &|_| false);
        let imported = imported.map_err(|error| failed(&error))?;
        let name = from.file_stem().unwrap_or_default().to_string_lossy();
        let mut entries = folio_package::Entries::default();
        imported
            .put_in(&mut entries, &name)
            .and_then(|_| Container::write(into, &entries, None, Publisher::default()))
            .map_err(|error| messages::file_failed(into, &error))?;
        messages::from_powerpoint(&imported.losses)
    } else if is_excel {
        let file = sheet_excel::import(&bytes, &|_| false);
        let mut file = file.map_err(|error| failed(&error))?;
        let pictures = std::mem::take(&mut file.pictures);
        save(into, &mut file.book, pictures, &file.fields)?;
        let hidden = file.report.hidden_sheets();
        if !hidden.is_empty() && !is_tab(into) {
            Folio::open(into)
                .and_then(|mut folio| {
                    folio.support_sheets(|part| hidden.iter().any(|name| name == part.name()))
                })
                .map_err(|error| messages::file_failed(into, &error))?;
        }
        messages::imported(&file.report)
    } else {
        let name = from.file_stem().unwrap_or_default().to_string_lossy();
        let tab = sheet_excel::read_csv(&bytes, &name)?;
        save(
            into,
            &mut Book::open(&[tab]),
            Vec::new(),
            &Fields::default(),
        )?;
        String::new()
    };
    let list = parts::call(into, "show", &serde_json::json!({}))?;
    Ok(messages::made(into) + &report + &list)
}

/// Makes a folio of what can be read of a damaged one, which stays as it is.
pub fn repair(path: &Path, into: Option<PathBuf>) -> Result<String> {
    let into = into.unwrap_or_else(|| {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        path.with_file_name(format!("{name} (repaired).folio"))
    });
    for file in [path, &into] {
        if !is_folio(file) {
            return Err(messages::expected_folio(file));
        }
    }
    let failed = |error: &dyn std::fmt::Display| messages::file_failed(path, error);
    let bytes = fs::read(path).map_err(|error| failed(&error))?;
    let Some(repair) = folio_package::repair(&bytes).map_err(|error| failed(&error))? else {
        return Ok(messages::NOT_DAMAGED.into());
    };
    repair
        .write(&into, Publisher::default())
        .and_then(|saved| saved.finish())
        .map_err(|error| match into.exists() {
            true => messages::file_failed(&into, &"there is a file with that name already"),
            false => messages::file_failed(&into, &error),
        })?;
    Ok(messages::made(&into) + &messages::repaired(&repair.found))
}

/// Writes the documents as PDF or Word, a presentation as PDF or PowerPoint, or the sheets as Excel or CSV.
/// The name is that of the presentation, or of the section that goes into the CSV file.
pub fn export(file: &Path, out: &Path, name: Option<&str>, replace: bool) -> Result<String> {
    if out.exists() && !replace {
        return Err(messages::there_already(out));
    }
    let is_word = ends_in(out, &["docx"]);
    let is_slides = ends_in(out, &["pptx"]);
    let (bytes, report) = if is_slides {
        presentation(file, name, Made::PowerPoint)?.ok_or("this folio has no presentation")?
    } else if is_word || ends_in(out, &["pdf"]) {
        let into = if is_word { Made::Word } else { Made::Pdf };
        match presentation(file, name, into)? {
            Some(slides) => slides,
            None => documents(file, is_word, name)?,
        }
    } else if ends_in(out, &["xlsx", "csv"]) {
        let is_excel = ends_in(out, &["xlsx"]);
        let mut support = Vec::new();
        let (mut left_out, (package, book)) = match is_tab(file) {
            true => (String::new(), parts::sheet_alone(file)?),
            false => {
                let folio = Open::new(file)?;
                let parts = folio.parts()?;
                let parts = parts.iter().filter(|part| part.is_support());
                support.extend(parts.map(|part| part.file().to_owned()));
                let left_out = match is_excel {
                    true => messages::left_out(&folio.parts()?, PartKind::Sheet),
                    false => String::new(),
                };
                (left_out, folio.book()?)
            }
        };
        let (bytes, report) = match is_excel {
            true => {
                let excel = sheet_excel::export(&book, &package, &support)?;
                (excel.bytes, messages::exported(&excel.losses))
            }
            false => csv(&book, name)?,
        };
        left_out += &report;
        (bytes, left_out)
    } else {
        return Err(messages::expected_export(out));
    };
    folio_package::write_file(out, &bytes).map_err(|error| messages::file_failed(out, &error))?;
    Ok(messages::made(out) + &report)
}

fn csv(book: &Book, section: Option<&str>) -> Result<(Vec<u8>, String)> {
    let id = match section {
        Some(name) => {
            let section = book.doc().named(name);
            Some(section.ok_or_else(|| messages::no_section(name))?.id)
        }
        None => sheet_excel::section_for_csv(book),
    };
    let id = id.ok_or(messages::WHICH_SECTION)?;
    let section = book.section(id)?;
    let of_table = section.table().filter(|table| table.question.is_some());
    let columns = section.columns().iter();
    let asked = columns.filter(|column| column.question.is_some());
    let asked: Vec<_> = of_table
        .map(|_| section.name.clone())
        .into_iter()
        .chain(asked.map(|column| column.name.clone()))
        .collect();
    let report = match asked.is_empty() {
        true => String::new(),
        false => messages::questions_left_out(&asked),
    };
    Ok((sheet_excel::write_csv(book, id)?.into_bytes(), report))
}

/// What a presentation is asked to become.
#[derive(Clone, Copy, PartialEq)]
enum Made {
    Pdf,
    PowerPoint,
    /// Which only documents can.
    Word,
}

/// The presentation with this name, or the only one, which for a PDF is that of a file without
/// documents.
fn presentation(file: &Path, name: Option<&str>, into: Made) -> Result<Option<(Vec<u8>, String)>> {
    if !is_folio(file) && !is_slides(file) {
        return Err(messages::expected_folio(file));
    }
    let open = Open::new(file)?;
    let slides = open.slides()?;
    let is_word = into == Made::Word;
    let part = match (name, &slides[..]) {
        // One in Support goes on its own.
        (Some(name), _)
            if open
                .named(name)?
                .is_some_and(|part| part.kind() == PartKind::Document && part.is_support()) =>
        {
            return Ok(None);
        }
        (Some(name), _) if is_word => {
            let kind = open
                .named(name)?
                .map_or("part", |part| kind_name(part.kind()));
            return Err(format!(
                "a Word file has all the documents, and never one {kind} by its name"
            ));
        }
        (Some(name), _) => open.text_part(name, PartKind::Slides)?,
        (None, slides)
            if is_word
                || slides.is_empty()
                || into == Made::Pdf && !open.documents()?.is_empty() =>
        {
            return Ok(None);
        }
        (None, [one]) => one.clone(),
        (None, slides) => {
            let names: Vec<_> = slides.iter().map(FolioDocument::name).collect();
            return Err(messages::which_presentation(&names));
        }
    };
    let deck = slide_format::Deck::parse(&open.text(part.file())?);
    let failed = |error: &dyn std::fmt::Display| messages::file_failed(file, error);
    let mut lost = String::new();
    let bytes = if into == Made::PowerPoint {
        let threads = match is_folio(file) {
            true => {
                let folio = Folio::open(file).map_err(|error| failed(&error))?;
                folio.comments(part.id()).map_err(|error| failed(&error))?
            }
            false => Vec::new(),
        };
        let made = open.with_resources(&deck, |resources| {
            slide_powerpoint::export(&deck, resources, &threads)
        })?;
        let made = made.map_err(|error| failed(&error))?;
        lost = messages::to_powerpoint(&made.losses);
        made.bytes
    } else {
        let bytes = open.with_resources(&deck, |resources| {
            folio_print::print_slides(&deck, resources).and_then(|print| print.pdf())
        })?;
        bytes.map_err(|error| failed(&error))?
    };
    let others = open.parts()?.into_iter();
    let others: Vec<_> = others.filter(|other| other.id() != part.id()).collect();
    let mut report = messages::left_out(&others, PartKind::Other) + &lost;
    for problem in open.problems_of_slides(Some(part.id()))? {
        report += &format!("{problem}\n");
    }
    Ok(Some((bytes, report)))
}

/// All the documents that are printed, or the one in Support with this name.
fn documents(file: &Path, is_word: bool, name: Option<&str>) -> Result<(Vec<u8>, String)> {
    if !is_folio(file) {
        return Err(messages::expected_folio(file));
    }
    let failed = |error: &dyn std::fmt::Display| messages::file_failed(file, error);
    let folio = Folio::open(file).map_err(|error| failed(&error))?;
    if folio.documents().is_empty() {
        return Err("this folio has no documents".into());
    }
    let mut parsed = Vec::new();
    for document in folio.documents() {
        let text = folio.document_text(document.file());
        parsed.push((
            document.file(),
            parse(&text.map_err(|error| failed(&error))?),
        ));
    }
    let documents: Vec<_> = parsed
        .iter()
        .map(|(file, document)| (Some(*file), document))
        .collect();
    let open = Open::new(file)?;
    let alone = match name {
        Some(name) => open.named(name)?,
        None => None,
    };
    if alone.is_none() && folio.documents().iter().all(|one| !one.is_printed()) {
        return Err(messages::ALL_IN_SUPPORT.into());
    }
    let texts: Vec<_> = parsed.iter().map(|(_, document)| document).collect();
    let resources = WithSheets {
        from: &folio,
        windows: &Windows::new(),
        lists: &open.lists(&texts)?,
        alone: alone.as_ref().map(FolioDocument::file),
    };
    let mut report = messages::left_out(folio.parts(), PartKind::Document);
    if alone.is_none() {
        let support = folio.documents().iter();
        let support = support.filter(|one| one.is_support() && !one.is_printed());
        let names: Vec<_> = support.map(FolioDocument::name).collect();
        report += &messages::support_left_out(&names);
    }
    if is_word {
        let mut threads = Vec::new();
        for document in folio.documents() {
            threads.push(folio.comments(document.id()).map_err(|e| failed(&e))?);
        }
        let exported = folio_docx::export_with_comments(&documents, &resources, &threads)
            .map_err(|error| failed(&error))?;
        report += &messages::losses(&exported.losses);
        return Ok((exported.bytes, report));
    }
    let layout =
        folio_print::layout_documents(&documents, &resources).map_err(|error| failed(&error))?;
    for diagnostic in layout.diagnostics() {
        let file = diagnostic.source.part.as_deref().unwrap_or_default();
        let text = parsed.iter().find(|(of, _)| *of == file);
        let text = text.map_or("", |(_, document)| document.source());
        let before = &text[..diagnostic.source.bytes.start.min(text.len())];
        let index = before.matches('\n').count();
        let line = match parsed.iter().find(|(of, _)| *of == file) {
            Some((_, document)) => NumberedLines::of(document).place(index),
            None => Some(index + 1),
        };
        report += &format!(
            "{}: {}\n",
            messages::line_of(&name_of(&folio, file), line),
            messages::print_problem(&diagnostic.kind)
        );
    }
    let bytes = layout.pdf().map_err(|error| failed(&error))?;
    Ok((bytes, report))
}
