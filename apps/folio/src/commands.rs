use gpui_kit::{component::menu::PopupMenuItem, prelude::*, *};

use crate::{
    Workspace,
    chrome::CommandIcon,
    l10n::tr,
    palette::{CommandFamily, Palette as UiPalette},
    preferences::ReadingWidth,
    ui_assets::regular,
};

macro_rules! commands {
    (@glyph $glyph:ident) => { Some(regular::$glyph) };
    (@glyph) => { None };
    ($($name:ident => $label:literal, $family:ident $(, $glyph:ident)?;)+) => {
        gpui_kit::actions!(folio, [$($name),+]);

        #[derive(Clone, Copy, PartialEq, Eq)]
        pub(crate) enum Command { $($name),+ }

        impl Command {
            pub(crate) const ALL: &[Self] = &[$(Self::$name),+];

            pub(crate) const fn family(self) -> CommandFamily {
                match self { $(Self::$name => CommandFamily::$family),+ }
            }

            pub(crate) const fn glyph(self) -> Option<&'static str> {
                match self { $(Self::$name => commands!(@glyph $($glyph)?)),+ }
            }

            pub(crate) fn label(self) -> SharedString {
                match self { $(Self::$name => tr($label)),+ }
            }

            #[cfg(target_os = "macos")]
            fn menu_item(self) -> MenuItem {
                match self { $(Self::$name => MenuItem::action(self.label(), $name)),+ }
            }

            pub(crate) fn name(self) -> &'static str {
                match self { $(Self::$name => concat!("folio::", stringify!($name))),+ }
            }

            pub(crate) fn action(self) -> Box<dyn Action> {
                match self { $(Self::$name => Box::new($name)),+ }
            }
        }

        pub(crate) fn listen(root: Div, cx: &Context<Workspace>) -> Div {
            root$(.on_action(cx.listener(|workspace, _: &$name, window, cx| {
                workspace.run(Command::$name, window, cx);
            })))+
        }
    };
}

