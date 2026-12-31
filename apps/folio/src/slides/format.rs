//! The Format panel: how the things that are chosen look, or the slide when nothing is chosen.
//! Everything in it is a word of the format, and each change is one step to undo.

use std::cell::Cell;

use fluent_bundle::FluentArgs;
use folio_format::{
    CellLine, ChartKind, Fade, FadeWay, Length, LengthUnit, LineStyle, Pattern, Show, TextColor,
    Tone, Weight,
    commands::{CellChange, Edges},
};
use gpui_kit::{
    base::StepAction,
    component::{
        Disableable as _, Selectable as _,
        button::Button,
        input::{InputEvent, InputState, MaskPattern},
        menu::PopupMenuItem,
    },
    prelude::*,
    *,
};
use shell::{
    panels::tools::{self, PictureTool, TextField},
    ribbon::dropdown,
};
use slide_format::{Id, Kind, Margin, Shape, Slide, Thing};

use super::{
    Slides,
    cells::{Block, THIN, color_value},
    commands, hand,
};
use crate::{
    chrome::{ButtonLabel, button, icon, input},
    commands::Command,
    document_view::DocumentView,
    explorer::properties::written_color,
    l10n::{key, tr, tr_args},
    metrics,
    palette::Palette,
    ui_assets::regular,
};

/// Somebody wants to see the panel.
pub(crate) struct ShowFormat;
impl EventEmitter<ShowFormat> for DocumentView {}

/// What a colour is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Paint {
    Fill,
    /// The colour that the fill goes into.
    Fade,
    /// A line, or the border of something.
    Line,
    Text,
}

/// The colours to choose from, below the tones of the accent.
const COLORS: [(&str, &str); 18] = [
    ("#ffffff", key("slides-color-white")),
    ("#f2f3f5", key("slides-color-light-grey")),
    ("#d0d3d8", key("slides-color-silver")),
    ("#8a8f98", key("color-grey")),
    ("#4a4f57", key("slides-color-dark-grey")),
    ("#000000", key("slides-color-black")),
    ("#fbe6e4", key("slides-color-light-red")),
    ("#fde9d3", key("slides-color-light-orange")),
    ("#fdf3d7", key("slides-color-light-yellow")),
    ("#e6f2ea", key("slides-color-light-green")),
    ("#e6edf5", key("slides-color-light-blue")),
    ("#ede7f6", key("slides-color-light-purple")),
    ("#c62828", key("color-red")),
    ("#e07b00", key("color-orange")),
    ("#f2b705", key("slides-color-yellow")),
    ("#2e7d32", key("color-green")),
    ("#1565c0", key("color-blue")),
    ("#6a3fa0", key("color-purple")),
];
const COLUMNS: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Number {
    Left,
    Top,
    Width,
    Height,
    Turn,
    Thickness,
    Corner,
    Margin,
    Size,
    LineSpacing,
    ParagraphSpacing,
    Transparency,
    /// The width of the chosen columns, in percent of the table.
    Column,
}

impl Number {
    const ALL: [Self; 13] = [
        Self::Left,
        Self::Top,
        Self::Width,
        Self::Height,
        Self::Turn,
        Self::Thickness,
        Self::Corner,
        Self::Margin,
        Self::Size,
        Self::LineSpacing,
        Self::ParagraphSpacing,
        Self::Transparency,
        Self::Column,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Left => key("slides-place-left"),
            Self::Top => key("slides-place-top"),
            Self::Width => key("slides-place-width"),
            Self::Height => key("slides-place-height"),
            Self::Turn => key("slides-turn"),
            Self::Thickness => key("slides-thickness"),
            Self::Corner => key("slides-corner"),
            Self::Margin => key("slides-margin"),
            Self::Size => key("slides-text-size"),
            Self::LineSpacing => key("slides-line-spacing"),
            Self::ParagraphSpacing => key("slides-paragraph-spacing"),
            Self::Transparency => key("slides-transparency"),
            Self::Column => key("slides-column-width"),
        }
    }

    /// The word of the format.
    fn name(self) -> Option<&'static str> {
        Some(match self {
            Self::Left | Self::Top | Self::Width | Self::Height | Self::Column => return None,
            Self::Turn => "turn",
            Self::Thickness => "border",
            Self::Corner => "corner",
            Self::Margin => "margin",
            Self::Size => "size",
            Self::LineSpacing => "line-spacing",
            Self::ParagraphSpacing => "paragraph-spacing",
            Self::Transparency => "transparency",
        })
    }

    pub(super) fn written(self, value: f32, unit: LengthUnit) -> String {
        match self {
            Self::Left | Self::Top | Self::Width | Self::Height => {
                let length = Length::from_points(value.abs(), unit);
                let is_before = value < 0. && length.points() > 0.;
                format!("{}{length}", if is_before { "-" } else { "" })
            }
            Self::Turn => format!("{}°", plain(value)),
            Self::Transparency | Self::Column => format!("{}%", plain(value)),
            Self::LineSpacing => plain(value).to_string(),
            _ => format!("{} pt", plain(value)),
        }
    }

    /// Reads what somebody wrote, with or without its unit.
    fn read(self, text: &str, unit: LengthUnit) -> Option<f32> {
        let text = text.trim();
        let (sign, text) = match text.strip_prefix(['-', '−']) {
            Some(rest) => (-1., rest),
            None => (1., text),
        };
        let value = match self {
            Self::Left | Self::Top | Self::Width | Self::Height => {
                Length::read(text, Some(unit))?.points()
            }
            _ => {
                let number = text.trim_end_matches(['°', '%', 'p', 't', ' ']);
                let number: f32 = number.replace(',', ".").parse().ok()?;
                number.is_finite().then_some(number)?
            }
        };
        let range = match self {
            Self::Left | Self::Top => -5000. ..=5000.,
            Self::Width | Self::Height => 0. ..=5000.,
            Self::Turn => -360. ..=360.,
            Self::Thickness => 0.25..=50.,
            Self::Corner | Self::Margin | Self::ParagraphSpacing => 0. ..=200.,
            Self::LineSpacing => 0.5..=3.,
            Self::Size => 4. ..=200.,
            Self::Transparency => 0. ..=100.,
            Self::Column => 1. ..=100.,
        };
        Some(sign * value).filter(|value| range.contains(value))
    }

    /// What one click on its arrow adds.
    fn step(self, value: f32, unit: LengthUnit) -> f32 {
        match self {
            Self::Left | Self::Top | Self::Width | Self::Height => match unit {
                LengthUnit::Centimeters => 72. / 25.4,
                LengthUnit::Inches => 7.2,
            },
            Self::Turn => 1.,
            Self::Thickness if value < 3. => 0.25,
            Self::Thickness => 1.,
            Self::Corner | Self::Margin | Self::Size | Self::Column | Self::ParagraphSpacing => 1.,
            Self::LineSpacing => 0.1,
            Self::Transparency => 5.,
        }
    }
}

/// Without zeros at its end.
fn plain(value: f32) -> f32 {
    (value * 100.).round() / 100.
}

/// Something in the panel that one drags in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dial {
    /// How strong a colour is, and how dark.
    Field,
    Hue,
    Transparency,
}

/// A colour by its hue, how strong it is and how light: each from 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Mixed {
    hue: f32,
    strength: f32,
    light: f32,
}

impl Mixed {
    fn of(color: [u8; 3]) -> Self {
        let Hsla { h, s, l, .. } = ink(color);
        let light = l + s * l.min(1. - l);
        let strength = if light == 0. {
            0.
        } else {
            2. * (1. - l / light)
        };
        Self {
            hue: h,
            strength,
            light,
        }
    }

    fn color(self) -> [u8; 3] {
        let l = self.light * (1. - self.strength / 2.);
        let room = l.min(1. - l);
        let s = if room == 0. {
            0.
        } else {
            (self.light - l) / room
        };
        let color = Rgba::from(hsla(self.hue, s, l, 1.));
        [color.r, color.g, color.b].map(|part| (part * 255.).round() as u8)
    }
}

pub(super) fn ink([r, g, b]: [u8; 3]) -> Hsla {
    rgb(u32::from_be_bytes([0, r, g, b])).into()
}

