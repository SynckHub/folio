//! The commands of a sheet above the page, by what they are for.
use std::rc::Rc;

use folio_format::Tone;
use gpui_kit::{
    component::{
        Disableable, Selectable,
        button::Button,
        menu::{PopupMenu, PopupMenuItem},
    },
    prelude::*,
    *,
};
use sheet_format::{Attribute, ChartKind};
use shell::{
    icons::regular,
    metrics,
    palette::{CommandFamily, Palette},
    ribbon::{RibbonRow, after, dropdown, tick},
    ribbon_keys::{Does, RibbonKey, item, menu_label, own_item},
    widgets::{CommandIcon, button, color_item, icon},
};

use crate::{
    book_view::{BookView, Pen, ThingList, ThingsNow, thing_items},
    cells::USUAL_POINTS,
    commands::Command,
    formats::Style as NumberStyle,
    l10n::{tr, tr_with},
    ribbon_keys::{self, Key},
    shapes::{shape_icon, shape_name},
    swatches::{COLORS, FILLS, HUES, swatches, toned},
    typed::Habits,
};

/// The tabs that the ribbon has for a sheet, beside the one for files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RibbonTab {
    Home,
    Insert,
    Format,
    Formulas,
    Data,
    Review,
    View,
    /// These are there while one is in such a thing.
    Table,
    Report,
    Chart,
    Shape,
}

impl RibbonTab {
    pub const ALL: [Self; 11] = [
        Self::Home,
        Self::Insert,
        Self::Format,
        Self::Formulas,
        Self::Data,
        Self::Review,
        Self::View,
        Self::Table,
        Self::Report,
        Self::Chart,
        Self::Shape,
    ];

    pub fn label(self) -> SharedString {
        match self {
            Self::Home => tr("home"),
            Self::Insert => tr("insert"),
            Self::Format => tr("format"),
            Self::Formulas => tr("formulas"),
            Self::Data => tr("data"),
            Self::Review => tr("review"),
            Self::View => tr("view"),
            Self::Table => tr("table"),
            Self::Report => tr("report"),
            Self::Chart => tr("chart"),
            Self::Shape => tr("shape"),
        }
    }

    pub(crate) fn groups(self) -> &'static [&'static [Item]] {
        use Choice::*;
        use Item::{Icon, List, Named};
        match self {
            Self::Home => &[
                &[Icon(Command::Undo), Icon(Command::Redo)],
                &[
                    Icon(Command::Cut),
                    Icon(Command::Copy),
                    Icon(Command::Paste),
                    List(PasteWays),
                    Icon(Command::PaintLook),
                ],
                &[
                    List(Font),
                    List(Size),
                    Icon(Command::LargerText),
                    Icon(Command::SmallerText),
                ],
                &[
                    Icon(Command::Bold),
                    Icon(Command::Italic),
                    Icon(Command::Underline),
                    List(Color),
                    List(Fill),
                    List(Border),
                ],
                &[
                    List(Format),
                    Icon(Command::AsPercent),
                    Icon(Command::MoreDecimals),
                    Icon(Command::FewerDecimals),
                ],
                &[List(Align), Icon(Command::Wrap)],
                &[List(Sum), Icon(Command::Filter), Icon(Command::SortUp)],
                &[
                    Icon(Command::Merge),
                    List(Turn),
                    Icon(Command::ConditionalFormatting),
                ],
                &[List(Looks), List(Lines), List(FillWays), List(Clear)],
                &[List(Seek)],
            ],
            Self::Insert => &[
                &[
                    Named(Command::InsertTable),
                    Named(Command::InsertReport),
                    List(Charts),
                    Named(Command::InsertButtons),
                ],
                &[Named(Command::InsertPicture), List(Shapes)],
                &[Named(Command::InsertGrid), Named(Command::InsertText)],
                &[
                    Icon(Command::InsertRowAbove),
                    Icon(Command::InsertRowBelow),
                    Icon(Command::InsertColumnLeft),
                    Icon(Command::InsertColumnRight),
                    Icon(Command::DeleteRows),
                    Icon(Command::DeleteColumns),
                ],
                &[Named(Command::InsertLink), Named(Command::NewComment)],
                &[
                    Named(Command::InsertDate),
                    Named(Command::InsertTime),
                    Named(Command::AsTickBox),
                ],
                &[Named(Command::ShowOnSlide)],
            ],
            Self::Format => &[
                &[
                    List(Font),
                    List(Size),
                    Icon(Command::LargerText),
                    Icon(Command::SmallerText),
                ],
                &[
                    Icon(Command::Bold),
                    Icon(Command::Italic),
                    Icon(Command::Underline),
                    Icon(Command::Strike),
                    List(Color),
                    List(Fill),
                    List(Border),
                ],
                &[
                    List(Format),
                    Icon(Command::AsPercent),
                    Icon(Command::MoreDecimals),
                    Icon(Command::FewerDecimals),
                ],
                &[
                    List(Align),
                    List(Vertical),
                    Icon(Command::Outdent),
                    Icon(Command::Indent),
                    Icon(Command::Wrap),
                    Icon(Command::Merge),
                    List(Turn),
                ],
                &[
                    Icon(Command::PaintLook),
                    Icon(Command::ClearFormatting),
                    List(Looks),
                    Named(Command::ConditionalFormatting),
                ],
                &[List(Width), List(Height)],
            ],
            Self::Formulas => &[
                &[List(Sum), Named(Command::InsertFunction)],
                &[
                    List(Logic),
                    List(Find),
                    List(Dates),
                    List(Text),
                    List(Numbers),
                    List(Finance),
                ],
                &[
                    Named(Command::NameCells),
                    Named(Command::ShowNames),
                    Named(Command::GoTo),
                ],
                &[
                    Icon(Command::TracePrecedents),
                    Icon(Command::TraceDependents),
                    Icon(Command::RemoveArrows),
                    Icon(Command::Trace),
                ],
                &[
                    Named(Command::ShowFormulas),
                    Named(Command::EvaluateFormula),
                ],
                &[
                    Named(Command::GoalSeek),
                    Named(Command::Vary),
                    Named(Command::MarkLoop),
                ],
            ],
            Self::Data => &[
                &[
                    Icon(Command::SortUp),
                    Icon(Command::SortDown),
                    Named(Command::SortBy),
                ],
                &[Named(Command::Filter), Icon(Command::ClearFilters)],
                &[
                    Named(Command::TableFromCells),
                    Named(Command::SplitText),
                    Named(Command::RemoveDuplicates),
                ],
                &[Named(Command::Choices), Named(Command::Limit), List(Lock)],
                &[Named(Command::Group), Icon(Command::Ungroup)],
                &[
                    Named(Command::FindRows),
                    Named(Command::ColumnQuestion),
                    Named(Command::GetAnswers),
                    Named(Command::NextAnswer),
                ],
                &[Named(Command::AddDocuments)],
            ],
            Self::Review => &[
                &[
                    Named(Command::NewComment),
                    Icon(Command::PreviousComment),
                    Icon(Command::NextComment),
                ],
                &[List(Lock)],
            ],
            Self::View => &[
                &[
                    List(Freeze),
                    Named(Command::SplitView),
                    Named(Command::ToggleLines),
                ],
                &[List(Paper)],
                &[Named(Command::Hide), Named(Command::Unhide)],
                &[Named(Command::FoldAll), Named(Command::UnfoldAll)],
            ],
            Self::Table => &[
                &[
                    Icon(Command::InsertRowAbove),
                    Icon(Command::InsertRowBelow),
                    Icon(Command::InsertColumnLeft),
                    Icon(Command::InsertColumnRight),
                    Icon(Command::DeleteRows),
                    Icon(Command::DeleteColumns),
                ],
                &[List(Total), List(TableLook)],
                &[
                    Named(Command::Filter),
                    Named(Command::SortBy),
                    Named(Command::RemoveDuplicates),
                ],
                &[
                    Named(Command::InsertReport),
                    Named(Command::InsertChart),
                    Named(Command::InsertButtons),
                ],
                &[Named(Command::ColumnQuestion), Named(Command::ShowOnSlide)],
                &[Named(Command::TableToCells)],
            ],
            Self::Report => &[
                &[Named(Command::EditQuestion), List(ReportTotals)],
                &[Named(Command::ShowBehind)],
                &[Named(Command::InsertChart), Named(Command::InsertButtons)],
                &[Named(Command::ShowOnSlide)],
            ],
            Self::Chart => &[
                &[List(OfThing(ThingList::ChartKind))],
                &[
                    Named(Command::ChartTitle),
                    List(OfThing(ThingList::Legend)),
                    Named(Command::ChartNumbers),
                ],
                &[
                    List(OfThing(ThingList::Axes)),
                    List(OfThing(ThingList::Series)),
                ],
                &[Named(Command::ChartCells), Named(Command::TurnChart)],
                &[Named(Command::ShowOnSlide)],
            ],
            Self::Shape => &[
                &[
                    List(OfThing(ThingList::Shape)),
                    List(Fill),
                    List(OfThing(ThingList::Weight)),
                    List(OfThing(ThingList::Pattern)),
                    List(OfThing(ThingList::LineColor)),
                    List(OfThing(ThingList::Heads)),
                ],
                &[
                    Icon(Command::CropPicture),
                    Icon(Command::ResetPictureSize),
                    Named(Command::EditPictureAlt),
                ],
                &[
                    List(LineUp),
                    Named(Command::BringToFront),
                    Named(Command::SendToBack),
                ],
                &[Icon(Command::Duplicate)],
            ],
        }
    }
}

