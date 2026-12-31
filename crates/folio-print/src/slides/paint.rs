//! What a slide looks like, once everything has its place.

use folio_format::{CellLine, Fill, Pattern, table::alike};
use slide_format::{Kind, Outline, Shape, Thing};

use super::{
    CELL_PAD_Y, HiddenPart, Layout, Of, STRIP, WHITE, is_special,
    layers::{Mark, moves_by_paragraph},
    section_height,
};
use crate::{
    Rect,
    pagination::{Content, Flow, Item, Page, Pen, TableCell, Unit},
    pictures::{self, Picture},
    projection::Section,
};

pub(super) const HAIRLINE: [u8; 3] = [214, 219, 224];
const EMPTY: [u8; 3] = [243, 245, 247];

fn item(page: &mut Page, x: f32, y: f32, content: Content) {
    page.items.push(Item {
        x,
        y,
        scale: 1.,
        content,
    });
}

fn fill(page: &mut Page, color: [u8; 3], rect: Rect) {
    let (width, height) = (rect.width, rect.height);
    item(
        page,
        rect.left,
        rect.top,
        Content::Fill {
            color,
            width,
            height,
        },
    );
}

/// A frame of dashes around a room.
fn dashes(page: &mut Page, color: [u8; 3], rect: Rect) {
    let pen = Pen {
        color,
        thickness: 1.5,
        dash: Pattern::Dashed,
    };
    form(page, boxed(rect), None, Some(pen), rect);
}

fn boxed(rect: Rect) -> Outline {
    Shape::Rectangle.outline(rect.width, rect.height, None)
}

fn form(page: &mut Page, outline: Outline, fill: Option<Fill>, border: Option<Pen>, rect: Rect) {
    let content = Content::Shape {
        outline,
        fill,
        border,
    };
    item(page, rect.left, rect.top, content);
}

/// Soft at its edge: the same form several times, each a little larger, and a little below.
fn shadow(page: &mut Page, thing: &Thing, rect: Rect) {
    const SOFT: f32 = 7.;
    const STEPS: u8 = 7;
    const BELOW: f32 = 3.;
    // It is below what is turned too.
    let (x, y) = thing.turn().to_radians().sin_cos();
    for step in 0..STEPS {
        let by = SOFT * (f32::from(step) / f32::from(STEPS - 1) - 0.35);
        let rect = Rect {
            left: rect.left - by + x * BELOW,
            top: rect.top - by + y * BELOW,
            width: (rect.width + 2. * by).max(1.),
            height: (rect.height + 2. * by).max(1.),
        };
        let way = thing.outline(rect.width, rect.height);
        let way = way.unwrap_or_else(|| boxed(rect));
        form(page, way, Some(Fill::plain([0; 3], 0.05)), None, rect);
    }
}

/// Where an image without another shape is in a room: as big as it can be, or so that it covers
/// all of it.
fn image_room(image: &Picture, room: Rect, align: Option<&str>, covers: bool) -> Rect {
    let (w, h) = image.size();
    let (across, down) = (room.width / w, room.height / h);
    let scale = if covers {
        across.max(down)
    } else {
        across.min(down)
    };
    let (width, height) = (w * scale, h * scale);
    let x = match align {
        Some("left") => 0.,
        Some("right") => room.width - width,
        _ => (room.width - width) / 2.,
    };
    Rect {
        left: room.left + x,
        top: room.top + (room.height - height) / 2.,
        width,
        height,
    }
}

fn image(page: &mut Page, image: &Picture, room: Rect, align: Option<&str>, covers: bool) {
    let rect = image_room(image, room, align, covers);
    let content = Content::Image {
        image: image.clone(),
        width: rect.width,
        height: rect.height,
    };
    item(page, rect.left, rect.top, content);
}

