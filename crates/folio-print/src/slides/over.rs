//! What lies on the cells of a sheet, drawn as on a slide.

use std::collections::HashMap;

use folio_format::{ChartWord, Fields, PageFont, Resources, Seen, ShownBody, Window};
use slide_format::{Deck, Id, Kind, Thing};

use super::{Hidden, HiddenPart, PlacedText, SlideLayout, Which, layout, parts::SlidePart};
use crate::{
    Diagnostic, PrintError, PrintLayout, Rect,
    pagination::{Item, Page},
    pdf,
    projection::Link,
};

/// The width of a slide has 16 squares of this many points.
const SQUARE: f64 = 60.;

/// One of them, with its place in points.
#[derive(Clone, Debug)]
pub struct Over {
    pub thing: Thing,
    pub place: OverPlace,
    /// What a window shows.
    pub seen: Option<Seen>,
}

impl Over {
    /// How far one like this is turned to the right, in degrees.
    pub fn turn_of(thing: &Thing) -> f32 {
        let turns = matches!(thing.kind, Kind::Text | Kind::Number | Kind::Picture(_));
        let turn = thing.attributes.turn().filter(|_| turns);
        turn.unwrap_or(0.)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OverPlace {
    Room(Rect),
    /// Where a line starts, and where it ends.
    Line([(f32, f32); 2]),
}

impl OverPlace {
    pub fn rect(self) -> Rect {
        match self {
            Self::Room(rect) => rect,
            Self::Line([from, to]) => Rect {
                left: from.0.min(to.0),
                top: from.1.min(to.1),
                width: (to.0 - from.0).abs(),
                height: (to.1 - from.1).abs(),
            },
        }
    }

    pub fn moved(self, (x, y): (f32, f32)) -> Self {
        match self {
            Self::Room(rect) => Self::Room(Rect {
                left: rect.left + x,
                top: rect.top + y,
                ..rect
            }),
            Self::Line(ends) => Self::Line(ends.map(|end| (end.0 + x, end.1 + y))),
        }
    }
}

/// The colours of the sheet behind them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverLook {
    pub ink: [u8; 3],
    pub paper: [u8; 3],
    pub border: [u8; 3],
    pub accent: [u8; 3],
    /// The font of the words of a cell that say no other, and how many points they have.
    pub font: PageFont,
    pub text: f32,
}

impl OverLook {
    pub const PAPER: Self = Self {
        font: PageFont::Inter,
        text: 9.75,
        ink: super::INK,
        paper: super::WHITE,
        border: [214, 219, 224],
        accent: folio_format::ACCENT,
    };
}

struct WithSeen<'a> {
    from: &'a dyn Resources,
    seen: HashMap<Window, Seen>,
}

impl Resources for WithSeen<'_> {
    fn asset(&self, path: &str) -> std::io::Result<Vec<u8>> {
        self.from.asset(path)
    }

    fn fields(&self) -> Option<&Fields> {
        self.from.fields()
    }

    fn window(&self, window: &Window) -> Option<Seen> {
        self.seen.get(window).cloned()
    }
}

fn code([red, green, blue]: [u8; 3]) -> String {
    format!("#{red:02x}{green:02x}{blue:02x}")
}

/// What those are called.
const POINTS: f32 = 11.;
/// The least part of its size that a text gets so that it fits.
const LEAST: f64 = 0.6;