/// How several things line up, and how the room between them is shared.
pub(crate) const LINE_UPS: [&[Command]; 3] = [
    &[
        Command::LineUpLeft,
        Command::LineUpCenter,
        Command::LineUpRight,
    ],
    &[
        Command::LineUpTop,
        Command::LineUpMiddle,
        Command::LineUpBottom,
    ],
    &[Command::SpaceAcross, Command::SpaceDown],
];

#[derive(Clone, Copy)]
pub(crate) enum Item {
    Icon(Command),
    Named(Command),
    List(Choice),
}

impl Item {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Icon(command) | Self::Named(command) => command.name(),
            Self::List(choice) => choice.name().0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Choice {
    PasteWays,
    Font,
    Size,
    Color,
    Fill,
    Border,
    Align,
    Vertical,
    Turn,
    Format,
    /// What is done to whole rows and columns.
    Lines,
    Width,
    Height,
    /// What goes on into the cells beside.
    FillWays,
    Clear,
    /// Ready looks for what a cell is for.
    Looks,
    /// The colours of a whole table.
    TableLook,
    /// Finding, and selecting cells by what they are.
    Seek,
    Freeze,
    /// Which cells cannot be changed.
    Lock,
    /// How things stand to one another.
    LineUp,
    /// How the cells go on paper.
    Paper,
    Sum,
    /// A chart by itself, or on the cells.
    Charts,
    /// What lies on the cells.
    Shapes,
    Logic,
    Find,
    Dates,
    Text,
    Numbers,
    Finance,
    /// What stands under a column of a table.
    Total,
    ReportTotals,
    OfThing(ThingList),
}

/// What can stand under a column of a table.
pub(crate) const TOTALS: [(&str, &str); 6] = [
    ("none", "total-none"),
    ("sum", "total-sum"),
    ("average", "total-average"),
    ("count", "total-count"),
    ("min", "total-min"),
    ("max", "total-max"),
];

impl Choice {
    fn label(self, now: &Now) -> SharedString {
        match self {
            Self::OfThing(list) => now.things.label(list),
            _ => tr(self.name().1),
        }
    }

