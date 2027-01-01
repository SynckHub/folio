use fluent_bundle::FluentArgs;
use folio_format::{
    BlockAlignment, ColumnAlignment, Columns, Cover, Fields, HouseStyle, Kind, Language, NotePlace,
    OwnPages, PageFont, Side as PageSide, TextColor, TextSize,
    commands::{
        BlockStyle, InlineState, LookChange, LookState, ToggleState, alignment_state, block_state,
        headings_numbered, inline_state, list_state, look_state, start_state,
    },
};
use folio_package::FolioDocument;
use gpui_kit::{
    component::{
        Disableable, Selectable, Side,
        button::Button,
        input::{Escape, InputEvent, InputState},
        kbd::Kbd,
        menu::{ContextMenuExt, PopupMenu, PopupMenuItem},
    },
    prelude::*,
    *,
};
use std::rc::Rc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use slide_format::motion::{Act, MotionLook};

use shell::panels::{SidebarSide, arrangement::MovablePanel as _, end_button};
#[cfg(debug_assertions)]
use shell::ribbon::CaptureMenu;
use shell::ribbon::{
    ControlGroups, Ends, RibbonFrame, RibbonRow, RibbonTab, after, dropdown, header, page_controls,
    ribbon_end, tick,
};
use shell::ribbon_keys::{self, Does, RibbonKey};

use shell::widgets::picture_item;

mod keys;

use keys::Front;

use crate::{
    chrome::{
        ButtonLabel, CommandIcon, button, color_item, command_control, icon, input, menu_icon_slot,
        side_toggle, tooltip,
    },
    commands::Command::{self, *},
    custom::{Custom, margin_at, side_label},
    documents::{DocumentView, Mode},
    explorer::properties,
    l10n::{key, tr, tr_args},
    metrics,
    output::Place,
    palette::{CommandFamily, Palette},
    preferences::{
        DocumentFont, Measured, PageMargins, Settings, TEXT_SIZES, is_spacing_preset,
        line_spacing_label, rich_size_label, rich_sizes, rich_spacing_label, text_size_label,
    },
    review_ui::compare_commands,
    slides::{self, SlidesState, ThingMenu},
    tables,
    tabs::TabId,
    ui_assets::{COLOR_SYNCKHUB, regular},
    workspace::{Panel, Ribbon, Workspace},
};

/// Sides and middles across, those down, and the same gaps.
pub(crate) const LINE_UPS: [Command; 8] = [
    LineUpLeft,
    LineUpCenter,
    LineUpRight,
    LineUpTop,
    LineUpMiddle,
    LineUpBottom,
    SpaceAcross,
    SpaceDown,
];
const SHEET_ROWS: usize = 100;
const SLIDES_ROWS: usize = 200;
const FILE_TAB: (Ribbon, Command) = (Ribbon::File, ShowFileRibbon);
const TABS: &[(Ribbon, Command)] = &[
    (Ribbon::Home, ShowHomeRibbon),
    FILE_TAB,
    (Ribbon::Insert, ShowInsertRibbon),
    (Ribbon::Format, ShowFormatRibbon),
    (Ribbon::Review, ShowReviewRibbon),
    (Ribbon::View, ShowViewRibbon),
];
/// Those that are only there while one is in such a thing, after the others.
const TABLE_TAB: (Ribbon, Command) = (Ribbon::Table, ShowTableRibbon);
const REPORT_TAB: (Ribbon, Command) = (Ribbon::Report, ShowReportRibbon);
const CHART_TAB: (Ribbon, Command) = (Ribbon::Chart, ShowChartRibbon);
const SHAPE_TAB: (Ribbon, Command) = (Ribbon::Shape, ShowShapeRibbon);
const SHEET_TABS: &[(Ribbon, Command)] = &[
    (Ribbon::Home, ShowHomeRibbon),
    FILE_TAB,
    (Ribbon::Insert, ShowInsertRibbon),
    (Ribbon::Format, ShowFormatRibbon),
    (Ribbon::Formulas, ShowFormulasRibbon),
    (Ribbon::Data, ShowDataRibbon),
    (Ribbon::Review, ShowReviewRibbon),
    (Ribbon::View, ShowViewRibbon),
];
const SLIDES_TABS: &[(Ribbon, Command)] = &[
    (Ribbon::Home, ShowHomeRibbon),
    FILE_TAB,
    (Ribbon::Insert, ShowInsertRibbon),
    (Ribbon::Format, ShowFormatRibbon),
    (Ribbon::Animate, ShowAnimateRibbon),
    (Ribbon::Review, ShowReviewRibbon),
    (Ribbon::View, ShowViewRibbon),
];
const FIELDS_TABS: &[(Ribbon, Command)] = &[FILE_TAB, (Ribbon::Fields, ShowFieldsRibbon)];
const IMAGE_TABS: &[(Ribbon, Command)] = &[FILE_TAB, (Ribbon::Picture, ShowPictureRibbon)];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    Styles,
    Numbering,
    Case,
    PictureAlign,
    TableInsert,
    TableDelete,
    TableMerge,
    TableAlignment,
    Alignment,
    /// The look of the selected text.
    Color,
    Font,
    Size,
    /// How the text looks while it is edited, in every document.
    TextFont,
    TextSize,
    Spacing,
    Width,
    Sides,
    Show,
    Fold,
    /// The output of this document.
    Page,
    Paper,
    Orientation,
    Columns,
    Notes,
    Cover,
    Margins,
    HeaderFooter,
    /// Pages to add, and where one ends.
    Pages,
    PageNumbers,
    PaperSides,
    Watermark,
    PrintFont,
    PrintSize,
    PrintColor,
    PrintSpacing,
    ParagraphSpacing,
    Headings,
    HeadingFont,
    HeadingColor,
    LineNumbers,
    LineNumberSize,
    LineNumberInk,
    LineNumberStep,
    /// That of the selected text, for its spelling.
    Language,
    Compare,
    Accept,
    Reject,
    New,
    Open,
    Export,
    /// Of the slide, or of what is chosen on it.
    Thing(ThingMenu),
    /// What can be drawn on a slide.
    Shapes,
    NewSlide,
    Layout,
    /// How a slide follows the one before it.
    Transition,
    /// An effect for what is chosen on a slide.
    Animation,
    Act(Act),
    /// A new table, by its size.
    NewTable,
    CellFill,
    CellLines,
    ColumnWidth,
    TableSelect,
    /// How the chosen things lie on one another and beside one another.
    Arrange,
    LineUp,
    /// How all slides look.
    Design,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Control {
    Run(Command),
    Dropdown(Menu),
    FieldSearch,
}

use Control::{Dropdown, Run};

const DEFAULT_HOME: &[&[Control]] = &[
    &[Run(Save), Run(Undo), Run(Redo)],
    &[Dropdown(Menu::Styles)],
    &[Dropdown(Menu::Font), Dropdown(Menu::Size)],
    &[
        Run(Bold),
        Run(Italic),
        Run(Underline),
        Run(Highlight),
        Dropdown(Menu::Color),
        Run(PaintLook),
    ],
    &[
        Run(BulletList),
        Dropdown(Menu::Numbering),
        Dropdown(Menu::Alignment),
    ],
    &[Run(InsertPicture), Dropdown(Menu::NewTable)],
    &[Run(ShowFind), Run(TrackChanges)],
];

const PICTURE: &[Control] = &[
    Run(CropPicture),
    Run(ResetPictureSize),
    Dropdown(Menu::PictureAlign),
    Run(EditPictureAlt),
];
const TABLE: &[&[Control]] = &[
    &[
        Dropdown(Menu::TableInsert),
        Dropdown(Menu::TableDelete),
        Dropdown(Menu::TableMerge),
        Dropdown(Menu::TableAlignment),
    ],
    &[Dropdown(Menu::CellFill), Dropdown(Menu::CellLines)],
    &[
        Dropdown(Menu::ColumnWidth),
        Run(TableEqualColumns),
        Run(TableFitColumns),
    ],
    &[Dropdown(Menu::TableSelect)],
    &[Run(SortUp), Run(SortDown)],
    &[Run(TableToText)],
];
const FORMAT: &[&[Control]] = &[
    &[Dropdown(Menu::Styles)],
    &[Dropdown(Menu::Font), Dropdown(Menu::Size)],
    &[
        Run(Bold),
        Run(Italic),
        Run(Underline),
        Run(Strike),
        Run(Superscript),
        Run(Subscript),
        Run(Highlight),
        Dropdown(Menu::Color),
        Dropdown(Menu::Case),
    ],
    &[
        Run(BulletList),
        Dropdown(Menu::Numbering),
        Run(Outdent),
        Run(Indent),
        Dropdown(Menu::Alignment),
    ],
    &[Dropdown(Menu::CellFill), Dropdown(Menu::CellLines)],
    &[Run(PaintLook), Run(ClearFormatting), Run(CleanUpFormatting)],
];
const INSERT: &[&[Control]] = &[
    &[
        Run(InsertPicture),
        Dropdown(Menu::NewTable),
        Run(InsertFromSheet),
        Run(InsertRepeat),
    ],
    &[
        Run(InsertLink),
        Run(InsertCrossReference),
        Run(InsertFootnote),
        Run(NewComment),
    ],
    &[Dropdown(Menu::Pages), Dropdown(Menu::HeaderFooter)],
    &[
        Run(InsertBox),
        Run(InsertField),
        Run(InsertDate),
        Run(InsertSymbol),
        Run(InsertCheckbox),
        Run(InsertHorizontalLine),
    ],
];
const OUTPUT: &[&[Control]] = &[
    &[Dropdown(Menu::Page)],
    &[
        Dropdown(Menu::PrintFont),
        Dropdown(Menu::PrintSize),
        Dropdown(Menu::PrintSpacing),
        Dropdown(Menu::Headings),
    ],
    &[Dropdown(Menu::LineNumbers)],
    &[Run(Print), Dropdown(Menu::Export)],
];
/// The output of a sheet and of slides. Their fonts and sizes are their own.
const PAGES_OUTPUT: &[&[Control]] = &[&[Run(PageSettings)], &[Run(Print), Run(ExportPdf)]];
const REVIEW: &[&[Control]] = &[
    &[
        Run(TrackChanges),
        Run(PreviousChange),
        Run(NextChange),
        Dropdown(Menu::Accept),
        Dropdown(Menu::Reject),
    ],
    &[
        Run(NewComment),
        Run(ShowComments),
        Run(PreviousComment),
        Run(NextComment),
        Run(ResolveComment),
        Run(DeleteComment),
    ],
    &[Dropdown(Menu::Compare), Run(ToggleReview)],
    &[Run(ToggleSpelling), Dropdown(Menu::Language)],
    &[Run(ShowFind), Run(Replace), Run(ShowTerms)],
    &[Run(ReadyToSend), Run(MailMerge)],
];
const SHEET_REVIEW: &[&[Control]] = &[
    &[Dropdown(Menu::Compare), Run(ToggleReview), Run(ShowHistory)],
    &[Run(ToggleSpelling), Dropdown(Menu::Language)],
    &[Run(ShowChecks)],
];
/// What a sheet has on these after its own.
const SHEET_INSERT: &[&[Control]] = &[&[Run(InsertSymbol)]];
const SHEET_VIEW: &[&[Control]] = &[&[Run(ToggleDictationBar)]];
const VIEW: &[&[Control]] = &[
    &[
        Dropdown(Menu::TextFont),
        Dropdown(Menu::TextSize),
        Dropdown(Menu::Spacing),
        Dropdown(Menu::Width),
        Dropdown(Menu::Sides),
    ],
    &[
        Dropdown(Menu::Show),
        Dropdown(Menu::Fold),
        Run(ToggleDictationBar),
    ],
];
const FILE: &[&[Control]] = &[
    &[Dropdown(Menu::New), Dropdown(Menu::Open)],
    &[Run(Save), Run(SaveAs), Run(ExportWord)],
    &[Dropdown(Menu::Export), Run(Print)],
    &[Run(Properties)],
];
const SHEET_FILE: &[&[Control]] = &[
    FILE[0],
    &[Run(Save), Run(SaveAs), Run(ExportExcel)],
    FILE[2],
    FILE[3],
];
const SLIDES_FILE: &[&[Control]] = &[
    FILE[0],
    &[Run(Save), Run(SaveAs), Run(ExportPowerPoint)],
    FILE[2],
    FILE[3],
];
const UNAVAILABLE_FILE: &[&[Control]] = &[FILE[0]];
const SLIDES_HOME: &[&[Control]] = &[
    &[Run(Save), Run(Undo), Run(Redo)],
    &[Run(NewSlide), Dropdown(Menu::Layout)],
    &[Dropdown(Menu::Font), Dropdown(Menu::Size)],
    &[
        Run(Bold),
        Run(Italic),
        Run(Underline),
        Run(Highlight),
        Dropdown(Menu::Color),
        Run(PaintLook),
    ],
    &[
        Run(BulletList),
        Run(NumberedList),
        Dropdown(Menu::Alignment),
    ],
    &[
        Run(InsertText),
        Run(InsertPicture),
        Dropdown(Menu::NewTable),
        Dropdown(Menu::Shapes),
    ],
    &[Dropdown(Menu::Arrange)],
    &[Run(ShowFind)],
];
const SLIDES_INSERT: &[&[Control]] = &[
    &[Run(NewSlide), Dropdown(Menu::NewSlide)],
    &[
        Run(InsertText),
        Run(InsertPicture),
        Dropdown(Menu::NewTable),
        Dropdown(Menu::Shapes),
        Run(InsertLine),
    ],
    &[
        Run(InsertFromSheet),
        Run(InsertNumber),
        Run(InsertNote),
        Run(InsertCircle),
        Run(InsertFrame),
    ],
    &[
        Run(InsertLink),
        Run(InsertSource),
        Run(InsertField),
        Run(InsertDate),
        Run(InsertSymbol),
    ],
];
const SLIDES_FORMAT: &[&[Control]] = &[
    &[Dropdown(Menu::Font), Dropdown(Menu::Size)],
    &[
        Run(Bold),
        Run(Italic),
        Run(Underline),
        Run(Strike),
        Run(Superscript),
        Run(Subscript),
        Run(Highlight),
        Dropdown(Menu::Color),
        Dropdown(Menu::Case),
    ],
    &[
        Run(BulletList),
        Run(NumberedList),
        Run(Outdent),
        Run(Indent),
        Dropdown(Menu::Alignment),
        Dropdown(Menu::Thing(ThingMenu::Vertical)),
    ],
    &[
        Dropdown(Menu::Thing(ThingMenu::Fill)),
        Dropdown(Menu::Thing(ThingMenu::Border)),
        Dropdown(Menu::Arrange),
        Run(ShowFormat),
    ],
    &[Run(PaintLook), Run(ClearFormatting)],
    &[Dropdown(Menu::Design)],
];
const SLIDES_REVIEW: &[&[Control]] = &[
    &[
        Run(NewComment),
        Run(ShowComments),
        Run(PreviousComment),
        Run(NextComment),
        Run(ResolveComment),
        Run(DeleteComment),
    ],
    &[Run(ToggleSpelling), Dropdown(Menu::Language)],
    &[Run(ShowFind), Run(Replace)],
];
const SLIDES_VIEW: &[&[Control]] = &[
    &[
        Run(Present),
        Run(PresentFromStart),
        Run(Rehearse),
        Run(HideSlide),
    ],
    &[Run(AllSlides), Run(SlideThumbnails), Run(SlideNotes)],
    &[
        Run(SlideGuides),
        Run(SlideGridlines),
        Run(ToggleDictationBar),
    ],
];
const SLIDES_ANIMATE: &[&[Control]] = &[
    &[Dropdown(Menu::Transition)],
    &[Dropdown(Menu::Animation), Run(ShowAnimations)],
    &[Run(PlaySlide), Run(Present), Run(PresentFromStart)],
];
const SLIDES_SHAPE: &[&[Control]] = &[
    &[Dropdown(Menu::Shapes)],
    &[
        Dropdown(Menu::Thing(ThingMenu::Shape)),
        Dropdown(Menu::Thing(ThingMenu::Fill)),
        Dropdown(Menu::Thing(ThingMenu::Border)),
        Dropdown(Menu::Thing(ThingMenu::Thickness)),
        Dropdown(Menu::Thing(ThingMenu::Dash)),
        Dropdown(Menu::Thing(ThingMenu::Ends)),
        Run(ShowFormat),
        Run(CropPicture),
        Run(PaintLook),
    ],
    &[
        Dropdown(Menu::Alignment),
        Dropdown(Menu::Thing(ThingMenu::Vertical)),
    ],
    &[
        Run(BringToFront),
        Run(SendToBack),
        Dropdown(Menu::LineUp),
        Dropdown(Menu::Arrange),
    ],
    &[Run(DuplicateThing), Run(DeleteThing)],
];
const FIELDS: &[&[Control]] = &[
    &[Run(NewField), Run(NewFieldGroup)],
    &[Run(RenameField), Run(DeleteField)],
    &[Run(ShowFieldUses)],
    &[Run(ToggleUnfilledFields)],
    &[Control::FieldSearch],
];
const IMAGE: &[&[Control]] = &[&[Run(OpenImageInDefaultApp), Run(CopyImage)]];