pub(super) fn code([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// Reads a colour that somebody wrote: a name, a code, or its three parts as in `31, 78, 121`.
fn read_color(text: &str) -> Option<String> {
    let text = text.trim().to_lowercase();
    let parts = text.trim_start_matches("rgb").trim();
    let parts = parts.trim_start_matches('(').trim_end_matches(')');
    let parts = parts.split([',', ';', ' ']).filter(|part| !part.is_empty());
    let parts: Option<Vec<u8>> = parts.map(|part| part.parse().ok()).collect();
    if let Some([r, g, b]) = parts.as_deref() {
        return Some(code([*r, *g, *b]));
    }
    let color = written_color(&text)?.to_string().to_lowercase();
    Some(color)
}

struct Field {
    input: Entity<InputState>,
    /// What the panel wrote in it.
    written: String,
}

pub(super) struct FormatPane {
    numbers: Vec<Field>,
    code: Field,
    /// The words of the strip above a thing.
    title: TextField,
    /// What the picture shows, for somebody who does not see it.
    alt: TextField,
    open: Option<Paint>,
    /// Any colour can be mixed, and not only chosen.
    is_mixing: bool,
    mixed: Mixed,
    held: Option<Dial>,
    /// What is dragged has changed something already, and the rest is a part of that step.
    is_changed: bool,
    /// What the panel showed last: the slide, what of it, and which cells of that.
    of: (usize, Vec<Id>, Option<Block>),
    /// Which lines of the chosen cells the panel is about.
    edges: Edges,
    _watched: Vec<Subscription>,
}

/// Whether a thing can have this word of the format.
pub(super) fn takes(thing: &Thing, name: &str) -> bool {
    let kind = &thing.kind;
    let is_line = matches!(kind, Kind::Line | Kind::Circle | Kind::Frame);
    let is_picture = matches!(kind, Kind::Picture(_));
    match name {
        "shape" => *kind == Kind::Text || is_picture,
        "corner" => thing.attributes.get("shape") == Some("rounded"),
        "margin" | "line-spacing" | "paragraph-spacing" => kind.is_text(),
        "fit" => is_picture,
        "title" => {
            let is_named = matches!(
                kind,
                Kind::Slide | Kind::Title | Kind::Subtitle | Kind::Source
            );
            !is_line && !is_named && !kind.is_mark() && thing.shape().is_none()
        }
        "arrow" => thing.line_ends().is_some(),
        "turn" => matches!(kind, Kind::Text | Kind::Number) || is_picture,
        "border" => *kind != Kind::Slide,
        "shadow" => {
            thing.shape().is_some()
                || is_picture
                || kind.is_mark() && !is_line
                || matches!(kind, Kind::Table | Kind::Window(_))
                || thing.attributes.has("fill") && *kind != Kind::Slide
        }
        "color" | "size" | "vertical" | "font" => {
            kind.is_text() || matches!(kind, Kind::Table | Kind::Window(_))
        }
        "show" => matches!(kind, Kind::Window(_)),
        _ => !is_line,
    }
}

impl Paint {
    /// The word of the format that has it.
    fn name(self) -> &'static str {
        match self {
            Self::Fill => "fill",
            Self::Fade => "fade",
            Self::Line => "border",
            Self::Text => "color",
        }
    }

    fn is_for(self, thing: &Thing) -> bool {
        takes(thing, self.name())
    }
}

/// Whether a thing is only a line, and has no text and nothing behind it.
pub(super) fn is_line(thing: &Thing) -> bool {
    matches!(thing.kind, Kind::Line | Kind::Circle | Kind::Frame)
}

/// The line that a thing says it has.
pub(super) fn own_line(thing: &Thing) -> Option<CellLine> {
    thing.attributes.border().flatten()
}

/// The colour that it has there. A line that says none has the one of its kind.
pub(super) fn own_color(paint: Paint, thing: &Thing) -> Option<String> {
    match paint {
        Paint::Line => match is_line(thing) {
            true => own_line(thing),
            false => thing.border(),
        }
        .map(|line| color_value(line.color.unwrap_or(BLACK))),
        Paint::Fade => own_fade(thing).map(|fade| fade.color.to_string()),
        _ => thing.attributes.get(paint.name()).map(str::to_owned),
    }
}

fn own_fade(thing: &Thing) -> Option<Fade> {
    let has_fill = thing.attributes.has("fill");
    Fade::read(thing.attributes.get("fade").filter(|_| has_fill)?)
}

/// Lets the fill go into another colour, or into the same one another way.
fn set_fade(slide: &mut Slide, id: Id, color: Option<TextColor>, way: Option<FadeWay>) -> bool {
    let Some(thing) = slide.thing(id).filter(|thing| thing.attributes.has("fill")) else {
        return false;
    };
    let own = own_fade(thing);
    let Some(color) = color.or(own.map(|fade| fade.color).filter(|_| way.is_some())) else {
        return slide.set(id, "fade", None);
    };
    let way = way.or(own.map(|fade| fade.way)).unwrap_or_default();
    slide.set(id, "fade", Some(&Fade { color, way }.to_string()))
}

const BLACK: TextColor = TextColor::Black;

/// What becomes of the line around a thing, or of one that is a line itself.
#[derive(Clone, Copy)]
pub(super) enum LineChange {
    /// Without one there is no line around it, and a line gets the colour that it has by itself.
    Color(Option<TextColor>),
    Weight(Weight),
    Pattern(Pattern),
}

pub(super) fn set_line(slide: &mut Slide, id: Id, change: LineChange) -> bool {
    let Some(thing) = slide.thing(id).filter(|thing| takes(thing, "border")) else {
        return false;
    };
    let mut plain = thing.clone();
    plain.attributes.remove("border");
    let by_itself = plain.border();
    // It changes from what is seen there.
    let mut line = thing.border().unwrap_or(CellLine {
        style: LineStyle::THIN,
        color: TextColor::read("accent"),
    });
    let mut is_there = true;
    match change {
        LineChange::Color(None) if is_line(thing) => {
            line.color = by_itself.and_then(|line| line.color);
        }
        LineChange::Color(None) => is_there = false,
        LineChange::Color(color) => line.color = color.filter(|color| *color != BLACK),
        LineChange::Weight(weight) => line.style.weight = weight,
        LineChange::Pattern(pattern) => line.style.pattern = pattern,
    }
    let line = is_there.then_some(line);
    let value = (line != by_itself).then(|| CellLine::write(line));
    slide.set(id, "border", value.as_deref())
}

impl Slides {
    /// What the panel is about: what is chosen, or else the slide.
    fn formatted(&self) -> Vec<Id> {
        match (self.chosen.is_empty(), self.current()) {
            (true, Some(slide)) => vec![slide.root.id],
            _ => self.chosen.clone(),
        }
    }

    /// A word that all of these have in common.
    fn shared<'a, T: PartialEq>(
        things: &[&'a Thing],
        value: impl Fn(&'a Thing) -> Option<T>,
    ) -> Option<T> {
        let mut values = things.iter().map(|thing| value(thing));
        let first = values.next()??;
        values
            .all(|value| value.as_ref() == Some(&first))
            .then_some(first)
    }

    fn number(&self, number: Number, thing: &Thing) -> Option<f32> {
        let placed = self.scene()?.placed(thing.id)?;
        let (rect, attributes) = (placed.rect, &thing.attributes);
        if number.name().is_some_and(|name| !takes(thing, name)) {
            return None;
        }
        Some(match number {
            Number::Left => rect.left,
            Number::Top => rect.top,
            Number::Width => rect.width,
            Number::Height => rect.height,
            Number::Turn => thing.turn(),
            Number::Thickness => {
                let line = thing.border();
                line.map_or(LineStyle::THIN, |line| line.style)
                    .weight
                    .points()
            }
            Number::Corner => {
                let part = rect.width.min(rect.height) * 0.2;
                attributes.corner().unwrap_or(part.round())
            }
            Number::Margin => match (attributes.margin(), thing.shape()) {
                (Some(Margin::Around(around)), _) => around,
                // Not one number.
                (Some(Margin::Sides(_)), _) => return None,
                (None, Some(_)) => slide_format::PAD,
                (None, None) => rect.left.max(placed.inner.left) - rect.left,
            },
            Number::Size => (placed.text?.style.size * 10.).round() / 10.,
            Number::LineSpacing => placed.text?.style.line_spacing,
            Number::ParagraphSpacing => placed.text?.style.paragraph_spacing,
            Number::Transparency => (1. - attributes.opacity()) * 100.,
            Number::Column => self.column_width(&self.block()?)?,
        })
    }

    /// The colours that somebody used in this presentation, the most used first.
    fn used_colors(&self) -> Vec<String> {
        let mut used: Vec<(String, usize)> = Vec::new();
        let mut count = |color: TextColor| {
            let color = code(color.rgb());
            if COLORS.iter().any(|(own, _)| *own == color) {
                return;
            }
            match used.iter_mut().find(|(own, _)| *own == color) {
                Some((_, count)) => *count += 1,
                None => used.push((color, 1)),
            }
        };
        for slide in self.deck.slides() {
            for thing in slide.root.all() {
                let names = ["fill", "color"].into_iter();
                let values = names.filter_map(|name| thing.attributes.get(name));
                let values = values.filter_map(TextColor::read);
                let line = own_line(thing).and_then(|line| line.color);
                let fade = own_fade(thing).map(|fade| fade.color);
                let own = values.chain(fade).chain(line);
                own.filter(|color| !matches!(color, TextColor::Accent(_)))
                    .for_each(&mut count);
                if thing.kind == Kind::Table {
                    colors_of_cells(&thing.lines.join("\n")).for_each(&mut count);
                }
            }
        }
        used.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        used.truncate(2 * COLUMNS);
        used.into_iter().map(|(color, _)| color).collect()
    }

    /// The colour that all of these have in common, or that the chosen cells have. `Some(None)`
    /// if none of them has one.
    fn painted(
        &self,
        paint: Paint,
        things: &[&Thing],
        block: Option<&Block>,
        edges: Edges,
    ) -> Option<Option<String>> {
        let Some(block) = block else {
            let things = things.iter().copied();
            let things: Vec<_> = things.filter(|thing| paint.is_for(thing)).collect();
            return Self::shared(&things, |thing| Some(own_color(paint, thing)));
        };
        if paint == Paint::Line {
            let line = self.line_of(block, edges)?.flatten();
            return Some(line.and_then(|line| line.color).map(color_value));
        }
        let cells = self.chosen_cells();
        let mut colors = cells.iter().map(|cell| match paint {
            Paint::Fill => cell.look.fill.flatten(),
            _ => cell.look.color,
        });
        let first = colors.next()?;
        colors
            .all(|color| color == first)
            .then(|| first.map(color_value))
    }

    fn resolved(&self, value: &str) -> Option<[u8; 3]> {
        let accent = folio_print::accent(self.deck.look());
        Some(TextColor::read(value)?.with(accent))
    }
}

impl DocumentView {
    fn format_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) -> &mut FormatPane {
        let slides = self.slides.as_mut().expect("slides");
        if slides.format.is_none() {
            let mut watched = Vec::new();
            let numbers = Number::ALL.map(|number| {
                // It has a unit, and so more than what a number can have.
                let state = |window: &mut Window, cx: &mut Context<InputState>| {
                    InputState::new(window, cx).mask_pattern(MaskPattern::None)
                };
                let input = cx.new(|cx| state(window, cx));
                let ends = move |view: &mut Self,
                                 _: &Entity<InputState>,
                                 event: &InputEvent,
                                 window: &mut Window,
                                 cx: &mut Context<Self>| {
                    if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        view.write_number(number, None, window, cx);
                    }
                };
                watched.push(cx.subscribe_in(&input, window, ends));
                let written = String::new();
                Field { input, written }
            });
            let input = cx.new(|cx| InputState::new(window, cx));
            watched.push(cx.subscribe_in(
                &input,
                window,
                |view, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        view.write_code(window, cx);
                    }
                },
            ));
            slides.format = Some(FormatPane {
                alt: TextField::new(window, cx, Self::write_alt),
                title: TextField::new(window, cx, Self::write_strip),
                numbers: numbers.into(),
                code: Field {
                    input,
                    written: String::new(),
                },
                open: Some(Paint::Fill),
                is_mixing: false,
                mixed: Mixed::default(),
                held: None,
                is_changed: false,
                of: (0, Vec::new(), None),
                edges: Edges::All,
                _watched: watched,
            });
        }
        slides.format.as_mut().expect("it is there now")
    }

    /// Shows the panel, and with a colour what that can be.
    pub(crate) fn show_format(
        &mut self,
        paint: Option<Paint>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.slides.is_none() {
            return;
        }
        let pane = self.format_pane(window, cx);
        if paint.is_some() {
            pane.open = paint;
            pane.is_mixing = true;
        }
        cx.emit(ShowFormat);
        cx.notify();
    }

    /// Somebody wrote a number in the panel and goes on with something else.
    pub(super) fn finish_format(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self
            .slides
            .as_ref()
            .and_then(|slides| slides.format.as_ref());
        let Some(pane) = pane else {
            return;
        };
        let has_focus = |input: &Entity<InputState>| input.focus_handle(cx).is_focused(window);
        let at = pane
            .numbers
            .iter()
            .position(|field| has_focus(&field.input));
        let is_code = has_focus(&pane.code.input);
        let is_title = has_focus(&pane.title.input);
        let is_alt = has_focus(&pane.alt.input);
        if let Some(at) = at {
            self.write_number(Number::ALL[at], None, window, cx);
        } else if is_code {
            self.write_code(window, cx);
        } else if is_title {
            self.write_strip(window, cx);
        } else if is_alt {
            self.write_alt(window, cx);
        }
    }

    /// After a click in the panel the keys are for the slide again, but not while a field is
    /// written or a menu is open, which opens as the button goes down.
    fn leave_panel(&self, window: &mut Window, cx: &mut Context<Self>) {
        let mut contexts = window.context_stack().into_iter();
        if contexts.any(|context| context.contains("PopupMenu")) {
            return;
        }
        let Some(slides) = &self.slides else {
            return;
        };
        let fields = slides.format.iter();
        let mut fields = fields.flat_map(|pane| {
            let others = [&pane.code.input, &pane.title.input, &pane.alt.input];
            pane.numbers.iter().map(|field| &field.input).chain(others)
        });
        let is_animated = slides.animate.as_ref();
        if !fields.any(|input| input.focus_handle(cx).is_focused(window))
            && !is_animated.is_some_and(|pane| pane.is_written(window, cx))
        {
            slides.focus.focus(window, cx);
        }
    }

    /// The table and the cells that the panel shows, if it is about cells.
    fn format_cells(&self) -> Option<(Id, Block)> {
        let (_, ids, block) = &self.slides.as_ref()?.format.as_ref()?.of;
        Some((*ids.first()?, block.clone()?))
    }

    /// Changes everything that the panel shows, in one step.
    fn format_each(
        &mut self,
        continues: bool,
        change: impl Fn(&mut Slide, Id) -> bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.finish_writing(window, cx);
        let pane = self
            .slides
            .as_ref()
            .and_then(|slides| slides.format.as_ref());
        let Some((index, ids, _)) = pane.map(|pane| pane.of.clone()) else {
            return false;
        };
        let change = |deck: &mut slide_format::Deck| {
            let Some(slide) = deck.slide_mut(index) else {
                return false;
            };
            ids.iter().filter(|id| change(slide, **id)).count() > 0
        };
        self.change_deck(continues, change, window, cx)
    }

    /// Gives all of them a word of the format, if they can have it.
    fn format_word(
        &mut self,
        name: &'static str,
        value: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let change = |slide: &mut Slide, id| set_word(slide, id, name, value);
        self.format_each(false, change, window, cx);
    }

    pub(crate) fn paint(
        &mut self,
        paint: Paint,
        value: Option<&str>,
        continues: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some((id, block)) = self.format_cells() {
            let color = value.and_then(TextColor::read);
            let slides = self.slides.as_ref().expect("slides");
            let edges = slides.format.as_ref().map_or(Edges::All, |pane| pane.edges);
            let change = match paint {
                Paint::Fill => CellChange::Fill(color),
                // A cell has one colour.
                Paint::Fade => return false,
                Paint::Text => CellChange::Color(color),
                Paint::Line => {
                    let line = slides.line_of(&block, edges).flatten().flatten();
                    let line = CellLine {
                        color,
                        ..line.unwrap_or(THIN)
                    };
                    CellChange::Lines(edges, Some(Some(line)))
                }
            };
            return self.change_cells(id, &block, change, continues, window, cx);
        }
        let color = value.and_then(TextColor::read);
        let change = |slide: &mut Slide, id| match paint {
            Paint::Line => set_line(slide, id, LineChange::Color(color)),
            Paint::Fade => set_fade(slide, id, color, None),
            _ => set_word(slide, id, paint.name(), value),
        };
        self.format_each(continues, change, window, cx)
    }

    /// Takes the number that somebody wrote, or that a click on an arrow gave.
    fn write_number(
        &mut self,
        number: Number,
        step: Option<StepAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let unit = self.field_values(cx).length_unit();
        let at = Number::ALL.iter().position(|other| *other == number);
        let at = at.expect("one of them");
        let pane = self
            .slides
            .as_mut()
            .and_then(|slides| slides.format.as_mut());
        let Some(field) = pane.and_then(|pane| pane.numbers.get_mut(at)) else {
            return;
        };
        let text = field.input.read(cx).value();
        if text == field.written && step.is_none() {
            return;
        }
        let value = number.read(&text, unit).and_then(|value| {
            let by = number.step(value, unit);
            let value = match step {
                Some(StepAction::Increment) => value + by,
                Some(StepAction::Decrement) => value - by,
                None => return Some(value),
            };
            // It stays in what it can be.
            number.read(&number.written(value, unit), unit)
        });
        // What cannot be read is as it was, and the rest is written as the panel writes it.
        field.written = "\0".to_owned();
        if let Some(value) = value {
            match number.name() {
                Some(name) => self.format_number(name, value, window, cx),
                None if number == Number::Column => {
                    if let Some((id, block)) = self.format_cells() {
                        self.widen_columns(id, &block, value, window, cx);
                    }
                }
                None => self.place_number(number, value, window, cx),
            }
        }
        cx.notify();
    }

    fn format_number(
        &mut self,
        name: &'static str,
        value: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if name == "turn" {
            self.turn_chosen(value, window, cx);
            return;
        }
        if name == "border" {
            if let Some(weight) = Weight::new(value) {
                let change =
                    |slide: &mut Slide, id| set_line(slide, id, LineChange::Weight(weight));
                self.format_each(false, change, window, cx);
            }
            return;
        }
        let value = match name {
            "transparency" => (value > 0.).then(|| format!("{}%", plain(value))),
            _ => Some(plain(value).to_string()),
        };
        self.format_word(name, value.as_deref(), window, cx);
    }

    /// Turns what is chosen, which has a place of its own then.
    pub(super) fn turn_chosen(
        &mut self,
        degrees: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let degrees = plain(degrees % 360.);
        self.arrange_with(
            |scene, ids| {
                let rooms = ids.iter();
                let rooms = rooms.filter_map(|id| Some((*id, scene.placed(*id)?.rect)));
                rooms.collect()
            },
            |slide, id| {
                if !slide.thing(id).is_some_and(|thing| takes(thing, "turn")) {
                    return;
                }
                let turn = (degrees != 0.).then(|| degrees.to_string());
                slide.set(id, "turn", turn.as_deref());
            },
            window,
            cx,
        );
    }

    /// Gives all of them the same side or the same corner.
    fn place_number(
        &mut self,
        number: Number,
        value: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let places = |scene: hand::Scene<'_>, ids: &[Id]| {
            let place = |id: &Id| {
                let mut rect = scene.placed(*id)?.rect;
                let thing = scene.slide.thing(*id)?;
                // A picture keeps its form.
                let is_kept = matches!(thing.kind, Kind::Picture(_))
                    && !thing.attributes.has("shape")
                    && !thing.attributes.covers();
                let form = rect.width / rect.height.max(1.);
                match number {
                    Number::Left => rect.left = value,
                    Number::Top => rect.top = value,
                    Number::Width => {
                        rect.width = value;
                        if is_kept {
                            rect.height = value / form;
                        }
                    }
                    _ => {
                        rect.height = value;
                        if is_kept {
                            rect.width = value * form;
                        }
                    }
                }
                Some((*id, rect))
            };
            ids.iter().filter_map(place).collect()
        };
        self.arrange_with(places, |_, _| {}, window, cx);
    }

    fn write_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self
            .slides
            .as_mut()
            .and_then(|slides| slides.format.as_mut());
        let Some((pane, paint)) = pane.and_then(|pane| pane.open.map(|paint| (pane, paint))) else {
            return;
        };
        let text = pane.code.input.read(cx).value();
        if text == pane.code.written {
            return;
        }
        pane.code.written = "\0".to_owned();
        if let Some(color) = read_color(&text) {
            self.paint(paint, Some(&color), false, window, cx);
        }
        cx.notify();
    }

    fn write_strip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let slides = self.slides.as_mut();
        let Some(pane) = slides.and_then(|slides| slides.format.as_mut()) else {
            return;
        };
        let Some(text) = pane.title.take(cx) else {
            return;
        };
        self.format_word(
            "title",
            Some(&*text).filter(|text| !text.is_empty()),
            window,
            cx,
        );
        cx.notify();
    }

    fn write_alt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let slides = self.slides.as_mut();
        let Some(pane) = slides.and_then(|slides| slides.format.as_mut()) else {
            return;
        };
        let Some(alt) = pane.alt.take(cx) else {
            return;
        };
        let change = |slide: &mut Slide, id| {
            let picture = slide.thing(id);
            let picture = picture.and_then(|thing| folio_print::picture_saying(thing, &alt));
            picture.is_some_and(|picture| slide.show_picture(id, &picture))
        };
        self.format_each(false, change, window, cx);
        cx.notify();
    }

    fn run_picture(&mut self, tool: PictureTool, window: &mut Window, cx: &mut Context<Self>) {
        match tool {
            PictureTool::Crop => self.run_for_slides(Command::CropPicture, window, cx),
            PictureTool::ResetSize => self.run_for_slides(Command::ResetPictureSize, window, cx),
            PictureTool::Alt => self.write_alt(window, cx),
        }
    }

    /// Opens the panel where one writes what the picture shows.
    pub(super) fn edit_picture_alt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_writing(window, cx);
        self.show_format(None, window, cx);
        let pane = self.format_pane(window, cx);
        let focus = pane.alt.input.focus_handle(cx);
        focus.focus(window, cx);
    }

    /// Something in the panel is dragged to this part of its width and height.
    fn dial(
        &mut self,
        dial: Dial,
        (across, down): (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self
            .slides
            .as_mut()
            .and_then(|slides| slides.format.as_mut());
        let Some(pane) = pane else {
            return;
        };
        let continues = pane.is_changed;
        let is_done = if dial == Dial::Transparency {
            let share = (across * 100.).round();
            let value = (share > 0.).then(|| format!("{share}%"));
            let change =
                |slide: &mut Slide, id| set_word(slide, id, "transparency", value.as_deref());
            self.format_each(continues, change, window, cx)
        } else {
            let Some(paint) = pane.open else {
                return;
            };
            match dial {
                Dial::Hue => {
                    // The last one is the first one again.
                    pane.mixed.hue = across.min(0.999);
                    // A grey has every hue, and so nothing would change.
                    if pane.mixed.strength < 0.02 || pane.mixed.light < 0.02 {
                        (pane.mixed.strength, pane.mixed.light) = (0.7, 0.8);
                    }
                }
                _ => (pane.mixed.strength, pane.mixed.light) = (across, 1. - down),
            }
            let color = code(pane.mixed.color());
            self.paint(paint, Some(&color), continues, window, cx)
        };
        let pane = self
            .slides
            .as_mut()
            .and_then(|slides| slides.format.as_mut());
        if let Some(pane) = pane {
            pane.is_changed |= is_done;
        }
        cx.notify();
    }

    /// Writes what the presentation says into the fields that say something else.
    fn read_format(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let unit = self.field_values(cx).length_unit();
        self.format_pane(window, cx);
        let slides = self.slides.as_mut().expect("slides");
        let ids = slides.formatted();
        let slide = slides.current();
        let things: Vec<_> = ids.iter().filter_map(|id| slide?.thing(*id)).collect();
        let numbers = Number::ALL.map(|number| {
            let value = Slides::shared(&things, |thing| {
                Some(number.written(slides.number(number, thing)?, unit))
            });
            value.unwrap_or_default()
        });
        let open = slides.format.as_ref().and_then(|pane| pane.open);
        let block = slides.block();
        let edges = slides.format.as_ref().map_or(Edges::All, |pane| pane.edges);
        let color = open.and_then(|paint| {
            let value = slides.painted(paint, &things, block.as_ref(), edges);
            slides.resolved(&value??)
        });
        let title = Slides::shared(&things, |thing| Some(thing.attributes.get("title")));
        let title = title.flatten().unwrap_or_default().to_owned();
        let alt = things.first().filter(|_| things.len() == 1);
        let alt = alt.and_then(|thing| folio_print::picture_alt(thing));
        let alt = alt.unwrap_or_default();
        let of = (slides.slide, ids, block);
        let pane = slides.format.as_mut().expect("it is there now");
        if pane.of != of {
            // What is not written yet belonged to something else.
            for field in pane.numbers.iter_mut().chain([&mut pane.code]) {
                field.written = "\0".to_owned();
            }
            pane.title.forget();
            pane.alt.forget();
        }
        pane.of = of;
        if pane.held.is_none()
            && let Some(color) = color
            && pane.mixed.color() != color
        {
            let hue = pane.mixed.hue;
            pane.mixed = Mixed::of(color);
            if pane.mixed.strength == 0. {
                pane.mixed.hue = hue;
            }
        }
        let color = color.map_or(String::new(), |color| code(color).to_uppercase());
        pane.title.show(title, window, cx);
        pane.alt.show(alt, window, cx);
        let fields = pane.numbers.iter_mut().chain([&mut pane.code]);
        for (field, value) in fields.zip(numbers.into_iter().chain([color])) {
            if field.written != value {
                field.written.clone_from(&value);
                let write = |input: &mut InputState, cx: &mut Context<InputState>| {
                    input.set_value(value, window, cx);
                };
                field.input.update(cx, write);
            }
        }
    }

    /// All that is on the slide, from front to back. A click chooses it, also below others.
    fn things_list(&self, p: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let slides = self.slides.as_ref()?;
        let slide = slides.current()?;
        let painted = slide.root.painted().into_iter().rev();
        let things: Vec<_> = painted
            .filter(|thing| !thing.kind.is_group() && thing.kind != Kind::Speaker)
            .map(|thing| thing.id)
            .collect();
        let rows = things.iter().map(|&id| {
            let is_chosen = slides.chosen.contains(&id);
            let name = self.name_of(slides.slide, id);
            tools::action(("format-on-slide", id as usize), name, p, cx)
                .selected(is_chosen)
                .toggled(is_chosen)
                .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                    view.finish_writing(window, cx);
                    let Some(slides) = &mut view.slides else {
                        return;
                    };
                    let mut chosen = vec![id];
                    if event.modifiers().secondary(cx) || event.modifiers().shift {
                        let others = slides.chosen.iter().filter(|other| **other != id);
                        chosen = others.copied().collect();
                        if chosen.len() == slides.chosen.len() {
                            chosen.push(id);
                        }
                    }
                    slides.choose(chosen);
                    cx.notify();
                }))
        });
        let list = tools::section(tr("slides-on-slide"), p, cx).children(rows);
        (!things.is_empty()).then_some(list)
    }

    pub(crate) fn format_panel(
        &mut self,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.lay_out(cx);
        self.read_format(window, cx);
        let slides = self.slides.as_ref().expect("slides");
        let slide = slides.current();
        let pane = slides.format.as_ref().expect("it is there now");
        let things = pane.of.1.iter().filter_map(|id| slide?.thing(*id));
        let things: Vec<_> = things.collect();
        let any = |is_it: &dyn Fn(&Thing) -> bool| things.iter().any(|thing| is_it(thing));
        let has = |name: &'static str| any(&|thing| takes(thing, name));
        let is_slide = any(&|thing| thing.kind == Kind::Slide);
        let form = Form {
            slides,
            pane,
            things: &things,
            p,
        };
        let mut sections = Vec::new();
        if any(&|thing| thing.kind == Kind::Table) && things.len() == 1 {
            sections.push(form.part(cx));
        }
        if let Some(block) = &pane.of.2 {
            sections.extend(form.cells(block, cx));
            return scrolled(tools::panel().children(sections), cx);
        }
        if has("show") {
            sections.push(form.window(cx));
        }
        if things.len() == 1 && any(&|thing| matches!(thing.kind, Kind::Picture(_))) {
            let is_cropping = slides.is_cropping();
            sections.push(tools::picture(
                &pane.alt,
                is_cropping,
                p,
                cx,
                Self::run_picture,
            ));
        }
        if !is_slide {
            sections.push(form.arranging(cx));
        }
        if any(&|thing| Paint::Fill.is_for(thing)) {
            let title = tr(if is_slide {
                "slides-background"
            } else {
                "slides-fill"
            });
            let mut fill = tools::section(title, p, cx).child(form.colors(Paint::Fill, cx));
            let can_fade = form.word("fill").is_none_or(|fill| fill.is_some());
            if can_fade && pane.of.2.is_none() {
                let into = form.colors(Paint::Fade, cx);
                fill = fill.child(tools::field(tr("slides-fade"), into, p, cx));
                fill = fill.children(form.fade_ways(cx));
            }
            if !is_slide {
                fill = fill.child(form.transparency(cx));
            }
            sections.push(fill);
        }
        if is_slide {
            sections.push(form.slide(cx));
            sections.extend(self.things_list(p, cx));
            let sections = tools::panel().children(sections);
            return scrolled(sections, cx);
        }
        let is_line = things.iter().all(|thing| is_line(thing));
        let title = match is_line {
            true => "slides-line-look",
            false => "slides-border",
        };
        let mut line = tools::section(tr(title), p, cx)
            .child(form.colors(Paint::Line, cx))
            .child(form.number(Number::Thickness, cx))
            .child(form.dashes(cx));
        if has("arrow") {
            line = line.child(form.ends(cx));
        }
        if has("shadow") {
            let is_on = things.iter().all(|thing| thing.attributes.has("shadow"));
            let shadow = tools::action("format-shadow", tr("slides-shadow"), p, cx)
                .selected(is_on)
                .toggled(is_on)
                .on_click(cx.listener(move |view, _, window, cx| {
                    let change = |slide: &mut Slide, id| {
                        let can = slide.thing(id).is_some_and(|thing| takes(thing, "shadow"));
                        can && match is_on {
                            true => slide.set(id, "shadow", None),
                            false => slide.mark(id, "shadow"),
                        }
                    };
                    view.format_each(false, change, window, cx);
                }));
            line = line.child(shadow);
        }
        sections.push(line);
        if has("shape") {
            let mut shape = tools::section(tr("slides-shape"), p, cx).child(form.shapes(cx));
            if has("corner") {
                shape = shape.child(form.number(Number::Corner, cx));
            }
            if has("fit") {
                shape = shape.child(form.fill_frame(cx));
            }
            sections.push(shape);
        }
        if has("title") {
            let title = input(&pane.title.input, cx);
            let title = tools::section(tr("slides-strip"), p, cx).child(title);
            sections.push(title);
        }
        if any(&|thing| Paint::Text.is_for(thing)) {
            let mut text = tools::section(tr("slides-text"), p, cx)
                .child(form.colors(Paint::Text, cx))
                .child(form.number(Number::Size, cx))
                .child(form.position(cx));
            if has("margin") {
                text = text
                    .child(form.number(Number::LineSpacing, cx))
                    .child(form.number(Number::ParagraphSpacing, cx))
                    .child(form.number(Number::Margin, cx));
            }
            sections.push(text);
        }
        let pair = |a, b| {
            div()
                .flex()
                .gap(metrics::S8)
                .child(form.number(a, cx).flex_1().min_w(Pixels::ZERO))
                .child(form.number(b, cx).flex_1().min_w(Pixels::ZERO))
        };
        let mut place = tools::section(tr("slides-place"), p, cx)
            .child(pair(Number::Width, Number::Height))
            .child(pair(Number::Left, Number::Top));
        if has("turn") {
            place = place.child(form.number(Number::Turn, cx));
        }
        sections.push(place);
        sections.extend(self.things_list(p, cx));
        scrolled(tools::panel().children(sections), cx)
    }
}