    /// Its id and what it is called.
    fn name(self) -> (&'static str, &'static str) {
        match self {
            Self::PasteWays => ("paste-menu", "paste-ways"),
            Self::Font => ("font-menu", "font"),
            Self::Size => ("size-menu", "size"),
            Self::Color => ("color-menu", "text-color"),
            Self::Fill => ("fill-menu", "fill-color"),
            Self::Border => ("border-menu", "borders"),
            Self::Align => ("align-menu", "alignment"),
            Self::Vertical => ("vertical-menu", "vertical-alignment"),
            Self::Turn => ("turn-menu", "turn-text"),
            Self::Format => ("format-menu", "number-format"),
            Self::Lines => ("lines-menu", "lines-menu"),
            Self::Width => ("width-menu", "column-width"),
            Self::Height => ("height-menu", "row-height"),
            Self::FillWays => ("fill-ways-menu", "fill-ways"),
            Self::Clear => ("clear-menu", "clear"),
            Self::Looks => ("looks-menu", "ready-looks"),
            Self::TableLook => ("table-look-menu", "table-look"),
            Self::Seek => ("seek-menu", "seek"),
            Self::Freeze => ("freeze-menu", "freeze-menu"),
            Self::Paper => ("paper-menu", "paper-menu"),
            Self::Sum => ("sum-menu", "auto-sum"),
            Self::Charts => ("charts-menu", "chart"),
            Self::Lock => ("lock-menu", "lock"),
            Self::LineUp => ("line-up-menu", "line-up"),
            Self::Shapes => ("shapes-menu", "shapes"),
            Self::Logic => ("logic-menu", "functions-logic"),
            Self::Find => ("find-menu", "functions-find"),
            Self::Dates => ("dates-menu", "functions-dates"),
            Self::Text => ("text-menu", "functions-text"),
            Self::Numbers => ("numbers-menu", "functions-numbers"),
            Self::Finance => ("finance-menu", "functions-money"),
            Self::Total => ("total-menu", "column-total"),
            Self::ReportTotals => ("report-totals-menu", "report-totals"),
            Self::OfThing(list) => list.name(),
        }
    }

    /// The commands of its list, in groups.
    pub(crate) fn commands(self) -> &'static [&'static [Command]] {
        match self {
            Self::PasteWays => Command::PASTES,
            Self::Border => &[
                &[
                    Command::BorderBottom,
                    Command::BorderTop,
                    Command::BorderLeft,
                    Command::BorderRight,
                ],
                &[
                    Command::BorderAll,
                    Command::BorderOutside,
                    Command::BorderThick,
                    Command::BorderTotal,
                ],
                &[Command::BorderNone],
            ],
            Self::Align => &[&[
                Command::AlignLeft,
                Command::AlignCenter,
                Command::AlignRight,
                Command::Justify,
            ]],
            Self::Vertical => &[&[
                Command::AlignTop,
                Command::AlignMiddle,
                Command::AlignBottom,
            ]],
            Self::Turn => &[
                &[
                    Command::TurnUp,
                    Command::TurnDown,
                    Command::SlantUp,
                    Command::SlantDown,
                    Command::TurnOther,
                ],
                &[Command::TurnNone],
            ],
            Self::Format => &[
                &[
                    Command::AsGeneral,
                    Command::AsNumber,
                    Command::AsWhole,
                    Command::AsMoney,
                    Command::AsAccounting,
                    Command::AsPercent,
                    Command::AsMultiple,
                ],
                &[
                    Command::AsDate,
                    Command::AsLongDate,
                    Command::AsTime,
                    Command::AsText,
                ],
                &[Command::AsYesNo, Command::AsTickBox],
                &[Command::FormatCells],
            ],
            Self::Lines => &[
                &[
                    Command::InsertRowAbove,
                    Command::InsertRowBelow,
                    Command::InsertColumnLeft,
                    Command::InsertColumnRight,
                ],
                &[Command::DeleteRows, Command::DeleteColumns],
                &[Command::InsertCellsDown, Command::InsertCellsRight],
                &[Command::DeleteCellsUp, Command::DeleteCellsLeft],
                &[Command::ColumnWidth, Command::FitColumns],
                &[Command::RowHeight, Command::FitRows],
                &[Command::Hide, Command::Unhide],
            ],
            Self::Width => &[&[Command::ColumnWidth, Command::FitColumns]],
            Self::Height => &[&[Command::RowHeight, Command::FitRows]],
            Self::FillWays => &[
                &[Command::FillDown, Command::FillRight],
                &[Command::FillSeries, Command::FillFromExample],
            ],
            Self::Seek => &[
                &[Command::ShowFind, Command::Replace, Command::GoTo],
                &[
                    Command::SelectEmpty,
                    Command::SelectFormulas,
                    Command::SelectTyped,
                    Command::SelectErrors,
                    Command::SelectVisible,
                ],
            ],
            Self::Looks => &[&[
                Command::LookHeading,
                Command::LookInput,
                Command::LookCalculation,
                Command::LookTotal,
                Command::LookNote,
            ]],
            Self::Clear => &[&[
                Command::ClearAll,
                Command::ClearCells,
                Command::ClearFormatting,
            ]],
            Self::Freeze => &[
                &[Command::FreezeRow, Command::FreezeColumn, Command::Freeze],
                &[Command::Unfreeze],
            ],
            Self::Paper => &[
                &[Command::FitWidth, Command::FitPage],
                &[Command::Portrait, Command::Landscape],
                &[Command::PrintCells, Command::PrintAll],
                &[Command::StartPage, Command::ClearPages],
                &[Command::PrintLetters],
                &[Command::PrintLines],
            ],
            Self::Sum => &[&[
                Command::AutoSum,
                Command::AutoAverage,
                Command::AutoCount,
                Command::AutoMost,
                Command::AutoLeast,
            ]],
            Self::Lock => &[&[Command::LockCells, Command::LockFormulas]],
            Self::LineUp => &LINE_UPS,
            Self::ReportTotals => &[&[
                Command::TotalsBelow,
                Command::TotalsGroups,
                Command::TotalsRight,
            ]],
            Self::Charts => &[
                &[
                    Command::InsertChart,
                    Command::InsertTimeline,
                    Command::InsertNumber,
                    Command::ChartOnCells,
                ],
                &[
                    Command::LineInCell,
                    Command::ColumnsInCell,
                    Command::WinsInCell,
                ],
            ],
            _ => &[],
        }
    }