commands! {
    NewFolio => "new-folio", Blue, FOLDER_ADD;
    NewDocument => "new-document", Blue, DOCUMENT_ADD;
    NewSheet => "new-sheet", Blue, DOCUMENT_TABLE;
    NewPresentation => "new-presentation", Blue, SLIDE_TEXT;
    AddSheet => "explorer-add-sheet", Green, TABLE_ADD;
    NewFromTemplate => "new-from-template", Blue, DOCUMENT_MULTIPLE;
    OpenTour => "open-tour", Blue, BOOK_OPEN;
    OpenFile => "open-file", Blue, DOCUMENT_TEXT;
    OpenFolder => "open-folder", Blue, FOLDER_OPEN;
    OpenShared => "open-shared", Blue, LINK;
    OpenFromSynckHub => "open-from-synckhub", Blue;
    Share => "share", Blue;
    Save => "save", Blue, SAVE;
    SaveAs => "save-as", Blue, SAVE_EDIT;
    Properties => "properties", Blue, DOCUMENT_SETTINGS;
    PageSettings => "page-settings", Blue, DOCUMENT_SETTINGS;
    ExportPdf => "export-pdf", Blue, DOCUMENT_PDF;
    ExportWord => "export-word", Blue, DOCUMENT_WORD;
    ExportWordChanges => "export-word-changes", Blue, DOCUMENT_WORD;
    ExportPowerPoint => "export-powerpoint", Blue, SLIDE_TEXT;
    ExportExcel => "export-excel", Blue, DOCUMENT_TABLE;
    ExportCsv => "export-csv", Blue, ARROW_EXPORT;
    ReadyToSend => "ready-to-send", Blue, CHECKMARK_CIRCLE;
    MailMerge => "mail-merge", Blue, MAIL;
    CloseTab => "close-tab", Neutral, DISMISS;
    PreviousTab => "previous-tab", Neutral;
    NextTab => "next-tab", Neutral;
    Back => "back", Neutral, ARROW_LEFT;
    Forward => "forward", Neutral, ARROW_RIGHT;
    ShowRichText => "rich-text", Neutral, DOCUMENT_TEXT;
    ShowPlainText => "plain-text", Neutral, CODE;
    ToggleOutput => "output", Neutral, PREVIEW_BESIDE;
    ExpandOutput => "output-alone", Neutral;
    ScrollTogether => "scroll-together", Neutral, LINK;
    ToggleSidebar => "toggle-sidebar", Neutral, PANEL_RIGHT;
    ShowHistory => "history", Neutral, HISTORY;
    ToggleReview => "toggle-review", Neutral, DOCUMENT_EDIT;
    ShowTerms => "terms", Neutral, BOOK_OPEN;
    ShowAnswers => "answers", Neutral, QUESTION;
    ShowChecks => "checks", Neutral, CHECKMARK_CIRCLE;
    ShowFormat => "slides-format", Neutral, FORMAT;
    ShowReport => "report", Neutral, DATA_BAR;
    ShowNames => "names", Neutral, TAG;
    ShowAnimations => "slides-animations-panel", Neutral, ANIMATE;
    PlaySlide => "slides-play", Neutral, PLAY;
    GoToDefinition => "go-to-definition", Neutral;
    RevealOnSlide => "reveal-on-slide", Neutral, SLIDE_TEXT;
    NewComment => "new-comment", Green, COMMENT_ADD;
    SummariseSelection => "summarise-selection", Neutral, CHAT_SPARKLE;
    RewriteSelection => "rewrite-selection", Neutral, CHAT_SPARKLE;
    ShowComments => "comments", Neutral, COMMENT;
    NextComment => "next-comment", Neutral, ARROW_DOWN;
    PreviousComment => "previous-comment", Neutral, ARROW_UP;
    ResolveComment => "resolve-comment", Green, COMMENT_CHECK;
    DeleteComment => "delete-comment", Red, DELETE;
    ToggleRibbon => "toggle-ribbon", Neutral;
    ShowFiles => "toggle-left-sidebar", Neutral, PANEL_LEFT;
    ShowExplorer => "explorer", Neutral, DOCUMENT_MULTIPLE;
    ExplorerContextMenu => "explorer-context-menu", Neutral;
    RenameExplorerDocument => "explorer-rename-document", Neutral, EDIT;
    ShowContents => "contents", Neutral;
    ShowAgent => "agent", Neutral, CHAT_SPARKLE;
    ShowOutline => "outline", Neutral, TEXT_BULLET_LIST_TREE;
    ShowFind => "find", Neutral, SEARCH;
    FindNext => "find-next", Neutral, ARROW_DOWN;
    FindPrevious => "find-previous", Neutral, ARROW_UP;
    SearchWorkspace => "search-workspace", Neutral, SEARCH_FILES;
    ShowFields => "fields", Neutral, TEXT_EDIT_STYLE;
    ShowHomeRibbon => "home", Neutral;
    ShowFileRibbon => "file-menu", Neutral;
    ShowInsertRibbon => "insert", Neutral;
    ShowFormatRibbon => "format", Neutral;
    ShowAnimateRibbon => "slides-animations", Neutral;
    ShowReviewRibbon => "review", Neutral;
    ShowViewRibbon => "view", Neutral;
    ShowTableRibbon => "table-context-tab", Neutral;
    ShowShapeRibbon => "slides-shape", Neutral;
    ShowReportRibbon => "report-context-tab", Neutral;
    ShowChartRibbon => "chart-context-tab", Neutral;
    ShowFieldsRibbon => "fields", Neutral;
    ShowPictureRibbon => "ribbon-picture", Neutral;
    ShowFormulasRibbon => "formulas", Neutral;
    ShowDataRibbon => "data", Neutral;
    NewField => "fields-new", Green, ADD;
    NewFieldGroup => "fields-new-group", Green, FOLDER_ADD;
    RenameField => "fields-rename", Neutral, EDIT;
    DeleteField => "fields-delete", Red, DELETE;
    ShowFieldUses => "fields-go-to-uses", Neutral, TEXT_BULLET_LIST;
    ToggleUnfilledFields => "fields-unfilled-filter", Neutral, FILTER;
    OpenImageInDefaultApp => "image-open-in-default-app", Blue, OPEN;
    CopyImage => "copy", Orange, COPY;
    TableInsertRowAbove => "table-insert-row-above", Green, TABLE_STACK_ABOVE;
    TableInsertRowBelow => "table-insert-row-below", Green, TABLE_STACK_BELOW;
    TableInsertColumnLeft => "table-insert-column-left", Green, TABLE_STACK_LEFT;
    TableInsertColumnRight => "table-insert-column-right", Green, TABLE_STACK_RIGHT;
    TableDeleteRow => "table-delete-row", Red, TABLE_DELETE_ROW;
    TableDeleteColumn => "table-delete-column", Red, TABLE_DELETE_COLUMN;
    TableDelete => "table-delete", Red, TABLE_DISMISS;
    TableMergeRight => "table-merge-right", Green, TABLE_MERGE_RIGHT;
    TableMergeDown => "table-merge-down", Green, TABLE_MERGE_DOWN;
    TableSplit => "table-split", Green, TABLE_SPLIT;
    TableAlignLeft => "table-align-left", Neutral, TEXT_ALIGN_LEFT;
    TableAlignCenter => "table-align-center", Neutral, TEXT_ALIGN_CENTER;
    TableAlignRight => "table-align-right", Neutral, TEXT_ALIGN_RIGHT;
    TableFitColumns => "table-fit-columns", Neutral, ARROW_FIT;
    TableEqualColumns => "table-equal-columns", Neutral, TABLE_EQUAL_COLUMNS;
    SortUp => "sort-up", Neutral, TEXT_SORT_ASCENDING;
    SortDown => "sort-down", Neutral, TEXT_SORT_DESCENDING;
    TableSelectRow => "table-select-row", Neutral, TABLE_SELECT_ROW;
    TableMerge => "table-merge", Green, TABLE_CELLS_MERGE;
    TableSelectColumn => "table-select-column", Neutral, TABLE_COLUMN_TOP_BOTTOM;
    TableSelectAll => "table-select-all", Neutral, TABLE;
    ToggleMarkup => "show-markup", Neutral;
    Fold => "fold", Neutral;
    Unfold => "unfold", Neutral;
    FoldAllHeadings => "fold-all-headings", Neutral;
    UnfoldAll => "unfold-all", Neutral;
    ToggleSpelling => "spelling-check", Neutral, TEXT_PROOFING;
    ToggleOccurrences => "highlight-occurrences", Neutral;
    ToggleDictationBar => "toggle-dictation-bar", Neutral, MIC;
    ToggleLineNumbers => "formatted-line-numbers", Neutral;
    Normal => "normal", Neutral;
    Heading1 => "heading-1", Neutral;
    Heading2 => "heading-2", Neutral;
    Heading3 => "heading-3", Neutral;
    Quote => "quote", Neutral;
    Bold => "bold", Neutral, TEXT_BOLD;
    Italic => "italic", Neutral, TEXT_ITALIC;
    Underline => "underline", Neutral, TEXT_UNDERLINE;
    Strike => "strike", Neutral, TEXT_STRIKETHROUGH;
    Superscript => "superscript", Neutral, TEXT_SUPERSCRIPT;
    Subscript => "subscript", Neutral, TEXT_SUBSCRIPT;
    Highlight => "highlight", Neutral, HIGHLIGHT;
    BulletList => "bullet-list", Neutral, TEXT_BULLET_LIST;
    NumberedList => "numbered-list", Neutral, TEXT_NUMBER_LIST_LTR;
    NumberHeadings => "number-headings", Neutral, NUMBER_SYMBOL;
    AlignLeft => "align-left", Neutral, TEXT_ALIGN_LEFT;
    AlignCenter => "align-center", Neutral, TEXT_ALIGN_CENTER;
    AlignRight => "align-right", Neutral, TEXT_ALIGN_RIGHT;
    Justify => "justify", Neutral, TEXT_ALIGN_JUSTIFY;
    Indent => "indent", Neutral, TEXT_INDENT_INCREASE;
    Outdent => "outdent", Neutral, TEXT_INDENT_DECREASE;
    ClearFormatting => "clear-formatting", Neutral, TEXT_CLEAR_FORMATTING;
    CleanUpFormatting => "clean-up-formatting", Neutral, BROOM;
    PaintLook => "paint-look", Neutral, PAINT_BRUSH;
    CopyLook => "copy-look", Neutral;
    PasteLook => "paste-look", Neutral;
    ChangeCase => "change-case", Neutral;
    SentenceCase => "sentence-case", Neutral;
    LowerCase => "lower-case", Neutral;
    UpperCase => "upper-case", Neutral;
    WordsCase => "words-case", Neutral;
    MoveClauseUp => "move-clause-up", Neutral, ARROW_UP;
    MoveClauseDown => "move-clause-down", Neutral, ARROW_DOWN;
    PromoteClause => "promote-clause", Neutral, TEXT_INDENT_DECREASE;
    DemoteClause => "demote-clause", Neutral, TEXT_INDENT_INCREASE;
    Renumber => "renumber", Neutral, TEXT_NUMBER_FORMAT;
    FreezeNumbers => "freeze-numbers", Neutral, PIN;
    MakeNumbersAutomatic => "make-numbers-automatic", Neutral, TEXT_NUMBER_LIST_LTR;
    StartNumberingAt => "start-numbering-at", Neutral, NUMBER_SYMBOL;
    CheckNumbering => "check-numbering", Neutral, TEXT_BULLET_LIST_CHECKMARK;
    Undo => "undo", Neutral, ARROW_UNDO;
    Redo => "redo", Neutral, ARROW_REDO;
    Replace => "replace", Neutral, ARROW_SWAP;
    InsertPicture => "insert-picture", Green, IMAGE;
    ReplacePicture => "slides-replace-picture", Neutral, IMAGE;
    CropPicture => "crop-picture", Neutral, CROP;
    ResetPictureSize => "reset-picture-size", Neutral, ARROW_FIT;
    EditPictureAlt => "edit-picture-alt", Neutral, IMAGE_ALT_TEXT;
    InsertLink => "insert-link", Green, LINK;
    OpenLink => "open-link", Neutral, OPEN;
    RemoveLink => "remove-link", Neutral;
    InsertCrossReference => "insert-cross-reference", Green, NUMBER_SYMBOL;
    InsertFootnote => "insert-footnote", Green, FOOTNOTE;
    InsertField => "insert-field", Green, FIELD;
    InsertFromSheet => "insert-from-sheet", Green, DOCUMENT_TABLE;
    InsertRepeat => "insert-repeat", Green, ARROW_REPEAT_ALL;
    InsertDate => "insert-date", Green, CALENDAR;
    InsertSymbol => "insert-symbol", Green, SYMBOL;
    InsertCheckbox => "insert-checkbox", Green, CHECKBOX;
    EditHeader => "edit-header", Neutral;
    EditFooter => "edit-footer", Neutral;
    DesignHeader => "design-header", Neutral;
    DesignFooter => "design-footer", Neutral;
    DesignLetterhead => "design-letterhead", Neutral;
    DesignFirstFooter => "design-first-footer", Neutral;
    InsertBox => "insert-box", Green, TEXTBOX;
    InsertTable => "insert-table", Green, TABLE;
    TextToTable => "text-to-table", Green, TABLE_SIMPLE;
    TableToText => "table-to-text", Neutral, DOCUMENT_TEXT;
    AllSlides => "slides-all", Neutral, GRID;
    SlideThumbnails => "slides-thumbnails", Neutral, THUMBNAILS;
    SlideNotes => "slides-notes", Neutral, SPEAKER_NOTES;
    Present => "slides-present", Neutral, PRESENT;
    Rehearse => "slides-rehearse", Neutral, CLOCK;
    PresentFromStart => "slides-present-start", Neutral, PRESENT_START;
    HideSlide => "slides-hide", Neutral, EYE_OFF;
    NewSlide => "slides-new", Green, SLIDE_ADD;
    MoveSlideUp => "slides-move-up", Neutral, ARROW_UP;
    MoveSlideDown => "slides-move-down", Neutral, ARROW_DOWN;
    DuplicateSlide => "slides-duplicate", Neutral, COPY;
    DeleteSlide => "slides-delete", Red, DELETE;
    InsertText => "slides-insert-text", Green, TEXTBOX;
    InsertNumber => "slides-insert-number", Green, NUMBER_SYMBOL;
    InsertSource => "slides-insert-source", Green, TAG;
    GoToNumbers => "slides-go-to-numbers", Neutral, TABLE;
    InsertNote => "slides-insert-note", Green, CALLOUT;
    InsertCircle => "slides-insert-circle", Green, OVAL;
    InsertFrame => "slides-insert-frame", Green, FRAME;
    InsertLine => "slides-insert-line", Green, LINE_HORIZONTAL;
    BackToLayout => "slides-back-to-layout", Neutral, ARROW_UNDO;
    BringToFront => "slides-to-front", Neutral, TO_FRONT;
    SendToBack => "slides-to-back", Neutral, TO_BACK;
    BringForward => "slides-forward", Neutral, FORWARD;
    SendBackward => "slides-backward", Neutral, BACKWARD;
    GroupThings => "slides-group-things", Neutral, GROUP;
    UngroupThings => "slides-ungroup-things", Neutral, UNGROUP;
    LineUpLeft => "slides-line-up-left", Neutral, LINE_UP_LEFT;
    LineUpCenter => "slides-line-up-center", Neutral, LINE_UP_CENTER;
    LineUpRight => "slides-line-up-right", Neutral, LINE_UP_RIGHT;
    LineUpTop => "slides-line-up-top", Neutral, LINE_UP_TOP;
    LineUpMiddle => "slides-line-up-middle", Neutral, LINE_UP_MIDDLE;
    LineUpBottom => "slides-line-up-bottom", Neutral, LINE_UP_BOTTOM;
    SpaceAcross => "slides-space-across", Neutral, SPACE_ACROSS;
    SpaceDown => "slides-space-down", Neutral, SPACE_DOWN;
    SlideGuides => "slides-guides", Neutral, GUIDES;
    SlideGridlines => "slides-gridlines", Neutral, GRIDLINES;
    AddUprightGuide => "slides-guide-upright", Neutral;
    AddLevelGuide => "slides-guide-level", Neutral;
    DeleteGuide => "slides-guide-delete", Neutral;
    AlignToSlide => "slides-align-to-slide", Neutral, ALIGN_TO_SLIDE;
    RotateRight => "slides-rotate-right", Neutral, ROTATE_RIGHT;
    RotateLeft => "slides-rotate-left", Neutral, ROTATE_LEFT;
    FlipAcross => "slides-flip-across", Neutral, FLIP_ACROSS;
    FlipDown => "slides-flip-down", Neutral, FLIP_DOWN;
    WriteInThing => "slides-write", Neutral, TEXT_EDIT_STYLE;
    DuplicateThing => "slides-duplicate-thing", Neutral, COPY;
    DeleteThing => "slides-delete-thing", Red, DELETE;
    InsertPageBreak => "insert-page-break", Green, DOCUMENT_PAGE_BREAK;
    InsertHorizontalLine => "insert-horizontal-line", Green, LINE_HORIZONTAL;
    InsertCoverPage => "insert-cover-page", Green, DOCUMENT_TEXT;
    InsertContentsPage => "insert-contents-page", Green, TEXT_BULLET_LIST_TREE;
    InsertContents => "insert-contents", Green, TEXT_BULLET_LIST_TREE;
    Compare => "compare", Neutral, DOCUMENT_MULTIPLE;
    CompareLastSave => "compare-last-save", Neutral, SAVE;
    CompareHead => "compare-head", Neutral, DOCUMENT;
    CompareFile => "compare-file", Neutral, FOLDER_OPEN;
    StopComparing => "stop-comparing", Neutral, DISMISS;
    TrackChanges => "track-changes", Neutral, EDIT;
    NextChange => "next-change", Neutral, ARROW_DOWN;
    PreviousChange => "previous-change", Neutral, ARROW_UP;
    AcceptChange => "accept-change", Green, CHECKMARK;
    RejectChange => "reject-change", Red, DISMISS;
    AcceptAllChanges => "accept-all-changes", Green, CHECKMARK_CIRCLE;
    RejectAllChanges => "reject-all-changes", Red, DISMISS_CIRCLE;
    Print => "print", Blue, PRINT;
    ZoomIn => "zoom-in", Neutral, ZOOM_IN;
    ZoomOut => "zoom-out", Neutral, ZOOM_OUT;
    ActualSize => "actual-size", Neutral;
    TextWidthPage => "same-as-output", Neutral;
    TextWidthNarrow => "narrow", Neutral;
    TextWidthStandard => "standard", Neutral;
    TextWidthWide => "wide", Neutral;
    TextWidthFitWindow => "width-fit-window", Neutral;
    LineSpacingPage => "line-spacing-output", Neutral;
    LineSpacing100 => "line-spacing-100", Neutral;
    LineSpacing115 => "line-spacing-115", Neutral;
    LineSpacingCompact => "line-spacing-compact", Neutral;
    LineSpacingStandard => "line-spacing-standard", Neutral;
    LineSpacing150 => "line-spacing-150", Neutral;
    LineSpacingRoomy => "line-spacing-roomy", Neutral;
    LineSpacing200 => "line-spacing-200", Neutral;
    Palette => "command-palette", Neutral;
    QuickOpen => "quick-open", Neutral;
    CheckForUpdates => "check-for-updates", Neutral;
    Settings => "settings", Neutral, SETTINGS;
    Quit => "quit", Neutral;
}

