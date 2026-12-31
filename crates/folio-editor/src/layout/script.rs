use folio_format::{TabAlignment, TabFill};
use gpui_kit::*;
use icu_segmenter::LineSegmenter;

/// A letter that takes other room than its own and is not painted.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Gap {
    /// Reaches the next stop.
    Tab,
    /// The end of a number, which reaches the place where the text starts.
    Number,
    Picture(Pixels),
}

/// Where tabs go in a row, from where the text of its line starts.
pub(crate) struct Tabs {
    pub stops: Vec<(Pixels, TabAlignment, Option<TabFill>)>,
    /// How far apart they are after those.
    pub every: Pixels,
    /// Where the row starts.
    pub origin: Pixels,
    pub measure: Pixels,
}

impl Tabs {
    fn next(&self, from: Pixels) -> (Pixels, TabAlignment, Option<TabFill>) {
        let own = self.stops.iter().find(|(at, ..)| *at > from + px(0.5));
        own.map_or_else(
            || {
                let count = (from / self.every + 0.01).floor() + 1.;
                (self.every * count, TabAlignment::Left, None)
            },
            |&(at, alignment, fill)| match alignment {
                TabAlignment::Left => (at, alignment, fill),
                _ => (at.min(self.measure), alignment, fill),
            },
        )
    }
}