    /// The functions of its list, the usual ones first.
    fn functions(self) -> &'static [&'static str] {
        match self {
            Self::Logic => &[
                "IF", "IFS", "IFERROR", "AND", "OR", "NOT", "SWITCH", "ISBLANK",
            ],
            Self::Find => &[
                "XLOOKUP", "VLOOKUP", "HLOOKUP", "INDEX", "MATCH", "XMATCH", "CHOOSE", "FILTER",
                "SORT", "UNIQUE", "OFFSET", "INDIRECT",
            ],
            Self::Dates => &[
                "TODAY",
                "NOW",
                "DATE",
                "YEAR",
                "MONTH",
                "DAY",
                "EDATE",
                "EOMONTH",
                "DAYS",
                "YEARFRAC",
                "NETWORKDAYS",
                "WORKDAY",
            ],
            Self::Text => &[
                "TEXT",
                "TEXTJOIN",
                "LEFT",
                "RIGHT",
                "MID",
                "LEN",
                "TRIM",
                "UPPER",
                "PROPER",
                "SUBSTITUTE",
                "TEXTBEFORE",
                "TEXTAFTER",
            ],
            Self::Numbers => &[
                "SUMIFS",
                "COUNTIFS",
                "AVERAGEIFS",
                "SUMPRODUCT",
                "MIN",
                "MAX",
                "MEDIAN",
                "ROUND",
                "ROUNDUP",
                "ROUNDDOWN",
                "ABS",
                "MOD",
            ],
            Self::Finance => &[
                "NPV", "XNPV", "IRR", "XIRR", "PMT", "IPMT", "PPMT", "PV", "FV", "RATE", "NPER",
            ],
            _ => &[],
        }
    }
}

const FONTS: &[&str] = &[
    "Inter",
    "Carlito",
    "Caladea",
    "Courier Prime",
    "JetBrains Mono",
    "Arial",
    "Times New Roman",
    "Georgia",
    "Verdana",
];
const SIZES: &[u32] = &[8, 9, 10, 11, 12, 14, 16, 18, 20, 24, 28, 36, 48, 72];
/// The lines that a border can have.
const LINES: [(&str, &str); 6] = [
    ("thin", "line-thin"),
    ("medium", "line-medium"),
    ("thick", "line-thick"),
    ("double", "line-double"),
    ("dotted", "line-dotted"),
    ("dashed", "line-dashed"),
];

/// What the ribbon shows of the selected cell.
#[derive(Clone, Default)]
struct Now {
    font: SharedString,
    size: SharedString,
    color: Option<Hsla>,
    fill: Option<Hsla>,
    format: SharedString,
    /// What stands under the column.
    total: SharedString,
    /// The value of the cell, to show what a number format does to it.
    value: Option<sheet_format::Input>,
    habits: Habits,
    /// How wide its column and how high its row is.
    lines: Option<(f64, f64)>,
    on: Vec<Command>,
    undo: Option<SharedString>,
    redo: Option<SharedString>,
    /// The text behind the page is shown, which has no cells.
    is_plain: bool,
    pen: Pen,
    /// What is behind the names of a table, and behind every second record.
    table: (Option<String>, Option<String>),
    things: Rc<ThingsNow>,
}

pub(crate) fn hsla(value: &str) -> Option<Hsla> {
    let hex = u32::from_str_radix(value.strip_prefix('#')?, 16).ok()?;
    Some(rgb(hex).into())
}

/// In everyday words what a number format is.
fn format_name(format: Option<&String>) -> SharedString {
    let Some(format) = format else {
        return tr("as-general");
    };
    if let Some(style) = NumberStyle::read(format) {
        return tr(style.kind.label());
    }
    let is_money = format.contains(['$', '£', '€', '¥', '₹', '₩']);
    if format == "@" {
        tr("as-text")
    } else if format.contains('%') {
        tr("as-percent")
    } else if sheet_format::is_date_format(format) {
        if format.contains(['y', 'd']) {
            tr("as-date")
        } else {
            tr("as-time")
        }
    } else if is_money {
        tr("as-money")
    } else {
        tr("as-number")
    }
}

impl Now {
    fn of(view: &BookView, cx: &App) -> Self {
        let look = view.active_look();
        let steps = view.book.steps();
        let named = |key: &str, step: Option<&str>| step.map(|step| tr_with(key, "step", step));
        Self {
            font: look
                .get(Attribute::Font)
                .unwrap_or("Inter")
                .to_owned()
                .into(),
            size: match look.get(Attribute::Size) {
                Some(size) => size.to_owned().into(),
                None => USUAL_POINTS.to_string().into(),
            },
            color: look.get(Attribute::Color).and_then(hsla),
            fill: look.get(Attribute::Fill).and_then(hsla),
            format: match (look.kind(), look.is_box()) {
                (sheet_format::Kind::YesNo, true) => tr("as-tick-box"),
                (sheet_format::Kind::YesNo, false) => tr("as-yes-no"),
                _ => format_name(Some(&view.active_format()).filter(|f| !f.is_empty())),
            },
            total: look
                .get(Attribute::Total)
                .unwrap_or("none")
                .to_owned()
                .into(),
            value: view
                .active()
                .map(|(id, row, column)| view.book.value(id, row, column)),
            habits: Habits::of(&view.book),
            lines: view.active_size(),
            on: Command::ALL
                .iter()
                .copied()
                .filter(|command| view.is_on(*command, cx))
                .collect(),
            undo: named("undo-step", steps.0),
            redo: named("redo-step", steps.1),
            is_plain: view.is_plain(),
            pen: view.pen.clone(),
            table: view.table_colors(),
            things: Rc::new(view.things_now()),
        }
    }

    fn has(&self, list: Choice) -> bool {
        match list {
            Choice::OfThing(list) => self.things.has(list),
            Choice::LineUp => self.things.are_several(),
            _ => !self.is_plain,
        }
    }
}

