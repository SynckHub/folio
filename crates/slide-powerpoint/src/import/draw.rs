//! Forms that Folio does not have become pictures of themselves.

use std::collections::HashMap;

use folio_format::{Fill, Pattern};
use folio_print::Rect;
use ooxml_drawingml::{
    GeometryPathCommand as Step, PresetPathFill, preset_geometry_layers, preset_geometry_to_path,
};
use pptx_parse::CustomGeometryPath;
use tiny_skia::{
    Color, FillRule, FilterQuality, GradientStop, LineCap, LineJoin, LinearGradient, Paint,
    PathBuilder, Pixmap, PixmapPaint, Point, RadialGradient, Shader, SpreadMode, Stroke,
    StrokeDash, Transform,
};

/// One way around, and what is drawn of it.
pub struct Layer {
    steps: Vec<Step>,
    fill: Option<PresetPathFill>,
    has_line: bool,
}

/// What is inside: one colour, or several that go into one another. The numbers are how much of
/// each is there.
#[derive(Clone, Debug)]
pub enum Ink {
    Plain([u8; 3], f32),
    Blend {
        /// Where each colour is, from 0 to 1.
        stops: Vec<(f32, [u8; 3], f32)>,
        /// Which way it goes, or from the middle to the edges.
        angle: Option<f32>,
    },
}

impl Ink {
    /// The same where white paper is seen through it.
    pub fn on_paper(self) -> Self {
        let on = |color: [u8; 3], opacity: f32| {
            color.map(|part| (f32::from(part) * opacity + 255. * (1. - opacity)).round() as u8)
        };
        match self {
            Self::Plain(color, opacity) => Self::Plain(on(color, opacity), 1.),
            Self::Blend { stops, angle } => Self::Blend {
                stops: stops
                    .into_iter()
                    .map(|(at, color, opacity)| (at, on(color, opacity), 1.))
                    .collect(),
                angle,
            },
        }
    }

    /// What a presentation has that is most like it.
    pub fn fill(&self) -> Fill {
        match self {
            Self::Plain(color, opacity) => Fill::plain(*color, *opacity),
            Self::Blend { stops, angle } => Fill::of_stops(stops, *angle).expect("it has colours"),
        }
    }

    /// The one colour that it is most like.
    pub fn plain(&self) -> ([u8; 3], f32) {
        match self {
            Self::Plain(color, opacity) => (*color, *opacity),
            Self::Blend { stops, .. } => {
                let mean = |of: &dyn Fn(&(f32, [u8; 3], f32)) -> f32| {
                    stops.iter().map(of).sum::<f32>() / stops.len().max(1) as f32
                };
                let channel = |index: usize| mean(&|stop| f32::from(stop.1[index])).round() as u8;
                let color = [channel(0), channel(1), channel(2)];
                (color, mean(&|stop| stop.2))
            }
        }
    }

    /// In a room of this size that starts here, all in pixels.
    fn shader(&self, tone: PresetPathFill, at: (f32, f32), (w, h): (f32, f32)) -> Shader<'static> {
        let color = |color: [u8; 3], opacity: f32| {
            let [red, green, blue] = shade(color, tone);
            Color::from_rgba8(red, green, blue, (opacity * 255.).round() as u8)
        };
        let (stops, angle) = match self {
            Self::Plain(own, opacity) => return Shader::SolidColor(color(*own, *opacity)),
            Self::Blend { stops, angle } => (stops, angle),
        };
        let all = stops
            .iter()
            .map(|(at, own, opacity)| GradientStop::new(*at, color(*own, *opacity)));
        let all: Vec<_> = all.collect();
        let middle = (at.0 + w / 2., at.1 + h / 2.);
        let point = |side: f32, (x, y): (f32, f32)| {
            Point::from_xy(middle.0 + x * side, middle.1 + y * side)
        };
        let pad = SpreadMode::Pad;
        let shader = match angle {
            Some(angle) => {
                let (down, across) = angle.to_radians().sin_cos();
                let half = (w * across.abs() + h * down.abs()) / 2.;
                let way = (across * half, down * half);
                LinearGradient::new(
                    point(-1., way),
                    point(1., way),
                    all,
                    pad,
                    Transform::identity(),
                )
            }
            None => {
                let (from, to) = (point(0., (0., 0.)), point(0., (0., 0.)));
                let far = w.hypot(h) / 2.;
                RadialGradient::new(from, 0., to, far, all, pad, Transform::identity())
            }
        };
        let (plain, opacity) = self.plain();
        shader.unwrap_or(Shader::SolidColor(color(plain, opacity)))
    }
}

