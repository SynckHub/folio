use folio_package::PackageError;

use super::Message;

pub(super) fn package_error(error: &PackageError) -> Message<'_> {
    match error {
        PackageError::ArchiveTooLarge => Message::new("package-archive-too-large"),
        PackageError::ArchiveDirectoryTooLarge => {
            Message::new("package-archive-directory-too-large")
        }
        PackageError::ArchiveLink(path) => {
            Message::new("package-archive-link").arg("path", path.as_str())
        }
        PackageError::DuplicateEntry(path) => {
            Message::new("package-duplicate-entry").arg("path", path.as_str())
        }
        PackageError::EncryptedEntry(path) => {
            Message::new("package-encrypted-entry").arg("path", path.as_str())
        }
        PackageError::UnsupportedCompression(path) => {
            Message::new("package-unsupported-compression").arg("path", path.as_str())
        }
        PackageError::TruncatedEntry(path) => {
            Message::new("package-truncated-entry").arg("path", path.as_str())
        }
        PackageError::OverlappingEntries => Message::new("package-overlapping-entries"),
        PackageError::IncorrectEntrySize(path) => {
            Message::new("package-incorrect-entry-size").arg("path", path.as_str())
        }
        PackageError::DirectoryContainsData(path) => {
            Message::new("package-directory-contains-data").arg("path", path.as_str())
        }
        PackageError::UnsupportedTemplateEntry(path) => {
            Message::new("package-unsupported-template-entry").arg("path", path.as_str())
        }
        PackageError::NonUtf8TemplateName(path) => {
            Message::new("package-non-utf8-template-name").arg("path", path.to_string_lossy())
        }
        PackageError::StaleArchive => Message::new("package-changed-on-disk"),
        PackageError::ChangedOnDisk => Message::new("disk-changed"),
        PackageError::ExpectedFile(path) => {
            Message::new("package-expected-file").arg("path", path.as_str())
        }
        PackageError::MissingFile(path) => {
            Message::new("package-missing-file").arg("path", path.as_str())
        }
        PackageError::ExpectedDirectory(path) => {
            Message::new("package-expected-directory").arg("path", path.as_str())
        }
        PackageError::TooManyEntries => Message::new("package-too-many-entries"),
        PackageError::EntryTooLarge(path) => {
            Message::new("package-entry-too-large").arg("path", path.as_str())
        }
        PackageError::InvalidPath(path) => {
            Message::new("package-invalid-path").arg("path", path.as_str())
        }
        PackageError::UnsupportedDocument(path) => {
            Message::new("package-unsupported-document").arg("path", path.to_string_lossy())
        }
        PackageError::ExpectedRegularFile(path) => {
            Message::new("package-expected-regular-file").arg("path", path.to_string_lossy())
        }
        PackageError::LinkPath(path) => {
            Message::new("package-link-path").arg("path", path.to_string_lossy())
        }
        PackageError::Extension { path, expected } => Message::new("package-extension")
            .arg("path", path.to_string_lossy())
            .arg("expected", expected.as_str()),
        PackageError::FileMetadata { path, error } => Message::new("package-file-metadata")
            .arg("path", path.to_string_lossy())
            .arg("error", super::file_diagnostic(error).render().to_string()),
        PackageError::EmptyDocumentName => Message::new("package-empty-document-name"),
        PackageError::InvalidDocumentList => Message::new("package-invalid-document-list"),
        PackageError::UnsupportedInfo => Message::new("package-unsupported-info"),
        PackageError::NoDocuments => Message::new("package-no-documents"),
        PackageError::InvalidDocumentId => Message::new("package-invalid-document-id"),
        PackageError::UnknownDocument(id) => {
            Message::new("package-unknown-document").arg("id", id.as_str())
        }
        PackageError::UnknownCommentDocument(id) => {
            Message::new("package-unknown-comment-document").arg("id", id.as_str())
        }
        PackageError::InvalidCommentsJson { path, error } => {
            Message::new("package-invalid-comments-json")
                .arg("path", path.as_str())
                .arg("error", error.to_string())
        }
        PackageError::InvalidCommentFileName(path) => {
            Message::new("package-invalid-comment-file-name").arg("path", path.as_str())
        }
        PackageError::InvalidCommentThread(path) => {
            Message::new("package-invalid-comment-thread").arg("path", path.as_str())
        }
        PackageError::InvalidComment(path) => {
            Message::new("package-invalid-comment").arg("path", path.as_str())
        }
        PackageError::InvalidFields(entry, error) => {
            super::fields_error(error).arg("file", entry.as_str())
        }
        PackageError::InvalidInfo(error) => {
            Message::new("package-invalid-info").arg("error", error.to_string())
        }
        PackageError::InvalidVersionJson(error) => {
            Message::new("package-invalid-version-json").arg("error", error.to_string())
        }
        PackageError::InvalidText(error) => {
            Message::new("package-invalid-text").arg("error", error.to_string())
        }
        PackageError::InvalidEntryName(error) => {
            Message::new("package-invalid-entry-name").arg("error", error.to_string())
        }
        PackageError::IdGeneration(error) => {
            Message::new("package-id-generation").arg("error", error.to_string())
        }
        PackageError::PlainResources => Message::new("package-plain-resources"),
        PackageError::MissingTrackedVersion => Message::new("package-missing-tracked-version"),
        PackageError::MissingSharedAsset(path) => {
            Message::new("package-missing-shared-asset").arg("path", path.as_str())
        }
        PackageError::InvalidTrackedVersion => Message::new("package-invalid-tracked-version"),
        PackageError::AlreadyExists(path) => {
            Message::new("package-already-exists").arg("path", path.to_string_lossy())
        }
        PackageError::ReplacesOriginal => Message::new("package-replaces-original"),
        PackageError::NothingToRescue => Message::new("package-nothing-to-rescue"),
    }
}
