//! Paints what has an axis: lines, areas, columns, bars, points and waterfalls, and says what is under the
//! pointer.
use std::rc::Rc;

use folio_format::{Chart, ChartKind as Kind, ChartWord, SeriesMark};
use folio_print::{
    SheetAlign,
    chart::{
        self as places, Colors, Drawing, Scene, color_at, color_of, format,
        geometry::{self, Change},
        label, len, mark_of, value,
    },
};
use gpui_kit::{
    component::plot::{
        Curve, Grid, PathCaches, Plot, PlotLabel, TooltipState,
        label::Text,
        shape::Line,
        tooltip::{CrossLine, Dot, Tooltip},
    },
    prelude::*,
    *,
};
use shell::{metrics, palette::Palette};

use super::{as_wide, colors, hsla, on_screen, spoken};
use crate::l10n::tr;

pub(super) struct Plotted {
    chart: Rc<Chart>,
    zoom: f32,
    p: Palette,
    colors: Colors,
    scene: Scene,
}

impl Plotted {
    pub fn new(chart: Rc<Chart>, zoom: f32, p: Palette) -> Self {
        Self {
            chart,
            zoom,
            p,
            colors: colors(p),
            scene: Scene::default(),
        }
    }

    fn drawing(&self) -> Drawing<'_> {
        let (kept, rest) = places::series(&self.chart);
        Drawing {
            chart: &self.chart,
            kept,
            rest,
            zoom: self.zoom,
            colors: self.colors,
        }
    }

    fn rows(&self, at: usize) -> Vec<Row> {
        let (chart, colors) = (&*self.chart, self.colors);
        let drawing = self.drawing();
        let word = |word| SharedString::from((chart.writer.word)(word));
        let write = |series: usize, value: Option<f64>| match value {
            Some(value) => format(chart, series, value).into(),
            None => "–".into(),
        };
        if chart.kind == Kind::Waterfall {
            let falls = geometry::waterfall(&chart.series[0].values);
            let Some(Some(fall)) = falls.get(at) else {
                return Vec::new();
            };
            let name = match fall.change {
                Change::Up => word(ChartWord::Up),
                Change::Down => word(ChartWord::Down),
                Change::Total => word(ChartWord::Total),
            };
            let mut rows = vec![Row {
                color: Some(hsla(colors.change(fall.change))),
                name,
                value: write(0, value(chart, 0, at)),
            }];
            if fall.change != Change::Total {
                rows.push(Row {
                    color: None,
                    name: tr("chart-so-far"),
                    value: write(0, Some(fall.to)),
                });
            }
            return rows;
        }
        let color = |series: usize, place: usize, at: usize| {
            let own = color_at(chart, series, at, &colors);
            own.or_else(|| color_of(chart, series, place, &colors))
                .map(hsla)
        };
        if chart.kind == Kind::Timeline {
            let own = color_at(chart, 0, at, &colors);
            let color = own.or_else(|| color_of(chart, 0, 0, &colors)).map(hsla);
            let dates = chart.series.iter().enumerate().take(2);
            let dates = dates.filter_map(|(series, own)| {
                Some(Row {
                    color: color.filter(|_| series == 0),
                    name: own.name.clone().into(),
                    value: write(series, Some(value(chart, series, at)?)),
                })
            });
            return dates.collect();
        }
        if chart.kind == Kind::Scatter {
            let Some((series, at)) = self.point(at) else {
                return Vec::new();
            };
            let place = drawing.kept.iter().position(|kept| *kept == series);
            let own = &chart.series[series];
            let axis = |axis: &folio_format::AxisLook, usual: &str| {
                axis.title.clone().unwrap_or_else(|| usual.into()).into()
            };
            let across = own.across.get(at).copied().flatten();
            return vec![
                Row {
                    color: color(series, place.unwrap_or_default(), at),
                    name: axis(&chart.look.y, "y"),
                    value: write(series, value(chart, series, at)),
                },
                Row {
                    color: None,
                    name: axis(&chart.look.x, "x"),
                    value: match across {
                        Some(across) => chart.writer.write(across, &own.across_format).into(),
                        None => (at + 1).to_string().into(),
                    },
                },
            ];
        }
        let kept = drawing.kept.iter().enumerate();
        let kept = kept.map(|(place, series)| Row {
            color: color(*series, place, at),
            name: chart.series[*series].name.clone().into(),
            value: write(*series, value(chart, *series, at)),
        });
        let mut rows: Vec<_> = kept.collect();
        if chart.kind.is_stacked() && chart.series.len() > 1 {
            if !drawing.rest.is_empty() {
                rows.push(Row {
                    color: Some(hsla(colors.other())),
                    name: word(ChartWord::Others(drawing.rest.len())),
                    value: write(drawing.kept[0], drawing.other(at)),
                });
            }
            rows.push(Row {
                color: None,
                name: word(ChartWord::Total),
                value: write(drawing.kept[0], drawing.total(at)),
            });
        }
        rows
    }
}

