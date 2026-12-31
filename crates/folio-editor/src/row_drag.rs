use std::{
    borrow::Cow,
    cell::RefCell,
    collections::HashMap,
    ops::Range,
    rc::Rc,
    time::{Duration, Instant},
};

use crate::buffer::{Bias, Buffer, normalize_newlines};
use folio_format::{
    ClauseCounter, Document as Syntax, Kind, Node,
    commands::{Change, Movement, Selection as SourceSelection, Target},
};
use gpui_kit::*;

use crate::{
    Affinity, Editor, EditorEvent, Selection, SourceStyles, StructureChange,
    folding::{groups, visible_groups},
    layout::{Caret, FormattedLayout, Layout, Scroll, Viewport, VisualRow},
    projection::is_block,
};

const EDGE: Pixels = px(24.);
const SLIDE_DURATION: Duration = Duration::from_millis(120);

pub(crate) struct RowDrag {
    origin: Point<Pixels>,
    pub(super) position: Point<Pixels>,
    pub(super) unit: Range<usize>,
    pub(super) dragging: bool,
    pub(super) card: Rc<DragCard>,
    pub(super) landing: Option<Landing>,
    pub(super) frame: Option<DragFrame>,
    collapsed: Option<CollapsedLayout>,
    planned: Option<Drop>,
    _auto_scroll: Task<()>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Landing {
    pub(super) target: Target,
    pub(super) boundary: usize,
    pub(super) y: Pixels,
}

struct CollapsedLayout {
    original: Rc<Viewport>,
    slots: Vec<Landing>,
}

type RowKey = (usize, usize);

pub(crate) struct DragFrame {
    pub(super) viewport: Rc<Viewport>,
    pub(super) lifted: Range<usize>,
    pub(super) gap: Option<Range<Pixels>>,
    keys: Vec<Option<RowKey>>,
    slide: Option<Slide>,
}

pub(crate) struct Slide {
    started: Instant,
    offsets: Vec<Pixels>,
}

impl Slide {
    fn new(now: Instant, offsets: Vec<Pixels>) -> Option<Self> {
        offsets
            .iter()
            .any(|offset| !offset.is_zero())
            .then_some(Self {
                started: now,
                offsets,
            })
    }

    pub(super) fn remaining(&self, now: Instant) -> f32 {
        let progress =
            now.duration_since(self.started).as_secs_f32() / SLIDE_DURATION.as_secs_f32();
        (1. - progress).max(0.).powi(3)
    }

    pub(super) fn viewport(
        &self,
        viewport: &Viewport,
        window: &Window,
        now: Instant,
    ) -> Option<Viewport> {
        let remaining = self.remaining(now);
        if remaining == 0. {
            return None;
        }
        window.request_animation_frame();
        let offsets: Vec<_> = self
            .offsets
            .iter()
            .map(|offset| *offset * remaining)
            .collect();
        Some(viewport.with_row_offsets(&offsets))
    }
}

impl DragFrame {
    pub(super) fn animated_viewport(&self, window: &Window, now: Instant) -> Option<Viewport> {
        self.slide.as_ref()?.viewport(&self.viewport, window, now)
    }

    pub(super) fn opened_gap(&self, animated: Option<&Viewport>) -> Option<Range<Pixels>> {
        let mut gap = self.gap.clone()?;
        if let Some(viewport) = animated {
            let rows = &viewport.rows;
            let first = rows.partition_point(|row| row.drag_start() < self.lifted.start);
            let last = rows.partition_point(|row| row.drag_start() < self.lifted.end);
            if let Some(previous) = first.checked_sub(1).and_then(|i| rows.get(i)) {
                gap.start = gap.start.max(viewport.drag_row_bounds(previous).end);
            }
            if let Some(following) = rows.get(last) {
                gap.end = gap.end.min(viewport.drag_row_bounds(following).start);
            }
        }
        (gap.start < gap.end).then_some(gap)
    }

