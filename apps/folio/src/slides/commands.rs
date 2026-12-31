//! What the ribbon, the menus and the keys do to a presentation.

use folio_format::Window as SheetPart;
use folio_format::{
    BlockAlignment, CellLine, PageFont, Pattern, TextColor, TextSize, Tone, Weight,
    commands::{CellChange, Edges, LookChange, LookState},
};
use gpui_kit::*;
use slide_format::{Deck, Dot, End, Id, Kind, Place, Shape, Side, Slide, Thing, motion::Effect};
use std::ops::Range;

use sheet_view::{shape_icon, shape_name};

use super::{
    GoToNumbers, Layout, Slides,
    animate::Trial,
    cells::{THIN, color_value, copied_words, language_of, set_language, table_words},
    format::{LineChange, Paint, own_color, own_line, set_line},
    hand,
    write::Caret,
};
use crate::{
    commands::Command,
    document_view::DocumentView,
    l10n::{key, tr},
    ui_assets::regular,
};

/// What marks a thing, and what marks a slide, in the clipboard.
const THING: &str = "folio-slides/thing\n";
const SLIDE: &str = "folio-slides/slide\n";

/// Something of a slide that has a few choices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ThingMenu {
    Fill,
    Border,
    Thickness,
    Dash,
    /// The heads of a line.
    Ends,
    Vertical,
    Shape,
    SlideKind,
    Paper,
    Font,
    TextSize,
    Accent,
}

#[derive(Clone)]
pub(crate) struct Choice {
    /// Without a value it is as the presentation has it.
    pub value: Option<&'static str>,
    pub label: SharedString,
    pub swatch: Option<Hsla>,
    pub icon: Option<&'static str>,
}

/// What Insert > Shapes puts on a slide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Drawn {
    Shape(Shape),
    Line,
    Arrow,
    /// With a head at each end.
    Arrows,
}

impl Drawn {
    pub const LINES: [Self; 3] = [Self::Line, Self::Arrow, Self::Arrows];

    pub fn shapes() -> [Self; Shape::ALL.len()] {
        Shape::ALL.map(Self::Shape)
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Shape(shape) => shape_icon(shape),
            Self::Line => regular::LINE_FREE,
            Self::Arrow => regular::LINE_ARROW,
            Self::Arrows => regular::LINE_ARROWS,
        }
    }

    pub fn label(self) -> SharedString {
        tr(match self {
            Self::Shape(shape) => return shape_name(shape),
            Self::Line => "slides-line",
            Self::Arrow => "slides-line-arrow",
            Self::Arrows => "slides-line-arrows",
        })
    }
}

impl ThingMenu {
    pub const ALL: [Self; 12] = [
        Self::Fill,
        Self::Border,
        Self::Thickness,
        Self::Dash,
        Self::Ends,
        Self::Vertical,
        Self::Shape,
        Self::SlideKind,
        Self::Paper,
        Self::Font,
        Self::TextSize,
        Self::Accent,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Fill => key("slides-fill"),
            Self::Border => key("slides-border"),
            Self::Thickness => key("slides-thickness"),
            Self::Dash => key("slides-dashes"),
            Self::Ends => key("slides-ends"),
            Self::Vertical => key("slides-vertical"),
            Self::Shape => key("slides-change-shape"),
            Self::SlideKind => key("slides-kind"),
            Self::Paper => key("slides-paper"),
            Self::Font => key("slides-font"),
            Self::TextSize => key("slides-base-size"),
            Self::Accent => key("slides-accent"),
        }
    }

    /// The word of the format.
    fn name(self) -> &'static str {
        match self {
            Self::Fill => "fill",
            Self::Border | Self::Thickness | Self::Dash => "border",
            Self::Ends => "arrow",
            Self::Vertical => "vertical",
            Self::Shape => "shape",
            Self::SlideKind => "cover",
            Self::Paper => "paper",
            Self::Font => "font",
            Self::TextSize => "size",
            Self::Accent => "accent",
        }
    }

    pub fn of_look(self) -> bool {
        matches!(
            self,
            Self::Paper | Self::Font | Self::TextSize | Self::Accent
        )
    }
}

/// In the format the word stands alone for a head at the end.
const AT_END: &str = "end";

pub(crate) fn choices(menu: ThingMenu) -> Vec<Choice> {
    if matches!(menu, ThingMenu::Fill | ThingMenu::Border) {
        let none = match menu {
            ThingMenu::Fill => "slides-fill-none",
            _ => "slides-border-none",
        };
        let tones = Tone::ALL.map(Tone::name);
        let light = [
            "#f2f3f5", "#e6edf5", "#e6f2ea", "#fdf3d7", "#fbe6e4", "#ffffff",
        ];
        let strong = ["#4a4f57", "#c62828", "#2e7d32", "#1565c0", "#000000"];
        let colors: &[_] = match menu {
            ThingMenu::Fill => &light,
            _ => &strong,
        };
        let colors = tones.iter().chain(colors).map(|value| Choice {
            value: Some(*value),
            label: super::color_name(value),
            swatch: None,
            icon: None,
        });
        let none = Choice {
            value: None,
            label: tr(none),
            swatch: None,
            icon: None,
        };
        return std::iter::once(none).chain(colors).collect();
    }
    if menu == ThingMenu::Font {
        let fonts = PageFont::ALL.into_iter();
        return fonts
            .map(|font| Choice {
                value: Some(font.name()),
                label: font.name().into(),
                swatch: None,
                icon: None,
            })
            .collect();
    }
    if menu == ThingMenu::Shape {
        let none = Choice {
            value: None,
            label: tr("slides-shape-none"),
            swatch: None,
            icon: None,
        };
        let shapes = Shape::ALL.into_iter().map(|shape| Choice {
            value: Some(shape.name()),
            label: shape_name(shape),
            swatch: None,
            icon: Some(shape_icon(shape)),
        });
        return std::iter::once(none).chain(shapes).collect();
    }
    if menu == ThingMenu::TextSize {
        // Without a word it is the one in the middle.
        let sizes = ["10", "12", "14", "16", "18", "20", "24"];
        let choice = |size: &'static str| Choice {
            value: (size != "14").then_some(size),
            label: format!("{size} pt").into(),
            swatch: None,
            icon: None,
        };
        return sizes.map(choice).to_vec();
    }
    if menu == ThingMenu::Thickness {
        let sizes = ["0.5", "0.75", "1", "1.5", "2.25", "3", "4.5", "6"];
        let choice = |size: &'static str| Choice {
            value: Some(size),
            label: format!("{size} pt").into(),
            swatch: None,
            icon: None,
        };
        return sizes.map(choice).to_vec();
    }
    if matches!(menu, ThingMenu::Dash | ThingMenu::Ends) {
        let all: &[_] = match menu {
            ThingMenu::Dash => &[
                (None, key("slides-dash-solid"), regular::LINE_SOLID),
                (
                    Some("dashed"),
                    key("slides-dash-dashed"),
                    regular::LINE_DASHED,
                ),
                (
                    Some("dotted"),
                    key("slides-dash-dotted"),
                    regular::LINE_DOTTED,
                ),
            ],
            _ => &[
                (None, key("slides-ends-none"), regular::LINE_FREE),
                (
                    Some("start"),
                    key("slides-ends-start"),
                    regular::LINE_ARROW_START,
                ),
                (Some(AT_END), key("slides-ends-end"), regular::LINE_ARROW),
                (Some("both"), key("slides-ends-both"), regular::LINE_ARROWS),
            ],
        };
        let choice = |(value, label, icon): &(Option<&'static str>, &'static str, _)| Choice {
            value: *value,
            label: tr(label),
            swatch: None,
            icon: Some(*icon),
        };
        return all.iter().map(choice).collect();
    }
    let all: &[(Option<&'static str>, &'static str)] = match menu {
        ThingMenu::Vertical => &[
            (None, key("slides-vertical-top")),
            (Some("middle"), key("slides-vertical-middle")),
            (Some("bottom"), key("slides-vertical-bottom")),
        ],
        ThingMenu::SlideKind => &[
            (None, key("slides-kind-plain")),
            (Some("cover"), key("slides-kind-cover")),
            (Some("section"), key("slides-kind-section")),
        ],
        ThingMenu::Paper => &[
            (None, key("slides-paper-wide")),
            (Some("4:3"), key("slides-paper-classic")),
            (Some("A4"), key("slides-paper-a4")),
            (Some("Letter"), key("slides-paper-letter")),
        ],
        ThingMenu::Accent => &[
            (Some("#1f4e79"), key("slides-accent-navy")),
            (Some("#0e6b38"), key("color-green")),
            (Some("#7a1f2b"), key("slides-accent-burgundy")),
            (Some("#333333"), key("slides-accent-charcoal")),
            (Some("#b45309"), key("slides-accent-amber")),
            (Some("#4c3a8c"), key("color-purple")),
        ],
        _ => &[],
    };
    all.iter()
        .map(|(value, label)| Choice {
            value: *value,
            label: tr(label),
            icon: None,
            swatch: value
                .and_then(TextColor::read)
                .map(|color| super::format::ink(color.rgb())),
        })
        .collect()
}

