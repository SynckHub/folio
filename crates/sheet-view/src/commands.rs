//! Everything that can be asked of a sheet, with its name and its icon.
use std::borrow::Cow;

use gpui_kit::{component::menu::PopupMenuItem, prelude::*, *};
use sheet_core::What;
use sheet_format::{Attribute, Look};
use shell::{
    icons::regular,
    palette::{CommandFamily, Palette as Colors},
    widgets::CommandIcon,
};

use crate::{
    book_view::BookView,
    formats::{self, Kind, Style as NumberStyle},
    l10n::tr,
    typed::Habits,
};

macro_rules! commands {
    (@glyph $glyph:ident) => { Some(regular::$glyph) };
    (@glyph) => { None };
    ($($name:ident => $label:literal, $family:ident $(, $glyph:ident)?;)+) => {
        gpui_kit::actions!(sheet, [$($name),+]);

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Command { $($name),+ }

        impl Command {
            pub const ALL: &[Self] = &[$(Self::$name),+];

            pub const fn family(self) -> CommandFamily {
                match self { $(Self::$name => CommandFamily::$family),+ }
            }

            pub const fn glyph(self) -> Option<&'static str> {
                match self { $(Self::$name => commands!(@glyph $($glyph)?)),+ }
            }

            pub fn label(self) -> SharedString {
                match self { $(Self::$name => tr($label)),+ }
            }

            pub fn name(self) -> &'static str {
                match self { $(Self::$name => concat!("sheet::", stringify!($name))),+ }
            }

            pub fn action(self) -> Box<dyn Action> {
                match self { $(Self::$name => Box::new($name)),+ }
            }
        }

        /// Has the actions of a sheet done by its view. It is for the element that
        /// holds the window, so that menus, ribbon and side panels reach the page.
        pub fn listen(root: Div, view: &Entity<BookView>) -> Div {
            root$(.on_action({
                let view = view.clone();
                move |_: &$name, window: &mut Window, cx: &mut App| {
                    view.update(cx, |view, cx| view.run(Command::$name, window, cx));
                }
            }))+
        }
    };
}

