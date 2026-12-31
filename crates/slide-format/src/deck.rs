use std::{borrow::Cow, ops::Range, sync::Arc};

use folio_format::{CellLine, LineStyle, Pattern, TextColor};

use crate::{Attributes, Id, Outline, Problem, Shape, identity::Ids};

/// Lines, and the edges of shapes that have no colour, where nothing is said.
const LINE_COLOR: [u8; 3] = [177, 181, 187];
const SHAPE_COLOR: [u8; 3] = [214, 219, 224];

/// A presentation: its look and its slides, with the text between them.
#[derive(Clone, Debug)]
pub struct Deck {
    pub parts: Vec<Part>,
    pub(crate) ids: Ids,
}

#[derive(Clone, Debug)]
pub enum Part {
    /// What is outside the slides, exactly as it is.
    Text(Id, String),
    /// How all slides look, and its text.
    Look(Id, Attributes, String),
    /// Copies of a presentation share the slides that are the same.
    Slide(Arc<Slide>),
    /// What has no end stays as it is.
    Broken(Id, String, Problem),
}

/// A slide is itself the thing that holds the others, of the kind `Slide`.
#[derive(Clone, Debug)]
pub struct Slide {
    pub root: Thing,
    /// The line that starts it, as it is written.
    pub(crate) head: String,
    pub(crate) was: Attributes,
    /// The blank lines at its end, and the line that closes it.
    pub(crate) tail: String,
    pub(crate) newline: &'static str,
    pub(crate) ids: Ids,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum Kind {
    Slide,
    Title,
    Subtitle,
    Text,
    Number,
    Table,
    Source,
    /// What the one who presents says. Others never see it.
    Speaker,
    /// The part of a sheet that it shows.
    Window(String),
    /// What a window's chart says of the numbers that are there.
    Series(String),
    /// `![alt](path)`, as in Folio Text.
    Picture(String),
    Row,
    Column,
    Line,
    Note,
    Circle,
    Frame,
}

impl Kind {
    pub(crate) fn named(name: &str) -> Option<Self> {
        Some(match name {
            "title" => Self::Title,
            "subtitle" => Self::Subtitle,
            "text" => Self::Text,
            "number" => Self::Number,
            "table" => Self::Table,
            "source" => Self::Source,
            "speaker" => Self::Speaker,
            "row" => Self::Row,
            "column" => Self::Column,
            "line" => Self::Line,
            "note" => Self::Note,
            "circle" => Self::Circle,
            "frame" => Self::Frame,
            "window" => Self::Window(String::new()),
            _ => return None,
        })
    }

    pub(crate) fn head(&self) -> String {
        match self {
            Self::Slide => "::: slide".into(),
            Self::Title => "[title]".into(),
            Self::Subtitle => "[subtitle]".into(),
            Self::Text => "[text]".into(),
            Self::Number => "[number]".into(),
            Self::Table => "[table]".into(),
            Self::Source => "[source]".into(),
            Self::Speaker => "[speaker]".into(),
            Self::Window(name) if name.is_empty() => "[window]".into(),
            Self::Window(name) => format!("[window {name}]"),
            Self::Series(from) => format!("[series {from}]"),
            Self::Picture(picture) => picture.clone(),
            Self::Row => "[row]".into(),
            Self::Column => "[column]".into(),
            Self::Line => "[line]".into(),
            Self::Note => "[note]".into(),
            Self::Circle => "[circle]".into(),
            Self::Frame => "[frame]".into(),
        }
    }

    /// Puts things beside one another, or below.
    pub fn is_group(&self) -> bool {
        matches!(self, Self::Slide | Self::Row | Self::Column)
    }

    /// Other things can lie on it.
    pub fn is_ground(&self) -> bool {
        matches!(self, Self::Window(_) | Self::Picture(_) | Self::Table)
    }

    pub fn is_mark(&self) -> bool {
        matches!(self, Self::Note | Self::Circle | Self::Frame)
    }

    /// Everything below its head is Folio Text.
    pub fn is_text(&self) -> bool {
        matches!(
            self,
            Self::Title
                | Self::Subtitle
                | Self::Text
                | Self::Number
                | Self::Source
                | Self::Speaker
                | Self::Note
        )
    }
}

#[derive(Clone, Debug)]
pub struct Thing {
    pub id: Id,
    pub kind: Kind,
    pub attributes: Attributes,
    /// Its text or its rows, without line endings and the spaces before them that
    /// are not part of it.
    pub lines: Vec<String>,
    /// What it holds, or what lies on it.
    pub things: Vec<Thing>,
    pub(crate) was: Option<Was>,
}

/// How a thing stands in the file, so that it keeps its bytes.
#[derive(Clone, Debug)]
pub(crate) struct Was {
    pub kind: Kind,
    pub attributes: Attributes,
    pub lines: Vec<String>,
    pub things: Vec<Id>,
    /// Whether it had no head.
    pub is_bare: bool,
    /// The number of its first line in the file, from one.
    pub line: usize,
    pub indent: String,
    /// Blank lines before it.
    pub before: String,
    /// Its head, if it has one, and its lines, with their endings.
    pub raw: Vec<String>,
}

/// How it is written says nothing about what it is.
impl PartialEq for Thing {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.attributes == other.attributes
            && self.lines == other.lines
            && self.things == other.things
    }
}

