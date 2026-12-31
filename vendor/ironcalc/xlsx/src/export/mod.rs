#![allow(clippy::unwrap_used)]

mod _rels;
mod auto_filter;
mod conditional_formatting;
pub(crate) mod doc_props;
mod dxfs_styles;
mod escape;
mod shared_strings;
mod sheet_parts;
mod styles;
mod styles_util;
mod theme;
mod value_metadata;
mod workbook;
mod workbook_xml_rels;
mod worksheets;
mod xml_constants;

use std::io::BufWriter;
use std::{
    collections::HashMap,
    fs,
    io::{Cursor, Seek, Write},
};

use ironcalc_base::expressions::utils::number_to_column;
use ironcalc_base::types::{Font, SheetState, Workbook};
use ironcalc_base::{get_milliseconds_since_epoch, Model};

use self::xml_constants::XML_DECLARATION;

use crate::error::XlsxError;
use crate::import::{Choices, Limit, Paper, SparklineIn, TableStyle};
use crate::util::at_once;
use sheet_parts::SheetParts;

#[cfg(test)]
mod test;

fn get_content_types_xml(
    workbook: &Workbook,
    parts: &[SheetParts],
    files: &[File],
    has_value_metadata: bool,
) -> String {
    // A list of all files in the zip
    let mut content = vec![
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#.to_string(),
        r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#.to_string(),
        r#"<Default Extension="xml" ContentType="application/xml"/>"#.to_string(),
        r#"<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>"#.to_string(),
    ];
    for worksheet in 0..workbook.worksheets.len() {
        let sheet = format!(
            r#"<Override PartName="/xl/worksheets/sheet{}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#,
            worksheet + 1
        );
        content.push(sheet);
    }
    content.extend(SheetParts::content_types(parts));
    content.extend(files.iter().filter_map(|file| {
        let content_type = file.content_type.as_ref()?;
        let path = &file.path;
        Some(format!(
            r#"<Override PartName="/{path}" ContentType="{content_type}"/>"#
        ))
    }));
    content.push(
        r#"<Override PartName="/xl/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/>"#.to_string(),
    );
    content.extend([
        r#"<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>"#.to_string(),
        r#"<Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/>"#.to_string(),
        r#"<Override PartName="/xl/metadata.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheetMetadata+xml"/>"#.to_string(),
    ]);
    if has_value_metadata {
        for (file_name, _, content_type, _) in value_metadata::RICH_DATA_PARTS {
            content.push(format!(
                r#"<Override PartName="/xl/richData/{file_name}" ContentType="{content_type}"/>"#
            ));
        }
    }
    content.extend([
        r#"<Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>"#.to_string(),
        r#"<Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/>"#.to_string(),
        r#"<Override PartName="/docProps/custom.xml" ContentType="application/vnd.openxmlformats-officedocument.custom-properties+xml"/>"#.to_string(),
        r#"</Types>"#.to_string(),
    ]);
    format!("{XML_DECLARATION}\n{}", content.join(""))
}

/// Exports a model to an xlsx file
pub fn save_to_xlsx(model: &Model, file_name: &str) -> Result<(), XlsxError> {
    let file_path = std::path::Path::new(&file_name);
    if file_path.exists() {
        return Err(XlsxError::IO(format!("file {file_name} already exists")));
    }
    let file = fs::File::create(file_path).unwrap();
    let writer = BufWriter::new(file);
    save_xlsx_to_writer(model, writer)?;

    Ok(())
}

pub fn save_xlsx_to_writer<W: Write + Seek>(model: &Model, writer: W) -> Result<W, XlsxError> {
    save_xlsx_with(model, &Extras::default(), writer)
}

