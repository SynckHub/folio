//! What a presentation says that cannot be. The messages are for people and for
//! agents, as those of the sheets.

use folio_format::{ChartKind, Crop, Fade, TextColor, check_chart_word, check_series_word};

use crate::{
    Attributes, Deck, Guides, Kind, Part, Shape, Slide, Thing,
    attributes::{LINES, SPACE, TEXT_SIZES, TURN, layer, margin, number, points},
    motion,
    parse::{indent_of, is_blank, not_shown, why_only_text},
    target,
    tie::is_name,
    windows::is_address,
};

/// Where a thing stands, which decides what can be said of it.
#[derive(Clone, Copy, PartialEq)]
enum Ground {
    Slide,
    /// The cells of a grid.
    Cells,
}

impl Thing {
    /// What is wrong with a thing that lies on the cells of a grid.
    pub fn check_on_cells(&self) -> Vec<Problem> {
        let mut problems = Vec::new();
        let line = self.line().unwrap_or(1);
        let can_be = matches!(
            self.kind,
            Kind::Window(_) | Kind::Picture(_) | Kind::Text | Kind::Line
        );
        if !can_be {
            let message = format!(
                "`{}` is for slides: a grid has windows, texts, lines and pictures",
                self.kind.head()
            );
            return vec![Problem::new(line, message)];
        }
        check_attributes(self, None, Ground::Cells, line, &mut problems);
        check_inside(self, Ground::Cells, line, &mut problems);
        problems
    }
}

/// Something to correct, and the number of its line in the file, from one.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Problem {
    pub line: usize,
    pub message: String,
}

impl Problem {
    pub fn new(line: usize, message: impl Into<String>) -> Self {
        Self {
            line,
            message: message.into(),
        }
    }
}

const PAPERS: [&str; 4] = ["16:9", "4:3", "A4", "Letter"];

impl Deck {
    pub fn check(&self) -> Vec<Problem> {
        let mut problems = Vec::new();
        let mut line = 1;
        let mut has_look = false;
        let mut has_slide = false;
        for part in &self.parts {
            let text = match part {
                Part::Slide(slide) => {
                    has_slide = true;
                    check_attributes(&slide.root, None, Ground::Slide, line, &mut problems);
                    check_things(&slide.root, Ground::Slide, &mut problems);
                    check_names(slide, &mut problems);
                    slide.text()
                }
                Part::Text(_, text) => {
                    if let Some(at) = text.lines().position(|line| !line.trim().is_empty()) {
                        let message = "it is outside the slides, so nobody sees it";
                        problems.push(Problem::new(line + at, message));
                    }
                    text.clone()
                }
                Part::Look(_, look, text) => {
                    if has_look || has_slide {
                        let message = "there is one `look`, before the first slide";
                        problems.push(Problem::new(line, message));
                    }
                    has_look = true;
                    check_look(look, line, &mut problems);
                    let mut inside = text.lines().skip(1);
                    let is_content = |line: &str| !line.trim().is_empty() && line.trim() != ":::";
                    if let Some(at) = inside.position(is_content) {
                        let message = "nothing goes inside a `look`: write it between `{` and `}`";
                        problems.push(Problem::new(line + 1 + at, message));
                    }
                    text.clone()
                }
                Part::Broken(_, text, problem) => {
                    problems.push(Problem::new(line, &*problem.message));
                    text.clone()
                }
            };
            line += text.matches('\n').count();
        }
        problems.sort_by_key(|problem| problem.line);
        problems
    }

    /// The texts that nobody has written yet. Whoever works on the slides sees them there, and
    /// whoever works on the text does not.
    pub fn unwritten(&self) -> Vec<Problem> {
        let things = self.slides().flat_map(|slide| slide.root.all());
        let empty = things.filter(|thing| thing.is_empty_text() && thing.kind != Kind::Speaker);
        let problems = empty.map(|thing| {
            let head = thing.kind.head();
            let message = format!(
                "`{head}` has no text: write it below with two spaces more, or `\\{head}` if it is a blank to fill in"
            );
            Problem::new(thing.line().unwrap_or(0), message)
        });
        problems.collect()
    }
}