    fn positions(&self, now: Instant) -> HashMap<RowKey, Pixels> {
        let remaining = self.slide.as_ref().map_or(0., |slide| slide.remaining(now));
        self.keys
            .iter()
            .zip(&self.viewport.rows)
            .enumerate()
            .filter_map(|(index, (key, row))| {
                let key = (*key)?;
                let offset = self
                    .slide
                    .as_ref()
                    .map_or(px(0.), |slide| slide.offsets[index] * remaining);
                Some((key, row.text_y() + offset))
            })
            .collect()
    }
}

pub(crate) struct DragCard {
    lines: Vec<VisualRow>,
    more: Option<SharedString>,
    height: Pixels,
}

impl DragCard {
    pub(crate) fn paint(
        &self,
        pointer: Point<Pixels>,
        bounds: Bounds<Pixels>,
        dark: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        let padding = size(px(10.), px(6.));
        let image_size = |bounds: Bounds<Pixels>| {
            let factor = (px(120.) / bounds.size.width)
                .min(px(64.) / bounds.size.height)
                .min(1.);
            bounds.size.map(|length| length * factor)
        };
        let row_height = |row: &VisualRow| {
            row.content_size().height
                + row
                    .figure()
                    .map_or(px(0.), |(_, bounds)| image_size(bounds).height)
        };
        let note = self.more.as_ref().map(|text| {
            let run = TextRun {
                len: text.len(),
                font: font("Inter"),
                color: rgb(if dark { 0xa2a9b5 } else { 0x627085 }).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            window
                .text_system()
                .shape_line(text.clone(), px(11.), &[run], None)
        });
        let mut width = note.as_ref().map_or(px(0.), |line| line.width);
        let mut height = if note.is_some() { px(18.) } else { px(0.) };
        for row in &self.lines {
            width = width.max(row.content_size().width);
            if let Some((_, bounds)) = row.figure() {
                width = width.max(image_size(bounds).width);
            }
            height += row_height(row);
        }
        let width = (width + padding.width * 2.).min(bounds.size.width * 0.75);
        let height = (height + padding.height * 2.).min(bounds.size.height);
        let card = Bounds::new(
            point(
                (pointer.x + px(12.)).clamp(bounds.left(), bounds.right() - width),
                (pointer.y - height / 2.).clamp(bounds.top(), bounds.bottom() - height),
            ),
            size(width, height),
        );
        window.paint_drop_shadows(
            card,
            Corners::all(px(6.)),
            &[BoxShadow::new(px(0.), px(4.), hsla(0., 0., 0., 0.22)).blur_radius(px(10.))],
        );
        window.paint_quad(quad(
            card,
            px(6.),
            rgb(if dark { 0x292d34 } else { 0xffffff }),
            px(1.),
            rgb(if dark { 0x56647b } else { 0xaac7e8 }),
            BorderStyle::Solid,
        ));
        let contents = Bounds::new(
            card.origin + point(padding.width, padding.height),
            size(
                (width - padding.width * 2.).max(px(0.)),
                (height - padding.height * 2.).max(px(0.)),
            ),
        );
        window.with_content_mask(Some(ContentMask { bounds: contents }), |window| {
            let mut at = card.origin + point(padding.width, padding.height);
            for row in &self.lines {
                if let Some((image, bounds)) = row.figure() {
                    let picture = Bounds::new(at, image_size(bounds));
                    let _ = window.paint_image(
                        picture,
                        picture,
                        Corners::default(),
                        image.clone(),
                        0,
                        false,
                    );
                    at.y += picture.size.height;
                }
                row.paint_text_at(at, window, cx);
                at.y += row.content_size().height;
            }
            if let Some(note) = note {
                note.paint(at, px(18.), TextAlign::Left, None, window, cx)
                    .expect("paint drag card note");
            }
        });
    }
}

pub(crate) struct RowDropView {
    position: Point<Pixels>,
    original: Rc<Viewport>,
    frame: Option<DragFrame>,
    folds: Vec<usize>,
}

#[derive(PartialEq, Eq)]
struct Drop {
    edits: Vec<(Range<usize>, String)>,
    selection: Selection,
    mixed: Option<String>,
    lifted: Range<usize>,
    structural: bool,
    folds: Vec<usize>,
}

// Plain Text moves two consecutive slices past each other. The selection
// locates the split even if one of the slices borrowed an EOF terminator.
struct LineOrder {
    left: Range<usize>,
    right: Range<usize>,
    split: usize,
}

impl LineOrder {
    fn original(&self, offset: usize) -> usize {
        if (self.left.start..self.split).contains(&offset) {
            self.right.start + offset - self.left.start
        } else if (self.split..self.right.end).contains(&offset) {
            self.left.start + offset - self.split
        } else {
            offset
        }
    }

    fn styles(&self, source: &SourceStyles) -> SourceStyles {
        let first = self.split - self.left.start;
        let second = self.right.end - self.split;
        reordered_styles(
            source,
            [
                (0..self.left.start, 0),
                (
                    self.right.start..self.right.end.min(self.right.start + first),
                    self.left.start,
                ),
                (
                    self.left.start..self.left.end.min(self.left.start + second),
                    self.split,
                ),
                (self.right.end..usize::MAX, self.right.end),
            ],
        )
    }
}

fn reordered_styles(
    source: &SourceStyles,
    copies: impl IntoIterator<Item = (Range<usize>, usize)>,
) -> SourceStyles {
    let source = source.borrow();
    let mut styles = Vec::new();
    for (old, at) in copies {
        let first = source.partition_point(|(range, _)| range.end <= old.start);
        styles.extend(
            source[first..]
                .iter()
                .take_while(|(range, _)| range.start < old.end)
                .filter_map(|(range, style)| {
                    let start = range.start.max(old.start);
                    let end = range.end.min(old.end);
                    (start < end)
                        .then(|| (at + (start - old.start)..at + (end - old.start), *style))
                }),
        );
    }
    Rc::new(RefCell::new(styles))
}

struct TextLine {
    start: usize,
    contents: Range<usize>,
}

// A structural paragraph move can relocate a separator independently of the
// paragraph. Visible source lines still retain their order within each run.
fn reordered_lines(
    original: &Buffer,
    proposed: &Buffer,
    unit: &Range<usize>,
    lifted: &Range<usize>,
) -> Vec<(TextLine, TextLine)> {
    fn lines(source: &str) -> Vec<TextLine> {
        let mut start = 0;
        source
            .split_inclusive('\n')
            .filter_map(|line| {
                let at = start;
                start += line.len();
                let end = start - usize::from(line.ends_with('\n'));
                let content = line[..end - at].trim_start_matches([' ', '\t']);
                (!content.is_empty()).then(|| TextLine {
                    start: at,
                    contents: end - content.len()..end,
                })
            })
            .collect()
    }
    let (moved, rest): (Vec<_>, Vec<_>) = lines(&original.text())
        .into_iter()
        .partition(|line| unit.contains(&line.start));
    let (mut moved, mut rest) = (moved.into_iter(), rest.into_iter());
    lines(&proposed.text())
        .into_iter()
        .filter_map(|line| {
            let original = if lifted.contains(&line.start) {
                moved.next()
            } else {
                rest.next()
            };
            Some((original?, line))
        })
        .collect()
}

fn row_key(row: &VisualRow) -> RowKey {
    (row.drag_start(), row.wrap_index())
}

fn nodes(syntax: &Syntax) -> impl Iterator<Item = Node<'_>> {
    syntax
        .blocks()
        .flat_map(|block| std::iter::once(block).chain(block.descendants()))
}

#[derive(Clone, Debug)]
struct Container {
    span: Range<usize>,
    inner: Range<usize>,
}

fn container_kind(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Table | Kind::CodeFence | Kind::Header | Kind::Footer | Kind::TextBox
    )
}