/// The letters of a tab, after those of the tab itself. Without a tab they are of the page.
pub fn keys(
    view: &Entity<BookView>,
    tab: Option<RibbonTab>,
    of_tab: &'static str,
    cx: &App,
) -> Vec<RibbonKey> {
    let now = Now::of(view.read(cx), cx);
    let keys = ribbon_keys::of(tab).map(|(keys, key)| {
        let (id, does) = match key {
            Key::Do(command) => (command.name(), Some(Does::action(command.action()))),
            Key::List(list) | Key::Part(list) => {
                (list.name().0, now.has(list).then_some(Does::Menu))
            }
        };
        let keys = format!("{of_tab}{keys}").into();
        RibbonKey { keys, id, does }
    });
    keys.collect()
}

/// The letters of a tab for a check of the window, and whether they do something at once.
pub fn all_keys(tab: RibbonTab) -> impl Iterator<Item = (String, bool)> {
    ribbon_keys::of(Some(tab)).map(|(keys, key)| (keys, matches!(key, Key::Do(_))))
}

/// The list that these letters of a tab open.
pub fn key_menu(
    view: &Entity<BookView>,
    tab: RibbonTab,
    keys: &str,
    menu: PopupMenu,
    p: Palette,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let mut all = ribbon_keys::of(Some(tab));
    let list = all.find_map(|(own, key)| match key {
        Key::List(list) | Key::Part(list) if own == keys => Some(list),
        _ => None,
    });
    let Some(list) = list else {
        return menu;
    };
    let now = Now::of(view.read(cx), cx);
    items(list, menu, &now, &view.downgrade(), p, window, cx)
}

/// The row of a tab, for the ribbon of the window.
pub fn ribbon(view: &Entity<BookView>, tab: RibbonTab, p: Palette, cx: &App) -> RibbonRow {
    let groups = tab.groups();
    let now = Now::of(view.read(cx), cx);
    let focus = view.read(cx).focus.clone();
    let view = view.downgrade();
    let (of_now, of_view) = (now.clone(), view.clone());
    let controls = move |short: bool, cx: &App| {
        groups
            .iter()
            .map(|group| {
                group
                    .iter()
                    .map(|item| control(*item, short, &of_now, &of_view, p, cx))
                    .collect()
            })
            .collect()
    };
    RibbonRow {
        id: tab as usize,
        groups: Box::new(controls),
        ids: (groups.iter())
            .map(|group| group.iter().map(|item| item.id()).collect())
            .collect(),
        menu: None,
        overflow_menu: Rc::new(move |shown, menu, window, cx| {
            let mut menu = menu.action_context(focus.clone());
            for (index, group) in after(groups, shown).into_iter().enumerate() {
                if index > 0 {
                    menu = menu.separator();
                }
                for control in group {
                    menu = match *control {
                        Item::Icon(command) | Item::Named(command) => {
                            menu.item(item(command.name(), command.ribbon_item(p), cx))
                        }
                        Item::List(Choice::OfThing(list)) if !now.things.has(list) => menu,
                        Item::List(choice) => {
                            let label = menu_label(choice.name().0, choice.label(&now), cx);
                            let (now, view) = (now.clone(), view.clone());
                            menu.submenu(label, window, cx, move |menu, window, cx| {
                                items(choice, menu, &now, &view, p, window, cx)
                            })
                        }
                    };
                }
            }
            menu
        }),
        palette: p,
    }
}

fn control(
    item: Item,
    short: bool,
    now: &Now,
    view: &WeakEntity<BookView>,
    p: Palette,
    cx: &App,
) -> AnyElement {
    match item {
        Item::Icon(command @ Command::PaintLook) => {
            let view = view.clone();
            command_button(command, false, now, p, cx)
                .on_click(move |event, window, cx| {
                    if event.click_count() == 2 {
                        let _ = view.update(cx, |view, cx| view.take_brush(true, cx));
                    } else {
                        window.dispatch_action(command.action(), cx);
                    }
                })
                .into_any_element()
        }
        Item::Icon(command) => command_button(command, false, now, p, cx).into_any_element(),
        Item::Named(command) => {
            command_button(command, !short || command.glyph().is_none(), now, p, cx)
                .into_any_element()
        }
        Item::List(menu) => list(menu, short, now, view, p, cx),
    }
}

/// A button that does a command, with its icon and maybe its name.
fn command_button_named(
    command: Command,
    named: bool,
    // Of a setting, whether it is on, which its tick says.
    setting: Option<bool>,
    enabled: bool,
    p: Palette,
    cx: &App,
) -> Button {
    let label = command.label();
    button(command.name(), p, cx)
        .h(metrics::control_small(cx))
        .when(!named, |button| {
            button.w(metrics::control_small(cx)).p(Pixels::ZERO)
        })
        .disabled(!enabled)
        .accessibility_label(label.clone())
        .tooltip_with_action(label, &*command.action(), None)
        .child(
            div()
                .flex()
                .items_center()
                .gap(metrics::ICON_GAP)
                .text_size(metrics::text_small(cx))
                .children(setting.map(|is_on| tick(is_on, p)))
                .children(
                    command
                        .icon(p)
                        .map(|icon| icon.in_ribbon(p).disabled(!enabled).render(cx)),
                )
                .when(named, |row| row.child(command.short_label())),
        )
        .on_click(move |_, window, cx| window.dispatch_action(command.action(), cx))
}

fn command_button(command: Command, named: bool, now: &Now, p: Palette, cx: &App) -> Button {
    let enabled = match command {
        Command::Undo => now.undo.is_some(),
        Command::Redo => now.redo.is_some(),
        // One number has no rows to turn, and is written anyway.
        Command::TurnChart | Command::ChartNumbers => {
            now.things.chart_kind() != Some(ChartKind::Number)
        }
        _ => !now.is_plain || command.is_for_text(),
    };
    let step = match command {
        Command::Undo => now.undo.clone(),
        Command::Redo => now.redo.clone(),
        _ => None,
    };
    let is_on = now.on.contains(&command);
    // What stays on or off for long. Without its name it is a button like the others.
    let is_setting = named && matches!(command, Command::ToggleLines | Command::ShowFormulas);
    let setting = is_setting.then_some(is_on);
    command_button_named(command, named, setting, enabled, p, cx)
        .selected(is_on && !is_setting)
        .toggled(is_on)
        .when_some(step, |button, step| {
            button.tooltip_with_action(step, &*command.action(), None)
        })
}