/// What the ribbon has to know.
#[derive(Clone, Default)]
pub(crate) struct SlidesState {
    pub is_writing: bool,
    /// Others do not see the slide on the screen.
    pub is_hidden: bool,
    /// All slides are on the screen.
    pub is_all: bool,
    pub has_thing: bool,
    pub is_text: bool,
    pub is_picture: bool,
    pub is_cropping: bool,
    /// The menu was opened on a guide.
    pub on_guide: bool,
    /// It shows a part of a sheet.
    pub is_window: bool,
    /// Something that is chosen can have a shape.
    pub has_text: bool,
    /// A line is chosen that can have heads.
    pub has_ends: bool,
    pub is_placed: bool,
    /// How many things with a place of their own can be spaced evenly.
    pub free: usize,
    pub has_cell: bool,
    /// Several cells are chosen.
    pub has_cells: bool,
    pub is_grouped: bool,
    /// Things line up with the slide, and not with one another.
    pub to_slide: bool,
    /// The look of something was copied.
    pub has_look: bool,
    /// The accent of the presentation.
    pub accent: [u8; 3],
    pub crossing: Option<Effect>,
    pub has_numbers: bool,
    pub has_bold_titles: bool,
    pub has_logo: bool,
    pub alignment: Option<Command>,
    values: Vec<Option<String>>,
}

impl SlidesState {
    pub fn value(&self, menu: ThingMenu) -> Option<&str> {
        let at = ThingMenu::ALL.iter().position(|other| *other == menu)?;
        self.values.get(at)?.as_deref()
    }

    pub fn disabled(&self, command: Command) -> bool {
        use Command::*;
        if command.table_command().is_some() {
            return !self.has_cell;
        }
        match command {
            ShowFormat | ShowAnimations => false,
            TableMerge => !self.has_cells,
            TableSelectRow | TableSelectAll => !self.has_cell,
            _ if self.is_writing && matches!(command, PaintLook | CopyLook | PasteLook) => false,
            PasteLook => !self.has_thing || !self.has_look,
            PaintLook | CopyLook => !self.has_thing,
            GroupThings => self.free < 2,
            RotateRight | RotateLeft | FlipAcross | FlipDown => self.free == 0,
            AlignToSlide | SlideGuides | SlideGridlines | AddUprightGuide | AddLevelGuide => false,
            DeleteGuide => !self.on_guide,
            UngroupThings => !self.is_grouped,
            BackToLayout => !self.is_placed,
            BringToFront | SendToBack | BringForward | SendBackward | LineUpLeft | LineUpCenter
            | LineUpRight | LineUpTop | LineUpMiddle | LineUpBottom => self.free == 0,
            SpaceAcross | SpaceDown => self.free < if self.to_slide { 1 } else { 3 },
            WriteInThing => !self.is_text,
            ReplacePicture | CropPicture | ResetPictureSize | EditPictureAlt => !self.is_picture,
            InsertLink => !self.is_writing && !self.is_text,
            GoToNumbers => !self.is_window,
            // Without a thing it is about the slide.
            DuplicateThing => false,
            DeleteThing => !self.has_thing,
            AlignLeft | AlignCenter | AlignRight => !self.has_thing,
            // A cell has no such alignment.
            Justify => !self.has_thing || self.has_cell,
            InsertField | InsertDate | InsertSymbol => !self.is_writing,
            _ if command.inline_style().is_some() || command.list_kind().is_some() => {
                !self.is_writing && !self.is_text && !self.has_cell
            }
            Indent | Outdent | ClearFormatting => !self.is_writing,
            _ => !command.in_slides(),
        }
    }
}

impl Command {
    /// It does something to the slide that is on the screen.
    pub(crate) fn in_slides(self) -> bool {
        use self::Command::*;
        match self {
            ExportWord | ExportWordChanges | ReadyToSend | MailMerge | TrackChanges
            | ShowFields | ShowTerms | GoToDefinition | EditHeader | EditFooter
            | InsertCoverPage | InsertContentsPage => false,
            Undo | Redo | ShowFind | FindNext | FindPrevious | Replace | InsertPicture
            | CropPicture | InsertTable | InsertFromSheet | InsertField | InsertDate
            | InsertSymbol | Indent | Outdent | ClearFormatting | AlignLeft | AlignCenter
            | AlignRight | Justify | InsertLink | ResetPictureSize | EditPictureAlt | PaintLook
            | CopyLook | PasteLook | ChangeCase | SentenceCase | LowerCase | UpperCase
            | WordsCase | SummariseSelection | RewriteSelection => true,
            command if command.is_comment() => true,
            command if command.inline_style().is_some() || command.list_kind().is_some() => true,
            command => !command.requires_editor(),
        }
    }

    /// Only a presentation has it.
    pub(crate) fn of_slides(self) -> bool {
        use self::Command::*;
        matches!(
            self,
            RevealOnSlide
                | AllSlides
                | SlideThumbnails
                | SlideNotes
                | Present
                | PresentFromStart
                | Rehearse
                | HideSlide
                | ReplacePicture
                | NewSlide
                | DuplicateSlide
                | MoveSlideUp
                | MoveSlideDown
                | DeleteSlide
                | InsertText
                | InsertNumber
                | InsertSource
                | GoToNumbers
                | InsertNote
                | InsertCircle
                | InsertFrame
                | InsertLine
                | BackToLayout
                | BringToFront
                | SendToBack
                | BringForward
                | SendBackward
                | GroupThings
                | UngroupThings
                | ShowAnimations
                | PlaySlide
                | LineUpLeft
                | LineUpCenter
                | LineUpRight
                | LineUpTop
                | LineUpMiddle
                | LineUpBottom
                | SpaceAcross
                | SpaceDown
                | AlignToSlide
                | SlideGuides
                | SlideGridlines
                | AddUprightGuide
                | AddLevelGuide
                | DeleteGuide
                | RotateRight
                | RotateLeft
                | FlipAcross
                | FlipDown
                | WriteInThing
                | DuplicateThing
                | DeleteThing
                | TableMerge
        )
    }
}

