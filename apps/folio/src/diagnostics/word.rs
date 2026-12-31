use folio_docx::{Loss, LossKind, LossLocation};
use gpui_kit::SharedString;

use crate::l10n::key;

use super::Message;

pub(crate) fn word_loss(loss: &Loss) -> SharedString {
    let location = match &loss.location {
        LossLocation::Document => Message::new("word-location-document"),
        LossLocation::PageSetup => Message::new("word-location-page-setup"),
        LossLocation::Block(index) => Message::new("word-location-block").arg("index", *index),
        LossLocation::Paragraph(index) => {
            Message::new("word-location-paragraph").arg("index", *index)
        }
        LossLocation::Table(index) => Message::new("word-location-table").arg("index", *index),
        LossLocation::TableParagraph {
            table,
            row,
            cell,
            paragraph,
        } => Message::new("word-location-table-paragraph")
            .arg("table", *table)
            .arg("row", *row)
            .arg("cell", *cell)
            .arg("paragraph", *paragraph),
        LossLocation::Footnote(label) => {
            Message::new("word-location-footnote").arg("label", *label)
        }
        LossLocation::Header => Message::new("word-location-header"),
        LossLocation::Footer => Message::new("word-location-footer"),
    }
    .render();
    let location = if loss.other_places == 0 {
        location
    } else {
        Message::new("word-location-group")
            .arg("first", location.to_string())
            .arg("count", loss.other_places)
            .render()
    };
    let message = message(&loss.kind).render();
    Message::new("review-import-loss-item")
        .arg("location", location.to_string())
        .arg("message", message.to_string())
        .render()
}

/// The name of a loss in the statistics.
pub(crate) fn word_loss_key(loss: &Loss) -> &'static str {
    message(&loss.kind).key
}

fn message(kind: &LossKind) -> Message<'_> {
    match kind {
        LossKind::TitleCharactersReplaced => Message::new("word-loss-title-characters-replaced"),
        LossKind::UnsupportedPaper => Message::new("word-loss-unsupported-paper"),
        LossKind::UnsupportedMargins => Message::new("word-loss-unsupported-margins"),
        LossKind::LineNumbersCountPrintedLines => Message::new("word-loss-line-numbers"),
        LossKind::TableLinesNotNumbered => Message::new("word-loss-table-line-numbers"),
        LossKind::LineNumberStartOmitted => Message::new("word-loss-line-number-start"),
        LossKind::CodeLanguageOmitted => Message::new("word-loss-code-language-omitted"),
        LossKind::LinkTitleOmitted => Message::new("word-loss-link-title-omitted"),
        LossKind::UnresolvedReference => Message::new("word-loss-unresolved-reference"),
        LossKind::UnsupportedLink => Message::new("word-loss-unsupported-link"),
        LossKind::CharactersReplaced => Message::new("word-loss-characters-replaced"),
        LossKind::EstimatedFigure => Message::new("word-loss-estimated-figure"),
        LossKind::UnsupportedFigure => Message::new("word-loss-unsupported-figure"),
        LossKind::UnreadableComments => Message::new("word-loss-unreadable-comments"),
        LossKind::ListNumberAsText => Message::new("word-loss-list-number-as-text"),
        LossKind::ListNumberOmitted => Message::new("word-loss-list-number-omitted"),
        LossKind::HeadingBulletOmitted => Message::new("word-loss-heading-bullet-omitted"),
        LossKind::BlockAttributesOmitted => Message::new("word-loss-block-attributes-omitted"),
        LossKind::MergedCellsFlattened => Message::new("word-loss-merged-cells-flattened"),
        LossKind::NestedTableFlattened => Message::new("word-loss-nested-table-flattened"),
        LossKind::NestingLimit => Message::new("word-loss-nesting-limit"),
        LossKind::EquationAsText => Message::new("word-loss-equation-as-text"),
        LossKind::ColumnBreakAsLine => Message::new("word-loss-column-break-as-line"),
        LossKind::MissingFootnoteDefinition => {
            Message::new("word-loss-missing-footnote-definition")
        }
        LossKind::EmbeddedObjectFlattened => Message::new("word-loss-embedded-object-flattened"),
        LossKind::ChartFlattened => Message::new("word-loss-chart-flattened"),
        LossKind::DrawingFlattened => Message::new("word-loss-drawing-flattened"),
        LossKind::TextBoxFlattened => Message::new("word-loss-text-box-flattened"),
        LossKind::BoxCorners => Message::new("word-loss-box-corners"),
        LossKind::OpaqueImage => Message::new("word-loss-opaque-image"),
        LossKind::ImageNotExtracted => Message::new("word-loss-image-not-extracted"),
        LossKind::IncompleteField => Message::new("word-loss-incomplete-field"),
        LossKind::FieldAsText => Message::new("word-loss-field-as-text"),
        LossKind::LinkWithoutTextSpan => Message::new("word-loss-link-without-text-span"),
        LossKind::BreakInCellOrNote => Message::new("word-loss-break-in-cell-or-note"),
        LossKind::FootnoteTableFlattened => Message::new("word-loss-footnote-table-flattened"),
        LossKind::PaperOmitted => Message::new("word-loss-paper-omitted"),
        LossKind::MarginsOmitted => Message::new("word-loss-margins-omitted"),
        LossKind::InlineFormattingOmitted => Message::new("word-loss-inline-formatting-omitted"),
        LossKind::LinkAcrossBreak => Message::new("word-loss-link-across-break"),
        LossKind::AcceptedChanges(count) => {
            Message::new("word-loss-accepted-changes").arg("count", *count)
        }
        LossKind::DroppedComments(count) => {
            Message::new("word-loss-dropped-comments").arg("count", *count)
        }
        LossKind::UnreadableCommentThreads => Message::new("word-loss-unreadable-comment-threads"),
        LossKind::WebpDecodeFailed => Message::new("word-loss-webp-decode-failed"),
        LossKind::ImageRetainedWithoutPreview => {
            Message::new("word-loss-image-retained-without-preview")
        }
        LossKind::PageSetupVaries => Message::new("word-loss-page-setup-varies"),
        LossKind::HiddenTextOmitted => Message::new("word-loss-hidden-text-omitted"),
        LossKind::SymbolUnknown => Message::new("word-loss-symbol-unknown"),
        LossKind::BookmarkRenamed => Message::new("word-loss-bookmark-renamed"),
        LossKind::Formula(error) => {
            Message::new("word-loss-formula").arg("error", error.to_string())
        }
    }
}

