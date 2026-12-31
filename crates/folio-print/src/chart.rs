//! A chart of numbers: where each mark of it stands, in the size asked for. The screen paints
//! these places with what follows the pointer, and paper has only the marks.

mod colors;
pub mod geometry;
mod number;
mod plot;

use folio_format::{Chart, ChartKind as Kind, ChartWord, Legend, SeriesMark};
use slide_format::{Outline, Shape, Step};

pub use colors::{Colors, text_on};
pub use number::{Big, big};
pub use plot::{
    Bar, Drawing, Drawn, Filled, Frame, Point, Scene, color_at, color_of, days, mark_of,
};

use crate::{Rect, SheetAlign, SheetMark};
use geometry::{Change, Part};

type Color = [u8; 3];

/// How wide a text is in this size.
pub type Measure<'a> = &'a mut dyn FnMut(&str, f32) -> f32;

const TITLE: f32 = 26.;
const KEYS: f32 = 26.;
/// A part of a pie this large has its share written on it.
pub const LARGE: f64 = 0.06;
/// How much of a doughnut has nothing in it, across.
pub const HOLE: f32 = 0.58;

/// A text of a chart, with its top and the side that `align` says.
#[derive(Clone, Debug)]
pub struct Text {
    pub text: String,
    pub at: (f32, f32),
    pub size: f32,
    pub bold: bool,
    pub color: Color,
    pub align: SheetAlign,
}

/// Where one number is seen.
#[derive(Clone, Copy, Debug)]
pub struct Spot {
    pub at: usize,
    pub series: usize,
    pub rect: Rect,
}

/// Something that a colour means.
pub struct Key {
    pub color: Option<Color>,
    pub text: String,
}

/// A part of a pie.
pub struct Slice {
    pub name: String,
    pub value: String,
    pub share: f64,
    pub color: Color,
    /// The values that it has.
    pub values: Vec<usize>,
}

/// How many places it has along its labels.
pub fn len(chart: &Chart) -> usize {
    let values = chart.series.iter().map(|series| series.values.len());
    values.max().unwrap_or(0).max(chart.labels.len())
}

pub fn label(chart: &Chart, at: usize) -> &str {
    chart.labels.get(at).map_or("", String::as_str)
}

pub fn value(chart: &Chart, series: usize, at: usize) -> Option<f64> {
    geometry::number(chart.series.get(series)?.values.get(at).copied()?)
}

/// A number as its series writes it.
pub fn format(chart: &Chart, series: usize, value: f64) -> String {
    chart.writer.write(value, &chart.series[series].format)
}

/// Why nothing can be drawn, if so.
pub fn problem(
    chart: &Chart,
    series: &[usize],
    size: (f32, f32),
    zoom: f32,
) -> Option<ChartWord<'static>> {
    let len = len(chart);
    match chart.kind {
        Kind::Timeline if (0..len).all(|at| days(chart, at).is_none()) => {
            return Some(ChartWord::NoDates);
        }
        Kind::Timeline if len as f32 * 1.5 * zoom > size.1 => {
            return Some(ChartWord::TooManyRecords);
        }
        Kind::Number => {
            let [first, _] = chart.figures();
            return first.is_none().then_some(ChartWord::Empty);
        }
        _ => {}
    }
    let columns = series.iter();
    let columns = columns.filter(|series| mark_of(chart, **series) == SeriesMark::Column);
    let room = match (chart.kind, columns.count()) {
        (_, 0) | (Kind::Pie | Kind::Doughnut, _) => f32::INFINITY,
        (Kind::Bar, count) => size.1 / count as f32,
        (kind, _) if kind.is_sideways() => size.1,
        (Kind::Column | Kind::Line | Kind::Area, count) => size.0 / count as f32,
        _ => size.0,
    };
    if len as f32 * 1.5 * zoom > room {
        return Some(ChartWord::TooMany);
    }
    let mut values = series
        .iter()
        .flat_map(|series| (0..len).filter_map(|at| value(chart, *series, at)))
        .peekable();
    if values.peek().is_none() {
        return Some(ChartWord::Empty);
    }
    if chart.kind.is_round() {
        let parts = geometry::pie(&chart.series[0].values);
        return match parts {
            None => Some(ChartWord::PieBelowZero),
            Some(parts) if parts.is_empty() => Some(ChartWord::PieZero),
            Some(_) => None,
        };
    }
    None
}

