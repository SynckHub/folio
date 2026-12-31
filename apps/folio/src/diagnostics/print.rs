use folio_print::{AssetError, Diagnostic, DiagnosticKind, PageOverflow, PrintError};
use gpui_kit::SharedString;

use crate::l10n::key;

use super::Message;

pub(crate) fn print_error(error: &PrintError) -> Message<'_> {
    match error {
        PrintError::NoDocuments => Message::new("print-error-no-documents"),
        PrintError::PageOverflow { kind, part, offset } => {
            let location = match part {
                Some(part) => Message::new("print-error-part-offset").arg("part", part.as_ref()),
                None => Message::new("print-error-offset"),
            }
            .arg("offset", *offset)
            .render();
            Message::new(match kind {
                PageOverflow::RowFootnotes => key("print-error-row-footnotes"),
                PageOverflow::RowHeaders => key("print-error-row-headers"),
                PageOverflow::LineFootnotes => key("print-error-line-footnotes"),
            })
            .arg("location", location.to_string())
        }
        PrintError::PdfExport(error) => {
            Message::new("print-error-pdf-export").arg("error", error.as_str())
        }
        PrintError::PdfOpen(error) => {
            Message::new("print-error-pdf-open").arg("error", error.as_str())
        }
        PrintError::PageIndex(index) => Message::new("print-error-page-index").arg("index", *index),
        PrintError::MissingPage(page) => {
            Message::new("print-error-missing-page").arg("page", *page)
        }
        PrintError::RasterScale(scale) => {
            Message::new("print-error-raster-scale").arg("scale", scale.to_string())
        }
        PrintError::RasterDimensions => Message::new("print-error-raster-dimensions"),
        PrintError::EmbedFont => Message::new("print-error-embed-font"),
        PrintError::GlyphSource => Message::new("print-error-glyph-source"),
        PrintError::UnpaintedCluster => Message::new("print-error-unpainted-cluster"),
    }
}

pub(crate) fn print_message(kind: &DiagnosticKind) -> SharedString {
    match kind {
        DiagnosticKind::MissingAsset { path, error } => {
            let error = match error {
                AssetError::Read(error) => super::file_diagnostic(error).render(),
                AssetError::Decode(error) => error.to_string().into(),
                AssetError::Empty => crate::l10n::tr("print-empty-asset"),
            };
            Message::new("print-missing-asset")
                .arg("path", path.as_str())
                .arg("error", error.to_string())
        }
        DiagnosticKind::UnresolvedCrossReference(target) => {
            Message::new("print-unresolved-reference").arg("detail", target.as_str())
        }
        DiagnosticKind::UnfilledField(name) => {
            Message::new("print-unfilled-field").arg("detail", name.as_str())
        }
        DiagnosticKind::NotRepeated(written) => {
            Message::new("print-not-repeated").arg("detail", written.as_str())
        }
        DiagnosticKind::UnfilledFormula(expression) => {
            Message::new("print-unfilled-formula").arg("detail", expression.as_str())
        }
        DiagnosticKind::FormulaError(error) => {
            Message::new("print-formula-error").arg("detail", error.to_string())
        }
        DiagnosticKind::TallTableRow => Message::new("print-tall-table-row"),
        DiagnosticKind::MissingGlyph(text) => {
            Message::new("print-missing-glyph").arg("detail", text.as_str())
        }
    }
    .render()
}

pub(crate) fn print_notice(diagnostic: &Diagnostic) -> SharedString {
    let message = print_message(&diagnostic.kind);
    match diagnostic.source.part.as_deref() {
        Some(part) => Message::new("print-part-diagnostic")
            .arg("part", part)
            .arg("message", message.to_string())
            .render(),
        None => message,
    }
}