fn check_look(look: &Attributes, line: usize, problems: &mut Vec<Problem>) {
    check_words(look, line, problems, |name, value| match name {
        "paper" => is(value, |value| PAPERS.contains(&value))
            .or_else(|| wrong(name, "`16:9`, `4:3`, `A4` or `Letter`")),
        "font" | "footer" | "stamp" | "logo" => any_text(name, value),
        "size" => text_size(name, value),
        "line-spacing" | "paragraph-spacing" => spacing(name, value),
        "color" => is(value, is_color).or_else(|| wrong(name, "a colour such as `#1f4e79`")),
        "accent" => is(value, is_color).or_else(|| wrong(name, "a colour such as `#1f4e79`")),
        "numbers" => is(value, |value| value == "no").or_else(|| wrong(name, "`no`")),
        "transition" => transition(value),
        "guides" => is(value, |value| Guides::read(value).is_some())
            .or_else(|| wrong(name, "places in squares such as `x8,y4.5`, or `none`")),
        "titles" => is(value, |value| value == "regular").or_else(|| wrong(name, "`regular`")),
        _ => None,
    });
}

fn check_things(of: &Thing, ground: Ground, problems: &mut Vec<Problem>) {
    for thing in &of.things {
        let line = thing.was.as_ref().map_or(0, |was| was.line);
        check_attributes(thing, Some(of), ground, line, problems);
        if matches!(thing.kind, Kind::Series(_)) {
            if !matches!(of.kind, Kind::Window(_)) {
                let message = "a series belongs to a chart: write it below the head of its window, with two spaces more";
                problems.push(Problem::new(line, message));
            }
            continue;
        }
        let is_on_ground = of.kind.is_ground();
        if thing.kind.is_mark() && !is_on_ground {
            let message = format!(
                "a mark lies on a window, a table or a picture: write `{}` below its head, with two spaces more",
                thing.kind.head()
            );
            problems.push(Problem::new(line, message));
        } else if is_on_ground
            && !thing.attributes.has("at")
            && !(thing.kind.is_mark() && thing.attributes.has("on"))
        {
            let message = "it lies on something else, so it needs a place: write `at=x,y`";
            problems.push(Problem::new(line, message));
        }
        check_inside(thing, ground, line, problems);
    }
}

/// What it holds, and its words.
fn check_inside(thing: &Thing, ground: Ground, line: usize, problems: &mut Vec<Problem>) {
    let holds_series = thing
        .things
        .iter()
        .any(|of| matches!(of.kind, Kind::Series(_)));
    if thing.kind == Kind::Window(String::new()) && !holds_series {
        let message = "say what it shows: `[window Payments]`, or lines with `[series Payments[Total]]` below it";
        problems.push(Problem::new(line, message));
    }
    if !thing.kind.is_group() && !thing.kind.is_ground() {
        for inner in &thing.things {
            let line = inner.was.as_ref().map_or(line, |was| was.line);
            let message = format!("`{}` holds nothing", thing.kind.head());
            problems.push(Problem::new(line, message));
        }
    }
    if thing.kind.is_text() {
        let first = line + usize::from(thing.was.as_ref().is_some_and(|was| !was.is_bare));
        for (index, text) in thing.lines.iter().enumerate() {
            let mut below = thing.lines[index + 1..].iter();
            let next = below.find(|line| !is_blank(line));
            let holds = next.is_some_and(|next| indent_of(next).1 > indent_of(text).1);
            if let Some(message) = why_only_text(text, holds) {
                problems.push(Problem::new(first + index, message));
            }
        }
        if thing.kind != Kind::Speaker {
            let lost = not_shown(&thing.lines).into_iter();
            problems.extend(lost.map(|(index, why)| Problem::new(first + index, why)));
        }
    }
    if thing.kind.is_text() || thing.kind == Kind::Table {
        check_text(thing, line, problems);
    }
    check_things(thing, ground, problems);
}