fn list(
    menu: Choice,
    short: bool,
    now: &Now,
    view: &WeakEntity<BookView>,
    p: Palette,
    cx: &App,
) -> AnyElement {
    let (id, _) = menu.name();
    let label = menu.label(now);
    let label: SharedString = label.trim_end_matches('…').to_owned().into();
    let text = |text: SharedString, width: f32| {
        div()
            .w(px(width))
            .truncate()
            .text_size(metrics::text_small(cx))
            .child(text)
    };
    let icon_of = |glyph, family| {
        let icon = CommandIcon::new(glyph, family, p).in_ribbon(p);
        icon.disabled(now.is_plain)
    };
    let sign = |glyph, family| div().child(icon_of(glyph, family).render(cx));
    let maybe_named = |glyph, family| {
        div()
            .flex()
            .items_center()
            .gap(metrics::ICON_GAP)
            .text_size(metrics::text_small(cx))
            .child(sign(glyph, family))
            .when(!short, |row| row.child(label.clone()))
    };
    let named = |glyph: Option<&'static str>, label: SharedString| {
        div()
            .flex()
            .items_center()
            .gap(metrics::ICON_GAP)
            .text_size(metrics::text_small(cx))
            .children(glyph.map(|glyph| sign(glyph, CommandFamily::Neutral)))
            .child(label)
    };
    let colored = |glyph, color| {
        let icon = icon_of(glyph, CommandFamily::Neutral).swatch(color);
        div().child(icon.render(cx))
    };
    let size = |of: fn((f64, f64)) -> f64| -> SharedString {
        now.lines
            .map_or(String::new(), |lines| of(lines).to_string())
            .into()
    };
    let neutral = CommandFamily::Neutral;
    let shown = match menu {
        Choice::PasteWays => div(),
        Choice::Font => text(now.font.clone(), if short { 52. } else { 104. }),
        Choice::Size => text(now.size.clone(), if short { 24. } else { 48. }),
        Choice::Format => text(now.format.clone(), if short { 60. } else { 92. }),
        Choice::Color => colored(regular::TEXT_COLOR, now.color.unwrap_or(p.document_ink)),
        Choice::Fill => colored(regular::PAINT_BUCKET, now.fill.unwrap_or(p.no_fill())),
        Choice::Border => sign(regular::BORDER_ALL, neutral),
        // The one in use is its sign.
        Choice::Align | Choice::Vertical => {
            let ways = menu.commands()[0];
            let way = ways.iter().find(|way| now.on.contains(way));
            let first = match menu {
                Choice::Align => Command::AlignLeft,
                _ => Command::AlignBottom,
            };
            let glyph = way.unwrap_or(&first).glyph();
            sign(glyph.expect("a sign for each way"), neutral)
        }
        Choice::Turn => sign(regular::TEXT_TURN, neutral),
        Choice::Lines => sign(regular::ROWS_COLUMNS, neutral),
        Choice::Width => named(Some(regular::COLUMN_WIDTH), size(|(width, _)| width)),
        Choice::Height => named(Some(regular::ROW_HEIGHT), size(|(_, height)| height)),
        Choice::FillWays => sign(regular::ARROW_DOWN, neutral),
        Choice::Clear => sign(regular::DELETE, neutral),
        Choice::Looks => sign(regular::TEXT_EDIT_STYLE, neutral),
        Choice::TableLook => maybe_named(regular::TABLE_SIMPLE, CommandFamily::Blue),
        Choice::Seek => sign(regular::SEARCH, neutral),
        Choice::Freeze => maybe_named(regular::TABLE_FREEZE, neutral),
        Choice::Charts => maybe_named(regular::CHART, CommandFamily::Blue),
        Choice::Paper => maybe_named(regular::PRINT, neutral),
        Choice::Lock => maybe_named(regular::LOCK_CLOSED, neutral),
        Choice::LineUp => maybe_named(regular::LINE_UP_LEFT, neutral),
        Choice::Shapes => maybe_named(regular::SHAPES, CommandFamily::Green),
        Choice::Sum => sign(regular::AUTOSUM, CommandFamily::Orange),
        Choice::Total | Choice::ReportTotals => {
            maybe_named(regular::AUTOSUM, CommandFamily::Orange)
        }
        Choice::OfThing(ThingList::ChartKind) => {
            let kind = now.things.chart_kind().map(crate::chart::kind_name);
            named(Some(regular::CHART), kind.unwrap_or(label.clone()))
        }
        _ => named(None, label.clone()),
    };
    let says_value = matches!(
        menu,
        Choice::Font | Choice::Size | Choice::Format | Choice::Width | Choice::Height
    );
    let control = button(id, p, cx)
        .h(metrics::control_small(cx))
        .px(metrics::S4)
        // What says a value looks like a field.
        .when(says_value, |button| {
            button
                .px(metrics::S8)
                .border(metrics::SEPARATOR)
                .border_color(p.border)
        })
        .disabled(!now.has(menu))
        .accessibility_label(label.clone())
        .tooltip(label)
        .child(
            div()
                .flex()
                .items_center()
                .gap(metrics::S2)
                .child(shown)
                .child(icon(regular::CHEVRON_DOWN, px(10.), p.muted)),
        );
    let (view, now) = (view.clone(), now.clone());
    dropdown(
        control,
        id,
        Anchor::TopLeft,
        cx,
        move |menu_view, window, cx| items(menu, menu_view, &now, &view, p, window, cx),
    )
}

