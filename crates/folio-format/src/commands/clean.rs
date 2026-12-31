//! Takes the looks out of a document that nobody chose, such as those that a file of another
//! program brings with it. What most lines have is said once for all of them. Beside a line stays
//! only what one sees at once: a red word, a large title, an indented quote.

use std::{collections::BTreeSet, ops::Range};

use super::{
    Change, Edit, Selection,
    block::{self, Group, Token},
    inline::{inline_runs, order_marks},
};
use crate::{
    BlockAlignment, Document, Fields, HouseStyle, Kind, LevelLook, LineLook, Measure, Node,
    PageFont, RunKind, TextColor, TextLook, TextSize, is_dark, marks::Emphasis, parse, table,
};

/// A document without what nobody chose.
#[derive(Clone, Debug)]
pub struct Cleaned {
    pub change: Change,
    /// With the page setup that says what most lines have.
    pub fields: Fields,
    /// How many lines and cells look different or say less.
    pub lines: usize,
}

/// Cleans the selected lines, or the whole document if nothing is selected.
///
/// `is_alone` is whether no other document has the same page setup, so that it can follow this
/// one. `keeps_look` is whether the document stays as it looks on the whole, and does not get
/// the look that a new one has.
pub fn clean_up(
    doc: &Document,
    fields: &Fields,
    selections: &[Selection],
    is_alone: bool,
    keeps_look: bool,
) -> Cleaned {
    let is_whole = selections.iter().all(|of| of.range().is_empty());
    let lines = lines_of(doc);
    let mut cleaned = fields.clone();
    if is_whole && is_alone && keeps_look {
        say_once(&lines, &mut cleaned);
    }
    let house = cleaned.house_style();
    if !keeps_look {
        let names = cleaned
            .iter()
            .map(|(name, _)| name.to_owned())
            .collect::<Vec<_>>();
        for name in names.iter().filter(|name| is_look(name)) {
            cleaned.remove(name);
        }
    }
    let is_selected = |node: Node<'_>| {
        let lead = node.span().start..super::lead_end(node);
        is_whole || block::touched(doc, &lead, selections)
    };
    let mut parts = Vec::new();
    for line in lines.iter().filter(|line| is_selected(line.node)) {
        parts.push((line.node, clean_line(doc, &house, line)));
    }
    for of in doc.nodes().filter(|node| node.kind() == Kind::Table) {
        if is_whole || block::touched(doc, &of.span(), selections) {
            clean_table(doc, &house, of, &mut parts);
        }
    }
    parts.retain(|(_, edits)| !edits.is_empty());
    parts.sort_by_key(|(node, _)| node.span().start);
    let all = Selection {
        anchor: 0,
        head: doc.source().len(),
    };
    let chosen = if is_whole { &[all] } else { selections };
    let ranges: Vec<Range<usize>> = chosen.iter().map(|of| of.range()).collect();
    let (change, count) = put(doc, parts, &ranges, selections);
    Cleaned {
        change,
        fields: cleaned,
        lines: count,
    }
}

/// Whether a field of the page says how the text looks, and not where it is.
pub fn is_look(name: &str) -> bool {
    let names = ["font", "font_size", "font_color", "line_spacing"];
    names.contains(&name)
        || ["heading_font", "heading_color"].contains(&name)
        || LevelLook::is_field(name)
}

/// A line of the text, and in how many items it stands.
struct Line<'a> {
    node: Node<'a>,
    level: usize,
}

fn is_line(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Heading(_) | Kind::Paragraph | Kind::Clause | Kind::Bullet
    )
}

/// Headers, footers and text boxes are made as they are, and a quote has no groups.
fn lines_of(doc: &Document) -> Vec<Line<'_>> {
    fn walk<'a>(node: Node<'a>, level: usize, out: &mut Vec<Line<'a>>) {
        if !is_line(node.kind()) {
            return;
        }
        out.push(Line { node, level });
        if matches!(node.kind(), Kind::Clause | Kind::Bullet) {
            for child in node.children() {
                walk(child, level + 1, out);
            }
        }
    }
    let mut lines = Vec::new();
    doc.blocks().for_each(|node| walk(node, 0, &mut lines));
    lines
}