commands! {
    Undo => "undo", Neutral, ARROW_UNDO;
    Redo => "redo", Neutral, ARROW_REDO;
    Cut => "cut", Neutral, CUT;
    Copy => "copy", Neutral, COPY;
    Paste => "paste", Neutral, CLIPBOARD_PASTE;
    PasteValues => "paste-values", Neutral, NUMBER_SYMBOL;
    PasteFormulas => "paste-formulas", Neutral, MATH_FORMULA;
    PasteLooks => "paste-looks", Neutral, PAINT_BRUSH;
    PasteTurned => "paste-turned", Neutral, ARROW_SWAP;
    PasteAndWidths => "paste-and-widths", Neutral;
    PasteButBorders => "paste-but-borders", Neutral;
    PasteFormulasAndFormats => "paste-formulas-and-formats", Neutral;
    PasteValuesAndFormats => "paste-values-and-formats", Neutral;
    PasteValuesAndLooks => "paste-values-and-looks", Neutral;
    PasteLinks => "paste-links", Neutral, LINK;
    PasteSpecial => "paste-special", Neutral, CLIPBOARD_PASTE;
    ClearAll => "clear-all", Neutral, DELETE;
    ClearCells => "clear-cells", Neutral;
    ClearFormatting => "clear-formatting", Neutral, TEXT_CLEAR_FORMATTING;
    PaintLook => "paint-look", Neutral, PAINT_BRUSH;
    CopyLook => "copy-look", Neutral;
    PasteLook => "paste-look", Neutral;
    SelectAll => "select-all", Neutral;
    FillDown => "fill-down", Neutral, ARROW_DOWN;
    FillRight => "fill-right", Neutral, ARROW_RIGHT;
    FillSeries => "fill-series", Neutral, NUMBER_SYMBOL;
    FillFromExample => "fill-from-example", Neutral, TEXT_T;
    SelectEmpty => "select-empty", Neutral;
    SelectFormulas => "select-formulas", Neutral;
    SelectTyped => "select-typed", Neutral;
    SelectErrors => "select-errors", Neutral;
    SelectVisible => "select-visible", Neutral;
    ShowFind => "find", Neutral, SEARCH;
    Replace => "replace", Neutral, ARROW_SWAP;
    FindNext => "find-next", Neutral, ARROW_DOWN;
    FindPrevious => "find-previous", Neutral, ARROW_UP;
    GoTo => "go-to", Neutral;
    EditCell => "edit-cell", Neutral, EDIT;
    Bold => "bold", Neutral, TEXT_BOLD;
    Italic => "italic", Neutral, TEXT_ITALIC;
    Underline => "underline", Neutral, TEXT_UNDERLINE;
    Strike => "strike", Neutral, TEXT_STRIKETHROUGH;
    AlignLeft => "align-left", Neutral, TEXT_ALIGN_LEFT;
    AlignCenter => "align-center", Neutral, TEXT_ALIGN_CENTER;
    AlignRight => "align-right", Neutral, TEXT_ALIGN_RIGHT;
    Justify => "justify", Neutral, TEXT_ALIGN_JUSTIFY;
    AlignTop => "align-top", Neutral, ALIGN_TOP;
    AlignMiddle => "align-middle", Neutral, ALIGN_CENTER_VERTICAL;
    AlignBottom => "align-bottom", Neutral, ALIGN_BOTTOM;
    Wrap => "wrap", Neutral, TEXT_WRAP;
    TurnUp => "turn-up", Neutral;
    TurnDown => "turn-down", Neutral;
    SlantUp => "slant-up", Neutral;
    SlantDown => "slant-down", Neutral;
    TurnOther => "turn-other", Neutral;
    TurnNone => "turn-none", Neutral;
    Indent => "indent", Neutral, TEXT_INDENT_INCREASE;
    Outdent => "outdent", Neutral, TEXT_INDENT_DECREASE;
    Merge => "merge", Neutral, TABLE_CELLS_MERGE;
    LargerText => "larger-text", Neutral, FONT_INCREASE;
    SmallerText => "smaller-text", Neutral, FONT_DECREASE;
    AsGeneral => "as-general", Neutral;
    AsWhole => "as-whole", Neutral;
    AsAccounting => "as-accounting", Neutral;
    AsMultiple => "as-multiple", Neutral;
    AsNumber => "as-number", Neutral, NUMBER_SYMBOL;
    AsMoney => "as-money", Neutral, MONEY;
    AsPercent => "as-percent", Neutral, PERCENT;
    AsDate => "as-date", Neutral, CALENDAR;
    AsLongDate => "as-long-date", Neutral;
    AsTime => "as-time", Neutral, CLOCK;
    AsText => "as-text", Neutral, TEXT_T;
    AsYesNo => "as-yes-no", Neutral;
    AsTickBox => "as-tick-box", Neutral, CHECKBOX;
    FormatCells => "format-cells", Neutral, NUMBER_SYMBOL;
    MoreDecimals => "more-decimals", Neutral, DECIMAL_ARROW_LEFT;
    FewerDecimals => "fewer-decimals", Neutral, DECIMAL_ARROW_RIGHT;
    BorderAll => "border-all", Neutral, BORDER_ALL;
    BorderOutside => "border-outside", Neutral, BORDER_OUTSIDE;
    BorderTop => "border-top", Neutral, BORDER_TOP;
    BorderBottom => "border-bottom", Neutral, BORDER_BOTTOM;
    BorderLeft => "border-left", Neutral, BORDER_LEFT;
    BorderRight => "border-right", Neutral, BORDER_RIGHT;
    BorderTotal => "border-total", Neutral, BORDER_TOP_BOTTOM_DOUBLE;
    BorderThick => "border-thick", Neutral, BORDER_OUTSIDE;
    BorderNone => "border-none", Neutral, BORDER_NONE;
    LookHeading => "look-heading", Neutral;
    LookInput => "look-input", Neutral;
    LookCalculation => "look-calculation", Neutral;
    LookTotal => "look-total", Neutral;
    LookNote => "look-note", Neutral;
    InsertText => "insert-text", Green, TEXT_T;
    InsertGrid => "insert-grid", Blue, TABLE_SIMPLE;
    InsertTable => "insert-table", Orange, TABLE;
    InsertReport => "insert-report", Green, DATA_BAR;
    InsertChart => "insert-chart", Blue, CHART;
    InsertTimeline => "insert-timeline", Blue, CHART;
    InsertNumber => "insert-number", Blue, CHART;
    InsertButtons => "insert-buttons", Green, FILTER;
    ChartOnCells => "chart-on-cells", Blue, CHART;
    LineInCell => "line-in-cell", Blue, CHART;
    ColumnsInCell => "columns-in-cell", Blue, CHART;
    WinsInCell => "wins-in-cell", Blue, CHART;
    ChartToSection => "chart-to-section", Blue, CHART;
    ChartToCells => "chart-to-cells", Blue, TABLE_SIMPLE;
    ChartTitle => "chart-title", Neutral, TEXT_T;
    ChartCells => "chart-cells", Neutral, TABLE_SIMPLE;
    TurnChart => "turn-chart", Neutral, ARROW_SWAP;
    ChartNumbers => "chart-numbers", Neutral, NUMBER_SYMBOL;
    InsertPicture => "insert-picture", Green, IMAGE;
    CropPicture => "crop-picture", Neutral, CROP;
    ResetPictureSize => "reset-picture-size", Neutral, ARROW_FIT;
    EditPictureAlt => "edit-picture-alt", Neutral, IMAGE_ALT_TEXT;
    InsertTextBox => "insert-text-box", Green, TEXTBOX;
    InsertLine => "insert-line", Neutral, LINE_FREE;
    InsertArrow => "insert-arrow", Neutral, LINE_ARROW;
    Duplicate => "duplicate", Neutral, COPY;
    BringToFront => "bring-to-front", Neutral, ARROW_UP;
    SendToBack => "send-to-back", Neutral, ARROW_DOWN;
    LineUpLeft => "line-up-left", Neutral, LINE_UP_LEFT;
    LineUpCenter => "line-up-center", Neutral, LINE_UP_CENTER;
    LineUpRight => "line-up-right", Neutral, LINE_UP_RIGHT;
    LineUpTop => "line-up-top", Neutral, LINE_UP_TOP;
    LineUpMiddle => "line-up-middle", Neutral, LINE_UP_MIDDLE;
    LineUpBottom => "line-up-bottom", Neutral, LINE_UP_BOTTOM;
    SpaceAcross => "space-across", Neutral, SPACE_ACROSS;
    SpaceDown => "space-down", Neutral, SPACE_DOWN;
    ShowOnSlide => "show-on-slide", Green, SLIDE_ADD;
    EditQuestion => "edit-question", Green, DATA_BAR;
    ShowBehind => "show-behind", Neutral, TABLE_SIMPLE;
    TotalsBelow => "totals-below", Neutral;
    TotalsGroups => "totals-groups", Neutral;
    TotalsRight => "totals-right", Neutral;
    TableFromCells => "table-from-cells", Orange, TABLE_ADD;
    TableToCells => "table-to-cells", Neutral, TABLE_DISMISS;
    InsertRowAbove => "insert-row-above", Green, TABLE_STACK_ABOVE;
    InsertRowBelow => "insert-row-below", Green, TABLE_STACK_BELOW;
    InsertColumnLeft => "insert-column-left", Green, TABLE_STACK_LEFT;
    InsertColumnRight => "insert-column-right", Green, TABLE_STACK_RIGHT;
    DeleteRows => "delete-rows", Red, TABLE_DELETE_ROW;
    InsertCellsDown => "insert-cells-down", Green, ARROW_DOWN;
    InsertCellsRight => "insert-cells-right", Green, ARROW_RIGHT;
    DeleteCellsUp => "delete-cells-up", Red, ARROW_UP;
    DeleteCellsLeft => "delete-cells-left", Red, ARROW_LEFT;
    DeleteColumns => "delete-columns", Red, TABLE_DELETE_COLUMN;
    NewComment => "new-comment", Green, COMMENT_ADD;
    PreviousComment => "previous-comment", Neutral, ARROW_UP;
    NextComment => "next-comment", Neutral, ARROW_DOWN;
    InsertLink => "insert-link", Green, LINK;
    OpenLink => "open-link", Neutral, OPEN;
    OpenRecord => "open-record", Neutral, OPEN;
    InsertDate => "insert-date", Green, CALENDAR;
    InsertTime => "insert-time", Green, CLOCK;
    AutoSum => "auto-sum", Orange, AUTOSUM;
    AutoAverage => "auto-average", Neutral;
    AutoCount => "auto-count", Neutral;
    AutoMost => "auto-most", Neutral;
    AutoLeast => "auto-least", Neutral;
    NameCells => "name-cells", Neutral, TAG;
    ShowNames => "all-names", Neutral, TEXT_BULLET_LIST;
    Trace => "trace", Neutral, FLOW;
    TracePrecedents => "trace-precedents", Neutral, LINE_ARROW_START;
    TraceDependents => "trace-dependents", Neutral, LINE_ARROW;
    RemoveArrows => "remove-arrows", Neutral, DISMISS;
    GoToPrecedents => "go-to-precedents", Neutral;
    GoToDependents => "go-to-dependents", Neutral;
    ShowFormulas => "show-formulas", Neutral, EYE;
    EvaluateFormula => "evaluate-formula", Neutral, SEARCH;
    LockCells => "lock-cells", Neutral, LOCK_CLOSED;
    LockFormulas => "lock-formulas", Neutral, LOCK_CLOSED;
    MarkLoop => "mark-loop", Neutral, ARROW_REPEAT_ALL;
    Vary => "vary", Neutral, CALCULATOR;
    GoalSeek => "goal-seek", Neutral, TARGET;
    SortUp => "sort-up", Neutral, TEXT_SORT_ASCENDING;
    SortDown => "sort-down", Neutral, TEXT_SORT_DESCENDING;
    SortBy => "sort-by", Neutral, TEXT_LINE_SPACING;
    RemoveDuplicates => "remove-duplicates", Neutral, TABLE_DISMISS;
    SplitText => "split-text", Neutral, TABLE_COLUMN_TOP_BOTTOM;
    Filter => "filter", Neutral, FILTER;
    ClearFilters => "clear-filters", Neutral, FILTER_DISMISS;
    Choices => "choices", Neutral, TEXT_BULLET_LIST;
    Limit => "limit", Neutral, TEXT_BULLET_LIST_CHECKMARK;
    FindRows => "find-rows", Green, TABLE_ADD;
    FindAgain => "find-again", Neutral, ARROW_COUNTERCLOCKWISE;
    ColumnQuestion => "ask-question", Green, QUESTION;
    GetAnswers => "get-answers-of", Blue, CHAT_SPARKLE;
    AskAgain => "ask-again", Neutral, ARROW_COUNTERCLOCKWISE;
    ConfirmAnswer => "confirm-answer", Neutral, CHECKMARK;
    NextAnswer => "next-answer", Neutral, CHECKMARK_CIRCLE;
    PreviousAnswer => "previous-answer", Neutral, CHECKMARK_CIRCLE;
    AddDocuments => "add-documents", Green, DOCUMENT_ADD;
    ChooseFile => "choose-file", Neutral, FOLDER_OPEN;
    OpenDocument => "open-document", Neutral, OPEN;
    ConditionalFormatting => "conditional-formatting", Neutral, CONDITIONAL;
    FreezeRow => "freeze-row", Neutral;
    FreezeColumn => "freeze-column", Neutral;
    Freeze => "freeze", Neutral, TABLE_FREEZE;
    Unfreeze => "unfreeze", Neutral;
    FitWidth => "fit-width", Neutral;
    FitPage => "fit-page", Neutral;
    Portrait => "portrait", Neutral;
    Landscape => "landscape", Neutral;
    PrintCells => "print-cells", Neutral;
    PrintAll => "print-all", Neutral;
    StartPage => "start-page", Neutral;
    ClearPages => "clear-pages", Neutral;
    PrintLetters => "print-letters", Neutral;
    PrintLines => "print-lines", Neutral;
    ToggleLines => "toggle-lines", Neutral, BORDER_ALL;
    Hide => "hide", Neutral, EYE_OFF;
    Unhide => "unhide", Neutral, EYE;
    Group => "group", Neutral, GROUP;
    Ungroup => "ungroup", Neutral, UNGROUP;
    ColumnWidth => "column-width", Neutral, COLUMN_WIDTH;
    FitColumns => "fit-columns", Neutral, ARROW_FIT;
    RowHeight => "row-height", Neutral, ROW_HEIGHT;
    FitRows => "fit-rows", Neutral;
    NextSheet => "next-sheet", Neutral, CHEVRON_RIGHT;
    PreviousSheet => "previous-sheet", Neutral, CHEVRON_LEFT;
    Normal => "normal", Neutral;
    Heading1 => "heading-1", Neutral;
    Heading2 => "heading-2", Neutral;
    Heading3 => "heading-3", Neutral;
    BulletList => "bullet-list", Neutral, TEXT_BULLET_LIST;
    NumberedList => "numbered-list", Neutral, TEXT_NUMBER_LIST_LTR;
    ShowPage => "page-view", Neutral, TABLE;
    ShowPlainText => "plain-text", Neutral, CODE;
    Fold => "fold", Neutral, CHEVRON_RIGHT;
    Unfold => "unfold", Neutral, CHEVRON_DOWN;
    FoldAll => "fold-all", Neutral;
    UnfoldAll => "unfold-all", Neutral;
    InsertFunction => "insert-function", Neutral, MATH_FORMULA;
    ExpandFormulaBar => "expand-formula-bar", Neutral;
    SplitView => "split-view", Neutral, SPLIT_VIEW;
}

