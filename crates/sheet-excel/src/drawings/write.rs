//! What lies on the cells of a grid as a drawing of Excel, and the chart of a report beside its
//! values. The charts read the cells, as ours do.

use std::{collections::HashMap, fmt::Write as _};

use folio_docx::Escaped;
use folio_format::{CellLine, ChartKind, PageFont, Pattern, Resources, TextColor};
use folio_print::{
    Over, OverLook, OverPlace, Rect,
    chart::{Colors, Text, big, format, geometry, value},
    parts_over,
};
use ironcalc::export::File;
use ironcalc_base::types::Worksheet;
use office_chart::{CHART, DRAWING, Labels, OFFICE, series};
use sheet_core::{
    Axis, Book, Id, Run, Section,
    over::{Axes, Lies, lies},
    quote,
};
use sheet_links::windows::{Cell, ENGLISH, Made, made};
use slide_format::{Kind, Thing};
use slide_powerpoint::{CellShapes, Page, Relations};

use crate::pivots::Plan;

use super::place::{LETTER, POINT, Sizes, THEIR_COLUMN, THEIR_ROW, axis, corner};

const XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const PLACES: &str = "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing";
const COMPATIBILITY: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
/// The charts that Excel has had since 2016.
const NEW: &str = "http://schemas.microsoft.com/office/drawing/2014/chartex";
const NEW_RELATION: &str = "http://schemas.microsoft.com/office/2014/relationships/chartEx";
const SLICER: &str = "http://schemas.microsoft.com/office/drawing/2010/slicer";
/// How the words of a cell look there.
const LOOK: OverLook = OverLook {
    font: PageFont::Calibri,
    text: 11.,
    ..OverLook::PAPER
};
/// More places than this for one series are written as numbers.
const PLACES_OF_ONE: usize = 40;

/// The drawing of one sheet while it is written.
#[derive(Default)]
struct Sheet {
    body: String,
    page: Page,
}

/// Writes the drawings of a file.
pub struct Writer<'a> {
    pub book: &'a Book,
    plan: &'a Plan,
    /// The names of the buttons that filter pivot tables, by the section where they lie.
    slicers: &'a HashMap<Id, Vec<String>>,
    /// The sheet of each section.
    pub sheets: &'a dyn Fn(Id) -> &'a Worksheet,
    files: Vec<File>,
    shapes: CellShapes<'a>,
    resources: &'a dyn Resources,
    charts: usize,
    drawings: usize,
    /// The cells of what could not be written.
    lost: Vec<String>,
}

/// The cells of a sheet in the pixels of Excel.
fn theirs(sheet: &Worksheet) -> [Axis; 2] {
    let size = |size: f64, is_hidden: bool| if is_hidden { 0. } else { size.round() };
    let columns = sheet.cols.iter().map(|col| Run {
        first: col.min.max(1) as u32,
        last: col.max.max(1) as u32,
        size: size(col.width * LETTER, col.hidden),
    });
    let rows = sheet.rows.iter().map(|row| Run {
        first: row.r.max(1) as u32,
        last: row.r.max(1) as u32,
        size: size(row.height / POINT, row.hidden),
    });
    [
        axis(false, THEIR_COLUMN, columns),
        axis(true, THEIR_ROW, rows),
    ]
}

/// The lines of some cells that stand next to each other, also over hidden ones.
fn runs(lines: &[u32], is_hidden: &dyn Fn(u32) -> bool) -> Vec<(u32, u32)> {
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for line in lines {
        match runs.last_mut() {
            Some((_, last)) if (*last + 1..*line).all(is_hidden) => *last = *line,
            _ => runs.push((*line, *line)),
        }
    }
    runs
}