pub(super) fn scrolled(panel: Div, cx: &mut Context<DocumentView>) -> AnyElement {
    div()
        .id("format-panel")
        .test_support()
        .flex_1()
        .min_h(Pixels::ZERO)
        .overflow_y_scroll()
        .capture_any_mouse_up(cx.listener(|view, _: &MouseUpEvent, window, cx| {
            view.leave_panel(window, cx);
        }))
        .child(panel.gap(metrics::S16))
        .into_any_element()
}

/// Gives a thing a word, if it can have it.
pub(super) fn set_word(slide: &mut Slide, id: Id, name: &str, value: Option<&str>) -> bool {
    if !slide.thing(id).is_some_and(|thing| takes(thing, name)) {
        return false;
    }
    // Without this shape its corners say nothing.
    let has_corner = name == "shape" && value != Some("rounded");
    if has_corner {
        slide.set(id, "corner", None);
    }
    slide.set(id, name, value)
}

/// What the panel shows, and how.
struct Form<'a> {
    slides: &'a Slides,
    pane: &'a FormatPane,
    things: &'a [&'a Thing],
    p: Palette,
}

type Cx<'a> = Context<'a, DocumentView>;

impl Form<'_> {
    /// The word that all have in common. `Some(None)` if none of them has it.
    fn word(&self, name: &str) -> Option<Option<&str>> {
        let things = self.things.iter().copied();
        let things: Vec<_> = things.filter(|thing| takes(thing, name)).collect();
        Slides::shared(&things, |thing| Some(thing.attributes.get(name)))
    }

    fn number(&self, number: Number, cx: &Cx<'_>) -> Div {
        let at = Number::ALL.iter().position(|other| *other == number);
        let field = &self.pane.numbers[at.expect("one of them")];
        let label = tr(number.label());
        let view = cx.entity();
        let control = tools::number(&field.input, label.clone(), self.p, cx, |_, _| None).on_step(
            move |step, window, cx| {
                view.update(cx, |view, cx| {
                    view.write_number(number, Some(step), window, cx);
                });
            },
        );
        let control = div().id(number.label()).test_support().child(control);
        tools::field(label, control, self.p, cx)
    }

    fn colors(&self, paint: Paint, cx: &Cx<'_>) -> Div {
        let p = self.p;
        let block = self.pane.of.2.as_ref();
        let things = self.things.iter().copied();
        let things: Vec<_> = things.filter(|thing| paint.is_for(thing)).collect();
        let value = self
            .slides
            .painted(paint, self.things, block, self.pane.edges);
        let value = value.as_ref().map(Option::as_deref);
        let is_open = self.pane.open == Some(paint);
        let color = match value {
            Some(Some(value)) => self.slides.resolved(value),
            // What it is by itself.
            Some(None) if block.is_some() => match paint {
                Paint::Fill | Paint::Fade => None,
                Paint::Text => self.slides.chosen_cells().first().map(|cell| cell.ink),
                Paint::Line => {
                    let line = self.line();
                    line.flatten().flatten().map(|_| [0; 3])
                }
            },
            Some(None) => things.first().and_then(|thing| match paint {
                Paint::Text => {
                    let placed = self.slides.scene()?.placed(thing.id)?;
                    Some(placed.text.as_ref()?.ink)
                }
                Paint::Line => {
                    let color = color_value(thing.border()?.color.unwrap_or(BLACK));
                    self.slides.resolved(&color)
                }
                _ => None,
            }),
            None => None,
        };
        let none = match paint {
            Paint::Fill => tr("slides-fill-none"),
            Paint::Fade => tr("slides-fade-none"),
            Paint::Line if block.is_none() && !things.iter().any(|thing| is_line(thing)) => {
                tr("slides-border-none")
            }
            Paint::Line | Paint::Text => tr("color-automatic"),
        };
        let name = match value {
            // They have different ones.
            None => SharedString::default(),
            Some(None) => none.clone(),
            Some(Some(value)) => color_name(value),
        };
        let id = match paint {
            Paint::Fill => "format-fill",
            Paint::Fade => "format-fade",
            Paint::Line => "format-line",
            Paint::Text => "format-text",
        };
        let glyph = match is_open {
            true => regular::CHEVRON_UP,
            false => regular::CHEVRON_DOWN,
        };
        let chosen = button(id, p, cx)
            .w_full()
            .border(metrics::SEPARATOR)
            .border_color(p.border)
            .accessibility_label(name.clone())
            .toggled(is_open)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .gap(metrics::S8)
                    .child(chip(color, p).size(metrics::ICON))
                    .child(
                        div()
                            .flex_1()
                            .text_size(metrics::text(cx))
                            .text_left()
                            .child(name),
                    )
                    .child(icon(glyph, metrics::SMALL_ICON, p.muted)),
            )
            .on_click(cx.listener(move |view, _, window, cx| {
                let pane = view.format_pane(window, cx);
                pane.open = (!is_open).then_some(paint);
                pane.is_mixing = false;
                cx.notify();
            }));
        let shown = div().flex().flex_col().gap(metrics::S6).child(chosen);
        if !is_open {
            return shown;
        }
        let current = value.flatten();
        let mark = |value: String, label: SharedString| {
            let color = self.slides.resolved(&value);
            let is_chosen = current == Some(value.as_str());
            button(SharedString::from(format!("{id}-{value}")), p, cx)
                .h(metrics::S24)
                .w_full()
                .p(Pixels::ZERO)
                .rounded(metrics::RADIUS)
                .accessibility_label(label.clone())
                .tooltip(label)
                .toggled(is_chosen)
                .child(chip(color, p).size_full().when(is_chosen, |chip| {
                    chip.border(metrics::S2).border_color(p.accent)
                }))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.paint(paint, Some(&value), false, window, cx);
                }))
        };
        let row = |marks: Vec<Button>| {
            let mut free = COLUMNS - marks.len().min(COLUMNS);
            let marks = marks.into_iter().map(|mark| {
                div()
                    .flex_1()
                    .min_w(Pixels::ZERO)
                    .child(mark)
                    .into_any_element()
            });
            let marks: Vec<_> = marks.collect();
            let mut row = div().flex().gap(metrics::S4).children(marks);
            while free > 0 {
                row = row.child(div().flex_1());
                free -= 1;
            }
            row
        };
        let tones = Tone::ALL.iter().map(|tone| tone.name().to_owned());
        let tones = tones.map(|value| {
            let label = color_name(&value);
            mark(value, label)
        });
        let mut grid = div().flex().flex_col().gap(metrics::S4);
        grid = grid.child(row(tones.collect()));
        for colors in COLORS.chunks(COLUMNS) {
            let colors = colors.iter();
            let marks = colors.map(|(value, label)| mark((*value).to_owned(), tr(label)));
            grid = grid.child(row(marks.collect()));
        }
        let used = self.slides.used_colors();
        if !used.is_empty() {
            let title = div()
                .pt(metrics::S4)
                .text_size(metrics::text_small(cx))
                .text_color(p.muted)
                .child(tr("slides-colors-used"));
            grid = grid.child(title);
            for colors in used.chunks(COLUMNS) {
                let marks = colors.iter().map(|value| {
                    let label = color_name(value);
                    mark(value.clone(), label)
                });
                grid = grid.child(row(marks.collect()));
            }
        }
        let is_mixing = self.pane.is_mixing;
        let choices = div()
            .flex()
            .gap(metrics::S4)
            .child(
                button("format-no-color", p, cx)
                    .flex_1()
                    .label_text(none, cx)
                    .selected(value == Some(None))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.paint(paint, None, false, window, cx);
                    })),
            )
            .child(
                button("format-any-color", p, cx)
                    .flex_1()
                    .label_text(tr("slides-any-color"), cx)
                    .toggled(is_mixing)
                    .selected(is_mixing)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.format_pane(window, cx).is_mixing = !is_mixing;
                        cx.notify();
                    })),
            );
        let screen = button("format-screen-color", p, cx)
            .w_full()
            .label_text(tr("color-from-screen"), cx)
            .on_click(cx.listener(move |_, _, window, cx| {
                let view = cx.weak_entity();
                shell::screen_color::pick(window, cx, move |color, window, cx| {
                    let _ = view.update(cx, |view, cx| {
                        let color = shell::screen_color::code(color);
                        view.paint(paint, Some(&color), false, window, cx);
                    });
                });
            }));
        shown
            .child(grid)
            .child(choices)
            .child(screen)
            .when(is_mixing, |shown| shown.child(self.mixer(cx)))
    }

    /// Which way the fill goes into its other colour, drawn with both.
    fn fade_ways(&self, cx: &Cx<'_>) -> Option<Div> {
        let p = self.p;
        let own = Slides::shared(self.things, |thing| Some(own_fade(thing)))??;
        let accent = folio_print::accent(self.slides.deck.look());
        let from = self.things.first()?.attributes.color("fill", accent)?;
        let (from, to) = (ink(from), ink(own.color.with(accent)));
        let ways = FadeWay::ALL.map(|way| {
            let is_chosen = own.way == way;
            let label = tr(match way {
                FadeWay::Down => "slides-fade-down",
                FadeWay::Right => "slides-fade-right",
                FadeWay::DownRight => "slides-fade-down-right",
                FadeWay::DownLeft => "slides-fade-down-left",
                FadeWay::Out => "slides-fade-out",
            });
            let mark = div()
                .size(metrics::ICON)
                .rounded(metrics::RADIUS)
                .border(metrics::SEPARATOR)
                .border_color(p.border);
            let mark = match fade_paint(from, to, way) {
                Some(paint) => mark.bg(paint),
                None => mark.bg(to).flex().items_center().justify_center().child(
                    div()
                        .size(metrics::S8)
                        .rounded(metrics::RADIUS_FULL)
                        .bg(from),
                ),
            };
            button(("format-fade-way", way as usize), p, cx)
                .h(metrics::control_small(cx))
                .accessibility_label(label.clone())
                .tooltip(label)
                .selected(is_chosen)
                .toggled(is_chosen)
                .child(mark)
                .on_click(cx.listener(move |view, _, window, cx| {
                    let change = |slide: &mut Slide, id| set_fade(slide, id, None, Some(way));
                    view.format_each(false, change, window, cx);
                }))
        });
        Some(tools::segments(p, ways))
    }

    /// Every colour there is: a field of one hue, all hues, and the code.
    fn mixer(&self, cx: &Cx<'_>) -> Div {
        let mixed = self.pane.mixed;
        let hue = hsla(mixed.hue, 1., 0.5, 1.);
        let stop = |color: Hsla, at: f32| linear_color_stop(color, at);
        let clear = |color: Hsla| color.opacity(0.);
        let whole = || {
            div()
                .absolute()
                .inset(Pixels::ZERO)
                .rounded(metrics::RADIUS)
        };
        let field = div()
            .h(metrics::COLOR_FIELD)
            .child(whole().bg(linear_gradient(90., stop(white(), 0.), stop(hue, 1.))))
            .child(whole().bg(linear_gradient(
                180.,
                stop(clear(black()), 0.),
                stop(black(), 1.),
            )));
        let field = self.dial(
            Dial::Field,
            field,
            (mixed.strength, 1. - mixed.light),
            ink(mixed.color()),
            cx,
        );
        let hues = (0..6).map(|part| {
            let at = |part: i32| hsla(part as f32 / 6., 1., 0.5, 1.);
            div()
                .flex_1()
                .h_full()
                .when(part == 0, |it| it.rounded_l(metrics::RADIUS))
                .when(part == 5, |it| it.rounded_r(metrics::RADIUS))
                .bg(linear_gradient(
                    90.,
                    stop(at(part), 0.),
                    stop(at(part + 1), 1.),
                ))
        });
        let hues = div()
            .h(metrics::S16)
            .child(div().absolute().inset(Pixels::ZERO).flex().children(hues));
        let hues = self.dial(Dial::Hue, hues, (mixed.hue, 0.5), hue, cx);
        div()
            .flex()
            .flex_col()
            .gap(metrics::S8)
            .child(field)
            .child(hues)
            .child(
                input(&self.pane.code.input, cx)
                    .id("format-code")
                    .aria_label(tr("slides-color-code"))
                    .prefix(chip(Some(mixed.color()), self.p).size(metrics::ICON)),
            )
    }

    /// Something to drag in, with a knob at a part of its width and height.
    fn dial(
        &self,
        dial: Dial,
        area: Div,
        (across, down): (f32, f32),
        color: Hsla,
        cx: &Cx<'_>,
    ) -> impl IntoElement + use<> {
        let size = metrics::S12;
        let knob = div()
            .absolute()
            .left(relative(across.clamp(0., 1.)))
            .top(relative(down.clamp(0., 1.)))
            .ml(-size / 2.)
            .mt(-size / 2.)
            .size(size)
            .rounded(metrics::RADIUS_FULL)
            .bg(color)
            .border(metrics::S2)
            .border_color(white())
            .shadow_md();
        let view = cx.entity();
        let watch = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let part = move |at: Point<Pixels>| {
                    let at = at - bounds.origin;
                    let of =
                        |at: Pixels, all: Pixels| (at / all.max(metrics::SEPARATOR)).clamp(0., 1.);
                    (of(at.x, bounds.size.width), of(at.y, bounds.size.height))
                };
                let moves = view.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    moves.update(cx, |view, cx| {
                        if view.holds_dial(dial) {
                            if event.pressed_button == Some(MouseButton::Left) {
                                view.dial(dial, part(event.position), window, cx);
                            } else {
                                view.hold_dial(None);
                            }
                            cx.stop_propagation();
                        }
                    });
                });
                let ends = view.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        ends.update(cx, |view, _| {
                            if view.holds_dial(dial) {
                                view.hold_dial(None);
                            }
                        });
                    }
                });
            },
        );
        let seen = std::rc::Rc::new(Cell::new(Bounds::default()));
        let shown = seen.clone();
        let bounds = canvas(move |bounds, _, _| shown.set(bounds), |_, (), _, _| {});
        let (id, label) = match dial {
            Dial::Field => ("format-strength", "slides-color-field"),
            Dial::Hue => ("format-hue", "slides-color-hue"),
            Dial::Transparency => ("format-transparency", "slides-transparency"),
        };
        area.id(id)
            .aria_label(tr(label))
            .relative()
            .w_full()
            .cursor(match dial {
                Dial::Field => CursorStyle::Crosshair,
                _ => CursorStyle::PointingHand,
            })
            .child(bounds.absolute().size_full())
            .child(watch.absolute().size_full())
            .child(knob)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    let bounds = seen.get();
                    let at = event.position - bounds.origin;
                    let of =
                        |at: Pixels, all: Pixels| (at / all.max(metrics::SEPARATOR)).clamp(0., 1.);
                    view.finish_format(window, cx);
                    view.hold_dial(Some(dial));
                    let part = (of(at.x, bounds.size.width), of(at.y, bounds.size.height));
                    view.dial(dial, part, window, cx);
                    cx.stop_propagation();
                }),
            )
            .test_support()
    }

    fn transparency(&self, cx: &Cx<'_>) -> Div {
        let p = self.p;
        let shares = self.things.iter();
        let shares = shares.filter(|thing| takes(thing, "transparency"));
        let share = shares.map(|thing| 1. - thing.attributes.opacity()).next();
        let line = div()
            .absolute()
            .left(Pixels::ZERO)
            .right(Pixels::ZERO)
            .top(metrics::S6)
            .h(metrics::S3)
            .rounded(metrics::RADIUS_FULL)
            .bg(p.border);
        let area = div().h(metrics::S16).child(line);
        let dial = self.dial(
            Dial::Transparency,
            area,
            (share.unwrap_or(0.), 0.5),
            p.accent,
            cx,
        );
        self.number(Number::Transparency, cx).child(dial)
    }

    /// A few choices beside one another.
    fn choices<T: PartialEq + Copy + 'static>(
        &self,
        choices: &[(T, &'static str, &'static str)],
        current: Option<T>,
        set: impl Fn(&mut Slide, Id, T) -> bool + Copy + 'static,
        cx: &Cx<'_>,
    ) -> Div {
        let p = self.p;
        let buttons = choices.iter().map(|&(choice, label, glyph)| {
            let is_chosen = current == Some(choice);
            button(label, p, cx)
                .h(metrics::control_small(cx))
                .accessibility_label(tr(label))
                .tooltip(tr(label))
                .child(icon(glyph, metrics::ICON, p.ink))
                .selected(is_chosen)
                .toggled(is_chosen)
                .on_click(cx.listener(move |view, _, window, cx| {
                    let change = |slide: &mut Slide, id| set(slide, id, choice);
                    view.format_each(false, change, window, cx);
                }))
        });
        tools::segments(p, buttons.collect::<Vec<_>>())
    }

    fn dashes(&self, cx: &Cx<'_>) -> Div {
        let choices = [
            (
                Pattern::Solid,
                key("slides-dash-solid"),
                regular::LINE_SOLID,
            ),
            (
                Pattern::Dashed,
                key("slides-dash-dashed"),
                regular::LINE_DASHED,
            ),
            (
                Pattern::Dotted,
                key("slides-dash-dotted"),
                regular::LINE_DOTTED,
            ),
        ];
        let pattern = |thing: &Thing| {
            Some(
                thing
                    .border()
                    .map_or(Pattern::Solid, |line| line.style.pattern),
            )
        };
        let current = Slides::shared(self.things, pattern);
        let set =
            |slide: &mut Slide, id, pattern| set_line(slide, id, LineChange::Pattern(pattern));
        let choices = self.choices(&choices, current, set, cx);
        tools::field(tr("slides-dash"), choices, self.p, cx)
    }

    fn ends(&self, cx: &Cx<'_>) -> Div {
        let choices = [
            ((false, false), key("slides-ends-none"), regular::LINE_FREE),
            (
                (true, false),
                key("slides-ends-start"),
                regular::LINE_ARROW_START,
            ),
            ((false, true), key("slides-ends-end"), regular::LINE_ARROW),
            ((true, true), key("slides-ends-both"), regular::LINE_ARROWS),
        ];
        let set = |slide: &mut Slide, id, ends| match ends {
            (false, false) => set_word(slide, id, "arrow", None),
            (true, false) => set_word(slide, id, "arrow", Some("start")),
            // The word stands alone.
            (false, true) => {
                let can = slide.thing(id).is_some_and(|thing| takes(thing, "arrow"));
                can && slide.mark(id, "arrow")
            }
            (true, true) => set_word(slide, id, "arrow", Some("both")),
        };
        let lines = self.things.iter().copied();
        let lines: Vec<_> = lines.filter(|thing| takes(thing, "arrow")).collect();
        let current = Slides::shared(&lines, |thing| Some(thing.heads()));
        let choices = self.choices(&choices, current, set, cx);
        tools::field(tr("slides-ends"), choices, self.p, cx)
    }

    /// What the panel is about: the chosen cells, or the table.
    fn part(&self, cx: &Cx<'_>) -> Div {
        let p = self.p;
        let is_cells = self.pane.of.2.is_some();
        let parts = [
            (true, key("slides-table-cells")),
            (false, key("slides-table-whole")),
        ];
        let parts = parts.map(|(of_cells, label)| {
            let is_chosen = is_cells == of_cells;
            button(label, p, cx)
                .h(metrics::control_small(cx))
                .label_text(tr(label), cx)
                .selected(is_chosen)
                .toggled(is_chosen)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.finish_writing(window, cx);
                    if let Some(slides) = view.slides.as_mut().filter(|_| !is_chosen) {
                        if of_cells {
                            slides.choose_all_cells();
                        } else {
                            slides.cells = None;
                        }
                    }
                    cx.notify();
                }))
        });
        tools::segments(p, parts)
    }

    /// How the chosen cells look, and how wide their columns are.
    fn cells(&self, block: &Block, cx: &Cx<'_>) -> [Div; 4] {
        let p = self.p;
        let section = |title| tools::section(tr(title), p, cx);
        let action = |command: Command| {
            tools::action(command.name(), command.label(), p, cx).on_click(cx.listener(
                move |view, _, window, cx| {
                    view.change_table(command, window, cx);
                },
            ))
        };
        [
            section("slides-fill").child(self.colors(Paint::Fill, cx)),
            section("slides-cell-lines")
                .child(self.edges(block, cx))
                .child(self.lines(cx))
                .child(self.colors(Paint::Line, cx)),
            section("slides-text")
                .child(self.colors(Paint::Text, cx))
                .child(self.alignment(cx)),
            section("slides-columns")
                .child(self.number(Number::Column, cx))
                .child(action(Command::TableEqualColumns))
                .child(action(Command::TableFitColumns)),
        ]
    }

    /// What the chosen lines of the chosen cells have in common.
    fn line(&self) -> Option<Option<Option<CellLine>>> {
        self.slides
            .line_of(self.pane.of.2.as_ref()?, self.pane.edges)
    }

    /// Which lines the rest is about. One that is not there yet is drawn.
    fn edges(&self, block: &Block, cx: &Cx<'_>) -> Div {
        let p = self.p;
        let choices = [
            (Edges::All, key("slides-edges-all"), regular::BORDER_ALL),
            (
                Edges::Outside,
                key("slides-edges-outside"),
                regular::BORDER_OUTSIDE,
            ),
            (
                Edges::Inside,
                key("slides-edges-inside"),
                regular::BORDER_INSIDE,
            ),
            (Edges::Top, key("slides-edges-top"), regular::BORDER_TOP),
            (
                Edges::Bottom,
                key("slides-edges-bottom"),
                regular::BORDER_BOTTOM,
            ),
            (Edges::Left, key("slides-edges-left"), regular::BORDER_LEFT),
            (
                Edges::Right,
                key("slides-edges-right"),
                regular::BORDER_RIGHT,
            ),
        ];
        let has_inside = self.slides.chosen_cells().len() > 1;
        let buttons = choices.map(|(edges, label, glyph)| {
            let is_chosen = self.pane.edges == edges;
            let is_drawn = self.slides.line_of(block, edges) != Some(None);
            button(label, p, cx)
                .h(metrics::control_small(cx))
                .accessibility_label(tr(label))
                .tooltip(tr(label))
                .child(icon(glyph, metrics::ICON, p.ink))
                .disabled(edges == Edges::Inside && !has_inside)
                .selected(is_chosen)
                .toggled(is_chosen)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.format_pane(window, cx).edges = edges;
                    if !is_drawn {
                        view.draw_lines(Some(Some(THIN)), window, cx);
                    }
                    cx.notify();
                }))
        });
        tools::segments(p, buttons)
    }

    fn lines(&self, cx: &Cx<'_>) -> Div {
        let p = self.p;
        let current = self.line();
        let label = |style| match style {
            LineStyle::THIN => key("slides-line-thin"),
            LineStyle::MEDIUM => key("slides-line-medium"),
            LineStyle::THICK => key("slides-line-thick"),
            LineStyle::DOUBLE => key("slides-line-double"),
            LineStyle::DOTTED => key("slides-dash-dotted"),
            _ => key("slides-dash-dashed"),
        };
        let own = current.flatten().flatten();
        let styles = LineStyle::ALL.into_iter().map(|style| {
            let is_chosen = own.is_some_and(|line| line.style == style);
            let line = CellLine {
                style,
                color: own.and_then(|line| line.color),
            };
            let sample = canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let from = bounds.left_center();
                    for part in line.parts((0., 0.), f32::from(bounds.size.width), false) {
                        let [x, y, width, height] = part.map(px);
                        let part = Bounds::new(from + point(x, y), size(width, height));
                        window.paint_quad(fill(part, p.ink));
                    }
                },
            );
            let label = label(style);
            button(label, p, cx)
                .h(metrics::control_small(cx))
                .accessibility_label(tr(label))
                .tooltip(tr(label))
                .child(sample.w(metrics::ICON).h(metrics::ICON))
                .selected(is_chosen)
                .toggled(is_chosen)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.draw_lines(Some(Some(line)), window, cx);
                }))
        });
        let whole = |id: &'static str, label, line: Option<Option<CellLine>>| {
            button(id, p, cx)
                .flex_1()
                .label_text(tr(label), cx)
                .selected(current == Some(line))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.draw_lines(line, window, cx);
                }))
        };
        div()
            .flex()
            .flex_col()
            .gap(metrics::S6)
            .child(tools::segments(p, styles.collect::<Vec<_>>()))
            .child(
                div()
                    .flex()
                    .gap(metrics::S4)
                    .child(whole("format-no-line", "slides-line-none", Some(None)))
                    .child(whole("format-usual-line", "slides-line-usual", None)),
            )
    }

    /// Where the words of the chosen columns stand.
    fn alignment(&self, cx: &Cx<'_>) -> Div {
        use folio_format::BlockAlignment;
        let p = self.p;
        let cells = self.slides.chosen_cells();
        let mut cells = cells.iter().map(|cell| match cell.alignment {
            Some(BlockAlignment::Center) => Command::TableAlignCenter,
            Some(BlockAlignment::Right) => Command::TableAlignRight,
            _ => Command::TableAlignLeft,
        });
        let first = cells.next();
        let current = first.filter(|first| cells.all(|other| other == *first));
        let choices = [
            Command::TableAlignLeft,
            Command::TableAlignCenter,
            Command::TableAlignRight,
        ];
        let buttons = choices.map(|command| {
            let is_chosen = current == Some(command);
            let glyph = match command {
                Command::TableAlignLeft => regular::TEXT_ALIGN_LEFT,
                Command::TableAlignCenter => regular::TEXT_ALIGN_CENTER,
                _ => regular::TEXT_ALIGN_RIGHT,
            };
            button(command.name(), p, cx)
                .h(metrics::control_small(cx))
                .accessibility_label(command.label())
                .tooltip(command.label())
                .child(icon(glyph, metrics::ICON, p.ink))
                .selected(is_chosen)
                .toggled(is_chosen)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.change_table(command, window, cx);
                }))
        });
        let choices = tools::segments(p, buttons);
        tools::field(tr("slides-column-align"), choices, p, cx)
    }

    fn position(&self, cx: &Cx<'_>) -> Div {
        let across = [
            (0, key("align-left"), regular::TEXT_ALIGN_LEFT),
            (1, key("align-center"), regular::TEXT_ALIGN_CENTER),
            (2, key("align-right"), regular::TEXT_ALIGN_RIGHT),
        ];
        let down = [
            (0, key("slides-vertical-top"), regular::ALIGN_TOP),
            (
                1,
                key("slides-vertical-middle"),
                regular::ALIGN_CENTER_VERTICAL,
            ),
            (2, key("slides-vertical-bottom"), regular::ALIGN_BOTTOM),
        ];
        fn at(word: Option<Option<&str>>, values: &[&str]) -> Option<usize> {
            match word? {
                None => Some(0),
                word => Some(values.iter().position(|value| Some(*value) == word)? + 1),
            }
        }
        const ACROSS: [&str; 2] = ["center", "right"];
        const DOWN: [&str; 2] = ["middle", "bottom"];
        fn set(slide: &mut Slide, id: Id, name: &str, at: usize, values: &[&str]) -> bool {
            let value = at.checked_sub(1).map(|at| values[at]);
            set_word(slide, id, name, value)
        }
        let current = at(self.word("align"), &ACROSS);
        let currently = at(self.word("vertical"), &DOWN);
        let row = |choices: Div| div().flex_1().min_w(Pixels::ZERO).child(choices);
        let choose = |slide: &mut Slide, id, at| set(slide, id, "align", at, &ACROSS);
        let across = self.choices(&across, current, choose, cx);
        let choose = |slide: &mut Slide, id, at| set(slide, id, "vertical", at, &DOWN);
        let down = self.choices(&down, currently, choose, cx);
        let both = div().flex().gap(metrics::S8);
        let both = both.child(row(across)).child(row(down));
        tools::field(tr("slides-text-align"), both, self.p, cx)
    }

    fn shapes(&self, cx: &Cx<'_>) -> Div {
        let p = self.p;
        let current = self.word("shape");
        let none = (None, tr("slides-shape-none"), regular::BORDER_NONE);
        let shapes = Shape::ALL.map(|shape| {
            (
                Some(shape.name()),
                sheet_view::shape_name(shape),
                sheet_view::shape_icon(shape),
            )
        });
        let shapes = std::iter::once(none).chain(shapes);
        let shapes = shapes.map(|(value, label, glyph)| {
            let is_chosen = current == Some(value);
            let id = format!("format-shape-{}", value.unwrap_or("none"));
            button(SharedString::from(id), p, cx)
                .size(metrics::control_small(cx))
                .p(Pixels::ZERO)
                .accessibility_label(label.clone())
                .tooltip(label)
                .selected(is_chosen)
                .toggled(is_chosen)
                .child(icon(glyph, metrics::ICON, p.ink))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.format_word("shape", value, window, cx);
                }))
        });
        div().flex().flex_wrap().gap(metrics::S2).children(shapes)
    }

    /// What is in front, how things line up, and how they stand.
    fn arranging(&self, cx: &Cx<'_>) -> Div {
        use Command::*;
        let p = self.p;
        let has_several = self.slides.free().len() > 1;
        let least = if self.slides.to_slide { 1 } else { 3 };
        let can_space = self.slides.free().len() >= least;
        let is_grouped = self.things.iter().any(|thing| thing.group().is_some());
        let run = |command: Command| {
            let is_off = match command {
                GroupThings => !has_several,
                UngroupThings => !is_grouped,
                SpaceAcross | SpaceDown => !can_space,
                _ => false,
            };
            button(
                SharedString::from(format!("format-{}", command.name())),
                p,
                cx,
            )
            .size(metrics::control_small(cx))
            .p(Pixels::ZERO)
            .accessibility_label(command.label())
            .tooltip(command.label())
            .disabled(is_off)
            .children(
                command
                    .icon(p)
                    .map(|it| it.disabled(is_off, p).render(metrics::ICON)),
            )
            .on_click(cx.listener(move |view, _, window, cx| {
                view.run_for_slides(command, window, cx);
            }))
        };
        let row = |commands: &[Command]| {
            let row = div().flex().flex_wrap().gap(metrics::S2);
            row.children(commands.iter().copied().map(run))
        };
        let to_slide = tools::action("format-align-to-slide", AlignToSlide.label(), p, cx)
            .selected(self.slides.to_slide)
            .toggled(self.slides.to_slide)
            .on_click(cx.listener(|view, _, window, cx| {
                view.run_for_slides(AlignToSlide, window, cx);
            }));
        tools::section(tr("slides-arrange"), p, cx)
            .child(row(&[BringToFront, BringForward, SendBackward, SendToBack]))
            .child(row(&crate::ribbon::LINE_UPS))
            .when(has_several, |section| section.child(to_slide))
            .child(row(&[
                RotateRight,
                RotateLeft,
                FlipAcross,
                FlipDown,
                GroupThings,
                UngroupThings,
            ]))
    }

    fn fill_frame(&self, cx: &Cx<'_>) -> Button {
        let pictures = self.things.iter().filter(|thing| takes(thing, "fit"));
        let mut pictures = pictures.map(|thing| thing.attributes.covers());
        let is_filled = pictures.all(|is_filled| is_filled);
        tools::action("format-fill-frame", tr("slides-crop"), self.p, cx)
            .selected(is_filled)
            .toggled(is_filled)
            .on_click(cx.listener(move |view, _, window, cx| {
                view.format_word("fit", (!is_filled).then_some("cover"), window, cx);
            }))
    }

    /// What a part of a sheet is shown as, and the way to its numbers.
    fn window(&self, cx: &Cx<'_>) -> Div {
        let p = self.p;
        let label = |show: Option<&str>| {
            tr(match show.and_then(Show::from_name) {
                None => "slides-show-usual",
                Some(Show::Table) => "slides-show-table",
                Some(Show::Chart(kind)) => return sheet_view::chart_name(kind),
            })
        };
        let now = self.word("show");
        let written = now.map_or(SharedString::default(), label);
        let now = now.map(|now| now.map(str::to_owned));
        let view = cx.entity();
        let control = button("format-show", p, cx)
            .w_full()
            .border(metrics::SEPARATOR)
            .border_color(p.border)
            .accessibility_label(written.clone())
            .child(
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .text_size(metrics::text(cx))
                            .text_left()
                            .child(written),
                    )
                    .child(icon(regular::CHEVRON_DOWN, metrics::SMALL_ICON, p.muted)),
            );
        let list = dropdown(
            control,
            "format-show",
            Anchor::TopLeft,
            cx,
            move |menu, _, _| {
                let kinds = ChartKind::ALL.into_iter().map(Show::Chart);
                let shows = [None, Some(Show::Table)].into_iter().chain(kinds.map(Some));
                shows.fold(menu, |menu, show| {
                    let name = show.map(Show::name);
                    let (view, is_now) = (
                        view.clone(),
                        now.as_ref().map(Option::as_deref) == Some(name),
                    );
                    let item = PopupMenuItem::new(label(name)).checked(is_now);
                    menu.item(item.on_click(move |_, window, cx| {
                        view.update(cx, |view, cx| view.format_word("show", name, window, cx));
                    }))
                })
            },
        );
        let mut section = tools::section(tr("slides-from-sheet"), p, cx);
        if let [thing] = self.things
            && let Some(window) = thing.window()
        {
            section = section.child(div().text_color(p.muted).child(window.from));
        }
        section
            .child(tools::field(tr("slides-show-as"), list, p, cx))
            .when(self.things.len() == 1, |section| {
                let go = Command::GoToNumbers;
                section.child(tools::action("format-numbers", go.label(), p, cx).on_click(
                    cx.listener(move |view, _, window, cx| view.run_for_slides(go, window, cx)),
                ))
            })
    }

    /// Of the slide, and of all of them: what kind it is, and the accent.
    fn slide(&self, cx: &Cx<'_>) -> Div {
        use commands::ThingMenu;
        let p = self.p;
        let own = self.things.first().map(|root| &root.attributes);
        let kind = ["cover", "section"].into_iter();
        let mut kind = kind.filter(|kind| own.is_some_and(|own| own.has(kind)));
        let kind = kind.next();
        let look = self.slides.deck.look();
        let accent = code(folio_print::accent(look));
        let kinds = commands::choices(ThingMenu::SlideKind).into_iter();
        let kinds = kinds.map(|choice| {
            let is_chosen = choice.value == kind;
            button(choice.label.clone(), p, cx)
                .h(metrics::control_small(cx))
                .label_text(choice.label, cx)
                .selected(is_chosen)
                .toggled(is_chosen)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.choose_in_menu(ThingMenu::SlideKind, choice.value, window, cx);
                }))
        });
        let kinds = tools::segments(p, kinds.collect::<Vec<_>>());
        let accents = commands::choices(ThingMenu::Accent).into_iter();
        let accents = accents.map(|choice| {
            let is_chosen = choice.value == Some(accent.as_str());
            let color = choice.swatch.unwrap_or(p.accent);
            let label = choice.label.clone();
            tools::swatch(label.clone(), label, color, is_chosen, p, cx).on_click(cx.listener(
                move |view, _, window, cx| {
                    view.choose_in_menu(ThingMenu::Accent, choice.value, window, cx);
                },
            ))
        });
        let accents = tools::segments(p, accents.collect::<Vec<_>>());
        div()
            .flex()
            .flex_col()
            .gap(metrics::S16)
            .child(tools::section(tr("slides-kind"), p, cx).child(kinds))
            .child(tools::section(tr("slides-accent"), p, cx).child(accents))
    }
}