/// What a file has that the model does not know.
#[derive(Clone, Debug, Default)]
pub struct Extras {
    /// Whether Excel repeats the calculation of loops.
    pub repeats_loops: bool,
    /// By sheet, the cells that take a value from a list.
    pub choices: Vec<Vec<Choices>>,
    /// By sheet, the limits on what other cells take.
    pub limits: Vec<Vec<Limit>>,
    /// By sheet and cell, the cells of tables in its formula, and how the table calls them.
    pub table_cells: Vec<HashMap<(i32, i32), Vec<(String, String)>>>,
    /// By sheet, the charts in its cells.
    pub sparklines: Vec<Vec<SparklineIn>>,
    /// By sheet, whether its cells are locked but for those whose style says that they are not.
    pub is_protected: Vec<bool>,
    /// By sheet, how it goes on paper.
    pub papers: Vec<Paper>,
    /// By sheet, the path of the drawing with what lies on its cells, such as
    /// `xl/drawings/drawing1.xml`. It is one of the files.
    pub drawings: Vec<Option<String>>,
    /// By sheet, the paths of its pivot tables, and those of what they read.
    /// The first of these has the number 1. They are of the files too.
    pub pivots: Vec<Vec<String>>,
    pub pivot_caches: Vec<String>,
    /// By sheet, the path of the buttons that filter its pivot tables, and the paths of what they
    /// choose from.
    pub slicers: Vec<Option<String>>,
    pub slicer_caches: Vec<String>,
    pub files: Vec<File>,
    pub table_styles: Vec<TableStyle>,
    /// By the number of a shared string, its words with their fonts, if they do not all look
    /// the same.
    pub word_looks: HashMap<i32, Vec<(String, Font)>>,
}

/// One that is written as it is.
#[derive(Clone, Debug, Default)]
pub struct File {
    pub path: String,
    /// Relationships need none.
    pub content_type: Option<String>,
    pub bytes: Vec<u8>,
}

