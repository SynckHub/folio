//! What lies on the cells of each sheet of a file.

use std::collections::HashMap;

use folio_print::{OverPlace, Rect};
use ironcalc_base::{COLUMN_WIDTH_FACTOR, ROW_HEIGHT_FACTOR, types::Worksheet};
use office_chart::Theme;
use roxmltree::{Document, Node};
use sheet_core::{
    Run,
    over::{Axes, Lies, put},
};
use slide_format::Thing;
use slide_powerpoint::{CellPictures, CellShape, Linked};

use super::{
    chart::{self, Names},
    place::{LETTER, PIXEL, POINT, Sizes, THEIR_COLUMN, THEIR_ROW, axis, ours},
};
use crate::files::{Files, Relation, attribute, child, children, number, sheets};

/// What was found on a sheet.
#[derive(Default)]
pub struct Found {
    pub things: Vec<Thing>,
    /// The same for a section of charts, if there is nothing else.
    pub charts: Vec<Thing>,
    /// The cells of charts that are not there or not whole, and of those that look another way.
    pub lost: Vec<String>,
    pub other: Vec<String>,
    /// Those of what is no chart and is not there.
    pub things_lost: Vec<String>,
    /// The buttons that filter pivot tables, by their names there, with their cells.
    pub slicers: Vec<(String, String)>,
}

/// All the drawings of a file.
pub struct Drawings<'b> {
    files: Files<'b>,
    theme: Theme,
    /// The same as it is written.
    look: Option<String>,
    /// The pictures of all of them.
    pub pictures: CellPictures<'b>,
    /// The file of each sheet, by its name in small letters.
    sheets: HashMap<String, String>,
}

/// One with its place in the pixels of Excel: from the left and the top to the right and the
/// bottom.
struct Lying<'a, 'd> {
    node: Node<'a, 'd>,
    room: [f64; 4],
    keeps_size: bool,
}

/// What an element for several versions has for us.
fn known<'a, 'd>(node: Node<'a, 'd>) -> Vec<Node<'a, 'd>> {
    if node.tag_name().name() != "AlternateContent" {
        return vec![node];
    }
    // What is new there has a chart that we know, or something older for others. That of buttons
    // that filter only says that they are missing.
    let mut choices = children(node, "Choice");
    let filters = |node: &Node| attribute(*node, "uri").is_some_and(|uri| uri.contains("slicer"));
    let is_ours = |node: &Node| {
        let mut inside = node.descendants();
        inside.any(|node| chart::is_new(node) || filters(&node))
    };
    let choice = choices
        .find(is_ours)
        .or_else(|| child(node, "Fallback"))
        .or_else(|| child(node, "Choice"));
    let inside = choice.into_iter().flat_map(|choice| choice.children());
    inside.filter(Node::is_element).flat_map(known).collect()
}

/// `a:off` and `a:ext`, or those of the children of a group.
fn transform(xfrm: Node, off: &'static str, ext: &'static str) -> Option<[f64; 4]> {
    let (off, ext) = (child(xfrm, off)?, child(xfrm, ext)?);
    let (x, y) = (number::<f64>(off, "x")?, number::<f64>(off, "y")?);
    let (width, height) = (number::<f64>(ext, "cx")?, number::<f64>(ext, "cy")?);
    Some([x, y, x + width, y + height].map(|side| side / PIXEL))
}

/// The node with where one is.
fn xfrm<'a, 'd>(node: Node<'a, 'd>) -> Option<Node<'a, 'd>> {
    let shape = child(node, "spPr").or_else(|| child(node, "grpSpPr"));
    child(shape.unwrap_or(node), "xfrm")
}

/// Takes groups apart: what is in them stays where it is.
fn flatten<'a, 'd>(lying: Lying<'a, 'd>, all: &mut Vec<Lying<'a, 'd>>) {
    if lying.node.tag_name().name() != "grpSp" {
        all.push(lying);
        return;
    }
    let inner = xfrm(lying.node).and_then(|xfrm| transform(xfrm, "chOff", "chExt"));
    for node in lying.node.children().filter(Node::is_element) {
        for node in known(node) {
            let own = xfrm(node).and_then(|xfrm| transform(xfrm, "off", "ext"));
            let Some((own, inner)) = own.zip(inner) else {
                continue;
            };
            let along = |at: usize, side: usize| {
                let size = (inner[at + 2] - inner[at]).max(f64::MIN_POSITIVE);
                let room = lying.room[at + 2] - lying.room[at];
                lying.room[at] + (own[side] - inner[at]) / size * room
            };
            let room = [along(0, 0), along(1, 1), along(0, 2), along(1, 3)];
            let keeps_size = lying.keeps_size;
            flatten(
                Lying {
                    node,
                    room,
                    keeps_size,
                },
                all,
            );
        }
    }
}

