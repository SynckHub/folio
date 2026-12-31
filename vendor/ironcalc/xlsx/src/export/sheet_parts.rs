//! What a sheet has in other files, or in its own besides the cells: tables,
//! comments, lists to choose from and sensitivity tables.

use std::collections::{BTreeMap, HashMap};

use ironcalc_base::{
    expressions::utils::{number_to_column, parse_reference_a1},
    types::{Comment, Table},
    Model, SensitivityTable, SparklineKind,
};

use super::{
    auto_filter::get_auto_filter_xml, escape::escape_xml, styles_util::get_color_xml,
    xml_constants::XML_DECLARATION, Extras,
};
use crate::import::{Choices, Limit, Paper, SparklineIn};

const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

#[derive(Default)]
pub(crate) struct SheetParts<'a> {
    /// The number of the sheet, from 1.
    sheet: usize,
    /// Each with a number that is its own in the file.
    tables: Vec<(usize, &'a Table)>,
    comments: &'a [Comment],
    choices: &'a [Choices],
    limits: &'a [Limit],
    sparklines: &'a [SparklineIn],
    table_cells: Option<&'a HashMap<(i32, i32), Vec<(String, String)>>>,
    is_protected: bool,
    paper: Option<&'a Paper>,
    drawing: Option<&'a str>,
    pivots: &'a [String],
    slicers: Option<&'a str>,
    sensitivity: HashMap<(i32, i32), &'a SensitivityTable>,
}

/// Replaces cells where they stand by themselves, and not in a text or as a part of others.
fn replace_cells(formula: &str, cells: &str, with: &str) -> String {
    let is_of_name = |c: char| c.is_alphanumeric() || "_.!$:\\".contains(c);
    let mut new = String::new();
    let mut rest = formula;
    while let Some(at) = rest.find(cells) {
        let (before, after) = (&rest[..at], &rest[at + cells.len()..]);
        new += before;
        let is_in_text = new.matches("&quot;").count() % 2 == 1;
        let is_apart = !new.ends_with(is_of_name) && !after.starts_with(is_of_name);
        new += if is_apart && !is_in_text { with } else { cells };
        rest = after;
    }
    new + rest
}

fn cell_name(row: i32, column: i32) -> String {
    format!("{}{row}", number_to_column(column).unwrap_or_default())
}

fn range_name(row: i32, column: i32, last_row: i32, last_column: i32) -> String {
    let first = cell_name(row, column);
    if (row, column) == (last_row, last_column) {
        return first;
    }
    format!("{first}:{}", cell_name(last_row, last_column))
}

impl<'a> SheetParts<'a> {
    pub fn of_all(model: &'a Model, extras: &'a Extras) -> Vec<Self> {
        let tables: BTreeMap<_, _> = model.workbook.tables.iter().collect();
        let mut number = 0;
        let sheets = model.workbook.worksheets.iter().enumerate();
        sheets
            .map(|(index, worksheet)| {
                let own = tables.values().filter(|t| t.sheet_name == worksheet.name);
                let sensitivity = model.sensitivity_tables().iter();
                SheetParts {
                    sheet: index + 1,
                    tables: own
                        .map(|table| {
                            number += 1;
                            (number, *table)
                        })
                        .collect(),
                    comments: &worksheet.comments,
                    choices: extras.choices.get(index).map_or(&[], Vec::as_slice),
                    limits: extras.limits.get(index).map_or(&[], Vec::as_slice),
                    sparklines: extras.sparklines.get(index).map_or(&[], Vec::as_slice),
                    table_cells: extras.table_cells.get(index),
                    is_protected: extras.is_protected.get(index) == Some(&true),
                    paper: extras.papers.get(index),
                    drawing: extras.drawings.get(index).and_then(Option::as_deref),
                    slicers: extras.slicers.get(index).and_then(Option::as_deref),
                    pivots: extras.pivots.get(index).map_or(&[], Vec::as_slice),
                    sensitivity: sensitivity
                        .filter(|table| table.sheet as usize == index)
                        .map(|table| ((table.row, table.column), table))
                        .collect(),
                }
            })
            .collect()
    }