pub fn save_xlsx_with<W: Write + Seek>(
    model: &Model,
    extras: &Extras,
    writer: W,
) -> Result<W, XlsxError> {
    let workbook = &model.workbook;
    let parts = SheetParts::of_all(model, extras);
    // IronCalc does not keep track of the selected sheet or cell. The workbook
    // opens on the "focus on open" cell if it is set (and its sheet is
    // visible), and on A1 of the first visible sheet otherwise.
    let focus_on_open = model.get_focus_on_open().filter(|(sheet, _, _)| {
        workbook
            .worksheets
            .get(*sheet as usize)
            .is_some_and(|ws| ws.state == SheetState::Visible)
    });
    let selected_sheet = match focus_on_open {
        Some((sheet, _, _)) => sheet,
        None => workbook
            .worksheets
            .iter()
            .position(|ws| ws.state == SheetState::Visible)
            .unwrap_or(0) as u32,
    };
    // The errors that are written as rich values need some more parts
    let has_value_metadata = value_metadata::has_value_metadata(workbook);
    let mut zip = zip::ZipWriter::new(writer);

    // As Excel does: the files are a little larger and written much faster.
    let options = zip::write::SimpleFileOptions::default().compression_level(Some(2));

    // root folder
    zip.start_file("[Content_Types].xml", options)?;
    zip.write_all(
        get_content_types_xml(workbook, &parts, &extras.files, has_value_metadata).as_bytes(),
    )?;

    zip.add_directory("docProps", options)?;
    zip.start_file("docProps/app.xml", options)?;
    zip.write_all(doc_props::get_app_xml(workbook).as_bytes())?;
    zip.start_file("docProps/core.xml", options)?;
    let milliseconds = get_milliseconds_since_epoch();
    zip.write_all(doc_props::get_core_xml(workbook, milliseconds)?.as_bytes())?;
    zip.start_file("docProps/custom.xml", options)?;
    zip.write_all(doc_props::get_custom_xml(workbook).as_bytes())?;

    // Package-relationship item
    zip.add_directory("_rels", options)?;
    zip.start_file("_rels/.rels", options)?;
    zip.write_all(_rels::get_dot_rels(workbook).as_bytes())?;

    zip.add_directory("xl", options)?;
    zip.start_file("xl/sharedStrings.xml", options)?;
    zip.write_all(shared_strings::get_shared_strings_xml(workbook, &extras.word_looks).as_bytes())?;
    zip.start_file("xl/styles.xml", options)?;
    zip.write_all(styles::get_styles_xml(workbook, &extras.table_styles).as_bytes())?;
    zip.start_file("xl/workbook.xml", options)?;
    zip.write_all(
        workbook::get_workbook_xml(
            workbook,
            selected_sheet,
            extras.repeats_loops,
            extras.pivot_caches.len(),
            extras.slicer_caches.len(),
        )
        .as_bytes(),
    )?;
    zip.start_file("xl/metadata.xml", options)?;
    let metadata_xml = if has_value_metadata {
        value_metadata::METADATA_XML
    } else {
        include_str!("metadata.xml")
    };
    zip.write_all(metadata_xml.as_bytes())?;
    if has_value_metadata {
        zip.add_directory("xl/richData", options)?;
        for (file_name, _, _, content) in value_metadata::RICH_DATA_PARTS {
            zip.start_file(format!("xl/richData/{file_name}"), options)?;
            zip.write_all(content.as_bytes())?;
        }
    }

    zip.add_directory("xl/theme", options)?;
    zip.start_file("xl/theme/theme1.xml", options)?;
    // Texts that lie on the cells have the font of the cells, unless they say another one.
    let font = workbook.styles.fonts.first();
    let font = font.map_or("Calibri", |font| font.name.as_str());
    zip.write_all(theme::get_theme_xml(&workbook.theme, font).as_bytes())?;

    zip.add_directory("xl/_rels", options)?;
    zip.start_file("xl/_rels/workbook.xml.rels", options)?;
    zip.write_all(
        workbook_xml_rels::get_workbook_xml_rels(
            workbook,
            has_value_metadata,
            &extras.pivot_caches,
            &extras.slicer_caches,
        )
        .as_bytes(),
    )?;

    zip.add_directory("xl/worksheets", options)?;
    // sheet rels parts (one per sheet with external hyperlinks)
    let mut has_worksheet_rels = false;
    for (sheet_index, worksheet) in workbook.worksheets.iter().enumerate() {
        let relationships = parts[sheet_index].relationships();
        if let Some(rels_xml) = worksheets::get_worksheet_xml_rels(worksheet, &relationships) {
            if !has_worksheet_rels {
                zip.add_directory("xl/worksheets/_rels", options)?;
                has_worksheet_rels = true;
            }
            zip.start_file(
                format!("xl/worksheets/_rels/sheet{}.xml.rels", sheet_index + 1),
                options,
            )?;
            zip.write_all(rels_xml.as_bytes())?;
        }
    }
    // Each is written and compressed by itself, several at once.
    let indices: Vec<usize> = (0..workbook.worksheets.len()).collect();
    let written = at_once(&indices, |&sheet_index| -> Result<_, XlsxError> {
        let worksheet = &workbook.worksheets[sheet_index];
        let dimension = model
            .workbook
            .worksheet(sheet_index as u32)
            .unwrap()
            .dimension();
        let column_min_str = number_to_column(dimension.min_column).unwrap();
        let column_max_str = number_to_column(dimension.max_column).unwrap();
        let min_row = dimension.min_row;
        let max_row = dimension.max_row;
        let sheet_dimension_str = &format!("{column_min_str}{min_row}:{column_max_str}{max_row}");
        let is_sheet_selected = selected_sheet as usize == sheet_index;
        let selected_cell = match focus_on_open {
            Some((sheet, row, column)) if sheet as usize == sheet_index => (row, column),
            _ => (1, 1),
        };
        let xml = worksheets::get_worksheet_xml(
            worksheet,
            &model.parsed_formulas[sheet_index],
            sheet_dimension_str,
            is_sheet_selected,
            selected_cell,
            &parts[sheet_index],
        );
        let mut alone = zip::ZipWriter::new(Cursor::new(Vec::new()));
        alone.start_file(
            format!("xl/worksheets/sheet{}.xml", sheet_index + 1),
            options,
        )?;
        alone.write_all(xml.as_bytes())?;
        Ok(alone.finish()?)
    });
    for sheet in written {
        zip.raw_copy_file(zip::ZipArchive::new(sheet?)?.by_index_raw(0)?)?;
    }

    for (path, xml) in parts.iter().flat_map(SheetParts::files) {
        zip.start_file(path, options)?;
        zip.write_all(xml.as_bytes())?;
    }
    for file in &extras.files {
        zip.start_file(&*file.path, options)?;
        zip.write_all(&file.bytes)?;
    }

    let writer = zip.finish()?;
    Ok(writer)
}

/// Exports a model to an icalc file
pub fn save_to_icalc(model: &Model, file_name: &str) -> Result<(), XlsxError> {
    let file_path = std::path::Path::new(&file_name);
    if file_path.exists() {
        return Err(XlsxError::IO(format!("file {file_name} already exists")));
    }
    let s = bitcode::encode(&model.workbook);
    let mut file = fs::File::create(file_path)?;
    file.write_all(&s)?;

    Ok(())
}