pub(super) fn word_error(error: &folio_docx::DocxError) -> Message<'_> {
    use folio_docx::{DocxError, PackageError, PartError};

    match error {
        DocxError::Zip(_) => Message::new("word-error-zip"),
        DocxError::Xml { part, error } => Message::new("word-error-xml")
            .arg("part", part.as_str())
            .arg("error", error.to_string()),
        DocxError::Io(error) => super::file_diagnostic(error),
        DocxError::Resource { path, error } => Message::new("word-error-resource")
            .arg("path", path.as_str())
            .arg("error", super::file_diagnostic(error).render().to_string()),
        DocxError::Package(kind) => Message::new(match kind {
            PackageError::Locked => key("word-error-locked"),
            PackageError::OlderFormat => key("word-error-older-format"),
            PackageError::ArchiveTooLarge => key("word-error-archive-too-large"),
            PackageError::TooManyEntries => key("word-error-too-many-entries"),
            PackageError::DirectoryTooLarge => key("word-error-directory-too-large"),
            PackageError::InvalidEntryName => key("word-error-invalid-entry-name"),
            PackageError::OverlappingEntries => key("word-error-overlapping-entries"),
            PackageError::ConvertedAssetsTooLarge => key("word-error-converted-assets-too-large"),
            PackageError::SourceTooLarge => key("word-error-source-too-large"),
            PackageError::MissingMainRelationship => key("word-error-missing-main-relationship"),
            PackageError::MissingBody => key("word-error-missing-body"),
            PackageError::InvalidRunningContentTarget => {
                key("word-error-invalid-running-content-target")
            }
            PackageError::StyleNestingLimit => key("word-error-style-nesting-limit"),
            PackageError::FieldNestingLimit => key("word-error-field-nesting-limit"),
            PackageError::InvalidRelationships => key("word-error-invalid-relationships"),
            PackageError::IncompleteRelationship => key("word-error-incomplete-relationship"),
            PackageError::DuplicateRelationship => key("word-error-duplicate-relationship"),
            PackageError::AmbiguousRelationship => key("word-error-ambiguous-relationship"),
            PackageError::InvalidPartPath => key("word-error-invalid-part-path"),
            PackageError::InvalidContentType => key("word-error-invalid-content-type"),
            PackageError::DuplicateContentType => key("word-error-duplicate-content-type"),
            PackageError::NoDocuments => key("word-error-no-documents"),
        }),
        DocxError::Part { path, kind } => match kind {
            PartError::Read(error) => Message::new("word-error-part-read")
                .arg("error", super::file_diagnostic(error).render().to_string()),
            PartError::InvalidEntryPath => Message::new("word-error-part-invalid-entry-path"),
            PartError::DuplicateEntry => Message::new("word-error-part-duplicate-entry"),
            PartError::LinkEntry => Message::new("word-error-part-link-entry"),
            PartError::EncryptedEntry => Message::new("word-error-part-encrypted-entry"),
            PartError::UnsupportedCompression => {
                Message::new("word-error-part-unsupported-compression")
            }
            PartError::EntryTooLarge => Message::new("word-error-part-entry-too-large"),
            PartError::IncorrectEntrySize => Message::new("word-error-part-incorrect-entry-size"),
            PartError::TruncatedEntry => Message::new("word-error-part-truncated-entry"),
            PartError::ReadLimit => Message::new("word-error-part-read-limit"),
            PartError::IncompleteUtf16 => Message::new("word-error-part-incomplete-utf16"),
            PartError::InvalidUtf16 => Message::new("word-error-part-invalid-utf16"),
            PartError::InvalidUtf8 => Message::new("word-error-part-invalid-utf8"),
            PartError::XmlTextLimit => Message::new("word-error-part-xml-text-limit"),
            PartError::MarkupLimit => Message::new("word-error-part-markup-limit"),
            PartError::MissingXmlPart => Message::new("word-error-part-missing-xml-part"),
            PartError::XmlDepth => Message::new("word-error-part-xml-depth"),
            PartError::XmlAttributes => Message::new("word-error-part-xml-attributes"),
            PartError::XmlNamespaces => Message::new("word-error-part-xml-namespaces"),
            PartError::XmlAttributeSize => Message::new("word-error-part-xml-attribute-size"),
            PartError::MissingContentType => Message::new("word-error-part-missing-content-type"),
            PartError::UnexpectedContentType => {
                Message::new("word-error-part-unexpected-content-type")
            }
        }
        .arg("path", path.as_str()),
    }
}