const KINDS: [&str; 5] = ["sp", "pic", "cxnSp", "graphicFrame", "grpSp"];

/// What is at an anchor, and where that is.
fn anchored<'a, 'd>(anchor: Node<'a, 'd>, sizes: &Sizes) -> Option<Lying<'a, 'd>> {
    let mut inside = anchor.children().filter(Node::is_element).flat_map(known);
    let node = inside.find(|node| KINDS.contains(&node.tag_name().name()))?;
    let [columns, rows] = &sizes.theirs;
    let corner = |name| {
        let corner = child(anchor, name)?;
        let of = |name| child(corner, name)?.text()?.trim().parse::<f64>().ok();
        let place = |axis: &sheet_core::Axis, line: f64, off: f64| {
            let line = line.max(0.) as u32 + 1;
            axis.start(line) + (off / PIXEL).clamp(0., axis.size(line))
        };
        Some((
            place(columns, of("col")?, of("colOff").unwrap_or(0.)),
            place(rows, of("row")?, of("rowOff").unwrap_or(0.)),
        ))
    };
    let size = || {
        let ext = child(anchor, "ext")?;
        let size = |name| Some(number::<f64>(ext, name)? / PIXEL);
        Some((size("cx")?, size("cy")?))
    };
    let sized = |from: (f64, f64)| {
        let (width, height) = size()?;
        Some([from.0, from.1, from.0 + width, from.1 + height])
    };
    let (room, keeps_size) = match anchor.tag_name().name() {
        "twoCellAnchor" => {
            let (from, to) = (corner("from")?, corner("to")?);
            let keeps_size = matches!(anchor.attribute("editAs"), Some("oneCell" | "absolute"));
            ([from.0, from.1, to.0, to.1], keeps_size)
        }
        "oneCellAnchor" => (sized(corner("from")?)?, true),
        "absoluteAnchor" => {
            let at = child(anchor, "pos")?;
            let of = |name| Some(number::<f64>(at, name)? / PIXEL);
            (sized((of("x")?, of("y")?))?, true)
        }
        _ => return None,
    };
    Some(Lying {
        node,
        room,
        keeps_size,
    })
}

impl Lying<'_, '_> {
    fn lies(&self, sizes: &Sizes) -> Lies {
        let [left, top, right, bottom] = self.room;
        Lies::Room(
            sizes.to_ours((left, top)),
            sizes.to_ours((right.max(left + 1.), bottom.max(top + 1.))),
        )
    }
}

fn is_window(thing: &Thing) -> bool {
    matches!(thing.kind, slide_format::Kind::Window(_))
}

/// A chart as it stands among others, with its size.
fn beside(([left, top, right, bottom], mut chart): ([f64; 4], Thing)) -> Thing {
    for name in ["at", "inset"] {
        chart.attributes.remove(name);
    }
    for (name, size) in [("width", right - left), ("height", bottom - top)] {
        chart.attributes.set(name, Some(&size.round().to_string()));
    }
    chart
}

/// Puts one on its cells here.
fn lie(thing: &mut Thing, lies: Lies, keeps_size: bool, sizes: &Sizes) {
    if keeps_size {
        thing.attributes.set("width", Some("1"));
        thing.attributes.set("height", Some("1"));
    }
    let [columns, rows] = &sizes.ours;
    put(Axes { columns, rows }, thing, lies, 1.);
}

/// The cells of one, for a person who looks for it.
fn place_of(lying: &Lying, sizes: &Sizes, worksheet: &Worksheet) -> String {
    let mut thing = Thing::new(slide_format::Kind::Text);
    lie(&mut thing, lying.lies(sizes), false, sizes);
    let at = thing.attributes.get("at").unwrap_or_default();
    format!("{}!{at}", sheet_core::quote(&worksheet.name))
}

/// Excel says the room that something would have if it lay on its side, once it nearly does.
fn upright(lying: &mut Lying) {
    let turn = xfrm(lying.node).and_then(|xfrm| number::<f64>(xfrm, "rot"));
    let turn = (turn.unwrap_or(0.) / 60_000.).rem_euclid(180.);
    if (45. ..135.).contains(&turn) {
        let [left, top, right, bottom] = lying.room;
        let middle = ((left + right) / 2., (top + bottom) / 2.);
        let (width, height) = (bottom - top, right - left);
        lying.room = [
            middle.0 - width / 2.,
            middle.1 - height / 2.,
            middle.0 + width / 2.,
            middle.1 + height / 2.,
        ];
    }
}