    /// The cell with a formula that names tables, for Excel to follow them as they grow.
    pub fn with_table_names(&self, row: i32, column: i32, cell: &str) -> Option<String> {
        let names = self.table_cells?.get(&(row, column))?;
        let start = cell.find("<f")?;
        let start = start + cell[start..].find('>')? + 1;
        let end = cell.find("</f>")?;
        let mut formula = cell.get(start..end)?.to_string();
        for (cells, name) in names {
            formula = replace_cells(&formula, &escape_xml(cells), &escape_xml(name));
        }
        Some(format!("{}{formula}{}", &cell[..start], &cell[end..]))
    }

    pub fn content_types(all: &[Self]) -> Vec<String> {
        let mut types = Vec::new();
        if all.iter().any(|sheet| !sheet.comments.is_empty()) {
            types.push(r#"<Default Extension="vml" ContentType="application/vnd.openxmlformats-officedocument.vmlDrawing"/>"#.to_string());
        }
        let start = "application/vnd.openxmlformats-officedocument.spreadsheetml";
        for sheet in all {
            if !sheet.comments.is_empty() {
                types.push(format!(
                    r#"<Override PartName="/xl/comments{}.xml" ContentType="{start}.comments+xml"/>"#,
                    sheet.sheet
                ));
            }
            for (number, _) in &sheet.tables {
                types.push(format!(
                    r#"<Override PartName="/xl/tables/table{number}.xml" ContentType="{start}.table+xml"/>"#
                ));
            }
        }
        types
    }

    /// What the relationships of the sheet say of its other files.
    pub fn relationships(&self) -> String {
        let mut xml = String::new();
        if !self.comments.is_empty() {
            let sheet = self.sheet;
            xml += &format!(
                "<Relationship Id=\"comments\" Type=\"{RELATIONSHIPS}/comments\" Target=\"../comments{sheet}.xml\"/>\
                 <Relationship Id=\"drawing\" Type=\"{RELATIONSHIPS}/vmlDrawing\" Target=\"../drawings/vmlDrawing{sheet}.vml\"/>"
            );
        }
        if let Some(path) = self.drawing {
            xml += &format!(
                "<Relationship Id=\"things\" Type=\"{RELATIONSHIPS}/drawing\" Target=\"/{path}\"/>"
            );
        }
        for (index, path) in self.pivots.iter().enumerate() {
            xml += &format!(
                "<Relationship Id=\"pivot{index}\" Type=\"{RELATIONSHIPS}/pivotTable\" Target=\"/{path}\"/>"
            );
        }
        if let Some(path) = self.slicers {
            xml += &format!(
                "<Relationship Id=\"slicers\" Type=\"http://schemas.microsoft.com/office/2007/relationships/slicer\" Target=\"/{path}\"/>"
            );
        }
        for (number, _) in &self.tables {
            xml += &format!(
                "<Relationship Id=\"table{number}\" Type=\"{RELATIONSHIPS}/table\" Target=\"../tables/table{number}.xml\"/>"
            );
        }
        xml
    }

    /// What makes a cell the first one of a sensitivity table, before its value.
    pub fn formula_at(&self, row: i32, column: i32) -> Option<String> {
        let table = self.sensitivity.get(&(row, column))?;
        let range = range_name(table.row, table.column, table.last_row, table.last_column);
        let name = |(_, row, column)| cell_name(row, column);
        let inputs = match (table.across.map(name), table.down.map(name)) {
            (Some(across), Some(down)) => {
                format!("dt2D=\"1\" dtr=\"1\" r1=\"{across}\" r2=\"{down}\"")
            }
            (Some(across), None) => format!("dt2D=\"0\" dtr=\"1\" r1=\"{across}\""),
            (None, Some(down)) => format!("dt2D=\"0\" dtr=\"0\" r1=\"{down}\""),
            (None, None) => return None,
        };
        Some(format!("<f t=\"dataTable\" ref=\"{range}\" {inputs}/>"))
    }

    pub fn validations_xml(&self) -> String {
        let count = self.choices.len() + self.limits.len();
        if count == 0 {
            return String::new();
        }
        let names = |ranges: &[(i32, i32, i32, i32)]| {
            let ranges = ranges.iter().map(|(a, b, c, d)| range_name(*a, *b, *c, *d));
            ranges.collect::<Vec<_>>().join(" ")
        };
        let mut xml = format!("<dataValidations count=\"{count}\">");
        for Choices { ranges, list } in self.choices {
            let ranges = names(ranges);
            xml += &format!(
                "<dataValidation type=\"list\" allowBlank=\"1\" showInputMessage=\"1\" showErrorMessage=\"1\" sqref=\"{ranges}\"><formula1>{}</formula1></dataValidation>",
                escape_xml(list)
            );
        }
        for limit in self.limits {
            let second = limit.second.as_ref();
            let second =
                second.map(|second| format!("<formula2>{}</formula2>", escape_xml(second)));
            xml += &format!(
                "<dataValidation type=\"{}\" operator=\"{}\" allowBlank=\"{}\" showInputMessage=\"1\" showErrorMessage=\"1\" sqref=\"{}\"><formula1>{}</formula1>{}</dataValidation>",
                limit.kind,
                limit.operator,
                u8::from(limit.allows_blank),
                names(&limit.ranges),
                escape_xml(&limit.first),
                second.unwrap_or_default(),
            );
        }
        xml + "</dataValidations>"
    }

    /// Only what is in the locked cells is protected, not how they look.
    pub fn protection_xml(&self) -> &'static str {
        match self.is_protected {
            true => "<sheetProtection sheet=\"1\" formatCells=\"0\" formatColumns=\"0\" formatRows=\"0\" insertColumns=\"0\" insertRows=\"0\" insertHyperlinks=\"0\"/>",
            false => "",
        }
    }