/// Which series are drawn with a colour, and which without one.
pub fn series(chart: &Chart) -> (Vec<usize>, Vec<usize>) {
    let series = &chart.series;
    if chart.kind.has_one_series() {
        return ((0..series.len().min(1)).collect(), Vec::new());
    }
    // Those that somebody gave a look are never too small.
    let is_free = |at: &usize| {
        let look = &series[*at].look;
        look.color.is_none() && look.mark.is_none() && !look.is_right
    };
    let (free, mut kept): (Vec<_>, Vec<_>) = (0..series.len()).partition(is_free);
    let (own, rest) = geometry::by_size(free.iter().map(|at| &series[*at].values[..]));
    kept.extend(own.into_iter().map(|at| free[at]));
    kept.sort_unstable();
    (kept, rest.into_iter().map(|at| free[at]).collect())
}

/// What the colours mean, and what is not drawn.
pub fn legend(chart: &Chart, kept: &[usize], rest: &[usize], colors: &Colors) -> Vec<Key> {
    let word = chart.writer.word;
    let mut keys = Vec::new();
    if chart.kind == Kind::Waterfall {
        let falls = geometry::waterfall(&chart.series[0].values);
        for (change, name) in [
            (Change::Up, ChartWord::Up),
            (Change::Down, ChartWord::Down),
            (Change::Total, ChartWord::Total),
        ] {
            if falls.iter().flatten().any(|fall| fall.change == change) {
                keys.push(Key {
                    color: Some(colors.change(change)),
                    text: word(name),
                });
            }
        }
    }
    let has_none = matches!(chart.kind, Kind::Timeline | Kind::Number);
    if has_none || chart.look.legend == Some(Legend::None) {
        return Vec::new();
    }
    if chart.kind.has_one_series() {
        if chart.series.len() > 1 {
            keys.push(Key {
                color: None,
                text: word(ChartWord::Only(&chart.series[0].name)),
            });
        }
        return keys;
    }
    if chart.series.len() < 2 && chart.look.legend.is_none() {
        return keys;
    }
    keys.extend(kept.iter().enumerate().filter_map(|(at, series)| {
        let text = chart.series[*series].name.clone();
        let color = Some(color_of(chart, *series, at, colors)?);
        (!text.is_empty()).then_some(Key { color, text })
    }));
    if !rest.is_empty() {
        // Columns and bars would have no room for them.
        let is_drawn = !matches!(chart.kind, Kind::Column | Kind::Bar);
        keys.push(Key {
            color: is_drawn.then(|| colors.other()),
            text: word(match is_drawn {
                true => ChartWord::Others(rest.len()),
                false => ChartWord::NotDrawn(rest.len()),
            }),
        });
    }
    keys
}

pub fn percent(share: f64) -> String {
    let percent = share * 100.;
    match percent {
        ..0.05 => "< 0.1%".into(),
        _ => format!("{percent:.1}%"),
    }
}

pub fn slices(chart: &Chart, colors: &Colors) -> Vec<Slice> {
    let parts = geometry::pie(&chart.series[0].values).unwrap_or_default();
    let slice = |(at, part): (usize, Part)| {
        let (name, color) = match part.values[..] {
            [value] => {
                let own = color_at(chart, 0, value, colors);
                let name = label(chart, value).to_owned();
                (name, own.unwrap_or_else(|| colors.series(at)))
            }
            _ => {
                let others = ChartWord::Others(part.values.len());
                ((chart.writer.word)(others), colors.other())
            }
        };
        Slice {
            name,
            value: format(chart, 0, part.value),
            share: part.share,
            color,
            values: part.values,
        }
    };
    parts.into_iter().enumerate().map(slice).collect()
}

