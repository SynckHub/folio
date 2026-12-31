//! What moves on a slide, in the words of PowerPoint: the numbers of its effects, and what each
//! of them does there.

use std::fmt::Write;

use slide_format::motion::{Act, Effect, MotionLook, Play, Repeat, Transition, Way};

/// What the program has since 2010 and since 2015.
pub const LATER: &str = "http://schemas.microsoft.com/office/powerpoint/2010/main";
pub const LATEST: &str = "http://schemas.microsoft.com/office/powerpoint/2015/09/main";
const CHOICE: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";

pub fn milliseconds(seconds: f32) -> u32 {
    (seconds * 1000.).round().max(0.) as u32
}

pub fn class(act: Act) -> &'static str {
    match act {
        Act::Enter => "entr",
        Act::Emphasis => "emph",
        Act::Move => "path",
        Act::Exit => "exit",
    }
}

/// The numbers of the ways.
pub const WAYS: [(Way, u32); 16] = [
    (Way::Top, 1),
    (Way::Right, 2),
    (Way::TopRight, 3),
    (Way::Bottom, 4),
    (Way::Vertical, 5),
    (Way::BottomRight, 6),
    (Way::Left, 8),
    (Way::TopLeft, 9),
    (Way::Horizontal, 10),
    (Way::BottomLeft, 12),
    (Way::In, 16),
    (Way::Vertical, 21),
    (Way::Horizontal, 26),
    (Way::Out, 32),
    (Way::VerticalOut, 37),
    (Way::HorizontalOut, 42),
];

/// The effects with the numbers that they have there. Of several for one the first is written.
pub const ENTRANCES: [(u32, Effect); 28] = [
    (1, Effect::Appear),
    (2, Effect::Fly),
    (3, Effect::Blinds),
    (4, Effect::Box),
    (5, Effect::Checkerboard),
    (6, Effect::Circle),
    (8, Effect::Diamond),
    (9, Effect::Dissolve),
    (10, Effect::Fade),
    (12, Effect::Peek),
    (13, Effect::Plus),
    (14, Effect::Bars),
    (15, Effect::Spiral),
    (16, Effect::Split),
    (17, Effect::Stretch),
    (18, Effect::Strips),
    (45, Effect::Swivel),
    (19, Effect::Swivel),
    (20, Effect::Wedge),
    (21, Effect::Wheel),
    (22, Effect::Wipe),
    (23, Effect::Zoom),
    (53, Effect::Zoom),
    (26, Effect::Bounce),
    (31, Effect::Grow),
    (42, Effect::Float),
    (47, Effect::Float),
    (56, Effect::Flip),
];

pub const STRESSES: [(u32, Effect); 12] = [
    (1, Effect::Fill),
    (3, Effect::Color),
    (6, Effect::Scale),
    (8, Effect::Spin),
    (9, Effect::Transparent),
    (24, Effect::Darken),
    (25, Effect::Desaturate),
    (26, Effect::Pulse),
    (30, Effect::Lighten),
    (32, Effect::Teeter),
    (34, Effect::Wave),
    (35, Effect::Flash),
];

/// Our parts come back from where they went, and there they go on in the same direction.
pub fn turned(effect: Effect, way: Way) -> Way {
    use Effect::*;
    if !matches!(
        effect,
        Wipe | Split | Circle | Box | Diamond | Plus | Strips
    ) {
        return way;
    }
    match way {
        Way::Left => Way::Right,
        Way::Right => Way::Left,
        Way::Top => Way::Bottom,
        Way::Bottom => Way::Top,
        Way::TopLeft => Way::BottomRight,
        Way::TopRight => Way::BottomLeft,
        Way::BottomLeft => Way::TopRight,
        Way::BottomRight => Way::TopLeft,
        Way::In => Way::Out,
        Way::Out => Way::In,
        Way::Vertical => Way::VerticalOut,
        Way::VerticalOut => Way::Vertical,
        Way::Horizontal => Way::HorizontalOut,
        Way::HorizontalOut => Way::Horizontal,
        Way::Black => way,
    }
}

