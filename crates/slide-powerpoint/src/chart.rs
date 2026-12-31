//! A chart as one of PowerPoint's own, with its numbers in a small Excel file behind it, so that
//! somebody can change both there.

use std::fmt::Write as _;

use folio_docx::{DocxError, Escaped, write_zip};
use folio_format::{Chart, ChartKind, PageFont};
use folio_print::{chart, parts::ChartPart};
use office_chart::{Labels, Series, series};

use crate::{
    OFFICE,
    template::{Colors, XML},
};

const SHEET: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

/// The name of a column of a sheet, from 0.
fn column(mut at: usize) -> String {
    let mut name = String::new();
    loop {
        name.insert(0, char::from(b'A' + (at % 26) as u8));
        match (at / 26).checked_sub(1) {
            Some(more) => at = more,
            None => return name,
        }
    }
}

fn code(format: &str) -> &str {
    if format.is_empty() { "General" } else { format }
}

pub struct Written {
    pub chart: String,
    pub book: Vec<u8>,
}

pub fn write(part: &ChartPart, colors: &Colors, font: PageFont) -> Result<Written, DocxError> {
    let bars = (part.chart.kind == ChartKind::Timeline)
        .then(|| office_chart::bars(&part.chart, &part.colors));
    let own = bars.as_ref().unwrap_or(&part.chart);
    let len = chart::len(own);
    let mut all = series(own, &part.colors, false);
    // Each has a column, and one more before it for where its points stand.
    let mut place = 1;
    for one in &mut all {
        let cells = |place: usize| {
            let column = column(place);
            format!("Sheet1!${column}$2:${column}${}", len + 1)
        };
        if !one.across.is_empty() {
            one.across_from = Some(cells(place));
            place += 1;
        }
        one.values_from = Some(cells(place));
        one.name_from = Some(format!("Sheet1!${}$1", column(place)));
        place += 1;
    }
    let book = book(own, &all, len)?;
    let chart = office_chart::Written {
        chart: own,
        title_from: None,
        labels: Labels {
            from: Some(format!("Sheet1!$A$2:$A${}", len + 1)),
            is_wide: false,
        },
        series: all,
        has_hidden: false,
        colors: part.colors,
        fill: &|color, opacity| colors.fill(color, opacity),
        font: font.family(),
        text: part.text,
        ground: None,
        border: None,
        tail: r#"<c:externalData r:id="rId1"><c:autoUpdate val="0"/></c:externalData>"#.into(),
    };
    Ok(Written {
        chart: chart.xml(),
        book,
    })
}

/// The Excel file with the labels in its first column and each series in one of the next.
fn book(own: &Chart, all: &[Series], len: usize) -> Result<Vec<u8>, DocxError> {
    let words = |place: String, text: &str| {
        let text = Escaped(text);
        format!(r#"<c r="{place}" t="inlineStr"><is><t xml:space="preserve">{text}</t></is></c>"#)
    };
    // The columns with numbers: their name, the numbers and their format.
    let columns = all.iter().flat_map(|one| {
        let across = Some((String::new(), &one.across, &one.across_format));
        let across = across.filter(|(_, across, _)| !across.is_empty());
        across
            .into_iter()
            .chain([(one.name.clone(), &one.values, &one.format)])
    });
    let columns: Vec<_> = columns.collect();
    let mut rows = String::from(r#"<row r="1">"#);
    for (at, (name, ..)) in columns.iter().enumerate() {
        rows += &words(format!("{}1", column(at + 1)), name);
    }
    rows += "</row>";
    for label in 0..len {
        let row = label + 2;
        write!(rows, r#"<row r="{row}">"#).unwrap();
        rows += &words(format!("A{row}"), chart::label(own, label));
        for (at, (_, values, _)) in columns.iter().enumerate() {
            if let Some(value) = values.get(label).copied().flatten() {
                let (place, style) = (column(at + 1), at + 1);
                write!(
                    rows,
                    r#"<c r="{place}{row}" s="{style}"><v>{value}</v></c>"#
                )
                .unwrap();
            }
        }
        rows += "</row>";
    }
    let (mut formats, mut styles) = (String::new(), String::new());
    for (at, (.., format)) in columns.iter().enumerate() {
        let id = 164 + at;
        let format = Escaped(code(format));
        write!(
            formats,
            r#"<numFmt numFmtId="{id}" formatCode="{format}"/>"#
        )
        .unwrap();
        write!(
            styles,
            r#"<xf numFmtId="{id}" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>"#
        )
        .unwrap();
    }
    let count = columns.len();
    let relations = "http://schemas.openxmlformats.org/package/2006/relationships";
    let types = "application/vnd.openxmlformats-officedocument.spreadsheetml";
    let parts = [
        (
            "[Content_Types].xml",
            format!(
                r#"{XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="{types}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="{types}.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="{types}.styles+xml"/></Types>"#
            ),
        ),
        (
            "_rels/.rels",
            format!(
                r#"{XML}<Relationships xmlns="{relations}"><Relationship Id="rId1" Type="{OFFICE}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
            ),
        ),
        (
            "xl/workbook.xml",
            format!(
                r#"{XML}<workbook xmlns="{SHEET}" xmlns:r="{OFFICE}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#
            ),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            format!(
                r#"{XML}<Relationships xmlns="{relations}"><Relationship Id="rId1" Type="{OFFICE}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="{OFFICE}/styles" Target="styles.xml"/></Relationships>"#
            ),
        ),
        (
            "xl/styles.xml",
            format!(
                r#"{XML}<styleSheet xmlns="{SHEET}"><numFmts count="{count}">{formats}</numFmts><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="{}"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>{styles}</cellXfs></styleSheet>"#,
                count + 1
            ),
        ),
        (
            "xl/worksheets/sheet1.xml",
            format!(r#"{XML}<worksheet xmlns="{SHEET}"><sheetData>{rows}</sheetData></worksheet>"#),
        ),
    ];
    let parts = parts.map(|(path, text)| (path.to_owned(), text.into_bytes()));
    write_zip(parts.into())
}