fn tab_groups(tab: Ribbon) -> &'static [&'static [Control]] {
    match tab {
        // Home is the user's, and the others are of a sheet or of slides.
        Ribbon::Home
        | Ribbon::Formulas
        | Ribbon::Data
        | Ribbon::Shape
        | Ribbon::Animate
        | Ribbon::Report
        | Ribbon::Chart => &[],
        Ribbon::Insert => INSERT,
        Ribbon::Format => FORMAT,
        Ribbon::Output => OUTPUT,
        Ribbon::Review => REVIEW,
        Ribbon::View => VIEW,
        Ribbon::File => FILE,
        Ribbon::Table => TABLE,
        Ribbon::Fields => FIELDS,
        Ribbon::Picture => IMAGE,
    }
}

fn slides_groups(tab: Ribbon) -> &'static [&'static [Control]] {
    match tab {
        Ribbon::Home => SLIDES_HOME,
        Ribbon::Insert => SLIDES_INSERT,
        Ribbon::Format => SLIDES_FORMAT,
        Ribbon::Review => SLIDES_REVIEW,
        Ribbon::View => SLIDES_VIEW,
        Ribbon::Shape => SLIDES_SHAPE,
        Ribbon::Animate => SLIDES_ANIMATE,
        Ribbon::Table => &TABLE[..2],
        Ribbon::File => SLIDES_FILE,
        _ => tab_groups(tab),
    }
}

impl Control {
    // Both command names and menu keys are stored in settings.
    fn id(self) -> &'static str {
        match self {
            Run(command) => command.name(),
            Dropdown(menu) => menu.key(),
            Self::FieldSearch => "fields-search",
        }
    }

    fn default_group(self) -> Option<usize> {
        DEFAULT_HOME.iter().position(|group| group.contains(&self))
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct HomeControls(Vec<Control>);

impl Default for HomeControls {
    fn default() -> Self {
        Self(
            DEFAULT_HOME
                .iter()
                .flat_map(|group| group.iter().copied())
                .collect(),
        )
    }
}

impl Serialize for HomeControls {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(|control| control.id()))
    }
}

impl<'de> Deserialize<'de> for HomeControls {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let ids = Vec::<String>::deserialize(deserializer)?;
        let known = DEFAULT_HOME
            .iter()
            .copied()
            .chain([PICTURE])
            .chain(
                TABS.iter()
                    .flat_map(|&(tab, _)| tab_groups(tab).iter().copied()),
            )
            .flatten();
        let mut controls = Vec::new();
        for id in ids {
            if let Some(&control) = known.clone().find(|control| control.id() == id)
                && !controls.contains(&control)
            {
                controls.push(control);
            }
        }
        Ok(Self(controls))
    }
}

#[derive(Clone, Copy)]
enum HomeEdit {
    Add,
    Remove,
    MoveLeft,
    MoveRight,
    Reset,
}

impl HomeEdit {
    fn label(self) -> SharedString {
        tr(match self {
            Self::Add => key("ribbon-add-to-home"),
            Self::Remove => key("ribbon-remove-from-home"),
            Self::MoveLeft => key("ribbon-move-left"),
            Self::MoveRight => key("ribbon-move-right"),
            Self::Reset => key("ribbon-reset-home"),
        })
    }

    fn enabled(self, index: Option<usize>, len: usize) -> bool {
        match self {
            Self::Add => index.is_none(),
            Self::Remove => index.is_some(),
            Self::MoveLeft => index.is_some_and(|index| index > 0),
            Self::MoveRight => index.is_some_and(|index| index + 1 < len),
            Self::Reset => true,
        }
    }

    fn apply(self, home: &mut HomeControls, control: Control) {
        let index = home.0.iter().position(|&item| item == control);
        if !self.enabled(index, home.0.len()) {
            return;
        }
        match self {
            Self::Add => home.0.push(control),
            Self::Remove => {
                home.0.remove(index.unwrap());
            }
            Self::MoveLeft => {
                let index = index.unwrap();
                home.0.swap(index, index - 1);
            }
            Self::MoveRight => {
                let index = index.unwrap();
                home.0.swap(index, index + 1);
            }
            Self::Reset => *home = HomeControls::default(),
        }
    }

    fn item(
        self,
        home: &HomeControls,
        control: Control,
        workspace: WeakEntity<Workspace>,
        p: Palette,
    ) -> PopupMenuItem {
        let (glyph, family) = match self {
            Self::Add => (regular::ADD, CommandFamily::Neutral),
            Self::Remove => (regular::DELETE, CommandFamily::Red),
            Self::MoveLeft => (regular::ARROW_LEFT, CommandFamily::Neutral),
            Self::MoveRight => (regular::ARROW_RIGHT, CommandFamily::Neutral),
            Self::Reset => (regular::ARROW_COUNTERCLOCKWISE, CommandFamily::Neutral),
        };
        let index = home.0.iter().position(|&item| item == control);
        PopupMenuItem::new(self.label())
            .icon(CommandIcon::new(glyph, family, p).menu())
            .disabled(!self.enabled(index, home.0.len()))
            .on_click(move |_, window, cx| {
                let _ = workspace.update(cx, |workspace, cx| {
                    workspace.change_settings(
                        |settings| self.apply(&mut settings.home_controls, control),
                        window,
                        cx,
                    );
                });
            })
    }
}

/// The box where the user writes another size, for the text that prints or for
/// what is selected.
pub(crate) struct SizeBox {
    kind: Menu,
    document: Entity<DocumentView>,
    input: Entity<InputState>,
    _subscription: Subscription,
}

/// A size as people write it, to the half point as in Word, and never beyond
/// what a page can hold.
fn written_size(text: &str) -> Option<String> {
    let size: f32 = text.trim().replace(',', ".").parse().ok()?;
    let sizes = HouseStyle::SIZES;
    size.is_finite().then(|| {
        ((size * 2.).round() / 2.)
            .clamp(*sizes.start(), *sizes.end())
            .to_string()
    })
}

/// What people do most with selected text, beside the selection.
const SELECTION: &[&[Control]] = &[
    &[Dropdown(Menu::Styles)],
    &[
        Run(Bold),
        Run(Italic),
        Run(Underline),
        Run(Highlight),
        Dropdown(Menu::Color),
        Run(PaintLook),
    ],
    &[Run(BulletList), Run(NumberedList)],
    &[Run(InsertLink), Run(NewComment)],
];

/// Beside a number that was clicked.
const ITEM_NUMBER: &[&[Control]] = &[
    &[Run(StartNumberingAt)],
    &[Dropdown(Menu::Styles)],
    &[Run(PromoteClause), Run(DemoteClause)],
    &[Run(MoveClauseUp), Run(MoveClauseDown)],
];

/// The level of a heading is its style.
const HEADING_NUMBER: &[&[Control]] = &[
    &[Run(StartNumberingAt)],
    &[Dropdown(Menu::Styles)],
    &[Run(MoveClauseUp), Run(MoveClauseDown)],
];

const ALIGNMENTS: &[Command] = &[AlignLeft, AlignCenter, AlignRight];

fn alignment_command(alignment: Option<BlockAlignment>) -> Command {
    match alignment {
        None => AlignLeft,
        Some(BlockAlignment::Center) => AlignCenter,
        Some(BlockAlignment::Right) => AlignRight,
        Some(BlockAlignment::Justify) => Justify,
    }
}

/// What stays on or off for long and is no state of the text, so that the ribbon shows a tick.
fn is_setting(command: Command) -> bool {
    matches!(
        command,
        ToggleSpelling
            | ToggleDictationBar
            | SlideThumbnails
            | SlideNotes
            | SlideGuides
            | SlideGridlines
    )
}

fn show_command_label(command: Command) -> bool {
    matches!(
        command,
        InsertPicture
            | InsertTable
            | TableEqualColumns
            | TableFitColumns
            | TableSelectColumn
            | TableToText
            | SortUp
            | SortDown
            | InsertPageBreak
            | InsertHorizontalLine
            | InsertBox
            | InsertCoverPage
            | InsertContentsPage
            | InsertContents
            | InsertLink
            | InsertCrossReference
            | InsertFootnote
            | InsertField
            | InsertFromSheet
            | InsertRepeat
            | InsertDate
            | InsertSymbol
            | InsertCheckbox
            | ToggleReview
            | ShowHistory
            | ShowChecks
            | CleanUpFormatting
            | NewSlide
            | Present
            | PresentFromStart
            | Rehearse
            | PlaySlide
            | ShowAnimations
            | HideSlide
            | AllSlides
            | SlideThumbnails
            | SlideNotes
            | SlideGuides
            | SlideGridlines
            | ToggleDictationBar
            | ToggleSpelling
            | InsertText
            | InsertNumber
            | InsertSource
            | InsertNote
            | InsertCircle
            | InsertFrame
            | InsertLine
            | NewComment
            | ShowComments
            | CropPicture
            | ResetPictureSize
            | EditPictureAlt
            | TrackChanges
            | ShowFind
            | Replace
            | Save
            | SaveAs
            | ExportWord
            | ExportExcel
            | ExportPowerPoint
            | Print
            | ReadyToSend
            | MailMerge
            | ShowTerms
            | Properties
            | NewField
            | NewFieldGroup
            | RenameField
            | DeleteField
            | ShowFieldUses
            | ToggleUnfilledFields
            | OpenImageInDefaultApp
            | CopyImage
    )
}

fn short_label(command: Command) -> SharedString {
    match command {
        InsertTable => tr("ribbon-table"),
        InsertPageBreak => tr("ribbon-page-break"),
        InsertHorizontalLine => tr("ribbon-horizontal-line"),
        InsertBox => tr("ribbon-box"),
        InsertContents => tr("ribbon-contents"),
        InsertCoverPage => tr("cover-page"),
        InsertContentsPage => tr("ribbon-contents-page"),
        InsertLink => tr("ribbon-link"),
        InsertCrossReference => tr("ribbon-cross-reference"),
        InsertFootnote => tr("footnote"),
        InsertField => tr("ribbon-field"),
        InsertFromSheet => tr("ribbon-from-sheet"),
        InsertRepeat => tr("ribbon-repeat"),
        InsertDate => tr("ribbon-date"),
        InsertSymbol => tr("ribbon-symbol"),
        InsertCheckbox => tr("ribbon-checkbox"),
        InsertText => tr("ribbon-slide-text"),
        InsertNumber => tr("ribbon-slide-number"),
        InsertSource => tr("ribbon-slide-source"),
        InsertNote => tr("ribbon-slide-note"),
        InsertCircle => tr("ribbon-slide-circle"),
        InsertFrame => tr("ribbon-slide-frame"),
        InsertLine => tr("ribbon-slide-line"),
        OpenFile => tr("ribbon-open-file"),
        OpenFolder => tr("ribbon-open-folder"),
        ReadyToSend => tr("send-title"),
        MailMerge => tr("letters-title"),
        StartNumberingAt => tr("number-start-at"),
        ExportPdf => tr("ribbon-export-pdf"),
        ExportWordChanges => tr("ribbon-export-word-changes"),
        AcceptChange => tr("review-accept"),
        RejectChange => tr("review-reject"),
        ToggleMarkup => tr("ribbon-markup"),
        ToggleSpelling => tr("ribbon-spelling"),
        _ => command.label(),
    }
}