impl<'a> Writer<'a> {
    pub fn new(
        book: &'a Book,
        plan: &'a Plan,
        slicers: &'a HashMap<Id, Vec<String>>,
        sheets: &'a dyn Fn(Id) -> &'a Worksheet,
        resources: &'a dyn Resources,
    ) -> Self {
        Self {
            book,
            plan,
            slicers,
            sheets,
            files: Vec::new(),
            shapes: CellShapes::new(resources, LOOK.font),
            resources,
            charts: 0,
            drawings: 0,
            lost: Vec::new(),
        }
    }

    /// Everything that the drawings need, and the cells of what is not in them.
    pub fn finish(mut self) -> (Vec<File>, Vec<String>) {
        let pictures = self.shapes.files().into_iter();
        self.files.extend(pictures.map(|(path, kind, bytes)| File {
            path,
            content_type: Some(kind.to_owned()),
            bytes,
        }));
        (self.files, self.lost)
    }

    fn file(&mut self, path: String, kind: Option<&str>, text: String) {
        self.files.push(File {
            path,
            content_type: kind.map(str::to_owned),
            bytes: text.into_bytes(),
        });
    }

    /// The path of the drawing of a section, if there is something in it.
    pub fn section(&mut self, section: &Section) -> Option<String> {
        let mut page = Sheet::default();
        let sizes = Sizes {
            ours: self.book.axes(section.id),
            theirs: theirs((self.sheets)(section.id)),
        };
        let [columns, rows] = &sizes.ours;
        for on in self.book.things(section.id) {
            let is_written = lies(Axes { columns, rows }, &on, 1.).is_some_and(|place| {
                let place = sizes.carry(place);
                match on.thing.kind {
                    Kind::Window(_) => self.chart_at(&on.thing, place, &sizes, &mut page),
                    _ => self.shape_at(&on.thing, place, &sizes, &mut page),
                }
            });
            if !is_written {
                self.lost.push(match section.is_charts() {
                    true => section.name.clone(),
                    false => format!("{}!{}", quote(&section.name), on.at),
                });
            }
        }
        // At the right of everything else, one beside the other.
        let slicers = self.slicers.get(&section.id).into_iter().flatten();
        let start = (self.sheets)(section.id).dimension().max_column + 1;
        for (column, name) in (start..).step_by(4).zip(slicers) {
            let id = page.page.id();
            let _ = write!(
                page.body,
                r#"<xdr:twoCellAnchor editAs="oneCell"><xdr:from><xdr:col>{column}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>1</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:to><xdr:col>{}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>14</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to><mc:AlternateContent xmlns:mc="{COMPATIBILITY}" xmlns:a14="http://schemas.microsoft.com/office/drawing/2010/main"><mc:Choice Requires="a14"><xdr:graphicFrame macro=""><xdr:nvGraphicFramePr><xdr:cNvPr id="{id}" name="{name}"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/></xdr:xfrm><a:graphic><a:graphicData uri="{SLICER}"><sle:slicer xmlns:sle="{SLICER}" name="{name}"/></a:graphicData></a:graphic></xdr:graphicFrame></mc:Choice><mc:Fallback/></mc:AlternateContent><xdr:clientData/></xdr:twoCellAnchor>"#,
                column + 3,
                name = Escaped(name)
            );
        }
        if page.body.is_empty() {
            return None;
        }
        self.drawings += 1;
        let number = self.drawings;
        let relations = page.page.relations.write();
        let path = format!("xl/drawings/_rels/drawing{number}.xml.rels");
        self.file(path, None, relations);
        let path = format!("xl/drawings/drawing{number}.xml");
        self.file(
            path.clone(),
            Some("application/vnd.openxmlformats-officedocument.drawing+xml"),
            format!(
                r#"{XML}<xdr:wsDr xmlns:xdr="{PLACES}" xmlns:a="{DRAWING}" xmlns:r="{OFFICE}">{}</xdr:wsDr>"#,
                page.body
            ),
        );
        Some(path)
    }