impl Command {
    pub(crate) fn icon(self, p: UiPalette) -> Option<CommandIcon> {
        self.glyph()
            .map(|glyph| CommandIcon::new(glyph, self.family(), p))
    }

    pub(crate) fn popup_item(self, label: SharedString, p: UiPalette) -> PopupMenuItem {
        PopupMenuItem::new(label)
            .action(self.action())
            .when_some(self.icon(p), |item, icon| item.icon(icon.menu()))
    }

    /// Whether it does something while a sheet is in front, and the sheet has
    /// none of its own for it.
    pub(crate) fn is_beside_sheet(self) -> bool {
        self.of_sheet().is_none()
            && !self.is_comment()
            && (!self.requires_editor() || self == Self::InsertSymbol)
            && !self.of_slides()
            && self.table_command().is_none()
            && !matches!(
                self,
                Self::Properties
                    | Self::ExportWord
                    | Self::ExportWordChanges
                    | Self::ExportPowerPoint
                    | Self::ReadyToSend
                    | Self::MailMerge
                    | Self::ScrollTogether
                    | Self::ShowTerms
                    | Self::GoToDefinition
                    | Self::TrackChanges
                    | Self::NextChange
                    | Self::PreviousChange
                    | Self::EditHeader
                    | Self::EditFooter
                    | Self::InsertCoverPage
                    | Self::InsertContentsPage
            )
    }

