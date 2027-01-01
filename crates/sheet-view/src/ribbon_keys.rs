//! The letters of a sheet in the ribbon: those of Excel, and free ones for what Excel has not.
use super::ribbon::{Choice, RibbonTab};
use crate::{book_view::ThingList, commands::Command};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Key {
    Do(Command),
    /// A list, whose own letters come after these.
    List(Choice),
    /// The same list for some of its commands, whose letters are with those of the tab.
    Part(Choice),
}

use Key::{Do, List, Part};

type Keys = &'static [(&'static str, Key)];

const FONT: Keys = &[
    ("ff", List(Choice::Font)),
    ("fs", List(Choice::Size)),
    ("fg", Do(Command::LargerText)),
    ("fk", Do(Command::SmallerText)),
    ("fc", List(Choice::Color)),
    ("fp", Do(Command::PaintLook)),
    ("fq", List(Choice::Turn)),
    ("1", Do(Command::Bold)),
    ("2", Do(Command::Italic)),
    ("3", Do(Command::Underline)),
    ("4", Do(Command::Strike)),
    ("h", List(Choice::Fill)),
    ("b", List(Choice::Border)),
    ("n", List(Choice::Format)),
    ("p", Do(Command::AsPercent)),
    ("k", Do(Command::AsNumber)),
    ("0", Do(Command::MoreDecimals)),
    ("9", Do(Command::FewerDecimals)),
    ("a", List(Choice::Align)),
    ("5", Do(Command::Outdent)),
    ("6", Do(Command::Indent)),
    ("w", Do(Command::Wrap)),
    ("mc", Do(Command::Merge)),
    ("j", List(Choice::Looks)),
];
const ROWS: Keys = &[
    ("ra", Do(Command::InsertRowAbove)),
    ("rb", Do(Command::InsertRowBelow)),
    ("rl", Do(Command::InsertColumnLeft)),
    ("rr", Do(Command::InsertColumnRight)),
    ("rd", Do(Command::DeleteRows)),
    ("rc", Do(Command::DeleteColumns)),
];