pub struct Pen {
    pub color: [u8; 3],
    pub width: f32,
    pub pattern: Pattern,
}

/// Pixels for one point, and the most of them on one side.
const DENSITY: f32 = 3.;
const MOST: f32 = 2400.;
/// How many pixels the longer side of a drawing has that is a file.
const SVG: f32 = 768.;

/// The ways of a form in a room of this size, where both sides are one.
pub fn layers(
    geometry: &str,
    own: &[CustomGeometryPath],
    adjust: &HashMap<String, f64>,
    (width, height): (f32, f32),
) -> Vec<Layer> {
    if !own.is_empty() {
        let own = own.iter().map(|path| Layer {
            steps: path.commands.clone(),
            fill: (!path.no_fill).then_some(PresetPathFill::Normal),
            has_line: !path.no_stroke,
        });
        return own.collect();
    }
    let aspect = f64::from(width / height.max(0.01));
    if let Some(layers) = preset_geometry_layers(geometry, adjust, aspect) {
        let layers = layers.into_iter().map(|layer| Layer {
            steps: layer.commands,
            fill: (layer.fill != PresetPathFill::None).then_some(layer.fill),
            has_line: layer.stroke,
        });
        return layers.collect();
    }
    let steps = preset_geometry_to_path(geometry, adjust, aspect);
    let steps = steps.into_iter().map(|steps| Layer {
        steps,
        fill: Some(PresetPathFill::Normal),
        has_line: true,
    });
    steps.collect()
}

/// The corners of a way that is only one of straight lines and is not filled.
pub fn corners(layers: &[Layer]) -> Option<Vec<(f64, f64)>> {
    let [layer] = layers else { return None };
    let corners: Option<Vec<_>> = layer
        .steps
        .iter()
        .enumerate()
        .map(|(index, step)| match step {
            Step::Move { x, y } if index == 0 => Some((*x, *y)),
            Step::Line { x, y } if index > 0 => Some((*x, *y)),
            _ => None,
        })
        .collect();
    corners.filter(|corners| (2..=5).contains(&corners.len()))
}

/// The file of the picture, and how much it goes over the room on each side.
/// A drawing in a file of its own, as a picture that every program can show.
pub fn read_svg(bytes: &[u8]) -> Option<Vec<u8>> {
    let tree = resvg::usvg::Tree::from_data(bytes, &Default::default()).ok()?;
    let size = tree.size();
    let density = SVG / size.width().max(size.height());
    let pixels = |length: f32| ((length * density).round() as u32).max(1);
    let mut picture = Pixmap::new(pixels(size.width()), pixels(size.height()))?;
    let scale = Transform::from_scale(density, density);
    resvg::render(&tree, scale, &mut picture.as_mut());
    picture.encode_png().ok()
}