impl Menu {
    fn key(self) -> &'static str {
        match self {
            Self::Styles => "styles",
            Self::Numbering => key("numbering-group"),
            Self::Case => key("ribbon-case"),
            Self::PictureAlign => key("ribbon-picture-align"),
            Self::TableInsert => key("table-menu-insert"),
            Self::TableDelete => key("table-menu-delete"),
            Self::TableMerge => key("table-menu-merge"),
            Self::TableAlignment => key("table-menu-alignment"),
            Self::Alignment => key("ribbon-alignment"),
            Self::Color => key("text-color"),
            Self::Font => key("text-font"),
            Self::Size => key("text-size"),
            Self::TextFont => key("rich-text-font"),
            Self::TextSize => key("font-size"),
            Self::Spacing => key("line-spacing"),
            Self::Width => key("reading-width"),
            Self::Sides => key("properties-margins"),
            Self::Show => key("view-show"),
            Self::Page => key("output-page"),
            Self::LineNumbers => key("properties-line-numbers"),
            Self::LineNumberSize => key("line-number-size"),
            Self::LineNumberInk => key("line-number-ink"),
            Self::LineNumberStep => key("line-number-step"),
            Self::Paper => key("properties-paper"),
            Self::Orientation => key("page-orientation"),
            Self::Columns => key("page-columns"),
            Self::Notes => key("page-notes"),
            Self::Cover => key("page-cover"),
            Self::Margins => key("properties-margins"),
            Self::PrintFont => key("properties-font"),
            Self::PrintSize => key("properties-font-size"),
            Self::PrintColor => key("text-color"),
            Self::PrintSpacing => key("properties-line-spacing"),
            Self::HeaderFooter => key("header-and-footer"),
            Self::Pages => key("insert-pages"),
            Self::PageNumbers => key("ribbon-page-numbers"),
            Self::PaperSides => key("properties-sides"),
            Self::ParagraphSpacing => key("between-paragraphs"),
            Self::Headings => key("output-headings"),
            Self::HeadingFont => key("text-font"),
            Self::HeadingColor => key("text-color"),
            Self::Watermark => key("properties-watermark"),
            Self::Language => key("ribbon-language"),
            Self::Compare => key("ribbon-compare"),
            Self::Accept => "review-accept",
            Self::Reject => "review-reject",
            Self::Fold => key("ribbon-fold"),
            Self::New => key("ribbon-new"),
            Self::Open => key("ribbon-open"),
            Self::Export => key("ribbon-export"),
            Self::Thing(menu) => menu.key(),
            Self::Shapes => key("slides-shapes"),
            Self::NewSlide => key("slides-new-with"),
            Self::Layout => key("slides-layout"),
            Self::Transition => key("motion-transition"),
            Self::Animation => key("motion-add"),
            Self::Act(Act::Enter) => key("motion-enter"),
            Self::Act(Act::Emphasis) => key("motion-emphasis"),
            Self::Act(Act::Move) => key("motion-move"),
            Self::Act(Act::Exit) => key("motion-exit"),
            Self::NewTable => key("ribbon-table"),
            Self::CellFill => key("table-fill"),
            Self::CellLines => key("table-lines"),
            Self::ColumnWidth => key("table-width"),
            Self::TableSelect => key("table-menu-select"),
            Self::Arrange => key("slides-arrange"),
            Self::LineUp => key("slides-line-up"),
            Self::Design => key("slides-design"),
        }
    }

    fn icon(self, state: &RibbonState, p: Palette) -> Option<CommandIcon> {
        let neutral = |glyph| Some(CommandIcon::new(glyph, CommandFamily::Neutral, p));
        match self {
            Self::Numbering => NumberedList.icon(p),
            Self::TableInsert => Some(CommandIcon::new(
                regular::TABLE_ADD,
                CommandFamily::Green,
                p,
            )),
            Self::TableDelete => TableDelete.icon(p),
            Self::TableMerge => TableMergeRight.icon(p),
            Self::TableAlignment => state.table_alignment().icon(p),
            Self::PictureAlign | Self::Alignment => {
                state.alignment(self).unwrap_or(AlignLeft).icon(p)
            }
            Self::Color => neutral(regular::TEXT_COLOR),
            Self::Page => neutral(regular::DOCUMENT),
            Self::HeaderFooter => Some(CommandIcon::new(
                regular::HEADER_FOOTER,
                CommandFamily::Green,
                p,
            )),
            Self::Pages => InsertPageBreak.icon(p),
            Self::LineNumbers => neutral(regular::TEXT_NUMBER_LIST_LTR),
            Self::Language => neutral(regular::LANGUAGE),
            Self::Compare => Compare.icon(p),
            Self::Accept => AcceptChange.icon(p),
            Self::Reject => RejectChange.icon(p),
            Self::Shapes => Some(CommandIcon::new(regular::SHAPES, CommandFamily::Green, p)),
            Self::Layout => neutral(regular::SLIDE_LAYOUT),
            Self::Transition => neutral(regular::TRANSITION),
            Self::Animation => Some(CommandIcon::new(regular::ANIMATE, CommandFamily::Green, p)),
            Self::NewTable => InsertTable.icon(p),
            Self::CellFill | Self::Thing(ThingMenu::Fill) => neutral(regular::PAINT_BUCKET),
            Self::CellLines | Self::Thing(ThingMenu::Border) => neutral(regular::BORDER_ALL),
            Self::Thing(ThingMenu::Vertical) => neutral(regular::ALIGN_CENTER_VERTICAL),
            Self::ColumnWidth => neutral(regular::COLUMN_WIDTH),
            Self::TableSelect => neutral(regular::TABLE_SELECT_ROW),
            Self::Arrange => neutral(regular::ARRANGE),
            Self::LineUp => LineUpLeft.icon(p),
            Self::New => NewDocument.icon(p),
            Self::Open => OpenFolder.icon(p),
            Self::Export => Some(CommandIcon::new(
                regular::ARROW_EXPORT,
                CommandFamily::Blue,
                p,
            )),
            _ => None,
        }
    }

    fn show_label(self) -> bool {
        !matches!(
            self,
            Self::Numbering | Self::Alignment | Self::Color | Self::NewSlide
        )
    }

    /// The page setup field it sets, and the values to choose from.
    fn property(self) -> Option<Property> {
        let field = match self {
            Self::Paper => "paper",
            Self::Margins => "margins",
            Self::PrintFont => "font",
            Self::PrintSize => "font_size",
            Self::PrintColor => "font_color",
            Self::PrintSpacing => "line_spacing",
            Self::ParagraphSpacing => "paragraph_spacing",
            Self::HeadingFont => "heading_font",
            Self::HeadingColor => "heading_color",
            Self::PaperSides => "sides",
            Self::LineNumbers => "line_numbers",
            Self::LineNumberSize => "line_number_size",
            Self::LineNumberInk => "line_number_ink",
            Self::LineNumberStep => "line_number_step",
            Self::PageNumbers => {
                return Some(Property {
                    field: "footer",
                    default: "{{page}}",
                    choices: vec![
                        ("{{page}}".into(), key("page-numbers-plain")),
                        ("| {{page}}".into(), key("page-numbers-edge")),
                        (tr("page-numbers-total-text"), key("page-numbers-total")),
                        ("none".into(), key("page-numbers-none")),
                    ],
                });
            }
            Self::Watermark => {
                return Some(Property {
                    field: "watermark",
                    default: "",
                    choices: vec![
                        ("".into(), key("watermark-none")),
                        (tr("watermark-draft-text"), key("watermark-draft")),
                        (
                            tr("watermark-confidential-text"),
                            key("watermark-confidential"),
                        ),
                    ],
                });
            }
            _ => return None,
        };
        let choices = properties::page_choices(field).expect("a page setup field");
        let choices = choices.iter().map(|&(value, label)| (value.into(), label));
        Some(Property {
            field,
            default: properties::page_default(field),
            choices: choices.collect(),
        })
    }

    fn disabled(self, state: &RibbonState) -> bool {
        match self {
            Self::Language if state.sheet => state.book.is_none(),
            Self::Styles
            | Self::Numbering
            | Self::Case
            | Self::Color
            | Self::Font
            | Self::Size
            | Self::Language => {
                !state.editable
                    || state.plain_file
                    || state.document.is_none()
                    || self == Self::Language
                        && state
                            .slides
                            .as_ref()
                            .is_some_and(|slides| !slides.has_thing)
            }
            Self::PictureAlign => state.picture.is_none(),
            Self::NewTable => !state.editable || state.document.is_none() || state.plain_file,
            Self::CellFill | Self::CellLines => {
                state.cell_look.is_none()
                    && (!state.editable
                        || state.document.is_none()
                        || state.plain_file
                        || state.is_slides)
            }
            Self::ColumnWidth => state.cell_look.is_none(),
            Self::Alignment => !state.editable || state.picture.is_some(),
            Self::HeaderFooter => state.document.is_none() || state.plain_file,
            Self::Compare => {
                !state.sheet && (state.document.is_none() || state.tracking || state.plain_file)
            }
            Self::Export => {
                !state.sheet && !state.is_slides && (state.document.is_none() || state.plain_file)
            }
            Self::Thing(ThingMenu::Border | ThingMenu::Thickness | ThingMenu::Dash)
            | Self::Animation => !state.slides.as_ref().is_some_and(|slides| slides.has_thing),
            Self::Thing(ThingMenu::Shape) => {
                !state.slides.as_ref().is_some_and(|slides| slides.has_text)
            }
            Self::Thing(ThingMenu::Ends) => {
                !state.slides.as_ref().is_some_and(|slides| slides.has_ends)
            }
            Self::Arrange | Self::LineUp => state
                .slides
                .as_ref()
                .is_none_or(|slides| slides.disabled(BringToFront)),
            Self::Accept | Self::Reject => !state.editable,
            _ => false,
        }
    }
}

/// A page setup field with its values and their labels.
struct Property {
    field: &'static str,
    /// The value that holds when the field is empty.
    default: &'static str,
    choices: Vec<(SharedString, &'static str)>,
}

#[derive(Clone)]
struct RibbonState {
    tab: Ribbon,
    /// What has an icon has no name beside it, and boxes are narrower.
    short: bool,
    focus: FocusHandle,
    workspace: WeakEntity<Workspace>,
    document: Option<WeakEntity<DocumentView>>,
    can_save: bool,
    /// A sheet is in front.
    sheet: bool,
    /// The sheets, when they are in front and can be changed.
    book: Option<WeakEntity<sheet_view::BookView>>,
    unavailable: bool,
    field_search: Option<Entity<InputState>>,
    field_selected: bool,
    unfilled_fields: bool,
    editable: bool,
    plain_file: bool,
    slides: Option<SlidesState>,
    /// It has no other form outside Folio than a PDF.
    is_slides: bool,
    has_picture: bool,
    /// How it is aligned, if it is alone on its line.
    picture: Option<Command>,
    table: Option<folio_editor::TableContext>,
    /// How the first of the chosen cells looks, and how wide its column is.
    cell_look: Option<folio_format::CellLook>,
    column_width: Option<Option<u8>>,
    inline: InlineState,
    look: LookState,
    /// The setting of the text that prints.
    house: HouseStyle,
    block: Option<BlockStyle>,
    /// The list that the selected lines are items of.
    list: Option<BlockStyle>,
    alignment: Option<Command>,
    /// The caret is on a numbered paragraph.
    numbered: bool,
    /// The moves the picked number has no room for.
    stuck: Vec<Command>,
    /// Whether every selected heading has a number, when there is a heading.
    headings_numbered: Option<bool>,
    markup: bool,
    review_open: bool,
    history_open: bool,
    comments_open: bool,
    terms_open: bool,
    comments_enabled: bool,
    comment_selected: bool,
    comment_deletable: bool,
    comments_present: bool,
    tracking: bool,
    brush: bool,
    cropping: bool,
    folio: bool,
    settings: Settings,
    plain_text: bool,
    /// The page setup, for the output.
    fields: Option<Rc<Fields>>,
    own_pages: OwnPages,
    cover: Option<Cover>,
    /// This document's name, where the folio has others too.
    one_of_several: Option<SharedString>,
    /// Where the user writes another text size.
    size_box: Option<(Menu, Entity<InputState>)>,
}

impl RibbonState {
    fn new(workspace: &Workspace, tab: Ribbon, cx: &Context<Workspace>) -> Self {
        let active = workspace.tabs.active_tab();
        let unavailable = workspace.tabs.showing_unavailable();
        let entity = workspace
            .tabs
            .active()
            .filter(|_| !workspace.tabs.showing_auxiliary());
        let document = entity.map(|tab| tab.read(cx));
        let fields_table = match active {
            Some(TabId::Fields(id)) if tab == Ribbon::Fields => workspace.tabs.fields(id),
            _ => None,
        };
        let mut picture = None;
        let mut inline = InlineState::default();
        let mut look = LookState::default();
        let mut block = None;
        let mut list = None;
        let mut alignment = None;
        let mut numbered = false;
        let mut headings = None;
        if matches!(tab, Ribbon::Home | Ribbon::Format | Ribbon::Review)
            && let Some(doc) = document.filter(|doc| {
                doc.is_document() || doc.shows_slides() && doc.slides_writing().is_some()
            })
        {
            let syntax = doc.text_target().0;
            let selections = doc.format_selections(cx);
            if doc.is_document()
                && doc.mode == Mode::RichText
                && let Some(span) = doc.editor.read(cx).selected_figure()
            {
                let figure = syntax.block_at(span.start).and_then(|block| {
                    std::iter::once(block)
                        .chain(block.descendants())
                        .find(|node| {
                            node.span() == span && node.kind() == folio_format::Kind::Figure
                        })
                });
                picture = Some(alignment_command(
                    figure.and_then(folio_format::Node::alignment),
                ));
            }
            inline = inline_state(syntax, &selections);
            look = look_state(syntax, &selections);
            block = block_state(syntax, &selections);
            list = list_state(syntax, &selections);
            alignment = alignment_state(syntax, &selections).map(alignment_command);
            numbered = start_state(syntax, &selections).is_some();
            headings = headings_numbered(syntax, &selections);
        }
        let slides = document.and_then(DocumentView::slides_state);
        if let Some(slides) = &slides {
            let thing = document.map(DocumentView::slides_look);
            let thing = thing.unwrap_or_default();
            if slides.is_writing {
                // What has no size of its own has that of the text it is in.
                look.size = look.size.map(|size| size.or(thing.size.flatten()));
            } else {
                look = thing;
            }
            alignment = slides.alignment;
        }
        let settings = cx.global::<Settings>();
        let fields = document
            .filter(|_| matches!(tab, Ribbon::Insert | Ribbon::Output))
            .map(|doc| Rc::new(doc.page_fields(cx)));
        Self {
            tab,
            short: false,
            focus: workspace.focus.clone(),
            workspace: cx.weak_entity(),
            document: entity.map(Entity::downgrade),
            can_save: !unavailable
                && matches!(
                    active,
                    Some(
                        TabId::Document(_)
                            | TabId::Fields(_)
                            | TabId::Properties(_)
                            | TabId::Sheet(..)
                    )
                ),
            sheet: workspace.tabs.active_sheet().is_some(),
            book: workspace
                .active_view()
                .filter(|view| view.read(cx).is_enabled(sheet_view::Command::Bold))
                .map(Entity::downgrade),
            unavailable,
            size_box: workspace
                .size_box
                .as_ref()
                .filter(|draft| entity == Some(&draft.document))
                .map(|draft| (draft.kind, draft.input.clone())),
            field_search: fields_table.map(|table| table.search.clone()),
            field_selected: fields_table.is_some() && workspace.fields_has_selection(cx),
            unfilled_fields: fields_table.is_some_and(|table| table.unfilled),
            editable: document.is_some_and(|doc| doc.mode != Mode::Output),
            plain_file: slides.is_none() && document.is_some_and(|doc| !doc.is_document()),
            slides,
            is_slides: document.is_some_and(DocumentView::is_slides),
            has_picture: document
                .is_some_and(|doc| doc.is_document() && doc.editor.read(cx).has_selected_picture()),
            picture,
            table: workspace.table_context(cx),
            cell_look: document.and_then(|view| view.chosen_look(cx)),
            column_width: document.and_then(|view| view.editor.read(cx).column_width()),
            inline,
            look,
            house: document.map_or_else(HouseStyle::default, |doc| {
                doc.field_values(cx).house_style()
            }),
            block,
            list,
            alignment,
            numbered,
            stuck: Vec::new(),
            headings_numbered: headings,
            markup: document.is_some_and(|doc| doc.show_markup),
            review_open: workspace.panel_visible(Panel::Review, cx),
            history_open: workspace.panel_visible(Panel::History, cx),
            terms_open: workspace.panel_visible(Panel::Terms, cx),
            comments_open: workspace.panel_visible(Panel::Comments, cx),
            comments_enabled: document.is_some_and(DocumentView::comments_enabled),
            comment_selected: document.is_some_and(|doc| doc.comments.has_active()),
            comment_deletable: document.is_some_and(|doc| doc.may_delete_comment()),
            comments_present: document.is_some_and(|doc| !doc.comments.threads.is_empty()),
            tracking: document.is_some_and(|doc| doc.tracking.is_some()),
            brush: document.is_some_and(|doc| doc.brush),
            cropping: document.is_some_and(|doc| doc.editor.read(cx).is_cropping()),
            folio: document.is_some_and(|doc| doc.folio_path().is_some()),
            settings: settings.clone(),
            plain_text: workspace.shows_plain_text(cx),
            fields,
            own_pages: document.map(|doc| doc.own_pages).unwrap_or_default(),
            cover: document.and_then(|doc| doc.cover),
            one_of_several: document
                .filter(|doc| doc.part_count > 1)
                .map(|doc| doc.title.clone()),
        }
    }

    fn groups(&self) -> Vec<&[Control]> {
        if self.unavailable {
            return UNAVAILABLE_FILE.to_vec();
        }
        if self.tab == Ribbon::Output && (self.sheet || self.is_slides) {
            return PAGES_OUTPUT.to_vec();
        }
        if self.slides.is_some() {
            return slides_groups(self.tab).to_vec();
        }
        if self.sheet && self.tab == Ribbon::File {
            return SHEET_FILE.to_vec();
        }
        if self.tab == Ribbon::Home {
            return self
                .settings
                .home_controls
                .0
                .chunk_by(|a, b| a.default_group() == b.default_group())
                .collect();
        }
        (self.tab == Ribbon::Format && self.has_picture)
            .then_some(PICTURE)
            .into_iter()
            .chain(tab_groups(self.tab).iter().copied())
            .collect()
    }

    fn alignment(&self, menu: Menu) -> Option<Command> {
        if menu == Menu::PictureAlign {
            self.picture
        } else {
            self.alignment
        }
    }

    fn inline_state(&self, command: Command) -> ToggleState {
        match command {
            Bold => self.inline.bold,
            Italic => self.inline.italic,
            Underline => self.inline.underline,
            Strike => self.inline.strike,
            Superscript => self.inline.superscript,
            Subscript => self.inline.subscript,
            Highlight => self.inline.highlight,
            _ => ToggleState::Off,
        }
    }

    fn table_alignment(&self) -> Command {
        if let Some(slides) = &self.slides {
            return match slides.alignment {
                Some(AlignCenter) => TableAlignCenter,
                Some(AlignRight) => TableAlignRight,
                _ => TableAlignLeft,
            };
        }
        match self.table.and_then(|table| table.alignment) {
            Some(ColumnAlignment::Center) => TableAlignCenter,
            Some(ColumnAlignment::Right) => TableAlignRight,
            _ => TableAlignLeft,
        }
    }

