//! The forms that a text can have, and the ways that go around them.

/// What the outline of a text is, in the words of the format.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Shape {
    Rectangle,
    Rounded,
    Oval,
    Triangle,
    Diamond,
    Hexagon,
    Pentagon,
    Chevron,
    Arrow,
    ArrowLeft,
    ArrowUp,
    ArrowDown,
    ArrowBoth,
    RightTriangle,
    Parallelogram,
    Trapezoid,
    Octagon,
    Plus,
    Star,
    Callout,
    BraceLeft,
    BraceRight,
    BracketLeft,
    BracketRight,
}

pub type Point = (f32, f32);

/// One piece of an outline, from where the last one ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Line(Point),
    /// With the two points that bend it.
    Curve(Point, Point, Point),
}

/// A way around, which a brace and a bracket leave open.
#[derive(Clone, Debug, PartialEq)]
pub struct Outline {
    pub start: Point,
    pub steps: Vec<Step>,
    pub is_open: bool,
}

impl Outline {
    /// The same in a mirror: from left to right, and from top to bottom.
    pub(crate) fn mirrored(
        mut self,
        (across, down): (bool, bool),
        width: f32,
        height: f32,
    ) -> Self {
        let go = |point: &mut Point| {
            if across {
                point.0 = width - point.0;
            }
            if down {
                point.1 = height - point.1;
            }
        };
        go(&mut self.start);
        for step in &mut self.steps {
            match step {
                Step::Line(to) => go(to),
                Step::Curve(first, second, to) => [first, second, to].into_iter().for_each(go),
            }
        }
        self
    }
}

/// How much of a shape its words leave free at each side.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Margins {
    pub top: f32,
    pub side: f32,
    pub bottom: f32,
}

/// How far the handles of a quarter of an ellipse reach.
const REACH: f32 = 0.552_285;
/// What its words leave free without a `margin`.
pub const PAD: f32 = 6.;

impl Shape {
    pub const ALL: [Self; 24] = [
        Self::Rectangle,
        Self::Rounded,
        Self::Oval,
        Self::Triangle,
        Self::Diamond,
        Self::Hexagon,
        Self::Pentagon,
        Self::Chevron,
        Self::Arrow,
        Self::ArrowLeft,
        Self::ArrowUp,
        Self::ArrowDown,
        Self::ArrowBoth,
        Self::RightTriangle,
        Self::Parallelogram,
        Self::Trapezoid,
        Self::Octagon,
        Self::Plus,
        Self::Star,
        Self::Callout,
        Self::BraceLeft,
        Self::BraceRight,
        Self::BracketLeft,
        Self::BracketRight,
    ];

    pub const NAMES: [&str; 24] = folio_format::SHAPES;