impl DocumentView {
    pub(crate) fn slides_state(&self) -> Option<SlidesState> {
        let slides = self.slides.as_ref().filter(|_| self.shows_slides())?;
        let one = slides.chosen_thing();
        // Of several, what the first one has.
        let thing = slides.chosen_things().next();
        let slide = slides.current();
        let cells = slides.chosen_cells();
        let cell = cells.first().copied();
        let of_cell = cell.map(|cell| match cell.alignment {
            Some(BlockAlignment::Center) => "center",
            Some(BlockAlignment::Right) => "right",
            _ => "left",
        });
        let alignment = thing.map(|thing| match of_cell.or(thing.attributes.get("align")) {
            Some("center") => Command::AlignCenter,
            Some("right") => Command::AlignRight,
            _ => Command::AlignLeft,
        });
        let value = |menu: ThingMenu| {
            let name = menu.name();
            match (menu, cell) {
                (ThingMenu::Fill, Some(cell)) => return cell.look.fill.flatten().map(color_value),
                (ThingMenu::Border, Some(_)) => {
                    let line = slides
                        .line_of(&slides.block()?, Edges::All)
                        .flatten()
                        .flatten();
                    return line?.color.map(color_value);
                }
                _ => {}
            }
            if menu.of_look() {
                let value = slides.deck.look().and_then(|look| look.get(name));
                let standard = match menu {
                    ThingMenu::Font => Some("Arial"),
                    ThingMenu::Accent => Some("#1f4e79"),
                    _ => None,
                };
                return value.or(standard).map(str::to_owned);
            }
            let own = &slide?.root.attributes;
            match menu {
                ThingMenu::Border => own_color(Paint::Line, thing?),
                ThingMenu::Thickness => {
                    let weight = thing.and_then(Thing::border)?.style.weight;
                    Some(weight.points().to_string())
                }
                ThingMenu::Dash => {
                    let pattern = thing.and_then(Thing::border)?.style.pattern;
                    pattern.name().map(str::to_owned)
                }
                ThingMenu::SlideKind => {
                    let mut kinds = ["cover", "section"].into_iter();
                    kinds.find(|kind| own.has(kind)).map(str::to_owned)
                }
                ThingMenu::Ends => match thing?.heads() {
                    (false, false) => None,
                    (true, false) => Some("start".into()),
                    (false, true) => Some(AT_END.into()),
                    (true, true) => Some("both".into()),
                },
                _ => {
                    let of = thing.map_or(own, |thing| &thing.attributes);
                    of.get(name).map(str::to_owned)
                }
            }
        };
        Some(SlidesState {
            is_writing: self.slides_writing().is_some(),
            is_hidden: slides.is_hidden(slides.slide),
            is_all: slides.is_all(),
            has_thing: thing.is_some(),
            crossing: self.slide_crossing(),
            is_text: one.is_some_and(|thing| thing.kind.is_text()),
            is_window: one.is_some_and(|thing| thing.window().is_some()),
            is_cropping: slides.is_cropping(),
            on_guide: slides.pointed_guide.is_some(),
            is_picture: one.is_some_and(|thing| matches!(thing.kind, Kind::Picture(_))),
            has_text: slides
                .chosen_things()
                .any(|thing| super::format::takes(thing, "shape")),
            has_ends: slides
                .chosen_things()
                .any(|thing| super::format::takes(thing, "arrow")),
            is_placed: slides.has_placed(),
            free: slides.free().len(),
            to_slide: slides.to_slide,
            has_cell: cell.is_some(),
            has_cells: cells.len() > 1,
            is_grouped: slides.chosen_things().any(|thing| thing.group().is_some()),
            has_look: slides.has_look(),
            accent: folio_print::accent(slides.deck.look()),
            has_numbers: self.slides_look_value("numbers").as_deref() != Some("no"),
            has_bold_titles: self.slides_look_value("titles").as_deref() != Some("regular"),
            has_logo: self.slides_look_value("logo").is_some(),
            alignment,
            values: ThingMenu::ALL.into_iter().map(value).collect(),
        })
    }

    /// The colour and the size of the chosen text, while nobody writes in it.
    pub(crate) fn slides_look(&self) -> LookState {
        let mut look = LookState::default();
        let Some(slides) = &self.slides else {
            return look;
        };
        let Some(thing) = slides.chosen_things().next() else {
            return look;
        };
        let of_cell = slides
            .chosen_cells()
            .first()
            .and_then(|cell| cell.look.color);
        let color = match super::format::is_line(thing) {
            true => own_line(thing).and_then(|line| line.color),
            false => thing.attributes.get("color").and_then(TextColor::read),
        };
        let font = thing.attributes.get("font").and_then(PageFont::from_name);
        look.font = Some(font);
        look.language = language_of(thing, slides.block().as_ref());
        look.color = Some(of_cell.or(color));
        let placed = slides.shown().and_then(|shown| shown.layout.get(thing.id));
        if let Some(text) = placed.and_then(|placed| placed.text) {
            let size = (text.style.size * 2.).round() / 2.;
            look.size = TextSize::new(size).map(Some);
        }
        look
    }

    pub(crate) fn choose_in_menu(
        &mut self,
        menu: ThingMenu,
        value: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if menu.of_look() {
            self.set_slides_look(menu.name(), value, window, cx);
            return;
        }
        let cells = matches!(menu, ThingMenu::Fill | ThingMenu::Border)
            .then(|| self.table_cells(cx))
            .flatten();
        if let Some((id, block)) = cells {
            let color = value.and_then(TextColor::read);
            let change = match menu {
                ThingMenu::Fill => CellChange::Fill(color),
                _ => {
                    let line = color.map(|color| CellLine {
                        color: Some(color),
                        ..THIN
                    });
                    CellChange::Lines(Edges::All, Some(line))
                }
            };
            self.change_cells(id, &block, change, false, window, cx);
            return;
        }
        let slides = self.slides.as_ref();
        let ids = slides.map_or(Vec::new(), |slides| slides.chosen.clone());
        let change = |slide: &mut Slide| {
            if menu == ThingMenu::SlideKind {
                for kind in ["cover", "section"] {
                    if value == Some(kind) {
                        slide.root.attributes.set(kind, None);
                    } else {
                        slide.root.attributes.remove(kind);
                    }
                }
                return true;
            }
            if ids.is_empty() {
                return slide.set(slide.root.id, menu.name(), value);
            }
            let line = match menu {
                ThingMenu::Border => Some(LineChange::Color(value.and_then(TextColor::read))),
                ThingMenu::Thickness => value.and_then(Weight::read).map(LineChange::Weight),
                ThingMenu::Dash => Some(LineChange::Pattern(match value {
                    Some("dashed") => Pattern::Dashed,
                    Some("dotted") => Pattern::Dotted,
                    _ => Pattern::Solid,
                })),
                _ => None,
            };
            if let Some(change) = line {
                return set_lines(slide, &ids, change);
            }
            if value == Some(AT_END) {
                let is_done = ids.iter().map(|id| {
                    let thing = slide.thing(*id);
                    let is_line = thing.is_some_and(|thing| super::format::takes(thing, "arrow"));
                    is_line && slide.mark(*id, "arrow")
                });
                return is_done.fold(false, |any, is_done| any | is_done);
            }
            set_all(slide, &ids, menu.name(), value)
        };
        self.change_slide(change, window, cx);
    }

    /// A word of how all slides look, such as the footer.
    pub(crate) fn slides_look_value(&self, name: &str) -> Option<String> {
        let look = self.slides.as_ref()?.deck.look()?;
        look.get(name).map(str::to_owned)
    }

    pub(crate) fn set_slides_look(
        &mut self,
        name: &str,
        value: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let change = |deck: &mut Deck| {
            deck.set_look(name, value.filter(|value| !value.is_empty()));
            true
        };
        self.change_deck(false, change, window, cx);
    }

    /// Formats the chosen thing. `false` when somebody writes in a text, and this is about
    /// its words.
    pub(crate) fn format_thing(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use Command::*;
        let Some(slides) = &self.slides else {
            return false;
        };
        let is_writing = slides.writing.is_some();
        if matches!(command, AlignLeft | AlignCenter | AlignRight | Justify) {
            if slides.cells.is_some() {
                let command = match command {
                    AlignCenter => TableAlignCenter,
                    AlignRight => TableAlignRight,
                    _ => TableAlignLeft,
                };
                self.change_table(command, window, cx);
                return true;
            }
            let ids = slides.chosen.clone();
            let value = match command {
                AlignCenter => Some("center"),
                AlignRight => Some("right"),
                Justify => Some("justify"),
                _ => None,
            };
            self.change_slide(|slide| set_all(slide, &ids, "align", value), window, cx);
            return true;
        }
        if is_writing {
            return false;
        }
        if let Some(style) = command.inline_style()
            && self.style_cells(style, window, cx)
        {
            return true;
        }
        let Some(slides) = &self.slides else {
            return false;
        };
        // All words of the chosen text.
        let (chosen, cell) = (slides.one(), slides.cell());
        !chosen.is_some_and(|id| self.write_in(id, cell, Caret::All, window, cx))
    }