fn numbers(act: Act, look: &MotionLook, way: Option<Way>) -> (u32, u32) {
    let find = |all: &[(u32, Effect)]| {
        let found = all.iter().find(|(_, effect)| *effect == look.effect);
        found.map_or(0, |(number, _)| *number)
    };
    let kind = match act {
        Act::Move => 0,
        Act::Emphasis => find(&STRESSES),
        Act::Enter | Act::Exit => match (look.effect, way) {
            (Effect::Float, Some(Way::Top)) => 47,
            (Effect::Zoom, Some(Way::In)) => 53,
            _ => find(&ENTRANCES),
        },
    };
    let is_split = look.effect == Effect::Split;
    let way = match look.effect {
        Effect::Wheel => look.amount() as u32,
        Effect::Float => 0,
        Effect::Fill | Effect::Color => 2,
        _ => {
            let found = WAYS.iter().find(|(own, number)| {
                Some(*own) == way && (!is_split || !matches!(number, 5 | 10))
            });
            found.map_or(0, |(_, number)| *number)
        }
    };
    (kind, way)
}

/// The words with which it says what is seen first.
fn filter(effect: Effect, way: Option<Way>, amount: f32) -> Option<String> {
    let side = || match way {
        Some(Way::Left) => "left",
        Some(Way::Right) => "right",
        Some(Way::Top) => "up",
        _ => "down",
    };
    let inside = || if way == Some(Way::Out) { "out" } else { "in" };
    let along = || match way {
        Some(Way::Vertical) => "vertical",
        _ => "horizontal",
    };
    Some(match effect {
        Effect::Wipe => format!("wipe({})", side()),
        Effect::Split => format!(
            "barn({})",
            match way {
                Some(Way::Horizontal) => "inHorizontal",
                Some(Way::HorizontalOut) => "outHorizontal",
                Some(Way::VerticalOut) => "outVertical",
                _ => "inVertical",
            }
        ),
        Effect::Circle => format!("circle({})", inside()),
        Effect::Box => format!("box({})", inside()),
        Effect::Diamond => format!("diamond({})", inside()),
        Effect::Plus => format!("plus({})", inside()),
        Effect::Wheel => format!("wheel({amount})"),
        Effect::Wedge => "wedge".into(),
        Effect::Bars => format!("randombar({})", along()),
        Effect::Blinds => format!("blinds({})", along()),
        Effect::Checkerboard => match way {
            Some(Way::Vertical) => "checkerboard(down)".into(),
            _ => "checkerboard(across)".into(),
        },
        // It says where they go, and not where they come from.
        Effect::Strips => match way {
            Some(Way::TopLeft) => "strips(downRight)".into(),
            Some(Way::TopRight) => "strips(downLeft)".into(),
            Some(Way::BottomRight) => "strips(upLeft)".into(),
            _ => "strips(upRight)".into(),
        },
        Effect::Dissolve => "dissolve".into(),
        _ => return None,
    })
}

/// Something on a slide that an effect is about.
#[derive(Clone, Debug)]
pub struct Target {
    pub id: u32,
    /// It is a form or a text, and not a picture, a table, a line or a group.
    pub is_form: bool,
    /// It has a ground or an outline.
    pub is_framed: bool,
}

/// One effect with everything that it is about. The first one is what a paragraph is of.
pub struct Step<'a> {
    pub play: &'a Play,
    pub targets: Vec<Target>,
    /// The lines of its paragraph that have words, if it is only one.
    pub lines: Option<Vec<usize>>,
    pub color: Option<[u8; 3]>,
}

/// The effects while they are written.
#[derive(Default)]
struct Scribe {
    id: u32,
    /// Which effects of which forms are one there, and how it is told.
    builds: Vec<(u32, bool, Act, MotionLook)>,
    told: String,
}

/// From where to where something changes, and how.
struct Change<'a> {
    name: &'a str,
    from: String,
    to: String,
    formula: Option<String>,
    length: u32,
    delay: u32,
}

impl Change<'_> {
    fn new(name: &str, from: impl Into<String>, to: impl Into<String>, length: u32) -> Change<'_> {
        Change {
            name,
            from: from.into(),
            to: to.into(),
            formula: None,
            length,
            delay: 0,
        }
    }
}

impl Scribe {
    fn id(&mut self) -> u32 {
        self.id += 1;
        self.id
    }