/// A text that ends with a sign where it has no more room.
fn cut(text: &str, size: f32, room: f32, measure: Measure) -> String {
    if room <= 0. || measure(text, size) <= room {
        return text.to_owned();
    }
    let ends: Vec<_> = text.char_indices().skip(1).map(|(at, _)| at).collect();
    let short = |count: usize| format!("{}…", &text[..ends[count]]);
    let fits = ends.partition_point(|end| measure(&format!("{}…", &text[..*end]), size) <= room);
    match fits.checked_sub(1) {
        Some(count) => short(count),
        None => "…".into(),
    }
}

/// What a chart is on paper, and where its numbers are.
#[derive(Debug, Default)]
pub struct Marks {
    pub marks: Vec<SheetMark>,
    pub spots: Vec<Spot>,
    /// How far the next ones stand from the corner.
    right: f32,
    down: f32,
}

impl Marks {
    fn fill(&mut self, rect: Rect, radius: f32, color: Color) {
        let round = (radius > 0.).then_some(radius);
        let shape = match round {
            Some(_) => Shape::Rounded,
            None => Shape::Rectangle,
        };
        let outline = shape.outline(rect.width, rect.height, round);
        self.outline((rect.left, rect.top), outline, color, 1.);
    }

    fn outline(&mut self, at: (f32, f32), outline: Outline, color: Color, opacity: f32) {
        self.marks.push(SheetMark::Fill {
            at: (at.0 + self.right, at.1 + self.down),
            outline,
            color,
            opacity,
        });
    }

    fn line(&mut self, points: impl IntoIterator<Item = (f32, f32)>, thickness: f32, color: Color) {
        let (right, down) = (self.right, self.down);
        let points = points.into_iter();
        self.marks.push(SheetMark::Line {
            points: points.map(|(x, y)| (x + right, y + down)).collect(),
            color,
            thickness,
        });
    }

    fn text(&mut self, text: Text) {
        self.marks.push(SheetMark::Text {
            text: text.text,
            at: (text.at.0 + self.right, text.at.1 + self.down),
            size: text.size,
            bold: text.bold,
            color: text.color,
            align: text.align,
        });
    }

    fn spot(&mut self, spot: Spot) {
        let rect = Rect {
            left: spot.rect.left + self.right,
            top: spot.rect.top + self.down,
            ..spot.rect
        };
        self.spots.push(Spot { rect, ..spot });
    }
}