/// They as the things of one slide.
fn deck(all: &[Over], look: &OverLook) -> Deck {
    let (ink, accent) = (code(look.ink), code(look.accent));
    let mut deck = Deck::parse(&format!(
        "::: look {{color={ink} accent={accent} font=\"{}\" size={}}}\n:::\n\n::: slide\n:::\n",
        look.font.name(),
        look.text
    ));
    let slide = deck.slide_mut(0).expect("it has one");
    // Words without a ground of their own can be read on the sheet.
    slide.root.attributes.set("fill", Some(&code(look.paper)));
    for over in all {
        let mut thing = over.thing.clone();
        for name in ["at", "to", "inset", "width", "height"] {
            thing.attributes.remove(name);
        }
        let pair = |x: f32, y: f32, between: &str| {
            format!(
                "{}{between}{}",
                f64::from(x) / SQUARE,
                f64::from(y) / SQUARE
            )
        };
        match over.place {
            OverPlace::Room(rect) => {
                let size = pair(rect.width.max(1.), rect.height.max(1.), "x");
                thing.attributes.set("box", Some(&size));
                let at = pair(rect.left, rect.top, ",");
                thing.attributes.set("at", Some(&at));
            }
            OverPlace::Line([from, to]) => {
                let at = pair(from.0, from.1, ",");
                thing.attributes.set("at", Some(&at));
                thing.attributes.set("to", Some(&pair(to.0, to.1, ",")));
            }
        }
        let size = thing.attributes.text_size();
        if let Some(size) = size {
            let size = (size * f64::from(look.text / POINTS)).to_string();
            thing.attributes.set("size", Some(&size));
        }
        if matches!(thing.kind, Kind::Window(_)) {
            // A chart has its title in it, and the lines of the cells are not seen through it.
            thing.attributes.remove("title");
            if !thing.attributes.has("fill") {
                thing.attributes.set("fill", Some(&code(look.paper)));
            }
            // As large as its words are in a cell.
            if !thing.attributes.has("size") {
                thing.attributes.set("size", Some("8.25"));
            }
            if !thing.attributes.has("margin") {
                thing.attributes.set("margin", Some("7.5"));
            }
            if !thing.attributes.has("border") {
                let border = format!("thin {}", code(look.border));
                thing.attributes.set("border", Some(&border));
            }
        }
        slide.add(thing);
    }
    deck
}

pub(crate) struct Drawn {
    /// Those of each.
    pub items: Vec<Vec<Item>>,
    pub links: Vec<Link>,
    pub diagnostics: Vec<Diagnostic>,
}

/// They on their slide, with what each one is called there.
struct Laid {
    print: PrintLayout,
    slide: SlideLayout,
    ids: Vec<Id>,
}

fn lay(
    all: &[Over],
    size: (f32, f32),
    look: &OverLook,
    resources: &dyn Resources,
    links: Vec<Link>,
    has_words: bool,
) -> Result<Laid, PrintError> {
    let seen = all.iter().filter_map(|over| {
        let seen = over.seen.clone()?;
        Some((over.thing.window()?, seen))
    });
    let resources = WithSeen {
        from: resources,
        seen: seen.collect(),
    };
    let deck = deck(all, look);
    let things = deck.slides().flat_map(|slide| &slide.root.things);
    let ids: Vec<_> = things.map(|thing| thing.id).collect();
    let hidden = ids.iter().filter(|_| !has_words).map(|id| Hidden {
        id: *id,
        part: HiddenPart::Words,
    });
    let hidden: Vec<_> = hidden.collect();
    let (mut out, _) = layout(&deck, &resources, Which::Over(size), &hidden, None, links)?;
    let slide = out.slides.pop().expect("it has one");
    Ok(Laid {
        print: out.print,
        slide,
        ids,
    })
}

/// What is drawn of them, from the back to the front.
pub(crate) fn draw(
    all: &[Over],
    resources: &dyn Resources,
    links: Vec<Link>,
) -> Result<Drawn, PrintError> {
    let laid = lay(all, (1., 1.), &OverLook::PAPER, resources, links, true)?;
    let Laid {
        mut print,
        slide,
        ids,
    } = laid;
    let page = print.pages.pop().unwrap_or_else(Page::default);
    let mut rest = page.items;
    let mut items = vec![Vec::new(); all.len()];
    for mark in slide.marks.iter().rev() {
        let own = rest.split_off(mark.from.min(rest.len()));
        let of = |id: &Id| mark.of == Some((*id, None));
        // The others are of the slide itself.
        if let Some(index) = ids.iter().position(of) {
            items[index] = own;
        }
    }
    Ok(Drawn {
        items,
        links: print.links,
        diagnostics: print.diagnostics,
    })
}

/// A picture of one with this size in points, clear where nothing is. Somebody can be writing its
/// words.
pub fn paint_over(
    over: &Over,
    size: (f32, f32),
    scale: f32,
    look: &OverLook,
    resources: &dyn Resources,
    has_words: bool,
) -> Result<image::RgbaImage, PrintError> {
    let all = std::slice::from_ref(over);
    let Laid { print, .. } = lay(all, size, look, resources, Vec::new(), has_words)?;
    pdf::rasterize_clear(&print, 0, scale)
}

/// How the words of one look and where they stand, for an editor.
pub fn words_over(over: &Over, look: &OverLook, resources: &dyn Resources) -> Option<PlacedText> {
    let all = std::slice::from_ref(over);
    let Laid { slide, .. } = lay(all, (1., 1.), look, resources, Vec::new(), true).ok()?;
    slide.things.iter().find_map(|placed| placed.text)
}