    /// What is told about when a part of an effect happens, and to what.
    fn how(&mut self, on: &str, words: &str, delay: u32, names: &[&str]) -> String {
        let id = self.id();
        let time = match delay {
            0 => format!(r#"<p:cTn id="{id}" {words}/>"#),
            _ => format!(
                r#"<p:cTn id="{id}" {words}><p:stCondLst><p:cond delay="{delay}"/></p:stCondLst></p:cTn>"#
            ),
        };
        let names = names
            .iter()
            .map(|name| format!("<p:attrName>{name}</p:attrName>"));
        let names = names.collect::<String>();
        let names = match names.is_empty() {
            true => names,
            false => format!("<p:attrNameLst>{names}</p:attrNameLst>"),
        };
        format!("{time}<p:tgtEl><p:spTgt {on}</p:tgtEl>{names}")
    }

    fn set(&mut self, on: &str, name: &str, value: &str, words: &str, delay: u32) -> String {
        let how = self.how(on, words, delay, &[name]);
        format!(r#"<p:set><p:cBhvr>{how}</p:cBhvr><p:to><p:strVal val="{value}"/></p:to></p:set>"#)
    }

    fn see(&mut self, on: &str, is_exit: bool, filter: &str, words: &str, delay: u32) -> String {
        let how = self.how(on, words, delay, &[]);
        let way = if is_exit { "out" } else { "in" };
        format!(
            r#"<p:animEffect transition="{way}" filter="{filter}"><p:cBhvr>{how}</p:cBhvr></p:animEffect>"#
        )
    }

    fn change(&mut self, on: &str, change: &Change) -> String {
        let words = format!(r#"dur="{}" fill="hold""#, change.length.max(1));
        let how = self.how(on, &words, change.delay, &[change.name]);
        let value = |text: &str| match text.parse::<f32>() {
            Ok(_) => format!(r#"<p:val><p:fltVal val="{text}"/></p:val>"#),
            Err(_) => format!(r#"<p:val><p:strVal val="{text}"/></p:val>"#),
        };
        let formula = change.formula.as_ref();
        let formula = formula.map(|formula| format!(r#" fmla="{formula}""#));
        format!(
            r#"<p:anim calcmode="lin" valueType="num"><p:cBhvr additive="base">{how}</p:cBhvr><p:tavLst><p:tav tm="0"{}>{}</p:tav><p:tav tm="100000">{}</p:tav></p:tavLst></p:anim>"#,
            formula.unwrap_or_default(),
            value(&change.from),
            value(&change.to),
        )
    }

    fn turn(&mut self, on: &str, degrees: f32, length: u32, delay: u32) -> String {
        let words = format!(r#"dur="{}" fill="hold""#, length.max(1));
        let how = self.how(on, &words, delay, &["r"]);
        let by = (degrees * 60_000.).round();
        format!(r#"<p:animRot by="{by}"><p:cBhvr>{how}</p:cBhvr></p:animRot>"#)
    }

    fn size(&mut self, on: &str, words: &str, delay: u32, by: (f32, f32), is_to: bool) -> String {
        let how = self.how(on, words, delay, &[]);
        let tag = if is_to { "to" } else { "by" };
        let (x, y) = ((by.0 * 1000.).round(), (by.1 * 1000.).round());
        format!(r#"<p:animScale><p:cBhvr>{how}</p:cBhvr><p:{tag} x="{x}" y="{y}"/></p:animScale>"#)
    }

    /// How something comes, or how it goes, which is the same the other way round.
    fn come(&mut self, on: &str, act: Act, look: &MotionLook, way: Option<Way>) -> String {
        use Effect::*;
        let is_exit = act == Act::Exit;
        let length = milliseconds(look.seconds);
        let words = format!(r#"dur="{}""#, length.max(1));
        let mut out = String::new();
        if !is_exit {
            out += &self.set(
                on,
                "style.visibility",
                "visible",
                r#"dur="1" fill="hold""#,
                0,
            );
        }
        // Each part from what it has at first to what it has in the end.
        let (x, y) = way.unwrap_or(Way::In).side();
        let same = |name: &'static str| (name, format!("#{name}"));
        let mut parts: Vec<(&'static str, String)> = Vec::new();
        let mut fades = false;
        match look.effect {
            Fade => fades = true,
            Fly => {
                let far = |side: f32, name: &'static str, length: &str| match side {
                    side if side < 0. => (name, format!("0-#{length}/2")),
                    side if side > 0. => (name, format!("1+#{length}/2")),
                    _ => same(name),
                };
                parts = vec![far(x, "ppt_x", "ppt_w"), far(y, "ppt_y", "ppt_h")];
            }
            Float => {
                fades = true;
                let sign = if y < 0. { "-" } else { "+" };
                parts = vec![same("ppt_x"), ("ppt_y", format!("#ppt_y{sign}.1"))];
            }
            Peek => {
                let sign = if x + y < 0. { "-" } else { "+" };
                parts.push(match x == 0. {
                    true => ("ppt_y", format!("#ppt_y{sign}#ppt_h*1.125000")),
                    false => ("ppt_x", format!("#ppt_x{sign}#ppt_w*1.125000")),
                });
                // What comes from below shows its upper edge first.
                let filter = match (way, is_exit) {
                    (Some(Way::Left), false) | (Some(Way::Right), true) => "wipe(right)",
                    (Some(Way::Right), false) | (Some(Way::Left), true) => "wipe(left)",
                    (Some(Way::Top), false) | (Some(Way::Bottom), true) => "wipe(down)",
                    _ => "wipe(up)",
                };
                out += &self.see(on, is_exit, filter, &words, 0);
            }
            Zoom => {
                fades = true;
                parts = match way {
                    Some(Way::Out) => {
                        vec![("ppt_w", "4*#ppt_w".into()), ("ppt_h", "4*#ppt_h".into())]
                    }
                    _ => vec![("ppt_w", "0".into()), ("ppt_h", "0".into())],
                };
            }
            Grow => {
                fades = true;
                parts = vec![
                    ("ppt_w", "0".into()),
                    ("ppt_h", "0".into()),
                    ("style.rotation", "90".into()),
                ];
            }
            Flip => {
                fades = true;
                parts = vec![("ppt_w", "0".into()), same("ppt_h")];
            }
            Stretch => {
                let place = |side: f32, name: &'static str, length: &str| match side {
                    side if side < 0. => (name, format!("#{name}-#{length}/2")),
                    side if side > 0. => (name, format!("#{name}+#{length}/2")),
                    _ => same(name),
                };
                let sized = |side: f32, name: &'static str| match side {
                    0. => same(name),
                    _ => (name, "0".into()),
                };
                parts = vec![
                    place(x, "ppt_x", "ppt_w"),
                    place(y, "ppt_y", "ppt_h"),
                    sized(x, "ppt_w"),
                    sized(y, "ppt_h"),
                ];
            }
            Swivel => {
                fades = true;
                let formula = "#ppt_w*sin(2.5*pi*$)";
                out += &self.formula(on, is_exit, "ppt_w", formula, (0., 1.), length, 0);
            }
            Spiral => {
                parts = vec![("ppt_w", "0".into()), ("ppt_h", "0".into())];
                for (name, formula) in [
                    (
                        "ppt_x",
                        "#ppt_x+(cos(-2*pi*(1-$))*-#ppt_x-sin(-2*pi*(1-$))*(1-#ppt_y))*(1-$)",
                    ),
                    (
                        "ppt_y",
                        "#ppt_y+(sin(-2*pi*(1-$))*-#ppt_x+cos(-2*pi*(1-$))*(1-#ppt_y))*(1-$)",
                    ),
                ] {
                    out += &self.formula(on, is_exit, name, formula, (0., 1.), length, 0);
                }
            }
            Bounce => out += &self.bounce(on, is_exit, look.seconds / 2.),
            _ => {}
        }
        for (name, from) in parts {
            let to = match name {
                "style.rotation" => "0".into(),
                _ => format!("#{name}"),
            };
            out += &match is_exit {
                false => self.change(on, &Change::new(name, from, to, length)),
                true => {
                    let plain = |text: String| text.replace('#', "");
                    self.change(on, &Change::new(name, plain(to), plain(from), length))
                }
            };
        }
        if fades {
            out += &self.see(on, is_exit, "fade", &words, 0);
        }
        if let Some(filter) = filter(look.effect, way, look.amount()) {
            out += &self.see(on, is_exit, &filter, &words, 0);
        }
        if is_exit {
            let words = r#"dur="1" fill="hold""#;
            let last = length.saturating_sub(1);
            out += &self.set(on, "style.visibility", "hidden", words, last);
        }
        out
    }

    #[expect(clippy::too_many_arguments, reason = "each is one word of the effect")]
    fn formula(
        &mut self,
        on: &str,
        is_exit: bool,
        name: &str,
        formula: &str,
        (from, to): (f32, f32),
        length: u32,
        delay: u32,
    ) -> String {
        let (from, to, formula) = match is_exit {
            false => (from, to, formula.to_owned()),
            true => (to, from, formula.replace('#', "")),
        };
        let change = Change {
            formula: Some(formula),
            delay,
            ..Change::new(name, from.to_string(), to.to_string(), length)
        };
        self.change(on, &change)
    }

    /// Four jumps, each a third as high as the one before it.
    fn bounce(&mut self, on: &str, is_exit: bool, by: f32) -> String {
        let at = |milliseconds: f32| (milliseconds * by).round() as u32;
        let mut out = String::new();
        let jumps = [
            (0., 664., 3, 0.5),
            (664., 664., 9, 0.),
            (1324., 332., 27, 0.),
            (1656., 164., 81, 0.),
        ];
        let whole = 1834. + 166.;
        for (start, length, height, from) in jumps {
            let start = if is_exit {
                whole - start - length
            } else {
                start
            };
            let formula = format!("#ppt_y-sin(pi*$)/{height}");
            let span = (from, 1.);
            out += &self.formula(on, is_exit, "ppt_y", &formula, span, at(length), at(start));
        }
        if is_exit {
            let mut away = Change::new("ppt_x", "ppt_x", "ppt_x-0.25", at(1822.));
            away.delay = at(178.);
            out += &self.change(on, &away);
            let words = format!(r#"dur="{}""#, at(580.));
            return out + &self.see(on, true, "fade", &words, at(1420.));
        }
        let along = Change::new("ppt_x", "#ppt_x-0.25", "#ppt_x", at(1822.));
        out += &self.change(on, &along);
        let words = format!(r#"dur="{}""#, at(580.));
        out += &self.see(on, false, "wipe(down)", &words, 0);
        // It gets flat where it touches the ground.
        for (start, flat) in [(650., 60.), (1312., 80.), (1642., 90.), (1808., 95.)] {
            let words = format!(r#"dur="{}""#, at(26.).max(1));
            out += &self.size(on, &words, at(start), (100., flat), true);
            let words = format!(r#"dur="{}" decel="50000""#, at(166.).max(1));
            out += &self.size(on, &words, at(start + 26.), (100., 100.), true);
        }
        out
    }

    fn paint(&mut self, on: &str, name: &str, words: &str, color: &str, is_text: bool) -> String {
        let how = self.how(on, words, 0, &[name]);
        let over = if is_text {
            r#" override="childStyle""#
        } else {
            ""
        };
        let space = if color.starts_with("<p:by>") {
            "hsl"
        } else {
            "rgb"
        };
        format!(
            r#"<p:animClr clrSpc="{space}" dir="cw"><p:cBhvr{over}>{how}</p:cBhvr>{color}</p:animClr>"#
        )
    }

    fn stress(&mut self, on: &str, look: &MotionLook, color: Option<[u8; 3]>) -> String {
        use Effect::*;
        let length = milliseconds(look.seconds).max(1);
        let hold = format!(r#"dur="{length}" fill="hold""#);
        let share = |part: f32| ((length as f32 * part).round() as u32).max(1);
        let to = || {
            let [red, green, blue] = color.unwrap_or_default();
            format!(r#"<p:to><a:srgbClr val="{red:02X}{green:02X}{blue:02X}"/></p:to>"#)
        };
        match look.effect {
            Pulse => {
                let words = format!(r#"dur="{length}" tmFilter="0, 0; .2, .5; .8, .5; 1, 0""#);
                let half = format!(r#"dur="{}" autoRev="1" fill="hold""#, share(0.5));
                self.see(on, true, "fade", &words, 0)
                    + &self.size(on, &half, 0, (105., 105.), false)
            }
            Scale => {
                let by = look.amount();
                self.size(on, &hold, 0, (by, by), false)
            }
            Spin => self.turn(on, look.amount(), length, 0),
            Teeter => {
                let swings = [
                    (2., 0.1, 0.),
                    (-4., 0.2, 0.2),
                    (4., 0.2, 0.4),
                    (-4., 0.2, 0.6),
                ];
                let swings = swings.into_iter().chain([(2., 0.2, 0.8)]);
                let swings = swings.map(|(by, length, delay)| {
                    self.turn(on, by, share(length), share(delay) * u32::from(delay > 0.))
                });
                swings.collect()
            }
            Flash => {
                let how = self.how(on, &hold, 0, &["style.visibility"]);
                format!(
                    r#"<p:anim calcmode="discrete" valueType="str"><p:cBhvr>{how}</p:cBhvr><p:tavLst><p:tav tm="0"><p:val><p:strVal val="hidden"/></p:val></p:tav><p:tav tm="50000"><p:val><p:strVal val="visible"/></p:val></p:tav></p:tavLst></p:anim>"#
                )
            }
            Wave => {
                let words = format!(
                    r#"dur="{}" accel="50000" decel="50000" autoRev="1" fill="hold""#,
                    share(0.5)
                );
                self.path(on, "M 0 0 L 0 -0.07213", &words)
                    + &self.turn(on, 25., share(0.25), 0)
                    + &self.turn(on, -25., share(0.25), share(0.25))
                    + &self.turn(on, -25., share(0.25), share(0.5))
                    + &self.turn(on, 25., share(0.25), share(0.75))
            }
            Transparent => {
                let opacity = 1. - look.amount().min(100.) / 100.;
                let words = r#"dur="indefinite""#;
                let set = self.set(on, "style.opacity", &format!("{opacity}"), words, 0);
                let how = self.how(on, words, 0, &[]);
                format!(
                    r#"{set}<p:animEffect filter="image" prLst="opacity: {opacity}"><p:cBhvr rctx="IE">{how}</p:cBhvr></p:animEffect>"#
                )
            }
            Color => self.paint(on, "style.color", &hold, &to(), true),
            Fill => {
                self.paint(on, "fillcolor", &hold, &to(), false)
                    + &self.set(on, "fill.type", "solid", &hold, 0)
                    + &self.set(on, "fill.on", "true", &hold, 0)
            }
            _ => {
                let (saturation, light) = match look.effect {
                    Darken => (-12_549, -25_098),
                    Lighten => (12_549, 25_098),
                    _ => (-70_588, 0),
                };
                let by = format!(r#"<p:by><p:hsl h="0" s="{saturation}" l="{light}"/></p:by>"#);
                self.paint(on, "style.color", &hold, &by, true)
                    + &self.paint(on, "fillcolor", &hold, &by, false)
                    + &self.paint(on, "stroke.color", &hold, &by, false)
                    + &self.set(on, "fill.type", "solid", &hold, 0)
            }
        }
    }

    fn path(&mut self, on: &str, path: &str, words: &str) -> String {
        let how = self.how(on, words, 0, &["ppt_x", "ppt_y"]);
        format!(
            r#"<p:animMotion origin="layout" path="{path}" pathEditMode="relative"><p:cBhvr>{how}</p:cBhvr></p:animMotion>"#
        )
    }

    /// Which effect of a form it is, from zero.
    fn build(&mut self, step: &Step, target: &Target) -> usize {
        let (act, look) = (step.play.act, &step.play.look);
        let is_list = step.lines.is_some();
        let own = |build: &&(u32, bool, Act, MotionLook)| build.0 == target.id;
        let known = self.builds.iter().filter(own);
        let known = known
            .into_iter()
            .position(|build| is_list && build.1 && (build.2, &build.3) == (act, look));
        known.unwrap_or_else(|| {
            let count = self.builds.iter().filter(own).count();
            self.builds.push((target.id, is_list, act, look.clone()));
            let list = if is_list { r#" build="p""# } else { "" };
            let ground = if target.is_framed {
                r#" animBg="1""#
            } else {
                ""
            };
            write!(
                self.told,
                r#"<p:bldP spid="{}" grpId="{count}"{list}{ground}/>"#,
                target.id
            )
            .unwrap();
            count
        })
    }

    /// One effect of one form or one line of its words.
    fn effect(
        &mut self,
        step: &Step,
        target: &Target,
        on: &str,
        node: &str,
        delay: u32,
        height: f32,
    ) -> String {
        let (act, look) = (step.play.act, &step.play.look);
        let way = look.way(Some(act));
        let way = match act {
            Act::Exit => way.map(|way| turned(look.effect, way)),
            _ => way,
        };
        let (kind, own_way) = numbers(act, look, way);
        let id = self.id();
        let build = target.is_form.then(|| self.build(step, target));
        let build = build.map(|build| format!(r#" grpId="{build}""#));
        let repeat = match look.repeat {
            Repeat::Times(1) => String::new(),
            Repeat::Times(times) => format!(r#" repeatCount="{}""#, u32::from(times) * 1000),
            Repeat::Always => r#" repeatCount="indefinite""#.into(),
        };
        let inside = match act {
            Act::Enter | Act::Exit => self.come(on, act, look, way),
            Act::Emphasis => self.stress(on, look, step.color),
            Act::Move => {
                let mut path = "M 0 0".to_owned();
                for (x, y) in &look.path {
                    let short = |part: f32| (part * 100_000.).round() / 100_000.;
                    write!(path, " L {} {}", short(x / 16.), short(y / height)).unwrap();
                }
                let words = format!(
                    r#"dur="{}" accel="50000" decel="50000" fill="hold""#,
                    milliseconds(look.seconds).max(1)
                );
                self.path(on, &path, &words)
            }
        };
        format!(
            r#"<p:par><p:cTn id="{id}" presetID="{kind}" presetClass="{}" presetSubtype="{own_way}"{repeat} fill="hold"{} nodeType="{node}"><p:stCondLst><p:cond delay="{delay}"/></p:stCondLst><p:childTnLst>{inside}</p:childTnLst></p:cTn></p:par>"#,
            class(act),
            build.unwrap_or_default(),
        )
    }
}

/// All that happens on a slide, first with it and then with each click. A slide is `height`
/// squares high.
pub fn timing(clicks: &[Vec<Step>], height: f32) -> String {
    if clicks.iter().all(Vec::is_empty) {
        return String::new();
    }
    let mut scribe = Scribe {
        id: 2,
        ..Scribe::default()
    };
    let mut out = String::new();
    for (click, steps) in clicks.iter().enumerate() {
        if steps.is_empty() {
            continue;
        }
        let id = scribe.id();
        let begin = match click {
            0 => r#"<p:cond evt="onBegin" delay="0"><p:tn val="2"/></p:cond>"#,
            _ => "",
        };
        write!(
            out,
            r#"<p:par><p:cTn id="{id}" fill="hold"><p:stCondLst><p:cond delay="indefinite"/>{begin}</p:stCondLst><p:childTnLst>"#
        )
        .unwrap();
        // What starts when all before it is over has a part of its own.
        let start = |step: &Step| milliseconds(step.play.start - step.play.look.delay);
        for (part, steps) in steps.chunk_by(|a, b| start(a) == start(b)).enumerate() {
            let id = scribe.id();
            write!(
                out,
                r#"<p:par><p:cTn id="{id}" fill="hold"><p:stCondLst><p:cond delay="{}"/></p:stCondLst><p:childTnLst>"#,
                start(&steps[0])
            )
            .unwrap();
            let mut node = match (part, click) {
                (0, 0) => "withEffect",
                (0, _) => "clickEffect",
                _ => "afterEffect",
            };
            for step in steps {
                let delay = milliseconds(step.play.look.delay);
                for (at, target) in step.targets.iter().enumerate() {
                    let id = target.id;
                    let own = match &step.lines {
                        Some(lines) if at == 0 => {
                            // The ground comes with the first of its paragraphs.
                            let ground = (target.is_framed && step.play.paragraph == Some(0))
                                .then(|| format!(r#"spid="{id}"><p:bg/></p:spTgt>"#));
                            let lines = lines.iter().map(|line| {
                                format!(
                                    r#"spid="{id}"><p:txEl><p:pRg st="{line}" end="{line}"/></p:txEl></p:spTgt>"#
                                )
                            });
                            ground.into_iter().chain(lines).collect()
                        }
                        _ => vec![format!(r#"spid="{id}"/>"#)],
                    };
                    for on in own {
                        out += &scribe.effect(step, target, &on, node, delay, height);
                        node = "withEffect";
                    }
                }
            }
            out += "</p:childTnLst></p:cTn></p:par>";
        }
        out += "</p:childTnLst></p:cTn></p:par>";
    }
    let turn = |tag: &str, event: &str| {
        format!(
            r#"<p:{tag}><p:cond evt="{event}" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:{tag}>"#
        )
    };
    let told = match scribe.told.is_empty() {
        true => String::new(),
        false => format!("<p:bldLst>{}</p:bldLst>", scribe.told),
    };
    format!(
        r#"<p:timing><p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst><p:seq concurrent="1" nextAc="seek"><p:cTn id="2" dur="indefinite" nodeType="mainSeq"><p:childTnLst>{out}</p:childTnLst></p:cTn>{}{}</p:seq></p:childTnLst></p:cTn></p:par></p:tnLst>{told}</p:timing>"#,
        turn("prevCondLst", "onPrev"),
        turn("nextCondLst", "onNext"),
    )
}

/// How the slide follows the one before it, and when the next one comes.
pub fn transition(transition: Option<&Transition>, next: Option<f32>) -> String {
    let next = next.map(|next| format!(r#" advTm="{}""#, milliseconds(next)));
    let next = next.unwrap_or_default();
    let Some(Transition(look)) = transition else {
        return match next.is_empty() {
            true => next,
            false => format!("<p:transition{next}/>"),
        };
    };
    use Effect::*;
    let way = look.way(None);
    // It says where the slide goes, and not where it comes from.
    let to = match way {
        Some(Way::Left) => "r",
        Some(Way::Top) => "d",
        Some(Way::Bottom) => "u",
        Some(Way::TopLeft) => "rd",
        Some(Way::TopRight) => "ld",
        Some(Way::BottomLeft) => "ru",
        Some(Way::BottomRight) => "lu",
        _ => "l",
    };
    let along = match way {
        Some(Way::Vertical | Way::VerticalOut) => "vert",
        _ => "horz",
    };
    let inside = match way {
        Some(Way::Out | Way::VerticalOut | Way::HorizontalOut) => "out",
        _ => "in",
    };
    let black = if way == Some(Way::Black) {
        r#" thruBlk="1""#
    } else {
        ""
    };
    let (kind, needs) = match look.effect {
        Cut => (format!("<p:cut{black}/>"), "p14"),
        Fade => (format!("<p:fade{black}/>"), "p14"),
        Push => (format!(r#"<p:push dir="{to}"/>"#), "p14"),
        Wipe => (format!(r#"<p:wipe dir="{to}"/>"#), "p14"),
        Cover => (format!(r#"<p:cover dir="{to}"/>"#), "p14"),
        Uncover => (format!(r#"<p:pull dir="{to}"/>"#), "p14"),
        Split => (
            format!(r#"<p:split orient="{along}" dir="{inside}"/>"#),
            "p14",
        ),
        Circle => ("<p:circle/>".into(), "p14"),
        Box => (r#"<p:zoom dir="out"/>"#.into(), "p14"),
        Diamond => ("<p:diamond/>".into(), "p14"),
        Plus => ("<p:plus/>".into(), "p14"),
        Clock => (r#"<p:wheel spokes="1"/>"#.into(), "p14"),
        Bars => (format!(r#"<p:randomBar dir="{along}"/>"#), "p14"),
        Blinds => (format!(r#"<p:blinds dir="{along}"/>"#), "p14"),
        Checkerboard => (format!(r#"<p:checker dir="{along}"/>"#), "p14"),
        Dissolve => ("<p:dissolve/>".into(), "p14"),
        Cube => (format!(r#"<p14:prism dir="{to}"/>"#), "p14 later"),
        Doors => (format!(r#"<p14:doors dir="{along}"/>"#), "p14 later"),
        Zoom => (format!(r#"<p14:warp dir="{inside}"/>"#), "p14 later"),
        _ => (r#"<p159:morph option="byObject"/>"#.into(), "p14 p159"),
    };
    let speed = match look.seconds {
        seconds if seconds <= 0.5 => "fast",
        seconds if seconds < 1. => "med",
        _ => "slow",
    };
    let length = match look.effect {
        Cut => String::new(),
        _ => format!(r#" p14:dur="{}""#, milliseconds(look.seconds)),
    };
    // Older programs that do not know it have the slide fade.
    let plain = if needs == "p14" {
        kind.as_str()
    } else {
        "<p:fade/>"
    };
    let needs = needs.trim_end_matches(" later");
    format!(
        r#"<mc:AlternateContent xmlns:mc="{CHOICE}"><mc:Choice xmlns:p14="{LATER}" xmlns:p159="{LATEST}" Requires="{needs}"><p:transition spd="{speed}"{length}{next}>{kind}</p:transition></mc:Choice><mc:Fallback><p:transition spd="{speed}"{next}>{plain}</p:transition></mc:Fallback></mc:AlternateContent>"#
    )
}