impl<'b> Drawings<'b> {
    pub fn new(bytes: &'b [u8], is_taken: &'b dyn Fn(&str) -> bool) -> Option<Self> {
        let mut files = Files::new(bytes)?;
        let book = sheets(&mut files)?;
        let theme = book.theme.and_then(|path| files.text(&path));
        Some(Self {
            sheets: book.sheets.into_iter().collect(),
            theme: theme.as_deref().map(Theme::read).unwrap_or_default(),
            look: theme,
            pictures: CellPictures {
                all: Vec::new(),
                is_taken,
            },
            files,
        })
    }

    /// The cells of a sheet here and there.
    fn sizes(xml: &str, worksheet: &Worksheet) -> Option<Sizes> {
        let document = Document::parse(xml).ok()?;
        let sheet = document.root_element();
        let usual = child(sheet, "sheetFormatPr");
        let usual = |name| usual.and_then(|usual| number::<f64>(usual, name));
        let size = |node: Node, size: Option<f64>| match node.attribute("hidden") {
            Some("1" | "true") => Some(0.),
            _ => size,
        };
        let width = |width: f64| (width * LETTER).round();
        let height = |points: f64| (points / POINT).round();
        let columns = child(sheet, "cols").into_iter();
        let columns = columns.flat_map(|cols| children(cols, "col"));
        let columns = columns.filter_map(|col| {
            let size = size(col, number(col, "width").map(width))?;
            Some(Run {
                first: number(col, "min")?,
                last: number(col, "max")?,
                size,
            })
        });
        let rows = child(sheet, "sheetData").into_iter();
        let rows = rows.flat_map(|data| children(data, "row"));
        let rows = rows.filter_map(|row| {
            let first = number(row, "r")?;
            let size = size(row, number(row, "ht").map(height))?;
            Some(Run {
                first,
                last: first,
                size,
            })
        });
        let usual_column = usual("defaultColWidth").map_or(THEIR_COLUMN, width);
        let usual_row = usual("defaultRowHeight").map_or(THEIR_ROW, height);
        let own = |is_there: bool, size: f64, is_hidden: bool| match is_hidden {
            true => Some(0.),
            false => (is_there && size > 0.).then(|| size.round()),
        };
        let our_columns = worksheet.cols.iter().filter_map(|col| {
            let size = (col.width * COLUMN_WIDTH_FACTOR).min(2000.);
            Some(Run {
                first: col.min.max(1) as u32,
                last: col.max.max(1) as u32,
                size: own(col.custom_width, size, col.hidden)?,
            })
        });
        let our_rows = worksheet.rows.iter().filter_map(|row| {
            let size = own(
                row.custom_height,
                row.height * ROW_HEIGHT_FACTOR,
                row.hidden,
            )?;
            Some(Run {
                first: row.r.max(1) as u32,
                last: row.r.max(1) as u32,
                size,
            })
        });
        Some(Sizes {
            ours: [ours(false, our_columns), ours(true, our_rows)],
            theirs: [
                axis(false, usual_column.max(1.), columns),
                axis(true, usual_row.max(1.), rows),
            ],
        })
    }

    /// What lies on a sheet, which had the name `old` in the file.
    pub fn on_sheet(&mut self, old: &str, worksheet: &Worksheet, names: &Names) -> Found {
        let mut found = Found::default();
        self.read_sheet(old, worksheet, names, &mut found);
        found
    }

    fn read_sheet(
        &mut self,
        old: &str,
        worksheet: &Worksheet,
        names: &Names,
        found: &mut Found,
    ) -> Option<()> {
        let path = self.sheets.get(&old.to_lowercase())?.clone();
        let relations = self.files.relations(&path);
        let mut kinds = relations.values().map(|relation| &*relation.kind);
        // A sheet can be large, and most have nothing that lies on them.
        if !kinds.any(|kind| matches!(kind, "drawing" | "vmlDrawing" | "oleObject" | "package")) {
            return None;
        }
        let own = self.files.text(&path)?;
        if own.contains("<oleObject ") {
            found.things_lost.push(sheet_core::quote(&worksheet.name));
        }
        let mut relations = relations.into_values();
        let drawing = relations.find(|relation| relation.kind == "drawing")?.path;
        let sizes = Self::sizes(&own, worksheet)?;
        let xml = self.files.text(&drawing)?;
        let document = Document::parse(&xml).ok()?;
        let relations = self.files.relations(&drawing);
        let mut all = Vec::new();
        let anchors = document.root_element().children().filter(Node::is_element);
        for anchor in anchors.flat_map(known) {
            if let Some(mut lying) = anchored(anchor, &sizes) {
                upright(&mut lying);
                flatten(lying, &mut all);
            }
        }
        // Each with its number, as the charts and the others are read apart.
        let (mut things, mut side_by_side) = (Vec::new(), Vec::new());
        let (charts, shapes): (Vec<_>, Vec<_>) = (0..)
            .zip(&all)
            .partition(|(_, lying)| lying.node.tag_name().name() == "graphicFrame");
        for (number, lying) in charts {
            let chart = self.read_chart(lying, &sizes, &relations, worksheet, names, found);
            match chart {
                Some(chart) => {
                    side_by_side.push((lying.lies(&sizes).room(), chart.clone()));
                    things.push((number, chart));
                }
                None => {
                    let place = place_of(lying, &sizes, worksheet);
                    let mut inside = lying.node.descendants();
                    let slicer = inside.find(|node| node.tag_name().name() == "slicer");
                    match slicer.and_then(|slicer| slicer.attribute("name")) {
                        Some(name) => found.slicers.push((name.into(), place)),
                        None => found.things_lost.push(place),
                    }
                }
            }
        }
        self.read_shapes(&shapes, &sizes, relations, worksheet, found, &mut things);
        if shapes.is_empty() && side_by_side.iter().all(|(_, chart)| is_window(chart)) {
            side_by_side.sort_by(|(a, _), (b, _)| (a[1], a[0]).partial_cmp(&(b[1], b[0])).unwrap());
            found.charts = side_by_side.into_iter().map(beside).collect();
        }
        things.sort_by_key(|(number, _)| *number);
        let things = things.into_iter().map(|(_, thing)| thing);
        found
            .things
            .extend(things.filter(|thing| thing.attributes.has("at")));
        Some(())
    }

