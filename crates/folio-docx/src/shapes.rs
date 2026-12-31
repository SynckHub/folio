//! What our forms are called in the files of Office, and how they are bent.

use std::f32::consts::FRAC_1_SQRT_2;

use folio_format::FadeWay;
use folio_print::Rect;
use slide_format::{Dot, Shape};

/// The name of a form, with its own numbers for this size.
pub struct Preset {
    pub name: &'static str,
    pub adjust: Vec<(&'static str, f32)>,
}

const PRESETS: [(Shape, &str); 24] = [
    (Shape::Rectangle, "rect"),
    (Shape::Rounded, "roundRect"),
    (Shape::Oval, "ellipse"),
    (Shape::Triangle, "triangle"),
    (Shape::Diamond, "diamond"),
    (Shape::Hexagon, "hexagon"),
    (Shape::Pentagon, "homePlate"),
    (Shape::Chevron, "chevron"),
    (Shape::Arrow, "rightArrow"),
    (Shape::ArrowLeft, "leftArrow"),
    (Shape::ArrowUp, "upArrow"),
    (Shape::ArrowDown, "downArrow"),
    (Shape::ArrowBoth, "leftRightArrow"),
    (Shape::RightTriangle, "rtTriangle"),
    (Shape::Parallelogram, "parallelogram"),
    (Shape::Trapezoid, "trapezoid"),
    (Shape::Octagon, "octagon"),
    (Shape::Plus, "plus"),
    (Shape::Star, "star5"),
    (Shape::Callout, "wedgeRectCallout"),
    (Shape::BraceLeft, "leftBrace"),
    (Shape::BraceRight, "rightBrace"),
    (Shape::BracketLeft, "leftBracket"),
    (Shape::BracketRight, "rightBracket"),
];

/// How much of the room of our callout is its box.
pub const CALLOUT: f32 = 0.78;

pub fn name(shape: Shape) -> &'static str {
    let found = PRESETS.iter().find(|(own, _)| *own == shape);
    found.expect("every form has one").1
}

/// The form as it is in a room of this size.
pub fn preset(shape: Shape, width: f32, height: f32, corner: Option<f32>) -> Preset {
    let least = width.min(height).max(0.01);
    let part = |length: f32| length / least * 100_000.;
    let depth = shape.depth(width, height);
    let adjust = match shape {
        Shape::Rounded => {
            let corner = corner.unwrap_or(least * 0.2).min(least / 2.);
            vec![("adj", part(corner))]
        }
        Shape::Hexagon => vec![("adj", part(depth)), ("vf", 115_470.)],
        Shape::Pentagon
        | Shape::Chevron
        | Shape::Parallelogram
        | Shape::Trapezoid
        | Shape::Octagon
        | Shape::Plus => vec![("adj", part(depth))],
        Shape::Arrow | Shape::ArrowLeft | Shape::ArrowUp | Shape::ArrowDown | Shape::ArrowBoth => {
            vec![("adj1", 50_000.), ("adj2", part(depth))]
        }
        Shape::Callout => vec![
            ("adj1", -32_000.),
            ("adj2", (1. / CALLOUT - 0.5) * 100_000.),
        ],
        Shape::BraceLeft | Shape::BraceRight => {
            let bend = (width / 2.).min(height / 4.);
            vec![("adj1", part(bend)), ("adj2", 50_000.)]
        }
        Shape::BracketLeft | Shape::BracketRight => vec![("adj", 0.)],
        _ => Vec::new(),
    };
    Preset {
        name: name(shape),
        adjust,
    }
}

