//! Reads a chart: what it draws, from which cells, and how it looks where that says something.

use folio_format::{
    AxisLook, CellLine, ChartKind, ChartLook, Legend, LineStyle, Pattern, SeriesLook, SeriesMark,
    TextColor, Weight,
};
use roxmltree::{Document, Node};

use crate::{CHART, DRAWING, Theme};

/// A text, or the cells that have it.
#[derive(Clone, Debug, PartialEq)]
pub enum Name {
    Text(String),
    From(String),
}

/// Cells are in the words of a formula there, such as `Sheet1!$B$4:$B$15`.
#[derive(Clone, Debug, Default)]
pub struct ReadSeries {
    pub name: Option<Name>,
    pub labels: Option<String>,
    pub values: Option<String>,
    /// What the file says that the cells had, for one whose cells cannot be read.
    pub kept: Vec<Option<f64>>,
    pub look: SeriesLook,
}

pub struct Found {
    /// What is behind it: `Some(None)` for nothing.
    pub fill: Option<Option<[u8; 3]>>,
    pub has_border: bool,
    pub kind: ChartKind,
    pub title: Option<Name>,
    pub look: ChartLook,
    pub series: Vec<ReadSeries>,
    /// It is drawn as the nearest kind that we have.
    pub is_other: bool,
}

/// The first below, whatever its prefix.
fn child<'a, 'd>(node: Node<'a, 'd>, name: &str) -> Option<Node<'a, 'd>> {
    let mut children = node.children();
    children.find(|node| node.is_element() && node.tag_name().name() == name)
}

fn below<'a, 'd>(node: Node<'a, 'd>, path: &[&str]) -> Option<Node<'a, 'd>> {
    path.iter().try_fold(node, |node, name| child(node, name))
}

fn value<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    child(node, name)?.attribute("val")
}

/// A switch, which is on where it says nothing.
fn is_on(node: Node, name: &str) -> bool {
    child(node, name).is_some_and(|node| !matches!(node.attribute("val"), Some("0" | "false")))
}

fn name_of<'a>(node: Node<'a, '_>) -> (&'a str, &'a str) {
    let name = node.tag_name();
    (name.namespace().unwrap_or_default(), name.name())
}