impl Command {
    /// What shows where a number comes from.
    pub(crate) const LINKS: &[&[Self]] = &[
        &[
            Self::TracePrecedents,
            Self::TraceDependents,
            Self::RemoveArrows,
        ],
        &[Self::GoToPrecedents, Self::GoToDependents],
        &[Self::Trace, Self::EvaluateFormula],
    ];

    /// What a cell that is for something looks like, without what it had before.
    pub(crate) fn ready_look(self) -> Option<Look> {
        use Attribute::{Bold, Color, Fill, Italic};
        let own: &[(Attribute, &str)] = match self {
            Self::LookHeading => &[(Bold, "yes"), (Color, "#ffffff"), (Fill, "#1f4e79")],
            Self::LookInput => &[(Color, "#0000ff"), (Fill, "#fff2cc")],
            Self::LookCalculation => &[],
            Self::LookTotal => &[(Bold, "yes")],
            Self::LookNote => &[(Italic, "yes"), (Color, "#808080")],
            _ => return None,
        };
        let mut look = Look::default();
        for attribute in [Bold, Italic, Color, Fill] {
            look.set(attribute, attribute.default());
        }
        for (attribute, value) in own {
            look.set(*attribute, value);
        }
        Some(look)
    }

    /// The ways to paste, in groups.
    pub(crate) const PASTES: &[&[Self]] = &[
        &[
            Self::PasteAndWidths,
            Self::PasteButBorders,
            Self::PasteTurned,
        ],
        &[Self::PasteFormulas, Self::PasteFormulasAndFormats],
        &[
            Self::PasteValues,
            Self::PasteValuesAndFormats,
            Self::PasteValuesAndLooks,
        ],
        &[Self::PasteLooks, Self::PasteLinks],
        &[Self::PasteSpecial],
    ];