impl DocumentView {
    /// Draws the lines of the chosen cells that the panel is about.
    fn draw_lines(
        &mut self,
        line: Option<Option<CellLine>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let edges = self.format_pane(window, cx).edges;
        if let Some((id, block)) = self.format_cells() {
            let change = CellChange::Lines(edges, line);
            self.change_cells(id, &block, change, false, window, cx);
        }
    }

    fn holds_dial(&self, dial: Dial) -> bool {
        let pane = self
            .slides
            .as_ref()
            .and_then(|slides| slides.format.as_ref());
        pane.is_some_and(|pane| pane.held == Some(dial))
    }

    fn hold_dial(&mut self, dial: Option<Dial>) {
        let pane = self
            .slides
            .as_mut()
            .and_then(|slides| slides.format.as_mut());
        if let Some(pane) = pane {
            pane.held = dial;
            pane.is_changed = false;
        }
    }
}

/// The colours that the cells of a table and their words say, apart from those of the
/// presentation.
fn colors_of_cells(rows: &str) -> impl Iterator<Item = TextColor> + use<> {
    use folio_format::Kind;
    let document = folio_format::parse(rows);
    let tokens = document.blocks().flat_map(|block| block.descendants());
    let colors = tokens.filter_map(|token| match token.kind() {
        Kind::Fill(color) | Kind::Color(color) => color,
        Kind::Border(_, line) => line?.color,
        _ => None,
    });
    let colors = colors.filter(|color| !matches!(color, TextColor::Accent(_)));
    colors.collect::<Vec<_>>().into_iter()
}