    pub fn name(self) -> &'static str {
        Self::NAMES[self as usize]
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|shape| shape.name() == name)
    }

    /// It is only a line, and nothing is inside it.
    pub fn is_open(self) -> bool {
        matches!(
            self,
            Self::BraceLeft | Self::BraceRight | Self::BracketLeft | Self::BracketRight
        )
    }

    /// How long its point is.
    pub fn depth(self, width: f32, height: f32) -> f32 {
        match self {
            Self::Hexagon
            | Self::Pentagon
            | Self::Chevron
            | Self::Parallelogram
            // A high one keeps half of its width for its words.
            | Self::Trapezoid => (height * 0.35).min(width / 4.),
            Self::Octagon | Self::Plus => width.min(height) * 0.3,
            Self::Arrow | Self::ArrowLeft | Self::ArrowBoth => (height / 2.).min(width / 2.),
            Self::ArrowUp | Self::ArrowDown => (width / 2.).min(height / 2.),
            _ => 0.,
        }
    }

    /// Around a room of this size, from its corner at the top left. The corners of a rounded one
    /// can have a size, and otherwise they are a part of the room.
    pub fn outline(self, w: f32, h: f32, corner: Option<f32>) -> Outline {
        let d = self.depth(w, h);
        // The two sides of the shaft of an arrow.
        let shaft = |side: f32| (side * 0.25, side * 0.75);
        let points = match self {
            Self::Rectangle => vec![(0., 0.), (w, 0.), (w, h), (0., h)],
            Self::Rounded => {
                let least = w.min(h);
                return rounded(w, h, corner.unwrap_or(least * 0.2).min(least / 2.));
            }
            Self::Oval => return rounded_by(w, h, (w / 2., h / 2.)),
            Self::Triangle => vec![(w / 2., 0.), (w, h), (0., h)],
            Self::Diamond => vec![(w / 2., 0.), (w, h / 2.), (w / 2., h), (0., h / 2.)],
            Self::Hexagon => vec![
                (d, 0.),
                (w - d, 0.),
                (w, h / 2.),
                (w - d, h),
                (d, h),
                (0., h / 2.),
            ],
            Self::Pentagon => vec![(0., 0.), (w - d, 0.), (w, h / 2.), (w - d, h), (0., h)],
            Self::Chevron => vec![
                (0., 0.),
                (w - d, 0.),
                (w, h / 2.),
                (w - d, h),
                (0., h),
                (d, h / 2.),
            ],
            Self::Arrow | Self::ArrowLeft => {
                let (a, b) = shaft(h);
                let points = vec![
                    (0., a),
                    (w - d, a),
                    (w - d, 0.),
                    (w, h / 2.),
                    (w - d, h),
                    (w - d, b),
                    (0., b),
                ];
                let turn = |(x, y)| {
                    if self == Self::Arrow {
                        (x, y)
                    } else {
                        (w - x, y)
                    }
                };
                points.into_iter().map(turn).collect()
            }
            Self::ArrowUp | Self::ArrowDown => {
                let (a, b) = shaft(w);
                let points = vec![
                    (a, h),
                    (a, d),
                    (0., d),
                    (w / 2., 0.),
                    (w, d),
                    (b, d),
                    (b, h),
                ];
                let turn = |(x, y)| {
                    if self == Self::ArrowUp {
                        (x, y)
                    } else {
                        (x, h - y)
                    }
                };
                points.into_iter().map(turn).collect()
            }
            Self::ArrowBoth => {
                let (a, b) = shaft(h);
                vec![
                    (0., h / 2.),
                    (d, 0.),
                    (d, a),
                    (w - d, a),
                    (w - d, 0.),
                    (w, h / 2.),
                    (w - d, h),
                    (w - d, b),
                    (d, b),
                    (d, h),
                ]
            }
            Self::RightTriangle => vec![(0., 0.), (w, h), (0., h)],
            Self::Parallelogram => vec![(d, 0.), (w, 0.), (w - d, h), (0., h)],
            Self::Trapezoid => vec![(d, 0.), (w - d, 0.), (w, h), (0., h)],
            Self::Octagon => vec![
                (d, 0.),
                (w - d, 0.),
                (w, d),
                (w, h - d),
                (w - d, h),
                (d, h),
                (0., h - d),
                (0., d),
            ],
            Self::Plus => vec![
                (d, 0.),
                (w - d, 0.),
                (w - d, d),
                (w, d),
                (w, h - d),
                (w - d, h - d),
                (w - d, h),
                (d, h),
                (d, h - d),
                (0., h - d),
                (0., d),
                (d, d),
            ],
            Self::Star => star(w, h),
            Self::Callout => {
                let low = h * BODY;
                vec![
                    (0., 0.),
                    (w, 0.),
                    (w, low),
                    (w * 0.42, low),
                    (w * 0.18, h),
                    (w * 0.22, low),
                    (0., low),
                ]
            }
            Self::BraceLeft => return brace(w, h, |x| x),
            Self::BraceRight => return brace(w, h, |x| w - x),
            Self::BracketLeft => vec![(w, 0.), (0., 0.), (0., h), (w, h)],
            Self::BracketRight => vec![(0., 0.), (w, 0.), (w, h), (0., h)],
        };
        let mut points = points.into_iter();
        Outline {
            start: points.next().unwrap_or_default(),
            steps: points.map(Step::Line).collect(),
            is_open: self.is_open(),
        }
    }

    /// Where its words go in a room of this size, with so much around them.
    pub fn margins(self, width: f32, height: f32, pad: f32) -> Margins {
        let d = self.depth(width, height);
        let (top, side, bottom) = match self {
            Self::Rectangle | Self::Rounded => (pad, pad + 2., pad),
            Self::Oval | Self::Octagon => (height * 0.146, width * 0.146, height * 0.146),
            Self::Triangle => (height * 0.45, width * 0.25, pad),
            Self::Diamond => (height * 0.25, width * 0.25, height * 0.25),
            Self::Hexagon | Self::Pentagon | Self::Parallelogram | Self::Trapezoid => {
                (pad, d / 2. + pad, pad)
            }
            Self::Chevron => (pad, d + 2., pad),
            Self::Arrow | Self::ArrowLeft | Self::ArrowBoth => {
                (height * 0.25, d / 2., height * 0.25)
            }
            Self::ArrowUp => (d / 2., width * 0.25, pad),
            Self::ArrowDown => (pad, width * 0.25, d / 2.),
            Self::RightTriangle => (height * 0.45, pad, pad),
            Self::Plus => (d, pad, d),
            Self::Star => (height * 0.36, width * 0.26, height * 0.26),
            Self::Callout => (pad, pad + 2., height * (1. - BODY) + pad),
            Self::BraceLeft | Self::BraceRight => (pad, width * 0.55, pad),
            Self::BracketLeft | Self::BracketRight => (pad, pad, pad),
        };
        Margins { top, side, bottom }
    }
}

