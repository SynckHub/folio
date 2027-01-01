//! The letters of the ribbon: those of Word for documents and of PowerPoint for presentations, and
//! free ones for what these have not. A sheet has its own, those of Excel.
use slide_format::motion::Act;

use super::{
    Control::{self, Dropdown, Run},
    Menu, Ribbon,
};
use crate::{commands::Command::*, slides::ThingMenu};

pub(super) type Keys = &'static [(&'static str, Control)];

/// What is in front.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Front {
    Document,
    Sheet,
    Slides,
}

/// The letters of the tabs that Word, Excel and PowerPoint have too are theirs.
pub(super) fn of_tab(tab: Ribbon) -> &'static str {
    match tab {
        Ribbon::File => "f",
        Ribbon::Home => "h",
        Ribbon::Insert => "n",
        Ribbon::Format => "o",
        Ribbon::Formulas => "m",
        Ribbon::Data | Ribbon::Animate => "a",
        Ribbon::Review => "r",
        Ribbon::View => "w",
        Ribbon::Output => "p",
        Ribbon::Table => "jt",
        Ribbon::Report => "jp",
        Ribbon::Chart => "jc",
        Ribbon::Shape => "jd",
        Ribbon::Picture => "ji",
        Ribbon::Fields => "d",
    }
}

const TEXT: Keys = &[
    ("ff", Dropdown(Menu::Font)),
    ("fs", Dropdown(Menu::Size)),
    ("fc", Dropdown(Menu::Color)),
    ("fp", Run(PaintLook)),
    ("1", Run(Bold)),
    ("2", Run(Italic)),
    ("3", Run(Underline)),
    ("4", Run(Strike)),
    ("5", Run(Subscript)),
    ("6", Run(Superscript)),
    ("7", Dropdown(Menu::Case)),
    ("e", Run(ClearFormatting)),
    ("u", Run(BulletList)),
    ("a", Dropdown(Menu::Alignment)),
    ("ao", Run(Outdent)),
    ("ai", Run(Indent)),
];
const OF_DOCUMENT: Keys = &[
    ("i", Run(Highlight)),
    ("n", Dropdown(Menu::Numbering)),
    ("l", Dropdown(Menu::Styles)),
    ("h", Dropdown(Menu::CellFill)),
    ("b", Dropdown(Menu::CellLines)),
    ("m", Run(CleanUpFormatting)),
];
const OF_SLIDE: Keys = &[
    ("j", Run(Highlight)),
    ("n", Run(NumberedList)),
    ("at", Dropdown(Menu::Thing(ThingMenu::Vertical))),
    ("sf", Dropdown(Menu::Thing(ThingMenu::Fill))),
    ("so", Dropdown(Menu::Thing(ThingMenu::Border))),
    ("g", Dropdown(Menu::Arrange)),
];
const HOME_OF_DOCUMENT: Keys = &[("g", Run(TrackChanges))];
const EVERY_HOME: Keys = &[
    ("w", Run(Save)),
    ("z", Run(Undo)),
    ("y", Run(Redo)),
    ("fd", Run(ShowFind)),
    ("r", Run(Replace)),
    ("p", Run(InsertPicture)),
    ("t", Dropdown(Menu::NewTable)),
];
const PAGE: Keys = &[
    ("m", Dropdown(Menu::Margins)),
    ("o", Dropdown(Menu::Orientation)),
    ("sz", Dropdown(Menu::Paper)),
    ("j", Dropdown(Menu::Columns)),
    ("n", Dropdown(Menu::PageNumbers)),
    ("f", Dropdown(Menu::Notes)),
    ("sd", Dropdown(Menu::PaperSides)),
    ("c", Dropdown(Menu::Cover)),
    ("w", Dropdown(Menu::Watermark)),
    ("h", Run(EditHeader)),
    ("e", Run(EditFooter)),
    ("sp", Run(PageSettings)),
];
const COMMENTS: Keys = &[
    ("c", Run(NewComment)),
    ("w", Run(ShowComments)),
    ("v", Run(PreviousComment)),
    ("n", Run(NextComment)),
    ("o", Run(ResolveComment)),
    ("d", Run(DeleteComment)),
    ("k", Run(ShowFind)),
    ("l", Run(Replace)),
];
const SPELLING: Keys = &[("s", Run(ToggleSpelling)), ("u", Dropdown(Menu::Language))];
const COMPARING: Keys = &[("m", Dropdown(Menu::Compare)), ("e", Run(ToggleReview))];
const FILE: Keys = &[
    ("n", Dropdown(Menu::New)),
    ("o", Dropdown(Menu::Open)),
    ("s", Run(Save)),
    ("a", Run(SaveAs)),
    ("e", Dropdown(Menu::Export)),
    ("p", Run(Print)),
    ("i", Run(Properties)),
    ("t", Run(Settings)),
    ("c", Run(CloseTab)),
];