impl Layout<'_> {
    pub(super) fn paint(&mut self, page: &mut Page, bounds: Rect) {
        let whole = Rect {
            left: 0.,
            top: 0.,
            width: self.style.width,
            height: self.style.height,
        };
        let background = self.background().filter(|_| !self.is_over);
        if let Some(around) = self.around
            && bounds != whole
        {
            fill(page, around, bounds);
            // Beside the slide, words that have no ground lie on a piece of the same paper.
            let paper = background.map_or(WHITE, |fill| fill.mean());
            for thing in self.slide.root.all() {
                let has_ground = matches!(
                    thing.kind,
                    Kind::Line | Kind::Circle | Kind::Frame | Kind::Picture(_)
                ) || thing.has_fill();
                let placed = self.things.iter().find(|placed| placed.id == thing.id);
                if let Some(placed) = placed
                    && !thing.kind.is_group()
                    && !has_ground
                    && !self.is_hidden(thing.id)
                {
                    let rect = placed.rect;
                    let sheet = Rect {
                        left: rect.left - 4.,
                        top: rect.top - 4.,
                        width: rect.width + 8.,
                        height: rect.height + 8.,
                    };
                    let is_out = rect.left < 0.
                        || rect.top < 0.
                        || rect.left + rect.width > whole.width
                        || rect.top + rect.height > whole.height;
                    if is_out {
                        fill(page, paper, sheet);
                    }
                }
            }
            fill(page, WHITE, whole);
        }
        if let Some(background) = background {
            match background.fade {
                Some(_) => form(page, boxed(whole), Some(background), None, whole),
                None => fill(page, background.color, whole),
            }
        }
        if !self.is_over {
            self.fixed_parts(page, background.is_none());
        }
        let slide = self.slide;
        let mut left_out = Vec::new();
        for thing in slide.root.painted() {
            if left_out.contains(&thing.id) {
                continue;
            }
            if self.is_hidden(thing.id) || (thing.id != slide.root.id && !self.shows(thing)) {
                // What it holds goes with it.
                left_out.extend(thing.all().iter().map(|thing| thing.id));
                continue;
            }
            let ground = slide.root.parent_of(thing.id).map(|(of, _)| of);
            self.mark(thing, page);
            if let Some(ground) = ground.filter(|of| of.kind.is_ground())
                && thing.kind == Kind::Note
            {
                self.arrow(ground, thing, page);
            }
            if thing.id != slide.root.id {
                self.paint_turned(thing, page);
            }
        }
        if self.is_over {
            return;
        }
        self.marks.push(Mark::ground(page));
        // A picture that fills the slide has no number on it, and nothing else hides it.
        let is_full = |rect: Rect| {
            rect.width * rect.height > 0.9 * whole.width * whole.height && !self.is_beside(rect)
        };
        let is_picture = |id| {
            let thing = slide.thing(id);
            thing.is_some_and(|thing| matches!(thing.kind, Kind::Picture(_)))
        };
        let mut things = self.things.iter();
        if !things.any(|placed| is_full(placed.rect) && is_picture(placed.id)) {
            self.fixed_part(page, Of::Number);
        }
    }

    /// What lies beside the slide is for those who work on it.
    fn shows(&self, thing: &Thing) -> bool {
        let placed = self.things.iter().find(|placed| placed.id == thing.id);
        self.around.is_some()
            || self.is_over
            || placed.is_some_and(|placed| !self.is_beside(placed.rect))
    }

    fn fixed_part(&mut self, page: &mut Page, of: Of) {
        if let Some(section) = self.texts.remove(&of) {
            let (left, top) = self.fixed_place(of);
            let lines = page.lines.len();
            paint_text(page, &section, left, top);
            // They are not lines that somebody can write in.
            page.lines.truncate(lines);
        }
    }

    /// The parts that all slides have, and the footnotes.
    fn fixed_parts(&mut self, page: &mut Page, is_plain: bool) {
        let style = self.style;
        let area = style.area();
        self.fixed_part(page, Of::Footer);
        self.fixed_part(page, Of::Stamp);
        if is_special(self.slide)
            && is_plain
            && let Some(bar) = self.bar()
        {
            fill(page, style.accent, bar);
        }
        if let Some(Ok(logo)) = self
            .look
            .get("logo")
            .map(|path| pictures::load(self.resources, path, Default::default()))
        {
            image(page, &logo, self.style.logo_room(), Some("right"), false);
        }
        let mut top = self.top_of_notes();
        // Those of what lies beside the slide are beside it too.
        let beside = self
            .things
            .iter()
            .filter(|placed| self.is_beside(placed.rect));
        let sections = beside.filter_map(|placed| self.texts.get(&Of::Thing(placed.id)));
        let units = sections.flat_map(|section| &section.blocks);
        let units = units.flat_map(|block| &block.units);
        let beside: Vec<_> = units.flat_map(|unit| unit.notes.iter().copied()).collect();
        for (index, note) in self.notes.iter().enumerate() {
            if beside.contains(&index) {
                continue;
            }
            page.place(note, area.left, top, None);
            top += note.height;
        }
        page.lines.clear();
    }

    /// Where the parts stand that say the same on all slides.
    pub(super) fn fixed_place(&self, of: Of) -> (f32, f32) {
        let style = self.style;
        let area = style.area();
        let bottom = style.height - style.scaled(24.);
        match of {
            Of::Footer => (area.left, bottom),
            Of::Number => (area.left + area.width * 0.8, bottom),
            _ => (area.left, style.scaled(10.)),
        }
    }

    /// The bar beside the words of a cover.
    pub(super) fn bar(&self) -> Option<Rect> {
        let is_text = |id| {
            self.slide
                .thing(id)
                .is_some_and(|thing| thing.kind.is_text())
        };
        let words = self.things.iter().filter(|placed| is_text(placed.id));
        let sides = words.map(|placed| (placed.rect.top, placed.rect.top + placed.rect.height));
        let (top, bottom) = sides.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))?;
        Some(Rect {
            left: self.style.area().left,
            top,
            width: self.style.scaled(5.),
            height: bottom - top,
        })
    }

    pub(super) fn top_of_notes(&self) -> f32 {
        let area = self.style.area();
        let notes: f32 = self.notes.iter().map(|note| note.height).sum();
        let feet = self.slide.root.things.iter();
        let feet = feet.filter(|thing| thing.kind == Kind::Source && !thing.is_placed());
        let feet: f32 = feet.map(|thing| self.needs(thing)).sum();
        area.top + area.height - feet - notes
    }

    /// The line around a thing.
    pub(super) fn pen(&self, thing: &Thing) -> Option<Pen> {
        thing.border().map(|line| Pen {
            color: line
                .color
                .map_or([0; 3], |color| color.with(self.style.accent)),
            thickness: line.style.weight.points(),
            dash: line.style.pattern,
        })
    }

    /// While somebody writes in it, it is not turned.
    fn paint_turned(&mut self, thing: &Thing, page: &mut Page) {
        let is_open = self.hidden.iter().any(|hidden| hidden.id == thing.id);
        let placed = self.things.iter().find(|placed| placed.id == thing.id);
        let turned = placed.filter(|_| thing.turn() != 0. && !is_open);
        let turned = turned.map(|placed| placed.rect);
        if let Some(rect) = turned {
            let (x, y) = super::middle(rect);
            item(page, x, y, Content::Turned(thing.turn()));
        }
        self.paint_now(thing, page);
        if turned.is_some() {
            item(page, 0., 0., Content::End);
        }
    }

    fn paint_now(&mut self, thing: &Thing, page: &mut Page) {
        let Some(index) = self.things.iter().position(|placed| placed.id == thing.id) else {
            return;
        };
        let hidden = self.hidden.iter().find(|hidden| hidden.id == thing.id);
        let hidden = hidden.map(|hidden| hidden.part);
        let style = self.style;
        let rect = self.things[index].rect;
        let attributes = &thing.attributes;
        let inner = self.inner(thing, rect);
        let is_note = thing.kind == Kind::Note;
        let background = attributes.fill(style.accent);
        let border = self.pen(thing);
        let outline = thing.outline(rect.width, rect.height);
        let is_shape = thing.shape().is_some();
        let way = || outline.clone().unwrap_or_else(|| boxed(rect));
        if thing.has_shadow() {
            // A picture that does not fill its frame has its own shadow.
            let picture = self.pictures.get(&thing.id);
            let picture = picture.and_then(|picture| picture.as_ref().ok());
            let is_bare = !thing.is_framed() && outline.is_none() && !attributes.covers();
            let room = match picture.filter(|_| is_bare) {
                Some(picture) => image_room(picture, inner, attributes.get("align"), false),
                None => rect,
            };
            shadow(page, thing, room);
        }
        if is_shape {
            form(page, way(), background, border, rect);
        } else if let Some(background) = background.or(is_note.then_some(Fill::plain(WHITE, 1.))) {
            form(page, way(), Some(background), None, rect);
        }
        if let Some(title) = self.texts.remove(&Of::Strip(thing.id)) {
            fill(
                page,
                style.accent,
                Rect {
                    height: STRIP,
                    ..rect
                },
            );
            let top = rect.top + (STRIP - section_height(&title)) / 2.;
            let lines = page.lines.len();
            paint_text(page, &title, rect.left + super::PAD, top);
            page.lines.truncate(lines);
        }
        let first = page.lines.len();
        match &thing.kind {
            Kind::Row | Kind::Column => {}
            Kind::Line => {
                let Some(pen) = border else {
                    return;
                };
                if let Some([(x, y), to]) = self.things[index].ends {
                    let (dx, dy) = (to.0 - x, to.1 - y);
                    let content = Content::Line {
                        pen,
                        to: (dx, dy),
                        heads: thing.heads(),
                    };
                    item(page, x, y, content);
                    return;
                }
                let is_upright = rect.height > rect.width;
                let to = match is_upright {
                    true => (0., rect.height),
                    false => (rect.width, 0.),
                };
                let content = Content::Line {
                    pen,
                    to,
                    heads: (false, false),
                };
                let half = |side: f32, is_across: bool| if is_across { side / 2. } else { 0. };
                let (x, y) = (half(rect.width, is_upright), half(rect.height, !is_upright));
                item(page, rect.left + x, rect.top + y, content);
            }
            Kind::Circle | Kind::Frame => {
                let way = match thing.kind {
                    Kind::Circle => Shape::Oval.outline(rect.width, rect.height, None),
                    _ => boxed(rect),
                };
                form(page, way, None, border, rect);
            }
            Kind::Picture(_) => match &self.pictures[&thing.id] {
                Ok(picture) => {
                    let covers = outline.is_some() || attributes.covers();
                    let opacity = attributes.opacity();
                    if covers {
                        let way = thing.outline(inner.width, inner.height);
                        let way = way.unwrap_or_else(|| boxed(inner));
                        item(page, inner.left, inner.top, Content::Cut(way));
                    }
                    if opacity < 1. {
                        item(page, 0., 0., Content::Faded(opacity));
                    }
                    let (across, down) = attributes.flips();
                    if across || down {
                        let (x, y) = super::middle(inner);
                        item(page, x, y, Content::Mirrored(across, down));
                    }
                    image(page, picture, inner, attributes.get("align"), covers);
                    let open = [covers, opacity < 1., across || down];
                    for _ in open.into_iter().filter(|is_open| *is_open) {
                        item(page, 0., 0., Content::End);
                    }
                }
                Err(_) => {
                    fill(page, EMPTY, inner);
                    dashes(page, HAIRLINE, inner);
                }
            },
            Kind::Window(_) if self.charts.contains_key(&thing.id) => {
                for (content, x, y) in &self.charts[&thing.id].items {
                    item(page, *x, *y, content.clone());
                }
            }
            Kind::Window(_) => {
                fill(page, EMPTY, inner);
                dashes(page, HAIRLINE, inner);
                if let Some(section) = self.texts.get(&Of::Thing(thing.id)) {
                    let top = inner.top + (inner.height - section_height(section)) / 2.;
                    paint_text(page, section, inner.left, top);
                    page.lines.truncate(first);
                }
            }
            Kind::Table => self.paint_table(thing, hidden, page),
            _ => {
                if let Some(section) = self.texts.get(&Of::Thing(thing.id)) {
                    let free = (inner.height - section_height(section)).max(0.);
                    let vertical = attributes.get("vertical").or(is_note.then_some("middle"));
                    let top = match vertical {
                        Some("middle") => free / 2.,
                        Some("bottom") => free,
                        _ => 0.,
                    };
                    let top = inner.top + top;
                    let items = page.items.len();
                    let paragraphs = moves_by_paragraph(thing).then(|| thing.paragraphs());
                    match paragraphs.filter(|all| all.len() > 1) {
                        Some(paragraphs) => {
                            let text = thing.lines.join("\n");
                            let marks = &mut self.marks;
                            paint_units(page, section, inner.left, top, |page, unit, top| {
                                let line = text[..unit.source.bytes.start].matches('\n').count();
                                let mut own = paragraphs.iter();
                                let at = own.position(|own| line < own.end).unwrap_or(0);
                                marks.push(Mark {
                                    from: page.items.len(),
                                    of: Some((thing.id, Some(at))),
                                    rect: Rect {
                                        top,
                                        height: unit.placed_height(),
                                        ..inner
                                    },
                                });
                            });
                        }
                        None => paint_text(page, section, inner.left, top),
                    }
                    if hidden.is_some() {
                        page.items.truncate(items);
                    }
                    self.things[index].text = Some(self.looks[&thing.id].at(Rect {
                        top,
                        height: section_height(section),
                        ..inner
                    }));
                }
            }
        }
        self.things[index].lines = first..page.lines.len();
        // A line and a mark are drawn already.
        let is_drawn = matches!(thing.kind, Kind::Line | Kind::Circle | Kind::Frame);
        if border.is_some() && !is_shape && !is_drawn {
            form(page, way(), None, border, rect);
        }
    }

    fn paint_table(&self, thing: &Thing, hidden: Option<HiddenPart>, page: &mut Page) {
        let (Some(section), Some(grid)) = (
            self.texts.get(&Of::Thing(thing.id)),
            self.tables.get(&thing.id),
        ) else {
            return;
        };
        let accent = self.style.accent;
        let left = grid.columns.first().copied().unwrap_or(0.);
        // Each row with the one that it is on the slide, and whether the headers end with it.
        let mut rows = Vec::new();
        for block in &section.blocks {
            if let Flow::Table { headers, rows: own } = &block.flow {
                let first = rows.len();
                let own = own.iter().enumerate();
                rows.extend(own.map(|(place, row)| (first + place, row, place + 1 == *headers)));
            }
        }
        for (index, row, _) in &rows {
            let (top, bottom) = (grid.rows[*index], grid.rows[index + 1]);
            for cell in &row.cells {
                let rect = Rect {
                    left: left + cell.left,
                    top,
                    width: cell.width,
                    height: bottom - top,
                };
                if let Some(color) = cell.fill {
                    fill(page, color, rect);
                }
            }
        }
        for (index, row, is_last_header) in &rows {
            let (top, bottom) = (grid.rows[*index], grid.rows[index + 1]);
            let is_hidden = |cell: &TableCell| {
                let place = (*index, cell.columns.start);
                matches!(hidden, Some(HiddenPart::Cell { row, column }) if (row, column) == place)
            };
            for cell in &row.cells {
                if let Some(text) = cell.text.as_ref().filter(|_| !is_hidden(cell)) {
                    let mut unit = Unit::new(0., row.source.clone());
                    let last = grid.rows.get(index + cell.rows).copied();
                    let free =
                        last.unwrap_or(bottom) - top - 2. * CELL_PAD_Y - text.layout.height();
                    let mut y = CELL_PAD_Y + free.max(0.) / 2.;
                    let color = cell.ink.unwrap_or(self.looks[&thing.id].ink);
                    for (line, geometry) in text.lines.iter().enumerate() {
                        unit.line(text.clone(), line, 0., y, color);
                        y += geometry.bounds.height;
                    }
                    page.place(&unit, left + cell.left + row.pad_x, top, None);
                }
                if cell.continues {
                    continue;
                }
                // The rule below the headers has the accent.
                let (color, height) = if *is_last_header {
                    (accent, 1.25)
                } else {
                    (HAIRLINE, 0.6)
                };
                let own = &row.lines.bottom[cell.columns.clone()];
                for (_, columns) in alike(own).into_iter().filter(|(line, _)| line.is_none()) {
                    let first = cell.columns.start;
                    let (from, to) = (
                        row.edges[first + columns.start],
                        row.edges[first + columns.end],
                    );
                    let rect = Rect {
                        left: left + from,
                        top: bottom - height,
                        width: to - from,
                        height,
                    };
                    fill(page, color, rect);
                }
            }
        }
        let mut draw = |line: Option<Option<CellLine>>, at, length, down| {
            let Some(Some(line)) = line else {
                return;
            };
            let color = line.color.map_or([0; 3], |color| color.with(accent));
            for [left, top, width, height] in line.parts(at, length, down) {
                let rect = Rect {
                    left,
                    top,
                    width,
                    height,
                };
                fill(page, color, rect);
            }
        };
        for (index, row, _) in &rows {
            let (top, bottom) = (grid.rows[*index], grid.rows[index + 1]);
            for (edge, line) in row.lines.sides.iter().enumerate() {
                draw(*line, (left + row.edges[edge], top), bottom - top, true);
            }
            let above = (*index == 0).then_some((&row.lines.top, top));
            for (lines, y) in above.into_iter().chain([(&row.lines.bottom, bottom)]) {
                for (line, columns) in alike(lines) {
                    let (from, to) = (row.edges[columns.start], row.edges[columns.end]);
                    draw(line, (left + from, y), to - from, false);
                }
            }
        }
    }

    /// From a note to what it points at.
    fn arrow(&self, ground: &Thing, note: &Thing, page: &mut Page) {
        let Some((start, end, pen)) = self.arrow_of(ground, note) else {
            return;
        };
        let content = Content::Line {
            pen,
            to: (end.0 - start.0, end.1 - start.1),
            heads: (false, true),
        };
        item(page, start.0, start.1, content);
    }

    /// Where it starts and ends, and how it looks.
    pub(super) fn arrow_of(&self, ground: &Thing, note: &Thing) -> Option<(Point, Point, Pen)> {
        let target = self.target(ground, note)?;
        let from = self.things.iter().find(|placed| placed.id == note.id)?.rect;
        // It ends at the edge of the cell, on the straight way between the two.
        let (end, start) = (
            edge(target, super::middle(from)),
            edge(from, super::middle(target)),
        );
        let own = note.border().and_then(|line| line.color);
        let accent = self.style.accent;
        let pen = Pen {
            color: own.map_or(accent, |color| color.with(accent)),
            thickness: 1.,
            dash: Pattern::Solid,
        };
        Some((start, end, pen))
    }
}

type Point = (f32, f32);

/// Where the way from the middle of a box to a point leaves the box.
fn edge(rect: Rect, to: (f32, f32)) -> (f32, f32) {
    let (x, y) = (rect.left + rect.width / 2., rect.top + rect.height / 2.);
    let (dx, dy) = (to.0 - x, to.1 - y);
    let part = |half: f32, way: f32| {
        if way == 0. {
            f32::MAX
        } else {
            half / way.abs()
        }
    };
    let scale = part(rect.width / 2., dx)
        .min(part(rect.height / 2., dy))
        .min(1.);
    (x + dx * scale, y + dy * scale)
}

fn paint_text(page: &mut Page, section: &Section, left: f32, top: f32) {
    paint_units(page, section, left, top, |_, _, _| {});
}

/// Says before each one where it goes.
fn paint_units(
    page: &mut Page,
    section: &Section,
    left: f32,
    mut top: f32,
    mut before: impl FnMut(&Page, &Unit, f32),
) {
    let mut space = 0.;
    for block in &section.blocks {
        for unit in &block.units {
            top += space;
            before(page, unit, top);
            page.place(unit, left, top, None);
            top += unit.placed_height();
            space = unit.space_below;
        }
    }
}