    /// How it pastes, if it does.
    pub(crate) fn paste(self) -> Option<sheet_core::Paste> {
        Some(match self {
            Self::Paste => sheet_core::Paste::default(),
            Self::PasteTurned => sheet_core::Paste {
                turned: true,
                ..sheet_core::Paste::default()
            },
            Self::PasteAndWidths => What::AllAndWidths.into(),
            Self::PasteButBorders => What::AllButBorders.into(),
            Self::PasteFormulas => What::Formulas.into(),
            Self::PasteFormulasAndFormats => What::FormulasAndFormats.into(),
            Self::PasteValues => What::Values.into(),
            Self::PasteValuesAndFormats => What::ValuesAndFormats.into(),
            Self::PasteValuesAndLooks => What::ValuesAndLooks.into(),
            Self::PasteLooks => What::Looks.into(),
            Self::PasteLinks => What::Links.into(),
            _ => return None,
        })
    }
}

impl Command {
    pub fn icon(self, p: Colors) -> Option<CommandIcon> {
        self.glyph()
            .map(|glyph| CommandIcon::new(glyph, self.family(), p))
    }

    /// The number format that it gives.
    pub(crate) fn number_format(
        self,
        Habits { order, numbers }: Habits,
    ) -> Option<Cow<'static, str>> {
        Some(match self {
            Self::AsGeneral => "general".into(),
            Self::AsNumber => "#,##0.00".into(),
            Self::AsWhole => "#,##0".into(),
            Self::AsAccounting => formats::ACCOUNTING.into(),
            Self::AsMultiple => "0.0\"x\"".into(),
            Self::AsMoney => {
                let locale = sys_locale::get_locale().unwrap_or_default();
                NumberStyle::usual(Kind::Money, Habits { order, numbers }, &locale)
                    .code()
                    .into()
            }
            Self::AsPercent => "0%".into(),
            Self::AsDate => order.format().into(),
            Self::AsLongDate => numbers.words.names().long.into(),
            Self::AsTime => "hh:mm".into(),
            Self::AsText => "@".into(),
            _ => return None,
        })
    }

    /// What it is called where its verb is known already.
    pub(crate) fn short_label(self) -> SharedString {
        match self {
            Self::InsertText => tr("text"),
            Self::InsertGrid => tr("grid"),
            Self::InsertTable => tr("table"),
            Self::InsertReport => tr("report"),
            Self::ConfirmAnswer => tr("confirm"),
            Self::NextAnswer => tr("next-to-check"),
            Self::InsertLink => tr("ribbon-link"),
            Self::InsertChart => tr("chart"),
            Self::InsertButtons => tr("filter-buttons"),
            Self::InsertPicture => tr("picture"),
            Self::InsertTextBox => tr("text-box"),
            Self::ShowOnSlide => tr("ribbon-show-on-slide"),
            Self::SortBy => tr("ribbon-sort-by"),
            Self::SplitText => tr("ribbon-split-text"),
            Self::RemoveDuplicates => tr("ribbon-remove-duplicates"),
            Self::Limit => tr("ribbon-limit"),
            Self::Choices => tr("ribbon-choices"),
            Self::ConditionalFormatting => tr("ribbon-conditions"),
            _ => self.label(),
        }
    }

    /// What an editor of text does for it.
    pub(crate) fn in_text(self) -> Option<Box<dyn Action>> {
        use folio_editor::command;
        Some(match self {
            Self::Cut => Box::new(command::Cut),
            Self::Copy => Box::new(command::Copy),
            Self::Paste => Box::new(command::Paste),
            Self::PasteValues => Box::new(command::PasteAndMatchStyle),
            Self::SelectAll => Box::new(command::SelectAll),
            _ => return None,
        })
    }

    /// Whether it does something in the text behind the page.
    pub(crate) fn is_for_text(self) -> bool {
        use Command as C;
        self.in_text().is_some()
            || matches!(
                self,
                C::Undo
                    | C::Redo
                    | C::GoTo
                    | C::NextSheet
                    | C::PreviousSheet
                    | C::ShowFind
                    | C::Replace
                    | C::FindNext
                    | C::FindPrevious
                    | C::ShowPage
                    | C::ShowPlainText
            )
    }

    /// Its row in a menu of the ribbon.
    pub(crate) fn ribbon_item(self, p: Colors) -> PopupMenuItem {
        match self.icon(p) {
            Some(icon) => icon.in_ribbon(p).item(self.label()).action(self.action()),
            None => self.menu_item(p),
        }
    }

    pub(crate) fn menu_item(self, p: Colors) -> PopupMenuItem {
        PopupMenuItem::new(self.label())
            .action(self.action())
            .when_some(self.icon(p), |item, icon| item.icon(icon.menu()))
    }
}

/// The keys of a sheet, for the key context `Sheet` of the window.
pub fn default_keymap() -> &'static str {
    if cfg!(target_os = "macos") {
        include_str!("../keymaps/default-macos.json")
    } else {
        include_str!("../keymaps/default-windows.json")
    }
}

/// The action that a keymap calls so.
pub fn action(name: &str, _: &App) -> Option<Box<dyn Action>> {
    let command = Command::ALL.iter().find(|command| command.name() == name)?;
    Some(command.action())
}