    /// The same command of a sheet.
    pub(crate) fn of_sheet(self) -> Option<sheet_view::Command> {
        let name = match self {
            Self::ShowRichText => "ShowPage",
            Self::FoldAllHeadings => "FoldAll",
            _ => self.name().strip_prefix("folio::")?,
        };
        let mut commands = sheet_view::Command::ALL.iter().copied();
        commands.find(|command| command.name().strip_prefix("sheet::") == Some(name))
    }

    pub(crate) fn table_command(self) -> Option<folio_editor::TableCommand> {
        use folio_editor::TableCommand;
        use folio_format::ColumnAlignment;
        Some(match self {
            Self::TableInsertRowAbove => TableCommand::InsertRowAbove,
            Self::TableInsertRowBelow => TableCommand::InsertRowBelow,
            Self::TableInsertColumnLeft => TableCommand::InsertColumnLeft,
            Self::TableInsertColumnRight => TableCommand::InsertColumnRight,
            Self::TableDeleteRow => TableCommand::DeleteRow,
            Self::TableDeleteColumn => TableCommand::DeleteColumn,
            Self::TableDelete => TableCommand::DeleteTable,
            Self::TableMergeRight => TableCommand::MergeRight,
            Self::TableMergeDown => TableCommand::MergeDown,
            Self::TableSplit => TableCommand::Split,
            Self::TableAlignLeft => TableCommand::Align(ColumnAlignment::Left),
            Self::TableAlignCenter => TableCommand::Align(ColumnAlignment::Center),
            Self::TableAlignRight => TableCommand::Align(ColumnAlignment::Right),
            Self::TableFitColumns => TableCommand::FitColumns,
            Self::TableEqualColumns => TableCommand::EqualColumns,
            Self::TableSelectColumn => TableCommand::SelectColumn,
            Self::TableSelectRow => TableCommand::SelectRow,
            Self::TableSelectAll => TableCommand::SelectTable,
            Self::SortUp => TableCommand::Sort { descending: false },
            Self::SortDown => TableCommand::Sort { descending: true },
            _ => return None,
        })
    }