/// The words in a text, or in the cells of a table, that say nothing where they stand.
fn check_text(thing: &Thing, line: usize, problems: &mut Vec<Problem>) {
    if !thing.lines.iter().any(|line| line.contains('{')) {
        return;
    }
    let first = line + usize::from(thing.was.as_ref().is_some_and(|was| !was.is_bare));
    let document = folio_format::parse(&thing.lines.join("\n"));
    let told: Vec<_> = problems.iter().map(|problem| problem.line).collect();
    for (span, why) in document.unknown_words() {
        let line = first + document.source()[..span.start].matches('\n').count();
        // One that was meant as a head was told already.
        if !told.contains(&line) {
            problems.push(Problem::new(line, why));
        }
    }
}

/// What lines hold on to is there, and only once.
fn check_names(slide: &Slide, problems: &mut Vec<Problem>) {
    let all = slide.root.all();
    let line_of = |thing: &Thing| thing.was.as_ref().map_or(0, |was| was.line);
    for (index, thing) in all.iter().enumerate() {
        if let Some(name) = thing.name()
            && all[..index].iter().any(|other| other.name() == Some(name))
        {
            let message = format!("two things have the name `{name}`: lines hold on to the first");
            problems.push(Problem::new(line_of(thing), message));
        }
        for end in thing.line_ends().into_iter().flatten() {
            if let Some(name) = end.name().filter(|name| slide.named(name).is_none()) {
                let message = format!(
                    "nothing here has the name `{name}`, so the line is not shown: write `name={name}` where it holds on"
                );
                problems.push(Problem::new(line_of(thing), message));
            }
        }
    }
}

type Verdict = Option<Result<(), String>>;

fn check_words(
    attributes: &Attributes,
    line: usize,
    problems: &mut Vec<Problem>,
    verdict: impl Fn(&str, Option<&str>) -> Verdict,
) {
    let mut seen = Vec::new();
    for (name, value) in attributes.iter() {
        let message = match verdict(name, value) {
            None => format!("`{name}` is not known here and does nothing"),
            Some(Err(message)) => format!("{message}; now it does nothing"),
            Some(Ok(())) if seen.contains(&name) => {
                format!("`{name}` is there twice: the last one counts")
            }
            Some(Ok(())) => {
                seen.push(name);
                continue;
            }
        };
        problems.push(Problem::new(line, message));
    }
}