fn text_of(node: Node) -> String {
    let texts = node.descendants().filter(|node| {
        ["t", "br", "p"]
            .map(|name| (DRAWING, name))
            .contains(&name_of(*node))
    });
    let texts = texts.map(|node| match node.tag_name().name() {
        "t" => node.text().unwrap_or_default(),
        _ => " ",
    });
    texts
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The words of a title or a series.
fn name(tx: Node) -> Option<Name> {
    if let Some(from) = below(tx, &["strRef", "f"]).and_then(|from| from.text()) {
        return Some(Name::From(from.trim().into()));
    }
    let text = match child(tx, "v") {
        Some(value) => value.text().unwrap_or_default().trim().to_owned(),
        None => text_of(tx),
    };
    (!text.is_empty()).then_some(Name::Text(text))
}

fn fill<'a, 'd>(of: Option<Node<'a, 'd>>) -> Option<Node<'a, 'd>> {
    child(of?, "solidFill")
}

/// The cells of `c:cat`, `c:val` and their like, and what they had.
fn source(of: Node) -> (Option<String>, Vec<Option<f64>>, String) {
    let Some(holder) = of.first_element_child() else {
        return Default::default();
    };
    let from = child(holder, "f").and_then(|from| from.text());
    let cache = child(holder, "numCache").or_else(|| child(holder, "strCache"));
    let cache = cache.unwrap_or(holder);
    let count = value(cache, "ptCount").and_then(|count| count.parse().ok());
    let mut kept = vec![None; count.unwrap_or(0_usize).min(100_000)];
    for point in cache
        .children()
        .filter(|node| node.tag_name().name() == "pt")
    {
        let at = point
            .attribute("idx")
            .and_then(|at| at.parse::<usize>().ok());
        let number = child(point, "v").and_then(|value| value.text()?.trim().parse().ok());
        if let Some(place) = at.and_then(|at| kept.get_mut(at)) {
            *place = number;
        }
    }
    let format = child(cache, "formatCode").and_then(|format| format.text());
    (
        from.map(|from| from.trim().to_owned()),
        kept,
        format.unwrap_or_default().into(),
    )
}

/// What draws some of the series in the same way.
struct Group<'a, 'd> {
    node: Node<'a, 'd>,
    kind: ChartKind,
    /// The axis of its labels, and that of its values.
    axes: Vec<&'a str>,
    is_other: bool,
}

fn group<'a, 'd>(node: Node<'a, 'd>) -> Option<Group<'a, 'd>> {
    let grouping = value(node, "grouping");
    let is = |name| grouping == Some(name);
    let is_sideways = value(node, "barDir") == Some("bar");
    let mut is_other = false;
    let kind = match node.tag_name().name() {
        "barChart" | "bar3DChart" => match (is_sideways, is("stacked"), is("percentStacked")) {
            (false, true, _) => ChartKind::Stacked,
            (false, _, true) => ChartKind::Shares,
            (false, ..) => ChartKind::Column,
            (true, true, _) => ChartKind::StackedBar,
            (true, _, true) => ChartKind::SharesBar,
            (true, ..) => ChartKind::Bar,
        },
        "lineChart" | "line3DChart" => {
            is_other = is("stacked") || is("percentStacked");
            ChartKind::Line
        }
        "areaChart" | "area3DChart" => {
            is_other = is("percentStacked");
            match is("stacked") || is_other {
                true => ChartKind::StackedArea,
                false => ChartKind::Area,
            }
        }
        "pieChart" | "pie3DChart" => ChartKind::Pie,
        "ofPieChart" => {
            is_other = true;
            ChartKind::Pie
        }
        "doughnutChart" => ChartKind::Doughnut,
        "scatterChart" => ChartKind::Scatter,
        "bubbleChart" => {
            is_other = true;
            ChartKind::Scatter
        }
        "stockChart" | "radarChart" => {
            is_other = true;
            ChartKind::Line
        }
        "surfaceChart" | "surface3DChart" => {
            is_other = true;
            ChartKind::Area
        }
        _ => return None,
    };
    let axes = node
        .children()
        .filter(|node| node.tag_name().name() == "axId");
    Some(Group {
        node,
        kind,
        axes: axes.filter_map(|axis| axis.attribute("val")).collect(),
        is_other,
    })
}

pub fn read(xml: &str, theme: &Theme) -> Option<Found> {
    let document = Document::parse(xml).ok()?;
    let space = document.root_element();
    let chart = space
        .children()
        .find(|node| node.has_tag_name((CHART, "chart")))?;
    let area = child(chart, "plotArea")?;
    let groups: Vec<_> = area.children().filter_map(group).collect();
    // Columns are below lines, and say more of what it is.
    let order = |group: &&Group| match group.kind.mark() {
        SeriesMark::Column => 0,
        SeriesMark::Area => 1,
        SeriesMark::Line => 2,
    };
    let kind = groups.iter().min_by_key(order)?.kind;
    let axes: Vec<_> = area
        .children()
        .filter(|node| ["valAx", "catAx", "dateAx", "serAx"].contains(&node.tag_name().name()))
        .collect();
    let axis = |id: Option<&&str>| {
        let mut axes = axes.iter().copied();
        axes.find(|axis| value(*axis, "axId") == id.copied())
    };
    // The values that stand on the left: those whose axis says so, or the first ones.
    let place = |group: &Group| axis(group.axes.get(1)).and_then(|axis| value(axis, "axPos"));
    let left = groups.iter().position(|group| place(group) != Some("r"));
    let left = groups[left.unwrap_or(0)].axes.get(1).copied();
    let is_right = |group: &Group| kind.mixes() && group.axes.get(1).copied() != left;

    let mut series = Vec::new();
    let mut is_other = groups.iter().any(|group| group.is_other);
    let mut formats: [Option<String>; 2] = [None, None];
    for group in &groups {
        let mixes = kind.mixes() && group.kind.mixes();
        is_other |= !mixes && group.kind != kind;
        let all = group
            .node
            .children()
            .filter(|node| node.tag_name().name() == "ser");
        for node in all {
            let order = value(node, "order").and_then(|order| order.parse().ok());
            let (mut one, format) = one_series(node, group, kind, theme);
            one.look.is_right = is_right(group);
            let side = usize::from(one.look.is_right);
            formats[side].get_or_insert(format);
            series.push((order.unwrap_or(series.len()), one));
        }
    }
    series.sort_by_key(|(order, _)| *order);
    let mut series: Vec<_> = series.into_iter().map(|(_, one)| one).collect();
    numbers_that_say_something(kind, &mut series);

    let mut look = ChartLook::default();
    let first = groups.iter().find(|group| !is_right(group));
    if let Some(group) = first.filter(|_| !kind.is_round()) {
        let usual = if kind.is_shares() { "0%" } else { "" };
        look.y = axis_look(axis(group.axes.get(1)), formats[0].as_deref(), usual);
        look.x = axis_look(axis(group.axes.first()), None, "");
        if kind != ChartKind::Scatter {
            (look.x.least, look.x.most, look.x.format) = (None, None, None);
        }
        is_other |= is_log(axis(group.axes.get(1)));
    }
    if let Some(group) = groups.iter().find(|group| is_right(group)) {
        look.right = axis_look(axis(group.axes.get(1)), formats[1].as_deref(), "");
        is_other |= is_log(axis(group.axes.get(1)));
    }
    look.legend = legend(chart, kind, series.len());
    let title = match child(chart, "title") {
        Some(title) if !is_on(chart, "autoTitleDeleted") => match child(title, "tx") {
            Some(words) => name(words),
            // The one that a chart of one series has by itself.
            None if series.len() == 1 => series[0].name.clone(),
            None => None,
        },
        _ => None,
    };
    let shape = child(space, "spPr");
    let ground = fill(shape).and_then(|fill| theme.color(fill));
    let has_no = |of: Option<Node>| of.is_some_and(|of| child(of, "noFill").is_some());
    Some(Found {
        fill: match has_no(shape) {
            true => Some(None),
            false => ground.filter(|color| *color != [255; 3]).map(Some),
        },
        has_border: !has_no(shape.and_then(|shape| child(shape, "ln"))),
        kind,
        title,
        look,
        series,
        is_other,
    })
}

fn is_log(axis: Option<Node>) -> bool {
    axis.is_some_and(|axis| below(axis, &["scaling", "logBase"]).is_some())
}

/// Ours are on top where there are several series.
fn legend(chart: Node, kind: ChartKind, count: usize) -> Option<Legend> {
    let side = match child(chart, "legend") {
        None => Legend::None,
        Some(legend) => match value(legend, "legendPos") {
            Some("t") => Legend::Top,
            Some("b") => Legend::Bottom,
            Some("l") => Legend::Left,
            _ => Legend::Right,
        },
    };
    if kind.is_round() {
        // Its parts are listed beside it.
        return (side == Legend::None).then_some(side);
    }
    let usual = match count > 1 {
        true => Legend::Top,
        false => Legend::None,
    };
    (side != usual).then_some(side)
}

/// `usual` is the format that the axis has if it says nothing.
fn axis_look(axis: Option<Node>, of_values: Option<&str>, usual: &str) -> AxisLook {
    let Some(axis) = axis else {
        return AxisLook::default();
    };
    let end = |name| {
        let end = below(axis, &["scaling", name])?.attribute("val")?;
        let end = end.parse().ok().filter(|end: &f64| end.is_finite())?;
        // Without what is only there because it was calculated.
        format!("{end:.14e}").parse().ok()
    };
    let title = child(axis, "title").and_then(|title| child(title, "tx"));
    let format = child(axis, "numFmt")
        .filter(|format| !matches!(format.attribute("sourceLinked"), Some("1" | "true")));
    let format = format.and_then(|format| format.attribute("formatCode"));
    let format = format.filter(|format| {
        *format != usual && Some(*format) != of_values && !format.eq_ignore_ascii_case("general")
    });
    let (least, most) = (end("min"), end("max"));
    let is_right = least.zip(most).is_none_or(|(least, most)| least < most);
    AxisLook {
        title: title.map(text_of).filter(|title| !title.is_empty()),
        least: least.filter(|_| is_right),
        most: most.filter(|_| is_right),
        format: format.map(Into::into),
    }
}

/// Where it writes numbers and we would not, or the other way round.
fn numbers_that_say_something(kind: ChartKind, series: &mut [ReadSeries]) {
    let is_alone = matches!(kind, ChartKind::Column | ChartKind::Bar) && series.len() == 1;
    let by_itself = is_alone || kind.is_round();
    for one in series {
        if one.look.numbers == Some(by_itself) {
            one.look.numbers = None;
        }
    }
}

fn one_series(node: Node, group: &Group, kind: ChartKind, theme: &Theme) -> (ReadSeries, String) {
    let is_scatter = group.kind == ChartKind::Scatter;
    let mark = group.kind.mark();
    let place = value(node, "idx")
        .and_then(|at| at.parse().ok())
        .unwrap_or(0_usize);
    let of = |name| child(node, name).map(source).unwrap_or_default();
    let (labels, ..) = of(if is_scatter { "xVal" } else { "cat" });
    let (values, kept, format) = of(if is_scatter { "yVal" } else { "val" });
    let shape = child(node, "spPr");
    let line = shape.and_then(|shape| child(shape, "ln"));
    let has_no_line = line.is_some_and(|line| child(line, "noFill").is_some());
    let color = |fill: Option<Node>, at: usize| {
        let fill = fill?;
        if theme.is_ours(fill, at) {
            return None;
        }
        theme.color(fill).map(TextColor::from_rgb)
    };
    // One that says nothing has the accent of the file, which is ours unless somebody chose it.
    let accent = || {
        let own = (!theme.is_usual()).then(|| theme.accent(place));
        own.map(TextColor::from_rgb)
    };
    let mut look = SeriesLook {
        mark: Some(mark).filter(|mark| *mark != kind.mark() && kind.mixes()),
        ..Default::default()
    };
    if group.kind.is_round() {
        look.colors = points_of(node, theme, kind);
    } else if mark == SeriesMark::Line {
        let marker = child(node, "marker");
        let symbol = marker.and_then(|marker| value(marker, "symbol"));
        let shows_points = symbol != Some("none")
            && (is_scatter || symbol.is_some() || is_on(group.node, "marker"));
        look.points = Some(shows_points).filter(|shows| *shows != is_scatter);
        look.is_joined = is_scatter && !has_no_line;
        look.is_smooth = is_on(node, "smooth") && (!is_scatter || look.is_joined);
        let of_marker = || {
            let shape = marker.and_then(|marker| child(marker, "spPr"));
            fill(shape).or_else(|| fill(shape.and_then(|shape| child(shape, "ln"))))
        };
        let own = match has_no_line {
            true => of_marker(),
            false => fill(line).or_else(of_marker),
        };
        look.color = own
            .map_or_else(accent, |own| color(Some(own), place))
            .map(Some);
        if has_no_line && !is_scatter {
            look.line = Some(None);
            // Without a line and its points nothing is seen.
            if !shows_points {
                (look.line, look.color) = (None, Some(None));
            }
        } else if !has_no_line {
            look.line = line.and_then(|line| line_style(line, 2.25)).map(Some);
        }
    } else {
        let is_unseen = shape.is_some_and(|shape| child(shape, "noFill").is_some());
        let gradient = || {
            let fill = below(shape?, &["gradFill", "gsLst"])?;
            fill.first_element_child()
        };
        look.color = match is_unseen {
            true => Some(None),
            false => {
                let own = fill(shape).or_else(gradient);
                own.map_or_else(accent, |own| color(Some(own), place))
                    .map(Some)
            }
        };
        if mark == SeriesMark::Column {
            look.colors = points_of(node, theme, kind);
        }
        if !has_no_line && let Some(edge) = fill(line) {
            let style = line.and_then(|line| line_style(line, 0.75));
            let style = style.map_or(LineStyle::THIN, |line| line.style);
            let own = theme.color(edge).map(TextColor::from_rgb);
            // One in its own colour, or in that of the paper, says nothing.
            let body = fill(shape).and_then(|fill| theme.color(fill));
            let body = body.map(TextColor::from_rgb);
            let is_seen = own != body && own != Some(TextColor::from_rgb([255; 3]));
            look.line = is_seen.then_some(Some(CellLine { style, color: own }));
        }
    }
    let trend = child(node, "trendline");
    look.has_trend = trend.is_some();
    let writes = |of: Node| {
        let labels = child(of, "dLbls").filter(|labels| !is_on(*labels, "delete"));
        labels.map(|labels| {
            let has_shares = group.kind.is_round() && is_on(labels, "showPercent");
            has_shares || is_on(labels, "showVal")
        })
    };
    look.numbers = Some(writes(node).or_else(|| writes(group.node)).unwrap_or(false));
    let one = ReadSeries {
        name: child(node, "tx").and_then(name),
        labels,
        values,
        kept,
        look,
    };
    (one, format)
}

/// Another line than the usual one, without its colour.
fn line_style(line: Node, usual: f32) -> Option<CellLine> {
    let width = line
        .attribute("w")
        .and_then(|width| width.parse::<f32>().ok());
    let width = width.map_or(usual, |width| width / 12_700.);
    let pattern = match value(line, "prstDash") {
        Some("sysDot" | "dot" | "sysDashDotDot") => Pattern::Dotted,
        Some("solid") | None => Pattern::Solid,
        Some(_) => Pattern::Dashed,
    };
    if pattern == Pattern::Solid && (width - usual).abs() < 0.5 {
        return None;
    }
    let style = LineStyle {
        weight: Weight::new(width.clamp(0.25, 50.))?,
        pattern,
    };
    Some(CellLine { style, color: None })
}

/// The colours that somebody gave to some of the values.
fn points_of(node: Node, theme: &Theme, kind: ChartKind) -> Vec<Option<TextColor>> {
    let mut colors = Vec::new();
    for point in node
        .children()
        .filter(|node| node.tag_name().name() == "dPt")
    {
        let at = value(point, "idx").and_then(|at| at.parse::<usize>().ok());
        let Some(at) = at.filter(|at| *at < 1000) else {
            continue;
        };
        let Some(fill) = below(point, &["spPr", "solidFill"]) else {
            continue;
        };
        // Each part of a pie has the next accent by itself.
        if kind.is_round() && theme.is_ours(fill, at) {
            continue;
        }
        if colors.len() <= at {
            colors.resize(at + 1, None);
        }
        colors[at] = theme.color(fill).map(TextColor::from_rgb);
    }
    if colors.iter().all(Option::is_none) {
        colors.clear();
    }
    colors
}