    pub(crate) const LINE_SPACINGS: &[(Command, f64)] = &[
        (Self::LineSpacing100, 1.0),
        (Self::LineSpacing115, 1.15),
        (Self::LineSpacingCompact, 1.25),
        (Self::LineSpacingStandard, 1.4),
        (Self::LineSpacing150, 1.5),
        (Self::LineSpacingRoomy, 1.65),
        (Self::LineSpacing200, 2.0),
    ];

    pub(crate) const TEXT_WIDTHS: &[(Command, ReadingWidth)] = &[
        (Self::TextWidthPage, ReadingWidth::Page),
        (Self::TextWidthNarrow, ReadingWidth::Narrow),
        (Self::TextWidthStandard, ReadingWidth::Standard),
        (Self::TextWidthWide, ReadingWidth::Wide),
        (Self::TextWidthFitWindow, ReadingWidth::FitWindow),
    ];

    pub(crate) fn in_plain_file(self) -> bool {
        use self::Command::*;
        match self {
            Undo | Redo | ShowFind | FindNext | FindPrevious | Replace | AcceptChange
            | RejectChange | AcceptAllChanges | RejectAllChanges => true,
            ShowRichText | ToggleOutput | ExpandOutput | ScrollTogether | ExportWord
            | ExportWordChanges | ExportPowerPoint | ReadyToSend | MailMerge | TrackChanges
            | ShowFields | ShowOutline | ShowTerms | GoToDefinition | EditHeader | EditFooter => {
                false
            }
            comment if comment.is_comment() || comment.of_slides() => false,
            command => !command.requires_editor(),
        }
    }