fn check_attributes(
    thing: &Thing,
    of: Option<&Thing>,
    ground: Ground,
    line: usize,
    problems: &mut Vec<Problem>,
) {
    let kind = &thing.kind;
    if *kind == Kind::Speaker && of.is_some_and(|of| of.kind != Kind::Slide) {
        let message = "`[speaker]` stands directly in the slide, and nobody else sees it";
        problems.push(Problem::new(line, message));
    }
    check_words(&thing.attributes, line, problems, |name, value| {
        if *kind == Kind::Slide {
            return match name {
                "cover" | "section" | "hidden" => alone(name, value),
                "fill" => color(name, value),
                "fade" => fade(value),
                "transition" => transition(value),
                "next" => is(value, |value| motion::next(value).is_some()).or_else(|| {
                    wrong(
                        name,
                        "after how long the next slide comes by itself, such as `10s`",
                    )
                }),
                _ => None,
            };
        }
        if *kind == Kind::Speaker {
            return None;
        }
        if matches!(kind, Kind::Series(_)) {
            let word = check_series_word(name, value)?;
            return Some(word.map_err(|expected| format!("`{name}` must be {expected}")));
        }
        if ground == Ground::Cells
            && of.is_none()
            && let Some(verdict) = on_cells(thing, name, value)
        {
            return verdict;
        }
        let is_line = *kind == Kind::Line;
        let is_drawn = is_line || matches!(kind, Kind::Circle | Kind::Frame);
        let is_picture = matches!(kind, Kind::Picture(_));
        let has_title = !is_line
            && thing.shape().is_none()
            && !kind.is_mark()
            && !matches!(kind, Kind::Title | Kind::Subtitle | Kind::Source);
        match name {
            "at" => valid(thing.is_placed())
                .or_else(|| wrong(name, "two numbers, `2,1.5`, in squares of the slide")),
            "to" if is_line => {
                if !thing.is_placed() {
                    return needs_place(name);
                }
                valid(thing.line_ends().is_some()).or_else(|| {
                    wrong(
                        name,
                        "where the line ends, `6,3`, in squares of the slide, or `name.left`",
                    )
                })
            }
            "arrow" if is_line => {
                if thing.line_ends().is_none() && ground == Ground::Slide {
                    let message = "`arrow` is for a line with two ends: write `at=2,3 to=6,3`";
                    return Some(Err(message.into()));
                }
                valid(value.is_none_or(|value| ["both", "start"].contains(&value)))
                    .or_else(|| wrong(name, "alone, `start` or `both`"))
            }
            "name" if !is_line && !kind.is_group() => is(value, is_name)
                .or_else(|| wrong(name, "one word of letters, digits, `-` and `_`")),
            "enter" | "emphasis" | "exit" | "move" => {
                let mut acts = motion::Act::ALL.into_iter();
                let act = acts.find(|act| act.name() == name)?;
                let read = motion::Motion::read_all(act, value.unwrap_or_default());
                Some(read.map(|_| ()))
            }
            "layer" => {
                if !thing.is_placed() {
                    return needs_place(name);
                }
                is(value, |value| layer(value).is_some())
                    .or_else(|| wrong(name, "a whole number, and below 0 behind the layout"))
            }
            "group" => {
                if !thing.is_placed() {
                    return needs_place(name);
                }
                any_text(name, value)
            }
            "turn" if matches!(kind, Kind::Text | Kind::Number) || is_picture => {
                if !thing.is_placed() && ground == Ground::Slide {
                    return needs_place(name);
                }
                in_range(name, value, &TURN, "how far it is turned, in degrees")
            }
            "shape" if *kind == Kind::Text || is_picture => one_of(name, value, &Shape::NAMES),
            "flip" if thing.shape().is_some() || is_picture => {
                one_of(name, value, &["horizontal", "vertical", "both"])
            }
            "shadow" if !is_drawn && !kind.is_group() => alone(name, value),
            "font" if !is_drawn && !is_picture => any_text(name, value),
            "corner" if thing.attributes.get("shape") == Some("rounded") => {
                in_range(name, value, &SPACE, "the size of the corners in points")
            }
            "margin" if kind.is_text() => is(value, |value| margin(value).is_some()).or_else(|| {
                wrong(
                    name,
                    "what is free around the words in points, `6`, or above, right, below and left of them, `4,6,4,30`, from 0 to 200",
                )
            }),
            "line-spacing" | "paragraph-spacing" if kind.is_text() => spacing(name, value),
            "crop" if is_picture => is(value, |value| Crop::read(value).is_some()).or_else(|| {
                wrong(
                    name,
                    "what is cut above, right, below and left in percent, such as `10,0,5.5,0`",
                )
            }),
            "fit" if is_picture => one_of(name, value, &["cover"]),
            "transparency" if !is_line => valid(thing.attributes.share(name).is_some())
                .or_else(|| wrong(name, "a part of the whole, such as `40%`")),
            "box" if thing.line_ends().is_some() => {
                Some(Err("`box` is not for a line that has `to`".into()))
            }
            "box" => valid(thing.attributes.box_size().is_some()).or_else(|| {
                wrong(
                    name,
                    "how wide and how high, `6x3`, in squares of the slide",
                )
            }),
            "width" | "height" => {
                let (of_kind, place) = match name {
                    "width" => (Kind::Row, "in a `[row]`"),
                    _ => (Kind::Column, "in a `[column]`"),
                };
                let is_there = of.is_some_and(|of| {
                    of.kind == of_kind || (of_kind == Kind::Column && of.kind == Kind::Slide)
                });
                if !is_there {
                    let size = "or `box=6x3` where it has a place of its own";
                    return Some(Err(format!("`{name}` is for things {place}, {size}")));
                }
                valid(thing.attributes.share(name).is_some())
                    .or_else(|| wrong(name, "a part of the whole, such as `40%`"))
            }
            "title" if has_title => any_text(name, value),
            "color" if !is_drawn => color(name, value),
            "fill" if !is_line => color(name, value),
            "fade" if !is_line => fade(value),
            "border" => valid(thing.attributes.border().is_some()).or_else(|| {
                wrong(
                    name,
                    "how thick, `dashed` or `dotted`, and a colour, such as `thin` or `\"2 dashed accent\"`, or `none`",
                )
            }),
            "align" if !is_line => one_of(name, value, &["left", "center", "right", "justify"]),
            "vertical" if !is_line => one_of(name, value, &["top", "middle", "bottom"]),
            "size" if !is_drawn => text_size(name, value),
            "columns" if matches!(kind, Kind::Window(_)) => {
                is(value, |value| target::columns(value).is_some()).or_else(|| {
                    wrong(
                        name,
                        "names of columns with commas between them, `Buyer, Price`, and in brackets one that has a comma itself, `[Price, net]`",
                    )
                })
            }
            "show" if matches!(kind, Kind::Window(_)) => {
                let kinds = ChartKind::ALL.map(ChartKind::name);
                let all: Vec<_> = ["table"].into_iter().chain(kinds).collect();
                one_of(name, value, &all)
            }
            "on" if kind.is_mark() => is(value, |value| target::Target::read(value).is_some()).or_else(|| {
                wrong(
                    name,
                    "cells such as `C4:E4`, a record, `Alder[Price]` or `[Price]`. A record with `:`, `[` or `]` in it goes between `'`, `'Smith [UK]'[Price]`",
                )
            }),
            _ if matches!(kind, Kind::Window(_)) => {
                let word = check_chart_word(name, value)?;
                Some(word.map_err(|expected| format!("`{name}` must be {expected}")))
            }
            _ => None,
        }
    });
}

