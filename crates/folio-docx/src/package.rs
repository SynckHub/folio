mod read;

use crate::{DocxError, PackageError, PartError};
use roxmltree::Document;
use std::collections::{BTreeMap, HashMap};
use std::fmt::{self, Write as _};
use std::io::{Cursor, Write};
use zip::{CompressionMethod, DateTime, ZipWriter, write::SimpleFileOptions};

pub(crate) use read::{Archive, Xml};

pub(crate) const WORD: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
pub(crate) const STRICT_WORD: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";
pub(crate) const OFFICE_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub(crate) const STRICT_REL: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";
pub(crate) const PACKAGE_REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
pub(crate) const DRAWING: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
pub(crate) const WP: &str =
    "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
pub(crate) const CORE_REL: &str =
    "http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties";
pub(crate) const DC: &str = "http://purl.org/dc/elements/1.1/";

const MAX_PART_PATH_BYTES: usize = 1024;
const MAX_PART_DEPTH: usize = 32;

fn valid_part_path(path: &str) -> bool {
    path.len() <= MAX_PART_PATH_BYTES
        && path.split('/').enumerate().all(|(depth, name)| {
            depth < MAX_PART_DEPTH
                && !matches!(name, "" | "." | "..")
                && !name
                    .bytes()
                    .any(|byte| byte.is_ascii_control() || b"\\:".contains(&byte))
        })
}

fn part_error(path: &str, kind: PartError) -> DocxError {
    DocxError::Part {
        path: path.into(),
        kind,
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Relationship<'a> {
    pub kind: &'a str,
    pub target: &'a str,
    pub external: bool,
}

impl Relationship<'_> {
    pub(crate) fn path(self, part: &str) -> Option<String> {
        if self.external
            || self.target.is_empty()
            || self.target.len() > MAX_PART_PATH_BYTES + 1
            || self.target.starts_with("//")
            || self.target.contains(['\\', ':', '#', '?'])
        {
            return None;
        }
        let mut components = Vec::new();
        if !self.target.starts_with('/')
            && let Some((folder, _)) = part.rsplit_once('/')
        {
            components.extend(folder.split('/'));
        }
        for component in self.target.split('/') {
            match component {
                "" | "." => {}
                ".." => {
                    components.pop()?;
                }
                name => components.push(name),
            }
        }
        let path = components.join("/");
        valid_part_path(&path).then_some(path)
    }
}

#[derive(Default)]
pub(crate) struct Relationships<'a>(pub HashMap<&'a str, Relationship<'a>>);

impl<'a> Relationships<'a> {
    pub(crate) fn parse(xml: Option<&'a Document<'_>>) -> Result<Self, DocxError> {
        let Some(xml) = xml else {
            return Ok(Self::default());
        };
        let root = xml.root_element();
        if !root.has_tag_name((PACKAGE_REL, "Relationships")) {
            return Err(DocxError::Package(PackageError::InvalidRelationships));
        }
        let mut links = HashMap::new();
        for element in root
            .children()
            .filter(|node| node.has_tag_name((PACKAGE_REL, "Relationship")))
        {
            let (Some(id), Some(kind), Some(target)) = (
                element.attribute("Id"),
                element.attribute("Type"),
                element.attribute("Target"),
            ) else {
                return Err(DocxError::Package(PackageError::IncompleteRelationship));
            };
            let kind = [OFFICE_REL, STRICT_REL]
                .into_iter()
                .find_map(|prefix| kind.strip_prefix(prefix)?.strip_prefix('/'))
                .unwrap_or(kind);
            let relationship = Relationship {
                kind,
                target,
                external: element.attribute("TargetMode") == Some("External"),
            };
            if links.insert(id, relationship).is_some() {
                return Err(DocxError::Package(PackageError::DuplicateRelationship));
            }
        }
        Ok(Self(links))
    }

    pub(crate) fn part(&self, source: &str, kind: &str) -> Result<Option<String>, DocxError> {
        let mut links = self.0.values().filter(|link| link.kind == kind);
        let Some(link) = links.next() else {
            return Ok(None);
        };
        if links.next().is_some() {
            return Err(DocxError::Package(PackageError::AmbiguousRelationship));
        }
        link.path(source)
            .map(Some)
            .ok_or(DocxError::Package(PackageError::InvalidPartPath))
    }

    pub(crate) fn xml(
        &self,
        archive: &mut Archive<'_>,
        source: &str,
        kind: &str,
    ) -> Result<Option<Xml>, DocxError> {
        self.part(source, kind)?
            .map(|path| Xml::required(archive, &path))
            .transpose()
    }
}