    pub fn slicers_xml(&self) -> &'static str {
        match self.slicers {
            Some(_) => "<ext uri=\"{A8765BA9-456A-4dab-B4F3-ACF838C121DE}\" xmlns:x14=\"http://schemas.microsoft.com/office/spreadsheetml/2009/9/main\"><x14:slicerList><x14:slicer r:id=\"slicers\"/></x14:slicerList></ext>",
            None => "",
        }
    }

    pub fn sparklines_xml(&self) -> String {
        if self.sparklines.is_empty() {
            return String::new();
        }
        let mut xml = String::from(
            "<ext uri=\"{05C60535-1F16-4fd2-B633-F4F36F0B64E0}\" xmlns:x14=\"http://schemas.microsoft.com/office/spreadsheetml/2009/9/main\"><x14:sparklineGroups xmlns:xm=\"http://schemas.microsoft.com/office/excel/2006/main\">",
        );
        for one in self.sparklines {
            let kind = match one.kind {
                SparklineKind::Line => "",
                SparklineKind::Column => " type=\"column\" negative=\"1\"",
                SparklineKind::WinLoss => " type=\"stacked\" negative=\"1\"",
            };
            xml += &format!(
                "<x14:sparklineGroup{kind} displayEmptyCellsAs=\"gap\">{}<x14:colorNegative rgb=\"FFF8696B\"/><x14:sparklines><x14:sparkline><xm:f>{}</xm:f><xm:sqref>{}</xm:sqref></x14:sparkline></x14:sparklines></x14:sparklineGroup>",
                get_color_xml(&one.color, "x14:colorSeries"),
                escape_xml(&one.source),
                cell_name(one.row, one.column),
            );
        }
        xml + "</x14:sparklineGroups></ext>"
    }

    /// What the beginning of the sheet says of the paper.
    pub fn sheet_pr(&self) -> &'static str {
        match self.paper {
            Some(Paper { fit: Some(_), .. }) => "<pageSetUpPr fitToPage=\"1\"/>",
            _ => "",
        }
    }

    pub fn paper_xml(&self) -> String {
        let Some(paper) = self.paper else {
            return String::new();
        };
        let mut setup = String::new();
        if let Some((width, height)) = paper.fit {
            setup += &format!(" fitToWidth=\"{width}\" fitToHeight=\"{height}\"");
        }
        if let Some(is_landscape) = paper.is_landscape {
            let name = if is_landscape {
                "landscape"
            } else {
                "portrait"
            };
            setup += &format!(" orientation=\"{name}\"");
        }
        let mut xml = String::new();
        if paper.letters {
            xml += "<printOptions headings=\"1\"/>";
        }
        if !setup.is_empty() {
            xml += &format!("<pageSetup{setup}/>");
        }
        for (name, starts, last) in [
            ("rowBreaks", &paper.rows, 16383),
            ("colBreaks", &paper.columns, 1048575),
        ] {
            if starts.is_empty() {
                continue;
            }
            let count = starts.len();
            xml += &format!("<{name} count=\"{count}\" manualBreakCount=\"{count}\">");
            for start in starts {
                xml += &format!("<brk id=\"{}\" max=\"{last}\" man=\"1\"/>", start - 1);
            }
            xml += &format!("</{name}>");
        }
        xml
    }

    /// The elements that name the other files, which come last in a sheet.
    pub fn elements_xml(&self) -> String {
        let mut xml = String::new();
        if self.drawing.is_some() {
            xml += "<drawing r:id=\"things\"/>";
        }
        if !self.comments.is_empty() {
            xml += "<legacyDrawing r:id=\"drawing\"/>";
        }
        if !self.tables.is_empty() {
            xml += &format!("<tableParts count=\"{}\">", self.tables.len());
            for (number, _) in &self.tables {
                xml += &format!("<tablePart r:id=\"table{number}\"/>");
            }
            xml += "</tableParts>";
        }
        xml
    }

    pub fn files(&self) -> Vec<(String, String)> {
        let mut files: Vec<_> = self
            .tables
            .iter()
            .map(|(number, table)| {
                let path = format!("xl/tables/table{number}.xml");
                (path, table_xml(*number, table))
            })
            .collect();
        if !self.comments.is_empty() {
            let sheet = self.sheet;
            files.push((format!("xl/comments{sheet}.xml"), self.comments_xml()));
            files.push((
                format!("xl/drawings/vmlDrawing{sheet}.vml"),
                self.drawing_xml(),
            ));
        }
        files
    }

    fn comments_xml(&self) -> String {
        let mut authors: Vec<&str> = Vec::new();
        let mut list = String::new();
        for comment in self.comments {
            let author = comment.author_name.as_str();
            let known = authors.iter().position(|name| *name == author);
            let author = known.unwrap_or_else(|| {
                authors.push(author);
                authors.len() - 1
            });
            list += &format!(
                "<comment ref=\"{}\" authorId=\"{author}\"><text><t xml:space=\"preserve\">{}</t></text></comment>",
                escape_xml(&comment.cell_ref),
                escape_xml(&comment.text)
            );
        }
        let authors = authors.iter();
        let authors: String = authors
            .map(|author| format!("<author>{}</author>", escape_xml(author)))
            .collect();
        format!("{XML_DECLARATION}\n<comments xmlns=\"{MAIN}\"><authors>{authors}</authors><commentList>{list}</commentList></comments>")
    }

    /// The boxes that Excel shows the comments in.
    fn drawing_xml(&self) -> String {
        let mut xml = "<xml xmlns:v=\"urn:schemas-microsoft-com:vml\" xmlns:o=\"urn:schemas-microsoft-com:office:office\" xmlns:x=\"urn:schemas-microsoft-com:office:excel\">\
<o:shapelayout v:ext=\"edit\"><o:idmap v:ext=\"edit\" data=\"1\"/></o:shapelayout>\
<v:shapetype id=\"_x0000_t202\" coordsize=\"21600,21600\" o:spt=\"202\" path=\"m,l,21600r21600,l21600,xe\"><v:stroke joinstyle=\"miter\"/><v:path gradientshapeok=\"t\" o:connecttype=\"rect\"/></v:shapetype>".to_string();
        for (index, comment) in self.comments.iter().enumerate() {
            let Some(cell) = parse_reference_a1(&comment.cell_ref) else {
                continue;
            };
            let (row, column) = (cell.row - 1, cell.column - 1);
            let lines = comment
                .text
                .lines()
                .map(|line| 1 + line.chars().count() / 30);
            let height = lines.sum::<usize>().clamp(3, 20) as i32;
            xml += &format!(
                "<v:shape id=\"_x0000_s{}\" type=\"#_x0000_t202\" style=\"position:absolute;visibility:hidden\" fillcolor=\"#ffffe1\" o:insetmode=\"auto\">\
<v:fill color2=\"#ffffe1\"/><v:path o:connecttype=\"none\"/><v:textbox style=\"mso-direction-alt:auto\"/>\
<x:ClientData ObjectType=\"Note\"><x:MoveWithCells/><x:SizeWithCells/>\
<x:Anchor>{}, 15, {}, 2, {}, 15, {}, 4</x:Anchor><x:AutoFill>False</x:AutoFill>\
<x:Row>{row}</x:Row><x:Column>{column}</x:Column></x:ClientData></v:shape>",
                1025 + index,
                column + 1,
                (row - 1).max(0),
                column + 4,
                (row - 1).max(0) + height,
            );
        }
        xml + "</xml>"
    }
}