    pub(crate) fn requires_editor(self) -> bool {
        use self::Command::*;
        matches!(
            self,
            Bold | Italic
                | Underline
                | Strike
                | Superscript
                | Subscript
                | Highlight
                | Normal
                | Heading1
                | Heading2
                | Heading3
                | Quote
                | BulletList
                | NumberedList
                | NumberHeadings
                | AlignLeft
                | AlignCenter
                | AlignRight
                | Justify
                | Indent
                | Outdent
                | ClearFormatting
                | CleanUpFormatting
                | PaintLook
                | CopyLook
                | PasteLook
                | ChangeCase
                | SentenceCase
                | LowerCase
                | UpperCase
                | WordsCase
                | MoveClauseUp
                | MoveClauseDown
                | PromoteClause
                | DemoteClause
                | Renumber
                | FreezeNumbers
                | MakeNumbersAutomatic
                | StartNumberingAt
                | CheckNumbering
                | InsertPageBreak
                | InsertHorizontalLine
                | InsertBox
                | DesignHeader
                | DesignFooter
                | DesignLetterhead
                | DesignFirstFooter
                | InsertContents
                | SummariseSelection
                | RewriteSelection
                | InsertPicture
                | CropPicture
                | ResetPictureSize
                | EditPictureAlt
                | InsertTable
                | TextToTable
                | TableToText
                | InsertLink
                | OpenLink
                | RemoveLink
                | InsertCrossReference
                | InsertFootnote
                | InsertField
                | InsertFromSheet
                | InsertRepeat
                | InsertDate
                | InsertSymbol
                | InsertCheckbox
                | Undo
                | Redo
                | ShowFind
                | FindNext
                | FindPrevious
                | Replace
                | ToggleMarkup
                | Fold
                | Unfold
                | FoldAllHeadings
                | UnfoldAll
                | AcceptChange
                | RejectChange
                | AcceptAllChanges
                | RejectAllChanges
        )
    }
}

