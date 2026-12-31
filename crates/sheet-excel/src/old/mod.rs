//! A workbook in the old form of Excel, from before 2007, written anew as one of now, so that all
//! that is known about those holds for it too. Excel gives copied cells of an old workbook so.
//! Pictures, charts and pivot tables are left out.

mod formulas;
mod looks;
mod records;
mod sheet;

use std::{
    borrow::Cow,
    fmt::Write as _,
    io::{Cursor, Read as _, Write as _},
};

use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

use formulas::{Other, Words};
use looks::Looks;
use records::{Data, records};

const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const OF_OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const RELATIONS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

/// What the whole workbook has.
#[derive(Default)]
struct Book {
    looks: Looks,
    words: Words,
    /// Where each sheet starts, whether it is one of cells, and how it is hidden.
    sheets: Vec<(u32, bool, u8)>,
    /// As they are written.
    strings: Vec<String>,
    names: Vec<Name>,
    is_1904: bool,
    theme: Vec<u8>,
}

struct Name {
    name: String,
    hidden: bool,
    /// The sheet that it is of, from 1.
    sheet: u16,
    formula: Option<String>,
}

/// `Workbook` is the stream of a compound file with it. None if it has a password, or if it is
/// from before 1997.
pub fn as_new(stream: &[u8]) -> Option<Vec<u8>> {
    let mut book = Book::default();
    let mut formulas = Vec::new();
    let mut all = records(stream, 0);
    let mut first = all.next().filter(|record| record.kind == 0x0809)?.data;
    (first.u16()? == 0x0600).then_some(())?;
    for mut record in all {
        match record.kind {
            // The end, and what a password hides.
            0x000A => break,
            0x002F => return None,
            0x0018 => _ = book.read_name(&mut record.data, &mut formulas),
            kind => _ = book.read(kind, &mut record.data),
        }
    }
    // They can be about names that come after them.
    for (name, (steps, extra)) in book.names.iter_mut().zip(formulas) {
        name.formula = book.words.formula(&steps, &mut Data::of(&extra), (0, 0));
    }

    let mut files = Files {
        zip: ZipWriter::new(Cursor::new(Vec::new())),
        types: String::new(),
    };
    let mut sheets = String::new();
    let mut relations = String::new();
    let mut places: Vec<Option<usize>> = Vec::new();
    for (index, (start, is_cells, state)) in book.sheets.clone().into_iter().enumerate() {
        places.push(is_cells.then_some(places.iter().flatten().count()));
        if !is_cells {
            continue;
        }
        let number = index + 1;
        let sheet = sheet::read(records(stream, start as usize), &mut book);
        let name = xml(book.words.sheets.get(index)?);
        let state = ["visible", "hidden", "veryHidden"][usize::from(state).min(2)];
        _ = write!(
            sheets,
            "<sheet name=\"{name}\" sheetId=\"{number}\" state=\"{state}\" r:id=\"rId{number}\"/>"
        );
        relations += &relation(
            number,
            "worksheet",
            &format!("worksheets/sheet{number}.xml"),
            false,
        );
        files.add_sheet(number, &sheet)?;
    }
    let mut names = String::new();
    for name in &book.names {
        // Those of functions that came later stand for nothing.
        let Some(formula) = name
            .formula
            .as_ref()
            .filter(|_| !name.name.starts_with("_xlfn."))
        else {
            continue;
        };
        let sheet = usize::from(name.sheet).checked_sub(1);
        let place = sheet.and_then(|sheet| *places.get(sheet)?);
        let place = place.map(|place| format!(" localSheetId=\"{place}\""));
        _ = write!(
            names,
            "<definedName name=\"{}\" hidden=\"{}\"{}>{}</definedName>",
            xml(&name.name),
            u8::from(name.hidden),
            place.unwrap_or_default(),
            xml(formula)
        );
    }
    let next = book.sheets.len() + 1;
    for (index, (kind, path)) in [
        ("styles", "styles.xml"),
        ("sharedStrings", "sharedStrings.xml"),
        ("theme", "theme/theme1.xml"),
    ]
    .into_iter()
    .enumerate()
    {
        if kind != "theme" || !book.theme.is_empty() {
            relations += &relation(next + index, kind, path, false);
        }
    }
    let workbook = format!(
        "<workbook xmlns=\"{MAIN}\" xmlns:r=\"{OF_OFFICE}\"><workbookPr date1904=\"{}\"/>\
         <sheets>{sheets}</sheets><definedNames>{names}</definedNames>\
         <calcPr iterate=\"{}\"/></workbook>",
        u8::from(book.is_1904),
        u8::from(repeats(stream, &book)),
    );
    files.add("xl/workbook.xml", "sheet.main", &workbook)?;
    files.add("xl/styles.xml", "styles", &book.looks.styles())?;
    let strings = format!("<sst xmlns=\"{MAIN}\">{}</sst>", book.strings.concat());
    files.add("xl/sharedStrings.xml", "sharedStrings", &strings)?;
    files.add_relations("xl/_rels/workbook.xml.rels", &relations)?;
    let start = relation(1, "officeDocument", "xl/workbook.xml", false);
    files.add_relations("_rels/.rels", &start)?;
    if !book.theme.is_empty() {
        files.write("xl/theme/theme1.xml", &book.theme)?;
    }
    files.end()
}

