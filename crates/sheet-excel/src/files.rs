//! The files inside an Excel file, and what each says of the others.

use std::{
    collections::HashMap,
    io::{Cursor, Read as _},
};

use roxmltree::{Document, Node};
use zip::ZipArchive;

pub struct Files<'b> {
    archive: ZipArchive<Cursor<&'b [u8]>>,
}

/// Another file that one needs.
pub struct Relation {
    /// The last word of its kind, such as `drawing`.
    pub kind: String,
    pub path: String,
    /// It is an address, and not a file of these.
    pub is_outside: bool,
}

/// The path that `target` has for a file.
fn resolve(of: &str, target: &str) -> String {
    let mut path: Vec<&str> = match target.strip_prefix('/') {
        Some(_) => Vec::new(),
        None => of.split('/').rev().skip(1).collect(),
    };
    if !target.starts_with('/') {
        path.reverse();
    }
    for part in target.split('/').filter(|part| !part.is_empty()) {
        match part {
            "." => {}
            ".." => _ = path.pop(),
            part => path.push(part),
        }
    }
    path.join("/")
}

/// Those below with this name, whatever the prefix.
pub fn children<'a, 'd>(
    node: Node<'a, 'd>,
    name: &'static str,
) -> impl Iterator<Item = Node<'a, 'd>> + Clone {
    let children = node.children();
    children.filter(move |node| node.is_element() && node.tag_name().name() == name)
}

pub fn child<'a, 'd>(node: Node<'a, 'd>, name: &'static str) -> Option<Node<'a, 'd>> {
    children(node, name).next()
}

/// An attribute by its name, whatever the prefix.
pub fn attribute<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    let mut attributes = node.attributes();
    let found = attributes.find(|attribute| attribute.name() == name)?;
    Some(found.value())
}

pub fn number<T: std::str::FromStr>(node: Node, name: &str) -> Option<T> {
    node.attribute(name)?.trim().parse().ok()
}

impl<'b> Files<'b> {
    pub fn new(bytes: &'b [u8]) -> Option<Self> {
        let archive = ZipArchive::new(Cursor::new(bytes)).ok()?;
        Some(Self { archive })
    }

    pub fn bytes(&mut self, path: &str) -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        let mut file = self.archive.by_name(path).ok()?;
        file.read_to_end(&mut bytes).ok()?;
        Some(bytes)
    }

    pub fn text(&mut self, path: &str) -> Option<String> {
        let text = String::from_utf8(self.bytes(path)?).ok()?;
        Some(text.trim_start_matches('\u{feff}').to_owned())
    }

    /// The other files of one, by the names that it gives them.
    pub fn relations(&mut self, of: &str) -> HashMap<String, Relation> {
        let (folder, name) = of.rsplit_once('/').unwrap_or(("", of));
        let path = format!("{folder}/_rels/{name}.rels");
        let Some(xml) = self.text(path.trim_start_matches('/')) else {
            return HashMap::new();
        };
        let Ok(document) = Document::parse(&xml) else {
            return HashMap::new();
        };
        let all = children(document.root_element(), "Relationship");
        let relations = all.filter_map(|node| {
            let kind = node.attribute("Type")?.rsplit('/').next()?;
            let is_outside = node.attribute("TargetMode") == Some("External");
            let target = node.attribute("Target")?;
            let relation = Relation {
                kind: kind.into(),
                path: match is_outside {
                    true => target.to_owned(),
                    false => resolve(of, target),
                },
                is_outside,
            };
            Some((node.attribute("Id")?.to_owned(), relation))
        });
        relations.collect()
    }
}

/// The files of the sheets, by their names in small letters and in their order, and those that the
/// whole book has.
pub struct Sheets {
    pub sheets: Vec<(String, String)>,
    /// The name of each sheet by the number that other files call it by.
    pub numbers: HashMap<String, String>,
    pub theme: Option<String>,
    pub slicer_caches: Vec<String>,
}

pub fn sheets(files: &mut Files) -> Option<Sheets> {
    let start = files.relations("").into_values();
    let mut start = start.filter(|relation| relation.kind == "officeDocument");
    let path = start.next()?.path;
    let relations = files.relations(&path);
    let theme = relations.values().find(|relation| relation.kind == "theme");
    let theme = theme.map(|relation| relation.path.clone());
    let xml = files.text(&path)?;
    let document = Document::parse(&xml).ok()?;
    let sheets = children(child(document.root_element(), "sheets")?, "sheet");
    let numbers = sheets.clone().filter_map(|sheet| {
        let name = sheet.attribute("name")?.to_lowercase();
        Some((sheet.attribute("sheetId")?.to_owned(), name))
    });
    let numbers = numbers.collect();
    let caches = relations.values();
    let caches = caches.filter(|relation| relation.kind == "slicerCache");
    let sheets = sheets.filter_map(|sheet| {
        let relation = relations.get(attribute(sheet, "id")?)?;
        Some((
            sheet.attribute("name")?.to_lowercase(),
            relation.path.clone(),
        ))
    });
    Some(Sheets {
        sheets: sheets.collect(),
        numbers,
        theme,
        slicer_caches: caches.map(|relation| relation.path.clone()).collect(),
    })
}