/// Those of a tab, without the letters of the tab itself. Of a sheet they are what the window has
/// for it beside its own.
fn keys(front: Front, tab: Ribbon) -> &'static [Keys] {
    use Front::{Document, Sheet, Slides};
    match (front, tab) {
        (Document, Ribbon::File) => &[FILE, &[("x", Run(ExportWord))]],
        (Sheet, Ribbon::File) => &[FILE, &[("x", Run(ExportExcel))]],
        (Slides, Ribbon::File) => &[FILE, &[("x", Run(ExportPowerPoint))]],

        (Document, Ribbon::Home) => &[TEXT, OF_DOCUMENT, EVERY_HOME, HOME_OF_DOCUMENT],
        (Document, Ribbon::Format) => &[TEXT, OF_DOCUMENT],
        (Document, Ribbon::Insert) => &[&[
            ("v", Run(InsertCoverPage)),
            ("b", Run(InsertPageBreak)),
            ("np", Dropdown(Menu::Pages)),
            ("t", Dropdown(Menu::NewTable)),
            ("p", Run(InsertPicture)),
            ("s", Run(InsertFromSheet)),
            ("y", Run(InsertRepeat)),
            ("i", Run(InsertLink)),
            ("rf", Run(InsertCrossReference)),
            ("f", Run(InsertFootnote)),
            ("l", Run(NewComment)),
            ("h", Dropdown(Menu::HeaderFooter)),
            ("oe", Run(EditFooter)),
            ("nu", Dropdown(Menu::PageNumbers)),
            ("x", Run(InsertBox)),
            ("qf", Run(InsertField)),
            ("d", Run(InsertDate)),
            ("u", Run(InsertSymbol)),
            ("k", Run(InsertCheckbox)),
            ("e", Run(InsertHorizontalLine)),
        ]],
        (Document, Ribbon::Output) => &[
            PAGE,
            &[
                ("g", Dropdown(Menu::Page)),
                ("t", Dropdown(Menu::PrintFont)),
                ("i", Dropdown(Menu::PrintSize)),
                ("k", Dropdown(Menu::PrintSpacing)),
                ("d", Dropdown(Menu::Headings)),
                ("ln", Dropdown(Menu::LineNumbers)),
                ("bp", Run(InsertPageBreak)),
                ("p", Run(Print)),
                ("x", Dropdown(Menu::Export)),
            ],
        ],
        (Document, Ribbon::Review) => &[
            COMMENTS,
            SPELLING,
            &[
                ("g", Run(TrackChanges)),
                ("f", Run(PreviousChange)),
                ("h", Run(NextChange)),
                ("a", Dropdown(Menu::Accept)),
                ("j", Dropdown(Menu::Reject)),
                ("m", Dropdown(Menu::Compare)),
                ("e", Run(ToggleReview)),
                ("t", Run(ShowTerms)),
                ("y", Run(ReadyToSend)),
                ("b", Run(MailMerge)),
            ],
        ],
        (Document, Ribbon::View) => &[&[
            ("f", Dropdown(Menu::TextFont)),
            ("z", Dropdown(Menu::TextSize)),
            ("s", Dropdown(Menu::Spacing)),
            ("w", Dropdown(Menu::Width)),
            ("m", Dropdown(Menu::Sides)),
            ("h", Dropdown(Menu::Show)),
            ("o", Dropdown(Menu::Fold)),
            ("d", Run(ToggleDictationBar)),
            ("j", Run(ActualSize)),
            ("k", Run(ShowOutline)),
            ("p", Run(ShowRichText)),
            ("x", Run(ShowPlainText)),
        ]],

        (Slides, Ribbon::Home) => &[
            TEXT,
            OF_SLIDE,
            EVERY_HOME,
            &[
                ("i", Run(NewSlide)),
                ("l", Dropdown(Menu::Layout)),
                ("x", Run(InsertText)),
                ("sh", Dropdown(Menu::Shapes)),
            ],
        ],
        (Slides, Ribbon::Format) => &[
            TEXT,
            OF_SLIDE,
            &[("m", Run(ShowFormat)), ("d", Dropdown(Menu::Design))],
        ],
        (Slides, Ribbon::Insert) => &[&[
            ("si", Run(NewSlide)),
            ("sa", Dropdown(Menu::NewSlide)),
            ("sh", Dropdown(Menu::Shapes)),
            ("x", Run(InsertText)),
            ("p", Run(InsertPicture)),
            ("t", Dropdown(Menu::NewTable)),
            ("e", Run(InsertLine)),
            ("c", Run(InsertFromSheet)),
            ("m", Run(InsertNumber)),
            ("b", Run(InsertNote)),
            ("g", Run(InsertCircle)),
            ("r", Run(InsertFrame)),
            ("i", Run(InsertLink)),
            ("y", Run(InsertSource)),
            ("l", Run(NewComment)),
            ("qf", Run(InsertField)),
            ("d", Run(InsertDate)),
            ("u", Run(InsertSymbol)),
        ]],
        (Slides, Ribbon::Animate) => &[&[
            ("t", Dropdown(Menu::Transition)),
            ("s", Dropdown(Menu::Animation)),
            ("c", Run(ShowAnimations)),
            ("p", Run(PlaySlide)),
            ("r", Run(Present)),
            ("b", Run(PresentFromStart)),
        ]],
        (Slides, Ribbon::Review) => &[COMMENTS, SPELLING],
        (Slides, Ribbon::View) => &[&[
            ("c", Run(Present)),
            ("b", Run(PresentFromStart)),
            ("e", Run(Rehearse)),
            ("h", Run(HideSlide)),
            ("i", Run(AllSlides)),
            ("l", Run(SlideThumbnails)),
            ("pn", Run(SlideNotes)),
            ("s", Run(SlideGuides)),
            ("g", Run(SlideGridlines)),
            ("d", Run(ToggleDictationBar)),
            ("j", Run(ActualSize)),
        ]],
        (Slides, Ribbon::Shape) => &[&[
            ("sh", Dropdown(Menu::Shapes)),
            ("e", Dropdown(Menu::Thing(ThingMenu::Shape))),
            ("sf", Dropdown(Menu::Thing(ThingMenu::Fill))),
            ("so", Dropdown(Menu::Thing(ThingMenu::Border))),
            ("sw", Dropdown(Menu::Thing(ThingMenu::Thickness))),
            ("sd", Dropdown(Menu::Thing(ThingMenu::Dash))),
            ("sa", Dropdown(Menu::Thing(ThingMenu::Ends))),
            ("m", Run(ShowFormat)),
            ("v", Run(CropPicture)),
            ("p", Run(PaintLook)),
            ("l", Dropdown(Menu::Alignment)),
            ("t", Dropdown(Menu::Thing(ThingMenu::Vertical))),
            ("af", Run(BringToFront)),
            ("ae", Run(SendToBack)),
            ("aa", Dropdown(Menu::LineUp)),
            ("g", Dropdown(Menu::Arrange)),
            ("d", Run(DuplicateThing)),
            ("x", Run(DeleteThing)),
        ]],

        (Sheet, Ribbon::Insert) => &[&[("u", Run(InsertSymbol))]],
        (Sheet, Ribbon::Review) => &[
            SPELLING,
            COMPARING,
            &[("h", Run(ShowHistory)), ("k", Run(ShowChecks))],
        ],
        (Sheet, Ribbon::View) => &[&[("d", Run(ToggleDictationBar)), ("j", Run(ActualSize))]],
        (Sheet | Slides, Ribbon::Output) => &[&[
            ("m", Run(PageSettings)),
            ("sz", Run(PageSettings)),
            ("i", Run(Print)),
            ("x", Run(ExportPdf)),
        ]],

        (Document | Slides, Ribbon::Table) => &[&[
            ("i", Dropdown(Menu::TableInsert)),
            ("a", Run(TableInsertRowAbove)),
            ("be", Run(TableInsertRowBelow)),
            ("l", Run(TableInsertColumnLeft)),
            ("r", Run(TableInsertColumnRight)),
            ("d", Dropdown(Menu::TableDelete)),
            ("m", Dropdown(Menu::TableMerge)),
            ("p", Run(TableSplit)),
            ("n", Dropdown(Menu::TableAlignment)),
            ("h", Dropdown(Menu::CellFill)),
            ("bo", Dropdown(Menu::CellLines)),
            ("w", Dropdown(Menu::ColumnWidth)),
            ("y", Run(TableEqualColumns)),
            ("f", Run(TableFitColumns)),
            ("k", Dropdown(Menu::TableSelect)),
            ("so", Run(SortUp)),
            ("sd", Run(SortDown)),
            ("v", Run(TableToText)),
        ]],
        (_, Ribbon::Fields) => &[&[
            ("n", Run(NewField)),
            ("g", Run(NewFieldGroup)),
            ("r", Run(RenameField)),
            ("d", Run(DeleteField)),
            ("u", Run(ShowFieldUses)),
            ("f", Run(ToggleUnfilledFields)),
            ("s", Control::FieldSearch),
        ]],
        (_, Ribbon::Picture) => &[&[("o", Run(OpenImageInDefaultApp)), ("c", Run(CopyImage))]],
        _ => &[],
    }
}

