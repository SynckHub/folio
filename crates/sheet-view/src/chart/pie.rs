//! Draws a pie, with a list of its parts beside it. The list has the names and
//! numbers, so that none of them has to fit at the edge of a thin part.
use std::rc::Rc;

use folio_format::{Chart, ChartKind, ChartWord};
use folio_print::chart::{self as places, HOLE, LARGE, Slice, format, geometry, percent, text_on};
use gpui_kit::{
    component::plot::{
        Plot, PlotElement, PlotHover, PlotLabel, TooltipState,
        label::Text,
        shape::{Arc, ArcData, Pie},
    },
    prelude::*,
    *,
};
use shell::palette::Palette;

use super::{
    as_wide, colors, hsla, name,
    plot::{Row, bubble},
    spoken,
};
use crate::l10n::tr;

/// The pie and its list, as high as there is room.
pub(super) fn pie(
    chart: Rc<Chart>,
    room: Size<Pixels>,
    zoom: f32,
    p: Palette,
    window: &mut Window,
) -> AnyElement {
    let z = |size: f32| px(size * zoom);
    let slices = Rc::new(places::slices(&chart, &colors(p)));
    let whole = (room.width.into(), room.height.into());
    let list = places::pie_list(&chart, &slices, whole, zoom, &mut as_wide(window));
    let Some(list) = list else {
        let across = px(places::whole_pie(whole, zoom));
        let pie = PlotElement::new(Slices {
            chart,
            slices,
            zoom,
            p,
            hovered: None,
        });
        let all = div().size_full().flex().items_center().justify_center();
        return all
            .child(div().w(across).h_full().child(pie))
            .into_any_element();
    };
    // The total is the last line, if there is something to add up.
    let count = slices.len() + usize::from(slices.len() > 1);
    let above = match list.is_below {
        true => px(list.across) + z(12.),
        false => px(0.),
    };
    let row = ((room.height - above) / count as f32).min(z(20.));
    let line = |at: usize, slice: &Slice, window: &mut Window| {
        div()
            .flex()
            .items_center()
            .gap(z(8.))
            .h(row)
            .child(
                div()
                    .flex_shrink_0()
                    .size(z(9.))
                    .rounded(z(2.))
                    .bg(hsla(slice.color)),
            )
            .child(
                name(
                    ("part", at),
                    slice.name.clone().into(),
                    z(12.),
                    z(180.),
                    window,
                )
                .flex_1(),
            )
            .when(list.has_values, |line| {
                line.child(div().flex_shrink_0().pl(z(16.)).child(slice.value.clone()))
            })
            .when(list.has_shares, |line| {
                let share = div().flex_shrink_0().w(z(52.)).text_right();
                line.child(share.text_color(p.muted).child(percent(slice.share)))
            })
    };
    let mut lines: Vec<_> = slices
        .iter()
        .enumerate()
        .map(|(at, slice)| line(at, slice, window))
        .collect();
    if slices.len() > 1 && list.has_values {
        let values = chart.series[0].values.iter().copied();
        let whole: f64 = values.filter_map(geometry::number).sum();
        let total = div()
            .flex()
            .items_center()
            .gap(z(8.))
            .h(row)
            .border_t_1()
            .border_color(p.border)
            .font_weight(FontWeight::SEMIBOLD)
            .child(
                div()
                    .flex_1()
                    .pl(z(17.))
                    .child((chart.writer.word)(ChartWord::Total)),
            )
            .child(format(&chart, 0, whole))
            .when(list.has_shares, |line| {
                line.child(div().flex_shrink_0().w(z(52.)))
            });
        lines.push(total);
    }
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .gap(if list.is_below { z(12.) } else { z(32.) })
        .when(list.is_below, |all| all.flex_col())
        .child(
            div()
                .flex_shrink_0()
                .w(px(list.across))
                .h(if list.is_below {
                    px(list.across)
                } else {
                    room.height
                })
                .child(PlotElement::new(Slices {
                    chart,
                    slices,
                    zoom,
                    p,
                    hovered: None,
                })),
        )
        .child(
            div()
                .min_w(Pixels::ZERO)
                .max_w(px(list.width))
                .flex()
                .flex_col()
                .text_size(z(12.))
                .line_height(z(16.))
                .children(lines),
        )
        .into_any_element()
}

struct Slices {
    chart: Rc<Chart>,
    slices: Rc<Vec<Slice>>,
    zoom: f32,
    p: Palette,
    /// The part under the pointer, and how far it has come out.
    hovered: Option<(usize, f32)>,
}