    fn selected(&self, command: Command) -> bool {
        match command {
            TableAlignLeft | TableAlignCenter | TableAlignRight => {
                self.table_alignment() == command && !self.disabled(command)
            }
            TableSelectColumn => self
                .table
                .is_some_and(|table| table.row.is_none() && table.column.is_some()),
            ToggleMarkup => self.markup,
            ToggleLineNumbers => self.settings.formatted.line_numbers,
            ToggleSpelling => self.settings.spelling.check,
            ToggleOccurrences => self.settings.editor.highlight_occurrences,
            ToggleReview => self.review_open,
            ShowHistory => self.history_open,
            ShowComments => self.comments_open,
            ShowTerms => self.terms_open,
            TrackChanges => self.tracking,
            AllSlides => self.slides.as_ref().is_some_and(|slides| slides.is_all),
            HideSlide => self.slides.as_ref().is_some_and(|slides| slides.is_hidden),
            SlideThumbnails => self.settings.slide_thumbnails,
            SlideNotes => self.settings.slide_notes,
            SlideGuides => self.settings.slide_guides,
            SlideGridlines => self.settings.slide_gridlines,
            ToggleDictationBar => self.settings.dictation_bar,
            PaintLook => self.brush,
            CropPicture => match &self.slides {
                Some(slides) => slides.is_cropping,
                None => self.cropping,
            },
            ToggleUnfilledFields => self.unfilled_fields,
            BulletList | NumberedList => self.list.is_some() && self.list == command.list_kind(),
            NumberHeadings => self.headings_numbered == Some(true),
            _ => self.inline_state(command) == ToggleState::On,
        }
    }

    fn disabled(&self, command: Command) -> bool {
        match &self.slides {
            Some(slides) if command.table_command().is_some() => return slides.disabled(command),
            Some(slides) if slides.disabled(command) => return true,
            None if command.of_slides() => return true,
            _ => {}
        }
        if let Some(command) = command.table_command() {
            return !self.table.is_some_and(|table| table.allows(command));
        }
        if command.is_comment() {
            return !self.comments_enabled
                || command == ResolveComment && !self.comment_selected
                || command == DeleteComment && !self.comment_deletable
                || matches!(command, NextComment | PreviousComment) && !self.comments_present;
        }
        self.plain_file && !command.in_plain_file()
            || command == Justify && self.slides.is_none()
            || matches!(command, Save | SaveAs) && !self.can_save
            || matches!(command, RenameField | DeleteField | ShowFieldUses) && !self.field_selected
            || matches!(command, CropPicture | ResetPictureSize | EditPictureAlt)
                && !self.has_picture
                && self.slides.is_none()
            || command == StartNumberingAt && !self.numbered
            || self.stuck.contains(&command)
            || command == NumberHeadings && self.headings_numbered.is_none()
            || matches!(command, TrackChanges | InsertCoverPage | InsertContentsPage) && !self.folio
            || command == ExportWordChanges && !self.tracking
            || command == ExportPowerPoint && !self.is_slides
            || !self.editable
                && command.requires_editor()
                && !(self.sheet && command == InsertSymbol)
            || command == Properties && self.document.is_none() && !self.sheet
            || matches!(command, ExportPdf | Print) && self.document.is_none() && !self.sheet
            || self.document.is_none()
                && matches!(
                    command,
                    EditHeader
                        | EditFooter
                        | ExportWord
                        | ExportPowerPoint
                        | ReadyToSend
                        | MailMerge
                        | PreviousChange
                        | NextChange
                )
    }

    fn style_label(&self) -> SharedString {
        match self.block {
            // A list is normal text, and its own button shows it.
            Some(
                BlockStyle::Normal
                | BlockStyle::Bullet
                | BlockStyle::Clause
                | BlockStyle::NumberedLiteral,
            ) => Normal.label(),
            Some(BlockStyle::Heading(level)) => {
                let mut args = FluentArgs::new();
                args.set("level", level);
                tr_args("heading-level", &args)
            }
            Some(BlockStyle::Quote) => Quote.label(),
            _ => tr("styles"),
        }
    }

    fn control(&self, control: Control, p: Palette, cx: &App) -> AnyElement {
        let workspace = self.workspace.clone();
        let on_home = self.tab == Ribbon::Home;
        let customize = move |menu: PopupMenu, _: &mut Window, cx: &mut Context<PopupMenu>| {
            let home = &cx.global::<Settings>().home_controls;
            let item = |edit: HomeEdit| edit.item(home, control, workspace.clone(), p);
            if on_home {
                menu.item(item(HomeEdit::Remove))
                    .item(item(HomeEdit::MoveLeft))
                    .item(item(HomeEdit::MoveRight))
                    .separator()
                    .item(item(HomeEdit::Reset))
            } else {
                menu.item(item(HomeEdit::Add))
            }
        };
        let button = match control {
            Run(command) => {
                let button = self.action_button(command, p, cx);
                #[cfg(debug_assertions)]
                if on_home
                    && command == Underline
                    && cx
                        .try_global::<CaptureMenu>()
                        .is_some_and(|menu| menu.0 == "home-context")
                {
                    return dropdown(button, "home-context", Anchor::TopLeft, cx, customize);
                }
                button.into_any_element()
            }
            Dropdown(kind @ (Menu::PrintSize | Menu::Size)) => self.size_box(kind, p, cx),
            Dropdown(kind) => self.menu_button(kind, p, cx),
            Control::FieldSearch => {
                return field_search(self.field_search.as_ref().unwrap(), p, cx);
            }
        };
        // Home is the user's own only for documents.
        if self.slides.is_some() {
            return button;
        }
        if matches!(
            self.tab,
            Ribbon::Table | Ribbon::Fields | Ribbon::Picture | Ribbon::Output
        ) {
            return button;
        }
        div()
            .id((ElementId::Name("ribbon-customize".into()), control.id()))
            .child(button)
            .context_menu(customize)
            .into_any_element()
    }

    /// The controls of the toolbar beside a selection, with a rule between groups.
    fn beside_selection(&self, groups: &[&[Control]], p: Palette, cx: &App) -> Vec<AnyElement> {
        let mut controls = Vec::new();
        for (index, group) in groups.iter().enumerate() {
            if index > 0 {
                controls.push(shell::interaction::toolbar_divider(p).into_any_element());
            }
            controls.extend(group.iter().map(|&control| match control {
                Run(command) => self.action_button(command, p, cx).into_any_element(),
                Dropdown(menu) => self.menu_button(menu, p, cx),
                Control::FieldSearch => unreachable!("a field control"),
            }));
        }
        controls
    }

    fn action_button(&self, command: Command, p: Palette, cx: &App) -> Button {
        let disabled = self.disabled(command);
        let is_on = self.selected(command);
        // Without its name it is a button like the others.
        let has_tick = is_setting(command) && !self.short;
        let selected = is_on && !has_tick;
        let ink = if disabled {
            p.muted
        } else if selected {
            p.accent_ink
        } else {
            p.ink
        };
        let control = command_control(command, Palette { ink, ..p }, cx)
            .when(self.plain_file && command.is_comment(), |control| {
                control.tooltip_with_action(tr("comments-folio-only"), &*command.action(), None)
            })
            .h(metrics::control_small(cx))
            .min_w(metrics::control_small(cx))
            .px(metrics::CONTROL_PAD)
            .whitespace_nowrap()
            .flex_shrink_0()
            .selected(selected)
            .when(
                is_setting(command) || matches!(command, Superscript | Subscript),
                |button| button.toggled(is_on),
            )
            .disabled(disabled)
            .when(selected, |button| button.bg(p.selection))
            .when(self.inline_state(command) == ToggleState::Mixed, |button| {
                button.border(metrics::SEPARATOR).border_color(p.accent_ink)
            });
        if command == StartNumberingAt {
            return control
                .label_text(short_label(command), cx)
                .accessibility_label(command.label());
        }
        let icon = command.icon(p);
        match icon.map(|icon| icon.in_ribbon(p).disabled(disabled)) {
            Some(icon)
                if show_command_label(command)
                    && !self.short
                    && self.tab != Ribbon::Output
                    && (self.tab != Ribbon::Home
                        || !matches!(command, Save | InsertPicture | InsertTable | ShowFind)) =>
            {
                control.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(metrics::ICON_GAP)
                        .text_size(metrics::text_small(cx))
                        .children(has_tick.then(|| tick(is_on, p)))
                        .child(icon.render(cx))
                        .child(short_label(command)),
                )
            }
            Some(icon) => control
                .w(metrics::control_small(cx))
                .p(Pixels::ZERO)
                .child(icon.render(cx)),
            None => control
                .label_text(short_label(command), cx)
                .accessibility_label(command.label()),
        }
    }

