use std::{fmt, io};

#[derive(Debug)]
pub enum DocxError {
    Zip(zip::result::ZipError),
    Xml {
        part: String,
        error: roxmltree::Error,
    },
    Io(io::Error),
    Package(PackageError),
    Part {
        path: String,
        kind: PartError,
    },
    Resource {
        path: String,
        error: io::Error,
    },
}

impl fmt::Display for DocxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Zip(error) => write!(f, "Invalid Word archive: {error}"),
            Self::Xml { part, error } => write!(f, "Invalid XML in {part}: {error}"),
            Self::Io(error) => error.fmt(f),
            Self::Package(kind) => kind.fmt(f),
            Self::Part { path, kind } => write!(f, "{kind} at {path:?}."),
            Self::Resource { path, error } => write!(f, "Could not read {path}: {error}"),
        }
    }
}

impl std::error::Error for DocxError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Zip(error) => Some(error),
            Self::Xml { error, .. } => Some(error),
            Self::Part {
                kind: PartError::Read(error),
                ..
            } => Some(error),
            Self::Io(error) | Self::Resource { error, .. } => Some(error),
            _ => None,
        }
    }
}

impl From<zip::result::ZipError> for DocxError {
    fn from(error: zip::result::ZipError) -> Self {
        Self::Zip(error)
    }
}

impl From<io::Error> for DocxError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

#[derive(Debug)]
pub enum PackageError {
    Locked,
    OlderFormat,
    ArchiveTooLarge,
    TooManyEntries,
    DirectoryTooLarge,
    InvalidEntryName,
    OverlappingEntries,
    SourceTooLarge,
    ConvertedAssetsTooLarge,
    MissingMainRelationship,
    MissingBody,
    InvalidRunningContentTarget,
    StyleNestingLimit,
    FieldNestingLimit,
    InvalidRelationships,
    IncompleteRelationship,
    DuplicateRelationship,
    AmbiguousRelationship,
    InvalidPartPath,
    InvalidContentType,
    DuplicateContentType,
    NoDocuments,
}

impl fmt::Display for PackageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Locked => f.write_str("This Word file has a password."),
            Self::OlderFormat => f.write_str("This file is in the older Word format (.doc)."),
            Self::ArchiveTooLarge => f.write_str("Word archive exceeds the file size limit."),
            Self::TooManyEntries => f.write_str("Word archive has too many entries."),
            Self::DirectoryTooLarge => {
                f.write_str("Word archive directory exceeds its size limit.")
            }
            Self::InvalidEntryName => f.write_str("Word archive entry name is not UTF-8."),
            Self::OverlappingEntries => f.write_str("Word archive contains overlapping entries."),
            Self::ConvertedAssetsTooLarge => {
                f.write_str("Converted Word assets exceed the size limit.")
            }
            Self::SourceTooLarge => f.write_str("Converted Word text exceeds the size limit."),
            Self::MissingMainRelationship => {
                f.write_str("The Word package has no main document relationship.")
            }
            Self::MissingBody => f.write_str("The Word document has no body."),
            Self::InvalidRunningContentTarget => {
                f.write_str("Invalid Word header or footer relationship target.")
            }
            Self::StyleNestingLimit => {
                f.write_str("Word style inheritance exceeds the nesting limit.")
            }
            Self::FieldNestingLimit => f.write_str("Word fields exceed the nesting limit."),
            Self::InvalidRelationships => f.write_str("Invalid Word package relationships."),
            Self::IncompleteRelationship => f.write_str("Incomplete Word package relationship."),
            Self::DuplicateRelationship => f.write_str("Duplicate Word package relationship ID."),
            Self::AmbiguousRelationship => f.write_str("Ambiguous Word package relationship."),
            Self::InvalidPartPath => f.write_str("Invalid Word package part path."),
            Self::InvalidContentType => f.write_str("Invalid Word content type declaration."),
            Self::DuplicateContentType => f.write_str("Duplicate Word content type declaration."),
            Self::NoDocuments => f.write_str("No documents to export."),
        }
    }
}

#[derive(Debug)]
pub enum PartError {
    InvalidEntryPath,
    DuplicateEntry,
    LinkEntry,
    EncryptedEntry,
    UnsupportedCompression,
    EntryTooLarge,
    IncorrectEntrySize,
    TruncatedEntry,
    ReadLimit,
    IncompleteUtf16,
    InvalidUtf16,
    InvalidUtf8,
    XmlTextLimit,
    MarkupLimit,
    MissingXmlPart,
    XmlDepth,
    XmlAttributes,
    XmlNamespaces,
    XmlAttributeSize,
    MissingContentType,
    UnexpectedContentType,
    Read(io::Error),
}

impl fmt::Display for PartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidEntryPath => f.write_str("Invalid Word archive entry path"),
            Self::DuplicateEntry => f.write_str("Duplicate Word archive entry"),
            Self::LinkEntry => f.write_str("Word archive entry is a symbolic link"),
            Self::EncryptedEntry => f.write_str("Encrypted Word archive entry"),
            Self::UnsupportedCompression => f.write_str("Unsupported Word archive compression"),
            Self::EntryTooLarge => f.write_str("Word archive size limit exceeded"),
            Self::IncorrectEntrySize => f.write_str("Incorrect Word archive entry size"),
            Self::TruncatedEntry => f.write_str("Truncated Word archive entry"),
            Self::ReadLimit => f.write_str("Word archive read limit exceeded"),
            Self::IncompleteUtf16 => f.write_str("Incomplete UTF-16 in Word XML"),
            Self::InvalidUtf16 => f.write_str("Word XML has invalid UTF-16"),
            Self::InvalidUtf8 => f.write_str("Word XML has invalid UTF-8"),
            Self::XmlTextLimit => f.write_str("Word XML exceeds the total text size limit"),
            Self::MarkupLimit => f.write_str("Word XML exceeds the markup limit"),
            Self::MissingXmlPart => f.write_str("Missing required Word XML part"),
            Self::XmlDepth => f.write_str("Word XML exceeds the element depth limit"),
            Self::XmlAttributes => f.write_str("Word XML element has too many attributes"),
            Self::XmlNamespaces => f.write_str("Word XML has too many namespace declarations"),
            Self::XmlAttributeSize => f.write_str("Word XML attribute exceeds the size limit"),
            Self::MissingContentType => f.write_str("Missing Word content type"),
            Self::UnexpectedContentType => {
                f.write_str("Unsupported Word main document content type")
            }
            Self::Read(error) => error.fmt(f),
        }
    }
}