/// A colour that goes into another, but for one that does from the middle.
pub(super) fn fade_paint(from: Hsla, to: Hsla, way: FadeWay) -> Option<Background> {
    let (from, to) = (linear_color_stop(from, 0.), linear_color_stop(to, 1.));
    // There 0 is up.
    Some(linear_gradient(way.angle()? + 90., from, to))
}

/// A colour, or a line through nothing.
fn chip(color: Option<[u8; 3]>, p: Palette) -> Div {
    div()
        .rounded(metrics::RADIUS)
        .border(metrics::SEPARATOR)
        .border_color(p.border)
        .flex_none()
        .map(|chip| match color {
            Some(color) => chip.bg(ink(color)),
            None => chip.bg(white()).child(
                canvas(
                    |_, _, _| (),
                    |bounds, (), window, _| {
                        let mut line = PathBuilder::stroke(metrics::LINE);
                        line.move_to(bounds.bottom_left());
                        line.line_to(bounds.top_right());
                        if let Ok(line) = line.build() {
                            window.paint_path(line, rgb(0xd13438));
                        }
                    },
                )
                .size_full(),
            ),
        })
}

/// What a colour is called.
pub(crate) fn color_name(value: &str) -> SharedString {
    if let Some((_, label)) = COLORS.iter().find(|(own, _)| *own == value) {
        return tr(label);
    }
    match value {
        "accent" => tr("slides-color-accent"),
        "accent-dark" => tr("slides-color-accent-dark"),
        _ => match value.strip_prefix("accent-") {
            Some(share) => {
                let mut args = FluentArgs::new();
                args.set("share", share.to_owned());
                tr_args("slides-color-accent-share", &args)
            }
            None => value.to_uppercase().into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::{LengthUnit, Mixed, Number, read_color};

    #[test]
    fn a_colour_and_a_number_are_read_as_people_write_them() {
        for text in ["#1F4E79", "1f4e79", "31, 78, 121", "rgb(31,78,121)"] {
            assert_eq!(read_color(text).as_deref(), Some("#1f4e79"), "{text}");
        }
        assert_eq!(read_color("31, 78"), None);
        // Every colour comes back from how it is mixed.
        for color in [[31, 78, 121], [0, 0, 0], [255, 255, 255], [242, 183, 5]] {
            assert_eq!(Mixed::of(color).color(), color);
        }
        let unit = LengthUnit::Centimeters;
        assert_eq!(Number::Transparency.read("40 %", unit), Some(40.));
        assert_eq!(Number::Transparency.read("140", unit), None);
        assert_eq!(Number::Thickness.read("1,5 pt", unit), Some(1.5));
        assert_eq!(Number::Left.written(-72. / 2.54, unit), "-1 cm");
        assert_eq!(Number::Left.read("-1 cm", unit), Some(-72. / 2.54));
        assert_eq!(Number::Width.read("-1 cm", unit), None);
    }
}
