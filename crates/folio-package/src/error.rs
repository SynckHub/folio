use std::{ffi::OsString, fmt, io, path::PathBuf};

/// Folio-authored errors carried by `io::Error`. I/O classifications stay
/// available to callers, and Display supplies the CLI wording.
#[derive(Debug)]
pub enum PackageError {
    ArchiveTooLarge,
    ArchiveDirectoryTooLarge,
    ArchiveLink(String),
    DuplicateEntry(String),
    EncryptedEntry(String),
    UnsupportedCompression(String),
    TruncatedEntry(String),
    OverlappingEntries,
    IncorrectEntrySize(String),
    DirectoryContainsData(String),
    UnsupportedTemplateEntry(String),
    NonUtf8TemplateName(OsString),
    ChangedOnDisk,
    StaleArchive,
    ExpectedFile(String),
    MissingFile(String),
    ExpectedDirectory(String),
    TooManyEntries,
    EntryTooLarge(String),
    InvalidPath(String),
    UnsupportedDocument(PathBuf),
    ExpectedRegularFile(PathBuf),
    LinkPath(PathBuf),
    Extension {
        path: PathBuf,
        expected: String,
    },
    FileMetadata {
        path: PathBuf,
        error: io::Error,
    },
    EmptyDocumentName,
    InvalidDocumentList,
    UnsupportedInfo,
    NoDocuments,
    InvalidDocumentId,
    UnknownDocument(String),
    UnknownCommentDocument(String),
    InvalidCommentsJson {
        path: String,
        error: serde_json::Error,
    },
    InvalidCommentFileName(String),
    InvalidCommentThread(String),
    InvalidComment(String),
    InvalidFields(String, folio_format::FieldsError),
    InvalidInfo(serde_json::Error),
    InvalidVersionJson(serde_json::Error),
    InvalidText(std::str::Utf8Error),
    InvalidEntryName(std::str::Utf8Error),
    IdGeneration(getrandom::Error),
    PlainResources,
    MissingTrackedVersion,
    MissingSharedAsset(String),
    InvalidTrackedVersion,
    AlreadyExists(PathBuf),
    ReplacesOriginal,
    NothingToRescue,
}

impl From<PackageError> for io::Error {
    fn from(error: PackageError) -> Self {
        let kind = match &error {
            PackageError::ArchiveTooLarge
            | PackageError::ArchiveDirectoryTooLarge
            | PackageError::ArchiveLink(..)
            | PackageError::DuplicateEntry(..)
            | PackageError::EncryptedEntry(..)
            | PackageError::UnsupportedCompression(..)
            | PackageError::TruncatedEntry(..)
            | PackageError::OverlappingEntries
            | PackageError::IncorrectEntrySize(..)
            | PackageError::DirectoryContainsData(..)
            | PackageError::UnsupportedTemplateEntry(..)
            | PackageError::NonUtf8TemplateName(..)
            | PackageError::ExpectedFile(..)
            | PackageError::ExpectedDirectory(..)
            | PackageError::TooManyEntries
            | PackageError::EntryTooLarge(..)
            | PackageError::InvalidDocumentList
            | PackageError::UnsupportedInfo
            | PackageError::NoDocuments
            | PackageError::InvalidDocumentId
            | PackageError::NothingToRescue
            | PackageError::InvalidFields(..)
            | PackageError::InvalidInfo(..)
            | PackageError::InvalidVersionJson(..)
            | PackageError::InvalidText(..)
            | PackageError::InvalidEntryName(..)
            | PackageError::MissingSharedAsset(..)
            | PackageError::InvalidTrackedVersion
            | PackageError::InvalidCommentsJson { .. }
            | PackageError::InvalidCommentFileName(..)
            | PackageError::InvalidCommentThread(..)
            | PackageError::InvalidComment(..) => io::ErrorKind::InvalidData,
            PackageError::ChangedOnDisk
            | PackageError::StaleArchive
            | PackageError::IdGeneration(..) => io::ErrorKind::Other,
            PackageError::MissingFile(..)
            | PackageError::PlainResources
            | PackageError::MissingTrackedVersion
            | PackageError::UnknownDocument(..)
            | PackageError::UnknownCommentDocument(..) => io::ErrorKind::NotFound,
            PackageError::InvalidPath(..)
            | PackageError::UnsupportedDocument(..)
            | PackageError::ExpectedRegularFile(..)
            | PackageError::Extension { .. }
            | PackageError::EmptyDocumentName => io::ErrorKind::InvalidInput,
            PackageError::LinkPath(..) => io::ErrorKind::PermissionDenied,
            PackageError::FileMetadata { error, .. } => error.kind(),
            PackageError::AlreadyExists(..) | PackageError::ReplacesOriginal => {
                io::ErrorKind::AlreadyExists
            }
        };
        io::Error::new(kind, error)
    }
}

