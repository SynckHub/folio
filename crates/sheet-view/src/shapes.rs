//! What the shapes are called and how they look in a list, for sheets and for slides.
use gpui_kit::SharedString;
use shell::icons::regular;
use slide_format::Shape;

use crate::l10n::tr;

fn about(shape: Shape) -> (&'static str, &'static str) {
    match shape {
        Shape::Rectangle => (regular::SHAPE_RECTANGLE, "shape-rectangle"),
        Shape::Rounded => (regular::SHAPE_ROUNDED, "shape-rounded"),
        Shape::Oval => (regular::SHAPE_OVAL, "shape-oval"),
        Shape::Triangle => (regular::SHAPE_TRIANGLE, "shape-triangle"),
        Shape::Diamond => (regular::SHAPE_DIAMOND, "shape-diamond"),
        Shape::Hexagon => (regular::SHAPE_HEXAGON, "shape-hexagon"),
        Shape::Pentagon => (regular::SHAPE_PENTAGON, "shape-pentagon"),
        Shape::Chevron => (regular::SHAPE_CHEVRON, "shape-chevron"),
        Shape::Arrow => (regular::SHAPE_ARROW, "shape-arrow"),
        Shape::ArrowLeft => (regular::SHAPE_ARROW_LEFT, "shape-arrow-left"),
        Shape::ArrowUp => (regular::SHAPE_ARROW_UP, "shape-arrow-up"),
        Shape::ArrowDown => (regular::SHAPE_ARROW_DOWN, "shape-arrow-down"),
        Shape::ArrowBoth => (regular::SHAPE_ARROW_BOTH, "shape-arrow-both"),
        Shape::RightTriangle => (regular::SHAPE_RIGHT_TRIANGLE, "shape-right-triangle"),
        Shape::Parallelogram => (regular::SHAPE_PARALLELOGRAM, "shape-parallelogram"),
        Shape::Trapezoid => (regular::SHAPE_TRAPEZOID, "shape-trapezoid"),
        Shape::Octagon => (regular::SHAPE_OCTAGON, "shape-octagon"),
        Shape::Plus => (regular::SHAPE_PLUS, "shape-plus"),
        Shape::Star => (regular::SHAPE_STAR, "shape-star"),
        Shape::Callout => (regular::SHAPE_CALLOUT, "shape-callout"),
        Shape::BraceLeft => (regular::SHAPE_BRACE_LEFT, "shape-brace-left"),
        Shape::BraceRight => (regular::SHAPE_BRACE_RIGHT, "shape-brace-right"),
        Shape::BracketLeft => (regular::SHAPE_BRACKET_LEFT, "shape-bracket-left"),
        Shape::BracketRight => (regular::SHAPE_BRACKET_RIGHT, "shape-bracket-right"),
    }
}

pub fn shape_icon(shape: Shape) -> &'static str {
    about(shape).0
}

pub fn shape_name(shape: Shape) -> SharedString {
    tr(about(shape).1)
}