    /// A link is for words, so those of the chosen text are selected.
    pub(crate) fn write_for_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let slides = self.slides.as_ref().filter(|_| self.shows_slides());
        let slides = slides.filter(|slides| slides.writing.is_none());
        if let Some(id) = slides.and_then(|slides| slides.one()) {
            self.write_in(id, None, Caret::All, window, cx);
        }
    }

    /// Gives the chosen text a colour, a font or a size. `false` when it is about the words that
    /// somebody selected in it.
    pub(crate) fn look_of_thing(
        &mut self,
        change: LookChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(slides) = &self.slides else {
            return false;
        };
        if slides.writing.is_some() {
            return false;
        }
        let ids = slides.chosen.clone();
        if let LookChange::Color(color) = change
            && let Some((id, block)) = self.table_cells(cx)
        {
            let change = CellChange::Color(color);
            self.change_cells(id, &block, change, false, window, cx);
            return true;
        }
        if let LookChange::Language(language) = change {
            let block = self.table_cells(cx).map(|(_, block)| block);
            let change = |slide: &mut Slide| {
                let mut is_done = false;
                for id in &ids {
                    is_done |= set_language(slide, *id, block.as_ref(), language);
                }
                is_done
            };
            self.change_slide(change, window, cx);
            return true;
        }
        let (name, value) = match change {
            LookChange::Color(color) => ("color", color.map(|color| color.to_string())),
            LookChange::Size(size) => ("size", size.map(|size| size.points().to_string())),
            LookChange::Font(font) => ("font", font.map(|font| font.name().to_owned())),
            LookChange::Fill(_)
            | LookChange::SmallCaps(_)
            | LookChange::Language(_)
            | LookChange::Clear => return true,
        };
        let change = |slide: &mut Slide| {
            let mut is_done = set_all(slide, &ids, name, value.as_deref());
            if let LookChange::Color(color) = change {
                let is_line = |id: &&Id| slide.thing(**id).is_some_and(super::format::is_line);
                let lines: Vec<_> = ids.iter().filter(is_line).copied().collect();
                is_done |= set_lines(slide, &lines, LineChange::Color(color));
            }
            is_done
        };
        self.change_slide(change, window, cx);
        true
    }

    /// Runs a command that only a presentation has.
    pub(crate) fn run_for_slides(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use Command::*;
        use folio_print::LineUp::*;
        if self.slides.is_none() {
            return;
        }
        match command {
            TableSelectRow | TableMerge => self.change_table(command, window, cx),
            command if command.table_command().is_some() => self.change_table(command, window, cx),
            AllSlides => self.toggle_all_slides(window, cx),
            Present => self.present((false, false), window, cx),
            PresentFromStart => self.present((true, false), window, cx),
            Rehearse => self.present((true, true), window, cx),
            PlaySlide => self.play_slide(Trial::All, window, cx),
            HideSlide => {
                self.finish_writing(window, cx);
                let Some(slides) = &self.slides else {
                    return;
                };
                let (picked, hides) = (slides.picked(), !slides.is_hidden(slides.slide));
                let change = |deck: &mut Deck| {
                    let slides = picked.iter();
                    let change =
                        |at: &&usize| deck.slide_mut(**at).is_some_and(|slide| slide.hide(hides));
                    slides.filter(change).count() > 0
                };
                self.change_deck(false, change, window, cx);
            }
            CropPicture => {
                self.crop_on_slide(window, cx);
            }
            NewSlide => self.new_slide(Layout::Text, window, cx),
            DuplicateSlide => {
                self.finish_writing(window, cx);
                if let Some(slides) = &self.slides {
                    let (text, picked) = (slides.picked_text(), slides.picked());
                    let at = picked.last().map_or(0, |last| last + 1);
                    self.put_slides_at(at, &text, window, cx);
                }
            }
            MoveSlideUp | MoveSlideDown => {
                let Some(slides) = &self.slides else {
                    return;
                };
                let (picked, count) = (slides.picked(), slides.count());
                let before = match command {
                    MoveSlideUp => picked[0].checked_sub(1),
                    _ => Some(picked[picked.len() - 1] + 2).filter(|before| *before <= count),
                };
                if let Some(before) = before {
                    self.move_slides(&picked, before, window, cx);
                }
            }
            ResetPictureSize => self.reset_picture(window, cx),
            EditPictureAlt => self.edit_picture_alt(window, cx),
            DeleteSlide => self.delete_slide(window, cx),
            InsertText => self.add_thing(Thing::new(Kind::Text), window, cx),
            InsertNumber => self.add_thing(Thing::new(Kind::Number), window, cx),
            InsertLine => self.add_thing(Thing::new(Kind::Line), window, cx),
            InsertTable => self.insert_new_table(3, 3, window, cx),
            InsertSource => self.add_source(window, cx),
            GoToNumbers => self.go_to_numbers(cx),
            InsertNote => self.add_mark(Kind::Note, window, cx),
            InsertCircle => self.add_mark(Kind::Circle, window, cx),
            InsertFrame => self.add_mark(Kind::Frame, window, cx),
            BackToLayout => self.back_to_layout(window, cx),
            BringToFront | SendToBack | BringForward | SendBackward => {
                self.change_layer(command, window, cx);
            }
            GroupThings | UngroupThings => {
                let together = command == GroupThings;
                let change = |scene: hand::Scene<'_>, slide: &mut Slide, ids: &[Id]| {
                    if together {
                        hand::pin(scene, slide, ids);
                    }
                    slide.group(ids, together)
                };
                self.rearrange(change, window, cx);
            }
            LineUpLeft => self.line_up(Left, window, cx),
            LineUpCenter => self.line_up(Center, window, cx),
            LineUpRight => self.line_up(Right, window, cx),
            LineUpTop => self.line_up(Top, window, cx),
            LineUpMiddle => self.line_up(Middle, window, cx),
            LineUpBottom => self.line_up(Bottom, window, cx),
            SpaceAcross | SpaceDown => {
                let to_slide = self.slides.as_ref().is_some_and(|slides| slides.to_slide);
                let is_across = command == SpaceAcross;
                self.arrange(
                    |scene, ids| scene.spaced(ids, is_across, to_slide),
                    window,
                    cx,
                );
            }
            AlignToSlide => {
                if let Some(slides) = &mut self.slides {
                    slides.to_slide = !slides.to_slide;
                    cx.notify();
                }
            }
            AddUprightGuide => self.add_guide(true, window, cx),
            AddLevelGuide => self.add_guide(false, window, cx),
            DeleteGuide => self.delete_guide(window, cx),
            RotateRight | RotateLeft | FlipAcross | FlipDown => {
                let how = match command {
                    RotateRight => hand::Turning::Right,
                    RotateLeft => hand::Turning::Left,
                    FlipAcross => hand::Turning::Across,
                    _ => hand::Turning::Down,
                };
                self.rearrange(
                    |scene, slide, ids| hand::turn(scene, slide, ids, how),
                    window,
                    cx,
                );
            }
            WriteInThing => {
                let one = self.slides.as_ref().and_then(|slides| slides.one());
                if let Some(id) = one {
                    self.write_in(id, None, Caret::All, window, cx);
                }
            }
            DuplicateThing => {
                match self
                    .slides
                    .as_ref()
                    .is_some_and(|slides| slides.chosen.is_empty())
                {
                    true => self.run_for_slides(DuplicateSlide, window, cx),
                    false => self.duplicate_thing(window, cx),
                }
            }
            DeleteThing => self.delete_thing(window, cx),
            _ => {}
        }
    }

    /// Puts slides behind the one on the screen, and shows the first of them.
    pub(super) fn put_slides(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let slides = self.slides.as_ref();
        let last = slides.and_then(|slides| slides.picked().last().copied());
        self.put_slides_at(last.map_or(0, |last| last + 1), text, window, cx);
    }

    fn put_slides_at(
        &mut self,
        at: usize,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(slides) = &self.slides else {
            return;
        };
        let at = at.min(slides.count());
        let mut count = 0;
        let change = |deck: &mut Deck| {
            count = deck.insert_slides(at, text);
            count > 0
        };
        if self.change_deck(false, change, window, cx) {
            self.pick_new(at..at + count, at, window, cx);
        }
    }

    /// Slides that were just put somewhere are the chosen ones.
    fn pick_new(
        &mut self,
        new: Range<usize>,
        shown: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.go_to_slide(shown, window, cx);
        if let Some(slides) = &mut self.slides {
            slides.picked = if new.len() > 1 {
                new.collect()
            } else {
                Vec::new()
            };
        }
    }

    fn delete_slide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_writing(window, cx);
        let Some(slides) = &mut self.slides else {
            return;
        };
        let picked = slides.picked();
        slides.choose(None);
        let change = |deck: &mut Deck| {
            let all = picked.iter().rev();
            all.filter(|at| deck.remove_slide(**at)).count() > 0
        };
        if self.change_deck(false, change, window, cx) {
            self.pick_new(0..0, picked[0], window, cx);
        }
    }

    /// Puts slides before the one that has this number.
    pub(crate) fn move_slides(
        &mut self,
        moved: &[usize],
        before: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_writing(window, cx);
        let Some(slides) = &self.slides else {
            return;
        };
        let shown = moved.iter().position(|at| *at == slides.slide);
        let mut first = None;
        let change = |deck: &mut Deck| {
            first = deck.move_slides(moved, before);
            first.is_some()
        };
        if self.change_deck(false, change, window, cx)
            && let Some(first) = first
        {
            let shown = first + shown.unwrap_or(0);
            self.pick_new(first..first + moved.len(), shown, window, cx);
        }
    }

    /// The whole picture in its own size, around the middle that it has.
    fn reset_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_writing(window, cx);
        let slides = self.slides.as_ref();
        let Some(thing) = slides.and_then(|slides| slides.chosen_thing()) else {
            return;
        };
        let image =
            folio_print::picture_path(thing).and_then(|path| self.editor.read(cx).picture(&path));
        let Some(image) = image else {
            return;
        };
        let size = image.size(0);
        let of = |pixels: i32| pixels as f32 / PIXELS;
        let size = (of(size.width.0), of(size.height.0));
        let change = |scene: hand::Scene<'_>, slide: &mut Slide, ids: &[Id]| {
            let Some((id, placed)) = ids.first().and_then(|id| Some((*id, scene.placed(*id)?)))
            else {
                return false;
            };
            for name in ["crop", "fit"] {
                slide.set(id, name, None);
            }
            // Never larger than the slide.
            let own = (size.0 * scene.square(), size.1 * scene.square());
            let fits = (scene.size.0 / own.0).min(scene.size.1 / own.1).min(1.);
            let (width, height) = (own.0 * fits, own.1 * fits);
            let (x, y) = hand::middle(placed.rect);
            let rect = folio_print::Rect {
                left: x - width / 2.,
                top: y - height / 2.,
                width,
                height,
            };
            hand::put(scene, slide, (id, placed.rect), rect, ids);
            true
        };
        self.rearrange(change, window, cx);
    }

    /// Puts a new thing into the slide, and opens its text.
    pub(crate) fn add_thing(&mut self, thing: Thing, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_writing(window, cx);
        let kind = thing.kind.clone();
        let mut id = None;
        let beside = self.slides.as_ref().and_then(|slides| slides.beside());
        let room = self.room_for(&thing, cx);
        let change = |slide: &mut Slide| {
            id = add(slide, thing, beside, room);
            id.is_some()
        };
        let is_new = self.change_slide(change, window, cx);
        if !is_new && id.is_none() {
            return;
        }
        self.choose_new(id.into_iter().collect(), window, cx);
        if (kind.is_text() || kind == Kind::Table)
            && let Some(id) = id
            && self.write_in(id, None, Caret::End, window, cx)
            && is_new
        {
            self.writes_on();
        }
    }

    /// How large the slide is, in squares, and how large a new thing is on it.
    fn room_for(&self, thing: &Thing, cx: &App) -> [(f32, f32); 2] {
        let (width, height) = self
            .slides
            .as_ref()
            .map_or((16., 9.), |slides| slides.size());
        let slide = (16., 16. * height / width);
        let size = match &thing.kind {
            Kind::Picture(_) => {
                // Its own size, if that leaves room around it.
                let image = folio_print::picture_path(thing)
                    .and_then(|path| self.editor.read(cx).picture(&path));
                image.map_or((6., 4.), |image| {
                    let size = image.size(0);
                    let of = |pixels: i32| pixels as f32 / PIXELS;
                    let (width, height) = (of(size.width.0), of(size.height.0));
                    let fits = (slide.0 * 0.6 / width).min(slide.1 * 0.7 / height).min(1.);
                    (width * fits, height * fits)
                })
            }
            Kind::Window(_) => (12., slide.1 - 3.),
            Kind::Table => (8., 2.),
            Kind::Number => (4., 2.),
            _ => (6., 1.),
        };
        [slide, size]
    }

    fn choose_new(&mut self, new: Vec<Id>, window: &mut Window, cx: &mut Context<Self>) {
        self.lay_out(cx);
        if let Some(slides) = &mut self.slides {
            slides.choose(new);
            slides.focus.focus(window, cx);
        }
    }

    /// Shows a part of a sheet: where the slide waits for something, or on a slide of its own.
    pub(crate) fn show_sheet_part(
        &mut self,
        part: &SheetPart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_writing(window, cx);
        let slide = self.slides.as_ref().and_then(|slides| slides.current());
        let is_open = slide.is_some_and(|slide| {
            let mut things = slide.root.all().into_iter().skip(1);
            !slide.root.attributes.has("cover")
                && things.all(|thing| {
                    thing.is_empty_text() || matches!(thing.kind, Kind::Title | Kind::Subtitle)
                })
        });
        if is_open {
            return self.add_thing(window_thing(part), window, cx);
        }
        self.put_slides(&slide_with(part), window, cx);
        let new = self.slides.as_ref().and_then(|slides| {
            let things = slides.current()?.root.all().into_iter();
            let mut windows = things.filter(|thing| matches!(thing.kind, Kind::Window(_)));
            Some(windows.next()?.id)
        });
        self.choose_new(new.into_iter().collect(), window, cx);
    }

    pub(super) fn go_to_numbers(&mut self, cx: &mut Context<Self>) {
        let from =
            self.slides.as_ref().and_then(|slides| {
                let thing = slides.chosen_thing()?;
                let window = thing.window()?;
                // The very cell that somebody pointed at.
                let cell = slides.pointed.filter(|(id, _)| *id == thing.id).and_then(
                    |(_, (row, column))| {
                        let shown = slides.windows.as_deref()?.get(&window)?.as_ref().ok()?;
                        Some((
                            shown.rows.get(row)?.number,
                            shown.columns.get(column)?.number,
                        ))
                    },
                );
                Some(GoToNumbers {
                    from: window.from,
                    cell,
                })
            });
        if let Some(from) = from {
            cx.emit(from);
        }
    }

    /// There is one source on a slide.
    fn add_source(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let source = self.slides.as_ref().and_then(|slides| {
            let mut things = slides.current()?.root.things.iter();
            things.find(|thing| thing.kind == Kind::Source)
        });
        match source.map(|source| source.id) {
            Some(id) => {
                self.write_in(id, None, Caret::End, window, cx);
            }
            None => self.add_thing(Thing::new(Kind::Source), window, cx),
        }
    }

    /// A mark goes on what is chosen: around its cell, or to its middle.
    fn add_mark(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_writing(window, cx);
        let Some(slides) = &self.slides else {
            return;
        };
        let Some(scene) = slides.scene() else {
            return;
        };
        let square = scene.square();
        let of = slides.chosen.last().copied().and_then(|id| {
            let chosen = scene.slide.thing(id)?;
            if chosen.kind.is_ground() {
                return Some(chosen);
            }
            let (of, _) = scene.slide.root.parent_of(id)?;
            of.kind.is_ground().then_some(of)
        });
        let part = of.filter(|of| matches!(of.kind, Kind::Window(_)));
        let on_part = part.map(|part| slides.place_in(part));
        let cell = of.filter(|_| on_part.is_none()).and_then(|of| {
            let cells = &scene.placed(of.id)?.cells;
            let cell = match slides.cell() {
                Some(at) => cells.iter().find(|cell| (cell.row, cell.column) == at),
                // The first number, or whatever is below the first header.
                None => cells
                    .iter()
                    .find(|cell| cell.row > 0 && cell.column > 0)
                    .or(cells.first()),
            }?;
            Some(hand::address((cell.row, cell.column)))
        });
        let cell = cell.or(on_part.flatten());
        let inner = of.and_then(|of| Some(scene.placed(of.id)?.inner));
        let (width, height) = match kind {
            Kind::Note => (3., 0.75),
            _ => (2., 1.),
        };
        let room = match inner {
            Some(inner) => (inner.width / square, inner.height / square),
            None => (scene.size.0 / square, scene.size.1 / square),
        };
        let place = Place {
            x: quarter((room.0 - width) / 2.),
            y: quarter((room.1 - height) / 2.),
            width: width.into(),
            height: height.into(),
        };
        let on = of.map(|of| of.id);
        let is_note = kind == Kind::Note;
        let mut new = None;
        let change = |slide: &mut Slide| {
            let id = slide.add(Thing::new(kind));
            new = Some(id);
            match (on, cell) {
                (Some(on), Some(cell)) => slide.point_at(id, on, &cell),
                (Some(on), None) => slide.lay(id, on, place),
                _ => slide.place(id, place),
            }
        };
        if !self.change_slide(change, window, cx) {
            return;
        }
        self.choose_new(new.into_iter().collect(), window, cx);
        if is_note
            && let Some(id) = new
            && self.write_in(id, None, Caret::End, window, cx)
        {
            self.writes_on();
        }
    }

    /// The next drag over the slide draws a shape or a line.
    pub(crate) fn take_pen(&mut self, drawn: Drawn, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_writing(window, cx);
        let Some(slides) = &mut self.slides else {
            return;
        };
        slides.pen = Some(drawn);
        slides.choose(None);
        slides.focus.focus(window, cx);
        cx.notify();
    }

    /// Puts a shape or a line on the slide, with what the line holds on to, and chooses it.
    pub(super) fn draw(
        &mut self,
        thing: Thing,
        on: [Option<(Id, Dot)>; 2],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut new = None;
        let change = |slide: &mut Slide| {
            let id = slide.add(thing);
            hand::hold_on(slide, id, on);
            new = Some(id);
            true
        };
        if self.change_slide(change, window, cx) {
            self.choose_new(new.into_iter().collect(), window, cx);
            cx.emit(DrewShape);
        }
    }

    fn change_layer(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        use Command::*;
        let change = |scene: hand::Scene<'_>, slide: &mut Slide, units: &[Id]| {
            // They keep their order among themselves.
            let painted = slide.root.painted().into_iter().map(|thing| thing.id);
            let mut ids: Vec<_> = painted.filter(|id| units.contains(id)).collect();
            if matches!(command, SendToBack | BringForward) {
                ids.reverse();
            }
            let mut is_done = false;
            for id in ids {
                if !slide.thing(id).is_some_and(Thing::is_placed) {
                    // What is in the layout is behind all that has a place of its own.
                    hand::pin(scene, slide, &[id]);
                    slide.send_to_back(id);
                    let is_behind = |slide: &Slide| {
                        let thing = slide.thing(id);
                        thing.is_some_and(|thing| thing.attributes.layer() < 0)
                    };
                    while is_behind(slide) && slide.step_layer(id, true) {}
                }
                is_done |= match command {
                    BringToFront => slide.bring_to_front(id),
                    SendToBack => slide.send_to_back(id),
                    _ => slide.step_layer(id, command == BringForward),
                };
            }
            is_done
        };
        self.rearrange(change, window, cx);
    }

    fn line_up(&mut self, how: folio_print::LineUp, window: &mut Window, cx: &mut Context<Self>) {
        let to_slide = self.slides.as_ref().is_some_and(|slides| slides.to_slide);
        self.arrange(|scene, ids| scene.lined_up(ids, how, to_slide), window, cx);
    }

    /// Changes what is chosen, which may leave the layout, while all else stays where it is.
    fn rearrange(
        &mut self,
        change: impl FnOnce(hand::Scene<'_>, &mut Slide, &[Id]) -> bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_writing(window, cx);
        self.lay_out(cx);
        let Some(slides) = &self.slides else {
            return;
        };
        let Some((old, shown)) = slides.current().cloned().zip(slides.shown()) else {
            return;
        };
        let (units, layout, size) = (slides.units(), shown.layout.clone(), slides.size());
        let change = |slide: &mut Slide| {
            let scene = hand::Scene {
                slide: &old,
                layout: &layout,
                size,
                guides: &hand::NO_GUIDES,
            };
            change(scene, slide, &units)
        };
        self.change_slide_still(change, window, cx);
    }

    /// Takes how the chosen thing looks, to give it to others.
    pub(crate) fn copy_look_of_thing(&mut self, cx: &mut Context<Self>) {
        let Some(slides) = &mut self.slides else {
            return;
        };
        let look = slides.chosen_things().next().map(|thing| {
            let names = OF_LOOK.into_iter();
            let names = names.filter(|name| super::format::takes(thing, name));
            let value = |name| (name, thing.attributes.get(name).map(str::to_owned));
            names.map(value).collect()
        });
        slides.look = look.unwrap_or_default();
        slides.cell_look = slides.chosen_cells().first().map(|cell| cell.look);
        cx.notify();
    }

    pub(crate) fn paste_look_on_things(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_writing(window, cx);
        let Some(slides) = &self.slides else {
            return;
        };
        if let Some(look) = slides.cell_look.filter(|_| slides.cells.is_some()) {
            self.paste_cell_look(look, window, cx);
            return;
        }
        let (look, ids) = (slides.look.clone(), slides.chosen.clone());
        let change = |slide: &mut Slide| {
            let mut is_done = false;
            for (name, value) in &look {
                is_done |= set_all(slide, &ids, name, value.as_deref());
            }
            is_done
        };
        self.change_slide(change, window, cx);
    }

    /// Gives what is chosen other places.
    fn arrange(
        &mut self,
        places: impl FnOnce(hand::Scene<'_>, &[Id]) -> Vec<(Id, folio_print::Rect)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.arrange_with(places, |_, _| {}, window, cx);
    }

    /// Gives what is chosen other places, and does something more with each.
    pub(super) fn arrange_with(
        &mut self,
        places: impl FnOnce(hand::Scene<'_>, &[Id]) -> Vec<(Id, folio_print::Rect)>,
        then: impl Fn(&mut Slide, Id),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let change = |scene: hand::Scene<'_>, slide: &mut Slide, units: &[Id]| {
            let mut is_done = false;
            for (id, rect) in places(scene, units) {
                // One that stays where it is keeps its words for that.
                let was = scene.placed(id).map_or(rect, |placed| placed.rect);
                let is_there = was == rect;
                let is_free = scene.slide.thing(id).is_some_and(Thing::is_placed);
                is_done |= is_there && is_free || hand::put(scene, slide, (id, was), rect, units);
                then(slide, id);
            }
            is_done
        };
        self.rearrange(change, window, cx);
    }

    /// The next picture takes the place of the chosen one.
    pub(crate) fn replace_picture(&mut self) {
        if let Some(slides) = &mut self.slides {
            slides.replaced = slides.one();
        }
    }

    /// Pictures that are in the folio now, each as `![what it shows](where it is)`.
    pub(crate) fn add_pictures(
        &mut self,
        pictures: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let replaced = self.slides.as_mut();
        let replaced = replaced.and_then(|slides| slides.replaced.take());
        if let Some((id, picture)) = replaced.zip(pictures.first()) {
            let change = |slide: &mut Slide| slide.show_picture(id, picture);
            self.change_slide(change, window, cx);
            return;
        }
        for picture in pictures {
            self.add_thing(Thing::new(Kind::Picture(picture)), window, cx);
        }
    }

    pub(super) fn back_to_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slides) = &self.slides else {
            return;
        };
        let mut ids = slides.units();
        ids.extend(&slides.chosen);
        let change = |slide: &mut Slide| {
            let back = ids.iter().filter(|id| slide.back_to_layout(**id));
            back.count() > 0
        };
        self.change_slide(change, window, cx);
    }

    pub(super) fn delete_thing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_writing(window, cx);
        let Some(slides) = &mut self.slides else {
            return;
        };
        let ids = std::mem::take(&mut slides.chosen);
        slides.cells = None;
        let change = |slide: &mut Slide| {
            let removed = ids.iter().filter(|id| slide.remove(**id));
            removed.count() > 0
        };
        self.change_slide_still(change, window, cx);
    }

    fn duplicate_thing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_writing(window, cx);
        self.lay_out(cx);
        let Some(slides) = &self.slides else {
            return;
        };
        let units = slides.units();
        let Some((scene, first)) = slides.scene().zip(units.first().copied()) else {
            return;
        };
        let place = |id| {
            let rect = scene.placed(id)?.rect;
            Some((rect.left, rect.top))
        };
        let at = place(first);
        // One that was copied and then moved is copied as far away again.
        let square = f64::from(scene.square());
        let by = slides.copied.filter(|(id, _)| *id == first).zip(at);
        let by = by.map(|((_, from), at)| (at.0 - from.0, at.1 - from.1));
        let by = by.map(|(x, y)| (f64::from(x) / square, f64::from(y) / square));
        // A copy of what lies on something lies there too.
        let copy = |thing: Thing| {
            let (of, _) = scene.slide.root.parent_of(thing.id)?;
            let on = of.kind.is_ground().then_some(of.id);
            Some((thing, on))
        };
        let copies = scene.placed_copies(&units).into_iter();
        let things = copies.filter_map(copy).collect();
        self.put_things(things, by.unwrap_or(BESIDE), window, cx);
        if let Some((slides, at)) = self.slides.as_mut().zip(at) {
            slides.copied = slides.units().first().map(|id| (*id, at));
        }
    }

    /// What was copied goes on what is chosen: a mark on a table, a picture or a window, and
    /// anything where its like is chosen that lies on one.
    fn paste(&mut self, things: Vec<Thing>, window: &mut Window, cx: &mut Context<Self>) {
        let on = self.slides.as_ref().and_then(|slides| {
            let chosen = slides.chosen_thing()?;
            if chosen.kind.is_ground() {
                return Some((chosen.id, true));
            }
            let (of, _) = slides.current()?.root.parent_of(chosen.id)?;
            of.kind.is_ground().then_some((of.id, false))
        });
        let things = things.into_iter().map(|thing| {
            let on = on.filter(|(_, only_marks)| !only_marks || thing.kind.is_mark());
            (thing, on.map(|(on, _)| on))
        });
        self.put_things(things.collect(), BESIDE, window, cx);
    }

    /// Puts copies of things into the slide, each with what it lies on. One that had a place is
    /// so far away from that, in squares.
    fn put_things(
        &mut self,
        things: Vec<(Thing, Option<Id>)>,
        by: (f64, f64),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut new = Vec::new();
        let mut beside = self.slides.as_ref().and_then(|slides| slides.beside());
        let things = things.into_iter();
        let things: Vec<_> = things
            .map(|(thing, ground)| (self.room_for(&thing, cx), thing, ground))
            .collect();
        let change = |slide: &mut Slide| {
            for (room, mut thing, ground) in things {
                thing.shift(by);
                let lies = thing.kind.is_mark() || thing.is_placed();
                let (at, size) = match thing.line_ends() {
                    // A line starts at one of its corners.
                    Some([End::At(x, y), End::At(to_x, to_y)]) => (
                        Some((x.min(to_x), y.min(to_y))),
                        ((to_x - x).abs(), (to_y - y).abs()),
                    ),
                    _ => (
                        thing.attributes.at(),
                        thing.attributes.box_size().unwrap_or((2., 1.)),
                    ),
                };
                let on = thing.attributes.get("on").map(str::to_owned);
                let is_mark = thing.kind.is_mark();
                let id = if lies {
                    Some(slide.add(thing))
                } else {
                    add(slide, thing, beside, room)
                };
                // A mark lies where the one lies that it is a copy of.
                if let (Some(id), Some(ground), true) = (id, ground, lies) {
                    let place = Place {
                        x: at.map_or(0.5, |(x, _)| x),
                        y: at.map_or(0.5, |(_, y)| y),
                        width: size.0,
                        height: size.1,
                    };
                    match on.filter(|_| is_mark) {
                        Some(on) => slide.point_at(id, ground, &on),
                        None => slide.lay(id, ground, place),
                    };
                }
                if !lies {
                    beside = id.or(beside);
                }
                new.extend(id);
            }
            slide.regroup(&new);
            !new.is_empty()
        };
        if self.change_slide(change, window, cx) {
            self.choose_new(new, window, cx);
        }
    }

    pub(super) fn copy_thing(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(slides) = &self.slides else {
            return false;
        };
        let cells = self.copied_cells().map(|(rows, words)| {
            let mut thing = Thing::new(Kind::Table);
            thing.lines = rows;
            (thing, words)
        });
        let units = slides.units();
        let things: Vec<_> = match &cells {
            Some((table, _)) => vec![table.clone()],
            None => slides
                .scene()
                .map_or(Vec::new(), |scene| scene.placed_copies(&units)),
        };
        if things.is_empty() {
            return false;
        }
        let mut deck = Deck::parse("::: slide\n:::\n");
        let slide = deck.slide_mut(0).expect("one slide");
        for thing in &things {
            slide.add(thing.clone());
        }
        let words: Vec<_> = things
            .iter()
            .flat_map(|thing| thing.all())
            .filter(|thing| !thing.lines.is_empty())
            .map(|thing| thing.lines.join("\n"))
            .collect();
        let source = format!("{THING}{}", slide.text());
        let words = match cells {
            Some((_, words)) => words,
            None => words.join("\n\n"),
        };
        let item = ClipboardItem::new_string_with_metadata(words, source);
        cx.write_to_clipboard(item);
        true
    }

    pub(super) fn copy_slide(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.slides.as_ref().map(|slides| slides.picked_text()) else {
            return false;
        };
        if text.is_empty() {
            return false;
        }
        let source = format!("{SLIDE}{text}");
        cx.write_to_clipboard(ClipboardItem::new_string_with_metadata(text, source));
        true
    }

    /// Pastes things, slides, a picture, or words, which get a text or a table of their own.
    pub(super) fn paste_things(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let metadata = item.metadata().cloned().unwrap_or_default();
        if let Some(text) = metadata.strip_prefix(SLIDE) {
            self.put_slides(text, window, cx);
            return;
        }
        if let Some(text) = metadata.strip_prefix(THING) {
            let deck = Deck::parse(text);
            if let Some(slide) = deck.slide(0) {
                if let [thing] = &slide.root.things[..]
                    && thing.kind == Kind::Table
                    && self.paste_in_cells(&table_words(&thing.lines.join("\n")), window, cx)
                {
                    return;
                }
                self.paste(slide.root.things.clone(), window, cx);
            }
            return;
        }
        let is_picture = item
            .entries()
            .iter()
            .any(|entry| matches!(entry, ClipboardEntry::Image(_)));
        if is_picture {
            cx.emit(PastedPictures(item));
            return;
        }
        let Some(text) = item.text() else {
            return;
        };
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let text = text.trim_matches('\n');
        if text.trim().is_empty() {
            return;
        }
        if self.paste_in_cells(&copied_words(text), window, cx) {
            return;
        }
        let lines: Vec<_> = text.split('\n').collect();
        // Cells that were copied somewhere have tabs between them.
        let rows: Vec<String> = lines
            .iter()
            .enumerate()
            .map(|(index, line)| {
                let bar = if index == 0 { "|=" } else { "|" };
                let cells = line.split('\t').map(folio_format::table::from_cell_lines);
                let cells = cells.map(|cell| format!("{bar} {cell} "));
                cells.collect::<String>() + "|"
            })
            .collect();
        let thing = if text.contains('\t') {
            let mut thing = Thing::new(Kind::Table);
            thing.lines = rows;
            thing
        } else {
            Thing::with_lines(Kind::Text, &lines)
        };
        self.paste(vec![thing], window, cx);
    }
}