/// What Word and PowerPoint have in tabs that are not here, with the letters of those too.
const REFERENCES: Keys = &[
    ("st", Run(InsertContents)),
    ("sf", Run(InsertFootnote)),
    ("srf", Run(InsertCrossReference)),
];
const SLIDE_SHOW: Keys = &[
    ("sb", Run(PresentFromStart)),
    ("sc", Run(Present)),
    ("sh", Run(HideSlide)),
    ("st", Run(Rehearse)),
    ("gs", Dropdown(Menu::Thing(ThingMenu::Paper))),
    ("gf", Dropdown(Menu::Thing(ThingMenu::Font))),
    ("gc", Dropdown(Menu::Thing(ThingMenu::Accent))),
    ("kt", Dropdown(Menu::Transition)),
];

impl Menu {
    /// The letters of what is in it, after its own.
    fn keys(self) -> Keys {
        match self {
            Self::Styles => &[
                ("n", Run(Normal)),
                ("1", Run(Heading1)),
                ("2", Run(Heading2)),
                ("3", Run(Heading3)),
                ("q", Run(Quote)),
            ],
            Self::Case => &[
                ("s", Run(SentenceCase)),
                ("l", Run(LowerCase)),
                ("u", Run(UpperCase)),
                ("c", Run(WordsCase)),
            ],
            Self::Numbering => &[
                ("n", Run(NumberedList)),
                ("h", Run(NumberHeadings)),
                ("s", Run(StartNumberingAt)),
                ("r", Run(Renumber)),
                ("f", Run(FreezeNumbers)),
                ("a", Run(MakeNumbersAutomatic)),
                ("c", Run(CheckNumbering)),
                ("u", Run(MoveClauseUp)),
                ("d", Run(MoveClauseDown)),
                ("p", Run(PromoteClause)),
                ("e", Run(DemoteClause)),
            ],
            Self::Alignment => &[
                ("l", Run(AlignLeft)),
                ("c", Run(AlignCenter)),
                ("r", Run(AlignRight)),
                ("j", Run(Justify)),
            ],
            Self::TableInsert => &[
                ("a", Run(TableInsertRowAbove)),
                ("b", Run(TableInsertRowBelow)),
                ("l", Run(TableInsertColumnLeft)),
                ("r", Run(TableInsertColumnRight)),
            ],
            Self::TableDelete => &[
                ("r", Run(TableDeleteRow)),
                ("c", Run(TableDeleteColumn)),
                ("t", Run(TableDelete)),
            ],
            Self::TableMerge => &[
                ("r", Run(TableMergeRight)),
                ("d", Run(TableMergeDown)),
                ("s", Run(TableSplit)),
            ],
            Self::TableAlignment => &[
                ("l", Run(TableAlignLeft)),
                ("c", Run(TableAlignCenter)),
                ("r", Run(TableAlignRight)),
            ],
            Self::TableSelect => &[
                ("r", Run(TableSelectRow)),
                ("c", Run(TableSelectColumn)),
                ("t", Run(TableSelectAll)),
            ],
            Self::Page => PAGE,
            Self::Pages => &[
                ("b", Run(InsertPageBreak)),
                ("v", Run(InsertCoverPage)),
                ("p", Run(InsertContentsPage)),
                ("t", Run(InsertContents)),
            ],
            Self::HeaderFooter => &[
                ("e", Run(EditHeader)),
                ("f", Run(EditFooter)),
                ("n", Dropdown(Menu::PageNumbers)),
                ("h", Run(DesignHeader)),
                ("o", Run(DesignFooter)),
                ("l", Run(DesignLetterhead)),
                ("t", Run(DesignFirstFooter)),
            ],
            Self::Headings => &[
                ("f", Dropdown(Menu::HeadingFont)),
                ("c", Dropdown(Menu::HeadingColor)),
            ],
            Self::Accept => &[("c", Run(AcceptChange)), ("a", Run(AcceptAllChanges))],
            Self::Reject => &[("c", Run(RejectChange)), ("a", Run(RejectAllChanges))],
            Self::Compare => &[
                ("s", Run(CompareLastSave)),
                ("v", Run(CompareHead)),
                ("f", Run(CompareFile)),
                ("x", Run(StopComparing)),
            ],
            Self::Show => &[
                ("m", Run(ToggleMarkup)),
                ("n", Run(ToggleLineNumbers)),
                ("s", Run(ToggleSpelling)),
                ("o", Run(ToggleOccurrences)),
            ],
            Self::Fold => &[
                ("f", Run(Fold)),
                ("u", Run(Unfold)),
                ("a", Run(FoldAllHeadings)),
                ("e", Run(UnfoldAll)),
            ],
            Self::New => &[
                ("f", Run(NewFolio)),
                ("t", Run(NewFromTemplate)),
                ("d", Run(NewDocument)),
                ("s", Run(NewSheet)),
                ("p", Run(NewPresentation)),
            ],
            Self::Open => &[
                ("o", Run(OpenFile)),
                ("f", Run(OpenFolder)),
                ("k", Run(OpenFromSynckHub)),
                ("s", Run(OpenShared)),
            ],
            Self::Export => &[
                ("p", Run(ExportPdf)),
                ("w", Run(ExportWordChanges)),
                ("c", Run(ExportCsv)),
                ("r", Run(ReadyToSend)),
                ("m", Run(MailMerge)),
            ],
            Self::Arrange => &[
                ("r", Run(BringToFront)),
                ("k", Run(SendToBack)),
                ("f", Run(BringForward)),
                ("b", Run(SendBackward)),
                ("g", Run(GroupThings)),
                ("u", Run(UngroupThings)),
                ("a", Dropdown(Menu::LineUp)),
                ("or", Run(RotateRight)),
                ("ol", Run(RotateLeft)),
                ("oh", Run(FlipAcross)),
                ("ov", Run(FlipDown)),
                ("x", Run(BackToLayout)),
            ],
            Self::LineUp => &[
                ("l", Run(LineUpLeft)),
                ("c", Run(LineUpCenter)),
                ("r", Run(LineUpRight)),
                ("t", Run(LineUpTop)),
                ("m", Run(LineUpMiddle)),
                ("b", Run(LineUpBottom)),
                ("h", Run(SpaceAcross)),
                ("v", Run(SpaceDown)),
                ("a", Run(AlignToSlide)),
            ],
            Self::Animation => &[
                ("e", Dropdown(Menu::Act(Act::Enter))),
                ("m", Dropdown(Menu::Act(Act::Emphasis))),
                ("p", Dropdown(Menu::Act(Act::Move))),
                ("x", Dropdown(Menu::Act(Act::Exit))),
            ],
            Self::Design => &[
                ("s", Dropdown(Menu::Thing(ThingMenu::Paper))),
                ("f", Dropdown(Menu::Thing(ThingMenu::Font))),
                ("z", Dropdown(Menu::Thing(ThingMenu::TextSize))),
                ("c", Dropdown(Menu::Thing(ThingMenu::Accent))),
            ],
            _ => &[],
        }
    }
}