    fn chart_at(&mut self, thing: &Thing, place: Lies, sizes: &Sizes, page: &mut Sheet) -> bool {
        let Ok(Some(made)) = made(self.book, thing, ENGLISH) else {
            return false;
        };
        if made.chart.kind == ChartKind::Number {
            let number = self.number(thing, &made, place.room(), page);
            if let Some(number) = &number {
                anchor(thing, place.room(), number, sizes, page);
            }
            return number.is_some();
        }
        let id = page.page.id();
        let Some(chart) = self.chart(thing, made, id, page) else {
            return false;
        };
        anchor(thing, place.room(), &chart, sizes, page);
        true
    }

    /// A picture, a text, a shape or a line, laid out in the pixels of Excel.
    fn shape_at(&mut self, thing: &Thing, place: Lies, sizes: &Sizes, page: &mut Sheet) -> bool {
        let points = |(x, y): (f64, f64)| ((x * POINT) as f32, (y * POINT) as f32);
        let [from, to] = place.ends().map(points);
        let over = Over {
            thing: thing.clone(),
            place: match place {
                Lies::Line(..) => OverPlace::Line([from, to]),
                Lies::Room(..) => OverPlace::Room(Rect {
                    left: from.0,
                    top: from.1,
                    width: to.0 - from.0,
                    height: to.1 - from.1,
                }),
            },
            seen: None,
        };
        let parts = parts_over(&[over], &LOOK, self.resources);
        let parts = parts.ok().and_then(|mut parts| parts.pop());
        let shape = parts.and_then(|parts| self.shapes.write(thing, &parts, &mut page.page));
        let Some((shape, rect)) = shape else {
            return false;
        };
        let (left, top) = (f64::from(rect.left) / POINT, f64::from(rect.top) / POINT);
        let (mut width, mut height) = (
            f64::from(rect.width) / POINT,
            f64::from(rect.height) / POINT,
        );
        let mut room = [left, top, left + width, top + height];
        // Once it nearly lies on its side, the place there is that of what somebody sees.
        let turn = f64::from(Over::turn_of(thing)).rem_euclid(180.);
        if (45. ..135.).contains(&turn) {
            let middle = (left + width / 2., top + height / 2.);
            (width, height) = (height, width);
            room = [
                middle.0 - width / 2.,
                middle.1 - height / 2.,
                middle.0 + width / 2.,
                middle.1 + height / 2.,
            ];
        }
        anchor(thing, room, &shape, sizes, page);
        true
    }

    /// Some cells as a formula names them.
    fn reference(&self, cells: &[Cell]) -> Option<String> {
        let cells: Vec<_> = cells.iter().map(|cell| self.plan.cell(*cell)).collect();
        let cells = &cells[..];
        let id = cells.first()?.0;
        if cells.iter().any(|cell| cell.0 != id) {
            return None;
        }
        let distinct = |of: &dyn Fn(&Cell) -> u32| {
            let mut lines: Vec<_> = cells.iter().map(of).collect();
            lines.sort_unstable();
            lines.dedup();
            lines
        };
        let (rows, columns) = (distinct(&|cell| cell.1), distinct(&|cell| cell.2));
        let in_order = rows
            .iter()
            .flat_map(|row| columns.iter().map(|column| (id, *row, *column)));
        if !in_order.eq(cells.iter().copied()) {
            return None;
        }
        let sheet = (self.sheets)(id);
        let [their_columns, their_rows] = theirs(sheet);
        let rows = runs(&rows, &|row| their_rows.is_hidden(row));
        let columns = runs(&columns, &|column| their_columns.is_hidden(column));
        if rows.len() * columns.len() > PLACES_OF_ONE {
            return None;
        }
        let name = quote(&sheet.name);
        let cell = |row: u32, column: u32| format!("${}${row}", sheet_format::column_name(column));
        let places = rows.iter().flat_map(|(first, last)| {
            columns.iter().map(|(left, right)| {
                let (from, to) = (cell(*first, *left), cell(*last, *right));
                match from == to {
                    true => format!("{name}!{from}"),
                    false => format!("{name}!{from}:{to}"),
                }
            })
        });
        let places: Vec<_> = places.collect();
        Some(match &places[..] {
            [place] => place.clone(),
            places => format!("({})", places.join(",")),
        })
    }