pub fn draw(
    layers: &[Layer],
    (width, height): (f32, f32),
    flips: (bool, bool),
    fill: Option<&Ink>,
    pen: Option<&Pen>,
) -> Option<(Vec<u8>, f32)> {
    let pad = pen.map_or(0., |pen| pen.width / 2.);
    let (full_width, full_height) = (width + 2. * pad, height + 2. * pad);
    let density = DENSITY.min(MOST / full_width.max(full_height));
    let pixels = |length: f32| ((length * density).ceil() as u32).max(1);
    let mut picture = Pixmap::new(pixels(full_width), pixels(full_height))?;
    let at = |x: f64, y: f64| {
        let x = if flips.0 { 1. - x } else { x } as f32;
        let y = if flips.1 { 1. - y } else { y } as f32;
        ((x * width + pad) * density, (y * height + pad) * density)
    };
    for layer in layers {
        let mut path = PathBuilder::new();
        for step in &layer.steps {
            match step {
                Step::Move { x, y } => {
                    let (x, y) = at(*x, *y);
                    path.move_to(x, y);
                }
                Step::Line { x, y } => {
                    let (x, y) = at(*x, *y);
                    path.line_to(x, y);
                }
                Step::Quad { cpx, cpy, x, y } => {
                    let ((a, b), (x, y)) = (at(*cpx, *cpy), at(*x, *y));
                    path.quad_to(a, b, x, y);
                }
                Step::Cubic {
                    cp1x,
                    cp1y,
                    cp2x,
                    cp2y,
                    x,
                    y,
                } => {
                    let ((a, b), (c, d)) = (at(*cp1x, *cp1y), at(*cp2x, *cp2y));
                    let (x, y) = at(*x, *y);
                    path.cubic_to(a, b, c, d, x, y);
                }
                Step::Close => path.close(),
            }
        }
        let Some(path) = path.finish() else { continue };
        if let (Some(ink), Some(tone)) = (fill, layer.fill) {
            let corner = (pad * density, pad * density);
            let paint = Paint {
                shader: ink.shader(tone, corner, (width * density, height * density)),
                ..Paint::default()
            };
            let rule = FillRule::EvenOdd;
            picture.fill_path(&path, &paint, rule, Transform::identity(), None);
        }
        if let Some(pen) = pen.filter(|_| layer.has_line) {
            let width = pen.width * density;
            let dash = match pen.pattern {
                Pattern::Dashed => StrokeDash::new(vec![width * 4., width * 3.], 0.),
                Pattern::Dotted => StrokeDash::new(vec![width, width * 2.], 0.),
                _ => None,
            };
            let stroke = Stroke {
                width,
                dash,
                line_cap: LineCap::Butt,
                line_join: LineJoin::Miter,
                ..Stroke::default()
            };
            let [red, green, blue] = pen.color;
            let mut paint = Paint::default();
            paint.set_color_rgba8(red, green, blue, 255);
            picture.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
        }
    }
    Some((picture.encode_png().ok()?, pad))
}

/// Pictures over each other as one, and where it is.
pub fn join(pieces: &[(Rect, &[u8])]) -> Option<(Vec<u8>, Rect)> {
    let rects = || pieces.iter().map(|(rect, _)| rect);
    let left = rects().map(|own| own.left).reduce(f32::min)?;
    let top = rects().map(|own| own.top).reduce(f32::min)?;
    let right = rects().map(|own| own.left + own.width).reduce(f32::max)?;
    let bottom = rects().map(|own| own.top + own.height).reduce(f32::max)?;
    let (width, height) = (right - left, bottom - top);
    let density = DENSITY.min(MOST / width.max(height));
    let pixels = |length: f32| ((length * density).ceil() as u32).max(1);
    let mut all = Pixmap::new(pixels(width), pixels(height))?;
    let paint = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    for (rect, bytes) in pieces {
        let piece = Pixmap::decode_png(bytes).ok()?;
        let place = Transform::from_row(
            rect.width * density / piece.width() as f32,
            0.,
            0.,
            rect.height * density / piece.height() as f32,
            (rect.left - left) * density,
            (rect.top - top) * density,
        );
        all.draw_pixmap(0, 0, piece.as_ref(), &paint, place, None);
    }
    let rect = Rect {
        left,
        top,
        width,
        height,
    };
    Some((all.encode_png().ok()?, rect))
}

/// The sides of a cube and the like have the colour of the form, darker or lighter.
fn shade(color: [u8; 3], tone: PresetPathFill) -> [u8; 3] {
    let (towards, part) = match tone {
        PresetPathFill::Darken => (0., 0.4),
        PresetPathFill::DarkenLess => (0., 0.2),
        PresetPathFill::Lighten => (255., 0.4),
        PresetPathFill::LightenLess => (255., 0.2),
        PresetPathFill::Normal | PresetPathFill::None => return color,
    };
    color.map(|own| (f32::from(own) * (1. - part) + towards * part).round() as u8)
}

/// Where the words of a form of theirs stand, as parts of its room: from the left, from above, to
/// the right and down.
pub fn words_room(geometry: &str, adjust: &HashMap<String, f64>, (w, h): (f32, f32)) -> [f32; 4] {
    let adjust = adjust.get("adj").map_or(0.25, |own| *own as f32);
    let depth = w.min(h) * adjust.clamp(0., 1.);
    match geometry {
        "cube" => [0., depth / h, 1. - depth / w, 1.],
        "can" | "flowChartMagneticDisk" => [0., (depth / h).min(0.5), 1., 1. - depth / h / 2.],
        "flowChartDocument" | "flowChartMultidocument" => [0., 0., 1., 0.8],
        "wedgeEllipseCallout" | "cloudCallout" | "cloud" | "plaque" => [0.15, 0.15, 0.85, 0.85],
        _ => [0., 0., 1., 1.],
    }
}
