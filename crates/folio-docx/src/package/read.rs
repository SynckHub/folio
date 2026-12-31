use super::{part_error, valid_part_path};
use crate::original::reversed;
use crate::{DocxError, PackageError, PartError};
use roxmltree::{Document, ParsingOptions};
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use zip::read::{ArchiveOffset, Config, OwnedZipFileEntry};
use zip::unstable::read::ZipIterable;
use zip::{CompressionMethod, ZipReadOptions};

const MAX_ENTRIES: usize = 8192;
const MAX_ARCHIVE_BYTES: usize = 512 * 1024 * 1024;
const MAX_DIRECTORY_BYTES: u64 = 16 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 256 * 1024 * 1024;
const MAX_ENTRY_BYTES: u64 = 128 * 1024 * 1024;
const MAX_XML_BYTES: u64 = 32 * 1024 * 1024;
const MAX_TOTAL_XML_BYTES: usize = 64 * 1024 * 1024;
const MAX_XML_ITEMS: usize = 2_000_000;
const MAX_XML_DEPTH: usize = 128;
const MAX_XML_ATTRIBUTES: usize = 256;
/// Word keeps a second copy of a drawing in one attribute.
const MAX_XML_ATTRIBUTE_BYTES: usize = 8 * 1024 * 1024;
const MAX_XML_NAMESPACES: usize = 1024;

pub(crate) struct Archive<'a> {
    reader: Cursor<&'a [u8]>,
    entries: HashMap<String, OwnedZipFileEntry>,
    remaining: u64,
    xml_bytes: usize,
    xml_items: usize,
    /// Read the parts as they were before their tracked changes.
    pub(crate) original: bool,
}

impl<'a> Archive<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Result<Self, DocxError> {
        if bytes.len() > MAX_ARCHIVE_BYTES {
            return Err(DocxError::Package(PackageError::ArchiveTooLarge));
        }
        // Word locks a file inside the container its older format used.
        if bytes.starts_with(b"\xd0\xcf\x11\xe0") {
            let locked: Vec<u8> = "EncryptedPackage"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect();
            let locked = bytes.windows(locked.len()).any(|part| part == locked);
            return Err(DocxError::Package(if locked {
                PackageError::Locked
            } else {
                PackageError::OlderFormat
            }));
        }
        let reader = Cursor::new(bytes);
        let config = Config {
            archive_offset: ArchiveOffset::Known(0),
        };
        let mut zip = ZipIterable::try_new(reader, config)?.enforce_header_consistency(true);
        if zip.len() > MAX_ENTRIES {
            return Err(DocxError::Package(PackageError::TooManyEntries));
        }
        let mut entries = HashMap::with_capacity(zip.len());
        let mut names = HashSet::with_capacity(zip.len());
        let mut ranges = Vec::with_capacity(zip.len());
        let mut reader = Cursor::new(bytes);
        let mut central_start = None;
        let mut remaining = MAX_TOTAL_BYTES;
        for entry in zip.files()? {
            let entry = OwnedZipFileEntry::from(entry?);
            let central_start = *central_start.get_or_insert(entry.central_header_start());
            if entry.central_header_start().saturating_sub(central_start) > MAX_DIRECTORY_BYTES {
                return Err(DocxError::Package(PackageError::DirectoryTooLarge));
            }
            let raw = std::str::from_utf8(entry.name_raw())
                .map_err(|_| DocxError::Package(PackageError::InvalidEntryName))?;
            let name = if entry.is_dir() {
                raw.strip_suffix('/').unwrap_or(raw)
            } else {
                raw
            };
            if !valid_part_path(name) {
                return Err(part_error(name, PartError::InvalidEntryPath));
            }
            if !names.insert(name.to_lowercase().to_uppercase()) {
                return Err(part_error(name, PartError::DuplicateEntry));
            }
            if entry.is_symlink() {
                return Err(part_error(name, PartError::LinkEntry));
            }
            if entry.encrypted() {
                return Err(part_error(name, PartError::EncryptedEntry));
            }
            if !matches!(
                entry.compression(),
                CompressionMethod::Stored | CompressionMethod::Deflated
            ) {
                return Err(part_error(name, PartError::UnsupportedCompression));
            }
            if entry.size() > MAX_ENTRY_BYTES.min(remaining) {
                return Err(part_error(name, PartError::EntryTooLarge));
            }
            if (entry.is_dir() && entry.size() != 0)
                || (entry.compression() == CompressionMethod::Stored
                    && entry.compressed_size() != entry.size())
            {
                return Err(part_error(name, PartError::IncorrectEntrySize));
            }
            remaining -= entry.size();

            let file = entry
                .as_ref()
                .with_reader(&mut reader, ZipReadOptions::new())?;
            let end = file
                .data_start()
                .and_then(|start| start.checked_add(file.compressed_size()))
                .filter(|&end| end <= central_start)
                .ok_or_else(|| part_error(name, PartError::TruncatedEntry))?;
            ranges.push((entry.header_start(), end));
            drop(file);
            if !entry.is_dir() {
                entries.insert(name.to_owned(), entry);
            }
        }
        ranges.sort_unstable();
        if ranges.windows(2).any(|pair| pair[0].1 > pair[1].0) {
            return Err(DocxError::Package(PackageError::OverlappingEntries));
        }
        Ok(Self {
            reader,
            entries,
            remaining: MAX_TOTAL_BYTES,
            xml_bytes: 0,
            xml_items: 0,
            original: false,
        })
    }

    fn read(&mut self, path: &str, limit: u64) -> Result<Option<Vec<u8>>, DocxError> {
        let Some(entry) = self.entries.get(path) else {
            return Ok(None);
        };
        let limit = limit.min(self.remaining);
        let size = entry.size();
        if size > limit {
            return Err(part_error(path, PartError::ReadLimit));
        }
        let file = entry
            .as_ref()
            .with_reader(&mut self.reader, ZipReadOptions::new())?;
        let bytes = read_bounded(file, limit, path)?;
        if bytes.len() as u64 != size {
            return Err(part_error(path, PartError::IncorrectEntrySize));
        }
        self.remaining -= bytes.len() as u64;
        Ok(Some(bytes))
    }

    pub(crate) fn asset(&mut self, path: &str) -> Result<Option<Vec<u8>>, DocxError> {
        self.read(path, MAX_ENTRY_BYTES)
    }

    pub(crate) fn account_expansion(&mut self, bytes: usize) -> Result<(), DocxError> {
        self.remaining = self
            .remaining
            .checked_sub(bytes as u64)
            .ok_or(DocxError::Package(PackageError::ConvertedAssetsTooLarge))?;
        Ok(())
    }
}