fn is_near(a: f32, b: f32, part: f32) -> bool {
    (a - b).abs() <= b.abs() * part + 0.01
}

fn is_near_size(a: f32, b: f32) -> bool {
    is_near(a, b, 0.2)
}

fn is_near_spacing(a: f32, b: f32) -> bool {
    is_near(a, b, 0.3)
}

/// Lines without room between them belong together, which somebody wants.
fn is_near_room(own: f32, usual: f32) -> bool {
    own == usual || own > 0. && (own - usual).abs() <= (usual / 2.).max(3.)
}

/// How far apart two places are that look like one, in points.
const PLACE: f32 = 0.65 / 2.54 * 72.;

fn is_near_place(own: [f32; 3], usual: [f32; 3]) -> bool {
    own.iter()
        .zip(usual)
        .all(|(own, usual)| (own - usual).abs() <= PLACE)
}

/// Grey that one takes for black.
fn is_almost_black(color: TextColor) -> bool {
    let of = color.rgb();
    let (least, most) = (of.iter().min().unwrap(), of.iter().max().unwrap());
    *most <= 0x50 && most - least <= 0x18
}

fn is_near_color(a: TextColor, b: TextColor) -> bool {
    let is_close = || {
        let mut both = a.rgb().into_iter().zip(b.rgb());
        both.all(|(a, b)| a.abs_diff(b) <= 0x14)
    };
    is_almost_black(a) && is_almost_black(b) || is_close()
}

/// Text in a font of a typewriter is code or a form to fill in.
fn is_typewriter(font: PageFont) -> bool {
    font.stand_in() == PageFont::CourierNew
}

fn is_near_alignment(own: Option<BlockAlignment>, usual: Option<BlockAlignment>) -> bool {
    let is_left = |of| matches!(of, None | Some(BlockAlignment::Justify));
    own == usual || is_left(own) && is_left(usual)
}

/// How text looks, with everything said.
#[derive(Clone, Copy)]
struct Text {
    font: PageFont,
    size: f32,
    color: TextColor,
}

impl Text {
    fn usual(house: &HouseStyle, line: &Line<'_>) -> Self {
        let level = house.level(line.node.kind(), line.level).text;
        let size = level.size.map(TextSize::points);
        Self {
            font: level.font.unwrap_or(house.font),
            size: size.unwrap_or(house.line_size(line.node.kind())),
            color: level.color.unwrap_or(house.color),
        }
    }

    fn with(self, look: TextLook) -> Self {
        Self {
            font: look.font.unwrap_or(self.font),
            size: look.size.map_or(self.size, TextSize::points),
            color: look.color.unwrap_or(self.color),
        }
    }

    /// What of a look one sees beside this text.
    fn chosen(self, look: TextLook) -> TextLook {
        TextLook {
            font: look
                .font
                .filter(|font| *font != self.font && is_typewriter(*font)),
            size: look
                .size
                .filter(|size| !is_near_size(size.points(), self.size)),
            color: look
                .color
                .filter(|color| !is_near_color(*color, self.color)),
            ..look
        }
    }
}

/// What more than half of them have, if at least two lines say it themselves.
fn most<T: PartialEq + Copy>(values: impl Iterator<Item = (T, bool, usize)>) -> Option<T> {
    let mut counts: Vec<(T, usize, usize)> = Vec::new();
    let mut all = 0;
    for (value, is_said, weight) in values {
        all += weight;
        let said = usize::from(is_said);
        match counts.iter_mut().find(|(other, ..)| *other == value) {
            Some((_, sum, times)) => (*sum, *times) = (*sum + weight, *times + said),
            None => counts.push((value, weight, said)),
        }
    }
    let most = counts.into_iter().max_by_key(|(_, sum, _)| *sum)?;
    (most.2 >= 2 && most.1 * 2 > all).then_some(most.0)
}