/// What is different on a grid: the places are cells, the sizes are pixels, and nothing moves.
/// `None` for what is as on a slide.
fn on_cells(thing: &Thing, name: &str, value: Option<&str>) -> Option<Verdict> {
    let is_line = thing.kind == Kind::Line;
    let is_cell = |value: &str| is_address(value) && !value.contains(':');
    Some(match name {
        "at" if is_line => is(value, is_cell).or_else(|| wrong(name, "the cell where it starts, `B3`")),
        "at" => is(value, is_address)
            .or_else(|| wrong(name, "the cells that it covers, `F2:L18`, or the one of its corner")),
        "to" if is_line => is(value, is_cell).or_else(|| wrong(name, "the cell where it ends, `E9`")),
        "width" | "height" if !is_line => is(value, |value| pixels(value).is_some())
            .or_else(|| wrong(name, "a size in pixels, such as `480`")),
        "inset" => is(value, |value| inset(value).is_some()).or_else(|| {
            wrong(
                name,
                "how far its corners are inside of their cells in pixels, on the left, above, on the right and below, such as `4,0,12,6`",
            )
        }),
        "box" | "layer" | "group" | "name" | "enter" | "emphasis" | "exit" | "move" => None,
        _ => return None,
    })
}

fn pixels(value: &str) -> Option<f64> {
    number(value).filter(|size| (1. ..=20_000.).contains(size))
}