pub(crate) fn relationship_path(part: &str) -> String {
    part.rsplit_once('/').map_or_else(
        || format!("_rels/{part}.rels"),
        |(directory, name)| format!("{directory}/_rels/{name}.rels"),
    )
}

pub(crate) struct ContentTypes<'a> {
    overrides: HashMap<&'a str, &'a str>,
    defaults: HashMap<String, &'a str>,
}

impl<'a> ContentTypes<'a> {
    pub(crate) fn parse(document: &'a Document<'_>) -> Result<Self, DocxError> {
        const NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
        const INVALID: DocxError = DocxError::Package(PackageError::InvalidContentType);
        let root = document.root_element();
        if !root.has_tag_name((NS, "Types")) {
            return Err(INVALID);
        }
        let mut types = Self {
            overrides: HashMap::new(),
            defaults: HashMap::new(),
        };
        for node in root
            .children()
            .filter(|node| node.tag_name().namespace() == Some(NS))
        {
            let kind = node.attribute("ContentType");
            let previous = match node.tag_name().name() {
                "Override" => types.overrides.insert(
                    node.attribute("PartName")
                        .and_then(|path| path.strip_prefix('/'))
                        .filter(|path| valid_part_path(path))
                        .ok_or(INVALID)?,
                    kind.ok_or(INVALID)?,
                ),
                "Default" => types.defaults.insert(
                    node.attribute("Extension")
                        .ok_or(INVALID)?
                        .to_ascii_lowercase(),
                    kind.ok_or(INVALID)?,
                ),
                _ => continue,
            };
            if previous.is_some() {
                return Err(DocxError::Package(PackageError::DuplicateContentType));
            }
        }
        Ok(types)
    }

    fn get(&self, path: &str) -> Option<&'a str> {
        self.overrides.get(path).copied().or_else(|| {
            let (_, extension) = path.rsplit('/').next()?.rsplit_once('.')?;
            self.defaults.get(&extension.to_ascii_lowercase()).copied()
        })
    }

    pub(crate) fn require_main(&self, path: &str) -> Result<(), DocxError> {
        let kind = self
            .get(path)
            .ok_or_else(|| part_error(path, PartError::MissingContentType))?;
        if [
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml",
            "application/vnd.ms-word.document.macroEnabled.main+xml",
            "application/vnd.ms-word.template.macroEnabledTemplate.main+xml",
        ]
        .iter()
        .any(|expected| kind.eq_ignore_ascii_case(expected))
        {
            Ok(())
        } else {
            Err(part_error(path, PartError::UnexpectedContentType))
        }
    }

    pub(crate) fn is_image(&self, path: &str) -> bool {
        self.get(path)
            .and_then(|kind| kind.split_once('/'))
            .is_some_and(|(family, subtype)| {
                family.eq_ignore_ascii_case("image") && !subtype.is_empty()
            })
    }
}

/// A file with these parts, the same for the same parts.
pub fn write_zip(parts: BTreeMap<String, Vec<u8>>) -> Result<Vec<u8>, DocxError> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(DateTime::default());
    for (path, data) in parts {
        zip.start_file(path, options)?;
        zip.write_all(&data)?;
    }
    Ok(zip.finish()?.into_inner())
}

/// A text as it stands in XML.
pub struct Escaped<'a>(pub &'a str);

impl fmt::Display for Escaped<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for ch in self.0.chars() {
            match ch {
                '&' => f.write_str("&amp;")?,
                '<' => f.write_str("&lt;")?,
                '>' => f.write_str("&gt;")?,
                '"' => f.write_str("&quot;")?,
                '\r' => f.write_str("&#13;")?,
                '\n' => f.write_str("&#10;")?,
                '\t' => f.write_str("&#9;")?,
                ch if !xml_char(ch) => f.write_char('�')?,
                ch => f.write_char(ch)?,
            }
        }
        Ok(())
    }
}

pub(crate) fn xml_char(ch: char) -> bool {
    matches!(ch, '\t' | '\n' | '\r' | ' '..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}')
}

/// What a picture is, by the end of its name.
pub fn image_type(extension: &str) -> Option<&'static str> {
    match extension {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "bmp" => Some("image/bmp"),
        "tif" | "tiff" => Some("image/tiff"),
        "emf" => Some("image/x-emf"),
        "wmf" => Some("image/x-wmf"),
        _ => None,
    }
}