impl Slices {
    fn arcs(&self) -> Vec<ArcData<'_, Slice>> {
        Pie::new()
            .value(|slice: &Slice| Some(slice.share as f32))
            .arcs(&self.slices)
    }

    /// How much of it is a hole.
    fn hole(&self) -> f32 {
        match self.chart.kind {
            ChartKind::Doughnut => HOLE,
            _ => 0.,
        }
    }

    fn radius(&self, size: Size<Pixels>) -> f32 {
        let lifted = 4. * self.zoom;
        (f32::from(size.width.min(size.height)) / 2. - lifted).max(1.)
    }
}

impl Plot for Slices {
    fn id(&self) -> Option<ElementId> {
        Some("pie".into())
    }

    fn accessibility_label(&self) -> Option<SharedString> {
        Some(spoken(&self.chart))
    }

    fn hover(&mut self, hover: Option<&PlotHover>, _: &mut Window, _: &mut App) {
        self.hovered = hover.map(|hover| (hover.state().index, hover.progress()));
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let radius = self.radius(bounds.size);
        let arcs = self.arcs();
        for arc in &arcs {
            let lifted = match self.hovered {
                Some((at, progress)) if at == arc.index => 3. * self.zoom * progress,
                _ => 0.,
            };
            let shape = Arc::new().inner_radius(radius * self.hole());
            let shape = shape.outer_radius(radius + lifted);
            shape.paint(arc, hsla(arc.data.color), &bounds, window);
        }
        // Some paper between them, of one width from the middle to the edge.
        if arcs.len() > 1 {
            let around = |radius: f32| Arc::new().inner_radius(radius).outer_radius(radius);
            let (inner, outer) = (around(radius * self.hole()), around(radius));
            for arc in &arcs {
                let at = ArcData::new(arc.data, 0, 0., arc.start_angle, arc.start_angle);
                let mut path = PathBuilder::stroke(px(1.5 * self.zoom));
                path.move_to(bounds.center() + inner.centroid(&at).map(px));
                path.line_to(bounds.center() + outer.centroid(&at).map(px));
                if let Ok(path) = path.build() {
                    window.paint_path(path, self.p.paper);
                }
            }
        }
        let size = 11. * self.zoom;
        let inside = Arc::new()
            .inner_radius(radius * self.hole().max(0.36))
            .outer_radius(radius);
        let center = point(bounds.size.width, bounds.size.height) / 2.;
        let shares = arcs
            .iter()
            .filter(|arc| arc.data.share >= LARGE && places::has_shares(&self.chart))
            .map(|arc| {
                let at = center + inside.centroid(arc).map(px) - point(px(0.), px(size / 2.));
                let text = format!("{:.0}%", arc.data.share * 100.);
                Text::new(text, at, hsla(text_on(arc.data.color)))
                    .font_size(px(size))
                    .font_weight(FontWeight::MEDIUM)
                    .align(TextAlign::Center)
            });
        PlotLabel::from(shares).paint(&bounds, window, cx);
    }

    fn tooltip_state(
        &self,
        position: Point<Pixels>,
        bounds: Bounds<Pixels>,
        _: &App,
    ) -> Option<TooltipState> {
        let radius = self.radius(bounds.size);
        let shape = Arc::new().inner_radius(radius * self.hole());
        let shape = shape.outer_radius(radius + 3. * self.zoom);
        let arcs = self.arcs();
        let under = arcs
            .iter()
            .find(|arc| shape.contains(arc, position.map(f32::from), &bounds))?;
        Some(TooltipState::new(under.index, position, Vec::new()))
    }

    fn tooltip(
        &self,
        state: &TooltipState,
        cursor: Point<Pixels>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let slice = self.slices.get(state.index)?;
        let row = |color, name, value| Row { color, name, value };
        let rows = vec![
            row(
                Some(hsla(slice.color)),
                self.chart.series[0].name.clone().into(),
                slice.value.clone().into(),
            ),
            row(None, tr("chart-share"), percent(slice.share).into()),
        ];
        let bubble = bubble(
            cursor,
            bounds.size,
            slice.name.clone().into(),
            rows,
            self.p,
            cx,
        );
        Some(bubble.into_any_element())
    }
}

impl IntoElement for Slices {
    type Element = PlotElement<Self>;

    fn into_element(self) -> Self::Element {
        PlotElement::new(self)
    }
}
