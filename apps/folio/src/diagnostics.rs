use std::{io, path::Path};

use fluent_bundle::{FluentArgs, FluentValue};
use gpui_kit::SharedString;

mod package;
mod print;
pub(crate) use print::{print_error as print_diagnostic, print_message, print_notice};
mod powerpoint;
mod repair;
mod word;

pub(crate) use powerpoint::{
    powerpoint_export_key, powerpoint_export_loss, powerpoint_import_key, powerpoint_import_loss,
};
pub(crate) use repair::damage;
pub(crate) use word::{word_loss, word_loss_key};

pub(crate) fn missing_reference(label: &str) -> SharedString {
    Message::new("reference-missing")
        .arg("label", label)
        .render()
}

pub(crate) struct Message<'a> {
    pub key: &'static str,
    args: FluentArgs<'a>,
}

impl<'a> Message<'a> {
    fn new(key: &'static str) -> Self {
        Self {
            key,
            args: FluentArgs::new(),
        }
    }

    fn arg(mut self, name: &'static str, value: impl Into<FluentValue<'a>>) -> Self {
        self.args.set(name, value);
        self
    }

    pub(crate) fn render(&self) -> SharedString {
        crate::l10n::tr_args(self.key, &self.args)
    }
}

pub(crate) fn file_diagnostic(error: &io::Error) -> Message<'_> {
    if let Some(cause) = error.get_ref() {
        if let Some(error) = cause.downcast_ref::<folio_package::PackageError>() {
            return package::package_error(error);
        }
        if let Some(error) = cause.downcast_ref::<folio_docx::DocxError>() {
            return word::word_error(error);
        }
        if let Some(error) = cause.downcast_ref::<folio_print::PrintError>() {
            return print_diagnostic(error);
        }
        if let Some(error) = cause.downcast_ref::<folio_format::FieldsError>() {
            return fields_error(error);
        }
        if let Some(error) = cause.downcast_ref::<crate::history::HistoryError>() {
            return history_error(error);
        }
        if cause.is::<folio_format::InvalidFieldName>() {
            return Message::new("fields-invalid-name");
        }
    }
    Message::new("external-file-error").arg("error", error.to_string())
}

pub(crate) fn file_error(path: &Path, detail: impl Into<SharedString>) -> SharedString {
    let detail = detail.into();
    Message::new("file-error")
        .arg("path", path.to_string_lossy())
        .arg("error", detail.as_ref())
        .render()
}

fn fields_error(error: &folio_format::FieldsError) -> Message<'_> {
    use folio_format::FieldsError;

    match error {
        FieldsError::Json(error) => Message::new("package-invalid-fields")
            .arg("line", error.line())
            .arg("column", error.column()),
        FieldsError::ExpectedObject(_) => Message::new("package-fields-expected-object"),
        FieldsError::DuplicateName { name, error } => Message::new("package-fields-duplicate-name")
            .arg("name", name.as_str())
            .arg("line", error.line())
            .arg("column", error.column()),
        FieldsError::InvalidValue { name, .. } => {
            Message::new("package-fields-invalid-value").arg("name", name.as_str())
        }
    }
}

fn history_error(error: &crate::history::HistoryError) -> Message<'_> {
    use crate::history::HistoryError;

    match error {
        HistoryError::GitResponse => Message::new("history-invalid-git-response"),
        HistoryError::SynckResponse(Some(error)) => Message::new("history-invalid-synck-json")
            .arg("line", error.line())
            .arg("column", error.column()),
        HistoryError::SynckResponse(None) => Message::new("history-invalid-synck-response"),
        HistoryError::CommandFailed(Some(code)) => {
            Message::new("history-command-exited").arg("code", *code)
        }
        HistoryError::CommandFailed(None) => Message::new("history-command-failed"),
        HistoryError::VersionChanged => Message::new("history-version-changed"),
    }
}