/// What most lines say goes to the page setup.
fn say_once(lines: &[Line<'_>], fields: &mut Fields) {
    let old = fields.house_style();
    let mut set = |name: &str, value: String| {
        let done = fields.set(name, &value);
        debug_assert!(done.is_ok(), "{name}");
    };
    let is_heading = |line: &&Line<'_>| matches!(line.node.kind(), Kind::Heading(_));
    let body = || lines.iter().filter(|line| !is_heading(line));
    let length = |line: &Line<'_>| super::lead_end(line.node) - line.node.span().start;
    let said = |line: &Line<'_>| line.node.look();
    let text = |line: &Line<'_>| Text::usual(&old, line).with(said(line));
    let font = most(body().map(|of| (text(of).font, said(of).font.is_some(), length(of))));
    let size = most(body().map(|of| (text(of).size, said(of).size.is_some(), length(of))));
    let color = most(body().map(|of| (text(of).color, said(of).color.is_some(), length(of))));
    let color = color.filter(|color| is_dark(color.rgb()));
    if let Some(font) = font.filter(|font| *font != old.font) {
        set("font", font.name().into());
    }
    if let Some(size) = size.filter(|size| *size != old.size) {
        set("font_size", size.to_string());
    }
    if let Some(color) = color.filter(|color| *color != old.color) {
        set("font_color", color.to_string());
    }
    let spacing = |line: &Line<'_>| {
        let own = line.node.line_look().line_spacing;
        let usual = old.level(line.node.kind(), line.level).line.line_spacing;
        let value = own.or(usual).unwrap_or(Measure::new(old.line_spacing));
        (value, own.is_some(), 1)
    };
    let times = most(body().map(spacing)).filter(|own| own.value() != old.line_spacing);
    if let Some(times) = times {
        set("line_spacing", times.to_string());
    }
    let below = |line: &Line<'_>| {
        let own = line.node.line_look().below;
        let value = Measure::new(old.below(line.node, line.level, false));
        (value, own.is_some(), 1)
    };
    let texts = body().filter(|line| line.node.kind() == Kind::Paragraph);
    let room = most(texts.map(below)).filter(|own| own.value() != old.paragraph_spacing);
    if let Some(room) = room.filter(|room| HouseStyle::PARAGRAPH_SPACINGS.contains(&room.value())) {
        set("paragraph_spacing", room.to_string());
    }
    let house = fields.house_style();
    for (name, kind, level) in roles() {
        let own = || {
            lines.iter().filter(move |line| match kind {
                Kind::Clause => {
                    matches!(line.node.kind(), Kind::Clause | Kind::Bullet)
                        && line.level.min(5) == level
                }
                Kind::Paragraph => line.node.kind() == kind && line.level == 0,
                _ => line.node.kind() == kind,
            })
        };
        let before = house.level(kind, level);
        let mut look = LevelLook::default();
        if matches!(kind, Kind::Heading(_)) {
            let usual = |of: &Line<'_>| Text::usual(&house, of);
            let first = own().next().map(usual);
            let is_new = |own: TextLook| first.map_or(own, |usual| usual.chosen(own));
            let font = most(own().map(|of| (text(of).font, said(of).font.is_some(), 1)));
            look.text.font = font.filter(|font| first.is_some_and(|usual| usual.font != *font));
            let size = most(own().map(|of| (text(of).size, said(of).size.is_some(), 1)));
            let color = most(own().map(|of| (text(of).color, said(of).color.is_some(), 1)));
            let own_look = is_new(TextLook {
                size: size.and_then(TextSize::new),
                color,
                ..TextLook::default()
            });
            (look.text.size, look.text.color) = (own_look.size, own_look.color);
            let rooms = own().map(|of| {
                let own = of.node.line_look().above;
                let value = own.or(before.line.above).unwrap_or_default();
                (value, own.is_some(), 1)
            });
            let above = most(rooms);
            look.line.above = above.filter(|own| Some(*own) != before.line.above);
            let below = most(own().map(below));
            look.line.below =
                below.filter(|own| Some(*own) != before.line.below && Some(*own) != room);
        }
        let place = |of: &Line<'_>| {
            let own = of.node.line_look();
            let [left, right, first] = house.stand(of.node, of.level).map(Measure::of_points);
            let is_said = own.indent.is_some() || own.first_line.is_some();
            ((left, right, first), is_said, 1)
        };
        if let Some((left, right, first)) = most(own().map(place)) {
            look.line.indent = Some([left, right]).filter(|own| Some(*own) != before.line.indent);
            look.line.first_line =
                Some(first).filter(|own| *own != before.line.first_line.unwrap_or_default());
        }
        let align = |of: &Line<'_>| {
            let own = house.alignment(of.node, of.level);
            (own, of.node.has_alignment(), 1)
        };
        look.alignment = most(own().map(align))
            .flatten()
            .filter(|own| Some(*own) != before.alignment);
        if look != LevelLook::default() {
            // The font and the colour of all headings have a field of their own.
            let said = match kind {
                Kind::Heading(level) => house.heading_levels[usize::from(level - 1)],
                _ => before,
            };
            let all = LevelLook {
                text: said.text.with(look.text),
                line: said.line.with(look.line),
                alignment: look.alignment.or(said.alignment),
            };
            let done = fields.set(name, &all.to_string());
            debug_assert!(done.is_ok(), "{name}");
        }
    }
}