    fn menu_button(&self, kind: Menu, p: Palette, cx: &App) -> AnyElement {
        let key = kind.key();
        let label = tr(key);
        let hint = match kind {
            Menu::Case => tr("change-case"),
            Menu::LineNumbers
            | Menu::TextFont
            | Menu::Spacing
            | Menu::Width
            | Menu::Sides
            | Menu::PrintFont
            | Menu::PrintSpacing
            | Menu::Color
            | Menu::Language
            | Menu::Font => self.with_current(kind),
            _ => label.clone(),
        };
        // These buttons say what is chosen: the font that prints, the numbers on
        // the page, and the font of the text on the screen.
        let says_value = matches!(kind, Menu::ColumnWidth | Menu::PrintFont)
            || matches!(kind, Menu::LineNumbers | Menu::TextFont) && !self.short;
        let label = if kind == Menu::ColumnWidth {
            self.current(kind).unwrap_or(label)
        } else if matches!(kind, Menu::PrintFont | Menu::Font) {
            self.current(kind).unwrap()
        } else if matches!(kind, Menu::LineNumbers | Menu::TextFont) && !self.short {
            hint.clone()
        } else {
            label
        };
        let disabled = kind.disabled(self);
        let selected = match kind {
            Menu::Numbering => self.selected(NumberedList),
            // Text starts at the left, which needs no mark.
            Menu::Alignment => self.alignment(kind).is_some_and(|align| align != AlignLeft),
            Menu::PictureAlign => self.alignment(kind).is_some(),
            _ => false,
        };
        let ink = if disabled {
            p.muted
        } else if selected {
            p.accent_ink
        } else {
            p.ink
        };
        let chevron = icon(
            regular::CHEVRON_DOWN,
            metrics::SMALL_ICON,
            if disabled { p.muted } else { ink },
        );
        let control = button(key, Palette { ink, ..p }, cx)
            .h(metrics::control_small(cx))
            .min_w(metrics::control_small(cx))
            .px(metrics::CONTROL_PAD)
            .whitespace_nowrap()
            .flex_shrink_0()
            .disabled(disabled)
            .selected(selected)
            .when(selected, |button| button.bg(p.selection))
            .when(kind == Menu::Compare, |button| {
                button.tooltip_with_action(Compare.label(), &*Compare.action(), Some("Folio"))
            })
            .when(kind != Menu::Compare, |button| button.tooltip(hint.clone()))
            .accessibility_label(
                if matches!(kind, Menu::Alignment | Menu::PictureAlign)
                    && let Some(alignment) = self.alignment(kind)
                {
                    let mut args = FluentArgs::new();
                    args.set("control", label.to_string());
                    args.set("current", alignment.label().to_string());
                    tr_args("ribbon-current-choice", &args)
                } else {
                    hint
                },
            );
        // At the start a picture and a table are signs without words.
        let is_plain = kind == Menu::NewTable && self.tab == Ribbon::Home;
        let sign = kind.icon(self, p);
        let has_name = kind.show_label() && !is_plain && (!self.short || sign.is_none());
        let control = if matches!(kind, Menu::Styles | Menu::Font) {
            control
                .w(match self.short {
                    true => metrics::RIBBON_STYLE_SHORT,
                    false => metrics::RIBBON_STYLE_WIDTH,
                })
                .h(metrics::control_small(cx))
                .px(metrics::S8)
                .border(metrics::SEPARATOR)
                .border_color(p.border)
                .child(
                    div()
                        .flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap(metrics::ICON_GAP)
                        .child(
                            div()
                                .min_w(Pixels::ZERO)
                                .truncate()
                                .text_size(metrics::text_small(cx))
                                .child(if kind == Menu::Font {
                                    label
                                } else {
                                    self.style_label()
                                }),
                        )
                        .child(chevron),
                )
        } else {
            let control = match says_value {
                true => control
                    .px(metrics::S8)
                    .border(metrics::SEPARATOR)
                    .border_color(p.border),
                false => control.px(metrics::S4),
            };
            control.child(
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::S2)
                    .text_size(metrics::text_small(cx))
                    .when_some(sign, |row, icon| {
                        let icon = icon.in_ribbon(p).disabled(disabled);
                        let icon = match self.swatch(kind, p) {
                            Some(color) => icon.swatch(color),
                            None => icon,
                        };
                        row.child(icon.render(cx))
                    })
                    .when(has_name, |row| row.child(label))
                    .child(chevron),
            )
        };
        let state = self.clone();
        dropdown(
            control,
            key,
            Anchor::TopLeft,
            cx,
            move |menu, window, cx| {
                let menu = menu.action_context(state.focus.clone());
                state.menu(kind, menu, p, window, cx)
            },
        )
    }

    /// The colour that the icon of the control shows, for one that gives a colour.
    fn swatch(&self, kind: Menu, p: Palette) -> Option<Hsla> {
        let fill = match kind {
            Menu::Color => {
                let color = self.look.color.flatten();
                return Some(color.map_or(p.ink, |color| swatch_color(color, p)));
            }
            Menu::CellFill => self.cell_look.and_then(|look| look.fill.flatten()),
            Menu::Thing(ThingMenu::Fill) => {
                let fill = (self.slides.as_ref()).and_then(|slides| slides.value(ThingMenu::Fill));
                fill.and_then(TextColor::read)
            }
            _ => return None,
        };
        let accent = (self.slides.as_ref()).map_or(folio_format::ACCENT, |slides| slides.accent);
        Some(fill.map_or(p.no_fill(), |fill| {
            let [r, g, b] = fill.with(accent);
            rgb(u32::from_be_bytes([0, r, g, b])).into()
        }))
    }

    fn command_item(&self, command: Command, checked: bool, p: Palette, cx: &App) -> PopupMenuItem {
        if command == Justify && self.slides.is_none() {
            let focus = self.focus.clone();
            return PopupMenuItem::element(move |window, cx| {
                let label = command.label();
                let action = command.action();
                let shortcut = Kbd::binding_for_action_in(&*action, &focus, window);
                let tooltip_shortcut = shortcut.clone();
                div()
                    .id("ribbon-justify")
                    .text_size(metrics::text(cx))
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_between()
                    .text_color(p.muted)
                    .tooltip(move |window, cx| {
                        tooltip(command.label(), cx)
                            .key_binding(tooltip_shortcut.clone())
                            .build(window, cx)
                    })
                    .child(label)
                    .children(shortcut.map(|kbd| {
                        kbd.min_w(Pixels::ZERO)
                            .px(metrics::S4)
                            .py(metrics::S2)
                            .rounded(metrics::RADIUS)
                            .text_size(metrics::text_caption(cx))
                    }))
            })
            .action(command.action())
            .when_some(command.icon(p), |item, icon| item.icon(icon.menu()))
            .disabled(true);
        }
        let disabled = self.disabled(command);
        let item = match command.icon(p) {
            Some(icon) => {
                let item = icon.in_ribbon(p).disabled(disabled);
                item.item(short_label(command)).action(command.action())
            }
            None => command
                .popup_item(short_label(command), p)
                .disabled(disabled),
        };
        ribbon_keys::item(command.name(), item.checked(checked), cx)
    }

    /// A size of text, to choose or to write.
    fn size_box(&self, kind: Menu, p: Palette, cx: &App) -> AnyElement {
        let disabled = kind.disabled(self);
        let label = tr(kind.key());
        let size = match kind {
            Menu::Size => self.current(kind).unwrap(),
            _ => self.house.size.to_string().into(),
        };
        let written = self.size_box.as_ref().filter(|(of, _)| *of == kind);
        let value = if let Some((_, state)) = written {
            let workspace = self.workspace.clone();
            div()
                .w(metrics::TEXT_SIZE_WIDTH)
                .capture_action(move |_: &Escape, window, cx| {
                    let _ = workspace.update(cx, |workspace, cx| {
                        workspace.cancel_size(window, cx);
                    });
                })
                .child(
                    Styled::h(input(state, cx), metrics::control_small(cx))
                        .id("size-input")
                        .aria_label(label.clone())
                        .appearance(false)
                        .text_size(metrics::text_small(cx)),
                )
                .into_any_element()
        } else {
            let workspace = self.workspace.clone();
            let shown = size.clone();
            button(
                if kind == Menu::Size {
                    "write-size"
                } else {
                    "print-size"
                },
                p,
                cx,
            )
            .w(metrics::TEXT_SIZE_WIDTH)
            .h(metrics::control_small(cx))
            .px(metrics::CONTROL_PAD)
            .tooltip(self.with_current(kind))
            .disabled(disabled)
            .label_text(size, cx)
            .accessibility_label(self.with_current(kind))
            .on_click(move |_, window, cx| {
                let shown = shown.clone();
                let _ = workspace.update(cx, |workspace, cx| {
                    workspace.edit_size(kind, shown, window, cx);
                });
            })
            .into_any_element()
        };
        let chevron = button(kind.key(), p, cx)
            .w(metrics::S16)
            .h(metrics::control_small(cx))
            .p(Pixels::ZERO)
            .disabled(disabled)
            .accessibility_label(self.with_current(kind))
            .child(icon(
                regular::CHEVRON_DOWN,
                metrics::SMALL_ICON,
                if disabled { p.muted } else { p.ink },
            ));
        let state = self.clone();
        let chevron = dropdown(
            chevron,
            kind.key(),
            Anchor::TopLeft,
            cx,
            move |menu, window, cx| {
                state.menu(
                    kind,
                    menu.action_context(state.focus.clone()),
                    p,
                    window,
                    cx,
                )
            },
        );
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .rounded(metrics::RADIUS)
            .border(metrics::SEPARATOR)
            .border_color(p.border)
            .child(value)
            .child(chevron)
            .into_any_element()
    }

    /// The name of a menu with what is chosen in it.
    fn with_current(&self, kind: Menu) -> SharedString {
        let Some(current) = self.current(kind) else {
            return tr(kind.key());
        };
        let mut args = FluentArgs::new();
        args.set("control", tr(kind.key()).to_string());
        args.set("current", current.to_string());
        tr_args("ribbon-current-choice", &args)
    }

    /// What is chosen in a menu that has one choice.
    fn current(&self, kind: Menu) -> Option<SharedString> {
        Some(match kind {
            Menu::TextFont if self.plain_text => self.settings.plain_text_font.label(),
            Menu::TextFont => self.settings.editor_font.label(),
            Menu::TextSize if self.plain_text => text_size_label(self.settings.plain_text_size),
            Menu::TextSize => rich_size_label(self.settings.rich_text_size),
            Menu::Spacing if self.plain_text => {
                line_spacing_label(self.settings.plain_text_line_spacing)
            }
            Menu::Spacing => rich_spacing_label(self.settings.rich_text_line_spacing),
            Menu::Width => self.settings.reading_width.label(),
            Menu::ColumnWidth => tables::width_label(self.column_width?),
            Menu::Sides => self.settings.page_margins.label(),
            Menu::Orientation => orientation_label(self.own_pages.landscape),
            Menu::Columns => columns_label(self.own_pages.columns),
            Menu::Notes => notes_label(self.own_pages.notes),
            Menu::Cover => cover_label(self.cover),
            Menu::Color => match self.look.color? {
                Some(color) => color_label(color),
                None => tr("color-automatic"),
            },
            // The menu says it.
            Menu::Language if self.sheet => return None,
            Menu::Language => match self.look.language? {
                Some(language) => language_label(language),
                None => tr("language-of-folio"),
            },
            Menu::Font => self.look.font.map_or_else(SharedString::default, |font| {
                font.unwrap_or(self.line_font()).name().into()
            }),
            Menu::Size => self.look.size.map_or_else(SharedString::default, |size| {
                let size = size.map_or(self.line_size(), TextSize::points);
                size.to_string().into()
            }),
            Menu::Thing(thing) => {
                let value = self.slides.as_ref()?.value(thing);
                let choices = slides::choices(thing).into_iter();
                let mut choice = choices.filter(|choice| choice.value == value);
                choice.next().map_or_else(
                    || value.unwrap_or_default().to_owned().into(),
                    |choice| choice.label,
                )
            }
            _ => {
                let property = kind.property()?;
                let value = self.value(&property);
                let choice = property.choices.iter().find(|(choice, _)| *choice == value);
                // The user's own text for a header or a watermark is not a name.
                choice.map_or(value, |&(_, label)| tr(label))
            }
        })
    }

    /// The font and size of the lines selected, which their text may not follow.
    fn line_font(&self) -> PageFont {
        match self.block {
            Some(BlockStyle::Heading(_)) => self.house.headings.font.unwrap_or(self.house.font),
            _ => self.house.font,
        }
    }

    fn line_size(&self) -> f32 {
        self.house.line_size(match self.block {
            Some(BlockStyle::Heading(level)) => Kind::Heading(level),
            _ => Kind::Paragraph,
        })
    }

    fn value(&self, property: &Property) -> SharedString {
        self.fields
            .as_ref()
            .and_then(|fields| fields.value(property.field))
            .filter(|value| !value.is_empty())
            .map_or_else(|| property.default.into(), |value| value.to_owned().into())
    }

    /// The spacing of the text on the screen, or none for that of the page.
    fn spacing(&self) -> Option<f64> {
        if self.plain_text {
            Some(self.settings.plain_text_line_spacing)
        } else {
            self.settings.rich_text_line_spacing
        }
    }

    /// Menus inside a menu, each with what is chosen in it.
    fn submenus(
        &self,
        menu: PopupMenu,
        kinds: &[Menu],
        p: Palette,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        kinds.iter().fold(menu, |menu, &kind| {
            let state = self.clone();
            menu.submenu(
                ribbon_keys::menu_label(kind.key(), self.with_current(kind), cx),
                window,
                cx,
                move |menu, window, cx| state.menu(kind, menu, p, window, cx),
            )
        })
    }

    fn commands(&self, menu: PopupMenu, choices: &[Command], p: Palette, cx: &App) -> PopupMenu {
        choices.iter().fold(menu, |menu, &command| {
            menu.item(self.command_item(command, self.selected(command), p, cx))
        })
    }

    fn menu(
        &self,
        kind: Menu,
        menu: PopupMenu,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        match kind {
            Menu::Styles => [Normal, Heading1, Heading2, Heading3, Quote]
                .into_iter()
                .fold(menu, |menu, command| {
                    let item = PopupMenuItem::new(command.label())
                        .action(command.action())
                        .checked(self.style_label() == command.label())
                        .disabled(self.disabled(command));
                    menu.item(ribbon_keys::item(command.name(), item, cx))
                }),
            Menu::Case => self.commands(
                menu,
                &[SentenceCase, LowerCase, UpperCase, WordsCase],
                p,
                cx,
            ),
            Menu::Numbering => self.commands(
                self.commands(
                    menu.check_side(Side::Right),
                    &[
                        NumberedList,
                        NumberHeadings,
                        StartNumberingAt,
                        Renumber,
                        FreezeNumbers,
                        MakeNumbersAutomatic,
                        CheckNumbering,
                    ],
                    p,
                    cx,
                )
                .separator(),
                &[MoveClauseUp, MoveClauseDown, PromoteClause, DemoteClause],
                p,
                cx,
            ),
            Menu::Alignment | Menu::PictureAlign => {
                let menu =
                    ALIGNMENTS
                        .iter()
                        .fold(menu.check_side(Side::Right), |menu, &command| {
                            menu.item(self.command_item(
                                command,
                                self.alignment(kind) == Some(command),
                                p,
                                cx,
                            ))
                        });
                if kind == Menu::Alignment {
                    let is_chosen = self.alignment(kind) == Some(Justify);
                    menu.item(self.command_item(Justify, is_chosen, p, cx))
                } else {
                    menu
                }
            }
            Menu::TableInsert => self.commands(
                menu,
                &[
                    TableInsertRowAbove,
                    TableInsertRowBelow,
                    TableInsertColumnLeft,
                    TableInsertColumnRight,
                ],
                p,
                cx,
            ),
            Menu::TableDelete => self.commands(
                menu,
                &[TableDeleteRow, TableDeleteColumn, TableDelete],
                p,
                cx,
            ),
            Menu::TableMerge => {
                self.commands(menu, &[TableMergeRight, TableMergeDown, TableSplit], p, cx)
            }
            Menu::TableAlignment => self.commands(
                menu.check_side(Side::Right),
                &[TableAlignLeft, TableAlignCenter, TableAlignRight],
                p,
                cx,
            ),
            Menu::Color => {
                let current = self.look.color;
                let menu = self.look_item(
                    menu.check_side(Side::Right),
                    color_item(tr("color-automatic"), p.ink, cx),
                    current == Some(None),
                    LookChange::Color(None),
                );
                let own = current
                    .flatten()
                    .filter(|color| !TextColor::NAMED.contains(color));
                let menu = TextColor::NAMED
                    .into_iter()
                    .filter(|&color| color != TextColor::Black)
                    .chain(own)
                    .fold(menu, |menu, color| {
                        self.look_item(
                            menu,
                            color_item(color_label(color), swatch_color(color, p), cx),
                            current == Some(Some(color)),
                            LookChange::Color(Some(color)),
                        )
                    });
                let document = self.document.clone();
                let screen = shell::screen_color::item(move |color, window, cx| {
                    let change = LookChange::Color(TextColor::read(color));
                    if let Some(document) = document.as_ref().and_then(WeakEntity::upgrade) {
                        document.update(cx, |view, cx| view.set_look(change, window, cx));
                    }
                });
                menu.separator()
                    .item(screen)
                    .item(self.written_item(tr("custom-value"), Custom::TextColor))
            }
            Menu::Font => {
                let current = self.look.font;
                let menu = self.look_item(
                    menu,
                    PopupMenuItem::new(tr(match self.slides {
                        Some(_) => "slides-font-same",
                        None => "same-as-output",
                    })),
                    current == Some(None),
                    LookChange::Font(None),
                );
                let own = current
                    .flatten()
                    .filter(|font| matches!(font, PageFont::Named(_)));
                let fonts = PageFont::ALL.into_iter().chain(own);
                let menu = fonts.fold(menu.separator(), |menu, font| {
                    self.look_item(
                        menu,
                        PopupMenuItem::new(font.name()),
                        current == Some(Some(font)),
                        LookChange::Font(Some(font)),
                    )
                });
                self.custom_item(menu, Custom::TextFont)
            }
            Menu::Size => {
                let current = self.look.size;
                let menu = self.look_item(
                    menu,
                    PopupMenuItem::new(tr("same-as-output")),
                    current == Some(None),
                    LookChange::Size(None),
                );
                LOOK_SIZES
                    .iter()
                    .filter_map(|&size| TextSize::new(size))
                    .fold(menu.separator(), |menu, size| {
                        self.look_item(
                            menu,
                            PopupMenuItem::new(size.to_string()),
                            current == Some(Some(size)),
                            LookChange::Size(Some(size)),
                        )
                    })
            }
            Menu::Spacing => {
                let current = self.spacing();
                let menu = if self.plain_text {
                    menu
                } else {
                    menu.item(
                        PopupMenuItem::new(rich_spacing_label(None))
                            .action(LineSpacingPage.action())
                            .checked(current.is_none()),
                    )
                };
                let menu = Command::LINE_SPACINGS
                    .iter()
                    .fold(menu, |menu, &(command, spacing)| {
                        menu.item(
                            PopupMenuItem::new(line_spacing_label(spacing))
                                .action(command.action())
                                .checked(current == Some(spacing)),
                        )
                    });
                let menu = match current.filter(|&spacing| !is_spacing_preset(spacing)) {
                    Some(own) => {
                        menu.item(PopupMenuItem::new(line_spacing_label(own)).checked(true))
                    }
                    None => menu,
                };
                let custom = if self.plain_text {
                    Custom::PlainTextSpacing
                } else {
                    Custom::RichTextSpacing
                };
                self.custom_item(menu, custom)
            }
            Menu::Width => {
                let current = self.settings.reading_width;
                let menu = Command::TEXT_WIDTHS
                    .iter()
                    .fold(menu, |menu, &(command, width)| {
                        menu.item(self.command_item(command, current == width, p, cx))
                    });
                let menu = match current {
                    Measured::Own(_) => {
                        menu.item(PopupMenuItem::new(current.label()).checked(true))
                    }
                    Measured::Named(_) => menu,
                };
                self.custom_item(menu, Custom::TextWidth)
            }
            Menu::TextFont => {
                let (fonts, current): (_, fn(&mut Settings) -> &mut DocumentFont) =
                    if self.plain_text {
                        (DocumentFont::MONOSPACE, |s| &mut s.plain_text_font)
                    } else {
                        (DocumentFont::ALL, |s| &mut s.editor_font)
                    };
                self.setting_menu(menu, fonts, DocumentFont::label, current)
            }
            Menu::TextSize if self.plain_text => {
                let menu = self.setting_menu(menu, &TEXT_SIZES, text_size_label, |s| {
                    &mut s.plain_text_size
                });
                self.custom_item(menu, Custom::PlainTextSize)
            }
            Menu::TextSize => {
                let menu = self.setting_menu(menu, &rich_sizes(), rich_size_label, |s| {
                    &mut s.rich_text_size
                });
                self.custom_item(menu, Custom::RichTextSize)
            }
            Menu::Sides => {
                let choices = Measured::all(PageMargins::ALL);
                let label = Measured::<PageMargins>::label;
                let menu = self.setting_menu(menu, &choices, label, |s| &mut s.page_margins);
                self.custom_item(menu, Custom::TextMargins)
            }
            Menu::Page => {
                let kinds = [
                    Menu::Paper,
                    Menu::Orientation,
                    Menu::Margins,
                    Menu::Columns,
                    Menu::Notes,
                    Menu::PaperSides,
                    Menu::PageNumbers,
                    Menu::Cover,
                    Menu::Watermark,
                ];
                let menu = self.submenus(menu, &kinds, p, window, cx).separator();
                let menu = self.commands(menu, &[EditHeader, EditFooter], p, cx);
                self.commands(menu.separator(), &[PageSettings], p, cx)
            }
            Menu::Pages => self.commands(
                self.commands(menu, &[InsertPageBreak], p, cx).separator(),
                &[InsertCoverPage, InsertContentsPage, InsertContents],
                p,
                cx,
            ),
            Menu::HeaderFooter => {
                let menu = self.commands(menu, &[EditHeader, EditFooter], p, cx);
                let menu = self.submenus(menu, &[Menu::PageNumbers], p, window, cx);
                let menu = self.commands(menu.separator(), &[DesignHeader, DesignFooter], p, cx);
                self.commands(
                    menu.separator(),
                    &[DesignLetterhead, DesignFirstFooter],
                    p,
                    cx,
                )
            }
            Menu::LineNumbers => {
                let menu = self.property_menu(kind, menu, p, cx);
                let kinds = [
                    Menu::LineNumberSize,
                    Menu::LineNumberInk,
                    Menu::LineNumberStep,
                ];
                self.submenus(menu.separator(), &kinds, p, window, cx)
            }
            Menu::Orientation => self.pages_menu(
                menu,
                &[false, true],
                self.own_pages.landscape,
                orientation_label,
                &["p", "l"],
                |doc, landscape| {
                    let pages = doc.pages();
                    doc.set_pages(OwnPages { landscape, ..pages });
                },
                cx,
            ),
            Menu::Columns => self.pages_menu(
                menu,
                &Columns::ALL,
                self.own_pages.columns,
                columns_label,
                &["o", "t", "h"],
                |doc, columns| {
                    let pages = doc.pages();
                    doc.set_pages(OwnPages { columns, ..pages });
                },
                cx,
            ),
            Menu::Notes => self.pages_menu(
                menu,
                &[NotePlace::Page, NotePlace::End],
                self.own_pages.notes,
                notes_label,
                &["p", "e"],
                |doc, notes| {
                    let pages = doc.pages();
                    doc.set_pages(OwnPages { notes, ..pages });
                },
                cx,
            ),
            Menu::Cover => {
                let choices = [
                    None,
                    Some(Cover::Top),
                    Some(Cover::Middle),
                    Some(Cover::Bottom),
                ];
                let keys = ["n", "t", "m", "b"];
                self.pages_menu(
                    menu,
                    &choices,
                    self.cover,
                    cover_label,
                    &keys,
                    |doc, value| doc.set_cover(value),
                    cx,
                )
            }
            Menu::Margins => {
                let menu = self.property_menu(kind, menu, p, cx).separator();
                let fields = self.fields.clone().unwrap_or_default();
                let menu = PageSide::ALL.into_iter().fold(menu, |menu, side| {
                    let mut args = FluentArgs::new();
                    args.set("side", side_label(&fields, side).to_string());
                    args.set("margin", margin_at(&fields, side));
                    let label = tr_args("margin-at", &args);
                    menu.item(self.written_item(label, Custom::Margin(side)))
                });
                self.only_here(menu, kind)
            }
            Menu::PrintFont => {
                let menu = self.property_menu(kind, menu, p, cx).separator();
                self.submenus(menu, &[Menu::PrintColor], p, window, cx)
            }
            Menu::PrintSpacing => {
                let menu = self.property_menu(kind, menu, p, cx).separator();
                self.submenus(menu, &[Menu::ParagraphSpacing], p, window, cx)
            }
            Menu::Headings => {
                let kinds = [Menu::HeadingFont, Menu::HeadingColor];
                self.submenus(menu, &kinds, p, window, cx)
            }
            Menu::Paper => {
                let menu = self.property_menu(kind, menu, p, cx);
                self.only_here(menu, kind)
            }
            Menu::PageNumbers
            | Menu::Watermark
            | Menu::PrintSize
            | Menu::PrintColor
            | Menu::ParagraphSpacing
            | Menu::HeadingFont
            | Menu::HeadingColor
            | Menu::PaperSides
            | Menu::LineNumberSize
            | Menu::LineNumberInk
            | Menu::LineNumberStep => self.property_menu(kind, menu, p, cx),
            Menu::Language => {
                let book = self.book.as_ref().and_then(WeakEntity::upgrade);
                let of_book = book.map(|view| {
                    let (of, language) = view.read(cx).language(window, cx);
                    (view, of, language)
                });
                let current = match &of_book {
                    Some((_, _, language)) => *language,
                    None => self.look.language,
                };
                let state = self.clone();
                let item = move |menu: PopupMenu, label, language: Option<Language>| {
                    let item = PopupMenuItem::new(label);
                    let is_now = current == Some(language);
                    let Some((view, of, _)) = of_book.clone() else {
                        return state.look_item(menu, item, is_now, LookChange::Language(language));
                    };
                    menu.item(item.checked(is_now).on_click(move |_, window, cx| {
                        view.update(cx, |view, cx| view.set_language(&of, language, window, cx));
                    }))
                };
                let choice = |menu, language| item(menu, language_label(language), Some(language));
                let menu = item(menu, tr("language-of-folio"), None);
                let known = folio_editor::known_languages(cx);
                let mut offered: Vec<_> =
                    known.iter().filter_map(|tag| Language::read(tag)).collect();
                let own = current.flatten().filter(|own| *own != Language::NONE);
                offered.extend(own.filter(|own| !offered.contains(own)));
                let menu = offered.iter().copied().fold(menu.separator(), choice);
                let menu = choice(menu.separator(), Language::NONE);
                menu.separator()
                    .submenu(tr("language-more"), window, cx, move |menu, _, cx| {
                        let all = folio_editor::checked_languages(cx);
                        let all = all.iter().filter_map(|tag| Language::read(tag));
                        let mut all: Vec<_> = all.map(|of| (language_label(of), of)).collect();
                        all.sort_by(|(a, _), (b, _)| a.cmp(b));
                        all.into_iter().fold(
                            menu.scrollable(true).max_h(metrics::LONG_MENU_MAX_HEIGHT),
                            |menu, (label, language)| item(menu, label, Some(language)),
                        )
                    })
            }
            Menu::Compare => compare_commands().fold(menu, |menu, command| {
                menu.item(self.command_item(command, false, p, cx))
            }),
            Menu::Accept => self.commands(menu, &[AcceptChange, AcceptAllChanges], p, cx),
            Menu::Reject => self.commands(menu, &[RejectChange, RejectAllChanges], p, cx),
            Menu::Show => [
                ToggleMarkup,
                ToggleLineNumbers,
                ToggleSpelling,
                ToggleOccurrences,
            ]
            .into_iter()
            .fold(menu, |menu, command| {
                let item = PopupMenuItem::new(short_label(command))
                    .action(command.action())
                    .checked(self.selected(command))
                    .disabled(self.disabled(command));
                menu.item(ribbon_keys::item(command.name(), item, cx))
            }),
            Menu::Fold => self.commands(
                menu,
                &[Command::Fold, Unfold, FoldAllHeadings, UnfoldAll],
                p,
                cx,
            ),
            Menu::New => self.commands(
                menu,
                &[
                    NewFolio,
                    NewFromTemplate,
                    NewDocument,
                    NewSheet,
                    NewPresentation,
                ],
                p,
                cx,
            ),
            Menu::Open => {
                let menu = self.commands(menu, &[OpenFile, OpenFolder], p, cx);
                let menu = if crate::synckhub::is_installed(cx) {
                    let item = picture_item(COLOR_SYNCKHUB, OpenFromSynckHub.label());
                    let item = item.action(OpenFromSynckHub.action());
                    menu.item(ribbon_keys::item(OpenFromSynckHub.name(), item, cx))
                } else {
                    menu
                };
                self.commands(menu, &[OpenShared], p, cx)
            }
            Menu::Export if self.sheet => self.commands(menu, &[ExportPdf, ExportCsv], p, cx),
            Menu::Export if self.is_slides => self.commands(menu, &[ExportPdf], p, cx),
            Menu::Thing(thing) => self.thing_menu(thing, menu, p, cx),
            Menu::Shapes => {
                let (lines, shapes) = (slides::Drawn::LINES, slides::Drawn::shapes());
                let menu = lines.into_iter().fold(menu, |menu, drawn| {
                    let icon = CommandIcon::new(drawn.icon(), CommandFamily::Neutral, p);
                    let item = icon.in_ribbon(p).item(drawn.label());
                    let document = self.document.clone();
                    menu.item(item.on_click(move |_, window, cx| {
                        if let Some(document) = document.as_ref().and_then(WeakEntity::upgrade) {
                            document.update(cx, |view, cx| view.take_pen(drawn, window, cx));
                        }
                    }))
                });
                let glyphs = shapes.map(|drawn| (drawn.icon(), drawn.label(), false));
                let document = self.document.clone();
                menu.separator()
                    .item(glyph_grid(glyphs.to_vec(), p, move |index, window, cx| {
                        if let Some(document) = document.as_ref().and_then(WeakEntity::upgrade) {
                            let drawn = shapes[index];
                            document.update(cx, |view, cx| view.take_pen(drawn, window, cx));
                        }
                    }))
            }
            Menu::NewTable => {
                let document = self.document.clone();
                tables::size_menu(menu, p, move |rows, columns, window, cx| {
                    if let Some(document) = document.as_ref().and_then(WeakEntity::upgrade) {
                        document.update(cx, |view, cx| {
                            view.insert_new_table(rows, columns, window, cx);
                        });
                    }
                })
            }
            Menu::CellFill => match &self.document {
                Some(view) => {
                    let slides = self.slides.as_ref();
                    let accent = slides.map_or(folio_format::ACCENT, |slides| slides.accent);
                    tables::fill_menu(menu, view, accent, cx)
                }
                None => menu,
            },
            Menu::CellLines => match &self.document {
                Some(view) => {
                    let row = |glyph, label| {
                        let icon = CommandIcon::new(glyph, CommandFamily::Neutral, p);
                        icon.in_ribbon(p).item(label)
                    };
                    tables::lines_menu(menu, view, row, cx)
                }
                None => menu,
            },
            Menu::ColumnWidth => match &self.document {
                Some(view) => tables::width_menu(menu, view, cx),
                None => menu,
            },
            Menu::TableSelect => self.commands(
                menu,
                &[TableSelectRow, TableSelectColumn, TableSelectAll],
                p,
                cx,
            ),
            Menu::NewSlide | Menu::Layout => {
                let document = self.document.clone();
                let accent = self.slides.as_ref().map_or([0; 3], |slides| slides.accent);
                slides::layout_menu(menu, accent, p, move |layout, window, cx| {
                    if let Some(document) = document.as_ref().and_then(WeakEntity::upgrade) {
                        document.update(cx, |view, cx| match kind {
                            Menu::NewSlide => view.new_slide(layout, window, cx),
                            _ => view.lay_slide_out(layout, window, cx),
                        });
                    }
                })
            }
            Menu::Transition => {
                let document = self.document.clone();
                let current = self.slides.as_ref().and_then(|slides| slides.crossing);
                slides::transition_menu(menu, current, move |effect, window, cx| {
                    if let Some(document) = document.as_ref().and_then(WeakEntity::upgrade) {
                        let look = effect.map(MotionLook::new);
                        document.update(cx, |view, cx| view.set_crossing(look, window, cx));
                    }
                })
            }
            Menu::Animation => self.submenus(menu, &Act::ALL.map(Menu::Act), p, window, cx),
            Menu::Act(act) => {
                let document = self.document.clone();
                slides::effect_menu(menu, act, None, move |look, window, cx| {
                    if let Some(document) = document.as_ref().and_then(WeakEntity::upgrade) {
                        document.update(cx, |view, cx| view.animate(act, look, window, cx));
                    }
                })
            }
            Menu::Arrange => {
                let menu = self.commands(menu, &[BringToFront, BringForward], p, cx);
                let menu = self
                    .commands(menu, &[SendBackward, SendToBack], p, cx)
                    .separator();
                let menu = self.submenus(menu, &[Menu::LineUp], p, window, cx);
                let menu = self.commands(menu, &[RotateRight, RotateLeft], p, cx);
                let menu = self
                    .commands(menu, &[FlipAcross, FlipDown], p, cx)
                    .separator();
                let menu = self.commands(menu, &[GroupThings, UngroupThings], p, cx);
                self.commands(menu.separator(), &[BackToLayout], p, cx)
            }
            Menu::LineUp => {
                let menu = self.commands(menu, &LINE_UPS[..3], p, cx).separator();
                let menu = self.commands(menu, &LINE_UPS[3..6], p, cx).separator();
                let menu = self.commands(menu, &LINE_UPS[6..], p, cx).separator();
                let to_slide = self.slides.as_ref().is_some_and(|slides| slides.to_slide);
                menu.item(self.command_item(AlignToSlide, to_slide, p, cx))
            }
            Menu::Design => {
                let kinds = [
                    ThingMenu::Paper,
                    ThingMenu::Font,
                    ThingMenu::TextSize,
                    ThingMenu::Accent,
                ];
                let menu = self.submenus(menu, &kinds.map(Menu::Thing), p, window, cx);
                let menu = ["footer", "stamp"]
                    .into_iter()
                    .fold(menu.separator(), |menu, word| {
                        let custom = Custom::Slides(word);
                        menu.item(self.written_item(custom.title(), custom))
                    });
                let set = |label, name: &'static str, value: Option<&'static str>| {
                    let document = self.document.clone();
                    PopupMenuItem::new(tr(label)).on_click(move |_, window, cx| {
                        if let Some(document) = document.as_ref().and_then(WeakEntity::upgrade) {
                            document.update(cx, |view, cx| {
                                view.set_slides_look(name, value, window, cx);
                            });
                        }
                    })
                };
                let slides = self.slides.as_ref();
                let has_bold_titles = slides.is_none_or(|slides| slides.has_bold_titles);
                let (has_numbers, has_logo) = slides.map_or((true, false), |slides| {
                    (slides.has_numbers, slides.has_logo)
                });
                let value = has_numbers.then_some("no");
                let titles = has_bold_titles.then_some("regular");
                menu.item(set("slides-bold-titles", "titles", titles).checked(has_bold_titles))
                    .item(set("slides-numbers", "numbers", value).checked(has_numbers))
                    .when(has_logo, |menu| {
                        menu.item(set("slides-remove-logo", "logo", None))
                    })
            }
            Menu::Export => self.commands(
                self.commands(menu, &[ExportPdf, ExportWordChanges], p, cx)
                    .separator(),
                &[ReadyToSend, MailMerge],
                p,
                cx,
            ),
        }
    }

    /// What the slide, or what is chosen on it, can have.
    fn thing_menu(&self, thing: ThingMenu, menu: PopupMenu, p: Palette, cx: &App) -> PopupMenu {
        let current = self.slides.as_ref().and_then(|slides| slides.value(thing));
        let choices = slides::choices(thing);
        let is_own = current
            .is_some_and(|current| choices.iter().all(|choice| choice.value != Some(current)));
        let own = current.filter(|_| is_own).map(str::to_owned);
        if thing == ThingMenu::Shape {
            let values: Vec<_> = choices.iter().map(|choice| choice.value).collect();
            let glyphs = choices.into_iter().map(|choice| {
                let is_chosen = choice.value == current;
                (choice.icon.unwrap_or_default(), choice.label, is_chosen)
            });
            let document = self.document.clone();
            return menu.item(glyph_grid(glyphs.collect(), p, move |index, window, cx| {
                if let Some(document) = document.as_ref().and_then(WeakEntity::upgrade) {
                    document.update(cx, |view, cx| {
                        view.choose_in_menu(thing, values[index], window, cx);
                    });
                }
            }));
        }
        let menu = choices.into_iter().fold(menu, |menu, choice| {
            let has_color = matches!(thing, ThingMenu::Fill | ThingMenu::Border);
            let accent = self.slides.as_ref().map_or([0; 3], |slides| slides.accent);
            let color = choice.value.filter(|_| has_color).and_then(|value| {
                let [r, g, b] = TextColor::read(value)?.with(accent);
                Some(rgb(u32::from_be_bytes([0, r, g, b])).into())
            });
            let item = match (choice.swatch.or(color), choice.icon) {
                (Some(swatch), _) => color_item(choice.label, swatch, cx),
                (None, Some(icon)) => {
                    let icon = CommandIcon::new(icon, CommandFamily::Neutral, p);
                    icon.in_ribbon(p).item(choice.label)
                }
                (None, None) => PopupMenuItem::new(choice.label),
            };
            let document = self.document.clone();
            let is_chosen = choice.value == current;
            menu.item(item.checked(is_chosen).on_click(move |_, window, cx| {
                if let Some(document) = document.as_ref().and_then(WeakEntity::upgrade) {
                    document.update(cx, |view, cx| {
                        view.choose_in_menu(thing, choice.value, window, cx);
                    });
                }
            }))
        });
        let menu = match own {
            Some(own) => menu.item(PopupMenuItem::new(own).checked(true)),
            None => menu,
        };
        match thing {
            ThingMenu::Accent => self.custom_item(menu, Custom::Slides("accent")),
            ThingMenu::Thickness => self.custom_item(menu, Custom::Thickness),
            ThingMenu::Fill | ThingMenu::Border => {
                let paint = match thing {
                    ThingMenu::Fill => slides::Paint::Fill,
                    _ => slides::Paint::Line,
                };
                let document = self.document.clone();
                let any = PopupMenuItem::new(tr("slides-any-color"));
                let screen = document.clone();
                let screen = shell::screen_color::item(move |color, window, cx| {
                    if let Some(document) = screen.as_ref().and_then(WeakEntity::upgrade) {
                        document.update(cx, |view, cx| {
                            view.paint(paint, Some(color), false, window, cx);
                        });
                    }
                });
                menu.separator()
                    .item(screen)
                    .item(any.on_click(move |_, window, cx| {
                        if let Some(document) = document.as_ref().and_then(WeakEntity::upgrade) {
                            document.update(cx, |view, cx| {
                                view.show_format(Some(paint), window, cx);
                            });
                        }
                    }))
            }
            _ => menu,
        }
    }

    /// The values of a setting of the user's, which holds in every document.
    fn setting_menu<T: Copy + PartialEq + 'static>(
        &self,
        menu: PopupMenu,
        choices: &[T],
        label: fn(T) -> SharedString,
        setting: fn(&mut Settings) -> &mut T,
    ) -> PopupMenu {
        let current = *setting(&mut self.settings.clone());
        let custom = (!choices.contains(&current)).then_some(current);
        choices
            .iter()
            .copied()
            .chain(custom)
            .fold(menu, |menu, value| {
                let workspace = self.workspace.clone();
                menu.item(
                    PopupMenuItem::new(label(value))
                        .checked(value == current)
                        .on_click(move |_, window, cx| {
                            let _ = workspace.update(cx, |workspace, cx| {
                                workspace.change_settings(
                                    |settings| *setting(settings) = value,
                                    window,
                                    cx,
                                );
                            });
                        }),
                )
            })
    }

    /// Gives the selected text a look.
    fn look_item(
        &self,
        menu: PopupMenu,
        item: PopupMenuItem,
        checked: bool,
        change: LookChange,
    ) -> PopupMenu {
        let document = self.document.clone();
        menu.item(item.checked(checked).on_click(move |_, window, cx| {
            if let Some(document) = document.as_ref().and_then(WeakEntity::upgrade) {
                document.update(cx, |view, cx| view.set_look(change, window, cx));
            }
        }))
    }

    /// Lets the user write a value that is not in the menu.
    fn custom_item(&self, menu: PopupMenu, custom: Custom) -> PopupMenu {
        menu.separator()
            .item(self.written_item(tr("custom-value"), custom))
    }

    fn written_item(&self, label: SharedString, custom: Custom) -> PopupMenuItem {
        let workspace = self.workspace.clone();
        PopupMenuItem::new(label).on_click(move |_, window, cx| {
            let _ = workspace.update(cx, |workspace, cx| {
                workspace.open_custom(custom, window, cx);
            });
        })
    }

    /// Whether the paper or the margins are those of this document alone.
    fn only_here(&self, menu: PopupMenu, kind: Menu) -> PopupMenu {
        let (is_own, set): (_, fn(&mut OwnPages, &Fields)) = match kind {
            Menu::Paper => (self.own_pages.paper.is_some(), |own, fields| {
                own.paper = own.paper.xor(Some(fields.paper().unwrap_or_default()));
            }),
            _ => (self.own_pages.margins.is_some(), |own, fields| {
                own.margins = own.margins.xor(Some(fields.margins().unwrap_or_default()));
            }),
        };
        if self.one_of_several.is_none() && !is_own {
            return menu;
        }
        let workspace = self.workspace.clone();
        let fields = self.fields.clone().unwrap_or_default();
        menu.separator().item(
            PopupMenuItem::new(tr("page-only-here"))
                .checked(is_own)
                .on_click(move |_, window, cx| {
                    let _ = workspace.update(cx, |workspace, cx| {
                        workspace.change_own_pages(|own| set(own, &fields), window, cx);
                    });
                }),
        )
    }

    /// What only the pages of this document have, unlike the rest of the page
    /// setup, which is the whole folio's.
    fn pages_menu<T: Copy + PartialEq + 'static>(
        &self,
        menu: PopupMenu,
        choices: &[T],
        current: T,
        label: fn(T) -> SharedString,
        keys: &[&str],
        set: fn(&mut FolioDocument, T),
        cx: &App,
    ) -> PopupMenu {
        let menu = match &self.one_of_several {
            Some(name) => {
                let mut args = FluentArgs::new();
                args.set("name", name.to_string());
                menu.label(tr_args("page-orientation-of", &args))
            }
            None => menu,
        };
        choices
            .iter()
            .zip(keys)
            .fold(menu, |menu, (&choice, keys)| {
                let workspace = self.workspace.clone();
                let document = self.document.clone();
                let item = PopupMenuItem::new(label(choice))
                    .checked(current == choice)
                    .on_click(move |_, window, cx| {
                        let Some(document) = document.as_ref().and_then(WeakEntity::upgrade) else {
                            return;
                        };
                        let view = document.read(cx);
                        let Some((root, file)) = view.folio_path().zip(view.document_file()) else {
                            return;
                        };
                        let _ = workspace.update(cx, |workspace, cx| {
                            let change = |doc: &mut FolioDocument| set(doc, choice);
                            workspace.set_document_pages(&root, &file, change, window, cx);
                        });
                    });
                menu.item(ribbon_keys::own_item(keys, item, cx))
            })
    }

    fn property_menu(&self, kind: Menu, menu: PopupMenu, p: Palette, cx: &App) -> PopupMenu {
        let property = kind.property().expect("a page setup field");
        let current = self.value(&property);
        let field = property.field;
        let own = property.choices.iter().all(|(value, _)| *value != current);
        let menu = property
            .choices
            .into_iter()
            .fold(menu, |menu, (value, label)| {
                let workspace = self.workspace.clone();
                let document = self.document.clone();
                let item = if matches!(kind, Menu::PrintColor | Menu::HeadingColor) {
                    let color = TextColor::read(&value);
                    let swatch = color.map_or(p.ink, |color| swatch_color(color, p));
                    color_item(tr(label), swatch, cx)
                } else {
                    PopupMenuItem::new(tr(label))
                };
                let is_current = value == current;
                let set = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    let document = document.as_ref().and_then(WeakEntity::upgrade);
                    let _ = workspace.update(cx, |workspace, cx| {
                        if document.is_some() && workspace.tabs.active() == document.as_ref() {
                            workspace.set_page_setup(field, &value, window, cx);
                        }
                    });
                };
                menu.item(item.checked(is_current).on_click(set))
            });
        let menu = if own {
            menu.item(PopupMenuItem::new(current).checked(true))
        } else {
            menu
        };
        // A size is written in its box.
        if kind == Menu::PrintSize || properties::written_hint(field).is_none() {
            menu
        } else {
            self.custom_item(menu, Custom::Page(field))
        }
    }

    fn overflow_menu(
        &self,
        groups: &[&[Control]],
        menu: PopupMenu,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        groups.iter().fold(
            menu.action_context(self.focus.clone())
                .check_side(Side::Right),
            |menu, group| {
                group
                    .iter()
                    .fold(menu.separator(), |menu, control| match *control {
                        Run(command) => menu.item(
                            self.command_item(command, self.selected(command), p, cx)
                                .when(command.glyph().is_none(), |item| {
                                    item.icon(menu_icon_slot(gpui_kit::component::Icon::empty()))
                                }),
                        ),
                        Dropdown(kind) => {
                            let state = self.clone();
                            let icon =
                                kind.icon(self, p)
                                    .map(CommandIcon::menu)
                                    .unwrap_or_else(|| {
                                        menu_icon_slot(gpui_kit::component::Icon::empty())
                                    });
                            menu.submenu_with_icon(
                                Some(icon),
                                ribbon_keys::menu_label(kind.key(), self.with_current(kind), cx),
                                window,
                                cx,
                                move |menu, window, cx| state.menu(kind, menu, p, window, cx),
                            )
                        }
                        Control::FieldSearch => {
                            let search = self.field_search.clone().unwrap();
                            menu.item(
                                PopupMenuItem::element(move |_, cx| field_search(&search, p, cx))
                                    .disabled(true),
                            )
                        }
                    })
            },
        )
    }
}