/// A picture that was pasted. The folio has to store it first.
pub(crate) struct PastedPictures(pub ClipboardItem);
impl EventEmitter<PastedPictures> for DocumentView {}

/// Something was drawn on a slide, whose look is what one works on next.
pub(crate) struct DrewShape;
impl EventEmitter<DrewShape> for DocumentView {}

impl Slides {
    pub(super) fn is_hidden(&self, index: usize) -> bool {
        self.deck.slide(index).is_some_and(Slide::is_hidden)
    }

    /// The number that others see, or that they do not see it.
    pub(super) fn number_of(&self, index: usize) -> SharedString {
        let number = self.deck.number(index);
        number.map_or_else(|| tr("slides-hidden"), |number| number.to_string().into())
    }

    pub(crate) fn has_look(&self) -> bool {
        !self.look.is_empty()
    }

    /// Something of what is chosen was put somewhere.
    pub(super) fn has_placed(&self) -> bool {
        let Some(slide) = self.current() else {
            return false;
        };
        let units = self.units();
        let mut ids = units.iter().chain(&self.chosen);
        ids.any(|id| slide.thing(*id).is_some_and(Thing::is_placed))
    }

    /// The chosen things, if each can be moved among the others.
    pub(super) fn free(&self) -> Vec<Id> {
        let units = self.units();
        let scene = self.scene();
        let is_free = |id: &Id| scene.is_some_and(|scene| scene.can_arrange(*id));
        match units.iter().all(is_free) {
            true => units,
            false => Vec::new(),
        }
    }