impl Thing {
    /// A new one, which gets its identity when it is put into a slide.
    pub fn new(kind: Kind) -> Self {
        Self {
            id: 0,
            kind,
            attributes: Attributes::default(),
            lines: Vec::new(),
            things: Vec::new(),
            was: None,
        }
    }

    pub fn with_lines(kind: Kind, lines: &[&str]) -> Self {
        Self {
            lines: lines.iter().map(|line| line.to_string()).collect(),
            ..Self::new(kind)
        }
    }

    /// The number of its first line in the file it was read from, from one.
    pub fn line(&self) -> Option<usize> {
        self.was.as_ref().map(|was| was.line)
    }

    /// All its lines in the file it was read from, numbered from one, with what it holds.
    pub fn span(&self) -> Option<Range<usize>> {
        let ends = self.all().into_iter().filter_map(|thing| {
            let was = thing.was.as_ref()?;
            Some(was.line + was.raw.len())
        });
        Some(self.line()?..ends.max()?)
    }

    /// The form of a text that has one.
    pub fn shape(&self) -> Option<Shape> {
        let shape = Shape::from_name(self.attributes.get("shape")?);
        shape.filter(|_| self.kind == Kind::Text)
    }

    /// The way around it in a room of this size: that of its shape, which a picture is cut to.
    pub fn outline(&self, width: f32, height: f32) -> Option<Outline> {
        let shape = Shape::from_name(self.attributes.get("shape")?)?;
        let can = matches!(self.kind, Kind::Text | Kind::Picture(_));
        can.then(|| {
            let outline = shape.outline(width, height, self.attributes.corner());
            outline.mirrored(self.attributes.flips(), width, height)
        })
    }

    /// The line around it, which is the line itself for a line and the marks. What says
    /// nothing about it can have one too.
    pub fn border(&self) -> Option<CellLine> {
        let line = |style, color| Some(CellLine { style, color });
        let gray = |of: [u8; 3]| Some(TextColor::Rgb(of));
        self.attributes.border().unwrap_or_else(|| match self.kind {
            Kind::Line if self.line_ends().is_some() => line(LineStyle::MEDIUM, gray(LINE_COLOR)),
            Kind::Line => line(LineStyle::THIN, gray(LINE_COLOR)),
            Kind::Circle => line(LineStyle::MEDIUM, Some(TextColor::Red)),
            Kind::Frame => {
                let dashed = LineStyle {
                    pattern: Pattern::Dashed,
                    ..LineStyle::MEDIUM
                };
                line(dashed, Some(TextColor::Red))
            }
            Kind::Note => line(LineStyle::THIN, TextColor::read("accent")),
            // Without a colour and a line nobody would see it.
            _ if self.shape().is_some() && !self.has_fill() => {
                line(LineStyle::THIN, gray(SHAPE_COLOR))
            }
            _ => None,
        })
    }

    pub fn has_fill(&self) -> bool {
        self.attributes.color("fill", [0; 3]).is_some()
    }

    /// Whether there is something around its words, or behind them.
    pub fn is_framed(&self) -> bool {
        self.has_fill() || self.attributes.border().flatten().is_some() || self.shape().is_some()
    }

    /// Whether there is a shadow behind it. Words alone have none.
    pub fn has_shadow(&self) -> bool {
        let has_form = self.kind.is_ground() || self.kind.is_mark() || self.is_framed();
        self.attributes.has("shadow") && has_form
    }

    /// Whether it can be turned.
    pub fn can_turn(&self) -> bool {
        matches!(self.kind, Kind::Text | Kind::Number | Kind::Picture(_)) && self.is_placed()
    }

    /// How far it is turned to the right, in degrees.
    pub fn turn(&self) -> f32 {
        let turn = self.attributes.turn().filter(|_| self.can_turn());
        turn.unwrap_or(0.)
    }

    /// What somebody moves together with it.
    pub fn group(&self) -> Option<&str> {
        self.attributes.get("group").filter(|_| self.is_placed())
    }

    /// Whether a line has a head at its start, and at its end.
    pub fn heads(&self) -> (bool, bool) {
        match self.attributes.get("arrow") {
            None => (false, self.attributes.has("arrow")),
            Some("both") => (true, true),
            Some("start") => (true, false),
            Some(_) => (false, false),
        }
    }