struct Fragment {
    gap: Option<Gap>,
    fill: Option<TabFill>,
    x: Pixels,
    y: Pixels,
    decoration: DecorationRun,
    layout: LineLayout,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct RunSize {
    pub scale: f32,
    pub shift: f32,
    pub gap: Option<Gap>,
}

impl Default for RunSize {
    fn default() -> Self {
        Self {
            scale: 1.,
            shift: 0.,
            gap: None,
        }
    }
}

/// GPUI shapes a line at one size. Keep its visual glyph order, then
/// scale advances and paint each baseline separately.
pub(crate) struct ScriptLine {
    pub text: SharedString,
    pub width: Pixels,
    /// How much lower the text stands than in the middle of its row.
    pub drop: Pixels,
    fragments: Vec<Fragment>,
}

impl ScriptLine {
    pub fn shape(
        text: SharedString,
        size: Pixels,
        runs: Vec<TextRun>,
        sizes: &[(usize, RunSize)],
        tabs: &Tabs,
        rtl: bool,
        window: &Window,
    ) -> Self {
        // All stand on the line of the largest, which the row is high enough for.
        let largest = sizes.iter().map(|(_, size)| size.scale).fold(1., f32::max);
        let mut sizes = sizes.iter().peekable();
        let mut end = 0;
        let mut spans: Vec<(usize, TextRun, RunSize)> = Vec::new();
        for (index, mut run) in runs.into_iter().enumerate() {
            end += run.len;
            run.len = 0;
            let size = sizes
                .next_if(|&&(run, _)| run == index)
                .map_or_else(RunSize::default, |&(_, size)| size);
            if let Some((previous_end, previous, previous_size)) = spans.last_mut()
                && *previous_size == size
                && size.gap.is_none()
                && *previous == run
            {
                *previous_end = end;
            } else {
                spans.push((end, run, size));
            }
        }
        let mut start = 0;
        let shaping_runs: Vec<_> = spans
            .iter()
            .enumerate()
            .map(|(index, (end, run, _))| {
                // Force a shaping boundary even when the neighboring
                // fonts match, so a ligature cannot cross baselines.
                let run = TextRun {
                    len: end - start,
                    color: if index % 2 == 0 { black() } else { white() },
                    ..run.clone()
                };
                start = *end;
                run
            })
            .collect();
        let base = window
            .text_system()
            .layout_line(&text, size, &shaping_runs, None);
        let mut glyphs = base
            .runs
            .iter()
            .flat_map(|run| run.glyphs.iter().map(|glyph| (run.font_id, glyph)))
            .peekable();
        let mut fragments = Vec::new();
        while let Some((font, glyph)) = glyphs.peek().copied() {
            let index = spans.partition_point(|(end, _, _)| *end <= glyph.index);
            let (_, ref run, RunSize { scale, shift, gap }) = spans[index];
            let origin = glyph.position.x;
            let mut fragment = Fragment {
                gap,
                fill: None,
                x: px(0.),
                y: size * shift + (base.ascent - base.descent) * ((largest - scale) / 2.),
                decoration: DecorationRun {
                    len: text.len() as u32,
                    color: run.color,
                    background_color: run.background_color,
                    underline: run.underline,
                    strikethrough: run.strikethrough,
                },
                layout: LineLayout {
                    font_size: size * scale,
                    ascent: base.ascent * scale,
                    descent: base.descent * scale,
                    len: text.len(),
                    ..Default::default()
                },
            };
            let mut font = font;
            let mut shaped = Vec::new();
            while let Some((id, glyph)) = glyphs.next_if(|(_, glyph)| {
                spans.partition_point(|(end, _, _)| *end <= glyph.index) == index
            }) {
                if id != font {
                    fragment.layout.runs.push(ShapedRun {
                        font_id: font,
                        glyphs: ShapedGlyphs::from_vec(std::mem::take(&mut shaped)),
                    });
                    font = id;
                }
                shaped.push(ShapedGlyph {
                    position: point(
                        (glyph.position.x - origin) * scale,
                        glyph.position.y * scale,
                    ),
                    ..glyph.clone()
                });
            }
            fragment.layout.runs.push(ShapedRun {
                font_id: font,
                glyphs: ShapedGlyphs::from_vec(shaped),
            });
            let end = glyphs
                .peek()
                .map_or(base.width - super::room_before(&base), |(_, glyph)| {
                    glyph.position.x
                });
            fragment.layout.width = (end - origin) * scale;
            fragments.push(fragment);
        }
        let mut width = base
            .runs
            .iter()
            .find_map(|run| run.glyphs.first())
            .filter(|_| !rtl)
            .map_or(px(0.), |glyph| glyph.position.x);
        // In the order in which they are read.
        let mut order: Vec<_> = (0..fragments.len()).collect();
        if rtl {
            order.reverse();
        }
        for (place, &at) in order.iter().enumerate() {
            let from = tabs.origin + width;
            let room = match fragments[at].gap {
                None => fragments[at].layout.width,
                Some(Gap::Picture(width)) => width,
                Some(Gap::Number) => (-from).max(fragments[at].layout.width),
                Some(Gap::Tab) => {
                    let (stop, alignment, fill) = tabs.next(from);
                    fragments[at].fill = fill;
                    let after = order[place + 1..].iter().map(|&at| &fragments[at]);
                    let after = after.take_while(|part| part.gap != Some(Gap::Tab));
                    let before = match alignment {
                        TabAlignment::Left => px(0.),
                        TabAlignment::Decimal if !rtl => until_decimal(&text, after),
                        _ => {
                            let width = after
                                .map(|part| match part.gap {
                                    Some(Gap::Picture(width)) => width,
                                    _ => part.layout.width,
                                })
                                .fold(px(0.), |sum, width| sum + width);
                            match alignment {
                                TabAlignment::Center => width / 2.,
                                _ => width,
                            }
                        }
                    };
                    (stop - from - before).max(px(0.))
                }
            };
            fragments[at].x = width;
            fragments[at].layout.width = room;
            width += room;
        }
        if rtl {
            for fragment in &mut fragments {
                fragment.x = width - fragment.x - fragment.layout.width;
            }
        }
        Self {
            text,
            width,
            drop: px(0.),
            fragments,
        }
    }

    pub fn glyphs(&self) -> impl Iterator<Item = (usize, Pixels)> + '_ {
        self.fragments.iter().flat_map(|fragment| {
            fragment.layout.runs.iter().flat_map(|run| {
                run.glyphs
                    .iter()
                    .map(|glyph| (glyph.index, fragment.x + glyph.position.x))
            })
        })
    }