fn read_bounded(reader: impl Read, limit: u64, path: &str) -> Result<Vec<u8>, DocxError> {
    let mut bytes = Vec::new();
    reader
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| part_error(path, PartError::Read(error)))?;
    if bytes.len() as u64 > limit {
        return Err(part_error(path, PartError::ReadLimit));
    }
    Ok(bytes)
}

pub(crate) struct Xml {
    path: String,
    text: String,
}

impl Xml {
    pub(crate) fn read(archive: &mut Archive<'_>, path: &str) -> Result<Option<Self>, DocxError> {
        archive
            .read(path, MAX_XML_BYTES)?
            .map(|bytes| {
                let text = if let Some(bom) = bytes
                    .get(..2)
                    .filter(|bom| matches!(*bom, [0xff, 0xfe] | [0xfe, 0xff]))
                {
                    let (chunks, remainder) = bytes[2..].as_chunks::<2>();
                    if !remainder.is_empty() {
                        return Err(part_error(path, PartError::IncompleteUtf16));
                    }
                    let units: Vec<_> = chunks
                        .iter()
                        .map(|pair| {
                            if bom[0] == 0xff {
                                u16::from_le_bytes([pair[0], pair[1]])
                            } else {
                                u16::from_be_bytes([pair[0], pair[1]])
                            }
                        })
                        .collect();
                    String::from_utf16(&units)
                        .map_err(|_| part_error(path, PartError::InvalidUtf16))?
                } else {
                    String::from_utf8(bytes)
                        .map_err(|_| part_error(path, PartError::InvalidUtf8))?
                };
                archive.xml_bytes += text.len();
                if archive.xml_bytes > MAX_TOTAL_XML_BYTES {
                    return Err(part_error(path, PartError::XmlTextLimit));
                }
                // roxmltree reserves storage from these counts before applying nodes_limit.
                archive.xml_items += text
                    .bytes()
                    .filter(|byte| matches!(byte, b'<' | b'='))
                    .count();
                if archive.xml_items > MAX_XML_ITEMS {
                    return Err(part_error(path, PartError::MarkupLimit));
                }
                let mut xml = Self {
                    path: path.into(),
                    text,
                };
                if archive.original {
                    xml.text = reversed(&xml.parse()?);
                }
                Ok(xml)
            })
            .transpose()
    }