    /// A big number: Excel has no such chart, but a text there can show what a cell says. How much
    /// more it is than the other one no cell says, so it would stay when they change.
    fn number(
        &self,
        thing: &Thing,
        made: &Made,
        [left, top, right, bottom]: [f64; 4],
        page: &mut Sheet,
    ) -> Option<String> {
        const PAD: f32 = 10.;
        let own = &made.chart;
        let [first, second] = own.figures();
        let first = first?;
        let (width, height) = ((right - left) as f32, (bottom - top) as f32);
        let zoom = thing.attributes.text_size().unwrap_or(9.) as f32 / 9.;
        let (ground, border) = frame_of(thing);
        let above = match own.title {
            Some(_) => 26. * zoom,
            None => 0.,
        };
        let room = (
            (width - 2. * PAD).max(1.),
            (height - 2. * PAD - above).max(1.),
        );
        // Letters are about as wide as this.
        let mut measure = |text: &str, size: f32| text.chars().count() as f32 * size * 0.55;
        let big = big(own, room, zoom, &Colors::PAPER, &mut measure);
        let cell = |(series, at): (usize, usize)| {
            let cell = made.series.get(series)?.values.get(at)?;
            self.reference(&[*cell])
        };
        let emu = |pixels: f64| (pixels * 9525.).round() as i64;
        let place = |x: f64, y: f64, width: f64, height: f64, name: &str| {
            format!(
                r#"<a:{name} x="{}" y="{}"/><a:{} cx="{}" cy="{}"/>"#,
                emu(x),
                emu(y),
                if name == "off" { "ext" } else { "chExt" },
                emu(width),
                emu(height)
            )
        };
        let mut shape = |words: Option<(&Text, Option<String>)>| {
            let id = page.page.id();
            let (x, y, wide, high, look, body, from) = match words {
                None => (
                    left,
                    top,
                    right - left,
                    bottom - top,
                    format!(
                        "{}{}",
                        ground.map_or("<a:noFill/>".into(), |color| fill(color, 1.)),
                        line_of(border)
                    ),
                    "<a:p><a:endParaRPr lang=\"en-US\"/></a:p>".to_owned(),
                    None,
                ),
                Some((text, from)) => {
                    let size = f64::from(text.size);
                    let look = |name: &str| {
                        format!(
                            r#"<a:{name} lang="en-US" sz="{:.0}" b="{}">{}<a:latin typeface="{}"/></a:{name}>"#,
                            size * POINT * 100.,
                            u8::from(text.bold),
                            fill(text.color, 1.),
                            PageFont::Inter.family()
                        )
                    };
                    let words = format!("<a:t>{}</a:t>", Escaped(&text.text));
                    let run = match from {
                        Some(_) => format!(
                            r#"<a:fld id="{{00000000-0000-4000-9000-{id:012X}}}" type="TxLink">{}{words}</a:fld>"#,
                            look("rPr")
                        ),
                        None => format!("<a:r>{}{words}</a:r>", look("rPr")),
                    };
                    (
                        left + f64::from(PAD + text.at.0),
                        top + f64::from(PAD + text.at.1),
                        (right - left - f64::from(PAD + text.at.0)).max(1.),
                        size * 1.4,
                        "<a:noFill/><a:ln><a:noFill/></a:ln>".to_owned(),
                        format!("<a:p>{run}</a:p>"),
                        from,
                    )
                }
            };
            format!(
                r#"<xdr:sp macro="" textlink="{}"><xdr:nvSpPr><xdr:cNvPr id="{id}" name="Text {id}"/><xdr:cNvSpPr txBox="1"/></xdr:nvSpPr><xdr:spPr><a:xfrm>{}</a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom>{look}</xdr:spPr><xdr:txBody><a:bodyPr wrap="none" lIns="0" tIns="0" rIns="0" bIns="0" anchor="t"/><a:lstStyle/>{body}</xdr:txBody></xdr:sp>"#,
                Escaped(&from.unwrap_or_default()),
                place(x, y, wide, high, "off"),
            )
        };
        let mut shapes = shape(None);
        if let Some(title) = &own.title {
            let title = Text {
                text: title.clone(),
                at: (0., 0.),
                size: 13. * zoom,
                ..big.number.clone()
            };
            let title = Text {
                color: Colors::PAPER.ink,
                ..title
            };
            shapes += &shape(Some((&title, self.reference(&made.title))));
        }
        let down = |text: &Text| Text {
            at: (text.at.0, text.at.1 + above),
            ..text.clone()
        };
        shapes += &shape(Some((&down(&big.number), cell(first))));
        if let (Some(compared), Some(second)) = (&big.compared, second) {
            let mut name = down(compared);
            name.text = own.figure_name(second).to_owned();
            let mut number = name.clone();
            number.text = value(own, second.0, second.1)
                .map_or_else(String::new, |value| format(own, second.0, value));
            if !name.text.is_empty() {
                number.at.0 += measure(&name.text, name.size) + 0.5 * name.size;
                shapes += &shape(Some((&name, None)));
            }
            shapes += &shape(Some((&number, cell(second))));
        }
        let id = page.page.id();
        let alt = thing.attributes.get("alt").or(own.title.as_deref());
        let room = |name| place(left, top, right - left, bottom - top, name);
        Some(format!(
            r#"<xdr:grpSp><xdr:nvGrpSpPr><xdr:cNvPr id="{id}" name="Number {id}" descr="{}"/><xdr:cNvGrpSpPr/></xdr:nvGrpSpPr><xdr:grpSpPr><a:xfrm>{}{}</a:xfrm></xdr:grpSpPr>{shapes}</xdr:grpSp>"#,
            Escaped(alt.unwrap_or_default()),
            room("off"),
            room("chOff"),
        ))
    }