/// Whether formulas that go round are calculated again and again. It is said in each sheet.
fn repeats(stream: &[u8], book: &Book) -> bool {
    let mut sheets = book.sheets.iter();
    sheets.any(|(start, is_cells, _)| {
        let mut all = records(stream, *start as usize).take_while(|record| record.kind != 0x000A);
        *is_cells && all.any(|mut record| record.kind == 0x0011 && record.data.u16() == Some(1))
    })
}

impl Book {
    fn read(&mut self, kind: u16, data: &mut Data) -> Option<()> {
        match kind {
            0x0022 => self.is_1904 = data.u16()? != 0,
            0x0085 => {
                let start = data.u32()?;
                let (state, kind) = (data.u8()? & 3, data.u8()?);
                self.words.sheets.push(data.short_text()?);
                self.sheets.push((start, kind == 0, state));
            }
            0x00FC => {
                data.u32()?;
                for _ in 0..data.u32()? {
                    self.string(data)?;
                }
            }
            0x01AE => {
                data.u16()?;
                let book = match data.u16()? {
                    0x0401 => Other::This,
                    0x3A01 => Other::Functions(Vec::new()),
                    _ => Other::Elsewhere,
                };
                self.words.books.push(book);
            }
            0x0023 => {
                data.take(6)?;
                if let Some(Other::Functions(names)) = self.words.books.last_mut() {
                    names.push(data.short_text()?);
                }
            }
            0x0017 => {
                for _ in 0..data.u16()? {
                    let place = (data.u16()?, data.u16()? as i16, data.u16()? as i16);
                    self.words.places.push(place);
                }
            }
            0x0896 => {
                data.take(12)?;
                // The usual one has a number, and others are here, in a package.
                if data.u32()? == 0 {
                    let mut package = data.rest().to_vec();
                    // Each record that continues it starts as this one does.
                    while !data.is_empty() {
                        package.extend(data.rest().get(12..)?);
                    }
                    let mut package = ZipArchive::new(Cursor::new(package)).ok()?;
                    let mut theme = package.by_name("theme/theme/theme1.xml").ok()?;
                    theme.read_to_end(&mut self.theme).ok()?;
                }
            }
            _ => self.looks.read(kind, data)?,
        }
        Some(())
    }

    fn string(&mut self, data: &mut Data) -> Option<()> {
        let length = data.u16()?.into();
        let about = data.u8()?;
        let runs = if about & 0x08 != 0 { data.u16()? } else { 0 };
        let more = if about & 0x04 != 0 { data.u32()? } else { 0 };
        let text = data.letters(length, about & 1 == 1)?;
        let runs = (0..runs).map(|_| Some((data.u16()?, data.u16()?)));
        let runs: Vec<_> = runs.collect::<Option<_>>()?;
        data.take(more as usize)?;
        self.add(&text, &runs);
        Some(())
    }

    /// The number of a text with words that look other than their cell, each from a letter on.
    fn add(&mut self, text: &str, runs: &[(u16, u16)]) -> u32 {
        self.strings.push(match runs.is_empty() {
            true => format!("<si><t xml:space=\"preserve\">{}</t></si>", xml(text)),
            false => format!("<si>{}</si>", self.looks.words(text, runs)),
        });
        self.strings.len() as u32 - 1
    }

    fn read_name(&mut self, data: &mut Data, formulas: &mut Vec<(Vec<u8>, Vec<u8>)>) -> Option<()> {
        let about = data.u16()?;
        data.u8()?;
        let length = data.u8()?;
        let steps = data.u16()?;
        data.u16()?;
        let sheet = data.u16()?;
        data.take(4)?;
        let is_wide = data.u8()? & 1 == 1;
        let mut name = data.letters(length.into(), is_wide)?;
        // Those of Excel are a number.
        if about & 0x20 != 0 {
            let own = [
                "Consolidate_Area",
                "Auto_Open",
                "Auto_Close",
                "Extract",
                "Database",
                "Criteria",
                "Print_Area",
                "Print_Titles",
                "Recorder",
                "Data_Form",
                "Auto_Activate",
                "Auto_Deactivate",
                "Sheet_Title",
                "_FilterDatabase",
            ];
            let number = name.chars().next()? as usize;
            name = format!("_xlnm.{}", own.get(number)?);
        }
        let steps = data.take(steps.into())?;
        self.words.names.push(name.clone());
        formulas.push((steps, data.rest().to_vec()));
        self.names.push(Name {
            name,
            hidden: about & 1 != 0,
            sheet,
            formula: None,
        });
        Some(())
    }
}