/// Everything that a chart of this size shows.
pub fn marks(
    chart: &Chart,
    size: (f32, f32),
    zoom: f32,
    colors: Colors,
    measure: Measure,
) -> Marks {
    let z = |size: f32| size * zoom;
    let word = chart.writer.word;
    let (kept, rest) = series(chart);
    let mut marks = Marks::default();
    if let Some(title) = &chart.title {
        marks.text(Text {
            text: cut(title, z(13.), size.0, measure),
            at: (0., z(2.)),
            size: z(13.),
            bold: true,
            color: colors.ink,
            align: SheetAlign::Left,
        });
        marks.down += z(TITLE);
    }
    let muted = |text: String, at: (f32, f32), size: f32, align: SheetAlign| Text {
        text,
        at,
        size,
        bold: false,
        color: colors.muted,
        align,
    };
    if let Some(problem) = problem(chart, &kept, size, zoom) {
        let at = (size.0 / 2., (size.1 / 2. - marks.down).max(0.));
        marks.text(muted(word(problem), at, z(12.), SheetAlign::Center));
        return marks;
    }
    if chart.kind == Kind::Number {
        let room = (size.0, size.1 - marks.down);
        for text in big(chart, room, zoom, &colors, measure).texts() {
            marks.text(text);
        }
        return marks;
    }
    let keys = legend(chart, &kept, &rest, &colors);
    let side = chart.look.legend.unwrap_or(Legend::Top);
    let mut room = (size.0, (size.1 - marks.down).max(1.));
    let top = marks.down;
    let mut left = 0.;
    // Each with its place among the others.
    let mut places = Vec::new();
    let (mut x, mut y) = (0., 0.);
    if matches!(side, Legend::Right | Legend::Left) && !keys.is_empty() {
        let widths = keys.iter().map(|key| measure(&key.text, z(11.5)));
        let widest = (widths.fold(0., f32::max) + z(15.)).min(size.0 * 0.4);
        room.0 = (size.0 - widest - z(16.)).max(1.);
        if side == Legend::Left {
            left = size.0 - room.0;
        } else {
            x = size.0 - widest;
        }
        y = ((room.1 - z(18.) * keys.len() as f32) / 2.).max(0.);
        for key in keys {
            let text = cut(&key.text, z(11.5), widest - z(15.), measure);
            places.push((key.color, text, (x, y)));
            y += z(18.);
        }
    } else {
        for key in keys {
            let text = cut(&key.text, z(11.5), size.0 - z(15.), measure);
            let width = measure(&text, z(11.5));
            let mark = if key.color.is_some() { z(15.) } else { 0. };
            if x > 0. && x + mark + width > size.0 {
                (x, y) = (0., y + z(18.));
            }
            places.push((key.color, text, (x, y)));
            x += mark + width + z(14.);
        }
        if !places.is_empty() {
            let height = y + z(KEYS);
            room.1 = (room.1 - height).max(1.);
            match side {
                Legend::Bottom => {
                    let down = room.1 + z(KEYS - 18.);
                    for (_, _, at) in &mut places {
                        at.1 += down;
                    }
                }
                _ => marks.down += height,
            }
        }
    }
    let below = std::mem::replace(&mut marks.down, top);
    for (color, text, (x, y)) in places {
        let mark = if color.is_some() { z(15.) } else { 0. };
        if let Some(color) = color {
            let square = Rect {
                left: x,
                top: y + z(3.),
                width: z(9.),
                height: z(9.),
            };
            marks.fill(square, z(2.), color);
        }
        marks.text(muted(
            text,
            (x + mark, y + z(2.)),
            z(11.5),
            SheetAlign::Left,
        ));
    }
    marks.down = below;
    marks.right = left;
    if chart.kind.is_round() {
        pie(&mut marks, chart, room, zoom, &colors, measure);
        return marks;
    }
    let drawing = Drawing {
        chart,
        kept,
        rest,
        zoom,
        colors,
    };
    plot(&mut marks, &drawing, room, measure);
    marks
}

fn plot(marks: &mut Marks, drawing: &Drawing, room: (f32, f32), measure: Measure) {
    let scene = drawing.scene(room, measure);
    let colors = drawing.colors;
    let plot = scene.frame.plot();
    let across = |at: f32| match scene.frame.is_sideways {
        true => [(at, plot.top), (at, plot.top + plot.height)],
        false => [(plot.left, at), (plot.left + plot.width, at)],
    };
    for at in &scene.grid {
        marks.line(across(*at), 0.75, colors.on_paper(colors.border, 0.6));
    }
    for clear in &scene.clear {
        marks.fill(*clear, 0., colors.paper);
    }
    for area in &scene.areas {
        let [first, rest @ ..] = &area.around[..] else {
            continue;
        };
        let outline = Outline {
            start: *first,
            steps: rest.iter().copied().map(Step::Line).collect(),
            is_open: false,
        };
        marks.outline((0., 0.), outline, area.color, area.opacity);
    }
    for block in &scene.blocks {
        marks.fill(block.rect, 0., block.color);
    }
    for link in &scene.links {
        marks.fill(*link, 0., colors.on_paper(colors.muted, 0.7));
    }
    if let Some(at) = scene.zero {
        marks.line(across(at), 1., colors.on_paper(colors.muted, 0.6));
    }
    for line in &scene.lines {
        for part in &line.parts {
            marks.line(part.iter().copied(), line.width, line.color);
        }
    }
    for point in &scene.points {
        let half = point.size / 2.;
        let corner = (point.at.0 - half, point.at.1 - half);
        let outline = Shape::Oval.outline(point.size, point.size, None);
        marks.outline(corner, outline, point.color, 1.);
    }
    for text in scene.texts {
        marks.text(text);
    }
    for spot in scene.spots {
        marks.spot(spot);
    }
}