impl fmt::Display for PackageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ArchiveTooLarge => f.write_str("Folio archive exceeds the file size limit."),
            Self::ArchiveDirectoryTooLarge => {
                f.write_str("Folio archive directory exceeds its size limit.")
            }
            Self::ArchiveLink(path) => write!(f, "Archive entry is a symbolic link: {path:?}."),
            Self::DuplicateEntry(path) => write!(f, "Duplicate archive entry: {path:?}."),
            Self::EncryptedEntry(path) => write!(f, "Encrypted archive entry: {path:?}."),
            Self::UnsupportedCompression(path) => {
                write!(f, "Unsupported archive compression for {path:?}.")
            }
            Self::TruncatedEntry(path) => write!(f, "Truncated archive entry: {path:?}."),
            Self::OverlappingEntries => f.write_str("Folio archive contains overlapping entries."),
            Self::IncorrectEntrySize(path) => write!(f, "Incorrect archive size for {path:?}."),
            Self::DirectoryContainsData(path) => {
                write!(f, "Archive directory contains data: {path:?}.")
            }
            Self::UnsupportedTemplateEntry(path) => {
                write!(f, "Unsupported template entry: {path:?}.")
            }
            Self::NonUtf8TemplateName(path) => {
                write!(f, "Template filename is not UTF-8: {path:?}.")
            }
            Self::ChangedOnDisk | Self::StaleArchive => f.write_str("The file changed on disk."),
            Self::ExpectedFile(path) => write!(f, "Expected a file at {path:?}."),
            Self::MissingFile(path) => write!(f, "Package file {path:?} is missing."),
            Self::ExpectedDirectory(path) => {
                write!(f, "Expected an archive directory at {path:?}.")
            }
            Self::TooManyEntries => f.write_str("Folio archive has too many entries."),
            Self::EntryTooLarge(path) => {
                write!(f, "Folio archive size limit exceeded at {path:?}.")
            }
            Self::InvalidPath(path) => write!(f, "Invalid package path {path:?}."),
            Self::UnsupportedDocument(path) => write!(f, "Unsupported document path {path:?}."),
            Self::ExpectedRegularFile(path) => write!(f, "Expected a regular file at {path:?}."),
            Self::LinkPath(path) => write!(f, "Package paths cannot use links: {path:?}."),
            Self::Extension { path, expected } => {
                write!(f, "Expected a .{expected} path, got {path:?}.")
            }
            Self::FileMetadata { path, error } => write!(f, "{}: {error}", path.display()),
            Self::EmptyDocumentName => f.write_str("Empty document name."),
            Self::InvalidDocumentList => {
                f.write_str("Expected a nonempty document list with unique identifiers and files.")
            }
            Self::UnsupportedInfo => f.write_str("Unsupported Folio metadata in info.json."),
            Self::NoDocuments => f.write_str("A folio must contain at least one document."),
            Self::InvalidDocumentId => f.write_str("Invalid document identifier in info.json."),
            Self::UnknownDocument(_) => f.write_str("Unknown document."),
            Self::UnknownCommentDocument(_) => f.write_str("Unknown comment document."),
            Self::InvalidCommentsJson { error, .. } => error.fmt(f),
            Self::InvalidCommentFileName(_) => f.write_str("Invalid comment file name."),
            Self::InvalidCommentThread(_) => f.write_str("Invalid comment thread or anchor."),
            Self::InvalidComment(_) => f.write_str("Invalid comment identifier or timestamp."),
            Self::InvalidFields(entry, error) => write!(f, "Invalid {entry}: {error}"),
            Self::InvalidInfo(error) => write!(f, "{error}"),
            Self::InvalidVersionJson(error) => write!(f, "{error}"),
            Self::InvalidText(error) => write!(f, "{error}"),
            Self::InvalidEntryName(error) => write!(f, "{error}"),
            Self::IdGeneration(error) => write!(f, "{error}"),
            Self::PlainResources => f.write_str("Plain text has no folio resources."),
            Self::MissingTrackedVersion => f.write_str("No tracked version."),
            Self::MissingSharedAsset(path) => write!(f, "Missing shared tracked asset {path:?}."),
            Self::InvalidTrackedVersion => f.write_str("Invalid tracked version metadata."),
            Self::AlreadyExists(path) => write!(f, "{}", path.display()),
            Self::ReplacesOriginal => {
                f.write_str("The copy to send would replace the original folio.")
            }
            Self::NothingToRescue => {
                f.write_str("There is no document, sheet or presentation left to read.")
            }
        }
    }
}

impl std::error::Error for PackageError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidEntryName(error) => Some(error),
            Self::InvalidFields(_, error) => Some(error),
            Self::InvalidInfo(error) => Some(error),
            Self::InvalidText(error) => Some(error),
            Self::InvalidVersionJson(error) => Some(error),
            Self::FileMetadata { error, .. } => Some(error),
            Self::InvalidCommentsJson { error, .. } => Some(error),
            _ => None,
        }
    }
}