/// This day and noon, as a number of a sheet.
pub(crate) fn today() -> f64 {
    const FROM_1900: u64 = 25_569;
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let days = since.map_or(0, |since| since.as_secs() / 86_400);
    (days + FROM_1900) as f64 + 0.5
}

/// A name with a few quiet words at its right.
fn item_with(name: SharedString, about: SharedString, p: Palette, cx: &App) -> PopupMenuItem {
    let size = metrics::text(cx);
    let label = name.clone();
    PopupMenuItem::element(move |_, _| {
        div()
            .flex()
            .flex_1()
            .items_center()
            .justify_between()
            .gap(metrics::S24)
            .text_size(size)
            .child(name.clone())
            .child(div().text_color(p.muted).child(about.clone()))
    })
    .accessibility_label(label)
}

/// What the list of a control holds.
fn items(
    menu: Choice,
    menu_view: PopupMenu,
    now: &Now,
    view: &WeakEntity<BookView>,
    p: Palette,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let menu_view = match view.upgrade() {
        Some(view) => menu_view.action_context(view.read(cx).focus.clone()),
        None => menu_view,
    };
    let look = |item: PopupMenuItem, attribute: Attribute, value: String| {
        let view = view.clone();
        item.on_click(move |_, _, cx| {
            let _ = view.update(cx, |view, cx| {
                view.set_look(attribute, &value, cx);
            });
        })
    };
    match menu {
        Choice::Font => FONTS.iter().fold(menu_view.scrollable(true), |menu, font| {
            let value = if *font == "Inter" { "none" } else { font };
            let item = look(PopupMenuItem::new(*font), Attribute::Font, value.into());
            menu.item(item.checked(now.font == *font))
        }),
        Choice::Size => {
            SIZES
                .iter()
                .fold(menu_view.scrollable(true).max_h(px(320.)), |menu, size| {
                    let value = size.to_string();
                    let is_now = now.size == value;
                    menu.item(
                        look(PopupMenuItem::new(value.clone()), Attribute::Size, value)
                            .checked(is_now),
                    )
                })
        }
        Choice::Color | Choice::Fill => {
            let (attribute, colors, none, none_key) = match menu {
                Choice::Color => (Attribute::Color, COLORS, "automatic-color", "a"),
                _ => (Attribute::Fill, FILLS, "no-fill", "n"),
            };
            let now = match menu {
                Choice::Color => now.color,
                _ => now.fill,
            };
            let choose = view.clone();
            let none = look(PopupMenuItem::new(tr(none)), attribute, "none".into());
            let menu_view = menu_view.item(own_item(none_key, none, cx)).item(swatches(
                colors,
                now,
                p,
                move |color, cx| {
                    let _ = choose.update(cx, |view, cx| view.set_look(attribute, color, cx));
                },
            ));
            let (ask, take) = (view.clone(), view.clone());
            let screen = shell::screen_color::item(move |color, _, cx| {
                let _ = take.update(cx, |view, cx| view.set_look(attribute, color, cx));
            });
            let other = PopupMenuItem::new(tr("other-color")).on_click(move |_, window, cx| {
                let _ = ask.update(cx, |view, cx| {
                    view.ask_color(attribute, window, cx);
                });
            });
            menu_view
                .separator()
                .item(own_item("e", screen, cx))
                .item(own_item("m", other, cx))
        }
        Choice::Border => {
            let mut menu_view = command_items(menu, menu_view, now, p, cx).separator();
            let (pen, of_style, of_color) = (now.pen.clone(), view.clone(), view.clone());
            menu_view = menu_view.submenu(tr("line-pattern"), window, cx, move |menu, _, _| {
                LINES.into_iter().fold(menu, |menu, (style, label)| {
                    let view = of_style.clone();
                    let item = PopupMenuItem::new(tr(label)).checked(pen.style == style);
                    menu.item(item.on_click(move |_, _, cx| {
                        let _ = view.update(cx, |view, _| view.pen.style = style);
                    }))
                })
            });
            let color = now.pen.color.as_deref().and_then(hsla);
            menu_view.submenu(tr("line-color"), window, cx, move |menu, _, _| {
                let (none, some) = (of_color.clone(), of_color.clone());
                menu.item(
                    PopupMenuItem::new(tr("automatic-color"))
                        .checked(color.is_none())
                        .on_click(move |_, _, cx| {
                            let _ = none.update(cx, |view, _| view.pen.color = None);
                        }),
                )
                .item(swatches(COLORS, color, p, move |color, cx| {
                    let _ = some.update(cx, |view, _| view.pen.color = Some(color.into()));
                }))
            })
        }
        Choice::Looks => menu.commands()[0].iter().fold(menu_view, |menu, command| {
            let view = view.clone();
            let ready = item(command.name(), ready_item(*command, p, cx), cx);
            menu.item(ready.on_click(move |_, window, cx| {
                let _ = view.update(cx, |view, cx| view.run(*command, window, cx));
            }))
        }),
        Choice::TableLook => table_looks(menu_view, now, view, p, window, cx),
        Choice::OfThing(list) => thing_items(list, menu_view, &now.things, view, window, cx),
        Choice::Total => TOTALS.into_iter().fold(menu_view, |menu, (value, label)| {
            let total = PopupMenuItem::new(tr(label)).checked(now.total == value);
            let total = look(total, Attribute::Total, value.into());
            let key = match value {
                "min" => "i",
                _ => &value[..1],
            };
            menu.item(own_item(key, total, cx))
        }),
        Choice::Shapes => {
            let menu_view = menu_view.scrollable(true).max_h(px(420.));
            let commands = [
                Command::InsertTextBox,
                Command::InsertLine,
                Command::InsertArrow,
            ];
            let menu_view = commands
                .iter()
                .fold(menu_view, |menu, command| {
                    menu.item(item(command.name(), command.ribbon_item(p), cx))
                })
                .separator();
            slide_format::Shape::ALL
                .into_iter()
                .fold(menu_view, |menu, shape| {
                    let view = view.clone();
                    let icon = CommandIcon::new(shape_icon(shape), CommandFamily::Neutral, p);
                    let item = icon.in_ribbon(p).item(shape_name(shape));
                    menu.item(item.on_click(move |_, window, cx| {
                        let _ = view.update(cx, |view, cx| view.put_shape(shape, window, cx));
                    }))
                })
        }
        Choice::Format => {
            use sheet_format::Input;
            // Without a number in the cell, one that has all that a format shows.
            let number = match now.value {
                Some(Input::Number(number, _)) => number,
                _ => -1234.5,
            };
            let mut menu_view = menu_view;
            for (index, group) in menu.commands().iter().enumerate() {
                if index > 0 {
                    menu_view = menu_view.separator();
                }
                for command in *group {
                    let Some(format) = command.number_format(now.habits) else {
                        let view = view.clone();
                        let named = PopupMenuItem::new(match command {
                            Command::FormatCells => tr("more-formats"),
                            _ => command.label(),
                        });
                        let named = item(command.name(), named, cx);
                        menu_view = menu_view.item(named.on_click(move |_, window, cx| {
                            let _ = view.update(cx, |view, cx| view.run(*command, window, cx));
                        }));
                        continue;
                    };
                    let number = match sheet_format::is_date_format(&format) {
                        true if number < 1. => today(),
                        _ => number,
                    };
                    let sample = sheet_core::formatted(
                        &Input::Number(number, None),
                        &format,
                        now.habits.numbers,
                    )
                    .text;
                    let sample = sample.trim().to_owned();
                    let view = view.clone();
                    let shown = item_with(command.label(), sample.into(), p, cx);
                    let shown = item(command.name(), shown, cx);
                    menu_view = menu_view.item(shown.on_click(move |_, window, cx| {
                        let _ = view.update(cx, |view, cx| view.run(*command, window, cx));
                    }));
                }
            }
            menu_view
        }
        _ if !menu.functions().is_empty() => {
            menu.functions().iter().fold(menu_view, |menu, name| {
                let about = crate::book_view::function_help(name);
                let view = view.clone();
                menu.item(item_with((*name).into(), about.into(), p, cx).on_click(
                    move |_, window, cx| {
                        let _ = view.update(cx, |view, cx| {
                            view.start_function(name, window, cx);
                        });
                    },
                ))
            })
        }
        _ => command_items(menu, menu_view, now, p, cx),
    }
}