/// The parts of a package.
struct Files {
    zip: ZipWriter<Cursor<Vec<u8>>>,
    types: String,
}

impl Files {
    fn write(&mut self, path: &str, bytes: &[u8]) -> Option<()> {
        // It is read at once, so it need not be small.
        let options = SimpleFileOptions::default();
        let options = options.compression_method(zip::CompressionMethod::Stored);
        self.zip.start_file(path, options).ok()?;
        self.zip.write_all(bytes).ok()
    }

    fn add(&mut self, path: &str, kind: &str, text: &str) -> Option<()> {
        _ = write!(
            self.types,
            "<Override PartName=\"/{path}\" ContentType=\
             \"application/vnd.openxmlformats-officedocument.spreadsheetml.{kind}+xml\"/>"
        );
        self.write(path, text.as_bytes())
    }

    fn add_relations(&mut self, path: &str, relations: &str) -> Option<()> {
        let text = format!("<Relationships xmlns=\"{RELATIONS}\">{relations}</Relationships>");
        self.write(path, text.as_bytes())
    }

    fn add_sheet(&mut self, number: usize, sheet: &sheet::Sheet) -> Option<()> {
        let mut relations = String::new();
        for (index, target) in sheet.targets.iter().enumerate() {
            relations += &relation(index + 1, "hyperlink", target, true);
        }
        if !sheet.comments.is_empty() {
            let (mut authors, mut comments) = (String::new(), String::new());
            for (index, (cell, author, text)) in sheet.comments.iter().enumerate() {
                _ = write!(authors, "<author>{}</author>", xml(author));
                _ = write!(
                    comments,
                    "<comment ref=\"{cell}\" authorId=\"{index}\"><text>\
                     <t xml:space=\"preserve\">{}</t></text></comment>",
                    xml(text)
                );
            }
            let text = format!(
                "<comments xmlns=\"{MAIN}\"><authors>{authors}</authors>\
                 <commentList>{comments}</commentList></comments>"
            );
            self.add(&format!("xl/comments{number}.xml"), "comments", &text)?;
            let target = format!("../comments{number}.xml");
            relations += &relation(sheet.targets.len() + 1, "comments", &target, false);
        }
        let text = format!(
            "<worksheet xmlns=\"{MAIN}\" xmlns:r=\"{OF_OFFICE}\">{}</worksheet>",
            sheet.text
        );
        self.add(
            &format!("xl/worksheets/sheet{number}.xml"),
            "worksheet",
            &text,
        )?;
        self.add_relations(
            &format!("xl/worksheets/_rels/sheet{number}.xml.rels"),
            &relations,
        )
    }

    fn end(mut self) -> Option<Vec<u8>> {
        let text = format!(
            "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
             <Default Extension=\"rels\" ContentType=\
             \"application/vnd.openxmlformats-package.relationships+xml\"/>\
             <Default Extension=\"xml\" ContentType=\"application/xml\"/>{}</Types>",
            self.types
        );
        self.write("[Content_Types].xml", text.as_bytes())?;
        Some(self.zip.finish().ok()?.into_inner())
    }
}

fn relation(number: usize, kind: &str, target: &str, is_outside: bool) -> String {
    format!(
        "<Relationship Id=\"rId{number}\" Type=\"{OF_OFFICE}/{kind}\" Target=\"{}\"{}/>",
        xml(target),
        if is_outside {
            " TargetMode=\"External\""
        } else {
            ""
        }
    )
}

/// A text for a file, without the letters that cannot be in one.
fn xml(text: &str) -> Cow<'_, str> {
    let is_plain =
        |c: char| !matches!(c, '&' | '<' | '>' | '"' | '\0'..='\x1F' | '\u{FFFE}'..='\u{FFFF}');
    if text.chars().all(is_plain) {
        return text.into();
    }
    let mut written = String::with_capacity(text.len() + 16);
    for c in text.chars() {
        match c {
            '&' => written += "&amp;",
            '<' => written += "&lt;",
            '>' => written += "&gt;",
            '"' => written += "&quot;",
            '\t' | '\n' | '\r' => _ = write!(written, "&#{};", c as u32),
            c if is_plain(c) => written.push(c),
            _ => {}
        }
    }
    written.into()
}