    pub fn wrap(&self, measure: Pixels) -> Vec<usize> {
        let mut glyphs = self.glyphs().peekable();
        let mut advances = Vec::new();
        while let Some((index, x)) = glyphs.next() {
            let end = glyphs.peek().map_or(self.width, |&(_, x)| x);
            advances.push((index, end - x));
        }
        advances.sort_by_key(|&(index, _)| index);
        let mut breaks = LineSegmenter::new_for_non_complex_scripts(Default::default())
            .segment_str(&self.text)
            .peekable();
        let mut boundaries = Vec::new();
        let mut start = 0;
        let mut line_x = px(0.);
        let mut x = px(0.);
        let mut candidate = (0, px(0.));
        for group in advances.chunk_by(|a, b| a.0 == b.0) {
            let index = group[0].0;
            while breaks.next_if(|&offset| offset < index).is_some() {}
            if breaks.next_if_eq(&index).is_some() {
                candidate = (index, x);
            }
            let advance: Pixels = group.iter().map(|&(_, width)| width).sum();
            if index > start && x + advance - line_x > measure {
                (start, line_x) = if candidate.0 > start {
                    candidate
                } else {
                    (index, x)
                };
                boundaries.push(start);
                if index > start && x + advance - line_x > measure {
                    (start, line_x) = (index, x);
                    boundaries.push(start);
                }
            }
            x += advance;
        }
        boundaries
    }

    pub fn paint(&self, origin: Point<Pixels>, height: Pixels, window: &mut Window, cx: &mut App) {
        let origin = origin + point(px(0.), self.drop);
        for fragment in &self.fragments {
            if fragment.gap.is_some() {
                fragment.paint_gap(origin, height, window);
                continue;
            }
            fragment
                .layout
                .paint(
                    origin + point(fragment.x, fragment.y),
                    height,
                    TextAlign::Left,
                    None,
                    std::slice::from_ref(&fragment.decoration),
                    window,
                    cx,
                )
                .expect("paint editor text");
        }
    }
}

/// The width up to the point of the first number.
fn until_decimal<'a>(text: &str, parts: impl Iterator<Item = &'a Fragment>) -> Pixels {
    let mut width = px(0.);
    let mut point = None;
    for part in parts {
        for glyph in part.layout.runs.iter().flat_map(|run| run.glyphs.iter()) {
            let point = point.get_or_insert_with(|| {
                let after = text[glyph.index..].split('\t').next().unwrap_or_default();
                glyph.index + folio_format::before_point(after)
            });
            if glyph.index >= *point {
                return width + glyph.position.x;
            }
        }
        width += part.layout.width;
    }
    width
}

impl Fragment {
    /// The line under a tab, or what leads to its stop.
    fn paint_gap(&self, origin: Point<Pixels>, height: Pixels, window: &mut Window) {
        if self.gap != Some(Gap::Tab) {
            return;
        }
        let (ascent, descent) = (self.layout.ascent, self.layout.descent);
        let at = origin + point(self.x, self.y);
        let baseline = at.y + (height - ascent - descent) / 2. + ascent;
        let thin = (self.layout.font_size / 16.).max(px(1.));
        let color = self.decoration.color;
        if let Some(underline) = &self.decoration.underline {
            let at = point(at.x, baseline + descent * 0.618);
            window.paint_underline(at, self.layout.width, underline);
        }
        let (dash, step) = match self.fill {
            None => return,
            Some(TabFill::Underline) => (self.layout.width, self.layout.width),
            Some(TabFill::Dots) => (thin, self.layout.font_size * 0.3),
            Some(TabFill::Dashes) => (self.layout.font_size * 0.25, self.layout.font_size * 0.45),
        };
        // From the right, so that they stand below each other from row to row.
        let end = at.x + self.layout.width;
        let mut x = match self.fill {
            Some(TabFill::Underline) => at.x,
            _ => step * (end / step).floor() - step,
        };
        while x >= at.x && step > px(0.) {
            window.paint_quad(fill(
                Bounds::new(point(x, baseline - thin), size(dash, thin)),
                color,
            ));
            x -= step;
        }
    }
}