fn container_at(syntax: &Syntax, at: usize) -> Option<Container> {
    let root = syntax.block_at(at)?;
    let node = std::iter::once(root)
        .chain(root.descendants())
        .take_while(|node| node.span().start <= at)
        .find(|node| container_kind(node.kind()) && node.span().contains(&at))?;
    let span = node.span();
    let lead_end = node
        .text()
        .find('\n')
        .map_or(span.end, |i| span.start + i + 1);
    let inner = match node.kind() {
        Kind::Table | Kind::Header | Kind::Footer | Kind::TextBox => lead_end..span.end,
        Kind::CodeFence => {
            let end = node
                .children()
                .find(|child| child.kind() == Kind::Markup && child.span().start >= lead_end)
                .map_or(span.end, |closer| closer.span().start);
            lead_end..end
        }
        _ => unreachable!(),
    };
    Some(Container { span, inner })
}

/// Whether the unit is one top-level paragraph.
fn whole_paragraph(syntax: &Syntax, unit: &Range<usize>) -> bool {
    let source = syntax.source();
    let trim = |range: Range<usize>| source[range].trim_end_matches(['\r', '\n']).len();
    syntax.block_at(unit.start).is_some_and(|block| {
        block.kind() == Kind::Paragraph
            && block.span().start == unit.start
            && trim(block.span()) == trim(unit.clone())
    })
}

/// Whether a line boundary lies between blocks rather than inside one: at a
/// blank row, at the start of a block, or at the end of the document.
fn block_boundary(syntax: &Syntax, boundary: usize) -> bool {
    let source = syntax.source();
    if container_at(syntax, boundary).is_some_and(|container| container.span.start != boundary) {
        return false;
    }
    boundary == source.len()
        || source[boundary..]
            .split_inclusive('\n')
            .next()
            .is_some_and(|line| line.trim().is_empty())
        || nodes(syntax).any(|node| node.span().start == boundary && is_block(node.kind()))
}

fn line_end(buffer: &Buffer, row: u32) -> usize {
    if row < buffer.max_point().row {
        buffer.point_to_offset(crate::buffer::Point::new(row + 1, 0))
    } else {
        buffer.len()
    }
}

// Buffer offsets omit the extra byte in each CRLF, and omit the BOM.
pub(super) fn physical_offset(source: &str, offset: usize) -> usize {
    let mut at = offset;
    for (cr, bytes) in source.as_bytes().windows(2).enumerate() {
        if cr >= at {
            break;
        }
        if bytes == b"\r\n" {
            at += 1;
        }
    }
    at
}

fn normalize(source: &str) -> Cow<'_, str> {
    normalize_newlines(Cow::Borrowed(source))
}

fn ending(source: &str) -> &str {
    if source.ends_with("\r\n") {
        "\r\n"
    } else if source.ends_with('\r') {
        "\r"
    } else if source.ends_with('\n') {
        "\n"
    } else {
        ""
    }
}

fn swap_lines(
    source: &str,
    unit: Range<usize>,
    boundary: usize,
    after_final_empty: bool,
) -> (Range<usize>, String, Range<usize>) {
    let (left, right, moved_right) = if boundary < unit.start {
        (boundary..unit.start, unit, false)
    } else {
        (unit.clone(), unit.end..boundary, true)
    };
    let a = &source[left.clone()];
    let b = &source[right.clone()];
    let mut replacement = String::with_capacity(a.len() + b.len());
    // The last row, including a zero-length final row, borrows a separator
    // when it leaves EOF. The line reaching EOF takes its place unterminated.
    let (a, separator) = if after_final_empty || ending(b).is_empty() {
        let separator = ending(a);
        (&a[..a.len() - separator.len()], separator)
    } else {
        (a, "")
    };
    replacement.push_str(b);
    replacement.push_str(separator);
    let split = left.start + replacement.len();
    replacement.push_str(a);
    let range = left.start..right.end;
    let selected = if moved_right {
        split..range.end
    } else {
        range.start..split
    };
    (range, replacement, selected)
}

// A block that stood apart can carry one spare blank to its destination.
fn swap_unit(
    source: &str,
    unit: &Range<usize>,
    boundary: usize,
    after_final_empty: bool,
    whole: bool,
) -> (Range<usize>, String, Range<usize>, bool) {
    let literal = || {
        let (range, replacement, moved) =
            swap_lines(source, unit.clone(), boundary, after_final_empty);
        (range, replacement, moved, false)
    };
    if !whole {
        return literal();
    }
    let previous_line = |at: usize| {
        let end = at - ending(&source[..at]).len();
        let start = source[..end].rfind('\n').map_or(0, |i| i + 1);
        start..at
    };
    let following_line = |at: usize| {
        at..at
            + source[at..]
                .split_inclusive('\n')
                .next()
                .map_or(0, str::len)
    };
    let blank = |range: &Range<usize>| !range.is_empty() && source[range.clone()].trim().is_empty();
    let before = previous_line(boundary);
    let after = following_line(boundary);
    let before_text = !before.is_empty() && !blank(&before);
    let after_text = !after.is_empty() && !blank(&after);
    let preceding = previous_line(unit.start);
    let following = following_line(unit.end);
    if blank(&previous_line(unit.end))
        || !(before_text || after_text)
        || !(unit.start == 0 || blank(&preceding))
    {
        return literal();
    }
    let (extended, spare, spare_first) =
        if blank(&following) && !ending(&source[following.clone()]).is_empty() {
            (unit.start..following.end, following.len(), false)
        } else if unit.end == source.len() && blank(&preceding) {
            (preceding.start..unit.end, preceding.len(), true)
        } else {
            return literal();
        };
    if extended.contains(&boundary) || boundary == extended.end && !after_final_empty {
        return literal();
    }
    let eof_ending = if boundary >= extended.end
        && (after_final_empty || ending(&source[extended.end..boundary]).is_empty())
    {
        ending(&source[extended.clone()]).len()
    } else {
        0
    };
    let (range, mut replacement, all) = swap_lines(source, extended, boundary, after_final_empty);
    let spare = if spare_first {
        0..spare
    } else {
        all.len() - (spare - eof_ending)..all.len()
    };
    let lifted = if spare_first == before_text {
        if spare_first {
            all.start + spare.end..all.end
        } else {
            all.start..all.start + spare.start
        }
    } else {
        let local = all.start - range.start..all.end - range.start;
        let at = if spare_first { all.len() } else { 0 };
        let (_, text, blank) = swap_lines(&replacement[local.clone()], spare, at, false);
        replacement.replace_range(local, &text);
        if spare_first {
            all.start..all.start + blank.start
        } else {
            all.start + blank.end..all.end
        }
    };
    (range, replacement, lifted, true)
}