/// The fields that say how lines of a kind look.
fn roles() -> impl Iterator<Item = (&'static str, Kind, usize)> {
    const HEADINGS: [&str; 6] = [
        "heading_1",
        "heading_2",
        "heading_3",
        "heading_4",
        "heading_5",
        "heading_6",
    ];
    const ITEMS: [&str; 6] = ["item_1", "item_2", "item_3", "item_4", "item_5", "item_6"];
    let headings = HEADINGS
        .into_iter()
        .zip(1..)
        .map(|(name, level)| (name, Kind::Heading(level), 0));
    let items = ITEMS
        .into_iter()
        .zip(0..)
        .map(|(name, level)| (name, Kind::Clause, level));
    headings
        .chain(items)
        .chain([("paragraph", Kind::Paragraph, 0)])
}

fn is_white(color: Option<TextColor>) -> bool {
    color.is_some_and(|color| color.rgb() == [0xff; 3])
}

fn clean_line(doc: &Document, house: &HouseStyle, line: &Line<'_>) -> Vec<Edit> {
    let (node, level) = (line.node, line.level);
    let usual = Text::usual(house, line);
    let own = node.look();
    let chosen = usual.chosen(own);
    let look = node.line_look();
    let of_level = house.level(node.kind(), level);
    let room =
        |own: Option<Measure>, usual: f32| own.is_none_or(|own| is_near_room(own.value(), usual));
    let is_said = |of: &LevelLook| of.line.below.map(Measure::value);
    let below = is_said(&of_level).unwrap_or(house.paragraph_spacing);
    let above = of_level.line.above.map_or(0., Measure::value);
    let times = of_level.line.line_spacing.map(Measure::value);
    let times = times.unwrap_or(house.line_spacing);
    let is_usual_spacing = look
        .line_spacing
        .is_none_or(|own| is_near_spacing(own.value(), times));
    let is_usual_place = {
        let own = house.stand(node, level);
        let bare = LineLook {
            indent: None,
            first_line: None,
            ..look
        };
        is_near_place(
            own,
            house.stand_with(node.kind(), level, of_level.line.with(bare)),
        )
    };
    let has_tabs = node.source[lead(node)].contains('\t');
    let is_plain = |fill| is_white(fill) && of_level.line.fill.is_none();
    let goes = |kind: Kind| match kind {
        Kind::Color(color) => color.is_some() && chosen.color.is_none(),
        Kind::Font(_) => chosen.font.is_none(),
        Kind::Size(_) => chosen.size.is_none(),
        Kind::Fill(fill) => is_plain(fill),
        Kind::Alignment(own) => is_near_alignment(own, of_level.alignment),
        Kind::Above(_) => room(look.above, above),
        Kind::Below(_) => {
            room(look.below, below) && house.list_spacing.is_none_or(|of| room(look.below, of))
        }
        Kind::LineSpacing(_) => is_usual_spacing,
        Kind::Indent(..) | Kind::FirstLine(_) => is_usual_place,
        Kind::Tabs => !has_tabs,
        _ => false,
    };
    let mut edits = Vec::new();
    edits.extend(without(doc, node, goes));
    let behind = look.fill.filter(|fill| !is_plain(Some(*fill)));
    clean_pieces(node, usual, chosen, behind.is_some(), &mut edits);
    edits
}