/// Those of a tab, without the letter of the tab itself.
fn keys(tab: RibbonTab) -> [Keys; 2] {
    match tab {
        RibbonTab::Home => [
            FONT,
            &[
                ("z", Do(Command::Undo)),
                ("y", Do(Command::Redo)),
                ("x", Do(Command::Cut)),
                ("c", Do(Command::Copy)),
                ("v", List(Choice::PasteWays)),
                ("vp", Do(Command::Paste)),
                ("at", Do(Command::AlignTop)),
                ("am", Do(Command::AlignMiddle)),
                ("ab", Do(Command::AlignBottom)),
                ("an", Do(Command::AsAccounting)),
                ("fm", Do(Command::FormatCells)),
                ("fn", Do(Command::FormatCells)),
                ("fa", Do(Command::FormatCells)),
                ("ln", Do(Command::ConditionalFormatting)),
                ("lr", Do(Command::ConditionalFormatting)),
                ("t", Do(Command::TableFromCells)),
                ("o", List(Choice::Lines)),
                ("i", Part(Choice::Lines)),
                ("ir", Do(Command::InsertRowAbove)),
                ("ib", Do(Command::InsertRowBelow)),
                ("ic", Do(Command::InsertColumnLeft)),
                ("ig", Do(Command::InsertColumnRight)),
                ("ii", Do(Command::InsertCellsDown)),
                ("it", Do(Command::InsertCellsRight)),
                ("d", Part(Choice::Lines)),
                ("dr", Do(Command::DeleteRows)),
                ("dc", Do(Command::DeleteColumns)),
                ("dd", Do(Command::DeleteCellsUp)),
                ("dl", Do(Command::DeleteCellsLeft)),
                ("u", List(Choice::Sum)),
                ("fi", List(Choice::FillWays)),
                ("e", List(Choice::Clear)),
                ("ss", Do(Command::SortUp)),
                ("so", Do(Command::SortDown)),
                ("su", Do(Command::SortBy)),
                ("sf", Do(Command::Filter)),
                ("sc", Do(Command::ClearFilters)),
                ("fd", List(Choice::Seek)),
            ],
        ],
        RibbonTab::Insert => [
            ROWS,
            &[
                ("t", Do(Command::InsertTable)),
                ("vt", Do(Command::InsertReport)),
                ("c", List(Choice::Charts)),
                ("sl", Do(Command::LineInCell)),
                ("so", Do(Command::ColumnsInCell)),
                ("sw", Do(Command::WinsInCell)),
                ("sf", Do(Command::InsertButtons)),
                ("p", Do(Command::InsertPicture)),
                ("sh", List(Choice::Shapes)),
                ("x", Do(Command::InsertTextBox)),
                ("g", Do(Command::InsertGrid)),
                ("e", Do(Command::InsertText)),
                ("i", Do(Command::InsertLink)),
                ("l", Do(Command::NewComment)),
                ("d", Do(Command::InsertDate)),
                ("m", Do(Command::InsertTime)),
                ("k", Do(Command::AsTickBox)),
                ("o", Do(Command::ShowOnSlide)),
            ],
        ],
        // With the letters that Excel keeps from its old menu: Alt O C A fits the columns.
        RibbonTab::Format => [
            FONT,
            &[
                ("v", List(Choice::Vertical)),
                ("x", Do(Command::ClearFormatting)),
                ("d", Do(Command::ConditionalFormatting)),
                ("e", Do(Command::FormatCells)),
                ("c", List(Choice::Width)),
                ("r", List(Choice::Height)),
            ],
        ],
        RibbonTab::Formulas => [
            &[],
            &[
                ("f", Do(Command::InsertFunction)),
                ("u", List(Choice::Sum)),
                ("l", List(Choice::Logic)),
                ("o", List(Choice::Find)),
                ("e", List(Choice::Dates)),
                ("t", List(Choice::Text)),
                ("g", List(Choice::Numbers)),
                ("i", List(Choice::Finance)),
                ("md", Do(Command::NameCells)),
                ("n", Do(Command::ShowNames)),
                ("j", Do(Command::GoTo)),
                ("p", Do(Command::TracePrecedents)),
                ("d", Do(Command::TraceDependents)),
                ("aa", Do(Command::RemoveArrows)),
                ("w", Do(Command::Trace)),
                ("h", Do(Command::ShowFormulas)),
                ("v", Do(Command::EvaluateFormula)),
                ("s", Do(Command::GoalSeek)),
                ("y", Do(Command::Vary)),
                ("k", Do(Command::MarkLoop)),
            ],
        ],
        RibbonTab::Data => [
            &[],
            &[
                ("sa", Do(Command::SortUp)),
                ("sd", Do(Command::SortDown)),
                ("ss", Do(Command::SortBy)),
                ("t", Do(Command::Filter)),
                ("c", Do(Command::ClearFilters)),
                ("b", Do(Command::TableFromCells)),
                ("e", Do(Command::SplitText)),
                ("ff", Do(Command::FillFromExample)),
                ("m", Do(Command::RemoveDuplicates)),
                ("vv", Do(Command::Choices)),
                ("vl", Do(Command::Limit)),
                ("k", List(Choice::Lock)),
                ("wg", Do(Command::GoalSeek)),
                ("wt", Do(Command::Vary)),
                ("gg", Do(Command::Group)),
                ("uu", Do(Command::Ungroup)),
                ("h", Do(Command::Fold)),
                ("j", Do(Command::Unfold)),
                ("r", Do(Command::FindRows)),
                ("q", Do(Command::ColumnQuestion)),
                ("i", Do(Command::GetAnswers)),
                ("n", Do(Command::NextAnswer)),
                ("d", Do(Command::AddDocuments)),
            ],
        ],
        RibbonTab::Review => [
            &[],
            &[
                ("c", Do(Command::NewComment)),
                ("v", Do(Command::PreviousComment)),
                ("n", Do(Command::NextComment)),
                ("p", List(Choice::Lock)),
            ],
        ],
        RibbonTab::View => [
            &[],
            &[
                ("f", List(Choice::Freeze)),
                ("s", Do(Command::SplitView)),
                ("vg", Do(Command::ToggleLines)),
                ("p", List(Choice::Paper)),
                ("h", Do(Command::Hide)),
                ("u", Do(Command::Unhide)),
                ("c", Do(Command::FoldAll)),
                ("e", Do(Command::UnfoldAll)),
            ],
        ],
        RibbonTab::Table => [
            ROWS,
            &[
                ("t", List(Choice::Total)),
                ("s", List(Choice::TableLook)),
                ("f", Do(Command::Filter)),
                ("o", Do(Command::SortBy)),
                ("m", Do(Command::RemoveDuplicates)),
                ("v", Do(Command::InsertReport)),
                ("c", Do(Command::InsertChart)),
                ("b", Do(Command::InsertButtons)),
                ("q", Do(Command::ColumnQuestion)),
                ("p", Do(Command::ShowOnSlide)),
                ("g", Do(Command::TableToCells)),
            ],
        ],
        RibbonTab::Report => [
            &[],
            &[
                ("f", Do(Command::EditQuestion)),
                ("t", List(Choice::ReportTotals)),
                ("d", Do(Command::ShowBehind)),
                ("c", Do(Command::InsertChart)),
                ("sf", Do(Command::InsertButtons)),
                ("p", Do(Command::ShowOnSlide)),
            ],
        ],
        RibbonTab::Chart => [
            &[],
            &[
                ("c", List(Choice::OfThing(ThingList::ChartKind))),
                ("t", Do(Command::ChartTitle)),
                ("l", List(Choice::OfThing(ThingList::Legend))),
                ("n", Do(Command::ChartNumbers)),
                ("x", List(Choice::OfThing(ThingList::Axes))),
                ("s", List(Choice::OfThing(ThingList::Series))),
                ("e", Do(Command::ChartCells)),
                ("w", Do(Command::TurnChart)),
                ("p", Do(Command::ShowOnSlide)),
            ],
        ],
        RibbonTab::Shape => [
            &[],
            &[
                ("e", List(Choice::OfThing(ThingList::Shape))),
                ("sf", List(Choice::Fill)),
                ("sw", List(Choice::OfThing(ThingList::Weight))),
                ("sd", List(Choice::OfThing(ThingList::Pattern))),
                ("so", List(Choice::OfThing(ThingList::LineColor))),
                ("sh", List(Choice::OfThing(ThingList::Heads))),
                ("v", Do(Command::CropPicture)),
                ("r", Do(Command::ResetPictureSize)),
                ("t", Do(Command::EditPictureAlt)),
                ("aa", List(Choice::LineUp)),
                ("af", Do(Command::BringToFront)),
                ("ae", Do(Command::SendToBack)),
                ("d", Do(Command::Duplicate)),
            ],
        ],
    }
}