    fn read_chart(
        &mut self,
        lying: &Lying,
        sizes: &Sizes,
        relations: &HashMap<String, Relation>,
        worksheet: &Worksheet,
        names: &Names,
        found: &mut Found,
    ) -> Option<Thing> {
        let id = lying
            .node
            .descendants()
            .find(|node| node.tag_name().name() == "chart" && attribute(*node, "id").is_some())?;
        let path = &relations.get(attribute(id, "id")?)?.path;
        let xml = self.files.text(path)?;
        let read = chart::thing(&xml, &self.theme, names, &worksheet.name);
        let at = || place_of(lying, sizes, worksheet);
        found.lost.extend(read.is_lost.then(at));
        found.other.extend(read.is_other.then(at));
        let is_there = read.thing.is_some();
        let mut thing = read
            .thing
            .unwrap_or_else(|| Thing::new(slide_format::Kind::Text));
        if is_there {
            lie(&mut thing, lying.lies(sizes), lying.keeps_size, sizes);
        }
        Some(thing)
    }

    /// Pictures, texts, shapes and lines.
    fn read_shapes(
        &mut self,
        shapes: &[(usize, &Lying)],
        sizes: &Sizes,
        relations: HashMap<String, Relation>,
        worksheet: &Worksheet,
        found: &mut Found,
        things: &mut Vec<(usize, Thing)>,
    ) {
        let points = |pixels: f64| (pixels * POINT) as f32;
        let all: Vec<_> = shapes
            .iter()
            .map(|(_, lying)| {
                let [left, top, right, bottom] = lying.room;
                CellShape {
                    node: lying.node,
                    rect: Rect {
                        left: points(left),
                        top: points(top),
                        width: points(right - left),
                        height: points(bottom - top),
                    },
                }
            })
            .collect();
        let linked = relations.into_iter().filter_map(|(id, relation)| {
            let bytes = match (relation.is_outside, relation.kind.as_str()) {
                (true, _) => None,
                (false, "image") => Some(self.files.bytes(&relation.path)?),
                _ => return None,
            };
            Some(Linked {
                id,
                kind: relation.kind,
                target: relation.path,
                bytes,
            })
        });
        let linked: Vec<_> = linked.collect();
        let read = self.pictures.read(self.look.as_deref(), &all, &linked);
        let read = read.map(|read| read.things).unwrap_or_default();
        for (at, (_, lying)) in shapes.iter().enumerate() {
            let is_picture = lying.node.tag_name().name() == "pic";
            if is_picture && read.iter().all(|own| own.shape != at) {
                found.things_lost.push(place_of(lying, sizes, worksheet));
            }
        }
        for own in read {
            let (number, lying) = shapes[own.shape];
            let ours =
                |(x, y): (f32, f32)| sizes.to_ours((f64::from(x) / POINT, f64::from(y) / POINT));
            let mut thing = own.thing;
            let lies = match own.place {
                OverPlace::Line([from, to]) => Lies::Line(ours(from), ours(to)),
                // Nobody sees it there.
                OverPlace::Room(rect) if rect.width < 0.5 || rect.height < 0.5 => continue,
                OverPlace::Room(rect) => Lies::Room(
                    ours((rect.left, rect.top)),
                    ours((rect.left + rect.width, rect.top + rect.height)),
                ),
            };
            let keeps_size = lying.keeps_size && !lies.is_line();
            lie(&mut thing, lies, keeps_size, sizes);
            things.push((number, thing));
        }
    }
}