    /// The labels, which can have several cells each.
    fn labels(&self, labels: &[Vec<Cell>]) -> Labels {
        let is_wide = labels.first().is_some_and(|cells| cells.len() > 1);
        let mut cells = labels.concat();
        cells.sort_unstable();
        Labels {
            from: self.reference(&cells),
            is_wide,
        }
    }

    /// Whether some of these cells are in a group of a report that is folded.
    fn is_folded(&self, cells: &[Cell]) -> bool {
        let Some((id, ..)) = cells.first() else {
            return false;
        };
        let is_report = self
            .book
            .section(*id)
            .is_ok_and(|there| there.report().is_some());
        let lines = is_report.then(|| self.book.row_lines(*id));
        lines.into_iter().flatten().any(|line| {
            let rows = line.first..=line.last;
            line.folded && cells.iter().any(|(_, row, _)| rows.contains(row))
        })
    }

    fn chart(&mut self, thing: &Thing, made: Made, id: u32, page: &mut Sheet) -> Option<String> {
        let is_timeline = made.chart.kind == ChartKind::Timeline;
        if made.chart.series.is_empty() {
            return None;
        }
        let colors = Colors::PAPER;
        let bars = is_timeline.then(|| office_chart::bars(&made.chart, &colors));
        let own = bars.as_ref().unwrap_or(&made.chart);
        let mut all = series(own, &colors, true);
        // How long something lasts is in no cell, so nothing of it follows the cells.
        if own.kind != ChartKind::Waterfall && !is_timeline {
            for (one, of) in all.iter_mut().zip(&made.series) {
                one.name_from = self.reference(&of.name);
                one.values_from = self.reference(&of.values);
                one.across_from = self.reference(&of.across);
            }
        }
        let (ground, border) = frame_of(thing);
        let written = office_chart::Written {
            chart: own,
            title_from: self.reference(&made.title),
            labels: match is_timeline {
                true => Labels::default(),
                false => self.labels(&made.labels),
            },
            series: all,
            has_hidden: made.series.iter().any(|of| self.is_folded(&of.values)),
            colors,
            fill: &fill,
            font: folio_format::PageFont::Inter.family(),
            text: thing.attributes.text_size().unwrap_or(9.) as f32,
            ground,
            border,
            tail: String::new(),
        };
        self.charts += 1;
        let number = self.charts;
        let path = format!("xl/charts/chart{number}.xml");
        self.file(
            path.clone(),
            Some("application/vnd.openxmlformats-officedocument.drawingml.chart+xml"),
            written.xml(),
        );
        let target = format!("../charts/chart{number}.xml");
        let relation = page.page.relations.add("chart", &target, false);
        let name = format!("Chart {number}");
        let alt = thing.attributes.get("alt").or(own.title.as_deref());
        let frame = |inside: String, uri: &str| {
            format!(
                r#"<xdr:graphicFrame macro=""><xdr:nvGraphicFramePr><xdr:cNvPr id="{}" name="{name}" descr="{}"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/></xdr:xfrm><a:graphic><a:graphicData uri="{uri}">{inside}</a:graphicData></a:graphic></xdr:graphicFrame>"#,
                id,
                Escaped(alt.unwrap_or_default())
            )
        };
        let old = frame(
            format!(r#"<c:chart xmlns:c="{CHART}" r:id="{relation}"/>"#),
            CHART,
        );
        if own.kind != ChartKind::Waterfall {
            return Some(old);
        }
        // Excel has had them since 2016, with the numbers of the cells. For others there is the
        // one of columns.
        let xml = self.waterfall(&made, ground, border)?;
        self.styles(number);
        self.file(
            format!("xl/charts/chartEx{number}.xml"),
            Some("application/vnd.ms-office.chartex+xml"),
            xml,
        );
        let target = format!("../charts/chartEx{number}.xml");
        let relation = page.page.relations.add(NEW_RELATION, &target, false);
        let new = frame(
            format!(r#"<cx:chart xmlns:cx="{NEW}" r:id="{relation}"/>"#),
            NEW,
        );
        Some(format!(
            r#"<mc:AlternateContent xmlns:mc="{COMPATIBILITY}"><mc:Choice xmlns:cx1="http://schemas.microsoft.com/office/drawing/2015/9/8/chartex" Requires="cx1">{new}</mc:Choice><mc:Fallback>{old}</mc:Fallback></mc:AlternateContent>"#
        ))
    }

    /// Excel does not open one of the new charts without these, whatever is in them.
    fn styles(&mut self, number: usize) {
        const STYLES: &str = "http://schemas.microsoft.com/office/drawing/2012/chartStyle";
        const STYLE: &str = "http://schemas.microsoft.com/office/2011/relationships/chartStyle";
        const COLORS: &str =
            "http://schemas.microsoft.com/office/2011/relationships/chartColorStyle";
        const PARTS: &str = "axisTitle categoryAxis chartArea dataLabel dataLabelCallout dataPoint dataPoint3D dataPointLine dataPointMarker dataPointMarkerLayout dataPointWireframe dataTable downBar dropLine errorBar floor gridlineMajor gridlineMinor hiLoLine leaderLine legend plotArea plotArea3D seriesAxis seriesLine title trendline trendlineLabel upBar valueAxis wall";
        let parts = PARTS.split(' ').map(|part| match part {
            "dataPointMarkerLayout" => format!("<cs:{part}/>"),
            _ => format!(
                r#"<cs:{part}><cs:lnRef idx="0"/><cs:fillRef idx="0"/><cs:effectRef idx="0"/><cs:fontRef idx="minor"/></cs:{part}>"#
            ),
        });
        let parts: String = parts.collect();
        self.file(
            format!("xl/charts/style{number}.xml"),
            Some("application/vnd.ms-office.chartstyle+xml"),
            format!(
                r#"{XML}<cs:chartStyle xmlns:cs="{STYLES}" xmlns:a="{DRAWING}" id="395">{parts}</cs:chartStyle>"#
            ),
        );
        let accents = (1..=6).map(|at| format!(r#"<a:schemeClr val="accent{at}"/>"#));
        let accents: String = accents.collect();
        self.file(
            format!("xl/charts/colors{number}.xml"),
            Some("application/vnd.ms-office.chartcolorstyle+xml"),
            format!(
                r#"{XML}<cs:colorStyle xmlns:cs="{STYLES}" xmlns:a="{DRAWING}" meth="cycle" id="10">{accents}<cs:variation/></cs:colorStyle>"#
            ),
        );
        let mut relations = Relations::default();
        relations.add(STYLE, &format!("style{number}.xml"), false);
        relations.add(COLORS, &format!("colors{number}.xml"), false);
        self.file(
            format!("xl/charts/_rels/chartEx{number}.xml.rels"),
            None,
            relations.write(),
        );
    }

    fn waterfall(&self, made: &Made, ground: Option<[u8; 3]>, border: Border) -> Option<String> {
        let (own, of) = (&made.chart, made.series.first()?);
        let one = own.series.first()?;
        let labels = self.labels(&made.labels).from;
        let formula = |from: Option<String>| {
            let from = from.map(|from| format!("<cx:f>{}</cx:f>", Escaped(&from)));
            from.unwrap_or_default()
        };
        let mut data = String::new();
        if !own.labels.is_empty() {
            write!(
                data,
                r#"<cx:strDim type="cat">{}<cx:lvl ptCount="{}">"#,
                formula(labels),
                own.labels.len()
            )
            .unwrap();
            for (at, label) in own.labels.iter().enumerate() {
                write!(data, r#"<cx:pt idx="{at}">{}</cx:pt>"#, Escaped(label)).unwrap();
            }
            data += "</cx:lvl></cx:strDim>";
        }
        write!(
            data,
            r#"<cx:numDim type="val">{}<cx:lvl ptCount="{}" formatCode="{}">"#,
            formula(self.reference(&of.values)),
            one.values.len(),
            Escaped(&one.format)
        )
        .unwrap();
        for (at, value) in one.values.iter().enumerate() {
            if let Some(value) = value {
                write!(data, r#"<cx:pt idx="{at}">{value}</cx:pt>"#).unwrap();
            }
        }
        data += "</cx:lvl></cx:numDim>";
        let falls = geometry::waterfall(&one.values);
        let totals = falls.iter().enumerate().filter_map(|(at, fall)| {
            let is_total = fall.as_ref()?.change == geometry::Change::Total;
            is_total.then(|| format!(r#"<cx:idx val="{at}"/>"#))
        });
        let points = falls.iter().enumerate().filter_map(|(at, fall)| {
            let color = Colors::PAPER.change(fall.as_ref()?.change);
            let fill = fill(color, 1.);
            Some(format!(
                r#"<cx:dataPt idx="{at}"><cx:spPr>{fill}</cx:spPr></cx:dataPt>"#
            ))
        });
        let points: String = points.collect();
        let title = own.title.as_ref().map(|title| {
            format!(
                r#"<cx:title pos="t" align="ctr" overlay="0"><cx:tx><cx:txData>{}<cx:v>{}</cx:v></cx:txData></cx:tx></cx:title>"#,
                formula(self.reference(&made.title)),
                Escaped(title)
            )
        });
        let name = match one.name.is_empty() {
            true => String::new(),
            false => format!(
                "<cx:tx><cx:txData>{}<cx:v>{}</cx:v></cx:txData></cx:tx>",
                formula(self.reference(&of.name)),
                Escaped(&one.name)
            ),
        };
        Some(format!(
            r#"{XML}<cx:chartSpace xmlns:a="{DRAWING}" xmlns:r="{OFFICE}" xmlns:cx="{NEW}"><cx:chartData><cx:data id="0">{data}</cx:data></cx:chartData><cx:chart>{}<cx:plotArea><cx:plotAreaRegion><cx:series layoutId="waterfall" uniqueId="{{00000000-0000-4000-8000-{:012X}}}">{name}{points}<cx:dataLabels pos="outEnd"><cx:visibility seriesName="0" categoryName="0" value="1"/></cx:dataLabels><cx:dataId val="0"/><cx:layoutPr><cx:subtotals>{}</cx:subtotals></cx:layoutPr></cx:series></cx:plotAreaRegion><cx:axis id="0"><cx:catScaling gapWidth="0.5"/><cx:tickLabels/></cx:axis><cx:axis id="1"><cx:valScaling/><cx:majorGridlines/><cx:tickLabels/></cx:axis></cx:plotArea></cx:chart><cx:spPr>{}{}</cx:spPr></cx:chartSpace>"#,
            title.unwrap_or_default(),
            self.charts,
            totals.collect::<String>(),
            ground.map_or("<a:noFill/>".into(), |color| fill(color, 1.)),
            line_of(border),
        ))
    }
}

/// The line around a chart: its colour, its points and its pattern.
type Border = Option<([u8; 3], f32, Pattern)>;

/// What a chart stands on, and the line around it.
fn frame_of(thing: &Thing) -> (Option<[u8; 3]>, Border) {
    let colors = Colors::PAPER;
    let ground = thing
        .attributes
        .get("fill")
        .map(|said| TextColor::read(said).map(|color| color.with(folio_format::ACCENT)));
    let border = match thing.attributes.get("border").and_then(CellLine::read) {
        Some(line) => line.map(|line| {
            let color = line.color.map(|color| color.with(folio_format::ACCENT));
            let color = color.unwrap_or(colors.ink);
            (color, line.style.width(), line.style.pattern)
        }),
        None => Some((colors.border, 0.75, Pattern::Solid)),
    };
    (ground.unwrap_or(Some(colors.paper)), border)
}

fn line_of(border: Border) -> String {
    match border {
        Some((color, points, _)) => {
            let width = points * 12_700.;
            format!(r#"<a:ln w="{width:.0}">{}</a:ln>"#, fill(color, 1.))
        }
        None => "<a:ln><a:noFill/></a:ln>".into(),
    }
}

/// Ties what is written to its cells, by its room in the pixels of Excel.
fn anchor(thing: &Thing, room: [f64; 4], inside: &str, sizes: &Sizes, page: &mut Sheet) {
    let [columns, rows] = &sizes.theirs;
    let end = |name: &str, x: f64, y: f64| {
        let ((column, left), (row, top)) = (corner(columns, x.max(0.)), corner(rows, y.max(0.)));
        format!(
            "<xdr:{name}><xdr:col>{column}</xdr:col><xdr:colOff>{left}</xdr:colOff><xdr:row>{row}</xdr:row><xdr:rowOff>{top}</xdr:rowOff></xdr:{name}>"
        )
    };
    let keeps_size = ["width", "height"].map(|name| thing.attributes.has(name));
    let edit = match keeps_size {
        [false, false] => "twoCell",
        _ => "oneCell",
    };
    write!(
        page.body,
        r#"<xdr:twoCellAnchor editAs="{edit}">{}{}{inside}<xdr:clientData/></xdr:twoCellAnchor>"#,
        end("from", room[0], room[1]),
        end("to", room[2], room[3])
    )
    .unwrap();
}

/// How a colour is written.
fn fill([red, green, blue]: [u8; 3], opacity: f32) -> String {
    let opacity = match opacity < 1. {
        true => format!(r#"<a:alpha val="{:.0}"/>"#, opacity * 100_000.),
        false => String::new(),
    };
    format!(
        r#"<a:solidFill><a:srgbClr val="{red:02X}{green:02X}{blue:02X}">{opacity}</a:srgbClr></a:solidFill>"#
    )
}