impl Choice {
    /// The letters of its commands, after its own.
    fn keys(self) -> &'static [(&'static str, Command)] {
        match self {
            Self::PasteWays => &[
                ("v", Command::PasteValues),
                ("a", Command::PasteValuesAndFormats),
                ("e", Command::PasteValuesAndLooks),
                ("f", Command::PasteFormulas),
                ("o", Command::PasteFormulasAndFormats),
                ("w", Command::PasteAndWidths),
                ("b", Command::PasteButBorders),
                ("t", Command::PasteTurned),
                ("r", Command::PasteLooks),
                ("n", Command::PasteLinks),
                ("s", Command::PasteSpecial),
            ],
            Self::Border => &[
                ("o", Command::BorderBottom),
                ("p", Command::BorderTop),
                ("l", Command::BorderLeft),
                ("r", Command::BorderRight),
                ("n", Command::BorderNone),
                ("a", Command::BorderAll),
                ("s", Command::BorderOutside),
                ("t", Command::BorderThick),
                ("u", Command::BorderTotal),
            ],
            Self::Align => &[
                ("l", Command::AlignLeft),
                ("c", Command::AlignCenter),
                ("r", Command::AlignRight),
                ("j", Command::Justify),
            ],
            Self::Vertical => &[
                ("t", Command::AlignTop),
                ("m", Command::AlignMiddle),
                ("b", Command::AlignBottom),
            ],
            Self::Turn => &[
                ("o", Command::SlantUp),
                ("l", Command::SlantDown),
                ("u", Command::TurnUp),
                ("d", Command::TurnDown),
                ("m", Command::TurnOther),
                ("n", Command::TurnNone),
            ],
            Self::Format => &[
                ("g", Command::AsGeneral),
                ("n", Command::AsNumber),
                ("w", Command::AsWhole),
                ("c", Command::AsMoney),
                ("a", Command::AsAccounting),
                ("p", Command::AsPercent),
                ("x", Command::AsMultiple),
                ("s", Command::AsDate),
                ("l", Command::AsLongDate),
                ("t", Command::AsTime),
                ("e", Command::AsText),
                ("y", Command::AsYesNo),
                ("b", Command::AsTickBox),
                ("m", Command::FormatCells),
            ],
            Self::Lines => &[
                ("h", Command::RowHeight),
                ("a", Command::FitRows),
                ("w", Command::ColumnWidth),
                ("i", Command::FitColumns),
                // For rows and for columns, as the selection says which.
                ("ur", Command::Hide),
                ("uc", Command::Hide),
                ("uo", Command::Unhide),
                ("ul", Command::Unhide),
                ("e", Command::FormatCells),
                ("l", Command::LockCells),
            ],
            Self::Width => &[("w", Command::ColumnWidth), ("a", Command::FitColumns)],
            Self::Height => &[("e", Command::RowHeight), ("a", Command::FitRows)],
            Self::FillWays => &[
                ("d", Command::FillDown),
                ("r", Command::FillRight),
                ("s", Command::FillSeries),
                ("f", Command::FillFromExample),
            ],
            Self::Clear => &[
                ("a", Command::ClearAll),
                ("c", Command::ClearCells),
                ("f", Command::ClearFormatting),
            ],
            Self::Looks => &[
                ("h", Command::LookHeading),
                ("i", Command::LookInput),
                ("c", Command::LookCalculation),
                ("t", Command::LookTotal),
                ("n", Command::LookNote),
            ],
            Self::Seek => &[
                ("f", Command::ShowFind),
                ("r", Command::Replace),
                ("g", Command::GoTo),
                ("k", Command::SelectEmpty),
                ("u", Command::SelectFormulas),
                ("n", Command::SelectTyped),
                ("e", Command::SelectErrors),
                ("v", Command::SelectVisible),
            ],
            Self::Freeze => &[
                ("r", Command::FreezeRow),
                ("c", Command::FreezeColumn),
                ("f", Command::Freeze),
                ("u", Command::Unfreeze),
            ],
            Self::Lock => &[("s", Command::LockCells), ("f", Command::LockFormulas)],
            Self::LineUp => &[
                ("l", Command::LineUpLeft),
                ("c", Command::LineUpCenter),
                ("r", Command::LineUpRight),
                ("t", Command::LineUpTop),
                ("m", Command::LineUpMiddle),
                ("b", Command::LineUpBottom),
                ("h", Command::SpaceAcross),
                ("v", Command::SpaceDown),
            ],
            Self::Paper => &[
                ("w", Command::FitWidth),
                ("g", Command::FitPage),
                ("p", Command::Portrait),
                ("l", Command::Landscape),
                ("s", Command::PrintCells),
                ("c", Command::PrintAll),
                ("i", Command::StartPage),
                ("a", Command::ClearPages),
                ("h", Command::PrintLetters),
                ("n", Command::PrintLines),
            ],
            Self::Sum => &[
                ("s", Command::AutoSum),
                ("a", Command::AutoAverage),
                ("c", Command::AutoCount),
                ("m", Command::AutoMost),
                ("i", Command::AutoLeast),
            ],
            Self::Charts => &[
                ("c", Command::InsertChart),
                ("t", Command::InsertTimeline),
                ("n", Command::InsertNumber),
                ("o", Command::ChartOnCells),
                ("l", Command::LineInCell),
                ("b", Command::ColumnsInCell),
                ("w", Command::WinsInCell),
            ],
            Self::Shapes => &[
                ("t", Command::InsertTextBox),
                ("l", Command::InsertLine),
                ("a", Command::InsertArrow),
            ],
            Self::ReportTotals => &[
                ("b", Command::TotalsBelow),
                ("g", Command::TotalsGroups),
                ("r", Command::TotalsRight),
            ],
            _ => &[],
        }
    }
}

