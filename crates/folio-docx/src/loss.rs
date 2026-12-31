use std::{collections::HashSet, fmt};

use folio_format::FormulaError;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Loss {
    pub location: LossLocation,
    pub other_places: usize,
    pub kind: LossKind,
}

impl Loss {
    pub fn location(&self) -> String {
        if self.other_places == 0 {
            self.location.to_string()
        } else {
            format!("{} and {} other places", self.location, self.other_places)
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum LossLocation {
    Document,
    PageSetup,
    Block(usize),
    Paragraph(usize),
    Table(usize),
    TableParagraph {
        table: usize,
        row: usize,
        cell: usize,
        paragraph: usize,
    },
    Footnote(usize),
    Header,
    Footer,
}

impl fmt::Display for LossLocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Document => f.write_str("Document"),
            Self::PageSetup => f.write_str("Page setup"),
            Self::Block(index) => write!(f, "Block {index}"),
            Self::Paragraph(index) => write!(f, "Paragraph {index}"),
            Self::Table(index) => write!(f, "Table {index}"),
            Self::TableParagraph {
                table,
                row,
                cell,
                paragraph,
            } => write!(
                f,
                "Table {table}, row {row}, cell {cell}, paragraph {paragraph}"
            ),
            Self::Footnote(label) => write!(f, "Footnote {label}"),
            Self::Header => f.write_str("Header"),
            Self::Footer => f.write_str("Footer"),
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum LossKind {
    TitleCharactersReplaced,
    UnsupportedPaper,
    UnsupportedMargins,
    LineNumbersCountPrintedLines,
    TableLinesNotNumbered,
    LineNumberStartOmitted,
    CodeLanguageOmitted,
    LinkTitleOmitted,
    UnresolvedReference,
    UnsupportedLink,
    CharactersReplaced,
    EstimatedFigure,
    UnsupportedFigure,
    UnreadableComments,
    ListNumberAsText,
    ListNumberOmitted,
    HeadingBulletOmitted,
    BlockAttributesOmitted,
    MergedCellsFlattened,
    NestedTableFlattened,
    NestingLimit,
    EquationAsText,
    ColumnBreakAsLine,
    MissingFootnoteDefinition,
    EmbeddedObjectFlattened,
    ChartFlattened,
    DrawingFlattened,
    TextBoxFlattened,
    OpaqueImage,
    ImageNotExtracted,
    IncompleteField,
    FieldAsText,
    LinkWithoutTextSpan,
    BreakInCellOrNote,
    FootnoteTableFlattened,
    PaperOmitted,
    MarginsOmitted,
    PageSetupVaries,
    HiddenTextOmitted,
    SymbolUnknown,
    InlineFormattingOmitted,
    LinkAcrossBreak,
    AcceptedChanges(usize),
    DroppedComments(usize),
    UnreadableCommentThreads,
    WebpDecodeFailed,
    ImageRetainedWithoutPreview,
    BookmarkRenamed,
    BoxCorners,
    Formula(FormulaError),
}

impl fmt::Display for LossKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TitleCharactersReplaced => f.write_str(
                "Characters outside the Word XML character set were replaced in the title.",
            ),
            Self::UnsupportedPaper => {
                f.write_str("An unsupported Folio paper size was replaced with A4.")
            }
            Self::UnsupportedMargins => {
                f.write_str("Unsupported Folio margins were replaced with one-inch margins.")
            }
            Self::LineNumbersCountPrintedLines => f.write_str(
                "Word counts printed lines, so its line numbers differ from the lines as written.",
            ),
            Self::TableLinesNotNumbered => f.write_str("Word does not number the lines of tables."),
            Self::LineNumberStartOmitted => {
                f.write_str("Line numbers start at 1 instead of the number set in Word.")
            }
            Self::CodeLanguageOmitted => f.write_str("A code fence language tag was omitted."),
            Self::LinkTitleOmitted => f.write_str("A hyperlink title was omitted."),
            Self::UnresolvedReference => {
                f.write_str("An unresolved cross-reference was exported as text.")
            }
            Self::UnsupportedLink => f.write_str("An unsupported hyperlink target was omitted."),
            Self::CharactersReplaced => {
                f.write_str("Characters outside the Word XML character set were replaced.")
            }
            Self::EstimatedFigure => f.write_str("The figure size was estimated."),
            Self::UnsupportedFigure => {
                f.write_str("An unsupported figure format was exported as alt text.")
            }
            Self::UnreadableComments => f.write_str("Unreadable Word comments were discarded."),
            Self::PageSetupVaries => {
                f.write_str("Text in columns now goes down the whole page, and margins that change in the middle of a page stay as they were.")
            }
            Self::HiddenTextOmitted => {
                f.write_str("Hidden text was left out.")
            }
            Self::SymbolUnknown => {
                f.write_str("A sign that only a symbol font can show was replaced with �.")
            }
            Self::ListNumberAsText => {
                f.write_str("A number that Word counted is now typed text.")
            }
            Self::ListNumberOmitted => {
                f.write_str("A number in a format that Folio does not have was left out.")
            }
            Self::HeadingBulletOmitted => f.write_str("A bullet on a heading was omitted."),
            Self::BlockAttributesOmitted => {
                f.write_str("An alignment or bookmark on this block was omitted.")
            }
            Self::MergedCellsFlattened => {
                f.write_str("Merged cells were split into separate cells.")
            }
            Self::NestedTableFlattened => {
                f.write_str("A table inside a table cell became text.")
            }
            Self::NestingLimit => f.write_str("Excessively nested Word content was omitted."),
            Self::EquationAsText => f.write_str("An equation is now a line of text."),
            Self::ColumnBreakAsLine => f.write_str("A column break was converted to a line break."),
            Self::MissingFootnoteDefinition => {
                f.write_str("A footnote mark had no footnote.")
            }
            Self::EmbeddedObjectFlattened => f.write_str("An embedded object was flattened."),
            Self::ChartFlattened => {
                f.write_str("A chart was replaced with its text.")
            }
            Self::DrawingFlattened => {
                f.write_str("A drawing was left out.")
            }
            Self::TextBoxFlattened => {
                f.write_str("The text of a text box is now part of the text around it.")
            }
            Self::BoxCorners => {
                f.write_str("The round corners of a box are square in Word.")
            }
            Self::OpaqueImage => f.write_str(
                "An inline image with an unknown content type was retained as an opaque asset.",
            ),
            Self::ImageNotExtracted => f.write_str("An inline image could not be extracted."),
            Self::IncompleteField => f.write_str("An incomplete Word field was flattened."),
            Self::FieldAsText => {
                f.write_str("A value that Word updates, such as a date, is now typed text.")
            }
            Self::LinkWithoutTextSpan => {
                f.write_str("A hyperlink without a single text span was flattened.")
            }
            Self::BreakInCellOrNote => {
                f.write_str("A break inside a cell or note was converted to a space.")
            }
            Self::FootnoteTableFlattened => f.write_str("A footnote table was flattened."),
            Self::PaperOmitted => {
                f.write_str("The paper is smaller or larger than Folio's can be. The pages are now A4.")
            }
            Self::MarginsOmitted => {
                f.write_str("Some margins were narrower or wider than Folio's can be, and changed.")
            }
            Self::InlineFormattingOmitted => {
                f.write_str("Some inline formatting has no equivalent Folio span.")
            }
            Self::LinkAcrossBreak => {
                f.write_str("A hyperlink spanning a break or object was flattened.")
            }
            Self::AcceptedChanges(count) => write!(
                f,
                "Accepted {count} tracked {}.",
                if *count == 1 { "change" } else { "changes" }
            ),
            Self::DroppedComments(count) => write!(
                f,
                "Dropped {count} {}.",
                if *count == 1 { "comment" } else { "comments" }
            ),
            Self::UnreadableCommentThreads => {
                f.write_str("Unreadable Word comment thread metadata was discarded.")
            }
            Self::WebpDecodeFailed => f.write_str("A WebP image could not be decoded."),
            Self::ImageRetainedWithoutPreview => {
                f.write_str("A Word image format unavailable for preview was retained as an asset.")
            }
            Self::BookmarkRenamed => {
                f.write_str("A label was renamed to make a unique Word bookmark.")
            }
            Self::Formula(error) => error.fmt(f),
        }
    }
}

#[derive(Default)]
pub(crate) struct Losses {
    entries: Vec<Loss>,
    seen: HashSet<(LossLocation, LossKind)>,
}

impl Losses {
    /// Report each kind once, in first occurrence order, counting distinct locations.
    pub fn finish(self) -> Vec<Loss> {
        let mut grouped: Vec<Loss> = Vec::new();
        for loss in self.entries {
            match grouped.iter_mut().find(|first| first.kind == loss.kind) {
                Some(first) => first.other_places += 1,
                None => grouped.push(loss),
            }
        }
        grouped
    }

    pub fn add(&mut self, location: &LossLocation, kind: LossKind) {
        if self.seen.insert((location.clone(), kind.clone())) {
            self.entries.push(Loss {
                location: location.clone(),
                other_places: 0,
                kind,
            });
        }
    }
}