/// How large the whole picture of one is, and the room for it inside its border, both in points.
pub fn picture_over(over: &Over, resources: &dyn Resources) -> Option<((f32, f32), Rect)> {
    let path = super::picture_path(&over.thing)?;
    let picture = crate::pictures::load(resources, &path, Default::default()).ok()?;
    let all = std::slice::from_ref(over);
    let laid = lay(all, (1., 1.), &OverLook::PAPER, resources, Vec::new(), true).ok()?;
    let placed = laid.slide.things.iter();
    let inner = placed
        .clone()
        .find(|placed| placed.id == laid.ids[0])?
        .inner;
    Some((picture.size(), inner))
}

/// What of one is not seen as somebody meant it.
pub fn check_over(over: &Over, resources: &dyn Resources) -> Vec<String> {
    let all = std::slice::from_ref(over);
    let laid = lay(all, (1., 1.), &OverLook::PAPER, resources, Vec::new(), true);
    let Ok(Laid { print, slide, ids }) = laid else {
        return Vec::new();
    };
    let mut messages: Vec<_> = slide
        .problems
        .into_iter()
        .map(|problem| problem.message)
        .collect();
    let missing = print.diagnostics.iter().filter_map(super::missing);
    messages.extend(missing.map(|(_, message)| message));
    let room = over.place.rect().height;
    let own = slide.things.iter().find(|placed| placed.id == ids[0]);
    let needs = own.map_or(0., |placed| placed.needs);
    // A last line that goes a little lower is still read.
    if over.thing.has_words() && needs - room > OverLook::PAPER.text / 2. {
        let more = ((needs - room) / 0.75).ceil();
        messages.push(format!(
            "its words need {more} pixels more than its height: give it more rows"
        ));
    }
    let word = chart_over(over).and_then(|chart| {
        let (drawn, _) = crate::chart::series(chart);
        crate::chart::problem(chart, &drawn, (f32::INFINITY, f32::INFINITY), 1.)
    });
    let message = match word {
        Some(ChartWord::Empty) => "its chart has no numbers to draw",
        Some(ChartWord::PieBelowZero) => "a pie cannot show numbers below zero",
        Some(ChartWord::PieZero) => "every number of its pie is zero",
        _ => return messages,
    };
    messages.push(message.into());
    messages
}

/// What each of them is made of, for a file of another program. What has more words than room
/// gets smaller ones.
pub fn parts_over(
    all: &[Over],
    look: &OverLook,
    resources: &dyn Resources,
) -> Result<Vec<Vec<SlidePart>>, PrintError> {
    let mut all = all.to_vec();
    loop {
        let deck = deck(&all, look);
        let things = deck.slides().flat_map(|slide| &slide.root.things);
        let ids: Vec<_> = things.map(|thing| thing.id).collect();
        let (mut out, mut parts) = super::slide_parts(&deck, resources)?;
        let slide = out.slides.pop().expect("it has one");
        let mut is_done = true;
        for (over, id) in all.iter_mut().zip(&ids) {
            let own = slide.things.iter().find(|placed| placed.id == *id);
            let needs = own.map_or(0., |placed| placed.needs);
            let room = over.place.rect().height;
            let size = over.thing.attributes.text_size();
            let size = size.unwrap_or(f64::from(POINTS));
            let least = f64::from(POINTS) * LEAST;
            if over.thing.has_words() && needs - room > size as f32 * 1.25 && size > least {
                let part = f64::from(room / needs).sqrt().clamp(0.8, 0.95);
                let size = ((size * part * 2.).floor() / 2.).max(least);
                over.thing.attributes.set("size", Some(&size.to_string()));
                is_done = false;
            }
        }
        if !is_done {
            continue;
        }
        let mut of_each: Vec<_> = ids.iter().map(|_| Vec::new()).collect();
        for part in parts.pop().into_iter().flat_map(|slide| slide.parts) {
            let at = ids.iter().position(|id| part.id == Some(*id));
            if let Some(at) = at {
                of_each[at].push(part);
            }
        }
        return Ok(of_each);
    }
}

/// The chart of a window, with what it is called.
pub fn chart_over(over: &Over) -> Option<&folio_format::Chart> {
    match &over.seen.as_ref()?.as_ref().ok()?.body {
        ShownBody::Chart(chart) => Some(chart),
        ShownBody::Table(_) => None,
    }
}