/// The pie, with its list at its right.
/// How the parts of a pie are listed, so that their names can be read.
#[derive(Clone, Copy, Debug)]
pub struct PieList {
    /// Below the pie, and not beside it.
    pub is_below: bool,
    pub has_values: bool,
    /// What each is of the whole, which the pie says too.
    pub has_shares: bool,
    pub width: f32,
    /// How wide the pie is.
    pub across: f32,
}

/// Whether a pie has its shares on it.
pub fn has_shares(chart: &Chart) -> bool {
    chart.series[0].look.numbers != Some(false)
}

const NEAR_LIST: f32 = 32.;
const BELOW_PIE: f32 = 12.;
const SHARES: f32 = 60.;

/// Without room for everything the shares go first, and then the numbers. A pie can have none.
pub fn pie_list(
    chart: &Chart,
    slices: &[Slice],
    room: (f32, f32),
    zoom: f32,
    measure: Measure,
) -> Option<PieList> {
    if chart.look.legend == Some(Legend::None) {
        return None;
    }
    let z = |size: f32| size * zoom;
    let (width, height) = room;
    let total = (chart.writer.word)(ChartWord::Total);
    let names = slices.iter().map(|slice| &slice.name).chain([&total]);
    let names = names.map(|name| measure(name, z(12.))).fold(0., f32::max);
    let names = z(19.) + names.min(z(180.));
    let values = slices.iter().map(|slice| measure(&slice.value, z(12.)));
    let values = values.fold(0., f32::max) * 1.2 + z(16.);
    let lines = slices.len() + usize::from(slices.len() > 1);
    let of_lines = lines as f32 * z(20.) + z(BELOW_PIE);
    let is_below = height > width && height - of_lines > width * 0.4;
    let across = match is_below {
        true => (width * 0.8).min(height - of_lines),
        false => (width * 0.42).min(height - z(8.)),
    };
    let across = across.min(z(280.)).max(1.);
    let list = match is_below {
        true => width,
        false => width - across - z(NEAR_LIST),
    };
    let has_values = names + values <= list;
    Some(PieList {
        is_below,
        has_values,
        has_shares: has_values && names + values + z(SHARES) <= list,
        width: list.min(z(260.)).max(1.),
        across,
    })
}

/// How wide a pie without a list is.
pub fn whole_pie((width, height): (f32, f32), zoom: f32) -> f32 {
    width.min(height - 8. * zoom).max(1.)
}