type MovedBlock = (Vec<(Range<usize>, String)>, Range<usize>, usize);

// Keep the existing paragraph spacing and leaf-item reindent commands.
// A heading or an item with children is a literal line here.
fn formatted_line_drop(
    syntax: &Syntax,
    before: &ClauseCounter,
    unit: &Range<usize>,
    target: Target,
    boundary: usize,
    after_final_empty: bool,
) -> Option<Option<MovedBlock>> {
    let source = syntax.source();
    let paragraph = whole_paragraph(syntax, unit);
    let kind = syntax.block_at(unit.start).and_then(|root| {
        std::iter::once(root)
            .chain(root.descendants())
            .find(|node| {
                node.span() == *unit
                    && matches!(node.kind(), Kind::Clause | Kind::Bullet | Kind::Figure)
            })
            .map(Node::kind)
    });
    let indentation = |at| {
        let suffix: &str = &source[at..];
        suffix.len() - suffix.trim_start_matches([' ', '\t']).len()
    };
    let figure = kind == Some(Kind::Figure);
    let reindent = matches!(kind, Some(Kind::Clause | Kind::Bullet))
        && indentation(unit.start) != indentation(boundary);
    if !(paragraph || figure || reindent) {
        return None;
    }
    let target = if figure {
        target
    } else if after_final_empty {
        Target::After(boundary)
    } else if boundary == source.len() && !source.ends_with('\n') {
        Target::After(syntax.block_at(boundary - 1)?.span().start)
    } else {
        Target::Before(boundary)
    };
    let change = Movement {
        doc: syntax,
        before,
    }
    .move_block_to(
        &[SourceSelection {
            anchor: unit.start,
            head: unit.start,
        }],
        target,
    );
    if change.edits.is_empty() {
        return Some(None);
    }
    let mut result = source.to_owned();
    for (range, replacement) in change.edits.iter().rev() {
        result.replace_range(range.clone(), replacement);
    }
    let caret = change.selections.first()?.head;
    let start = result[..caret].rfind('\n').map_or(0, |i| i + 1);
    let end = result[caret..]
        .find('\n')
        .map_or(result.len(), |i| caret + i + 1);
    Some(Some((change.edits, start..end, caret)))
}

fn containers_preserved(before: &Syntax, after: &str, from: usize, to: usize) -> bool {
    fn signatures(doc: &Syntax, skip: Option<usize>) -> Vec<(Kind, &str)> {
        let mut containers = nodes(doc)
            .filter(|node| container_kind(node.kind()))
            .filter(|node| Some(node.span().start) != skip)
            .map(|node| {
                let text = node.text();
                (node.kind(), &text[..text.len() - ending(text).len()])
            })
            .collect::<Vec<_>>();
        containers.sort_unstable_by_key(|&(_, text)| text);
        containers
    }

    let after = folio_format::parse(after);
    let inner = container_at(before, from).filter(|container| container.inner.contains(&from));
    let moved_inner = if let Some(inner) = &inner {
        let Some(moved) = container_at(&after, to) else {
            return false;
        };
        if !moved.inner.contains(&to) || moved.span != inner.span {
            return false;
        }
        Some(moved.span.start)
    } else {
        None
    };
    signatures(before, inner.map(|container| container.span.start))
        == signatures(&after, moved_inner)
}

impl Editor {
    #[cfg(debug_assertions)]
    pub(crate) fn stage_feedback_drag(
        &mut self,
        from: usize,
        to: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(viewport) = self.viewport.clone() else {
            return false;
        };
        let Some(origin) = viewport.rows.iter().find(|row| row.drag_start() == from) else {
            return false;
        };
        let Some(target) = viewport.rows.iter().rfind(|row| row.drag_start() == to) else {
            return false;
        };
        let x = viewport.layout.text_left;
        let extent = viewport.drag_row_bounds(origin);
        let start = point(
            (viewport.layout.bounds.left() + viewport.layout.handle_right()) / 2.,
            (extent.start + extent.end) / 2.,
        );
        let Some((target, boundary)) = self.row_boundary(target, true) else {
            return false;
        };
        if !self.start_row_drag(&viewport, start, window, cx) {
            return false;
        }
        let drag = self.row_drag.as_ref().unwrap();
        let height = drag.card.height;
        let slots = self.collapsed_slots(&viewport, &drag.unit, height, window);
        let Some(slot) = slots.iter().find(|slot| {
            slot.boundary == boundary
                && self.after_final_empty(slot.target, boundary)
                    == self.after_final_empty(target, boundary)
        }) else {
            return false;
        };
        self.update_row_drag(point(x + px(25.), slot.y + height / 2.), cx);
        true
    }

    pub(crate) fn hovered_drag_unit(
        &self,
        view: &Viewport,
        position: Point<Pixels>,
    ) -> Option<Range<usize>> {
        if !self.visible_bounds.contains(&position) {
            return None;
        }
        let row = view.row_at_y(position.y);
        if !view.drag_row_bounds(row).contains(&position.y)
            || row.drag_start() == self.snapshot().len()
        {
            return None;
        }
        self.row_drag_unit(row)
    }

    pub(crate) fn physical_line(&self, row: &VisualRow) -> Range<usize> {
        row.drag_start()..line_end(&self.document.buffer, row.source_row())
    }