    /// What a new thing goes below: what is chosen, if that is in the layout.
    fn beside(&self) -> Option<Id> {
        let scene = self.scene()?;
        let mut id = *self.chosen.last()?;
        // On a table it is the table.
        while let Some((of, _)) = scene.slide.root.parent_of(id) {
            if !of.kind.is_ground() {
                break;
            }
            id = of.id;
        }
        let kind = &scene.slide.thing(id)?.kind;
        (!scene.is_placed(id) && *kind != Kind::Source).then_some(id)
    }
}

/// How many pixels of a picture are a square: a slide is 13⅓ inches wide.
const PIXELS: f32 = 80.;

impl Slides {
    /// The chosen slides as their file has them.
    fn picked_text(&self) -> String {
        let picked = self.picked().into_iter();
        let texts = picked.filter_map(|at| Some(self.deck.slide(at)?.text()));
        let texts: Vec<_> = texts
            .map(|text| text.trim_end().to_owned() + "\n")
            .collect();
        texts.join("\n")
    }
}

/// How far a copy is from the thing, in squares, so that both can be seen.
const BESIDE: (f64, f64) = (0.5, 0.5);

/// The words of the format that are how a thing looks, and not what it is or where.
const OF_LOOK: [&str; 14] = [
    "font",
    "shadow",
    "fill",
    "fade",
    "transparency",
    "color",
    "border",
    "corner",
    "margin",
    "line-spacing",
    "paragraph-spacing",
    "size",
    "align",
    "vertical",
];