fn lead(node: Node<'_>) -> Range<usize> {
    node.span().start..super::lead_end(node)
}

/// Its group without some of its words.
fn without(doc: &Document, node: Node<'_>, goes: impl Fn(Kind) -> bool) -> Option<Edit> {
    let attrs = node.child(Kind::Attributes)?;
    if !attrs.children().any(|word| goes(word.kind())) {
        return None;
    }
    let mut group = Group::read(doc.source(), Some(attrs), attrs.span());
    group.change(|word| match goes(word.kind()) {
        true => Token::Goes,
        false => Token::Stays,
    });
    Some(group.write([]))
}

/// The pieces of a line or a cell. `line` is what it says itself after this.
fn clean_pieces(
    node: Node<'_>,
    usual: Text,
    line: TextLook,
    has_ground: bool,
    edits: &mut Vec<Edit>,
) {
    for child in node.children() {
        let kind = child.kind();
        if super::is_block(kind) || matches!(kind, Kind::Row | Kind::HeaderRow) {
            continue;
        }
        if kind == Kind::Styled {
            let own = child.look();
            let mut look = usual.chosen(own);
            // Without it, the piece would look as the line.
            look.font = look.font.or(own.font.filter(|_| line.font.is_some()));
            look.size = look.size.or(own.size.filter(|_| line.size.is_some()));
            look.color = look.color.or(own.color.filter(|_| line.color.is_some()));
            look.fill = look
                .fill
                .filter(|fill| has_ground || !is_white(Some(*fill)));
            let look = look.beyond(line);
            if look != own {
                let group = child.child(Kind::Attributes).expect("a piece").span();
                if look.is_empty() {
                    let start = child.span().start;
                    edits.push((start..start + 1, String::new()));
                    edits.push((group, String::new()));
                } else {
                    edits.push((group.start + 1..group.end, format!("{{{look}}}")));
                }
            }
        }
        clean_pieces(child, usual, line, has_ground, edits);
    }
}