/// The sizes to choose from for selected text. The box takes any other.
const LOOK_SIZES: [f32; 14] = [
    8., 9., 10., 11., 12., 14., 16., 18., 20., 24., 28., 36., 48., 72.,
];

fn color_label(color: TextColor) -> SharedString {
    match color {
        TextColor::Black => tr("color-automatic"),
        TextColor::Grey => tr("color-grey"),
        TextColor::Red => tr("color-red"),
        TextColor::Orange => tr("color-orange"),
        TextColor::Green => tr("color-green"),
        TextColor::Blue => tr("color-blue"),
        TextColor::Purple => tr("color-purple"),
        TextColor::Rgb(_) | TextColor::Accent(_) => color.to_string().into(),
    }
}

/// A colour as the text on the screen shows it.
fn swatch_color(color: TextColor, p: Palette) -> Hsla {
    folio_editor::ink(color, p.dark).unwrap_or(p.ink)
}

fn field_search(search: &Entity<InputState>, p: Palette, cx: &App) -> AnyElement {
    div()
        .w(metrics::FIELD_SEARCH_WIDTH)
        .child(
            Styled::h(input(search, cx), metrics::control_small(cx))
                .id("fields-search")
                .aria_label(tr("fields-search"))
                .prefix(icon(regular::SEARCH, metrics::RIBBON_ICON, p.muted))
                .cleanable(true),
        )
        .into_any_element()
}