pub(crate) use shell::keymap::Keymaps;

pub(crate) fn keymaps(cx: &App) -> Keymaps {
    let action = |name: &str, cx: &App| {
        Command::ALL
            .iter()
            .find(|command| command.name() == name)
            .map(|command| command.action())
            .or_else(|| sheet_view::action(name, cx))
    };
    let mut base: Vec<_> = cx.key_bindings().borrow().bindings().cloned().collect();
    let defaults = if cfg!(target_os = "macos") {
        include_str!("../keymaps/default-macos.json")
    } else {
        include_str!("../keymaps/default-windows.json")
    };
    base.extend(Keymaps::bindings(defaults, "Folio", action, cx).expect("bundled Folio keymap"));
    let sheets = sheet_view::default_keymap();
    base.extend(Keymaps::bindings(sheets, "Sheet", action, cx).expect("bundled sheet keymap"));
    base.extend(crate::fields::bindings());
    base.extend(crate::slides::bindings());
    base.extend(["tab", "shift-tab"].map(|key| {
        KeyBinding::new(
            key,
            gpui_kit::base::actions::Cancel,
            Some("Folio > PopupMenu"),
        )
    }));
    Keymaps::new(base, "Folio", action)
}

pub(crate) const MENUS: &[(&str, &[Command])] = &[
    (
        "app-name",
        &[Command::CheckForUpdates, Command::Settings, Command::Quit],
    ),
    (
        "file-menu",
        &[
            Command::NewFolio,
            Command::NewFromTemplate,
            Command::NewDocument,
            Command::NewSheet,
            Command::NewPresentation,
            Command::AddSheet,
            Command::OpenFile,
            Command::OpenFolder,
            Command::OpenShared,
            Command::Save,
            Command::SaveAs,
            Command::Properties,
            Command::ExportPdf,
            Command::ExportWord,
            Command::ExportWordChanges,
            Command::ExportExcel,
            Command::ExportPowerPoint,
            Command::ExportCsv,
            Command::ReadyToSend,
            Command::MailMerge,
            Command::CloseTab,
            Command::Print,
        ],
    ),
    (
        "edit-menu",
        &[
            Command::Undo,
            Command::Redo,
            Command::ShowFind,
            Command::FindNext,
            Command::FindPrevious,
            Command::Replace,
            Command::SearchWorkspace,
            Command::SummariseSelection,
            Command::RewriteSelection,
        ],
    ),
    (
        "format-menu",
        &[
            Command::Bold,
            Command::Italic,
            Command::Underline,
            Command::Strike,
            Command::Superscript,
            Command::Subscript,
            Command::Highlight,
            Command::Normal,
            Command::Heading1,
            Command::Heading2,
            Command::Heading3,
            Command::Quote,
            Command::BulletList,
            Command::NumberedList,
            Command::NumberHeadings,
            Command::AlignLeft,
            Command::AlignCenter,
            Command::AlignRight,
            Command::Indent,
            Command::Outdent,
            Command::ClearFormatting,
            Command::CleanUpFormatting,
            Command::CopyLook,
            Command::PasteLook,
            Command::SentenceCase,
            Command::LowerCase,
            Command::UpperCase,
            Command::WordsCase,
        ],
    ),
    (
        "insert-menu",
        &[
            Command::InsertCoverPage,
            Command::InsertContentsPage,
            Command::InsertPicture,
            Command::InsertTable,
            Command::TextToTable,
            Command::TableToText,
            Command::InsertLink,
            Command::OpenLink,
            Command::RemoveLink,
            Command::InsertCrossReference,
            Command::InsertFootnote,
            Command::InsertField,
            Command::InsertFromSheet,
            Command::InsertRepeat,
            Command::InsertDate,
            Command::InsertSymbol,
            Command::InsertCheckbox,
            Command::EditHeader,
            Command::EditFooter,
            Command::DesignHeader,
            Command::DesignFooter,
            Command::DesignLetterhead,
            Command::DesignFirstFooter,
            Command::InsertBox,
            Command::InsertPageBreak,
            Command::InsertHorizontalLine,
            Command::InsertContents,
            Command::NewSlide,
            Command::InsertText,
            Command::InsertNumber,
            Command::InsertNote,
            Command::InsertCircle,
            Command::InsertFrame,
            Command::InsertLine,
            Command::InsertSource,
            Command::NewComment,
            Command::ShowComments,
            Command::PreviousComment,
            Command::NextComment,
            Command::ResolveComment,
            Command::DeleteComment,
        ],
    ),
    (
        "slides-arrange",
        &[
            Command::BringToFront,
            Command::BringForward,
            Command::SendBackward,
            Command::SendToBack,
            Command::LineUpLeft,
            Command::LineUpCenter,
            Command::LineUpRight,
            Command::LineUpTop,
            Command::LineUpMiddle,
            Command::LineUpBottom,
            Command::SpaceAcross,
            Command::SpaceDown,
            Command::AlignToSlide,
            Command::RotateRight,
            Command::RotateLeft,
            Command::FlipAcross,
            Command::FlipDown,
            Command::GroupThings,
            Command::UngroupThings,
            Command::BackToLayout,
        ],
    ),
    (
        "go-menu",
        &[Command::Back, Command::Forward, Command::GoToDefinition],
    ),
    (
        "view",
        &[
            Command::Palette,
            Command::QuickOpen,
            Command::ShowPlainText,
            Command::ShowRichText,
            Command::ToggleOutput,
            Command::ExpandOutput,
            Command::ScrollTogether,
            Command::ToggleMarkup,
            Command::Fold,
            Command::Unfold,
            Command::FoldAllHeadings,
            Command::UnfoldAll,
            Command::ToggleLineNumbers,
            Command::ToggleSpelling,
            Command::ToggleOccurrences,
            Command::ToggleDictationBar,
            Command::ShowFiles,
            Command::ShowExplorer,
            Command::ShowOutline,
            Command::ToggleSidebar,
            Command::ToggleReview,
            Command::ShowHistory,
            Command::ShowTerms,
            Command::ShowAnswers,
            Command::ShowChecks,
            Command::ShowFormat,
            Command::ShowReport,
            Command::ShowNames,
            Command::ShowAnimations,
            Command::ShowAgent,
            Command::ToggleRibbon,
            Command::AllSlides,
            Command::SlideThumbnails,
            Command::SlideNotes,
            Command::SlideGuides,
            Command::SlideGridlines,
            Command::Present,
            Command::PresentFromStart,
            Command::Rehearse,
            Command::PlaySlide,
            Command::HideSlide,
            Command::ZoomIn,
            Command::ZoomOut,
            Command::ActualSize,
        ],
    ),
];

#[cfg(target_os = "macos")]
pub(crate) fn install_menus(cx: &App) {
    cx.set_menus(MENUS.iter().map(|(title, commands)| {
        let mut items: Vec<_> = commands.iter().map(|command| command.menu_item()).collect();
        if *title == "edit-menu" {
            use folio_editor::command::{Copy, Cut, Paste, PasteAndMatchStyle, SelectAll};
            items.splice(
                2..2,
                [
                    MenuItem::separator(),
                    MenuItem::os_action(tr("cut"), Cut, OsAction::Cut),
                    MenuItem::os_action(tr("copy"), Copy, OsAction::Copy),
                    MenuItem::os_action(tr("paste"), Paste, OsAction::Paste),
                    MenuItem::action(tr("paste-and-match-style"), PasteAndMatchStyle),
                    MenuItem::os_action(tr("select-all"), SelectAll, OsAction::SelectAll),
                    MenuItem::separator(),
                ],
            );
        }
        if *title == "view" {
            items.push(MenuItem::submenu(
                Menu::new(tr("reading-width")).items(
                    Command::TEXT_WIDTHS
                        .iter()
                        .map(|(command, _)| command.menu_item()),
                ),
            ));
        }
        Menu::new(tr(title)).items(items)
    }));
}