    pub(crate) fn row_drag_unit(&self, row: &VisualRow) -> Option<Range<usize>> {
        let start = row.drag_start();
        if let Some(fold) = self.folds.visible.iter().find(|fold| fold.start == start) {
            return Some(start..fold.body.end);
        }
        if let Some(container) = self.rich_container_at(start) {
            if container.span.start == start {
                return Some(container.span);
            }
            if !container.inner.contains(&start) {
                return None;
            }
            // Rows that share a cell move together.
            let projection = self.projection.as_ref()?.borrow();
            if let Some(table) = crate::table::Table::at(&projection.syntax, start)
                && let Some(rows) = table.joined_rows(start)
            {
                return container.inner.contains(&rows.start).then_some(rows);
            }
        }
        Some(self.physical_line(row))
    }

    fn rich_container_at(&self, start: usize) -> Option<Container> {
        self.formatted.as_ref()?;
        container_at(&self.projection.as_ref().unwrap().borrow().syntax, start)
    }

    fn inner_container(&self, start: usize) -> Option<Container> {
        self.rich_container_at(start)
            .filter(|container| container.inner.contains(&start))
    }

    pub(crate) fn start_row_drag(
        &mut self,
        view: &Viewport,
        position: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        view.layout.in_gutter(position.x) && self.take_row(view, position, window, cx)
    }