/// The tab that a sheet itself fills.
fn of_sheet(tab: Ribbon) -> Option<sheet_view::RibbonTab> {
    match tab {
        Ribbon::Home => Some(sheet_view::RibbonTab::Home),
        Ribbon::Insert => Some(sheet_view::RibbonTab::Insert),
        Ribbon::Format => Some(sheet_view::RibbonTab::Format),
        Ribbon::Formulas => Some(sheet_view::RibbonTab::Formulas),
        Ribbon::Data => Some(sheet_view::RibbonTab::Data),
        Ribbon::Review => Some(sheet_view::RibbonTab::Review),
        Ribbon::View => Some(sheet_view::RibbonTab::View),
        Ribbon::Table => Some(sheet_view::RibbonTab::Table),
        Ribbon::Report => Some(sheet_view::RibbonTab::Report),
        Ribbon::Chart => Some(sheet_view::RibbonTab::Chart),
        Ribbon::Shape => Some(sheet_view::RibbonTab::Shape),
        _ => None,
    }
}

impl Workspace {
    fn slides_state(&self, id: EntityId, cx: &App) -> Option<SlidesState> {
        self.tabs.get(id)?.read(cx).slides_state()
    }

    fn active_ribbon(&self, cx: &App) -> Ribbon {
        if self.tabs.showing_unavailable() {
            Ribbon::File
        } else if self.tabs.showing_auxiliary() {
            self.auxiliary_ribbon
        } else {
            // A sheet and a document do not have the same tabs.
            let tabs = self.ribbon_tabs(cx);
            let is_there = |ribbon: &Ribbon| tabs.iter().any(|(tab, _)| tab == ribbon);
            let kept = [self.ribbon, self.ribbon_before].into_iter().find(is_there);
            kept.unwrap_or(Ribbon::Home)
        }
    }

    pub(crate) fn ribbon_tabs(&self, cx: &App) -> Vec<(Ribbon, Command)> {
        let (tabs, own) = match self.tabs.active_tab() {
            Some(TabId::Fields(_)) => (FIELDS_TABS, None),
            Some(TabId::Image(..)) => (IMAGE_TABS, None),
            Some(TabId::Properties(_)) => (&[FILE_TAB][..], None),
            Some(TabId::Sheet(..)) => {
                let view = self.active_view().map(|view| view.read(cx));
                let own = match view.and_then(|view| view.context_tab()) {
                    Some(sheet_view::RibbonTab::Table) => Some(TABLE_TAB),
                    Some(sheet_view::RibbonTab::Report) => Some(REPORT_TAB),
                    Some(sheet_view::RibbonTab::Chart) => Some(CHART_TAB),
                    Some(sheet_view::RibbonTab::Shape) => Some(SHAPE_TAB),
                    _ => None,
                };
                (SHEET_TABS, own)
            }
            Some(TabId::Document(id)) if self.tabs.is_unavailable(id) => (&[FILE_TAB][..], None),
            Some(TabId::Document(id)) if let Some(slides) = self.slides_state(id, cx) => {
                let own = match (slides.has_cell, slides.has_thing) {
                    (true, _) => Some(TABLE_TAB),
                    (_, true) => Some(SHAPE_TAB),
                    _ => None,
                };
                (SLIDES_TABS, own)
            }
            Some(TabId::Document(_)) | None => (TABS, self.is_in_table(cx).then_some(TABLE_TAB)),
        };
        tabs.iter().copied().chain(own).collect()
    }

    /// The tab of a shape or a chart opens again with the next one, unless one goes to another tab
    /// while it is there.
    pub(crate) fn open_ribbon(&mut self, tab: Ribbon, cx: &mut Context<Self>) {
        let before = self.active_ribbon(cx);
        let is_of_thing = |tab| [Ribbon::Shape, Ribbon::Chart].contains(&tab);
        if is_of_thing(tab) && !is_of_thing(before) {
            self.ribbon_before = before;
        }
        self.ribbon = tab;
        cx.notify();
    }

    pub(crate) fn select_ribbon(
        &mut self,
        command: Command,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(&(tab, _)) = self
            .ribbon_tabs(cx)
            .iter()
            .find(|&&(_, item)| item == command)
        else {
            return;
        };
        if self.tabs.showing_auxiliary() {
            self.auxiliary_ribbon = tab;
        } else {
            self.open_ribbon(tab, cx);
        }
        if cx.global::<Settings>().ribbon_collapsed && !ribbon_keys::is_on(window, cx) {
            self.change_settings(|settings| settings.ribbon_collapsed = false, window, cx);
        }
    }