fn command_items(
    menu: Choice,
    mut menu_view: PopupMenu,
    now: &Now,
    p: Palette,
    cx: &App,
) -> PopupMenu {
    for (index, group) in menu.commands().iter().enumerate() {
        if index > 0 {
            menu_view = menu_view.separator();
        }
        for command in *group {
            let says_state = matches!(menu, Choice::Freeze | Choice::Paper);
            let is_on = says_state && now.on.contains(command);
            let shown = command.ribbon_item(p).checked(is_on);
            menu_view = menu_view.item(item(command.name(), shown, cx));
        }
    }
    menu_view
}

/// The name of a ready look, as cells with it are.
fn ready_item(command: Command, p: Palette, cx: &App) -> PopupMenuItem {
    let size = metrics::text(cx);
    let look = command.ready_look().expect("a look");
    let color = |attribute| look.get(attribute).and_then(hsla);
    let (ink, fill) = (color(Attribute::Color), color(Attribute::Fill));
    let (is_bold, is_italic) = (look.has(Attribute::Bold), look.has(Attribute::Italic));
    let is_total = command == Command::LookTotal;
    PopupMenuItem::element(move |_, _| {
        div()
            .flex_1()
            .px(metrics::S8)
            .py(metrics::S2)
            .text_size(size)
            .when_some(fill, |item, fill| {
                // A light cell has dark words also where the window is dark.
                item.bg(fill).text_color(ink.unwrap_or(black()))
            })
            .when(is_bold, |item| item.font_weight(FontWeight::BOLD))
            .when(is_italic, |item| item.italic())
            .when(is_total, |item| {
                item.border_t_1().border_b_2().border_color(p.muted)
            })
            .child(command.label())
    })
    .accessibility_label(command.label())
}

/// The colours of a table: ready ones, and each by itself.
fn table_looks(
    menu: PopupMenu,
    now: &Now,
    view: &WeakEntity<BookView>,
    p: Palette,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let of_view = view.clone();
    let set = move |head: Option<Option<String>>, bands: Option<Option<String>>, cx: &mut App| {
        let _ = of_view.update(cx, |view, cx| {
            let all = [(Attribute::Head, head), (Attribute::Bands, bands)];
            view.set_table_look(all.into_iter().filter_map(|(a, to)| Some((a, to?))), cx);
        });
    };
    let lightest = Tone::ALL[Tone::ALL.len() - 1];
    let clear = set.clone();
    let none = PopupMenuItem::new(tr("table-look-none"));
    let mut menu = menu.item(none.on_click(move |_, _, cx| clear(Some(None), Some(None), cx)));
    for (hue, name) in HUES {
        let set = set.clone();
        let item = color_item(tr(name), hsla(hue).expect("a color"), cx);
        menu = menu.item(item.on_click(move |_, _, cx| {
            set(Some(Some(hue.into())), Some(Some(toned(hue, lightest))), cx);
        }));
    }
    menu = menu.separator();
    for (is_head, label) in [(true, "table-head-color"), (false, "table-bands-color")] {
        let own = if is_head { &now.table.0 } else { &now.table.1 };
        let (own, set) = (own.as_deref().and_then(hsla), set.clone());
        menu = menu.submenu(tr(label), window, cx, move |menu, _, _| {
            let set = {
                let set = set.clone();
                move |color: Option<String>, cx: &mut App| match is_head {
                    true => set(Some(color), None, cx),
                    false => set(None, Some(color), cx),
                }
            };
            let clear = set.clone();
            let none = PopupMenuItem::new(tr("no-fill")).checked(own.is_none());
            menu.item(none.on_click(move |_, _, cx| clear(None, cx)))
                .item(swatches(FILLS, own, p, move |color, cx| {
                    set(Some(color.into()), cx);
                }))
        });
    }
    menu
}