/// Gives all of these a word of the format, if they can have it.
fn set_all(slide: &mut Slide, ids: &[Id], name: &str, value: Option<&str>) -> bool {
    let mut is_done = false;
    for id in ids {
        is_done |= super::format::set_word(slide, *id, name, value);
    }
    is_done
}

fn set_lines(slide: &mut Slide, ids: &[Id], change: LineChange) -> bool {
    let mut is_done = false;
    for id in ids {
        is_done |= set_line(slide, *id, change);
    }
    is_done
}

impl Drawn {
    /// As it is without a drag: its width and height in squares.
    fn size(self) -> (f32, f32) {
        match self {
            Self::Shape(shape) => match shape {
                Shape::Oval
                | Shape::Triangle
                | Shape::Diamond
                | Shape::RightTriangle
                | Shape::Callout => (2.5, 2.),
                Shape::Octagon | Shape::Plus | Shape::Star => (2., 2.),
                Shape::ArrowUp | Shape::ArrowDown => (1.5, 2.),
                Shape::BraceLeft | Shape::BraceRight => (0.5, 3.),
                Shape::BracketLeft | Shape::BracketRight => (0.25, 3.),
                _ => (3., 1.25),
            },
            Self::Line | Self::Arrow | Self::Arrows => (4., 0.),
        }
    }