/// How much of a callout is its box. Below that is its point.
const BODY: f32 = 0.78;

/// With five points, which touch all sides of the room.
fn star(w: f32, h: f32) -> Vec<Point> {
    let (sin, cos) = (54_f32.to_radians().sin(), 18_f32.to_radians().cos());
    let at = |index: u8| {
        let angle = (f32::from(index) * 36. - 90.).to_radians();
        let far = if index.is_multiple_of(2) { 1. } else { 0.382 };
        let (x, y) = (angle.cos() * far, angle.sin() * far);
        ((x / cos + 1.) / 2. * w, (y + 1.) / (1. + sin) * h)
    };
    (0..10).map(at).collect()
}

/// `{`, or with another `x` the other one.
fn brace(w: f32, h: f32, x: impl Fn(f32) -> f32) -> Outline {
    let (m, r) = (w / 2., (w / 2.).min(h / 4.));
    let (near, half) = (r * (1. - REACH), h / 2.);
    Outline {
        start: (x(w), 0.),
        steps: vec![
            Step::Curve((x(w - m * REACH), 0.), (x(m), near), (x(m), r)),
            Step::Line((x(m), half - r)),
            Step::Curve((x(m), half - near), (x(m * REACH), half), (x(0.), half)),
            Step::Curve((x(m * REACH), half), (x(m), half + near), (x(m), half + r)),
            Step::Line((x(m), h - r)),
            Step::Curve((x(m), h - near), (x(w - m * REACH), h), (x(w), h)),
        ],
        is_open: true,
    }
}

fn rounded(w: f32, h: f32, by: f32) -> Outline {
    rounded_by(w, h, (by, by))
}

/// A rectangle whose corners are quarters of an ellipse. If they are large, it is one.
fn rounded_by(w: f32, h: f32, (a, b): Point) -> Outline {
    let (ha, hb) = (a * (1. - REACH), b * (1. - REACH));
    Outline {
        start: (a, 0.),
        steps: vec![
            Step::Line((w - a, 0.)),
            Step::Curve((w - ha, 0.), (w, hb), (w, b)),
            Step::Line((w, h - b)),
            Step::Curve((w, h - hb), (w - ha, h), (w - a, h)),
            Step::Line((a, h)),
            Step::Curve((ha, h), (0., h - hb), (0., h - b)),
            Step::Line((0., b)),
            Step::Curve((0., hb), (ha, 0.), (a, 0.)),
        ],
        is_open: false,
    }
}