/// With what is in its menus, after its own letters.
fn with_inside(keys: String, control: Control, all: &mut Vec<(String, Control)>) {
    if let Dropdown(menu) = control {
        for (own, inside) in menu.keys() {
            with_inside(format!("{keys}{own}"), *inside, all);
        }
    }
    all.push((keys, control));
}

/// All letters of a tab, after those of the tab itself.
pub(super) fn of(front: Front, tab: Ribbon) -> Vec<(String, Control)> {
    all(of_tab(tab), &keys(front, tab).concat())
}

/// Those of no tab.
pub(super) fn of_none(front: Front) -> Vec<(String, Control)> {
    let keys = match front {
        Front::Document => REFERENCES,
        Front::Slides => SLIDE_SHOW,
        Front::Sheet => &[],
    };
    all("", keys)
}

fn all(start: &str, keys: &[(&'static str, Control)]) -> Vec<(String, Control)> {
    let mut all = Vec::new();
    for (own, control) in keys {
        with_inside(format!("{start}{own}"), *control, &mut all);
    }
    all
}

/// For what the user put in Home without letters of its own, as many as there are.
pub(super) fn of_own(index: usize) -> Option<String> {
    let sign = "123456789abcdefghijklmnopqrstuvwxyz".chars().nth(index)?;
    Some(format!("{}q{sign}", of_tab(Ribbon::Home)))
}

#[cfg(test)]
mod tests {
    use super::super::{
        DEFAULT_HOME, SHEET_FILE, SHEET_INSERT, SHEET_REVIEW, SHEET_TABS, SHEET_VIEW, SLIDES_TABS,
        TABS, slides_groups, tab_groups,
    };
    use super::*;
    use crate::commands::Command;

    /// What is done at once cannot be the start of something else, and nothing has the letters
    /// of another.
    fn check(all: &[(String, bool)]) {
        for (index, (keys, is_done)) in all.iter().enumerate() {
            for (longer, _) in all.iter().skip(index + 1) {
                assert_ne!(keys, longer);
            }
            for (longer, _) in all.iter().filter(|(longer, _)| longer != keys) {
                assert!(
                    !is_done || !longer.starts_with(keys.as_str()),
                    "{keys} and {longer}"
                );
            }
        }
    }

    fn plain(all: &[(String, Control)]) -> Vec<(String, bool)> {
        let plain = all.iter();
        let plain = plain.map(|(keys, control)| (keys.clone(), matches!(control, Run(_))));
        plain.collect()
    }

    #[test]
    fn letters_are_of_one_thing_and_everything_has_them() {
        let own = |tab| match tab {
            Ribbon::Home => DEFAULT_HOME,
            _ => tab_groups(tab),
        };
        let sheet = |tab| match tab {
            Ribbon::File => SHEET_FILE,
            Ribbon::Insert => SHEET_INSERT,
            Ribbon::Review => SHEET_REVIEW,
            Ribbon::View => SHEET_VIEW,
            _ => &[],
        };
        type Groups = fn(Ribbon) -> &'static [&'static [Control]];
        let fronts: [(Front, &[(Ribbon, Command)], &[Ribbon], Groups); 3] = [
            (
                Front::Document,
                TABS,
                &[
                    Ribbon::Table,
                    Ribbon::Output,
                    Ribbon::Fields,
                    Ribbon::Picture,
                ],
                own,
            ),
            (
                Front::Slides,
                SLIDES_TABS,
                &[Ribbon::Table, Ribbon::Shape],
                slides_groups,
            ),
            (Front::Sheet, SHEET_TABS, &[Ribbon::Output], sheet),
        ];
        let mut missing = Vec::new();
        for (front, tabs, more, groups) in fronts {
            let mut all = plain(&of_none(front));
            for tab in tabs.iter().map(|(tab, _)| *tab).chain(more.iter().copied()) {
                let keys = of(front, tab);
                for control in groups(tab).iter().copied().flatten() {
                    if keys.iter().all(|(_, of)| of != control) {
                        missing.push(format!("{front:?} {}: {}", of_tab(tab), control.id()));
                    }
                }
                all.extend(plain(&keys));
                all.push((of_tab(tab).into(), false));
                if front == Front::Sheet
                    && let Some(of_sheet) = super::super::of_sheet(tab)
                {
                    let keys = sheet_view::all_keys(of_sheet);
                    all.extend(
                        keys.map(|(keys, is_done)| (format!("{}{keys}", of_tab(tab)), is_done)),
                    );
                }
            }
            check(&all);
        }
        assert!(missing.is_empty(), "{missing:#?}");
    }
}