/// What Excel has under Page Layout, for which there is no tab here.
const PAGE: Keys = &[
    ("op", Do(Command::Portrait)),
    ("ol", Do(Command::Landscape)),
    ("rs", Do(Command::PrintCells)),
    ("rc", Do(Command::PrintAll)),
    ("bi", Do(Command::StartPage)),
    ("ba", Do(Command::ClearPages)),
    ("w", Do(Command::FitWidth)),
    ("h", Do(Command::FitPage)),
    ("vg", Do(Command::ToggleLines)),
    ("pg", Do(Command::PrintLines)),
    ("ph", Do(Command::PrintLetters)),
];

/// All letters that are in a tab, those of its lists too. Without a tab they are of the page.
pub(crate) fn of(tab: Option<RibbonTab>) -> impl Iterator<Item = (String, Key)> {
    let keys = tab.map_or([PAGE, &[]], keys);
    keys.into_iter().flatten().flat_map(|&(keys, key)| {
        let inside = match key {
            List(choice) => choice.keys(),
            _ => &[],
        };
        let inside = inside
            .iter()
            .map(move |&(own, command)| (format!("{keys}{own}"), Do(command)));
        std::iter::once((keys.to_owned(), key)).chain(inside)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ribbon::Item;

    /// What is done at once cannot be the start of something else, and nothing has the letters
    /// of another.
    fn check(tab: Option<RibbonTab>) {
        let all: Vec<_> = of(tab).collect();
        for (index, (keys, key)) in all.iter().enumerate() {
            for (other, (longer, _)) in all.iter().enumerate() {
                let is_start = match key {
                    Do(_) => longer.starts_with(keys.as_str()),
                    _ => longer == keys,
                };
                assert!(index == other || !is_start, "{tab:?}: {keys} and {longer}");
            }
        }
    }

    #[test]
    fn letters_are_of_one_thing_and_everything_has_them() {
        check(None);
        for tab in RibbonTab::ALL {
            check(Some(tab));
            let all: Vec<_> = of(Some(tab)).map(|(_, key)| key).collect();
            for item in tab.groups().iter().copied().flatten() {
                let key = match *item {
                    Item::Icon(command) | Item::Named(command) => Do(command),
                    Item::List(choice) => List(choice),
                };
                assert!(all.contains(&key), "{tab:?}: {}", item.id());
                if let List(choice) = key {
                    let inside = choice.commands().iter().copied().flatten();
                    for command in inside {
                        assert!(all.contains(&Do(*command)), "{tab:?}: {}", command.name());
                    }
                }
            }
        }
    }
}