    /// The size now shows until another is written over it.
    fn edit_size(
        &mut self,
        kind: Menu,
        now: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = self.tabs.active().cloned() else {
            return;
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(now));
        let subscription =
            cx.subscribe_in(
                &input,
                window,
                |workspace, _, event, window, cx| match event {
                    InputEvent::PressEnter { .. } => {
                        workspace.commit_size(window, cx);
                        workspace.focus_document(window, cx);
                    }
                    InputEvent::Blur => workspace.commit_size(window, cx),
                    _ => {}
                },
            );
        input.focus_handle(cx).focus(window, cx);
        self.size_box = Some(SizeBox {
            kind,
            document,
            input,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn commit_size(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.size_box.take() else {
            return;
        };
        if let Some(size) = written_size(&draft.input.read(cx).value()) {
            draft.document.update(cx, |document, cx| match draft.kind {
                Menu::Size => {
                    document.set_look(LookChange::Size(TextSize::read(&size)), window, cx);
                }
                _ => {
                    document.commit_field("font_size", &size, cx);
                }
            });
        }
        cx.notify();
    }

    fn cancel_size(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.size_box = None;
        self.focus_document(window, cx);
        cx.notify();
    }

    pub(crate) fn formatting_controls(&self, p: Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut state = RibbonState::new(self, Ribbon::Home, cx);
        state.short = true;
        state.beside_selection(SELECTION, p, cx)
    }

    /// What can be done with the number the pointer picked, and its editor.
    pub(crate) fn number_controls(
        &self,
        p: Palette,
        cx: &Context<Self>,
    ) -> Option<(Entity<folio_editor::Editor>, Vec<AnyElement>)> {
        let document = self.tabs.active()?.read(cx);
        let editor = document.editor.clone();
        editor.read(cx).picked_number()?;
        let mut state = RibbonState::new(self, Ribbon::Home, cx);
        state.short = true;
        state.stuck = document.stuck_moves(cx);
        let groups = if state.headings_numbered.is_some() {
            HEADING_NUMBER
        } else {
            ITEM_NUMBER
        };
        let mut controls = state.beside_selection(groups, p, cx);
        controls.push(shell::interaction::toolbar_divider(p).into_any_element());
        let target = editor.clone();
        controls.push(
            shell::interaction::selection_icon(
                "remove-number",
                shell::icons::regular::DELETE,
                tr("remove-number"),
                p,
                cx,
            )
            .size(metrics::control_small(cx))
            .on_click(move |_, window, cx| {
                target.update(cx, |editor, cx| {
                    editor.remove_picked_number(window, cx);
                    editor.focus_handle(cx).focus(window, cx);
                });
            })
            .into_any_element(),
        );
        Some((editor, controls))
    }

    /// What is at the ends of the ribbon, or of the row that is there without one.
    pub(crate) fn ribbon_ends(&self, has_ribbon: bool, p: Palette, cx: &Context<Self>) -> Ends {
        let collapsed = cx.global::<Settings>().ribbon_collapsed;
        let glyph = match collapsed {
            true => regular::CHEVRON_DOWN,
            false => regular::CHEVRON_UP,
        };
        let fold = has_ribbon.then(|| {
            end_button(command_control(ToggleRibbon, p, cx), glyph, p, cx).toggled(!collapsed)
        });
        let agent = self.panel_control(Panel::Agent, "ribbon-agent", p, cx);
        let is_open = self.panel_visible(Panel::Agent, cx);
        let agent = end_button(agent, Panel::Agent.glyph(), p, cx)
            .selected(is_open)
            .when(is_open, |button| button.bg(p.rail_active));
        let end = |side, first: Option<Button>| {
            let buttons = first.into_iter().chain([side_toggle(side, p, cx)]);
            Some(ribbon_end(side, buttons, collapsed || !has_ribbon, p))
        };
        Ends {
            left: end(SidebarSide::Left, Some(agent)),
            right: end(SidebarSide::Right, fold),
        }
    }

    /// The letters that Alt shows in the ribbon now.
    pub(crate) fn ribbon_keys(&self, cx: &Context<Self>) -> Vec<RibbonKey> {
        let mut all = Vec::new();
        if self.tabs.active_tab().is_none() && self.ribbon != Ribbon::File {
            return all;
        }
        for (tab, command) in self.ribbon_tabs(cx) {
            let action: Rc<dyn Action> = command.action().into();
            all.push(RibbonKey {
                keys: keys::of_tab(tab).into(),
                id: action.name(),
                does: Some(Does::Tab(Some(action))),
            });
            if let Some((own, view)) = of_sheet(tab).zip(self.active_view()) {
                all.extend(sheet_view::keys(view, Some(own), keys::of_tab(tab), cx));
            }
            self.add_keys(Some(tab), &mut all, cx);
        }
        if self.tabs.showing_auxiliary() || self.tabs.showing_unavailable() {
            return all;
        }
        let pages = keys::of_tab(Ribbon::Output);
        all.push(RibbonKey {
            keys: pages.into(),
            id: "output",
            does: Some(Does::Tab(None)),
        });
        if let Some(view) = self.active_view() {
            all.extend(sheet_view::keys(view, None, pages, cx));
        }
        self.add_keys(Some(Ribbon::Output), &mut all, cx);
        self.add_keys(None, &mut all, cx);
        all
    }

    fn front(&self, cx: &App) -> Front {
        let is_slides = |id| self.slides_state(id, cx).is_some();
        match self.tabs.active_tab() {
            Some(TabId::Sheet(..)) => Front::Sheet,
            Some(TabId::Document(id)) if is_slides(id) => Front::Slides,
            _ => Front::Document,
        }
    }

    /// The letters of a tab, or those of no tab.
    fn keys_of(&self, tab: Option<Ribbon>, cx: &App) -> Vec<(String, Control)> {
        let front = self.front(cx);
        let Some(tab) = tab else {
            return keys::of_none(front);
        };
        let mut all = keys::of(front, tab);
        if (front, tab) == (Front::Document, Ribbon::Home) {
            // The user can put in Home what has its letters in another tab.
            let home = cx.global::<Settings>().home_controls.0.iter();
            let own: Vec<_> = home
                .filter(|control| all.iter().all(|(_, usual)| usual != *control))
                .enumerate()
                .filter_map(|(index, &control)| Some((keys::of_own(index)?, control)))
                .collect();
            all.extend(own);
        }
        all
    }

    fn add_keys(&self, tab: Option<Ribbon>, all: &mut Vec<RibbonKey>, cx: &Context<Self>) {
        let state = RibbonState::new(self, tab.unwrap_or(Ribbon::Format), cx);
        let keys = self.keys_of(tab, cx);
        all.extend(keys.into_iter().map(|(keys, control)| {
            let does = match control {
                Run(command) => Some(Does::action(command.action())),
                Dropdown(menu) => (!menu.disabled(&state)).then_some(Does::Menu),
                Control::FieldSearch => state.field_search.clone().map(|search| {
                    Does::Run(Rc::new(move |window, cx| {
                        search.focus_handle(cx).focus(window, cx);
                    }))
                }),
            };
            let (keys, id) = (keys.into(), control.id());
            RibbonKey { keys, id, does }
        }));
    }

    /// What the letters open in the ribbon.
    fn key_menus(&self, p: Palette, cx: &Context<Self>) -> ribbon_keys::MenuOf {
        let workspace = cx.weak_entity();
        Rc::new(move |typed, menu, window, cx| {
            let Some(this) = workspace.upgrade() else {
                return menu;
            };
            let is_in = |tab: &Ribbon| typed.starts_with(keys::of_tab(*tab));
            let tabs = this
                .read(cx)
                .ribbon_tabs(cx)
                .into_iter()
                .map(|(tab, _)| tab);
            let tab = tabs.chain([Ribbon::Output]).find(is_in);
            let view = this.read(cx).active_view().cloned();
            if let Some((tab, view)) = tab.zip(view)
                && let Some(of_sheet) = of_sheet(tab)
            {
                let own = &typed[keys::of_tab(tab).len()..];
                if sheet_view::all_keys(of_sheet).any(|(keys, _)| keys == own) {
                    return sheet_view::key_menu(&view, of_sheet, own, menu, p, window, cx);
                }
            }
            let found = this.update(cx, |this, cx| {
                let keys = this.keys_of(tab, cx);
                let (_, control) = keys.into_iter().find(|(keys, _)| keys == typed)?;
                let tab = tab.unwrap_or(Ribbon::Format);
                Some((control, RibbonState::new(this, tab, cx)))
            });
            match found {
                Some((Dropdown(kind), state)) => state.menu(kind, menu, p, window, cx),
                _ => menu,
            }
        })
    }

    pub(crate) fn ribbon(&self, p: Palette, window: &Window, cx: &Context<Self>) -> AnyElement {
        let collapsed = cx.global::<Settings>().ribbon_collapsed;
        let names = self.ribbon_tabs(cx);
        let workspace = cx.weak_entity();
        let mut ends = self.ribbon_ends(true, p, cx);
        // Else it is over the output, which is at the edge.
        let place = self.output_in_front(cx).and_then(|(_, place)| place);
        ends.right.take_if(|_| place == Some(Place::Beside));
        RibbonFrame {
            tabs: names
                .iter()
                .map(|&(tab, command)| RibbonTab {
                    id: tab as usize,
                    label: command.label(),
                    action: command.action(),
                    is_passing: [TABLE_TAB, REPORT_TAB, CHART_TAB, SHAPE_TAB]
                        .iter()
                        .any(|&(own, _)| own == tab),
                })
                .collect(),
            active: self.active_ribbon(cx) as usize,
            hovered: self.ribbon_hover.map(|tab| tab as usize),
            tabs_fit: self.ribbon_tabs_fit.clone(),
            on_hover: std::rc::Rc::new(move |id, hovering, _, cx| {
                let Some(&(tab, _)) = names.iter().find(|(tab, _)| *tab as usize == id) else {
                    return;
                };
                workspace
                    .update(cx, |workspace, cx| {
                        let next = if hovering {
                            Some(tab)
                        } else if workspace.ribbon_hover == Some(tab) {
                            None
                        } else {
                            workspace.ribbon_hover
                        };
                        if next != workspace.ribbon_hover {
                            workspace.ribbon_hover = next;
                            cx.notify();
                        }
                    })
                    .ok();
            }),
            color: p.accent_ink,
            controls: self.page_controls(p, cx),
            ends,
            row: (!collapsed || ribbon_keys::is_on(window, cx))
                .then(|| self.ribbon_row(self.active_ribbon(cx), p, cx)),
        }
        .render(p, cx)
    }

    fn ribbon_row(&self, tab: Ribbon, p: Palette, cx: &Context<Self>) -> RibbonRow {
        if let Some((tab, view)) = of_sheet(tab).zip(self.active_view()) {
            let mut row = sheet_view::ribbon(view, tab, p, cx);
            // Its tools are measured apart from those of a document.
            row.id += SHEET_ROWS;
            row.menu = Some(self.key_menus(p, cx));
            let more = match tab {
                sheet_view::RibbonTab::Insert => SHEET_INSERT,
                sheet_view::RibbonTab::Review => SHEET_REVIEW,
                sheet_view::RibbonTab::View => SHEET_VIEW,
                _ => return row,
            };
            self.add_to_sheet(&mut row, more, p, cx);
            return row;
        }
        let state = Rc::new(RibbonState::new(self, tab, cx));
        let mut short = RibbonState::clone(&state);
        short.short = true;
        let groups: ControlGroups = Box::new({
            let state = state.clone();
            move |is_short, cx| {
                let state = if is_short { &short } else { &*state };
                state
                    .groups()
                    .into_iter()
                    .map(|group| {
                        group
                            .iter()
                            .map(|&control| state.control(control, p, cx))
                            .collect()
                    })
                    .collect()
            }
        });
        RibbonRow {
            id: state.tab as usize
                + if state.slides.is_some() {
                    SLIDES_ROWS
                } else {
                    0
                },
            groups,
            ids: (state.groups().into_iter())
                .map(|group| group.iter().map(|control| control.id()).collect())
                .collect(),
            // Beside the text, the ribbon of that shows them.
            menu: (tab != Ribbon::Output || self.output_fills(cx)).then(|| self.key_menus(p, cx)),
            overflow_menu: Rc::new(move |shown, menu, window, cx| {
                state.overflow_menu(&after(&state.groups(), shown), menu, p, window, cx)
            }),
            palette: p,
        }
    }

    /// What the window has for a sheet comes after what the sheet itself has under View.
    fn add_to_sheet(
        &self,
        row: &mut RibbonRow,
        more: &'static [&'static [Control]],
        p: Palette,
        cx: &Context<Self>,
    ) {
        let state = Rc::new(RibbonState::new(self, self.active_ribbon(cx), cx));
        let mut short = RibbonState::clone(&state);
        short.short = true;
        let count = row.ids.iter().map(Vec::len).sum::<usize>();
        let ids = more.iter();
        let ids = ids.map(|group| group.iter().map(|control| control.id()).collect());
        row.ids.extend(ids);
        let long = state.clone();
        let own = std::mem::replace(&mut row.groups, Box::new(|_, _| Vec::new()));
        row.groups = Box::new(move |is_short, cx| {
            let state = if is_short { &short } else { &*long };
            let mut groups = own(is_short, cx);
            groups.extend(more.iter().map(|group| {
                let controls = group.iter();
                let controls = controls.map(|control| state.control(*control, p, cx));
                controls.collect::<Vec<_>>()
            }));
            groups
        });
        let own = row.overflow_menu.clone();
        row.overflow_menu = Rc::new(move |shown, menu, window, cx| {
            let mut menu = own(shown, menu, window, cx);
            if shown < count {
                menu = menu.separator();
            }
            let more = after(more, shown.saturating_sub(count));
            state.overflow_menu(&more, menu, p, window, cx)
        });
    }

    /// The card above the printed pages: where the reader is, and how the
    /// document comes out.
    pub(crate) fn output_header(&self, p: Palette, cx: &Context<Self>) -> AnyElement {
        let fills = self.output_fills(cx);
        let has_sheet = self.active_book().is_some();
        let position = self
            .output_in_front(cx)
            .and_then(|(output, _)| output.ready_page())
            .map(|(page, count)| {
                let mut args = FluentArgs::new();
                args.set("page", page + 1);
                args.set("count", count);
                tr_args("page-position", &args)
            });
        let settings = cx.global::<Settings>();
        let toggle = |command: Command, glyph, on: bool| {
            command_control(command, p, cx)
                .size(metrics::control_small(cx))
                .p(Pixels::ZERO)
                .flex_shrink_0()
                .toggled(on)
                .selected(on)
                .when(on, |button| button.bg(p.selection))
                .child(icon(
                    glyph,
                    metrics::RIBBON_ICON,
                    if on { p.accent_ink } else { p.ink },
                ))
        };
        let top = div()
            .size_full()
            .flex()
            .items_center()
            .gap(metrics::S4)
            .overflow_hidden()
            .child(
                div()
                    .px(metrics::CONTROL_PAD)
                    .min_w(Pixels::ZERO)
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .relative()
                    .child(tr("output"))
                    .child(ribbon_keys::OfTab("output")),
            )
            .child(
                div()
                    .id("output-position")
                    .test_support()
                    .flex_1()
                    .min_w(Pixels::ZERO)
                    .truncate()
                    .text_size(metrics::text_small(cx))
                    .text_color(p.muted)
                    .children(position),
            )
            // The pages of a sheet do not know their cells.
            .when(!fills && !has_sheet, |top| {
                top.child(toggle(
                    ScrollTogether,
                    regular::LINK,
                    settings.output.linked,
                ))
            })
            .child(toggle(ExpandOutput, regular::EXPAND, fills))
            // Beside the text, the ribbon of that has them.
            .when(fills, |top| {
                let controls = self.page_controls(p, cx);
                top.child(page_controls(controls, cx).flex_shrink_0())
            });
        let row = (!settings.ribbon_collapsed).then(|| self.ribbon_row(Ribbon::Output, p, cx));
        let mut ends = self.ribbon_ends(true, p, cx);
        ends.left.take_if(|_| !fills);
        let ids = ("output-header", "output-tools");
        header(ids, tr("output"), ends, top, row).into_any_element()
    }
}
fn cover_label(cover: Option<Cover>) -> SharedString {
    tr(match cover {
        None => key("cover-no"),
        Some(Cover::Top) => key("cover-top"),
        Some(Cover::Middle) => key("cover-middle"),
        Some(Cover::Bottom) => key("cover-bottom"),
    })
}

fn orientation_label(landscape: bool) -> SharedString {
    if landscape {
        tr("page-landscape")
    } else {
        tr("page-portrait")
    }
}

fn columns_label(columns: Columns) -> SharedString {
    tr(match columns {
        Columns::One => "columns-one",
        Columns::Two => "columns-two",
        Columns::Three => "columns-three",
    })
}

fn notes_label(notes: NotePlace) -> SharedString {
    tr(match notes {
        NotePlace::Page => "notes-page",
        NotePlace::End => "notes-end",
    })
}

/// Pictures beside one another in a menu, of which a click takes one.
///
/// The keys take the whole grid as one item, and then its first picture.
fn glyph_grid(
    glyphs: Vec<(&'static str, SharedString, bool)>,
    p: Palette,
    choose: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> PopupMenuItem {
    const ACROSS: u8 = 6;
    let pressed = Rc::new(std::cell::Cell::new(0));
    let taken = pressed.clone();
    let choose: Rc<dyn Fn(usize, &mut Window, &mut App)> = Rc::new(choose);
    let chosen = choose.clone();
    PopupMenuItem::element(move |_, cx| {
        let marked = ribbon_keys::grid(ACROSS.into(), glyphs.len(), chosen.clone(), cx);
        let side = metrics::control(cx);
        let glyphs = glyphs.iter().enumerate();
        let glyphs = glyphs.map(|(index, (glyph, label, is_chosen))| {
            let (pressed, label) = (pressed.clone(), label.clone());
            div()
                .id(("glyph", index))
                .role(Role::Button)
                .aria_label(label.clone())
                .size(side)
                .flex()
                .items_center()
                .justify_center()
                .rounded(metrics::RADIUS)
                .when(marked.map_or(*is_chosen, |at| at == index), |glyph| {
                    glyph.bg(p.selection)
                })
                .hover(|glyph| glyph.bg(p.hover))
                .tooltip(move |window, cx| tooltip(label.clone(), cx).build(window, cx))
                .on_mouse_down(MouseButton::Left, move |_, _, _| pressed.set(index))
                .child(
                    CommandIcon::new(glyph, CommandFamily::Neutral, p)
                        .in_ribbon(p)
                        .render(cx),
                )
        });
        shell::widgets::menu_grid(cx).child(
            div()
                .w(side * f32::from(ACROSS))
                .flex()
                .flex_wrap()
                .children(glyphs),
        )
    })
    .on_click(move |_, window, cx| choose(taken.take(), window, cx))
}

fn language_label(language: Language) -> SharedString {
    match language.tag() {
        Some(tag) => crate::language::name(tag),
        None => tr("language-unchecked"),
    }
}