impl Plotted {
    /// The series and the number of a point, counted through all of them.
    fn point(&self, at: usize) -> Option<(usize, usize)> {
        self.points().nth(at).map(|(of, _)| of)
    }

    /// The points of a scatter where they are drawn.
    fn points(&self) -> impl Iterator<Item = ((usize, usize), (f32, f32))> {
        self.scene.lines.iter().flat_map(|line| {
            let points = line.points.iter().enumerate();
            points.filter_map(|(at, point)| Some(((line.series, at), (*point)?)))
        })
    }

    /// Whether everything in it goes along with the labels as a line does.
    fn is_line(&self) -> bool {
        let kept = self.drawing().kept;
        let mut marks = kept.iter().map(|series| mark_of(&self.chart, *series));
        marks.all(|mark| mark != SeriesMark::Column)
    }
}

/// A line of what one sees under the pointer.
pub(super) struct Row {
    pub color: Option<Hsla>,
    pub name: SharedString,
    pub value: SharedString,
}

/// What is under the pointer, with its whole label.
pub(super) fn bubble(
    cursor: Point<Pixels>,
    within: Size<Pixels>,
    title: SharedString,
    rows: Vec<Row>,
    p: Palette,
    cx: &App,
) -> Tooltip {
    let has_colors = rows.iter().any(|row| row.color.is_some());
    // It stays within the height of the chart, even if it is as high.
    let line = metrics::text_small(cx) + metrics::S6;
    let count = rows.len() + usize::from(!title.is_empty());
    let height = (line + metrics::S2) * count as f32 + metrics::S16;
    let gap = metrics::S12;
    let mut cursor = cursor;
    cursor.y = if cursor.y < within.height / 2. {
        cursor.y.min(within.height - height - gap)
    } else {
        cursor.y.max(height + gap)
    };
    let rows = rows.into_iter().map(|row| {
        div()
            .flex()
            .items_center()
            .gap(metrics::S6)
            .when(has_colors, |line| {
                line.child(
                    div()
                        .flex_shrink_0()
                        .size(metrics::S8)
                        .rounded(metrics::S2)
                        .when_some(row.color, |square, color| square.bg(color)),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_color(p.muted)
                    .child(row.name),
            )
            .child(div().flex_shrink_0().pl(metrics::S12).child(row.value))
    });
    Tooltip::new(cursor, within)
        .gap(gap)
        .min_w(px(120.))
        .max_w(px(300.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(metrics::S2)
                .text_size(metrics::text_small(cx))
                .line_height(line)
                .text_color(p.ink)
                .when(!title.is_empty(), |body| {
                    body.child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                })
                .children(rows),
        )
}

impl IntoElement for Plotted {
    type Element = gpui_kit::component::plot::PlotElement<Self>;

    fn into_element(self) -> Self::Element {
        gpui_kit::component::plot::PlotElement::new(self)
    }
}

impl Plot for Plotted {
    fn id(&self) -> Option<ElementId> {
        Some("plot".into())
    }

    fn accessibility_label(&self) -> Option<SharedString> {
        Some(spoken(&self.chart))
    }

    fn prepaint(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        _: &mut App,
    ) -> Vec<AnyElement> {
        let room = (bounds.size.width.into(), bounds.size.height.into());
        self.scene = self.drawing().scene(room, &mut as_wide(window));
        Vec::new()
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let (scene, p) = (&self.scene, self.p);
        let (plot, is_sideways) = (on_screen(scene.frame.plot()), scene.frame.is_sideways);
        let paint_lines = |at: &[f32], color: Hsla, window: &mut Window| {
            let grid = Grid::new().stroke(color);
            let grid = match is_sideways {
                true => grid.x(at.iter().map(|at| px(*at) - plot.left())),
                false => grid.y(at.iter().map(|at| px(*at) - plot.top())),
            };
            grid.paint(&(plot + bounds.origin), window);
        };
        paint_lines(&scene.grid, p.border.opacity(0.6), window);
        for clear in &scene.clear {
            window.paint_quad(fill(on_screen(*clear) + bounds.origin, p.paper));
        }
        for area in &scene.areas {
            let mut path = PathBuilder::fill();
            let mut around = area.around.iter();
            let at = |(x, y): &(f32, f32)| bounds.origin + point(px(*x), px(*y));
            let Some(first) = around.next() else {
                continue;
            };
            path.move_to(at(first));
            around.for_each(|dot| path.line_to(at(dot)));
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, hsla(area.color).opacity(area.opacity));
            }
        }
        for block in &scene.blocks {
            let [top_left, top_right, bottom_right, bottom_left] = block.corners.map(px);
            let corners = Corners {
                top_left,
                top_right,
                bottom_right,
                bottom_left,
            };
            let place = on_screen(block.rect) + bounds.origin;
            window.paint_quad(fill(place, hsla(block.color)).corner_radii(corners));
        }
        for link in &scene.links {
            window.paint_quad(fill(on_screen(*link) + bounds.origin, p.muted.opacity(0.7)));
        }
        paint_lines(scene.zero.as_slice(), p.muted.opacity(0.6), window);

        let dot = |(x, y): (f32, f32), size: f32, color: Hsla, window: &mut Window| {
            let size = px(size);
            let corner = bounds.origin + point(px(x), px(y)) - point(size, size) / 2.;
            let dot = Bounds::new(corner, gpui_kit::size(size, size));
            window.paint_quad(fill(dot, color).corner_radii(size / 2.));
        };
        let caches = PathCaches::for_paint("lines", window, cx);
        caches.update(cx, |caches, _| {
            let mut slot = 0;
            for line in &scene.lines {
                let (color, width) = (hsla(line.color), px(line.width));
                for part in &line.parts {
                    slot += 1;
                    if let [alone] = &part[..] {
                        dot(*alone, line.width * 3., color, window);
                        continue;
                    }
                    Line::new()
                        .data(part.clone())
                        .x(|(x, _)| Some(*x))
                        .y(|(_, y)| Some(*y))
                        .curve(Curve::Linear)
                        .stroke(color)
                        .stroke_width(width)
                        .paint_cached(&bounds, caches.slot(slot), window);
                }
            }
        });
        for one in &scene.points {
            dot(one.at, one.size, hsla(one.color), window);
        }
        PlotLabel::from(scene.texts.iter().map(copy)).paint(&bounds, window, cx);
    }

    fn tooltip_state(
        &self,
        position: Point<Pixels>,
        _: Bounds<Pixels>,
        _: &App,
    ) -> Option<TooltipState> {
        let frame = &self.scene.frame;
        if self.chart.kind == Kind::Scatter {
            let far =
                |(x, y): (f32, f32)| (f32::from(position.x) - x).hypot(f32::from(position.y) - y);
            let points = self.points().enumerate();
            let points = points.map(|(at, (_, dot))| (at, dot, far(dot)));
            let (at, dot, _) = points
                .filter(|(_, _, far)| *far <= 24. * self.zoom)
                .min_by(|a, b| a.2.total_cmp(&b.2))?;
            return Some(TooltipState::new(
                at,
                point(px(dot.0), px(dot.1)),
                Vec::new(),
            ));
        }
        let along = match frame.is_sideways {
            true => position.y - px(frame.top),
            false => position.x - px(frame.left),
        };
        let at = (f32::from(along) / frame.slot).floor();
        if !(0. ..len(&self.chart) as f32).contains(&at) {
            return None;
        }
        let at = at as usize;
        let middle = point(frame.middle(at), frame.middle(at)).map(px);
        Some(TooltipState::new(at, middle, Vec::new()))
    }

    fn tooltip(
        &self,
        state: &TooltipState,
        cursor: Point<Pixels>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let (scene, p, plot) = (&self.scene, self.p, on_screen(self.scene.frame.plot()));
        let rows = self.rows(state.index);
        if self.chart.kind == Kind::Scatter {
            let (series, _) = self.point(state.index)?;
            let title = self.chart.series[series].name.clone().into();
            let at = state.cross_line;
            let dot = Dot::new(at).size(px(9. * self.zoom)).stroke(p.paper);
            let dot = match rows.first().and_then(|row| row.color) {
                Some(color) => dot.fill(color),
                None => dot,
            };
            let bubble = bubble(cursor, bounds.size, title, rows, p, cx);
            return Some(bubble.dots([dot]).into_any_element());
        }
        let title = label(&self.chart, state.index).to_owned().into();
        let line = CrossLine::new(state.cross_line);
        let (left, top) = (f32::from(plot.left()), f32::from(plot.top()));
        let line = match self.chart.kind {
            _ if self.is_line() => line.span(top, f32::from(plot.size.height)),
            kind if kind.is_sideways() => line
                .horizontal()
                .band(px(scene.frame.slot))
                .h_span(left, f32::from(plot.size.width)),
            _ => line
                .band(px(scene.frame.slot))
                .span(top, f32::from(plot.size.height)),
        };
        let kept = self.drawing().kept;
        let lines = scene
            .lines
            .iter()
            .filter(|line| kept.contains(&line.series));
        let dots = lines.filter_map(|line| {
            let (x, y) = (*line.points.get(state.index)?)?;
            let dot = Dot::new(point(px(x), px(y))).size(px(line.width * 4.));
            Some(dot.fill(hsla(line.color)).stroke(p.paper))
        });
        let bubble = bubble(cursor, bounds.size, title, rows, p, cx);
        Some(bubble.cross_line(line).dots(dots).into_any_element())
    }
}

fn copy(text: &places::Text) -> Text {
    let align = match text.align {
        SheetAlign::Right => TextAlign::Right,
        SheetAlign::Center | SheetAlign::Across => TextAlign::Center,
        SheetAlign::Left | SheetAlign::Justify => TextAlign::Left,
    };
    let at = point(px(text.at.0), px(text.at.1));
    Text::new(text.text.clone(), at, hsla(text.color))
        .font_size(px(text.size))
        .align(align)
}