    pub(super) fn is_line(self) -> bool {
        !matches!(self, Self::Shape(_))
    }

    /// As it usually is, around a point of a slide whose squares are this large.
    pub(super) fn around(self, at: hand::Point, square: f32) -> Thing {
        let (width, height) = self.size();
        let near = |at: f32, length: f32| ((at / square - length / 2.) * 4.).round() / 4. * square;
        let from = (near(at.0, width), near(at.1, height));
        let to = (from.0 + width * square, from.1 + height * square);
        self.between(from, to, square)
    }

    /// The thing between two points of a slide whose squares are this large.
    pub(super) fn between(self, from: hand::Point, to: hand::Point, square: f32) -> Thing {
        let place = |(x, y): hand::Point| (f64::from(x / square), f64::from(y / square));
        self.thing(place(from), place(to))
    }

    /// The thing itself, between two places in squares.
    fn thing(self, from: (f64, f64), to: (f64, f64)) -> Thing {
        let place = |(x, y): (f64, f64)| {
            let round = |at: f64| (at * 100.).round() / 100.;
            format!("{},{}", round(x), round(y))
        };
        let words = |words: &[(&str, Option<&str>)], kind| {
            let mut thing = Thing::new(kind);
            for (name, value) in words {
                thing.attributes.set(name, *value);
            }
            thing
        };
        let Self::Shape(shape) = self else {
            let mut thing = words(
                &[
                    ("at", Some(&place(from))),
                    ("to", Some(&place(to))),
                    ("border", Some("medium accent")),
                ],
                Kind::Line,
            );
            match self {
                Self::Arrow => thing.attributes.set("arrow", None),
                Self::Arrows => thing.attributes.set("arrow", Some("both")),
                _ => {}
            }
            return thing;
        };
        let at = place((from.0.min(to.0), from.1.min(to.1)));
        let size = place(((to.0 - from.0).abs(), (to.1 - from.1).abs()));
        let size = size.replace(',', "x");
        let form = [("shape", Some(shape.name()))];
        let of_place = [("at", Some(at.as_str())), ("box", Some(size.as_str()))];
        let look: &[_] = match shape.is_open() {
            true => &[("border", Some("medium accent"))],
            false => &[
                ("fill", Some("accent")),
                ("align", Some("center")),
                ("vertical", Some("middle")),
            ],
        };
        words(&[&form[..], look, &of_place].concat(), Kind::Text)
    }
}

/// Puts a new thing where an empty text waits for it, and else in the middle of the slide, where it
/// moves nothing. `room` is the size of the slide and that of the thing, in squares.
fn add(
    slide: &mut Slide,
    mut thing: Thing,
    beside: Option<Id>,
    [(across, down), (width, height)]: [(f32, f32); 2],
) -> Option<Id> {
    // An empty text that waits there is what somebody wants to fill.
    let waits = |thing: &Thing| thing.kind == Kind::Text && thing.is_empty_text();
    let is_title = |thing: &Thing| matches!(thing.kind, Kind::Title | Kind::Subtitle);
    let beside_thing = beside.and_then(|beside| slide.thing(beside));
    let empty = match beside_thing.filter(|thing| !is_title(thing)) {
        Some(beside) => Some(beside).filter(|thing| waits(thing)),
        None => slide.root.all().into_iter().find(|thing| waits(thing)),
    };
    if let Some(empty) = empty
        && thing.kind != Kind::Source
    {
        let id = empty.id;
        if waits(&thing) {
            return Some(id);
        }
        if !empty.is_placed() {
            let new = slide.insert(thing, id, Side::Below);
            slide.remove(id);
            return new;
        }
    }
    if hand::has_free_place(&thing.kind) {
        let mut at = ((across - width) / 2., (down - height) / 2.);
        // One that would hide another is a little beside it.
        let is_taken = |(x, y): (f32, f32)| {
            let mut places = slide
                .root
                .things
                .iter()
                .filter_map(|thing| thing.attributes.at());
            places
                .any(|own| (own.0 - f64::from(x)).abs() < 0.1 && (own.1 - f64::from(y)).abs() < 0.1)
        };
        while is_taken(at) {
            at = (at.0 + BESIDE.0 as f32, at.1 + BESIDE.1 as f32);
        }
        hand::put_at(&mut thing, at, (width, height));
        return Some(slide.add(thing));
    }
    if let Some(beside) = beside
        && thing.kind != Kind::Source
    {
        return slide.insert(thing, beside, Side::Below);
    }
    Some(slide.add(thing))
}

/// A part of a sheet, as a thing of a slide.
pub(crate) fn window_thing(part: &SheetPart) -> Thing {
    let mut thing = Thing::new(Kind::Window(part.from.clone()));
    if !part.columns.is_empty() {
        let names = part.columns.iter().map(|name| match name.contains(',') {
            true => format!("[{name}]"),
            false => name.clone(),
        });
        let names = names.collect::<Vec<_>>().join(", ");
        thing.attributes.set("columns", Some(&names));
    }
    if let Some(show) = part.show {
        thing.attributes.set("show", Some(show.name()));
    }
    thing
}

/// A slide about a part of a sheet, which begins with the name of that as its title.
pub(crate) fn slide_with(part: &SheetPart) -> String {
    let name = part
        .from
        .rsplit_once('!')
        .map_or(&*part.from, |(name, _)| name);
    let mut deck = Deck::parse("::: slide\n# -\n:::\n");
    if let Some(slide) = deck.slide_mut(0) {
        let title = slide.root.things[0].id;
        slide.write(title, vec![sheet_core::unquote(name)]);
        slide.add(window_thing(part));
    }
    deck.text()
}

fn quarter(squares: f32) -> f64 {
    f64::from((squares.max(0.) * 4.).round() / 4.)
}

#[cfg(test)]
impl DocumentView {
    /// Chooses the things that say this.
    pub(crate) fn choose_saying(
        &mut self,
        says: &[&str],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.go_to_slide(0, window, cx);
        let slides = self.slides.as_mut().unwrap();
        let things = slides.current().unwrap().root.all();
        let found = things
            .iter()
            .filter(|thing| says.contains(&thing.lines.concat().trim()));
        let found: Vec<_> = found.map(|thing| thing.id).collect();
        assert_eq!(found.len(), says.len());
        slides.choose(found);
        slides.focus.focus(window, cx);
    }

    pub(crate) fn pick_slides(
        &mut self,
        slides: &[usize],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.go_to_slide(slides[0], window, cx);
        self.slides.as_mut().unwrap().picked = slides.to_vec();
    }
}