    pub(crate) fn required(archive: &mut Archive<'_>, path: &str) -> Result<Self, DocxError> {
        Self::read(archive, path)?.ok_or_else(|| part_error(path, PartError::MissingXmlPart))
    }

    pub(crate) fn path(&self) -> &str {
        &self.path
    }

    pub(crate) fn parse(&self) -> Result<Document<'_>, DocxError> {
        check_xml_structure(&self.text, &self.path)?;
        Document::parse_with_options(
            &self.text,
            ParsingOptions {
                allow_dtd: false,
                nodes_limit: MAX_XML_ITEMS as u32,
                entity_resolver: None,
            },
        )
        .map_err(|error| DocxError::Xml {
            part: self.path.clone(),
            error,
        })
    }
}

// Bound structural work before roxmltree resolves attributes and namespace scopes.
// The parser still validates the XML, including incomplete tags and unbalanced names.
fn check_xml_structure(mut rest: &str, path: &str) -> Result<(), DocxError> {
    let mut depth = 0usize;
    let mut namespaces = 0;
    while let Some((_, mut tag)) = rest.split_once('<') {
        if tag.starts_with("!DOCTYPE") {
            return Err(DocxError::Xml {
                part: path.into(),
                error: roxmltree::Error::DtdDetected,
            });
        }
        if let Some((body, end)) = [("!--", "-->"), ("![CDATA[", "]]>"), ("?", "?>")]
            .into_iter()
            .find_map(|(prefix, end)| Some((tag.strip_prefix(prefix)?, end)))
        {
            let Some((_, next)) = body.split_once(end) else {
                break;
            };
            rest = next;
            continue;
        }

        let closing = tag.starts_with('/');
        let mut attributes = 0;
        loop {
            let Some(at) = tag.find(['=', '\'', '"', '>']) else {
                return Ok(());
            };
            let delimiter = tag.as_bytes()[at];
            let before = &tag[..at];
            tag = &tag[at + 1..];
            match delimiter {
                b'>' => {
                    if closing {
                        depth = depth.saturating_sub(1);
                    } else {
                        if depth == MAX_XML_DEPTH {
                            return Err(part_error(path, PartError::XmlDepth));
                        }
                        depth += usize::from(!before.ends_with('/'));
                    }
                    rest = tag;
                    break;
                }
                b'=' => {
                    attributes += 1;
                    if attributes > MAX_XML_ATTRIBUTES {
                        return Err(part_error(path, PartError::XmlAttributes));
                    }
                    let name = before
                        .trim_end_matches([' ', '\t', '\r', '\n'])
                        .rsplit([' ', '\t', '\r', '\n'])
                        .next()
                        .unwrap_or_default();
                    if name == "xmlns" || name.starts_with("xmlns:") {
                        namespaces += 1;
                        if namespaces > MAX_XML_NAMESPACES {
                            return Err(part_error(path, PartError::XmlNamespaces));
                        }
                    }
                }
                quote => {
                    let Some(end) = tag.find(char::from(quote)) else {
                        return Ok(());
                    };
                    if end > MAX_XML_ATTRIBUTE_BYTES {
                        return Err(part_error(path, PartError::XmlAttributeSize));
                    }
                    tag = &tag[end + 1..];
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_docx_bounded_reader_checks_actual_bytes_without_a_zip_header() {
        assert_eq!(read_bounded(&b"abc"[..], 3, "part").unwrap(), b"abc");
        let mut bytes = &b"abcdefgh"[..];
        assert!(read_bounded(&mut bytes, 3, "part").is_err());
        assert_eq!(bytes, b"efgh");
    }

    #[test]
    fn hostile_docx_xml_size_budget_includes_repeated_reads() {
        let bytes =
            super::super::write_zip([("part.xml".into(), b"<doc/>".to_vec())].into()).unwrap();
        let mut archive = Archive::new(&bytes).unwrap();
        archive.xml_bytes = MAX_TOTAL_XML_BYTES - b"<doc/>".len();
        assert!(Xml::required(&mut archive, "part.xml").is_ok());
        let error = Xml::required(&mut archive, "part.xml").err().unwrap();
        assert!(
            error.to_string().contains("total text size limit"),
            "{error}"
        );
    }
}