    /// Moves what has a place of its own.
    pub fn shift(&mut self, (x, y): (f64, f64)) {
        for name in ["at", "to"] {
            let was = match name {
                "at" => self.attributes.at(),
                _ => self.attributes.to(),
            };
            if let Some(was) = was {
                let now = crate::edit::point((was.0 + x, was.1 + y));
                self.attributes.set(name, Some(&now));
            }
        }
    }

    /// A text that nobody has written yet. A shape can stay without one.
    pub fn is_empty_text(&self) -> bool {
        self.kind.is_text() && self.shape().is_none() && !self.has_words()
    }

    pub fn has_words(&self) -> bool {
        self.lines.iter().any(|line| !line.trim().is_empty())
    }

    /// Somebody gave it a place of its own.
    pub fn is_placed(&self) -> bool {
        self.attributes.at().is_some() || self.line_ends().is_some()
    }

    /// In the order in which it is drawn, from the back to the front: first what is behind the
    /// layout, then the layout with what lies on it, and then what somebody put somewhere.
    pub fn painted(&self) -> Vec<&Thing> {
        fn own<'t>(thing: &'t Thing, own_things: &mut Vec<&'t Thing>, placed: &mut Vec<&'t Thing>) {
            own_things.push(thing);
            for kid in thing.things.iter().filter(|_| thing.kind.is_group()) {
                if kid.is_placed() {
                    placed.push(kid);
                } else {
                    own(kid, own_things, placed);
                }
            }
        }
        fn paint<'t>(mut things: Vec<&'t Thing>, painted: &mut Vec<&'t Thing>) {
            things.sort_by_key(|thing| thing.attributes.layer());
            for thing in things {
                painted.extend(thing.painted());
            }
        }
        let (mut layout, mut placed) = (Vec::new(), Vec::new());
        own(self, &mut layout, &mut placed);
        let (behind, before) = placed
            .into_iter()
            .partition(|thing| thing.attributes.layer() < 0);
        let mut painted = Vec::new();
        paint(behind, &mut painted);
        painted.extend(&layout);
        for ground in layout.iter().filter(|thing| thing.kind.is_ground()) {
            paint(ground.things.iter().collect(), &mut painted);
        }
        paint(before, &mut painted);
        painted
    }

    /// Itself, and everything in it and on it, in the order of the text.
    pub fn all(&self) -> Vec<&Thing> {
        let mut all = vec![self];
        for thing in &self.things {
            all.extend(thing.all());
        }
        all
    }

    pub fn find(&self, id: Id) -> Option<&Thing> {
        if self.id == id {
            return Some(self);
        }
        self.things.iter().find_map(|thing| thing.find(id))
    }

    pub(crate) fn find_mut(&mut self, id: Id) -> Option<&mut Thing> {
        if self.id == id {
            return Some(self);
        }
        self.things.iter_mut().find_map(|thing| thing.find_mut(id))
    }

    /// What holds the thing, and its place in there.
    pub fn parent_of(&self, id: Id) -> Option<(&Thing, usize)> {
        if let Some(at) = self.things.iter().position(|thing| thing.id == id) {
            return Some((self, at));
        }
        self.things.iter().find_map(|thing| thing.parent_of(id))
    }
}

impl Slide {
    /// Whether others do not see it.
    pub fn is_hidden(&self) -> bool {
        self.root.attributes.has("hidden")
    }

    /// What the one who presents says to it.
    pub fn notes(&self) -> String {
        let all = self.root.all().into_iter();
        let all = all.filter(|thing| thing.kind == Kind::Speaker);
        let all: Vec<_> = all.map(|thing| thing.lines.join("\n")).collect();
        all.join("\n")
    }

    /// The slide as others see it.
    pub fn without_notes(&self) -> Cow<'_, Slide> {
        fn clear(thing: &mut Thing) {
            thing.things.retain(|kid| kid.kind != Kind::Speaker);
            thing.things.iter_mut().for_each(clear);
        }
        let mut all = self.root.all().into_iter();
        if !all.any(|thing| thing.kind == Kind::Speaker) {
            return Cow::Borrowed(self);
        }
        let mut slide = self.clone();
        clear(&mut slide.root);
        Cow::Owned(slide)
    }
}

impl Deck {
    /// The number that others see on a slide. A hidden one has none.
    pub fn number(&self, index: usize) -> Option<usize> {
        self.slide(index).filter(|slide| !slide.is_hidden())?;
        let before = self.slides().take(index + 1);
        Some(before.filter(|slide| !slide.is_hidden()).count())
    }

    pub fn slides(&self) -> impl Iterator<Item = &Slide> {
        self.parts.iter().filter_map(|part| match part {
            Part::Slide(slide) => Some(&**slide),
            _ => None,
        })
    }

    pub fn look(&self) -> Option<&Attributes> {
        self.parts.iter().find_map(|part| match part {
            Part::Look(_, look, _) => Some(look),
            _ => None,
        })
    }
}