fn pie(
    marks: &mut Marks,
    chart: &Chart,
    room: (f32, f32),
    zoom: f32,
    colors: &Colors,
    measure: Measure,
) {
    let z = |size: f32| size * zoom;
    let slices = slices(chart, colors);
    let (width, height) = room;
    let list = pie_list(chart, &slices, room, zoom, measure);
    let radius = match &list {
        Some(list) => list.across,
        None => whole_pie(room, zoom),
    } / 2.;
    let inner = if chart.kind == Kind::Doughnut {
        radius * HOLE
    } else {
        0.
    };
    let beside = |list: &PieList| list.across + z(NEAR_LIST) + list.width;
    let center = match &list {
        None => (width / 2., height / 2.),
        Some(list) if list.is_below => (width / 2., radius),
        Some(list) => ((width - beside(list)).max(0.) / 2. + radius, height / 2.),
    };
    let at = |turn: f64, radius: f32| {
        let angle = turn * std::f64::consts::TAU;
        let (x, y) = (angle.sin() as f32, -angle.cos() as f32);
        (center.0 + x * radius, center.1 + y * radius)
    };
    let has_shares = has_shares(chart);
    let mut turn = 0.;
    let count = slices.len();
    for slice in &slices {
        let end = turn + slice.share;
        // Many short lines are as round as one can see.
        let steps = (slice.share * 180.).ceil().max(2.) as usize;
        let edge = |radius: f32| {
            (0..=steps).map(move |step| {
                let part = step as f64 / steps as f64;
                Step::Line(at(turn + (end - turn) * part, radius))
            })
        };
        let mut around: Vec<_> = edge(radius).collect();
        if inner > 0. {
            around.extend(edge(inner).rev());
        }
        let outline = Outline {
            start: if inner > 0. { at(turn, inner) } else { center },
            steps: around,
            is_open: false,
        };
        marks.outline((0., 0.), outline, slice.color, 1.);
        let label = if inner > 0. { (1. + HOLE) / 2. } else { 0.68 };
        let (x, y) = at((turn + end) / 2., radius * label);
        if slice.share >= LARGE && has_shares {
            marks.text(Text {
                text: format!("{:.0}%", slice.share * 100.),
                at: (x, y - z(5.5)),
                size: z(11.),
                bold: false,
                color: text_on(slice.color),
                align: SheetAlign::Center,
            });
        }
        let half = z(11.);
        for value in &slice.values {
            marks.spot(Spot {
                at: *value,
                series: 0,
                rect: Rect {
                    left: x - half,
                    top: y - half,
                    width: 2. * half,
                    height: 2. * half,
                },
            });
        }
        turn = end;
    }
    if count > 1 {
        let mut turn = 0.;
        for slice in &slices {
            marks.line([at(turn, inner), at(turn, radius)], z(1.5), colors.paper);
            turn += slice.share;
        }
    }
    let Some(list) = list else {
        return;
    };
    let lines = count + usize::from(count > 1);
    let top = match list.is_below {
        true => list.across + z(BELOW_PIE),
        false => 0.,
    };
    let row = ((height - top) / lines as f32).min(z(20.));
    let size = z(12.).min(row);
    let x = match list.is_below {
        true => (width - list.width) / 2.,
        false => center.0 + radius + z(NEAR_LIST),
    };
    let right = x + list.width;
    let of_shares = if list.has_shares { z(SHARES) } else { 0. };
    let mut y = match list.is_below {
        true => top,
        false => (height - row * lines as f32) / 2.,
    };
    let say = |marks: &mut Marks, text: String, at: (f32, f32), color, align, bold| {
        marks.text(Text {
            text,
            at,
            size,
            bold,
            color,
            align,
        });
    };
    use SheetAlign::{Left, Right};
    let widest = slices.iter().map(|slice| measure(&slice.value, size));
    let widest = widest.fold(0., f32::max);
    for slice in slices {
        let square = Rect {
            left: x,
            top: y + (row - z(9.)) / 2.,
            width: z(9.),
            height: z(9.),
        };
        marks.fill(square, z(2.), slice.color);
        let text = y + (row - size) / 2.;
        let of_value = if list.has_values { widest + z(12.) } else { 0. };
        let for_name = list.width - z(17.) - of_shares - of_value;
        let name = cut(&slice.name, size, for_name, measure);
        say(marks, name, (x + z(17.), text), colors.ink, Left, false);
        if list.has_values {
            let value = (right - of_shares, text);
            say(marks, slice.value, value, colors.ink, Right, false);
        }
        if list.has_shares {
            let share = percent(slice.share);
            say(marks, share, (right, text), colors.muted, Right, false);
        }
        y += row;
    }
    if count > 1 && list.has_values {
        let values = chart.series[0].values.iter().copied();
        let whole: f64 = values.filter_map(geometry::number).sum();
        marks.line([(x, y), (right, y)], 1., colors.border);
        let text = y + (row - size) / 2.;
        let name = (chart.writer.word)(ChartWord::Total);
        say(marks, name, (x + z(17.), text), colors.ink, Left, true);
        let whole = format(chart, 0, whole);
        let at = (right - of_shares, text);
        say(marks, whole, at, colors.ink, Right, true);
    }
}