    pub(crate) fn take_row(
        &mut self,
        view: &Viewport,
        position: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(unit) = self.hovered_drag_unit(view, position) else {
            return false;
        };
        let (lines, count, height) = view.layout.drag_rows(&self.document.buffer, &unit, window);
        let more = view
            .layout
            .fold_at(unit.start)
            .map_or(count - lines.len(), |fold| fold.lines);
        let more = self
            .drag_line_count_label
            .filter(|_| more != 0)
            .map(|label| label(more));
        self.row_settle = None;
        let auto_scroll = cx.spawn_in(window, async move |editor, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let Ok(keep_going) = editor.update_in(cx, |editor, window, cx| {
                    let Some(drag) = &editor.row_drag else {
                        return false;
                    };
                    let Some(view) = &editor.viewport else {
                        return true;
                    };
                    let bounds = editor.visible_bounds;
                    let position = drag.position;
                    if drag.dragging && (bounds.left()..bounds.right()).contains(&position.x) {
                        let edge = EDGE.min(bounds.size.height / 2.);
                        let low = bounds.top() + edge;
                        let high = bounds.bottom() - edge;
                        let delta = (position.y - position.y.clamp(low, high)) / 3.;
                        if (delta < px(0.) || view.bottom() > bounds.bottom())
                            && editor.scroll_by(delta, window)
                        {
                            cx.notify();
                        }
                    }
                    true
                }) else {
                    break;
                };
                if !keep_going {
                    break;
                }
            }
        });
        self.row_drag = Some(RowDrag {
            origin: position,
            position,
            unit,
            dragging: false,
            card: Rc::new(DragCard {
                lines,
                height,
                more,
            }),
            landing: None,
            frame: None,
            collapsed: None,
            planned: None,
            _auto_scroll: auto_scroll,
        });
        cx.notify();
        true
    }

    pub(super) fn row_boundary(&self, row: &VisualRow, after: bool) -> Option<(Target, usize)> {
        let start = row.drag_start();
        let unit = self.row_drag_unit(row)?;
        Some(if after {
            (Target::After(start), unit.end)
        } else if unit.start < start {
            return None;
        } else {
            (Target::Before(start), start)
        })
    }

    fn boundary_y(&self, view: &Viewport, target: Target, boundary: usize) -> Option<Pixels> {
        let after_final = self.after_final_empty(target, boundary);
        let index = view.rows.partition_point(|row| row.drag_start() < boundary);
        if let Some(row) = view.rows.get(index)
            && !after_final
        {
            return Some(view.drag_row_bounds(row).start);
        }
        let last = view.rows.last()?;
        // Overscan can stop inside a subtree. Its far boundary only exists in
        // this slice if the last laid-out row actually reaches it.
        let end = view.layout.fold_at(last.drag_start()).map_or_else(
            || line_end(&self.document.buffer, last.source_row()),
            |fold| fold.body.end,
        );
        (last.ends_line() && boundary <= end).then(|| view.drag_row_bounds(last).end)
    }

    pub(super) fn collapsed_slots(
        &self,
        original: &Viewport,
        unit: &Range<usize>,
        height: Pixels,
        window: &Window,
    ) -> Vec<Landing> {
        let view = original.layout.viewport_with_overscan(
            &self.document.buffer,
            self.scroll,
            height / 2.,
            window,
        );
        let inner = self.inner_container(unit.start);
        let whole = original.layout.fold_at(unit.start).is_some()
            || self
                .rich_container_at(unit.start)
                .is_some_and(|container| container.span.start == unit.start);
        let projection = whole.then(|| self.projection.as_ref().unwrap().borrow());
        let mut slots = Vec::new();
        for row in view.rows.iter().filter(|row| row.is_first()) {
            let start = row.drag_start();
            if let Some(inner) = &inner {
                if !inner.inner.contains(&start) {
                    continue;
                }
            } else if self
                .rich_container_at(start)
                .is_some_and(|container| container.span.start != start)
            {
                continue;
            }
            for after in [false, true] {
                let Some((mut target, mut boundary)) = self.row_boundary(row, after) else {
                    continue;
                };
                if unit.start < boundary && boundary < unit.end
                    || projection
                        .as_ref()
                        .is_some_and(|projection| !block_boundary(&projection.syntax, boundary))
                {
                    continue;
                }
                let Some(mut y) = self.boundary_y(&view, target, boundary) else {
                    continue;
                };
                if boundary >= unit.end {
                    y -= height;
                }
                // Cutting the block makes its former start and end the same slot.
                if boundary == unit.end && !self.after_final_empty(target, boundary) {
                    boundary = unit.start;
                    target = Target::Before(boundary);
                }
                if boundary == unit.start {
                    target = Target::Before(boundary);
                }
                slots.push(Landing {
                    target,
                    boundary,
                    y,
                });
            }
        }
        slots.sort_by_key(|slot| (slot.y, slot.boundary));
        slots.dedup_by_key(|slot| (slot.y, slot.boundary));
        slots
    }

    pub(super) fn prepare_drag_frame(
        &mut self,
        original: &Rc<Viewport>,
        window: &Window,
        cx: &Context<Self>,
    ) {
        let Some(mut drag) = self.row_drag.take() else {
            return;
        };
        if drag.dragging {
            self.update_drag_frame(&mut drag, original, window, cx);
        }
        self.row_drag = Some(drag);
    }

    fn update_drag_frame(
        &self,
        drag: &mut RowDrag,
        original: &Rc<Viewport>,
        window: &Window,
        cx: &Context<Self>,
    ) {
        let scrolled = drag
            .collapsed
            .as_ref()
            .is_some_and(|collapsed| !Rc::ptr_eq(&collapsed.original, original));
        if drag.collapsed.is_none() || scrolled {
            drag.collapsed = Some(CollapsedLayout {
                original: original.clone(),
                slots: self.collapsed_slots(original, &drag.unit, drag.card.height, window),
            });
        }
        let pointer = drag.position;
        let bounds = self.visible_bounds;
        let row = original.row_at_y(pointer.y);
        let outside_container = self
            .inner_container(drag.unit.start)
            .is_some_and(|container| {
                !container.span.contains(&row.drag_start())
                    || !original.drag_row_bounds(row).contains(&pointer.y)
            });
        let landing = ((bounds.left()..bounds.right()).contains(&pointer.x) && !outside_container)
            .then(|| {
                let y = pointer.y.clamp(bounds.top(), bounds.bottom()) - drag.card.height / 2.;
                let slots = &drag.collapsed.as_ref().unwrap().slots;
                let index = slots.partition_point(|slot| slot.y < y);
                match (
                    index.checked_sub(1).and_then(|i| slots.get(i)),
                    slots.get(index),
                ) {
                    (Some(before), Some(after)) if y - before.y <= after.y - y => Some(*before),
                    (_, Some(after)) => Some(*after),
                    (before, None) => before.copied(),
                }
            })
            .flatten();
        let target = |landing: Option<Landing>| landing.map(|slot| (slot.target, slot.boundary));
        let changed_target = target(landing) != target(drag.landing);
        drag.landing = landing;
        if drag.frame.is_some() && !changed_target && !scrolled {
            return;
        }
        let planned = if changed_target || drag.frame.is_none() {
            landing.and_then(|slot| self.plan_drop(&drag.unit, slot.target, slot.boundary))
        } else {
            drag.planned.take()
        };
        if drag.frame.is_some() && planned == drag.planned && !scrolled {
            return;
        }
        let (viewport, lifted, keys) = if let Some(drop) = &planned {
            self.preview_drop(original, &drag.unit, drop, window)
        } else {
            (
                original.clone(),
                drag.unit.clone(),
                original.rows.iter().map(|row| Some(row_key(row))).collect(),
            )
        };
        let gap = viewport.lifted_rows(&lifted);
        let slide = if scrolled || cx.reduce_motion() {
            None
        } else {
            let now = cx.background_executor().now();
            let positions = drag.frame.as_ref().map_or_else(
                || {
                    original
                        .rows
                        .iter()
                        .map(|row| (row_key(row), row.text_y()))
                        .collect()
                },
                |frame| frame.positions(now),
            );
            let offsets = keys
                .iter()
                .zip(&viewport.rows)
                .map(|(key, row)| {
                    key.and_then(|key| positions.get(&key))
                        .map_or(px(0.), |old| *old - row.text_y())
                })
                .collect();
            Slide::new(now, offsets)
        };
        drag.frame = Some(DragFrame {
            viewport,
            lifted,
            gap,
            keys,
            slide,
        });
        drag.planned = planned;
    }

    fn preview_drop(
        &self,
        original: &Viewport,
        unit: &Range<usize>,
        drop: &Drop,
        window: &Window,
    ) -> (Rc<Viewport>, Range<usize>, Vec<Option<RowKey>>) {
        let buffer = &self.document.buffer;
        let mut rope = buffer.as_rope().clone();
        for (range, replacement) in drop.edits.iter().rev() {
            rope.replace(range.clone(), replacement.as_str());
        }
        let proposed = Buffer::new(&rope.to_string());
        let mut styles = self.styles.clone();
        let lifted = drop.lifted.clone();
        let span = &drop.edits[0].0;
        let (left, right, split) = if span.start < unit.start {
            (span.start..unit.start, unit.clone(), lifted.end)
        } else {
            (unit.clone(), unit.end..span.end, lifted.start)
        };
        let order = LineOrder { left, right, split };
        let lines = drop
            .structural
            .then(|| reordered_lines(buffer, &proposed, unit, &lifted));
        let formatted = self.formatted.as_ref().map(|options| {
            let current = self.projection.as_ref().unwrap().borrow();
            let projection = current.of_text(folio_format::parse(&proposed.text()));
            FormattedLayout::new(
                Rc::new(RefCell::new(projection)),
                options.clone(),
                self.figures.clone(),
            )
        });
        if formatted.is_none() {
            styles = if let Some(lines) = &lines {
                reordered_styles(
                    &styles,
                    lines.iter().map(|(old, new)| {
                        let len = old.contents.len().min(new.contents.len());
                        (
                            old.contents.start..old.contents.start + len,
                            new.contents.start,
                        )
                    }),
                )
            } else {
                order.styles(&styles)
            };
        }
        let folds = if drop.folds.is_empty() {
            Rc::default()
        } else {
            let folds = groups(&folio_format::parse(&proposed.text()));
            visible_groups(&folds, drop.folds.iter().copied())
        };
        let layout = Layout::new(
            original.layout.bounds,
            &proposed,
            styles,
            formatted,
            &self.appearance_at(original.layout.bounds.size.width),
            self.review.clone(),
            window,
        )
        .with_folds(folds, self.fold_controls.clone());
        let mut scroll = self.scroll;
        let point = scroll.anchor.to_point(buffer);
        let offset = proposed.point_to_offset(proposed.clip_point(point, Bias::Left));
        scroll.anchor = Scroll::at(&proposed, offset, scroll.inset).anchor;
        let mut viewport = layout.viewport(&proposed, scroll, window);
        let caret = Caret {
            offset: drop.selection.range().start,
            affinity: Affinity::After,
        };
        if let Some(scroll) = viewport.reveal(&proposed, caret, self.foot, window) {
            viewport = layout.viewport(&proposed, scroll, window);
        }
        let keys = viewport
            .rows
            .iter()
            .map(|row| {
                let (start, wrap) = row_key(row);
                if let Some(lines) = &lines {
                    let index = lines
                        .binary_search_by_key(&start, |(_, new)| new.start)
                        .ok()?;
                    Some((lines[index].0.start, wrap))
                } else {
                    Some((order.original(start), wrap))
                }
            })
            .collect();
        (Rc::new(viewport), lifted, keys)
    }

    pub(crate) fn update_row_drag(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = &mut self.row_drag else {
            return;
        };
        drag.position = position;
        drag.dragging |= (position.x - drag.origin.x).abs() >= px(3.)
            || (position.y - drag.origin.y).abs() >= px(3.);
        if drag.dragging {
            cx.notify();
        }
    }

    fn after_final_empty(&self, target: Target, boundary: usize) -> bool {
        target == Target::After(boundary)
            && boundary == self.document.buffer.len()
            && self.document.buffer.max_point().column == 0
    }

    fn plan_drop(&self, unit: &Range<usize>, target: Target, boundary: usize) -> Option<Drop> {
        let after_final_empty = self.after_final_empty(target, boundary);
        if unit.contains(&boundary) || boundary == unit.end && !after_final_empty {
            return None;
        }
        let mixed = self.document.mixed_source();
        let text;
        let source = if let Some(source) = mixed {
            source
        } else {
            text = self.snapshot().text();
            &text
        };
        let physical = |offset| mixed.map_or(offset, |source| physical_offset(source, offset));
        let old_unit = physical(unit.start)..physical(unit.end);
        let boundary = physical(boundary);
        let rich = self.formatted.is_some();
        let projection = rich.then(|| self.projection.as_ref().unwrap().borrow());
        // Lone CR is a line ending in the editor buffer, but not in Folio's
        // physical grammar. Plain Text can still swap those bytes literally.
        if rich
            && mixed.is_some_and(|source| {
                source
                    .match_indices('\r')
                    .any(|(at, _)| source.as_bytes().get(at + 1) != Some(&b'\n'))
            })
        {
            return None;
        }
        let raw = mixed.filter(|_| rich).map(folio_format::parse);
        let syntax = raw
            .as_ref()
            .or_else(|| projection.as_ref().map(|view| &view.syntax));
        let structural;
        let mut rich_caret = None;
        let (mut edits, mut lifted) = if let Some(syntax) = syntax {
            let inner = container_at(syntax, old_unit.start)
                .filter(|container| container.inner.contains(&old_unit.start));
            if let Some(inner) = &inner
                && !(inner.inner.start..=inner.inner.end).contains(&boundary)
            {
                return None;
            }
            let target = match target {
                Target::Before(at) => Target::Before(physical(at)),
                Target::After(at) => Target::After(physical(at)),
                Target::LastChild(_) => unreachable!(),
            };
            if let Some(change) = formatted_line_drop(
                syntax,
                &self.clause_counter(),
                &old_unit,
                target,
                boundary,
                after_final_empty,
            ) {
                structural = true;
                let (edits, lifted, caret) = change?;
                rich_caret = Some(caret);
                (edits, lifted)
            } else {
                let whole = inner.is_none()
                    && (self.folds.is_closed(unit.start)
                        || container_at(syntax, old_unit.start).is_some());
                let (range, replacement, moved, carried) =
                    swap_unit(source, &old_unit, boundary, after_final_empty, whole);
                structural = carried;
                (vec![(range, replacement)], moved)
            }
        } else {
            let (range, replacement, moved, carried) = swap_unit(
                source,
                &old_unit,
                boundary,
                after_final_empty,
                self.folds.is_closed(unit.start),
            );
            structural = carried;
            (vec![(range, replacement)], moved)
        };
        let mut reordered = source.to_owned();
        for (range, replacement) in edits.iter().rev() {
            reordered.replace_range(range.clone(), replacement);
        }
        if reordered == source {
            return None;
        }
        if let Some(syntax) = syntax
            && !containers_preserved(syntax, &reordered, old_unit.start, lifted.start)
        {
            return None;
        }

        let mixed = if mixed.is_some() {
            let offset = |source: &str, i| normalize(&source[..i]).len();
            lifted = offset(&reordered, lifted.start)..offset(&reordered, lifted.end);
            rich_caret = rich_caret.map(|caret| offset(&reordered, caret));
            for (range, replacement) in &mut edits {
                *range = offset(source, range.start)..offset(source, range.end);
                *replacement = normalize(replacement).into_owned();
            }
            // Rejoining mixed CR and LF must not fuse two source lines.
            let mut check = normalize(source).into_owned();
            for (range, replacement) in edits.iter().rev() {
                check.replace_range(range.clone(), replacement);
            }
            if check != normalize(&reordered) {
                return None;
            }
            Some(reordered.clone())
        } else {
            None
        };
        let mut folds = Vec::new();
        if self.folds.starts().next().is_some() {
            let proposed = Buffer::new(&normalize(&reordered));
            let lines = reordered_lines(&self.document.buffer, &proposed, unit, &lifted);
            folds = lines
                .into_iter()
                .filter_map(|(old, new)| self.folds.is_closed(old.start).then_some(new.start))
                .collect();
        }
        let selection = if rich {
            // A row of a table keeps the caret in the table.
            Selection::caret(rich_caret.unwrap_or_else(|| {
                crate::table::row_text(&normalize(&reordered), lifted.start).unwrap_or(lifted.start)
            }))
        } else {
            Selection {
                anchor: lifted.start,
                head: lifted.end,
            }
        };
        Some(Drop {
            edits,
            selection,
            mixed,
            lifted,
            structural,
            folds,
        })
    }

    pub(super) fn cancel_row_drag(&mut self, cx: &Context<Self>) -> bool {
        let Some(drag) = self.row_drag.take() else {
            return false;
        };
        if !cx.reduce_motion()
            && let Some(frame) = drag.frame
            && let Some(original) = self.viewport.clone()
        {
            let now = cx.background_executor().now();
            let positions = frame.positions(now);
            let source = original.lifted_rows(&drag.unit);
            let lift = source
                .zip(frame.gap.clone())
                .map(|(source, gap)| gap.start - source.start);
            let offsets = original
                .rows
                .iter()
                .map(|row| {
                    let y = if drag.unit.contains(&row.drag_start()) {
                        lift.map(|offset| row.text_y() + offset)
                    } else {
                        positions.get(&row_key(row)).copied()
                    };
                    y.map_or(px(0.), |y| y - row.text_y())
                })
                .collect();
            self.row_settle = Slide::new(now, offsets);
        }
        true
    }

    pub(crate) fn finish_row_drag(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_row_drag(position, cx);
        self.input_viewport(window);
        let Some(original) = self.viewport.clone() else {
            self.row_drag = None;
            return;
        };
        if !self.visible_bounds.contains(&position) {
            self.cancel_row_drag(cx);
            cx.notify();
            return;
        }
        self.prepare_drag_frame(&original, window, cx);
        if self
            .row_drag
            .as_ref()
            .is_some_and(|drag| drag.dragging && drag.planned.is_none())
        {
            self.cancel_row_drag(cx);
            cx.notify();
            return;
        }
        let Some(drag) = self.row_drag.take() else {
            return;
        };
        if !drag.dragging {
            self.vertical_goal.clear();
            let row = original.row_at_y(drag.origin.y);
            let unit = if row.table_kind().is_some() {
                self.physical_line(row)
            } else {
                drag.unit
            };
            self.select(
                vec![Selection {
                    anchor: unit.start,
                    head: unit.end,
                }],
                Affinity::After,
                false,
                window,
                cx,
            );
        } else if let Some(drop) = drag.planned {
            let change = StructureChange::row(
                Change {
                    edits: drop.edits,
                    selections: vec![SourceSelection {
                        anchor: drop.selection.anchor,
                        head: drop.selection.head,
                    }],
                },
                drop.mixed,
                RowDropView {
                    position,
                    original,
                    frame: drag.frame,
                    folds: drop.folds,
                },
            );
            if self.formatted.is_some()
                && self
                    .projection
                    .as_ref()
                    .is_some_and(|projection| projection.borrow().folio_references.is_some())
            {
                cx.emit(EditorEvent::MoveRows(Box::new(RefCell::new(Some(change)))));
            } else {
                self.apply_structure_change(change, window, cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn commit_row_drop(
        &mut self,
        change: Change,
        raw: Option<String>,
        view: RowDropView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let RowDropView {
            position,
            original,
            frame,
            folds,
        } = view;
        let selection = Selection {
            anchor: change.selections[0].anchor,
            head: change.selections[0].head,
        };
        let bounds = original.layout.bounds;
        // Keep the same top source position when its text moves.
        let top = self.scroll.anchor.to_point(&self.document.buffer);
        let old = self.selections();
        let caret = Caret {
            offset: selection.range().start,
            affinity: Affinity::After,
        };
        let edits = self.document.reorder(change.edits, vec![selection], raw);
        let buffer = &self.document.buffer;
        let offset = buffer.point_to_offset(buffer.clip_point(top, Bias::Left));
        self.scroll.anchor = Scroll::at(buffer, offset, self.scroll.inset).anchor;
        if edits.is_empty() {
            self.emit_edit(Vec::new(), cx);
        }
        self.vertical_goal.clear();
        self.changed(old, edits, false, window, cx);
        if self.folds.enabled && !folds.is_empty() {
            self.folds.restore(folds);
            self.folds_changed();
            self.folds.reveal(&self.selections(), &self.document.buffer);
        }
        let mut view = self.update_viewport(bounds, window);
        if let Some(scroll) = view.reveal(&self.document.buffer, caret, self.foot, window) {
            self.scroll = scroll;
            self.viewport_dirty = true;
            view = self.update_viewport(bounds, window);
        }
        if !cx.reduce_motion()
            && let Some(frame) = frame
        {
            let now = cx.background_executor().now();
            let remaining = frame
                .slide
                .as_ref()
                .map_or(0., |slide| slide.remaining(now));
            let positions: HashMap<_, _> = frame
                .viewport
                .rows
                .iter()
                .enumerate()
                .map(|(i, row)| {
                    let offset = frame
                        .slide
                        .as_ref()
                        .map_or(px(0.), |slide| slide.offsets[i] * remaining);
                    (row_key(row), row.text_y() + offset)
                })
                .collect();
            let offsets = view
                .rows
                .iter()
                .map(|row| {
                    let y = if frame.lifted.contains(&row.drag_start()) {
                        frame
                            .gap
                            .as_ref()
                            .map(|gap| row.text_y() + position.y - (gap.start + gap.end) / 2.)
                    } else {
                        positions.get(&row_key(row)).copied()
                    };
                    y.map_or(px(0.), |y| y - row.text_y())
                })
                .collect();
            self.row_settle = Slide::new(now, offsets);
        }
        cx.notify();
    }
}