/// The room that PowerPoint gives to the words of a form of ours of this size, before it leaves
/// anything free around them.
pub fn text_room(shape: Shape, w: f32, h: f32, corner: Option<f32>) -> Rect {
    let d = shape.depth(w, h);
    let sides = |left: f32, top: f32, right: f32, bottom: f32| Rect {
        left,
        top,
        width: right - left,
        height: bottom - top,
    };
    match shape {
        Shape::Rounded => {
            let least = w.min(h);
            let free = corner.unwrap_or(least * 0.2).min(least / 2.) * 0.292_89;
            sides(free, free, w - free, h - free)
        }
        Shape::Oval => sides(w * 0.146_45, h * 0.146_45, w * 0.853_55, h * 0.853_55),
        Shape::Triangle => sides(w * 0.25, h * 0.5, w * 0.75, h),
        Shape::Diamond => sides(w * 0.25, h * 0.25, w * 0.75, h * 0.75),
        Shape::Hexagon => {
            let share = 4. * d / w.max(0.01);
            let part = match share > 1. {
                true => 4. + 3. * (share - 1.),
                false => 2. + 2. * share,
            } / 24.;
            sides(w * part, h * part, w * (1. - part), h * (1. - part))
        }
        Shape::Pentagon => sides(0., 0., w - d / 2., h),
        Shape::Chevron if w > 2. * d => sides(d, 0., w - d, h),
        Shape::Arrow => sides(0., h * 0.25, w - d / 2., h * 0.75),
        Shape::ArrowLeft => sides(d / 2., h * 0.25, w, h * 0.75),
        Shape::ArrowUp => sides(w * 0.25, d / 2., w * 0.75, h),
        Shape::ArrowDown => sides(w * 0.25, 0., w * 0.75, h - d / 2.),
        Shape::ArrowBoth => sides(d / 2., h * 0.25, w - d / 2., h * 0.75),
        Shape::RightTriangle => sides(w / 12., h * 7. / 12., w * 7. / 12., h * 11. / 12.),
        Shape::Parallelogram => {
            let part = (1. + 5. * d / w.max(0.01)) / 12.;
            sides(w * part, h * part, w * (1. - part), h * (1. - part))
        }
        Shape::Trapezoid => sides(
            d * 2. / 3.,
            h * 2. / 3. * d / w.max(0.01),
            w - d * 2. / 3.,
            h,
        ),
        Shape::Octagon => sides(d / 2., d / 2., w - d / 2., h - d / 2.),
        Shape::Plus if w > h => sides(0., d, w, h - d),
        Shape::Plus => sides(d, 0., w - d, h),
        Shape::Star => {
            let (half_w, half_h) = (w * 0.525_73, h * 0.552_785);
            let (near_w, near_h) = (half_w * 0.381_96, half_h * 0.381_96);
            let (x, y) = (near_w * 0.951_06, near_h * 0.809_02);
            sides(w / 2. - x, half_h - y, w / 2. + x, half_h + near_h)
        }
        Shape::Callout => sides(0., 0., w, h * CALLOUT),
        Shape::BraceLeft => sides(w * 0.646_45, 0., w, h),
        Shape::BraceRight => sides(0., 0., w * 0.353_55, h),
        Shape::BracketLeft => sides(w * 0.292_89, 0., w, h),
        Shape::BracketRight => sides(0., 0., w * FRAC_1_SQRT_2, h),
        _ => sides(0., 0., w, h),
    }
}

/// The number of a place of a form that a line can hold on to. Not all forms have all four.
pub fn site(shape: Shape, dot: Dot) -> Option<u8> {
    let sites = match shape {
        Shape::Rectangle
        | Shape::Rounded
        | Shape::Diamond
        | Shape::Pentagon
        | Shape::Chevron
        | Shape::Arrow
        | Shape::ArrowLeft => [0, 3, 2, 1],
        Shape::Oval => [0, 6, 4, 2],
        Shape::Triangle => [0, 5, 3, 1],
        _ => return None,
    };
    let at = Dot::ALL.iter().position(|own| *own == dot)?;
    Some(sites[at])
}

/// The form of Folio that this one is, also in a mirror, and how far that one is turned for it.
pub fn known(geometry: &str, (across, down): (bool, bool)) -> Option<(Shape, f32)> {
    let geometry = match geometry {
        "flowChartProcess" | "textRect" => "rect",
        "flowChartAlternateProcess" | "flowChartTerminator" => "roundRect",
        "flowChartDecision" => "diamond",
        "flowChartConnector" => "ellipse",
        "flowChartPreparation" => "hexagon",
        "flowChartExtract" => "triangle",
        "flowChartInputOutput" => "parallelogram",
        own => own,
    };
    let own = Shape::ALL
        .into_iter()
        .find(|form| name(*form) == geometry)?;
    let across = match own {
        _ if !across => Some(own),
        Shape::Arrow => Some(Shape::ArrowLeft),
        Shape::ArrowLeft => Some(Shape::Arrow),
        Shape::BraceLeft => Some(Shape::BraceRight),
        Shape::BraceRight => Some(Shape::BraceLeft),
        Shape::BracketLeft => Some(Shape::BracketRight),
        Shape::BracketRight => Some(Shape::BracketLeft),
        Shape::Pentagon
        | Shape::Chevron
        | Shape::RightTriangle
        | Shape::Parallelogram
        | Shape::Callout => None,
        own => Some(own),
    };
    let own = match (across, own) {
        (Some(own), _) => own,
        // Turned by half, what is flipped both ways is itself.
        (None, Shape::Callout) => return None,
        (None, own) if down => return Some((own, 180.)),
        (None, _) => return None,
    };
    match own {
        _ if !down => Some((own, 0.)),
        Shape::ArrowUp => Some((Shape::ArrowDown, 0.)),
        Shape::ArrowDown => Some((Shape::ArrowUp, 0.)),
        Shape::Triangle | Shape::Trapezoid | Shape::Star => Some((own, 180.)),
        Shape::RightTriangle | Shape::Parallelogram | Shape::Callout => None,
        own => Some((own, 0.)),
    }
}

/// How Office writes one colour, as an element, that goes into another.
pub fn gradient(first: &str, second: &str, way: FadeWay) -> String {
    let line = match way.angle() {
        Some(angle) => format!(r#"<a:lin ang="{:.0}" scaled="0"/>"#, angle * 60_000.),
        None => r#"<a:path path="circle"><a:fillToRect l="50000" t="50000" r="50000" b="50000"/></a:path>"#.into(),
    };
    format!(
        r#"<a:gradFill rotWithShape="1"><a:gsLst><a:gs pos="0">{first}</a:gs><a:gs pos="100000">{second}</a:gs></a:gsLst>{line}</a:gradFill>"#
    )
}