fn inset(value: &str) -> Option<[f64; 4]> {
    let sides: Option<Vec<f64>> = value.split(',').map(|side| number(side.trim())).collect();
    let sides: [f64; 4] = sides?.try_into().ok()?;
    let is_right = |side: &f64| (0. ..=20_000.).contains(side);
    sides.iter().all(is_right).then_some(sides)
}

impl Attributes {
    /// `width` or `height` of what lies on a grid, in pixels.
    pub fn pixels(&self, name: &str) -> Option<f64> {
        pixels(self.get(name)?)
    }

    /// How far its corners are inside of their cells, in pixels: on the left, above, on the
    /// right and below.
    pub fn inset(&self) -> Option<[f64; 4]> {
        inset(self.get("inset")?)
    }
}

fn needs_place(name: &str) -> Verdict {
    let message = format!("`{name}` is for what has a place of its own: write `at=x,y`");
    Some(Err(message))
}

fn in_range(
    name: &str,
    value: Option<&str>,
    range: &std::ops::RangeInclusive<f64>,
    what: &str,
) -> Verdict {
    let expected = format!("{what}, from {} to {}", range.start(), range.end());
    is(value, |value| points(value, range).is_some()).or_else(|| wrong(name, &expected))
}

fn spacing(name: &str, value: Option<&str>) -> Verdict {
    match name {
        "line-spacing" => {
            let what = "the distance between lines, where 1 is the usual one";
            in_range(name, value, &LINES, what)
        }
        _ => in_range(name, value, &SPACE, "what is free between lines, in points"),
    }
}

fn valid(is_valid: bool) -> Verdict {
    is_valid.then_some(Ok(()))
}

fn is(value: Option<&str>, test: impl Fn(&str) -> bool) -> Verdict {
    valid(value.is_some_and(test))
}

fn wrong(name: &str, expected: &str) -> Verdict {
    Some(Err(format!("`{name}` must be {expected}")))
}

fn alone(name: &str, value: Option<&str>) -> Verdict {
    valid(value.is_none()).or_else(|| wrong(name, "alone, without a value"))
}

fn any_text(name: &str, value: Option<&str>) -> Verdict {
    is(value, |value| !value.trim().is_empty())
        .or_else(|| wrong(name, "followed by `=` and a text"))
}

fn text_size(name: &str, value: Option<&str>) -> Verdict {
    is(value, |value| {
        number(value).is_some_and(|size| TEXT_SIZES.contains(&size))
    })
    .or_else(|| wrong(name, "a size in points, such as `12`"))
}

fn one_of(name: &str, value: Option<&str>, values: &[&str]) -> Verdict {
    is(value, |value| values.contains(&value)).or_else(|| {
        let values: Vec<_> = values.iter().map(|value| format!("`{value}`")).collect();
        let (last, first) = values.split_last().expect("there are some");
        wrong(name, &format!("{} or {last}", first.join(", ")))
    })
}

fn fade(value: Option<&str>) -> Verdict {
    is(value, |value| Fade::read(value).is_some()).or_else(|| {
        wrong(
            "fade",
            "the colour that the fill goes into, and `right`, `down-right`, `down-left` or `out` if not down, such as `\"white right\"`",
        )
    })
}

fn transition(value: Option<&str>) -> Verdict {
    let read = motion::Transition::read(value.unwrap_or_default());
    Some(read.map(|_| ()))
}

fn color(name: &str, value: Option<&str>) -> Verdict {
    is(value, |value| {
        value == "none" || TextColor::read(value).is_some()
    })
    .or_else(|| {
        wrong(
            name,
            "a colour such as `#1f4e79`, `accent` or `red`, or `none`",
        )
    })
}

fn is_color(value: &str) -> bool {
    TextColor::read(value).is_some()
}