/// The lines, the colours and the places of a table stay as they are.
fn clean_table<'a>(
    doc: &Document,
    house: &HouseStyle,
    of: Node<'a>,
    parts: &mut Vec<(Node<'a>, Vec<Edit>)>,
) {
    let look = table::look(of);
    let usual = Text {
        font: house.font,
        size: look.size.map_or(house.size, TextSize::points),
        color: house.color,
    };
    for row in of.children() {
        let of_row = table::row_look(row);
        // Words on a dark ground are white by themselves.
        let is_ink = |fill: Option<Option<TextColor>>, color: Option<TextColor>| {
            let is_light = !fill.flatten().is_some_and(|fill| is_dark(fill.rgb()));
            color.is_some_and(|color| is_light && is_near_color(color, usual.color))
        };
        let fills = row.children().filter(|cell| {
            let fill = of_row.with(cell.child(Kind::Attributes)).fill;
            fill.flatten().is_some_and(|fill| is_dark(fill.rgb()))
        });
        let has_dark = fills.count() > 0;
        let goes = |kind: Kind| match kind {
            Kind::Color(color) => !has_dark && is_ink(of_row.fill, color),
            _ => false,
        };
        let mut row_edits = Vec::new();
        row_edits.extend(without(doc, row, goes));
        parts.push((row, row_edits));
        for cell in row.children() {
            if !matches!(cell.kind(), Kind::Cell | Kind::HeaderCell) {
                continue;
            }
            let own = of_row.with(cell.child(Kind::Attributes));
            let is_said = of_row
                .color
                .is_some_and(|color| !is_ink(of_row.fill, Some(color)));
            let is_plain = cell.kind() == Kind::Cell && of_row.fill.is_none();
            let goes = |kind: Kind| match kind {
                Kind::Color(color) => !is_said && is_ink(own.fill, color),
                Kind::Font(font) => !is_typewriter(font),
                Kind::Fill(fill) => is_plain && is_white(fill),
                _ => false,
            };
            let mut edits = Vec::new();
            edits.extend(without(doc, cell, goes));
            let color = own.color.filter(|color| !is_ink(own.fill, Some(*color)));
            let ground = own.fill.flatten();
            let is_on_dark = ground.is_some_and(|fill| is_dark(fill.rgb()));
            let line = TextLook {
                font: look.font.filter(|font| is_typewriter(*font)),
                // On a dark ground, every colour that a piece says is one.
                color: color.or(ground.filter(|_| is_on_dark)),
                ..TextLook::default()
            };
            clean_pieces(cell, usual, line, ground.is_some(), &mut edits);
            parts.push((cell, edits));
        }
    }
}

/// The characters of a block and how they stand out.
fn signs(block: Node<'_>) -> Vec<(char, Emphasis)> {
    let mut signs = Vec::new();
    for run in inline_runs(block) {
        if let RunKind::Visible(style) = run.kind {
            let mut emphasis = Emphasis::from(style);
            for sign in block.source[run.source].chars() {
                if sign.is_whitespace() {
                    emphasis = emphasis - Emphasis::BOLD - Emphasis::ITALIC;
                }
                signs.push((sign, emphasis));
                emphasis = Emphasis::from(style);
            }
        }
    }
    signs
}

/// Whether both have the same words, that stand out alike, in the same kinds of blocks.
fn is_same(a: Node<'_>, b: Node<'_>) -> bool {
    let kinds = |of: Node<'_>| {
        let nodes: Vec<_> = of.descendants().map(|node| node.kind()).collect();
        let is_kept = |kind: &Kind| super::is_block(*kind) || is_line(*kind);
        nodes.into_iter().filter(is_kept).collect::<Vec<_>>()
    };
    a.kind() == b.kind() && kinds(a) == kinds(b) && signs(a) == signs(b)
}

/// Makes the edits, with all marks in their order. A block that would then say something else
/// keeps its looks.
fn put(
    doc: &Document,
    mut parts: Vec<(Node<'_>, Vec<Edit>)>,
    ranges: &[Range<usize>],
    selections: &[Selection],
) -> (Change, usize) {
    loop {
        let edits = parts.iter().flat_map(|(_, edits)| edits.iter().cloned());
        let change = Change::new(edits.collect(), selections);
        let text = change.apply(doc.source());
        let new = parse(&text);
        let start = |node: &Node<'_>| doc.block_at(node.span().start).unwrap().span().start;
        let edited: BTreeSet<_> = parts.iter().map(|(node, _)| start(node)).collect();
        let is_whole = doc.blocks().len() == new.blocks().len();
        let bad: BTreeSet<usize> = doc
            .blocks()
            .enumerate()
            .filter(|(at, old)| {
                let same = new.block(*at).filter(|_| is_whole);
                edited.contains(&old.span().start) && !same.is_some_and(|new| is_same(*old, new))
            })
            .map(|(_, old)| old.span().start)
            .collect();
        if !bad.is_empty() {
            parts.retain(|(node, _)| !bad.contains(&start(node)));
            continue;
        }
        let ranges: Vec<_> = ranges
            .iter()
            .map(|range| change.relocate(range.start)..change.relocate(range.end))
            .collect();
        let order = Change::new(order_marks(&new, &ranges), &change.selections);
        return (change.then(order, &text), parts.len());
    }
}