fn table_xml(number: usize, table: &Table) -> String {
    let name = escape_xml(&table.display_name).into_owned();
    let columns: String = table
        .columns
        .iter()
        .map(|column| {
            let label = column.totals_row_label.iter();
            let label: String = label
                .map(|label| format!(" totalsRowLabel=\"{}\"", escape_xml(label)))
                .collect();
            let function = column.totals_row_function.iter();
            let function: String = function
                .map(|function| format!(" totalsRowFunction=\"{}\"", escape_xml(function)))
                .collect();
            format!(
                "<tableColumn id=\"{}\" name=\"{}\"{label}{function}/>",
                column.id,
                escape_xml(&column.name)
            )
        })
        .collect();
    let filter = get_auto_filter_xml(&table.auto_filter);
    let headings = if table.header_row_count == 1 {
        String::new()
    } else {
        format!(" headerRowCount=\"{}\"", table.header_row_count)
    };
    let totals = if table.totals_row_count == 0 {
        " totalsRowShown=\"0\"".to_string()
    } else {
        format!(" totalsRowCount=\"{}\"", table.totals_row_count)
    };
    let style = &table.style_info;
    let style = style.name.iter().map(|name| {
        format!(
            "<tableStyleInfo name=\"{}\" showFirstColumn=\"{}\" showLastColumn=\"{}\" showRowStripes=\"{}\" showColumnStripes=\"{}\"/>",
            escape_xml(name),
            i32::from(style.show_first_column),
            i32::from(style.show_last_column),
            i32::from(style.show_row_stripes),
            i32::from(style.show_column_stripes)
        )
    });
    let style: String = style.collect();
    format!(
        "{XML_DECLARATION}\n<table xmlns=\"{MAIN}\" id=\"{number}\" name=\"{name}\" displayName=\"{name}\" ref=\"{}\"{headings}{totals}>{filter}<tableColumns count=\"{}\">{columns}</tableColumns>{style}</table>",
        escape_xml(&table.reference),
        table.columns.len()
    )
}
