// Structural checks for the subset written by Folio. Sequences follow
// ECMA-376 Part 1 (WordprocessingML) and Part 2 (Open Packaging Conventions).
use crate::package::{DRAWING, OFFICE_REL, PACKAGE_REL, WORD, WP};
use roxmltree::{Document, Node};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};

const CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const WORD_TYPE: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.";
const REL_TYPE: &str = "application/vnd.openxmlformats-package.relationships+xml";

pub(in crate::tests) fn validate(bytes: &[u8]) {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut parts = BTreeMap::new();
    for index in 0..zip.len() {
        let mut file = zip.by_index(index).unwrap();
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).unwrap();
        assert!(
            parts
                .insert(file.name().unwrap().into_owned(), bytes)
                .is_none()
        );
    }
    let xml = |path: &str| Document::parse(std::str::from_utf8(&parts[path]).unwrap()).unwrap();
    let types = xml("[Content_Types].xml");
    assert!(types.root_element().has_tag_name((CT, "Types")));
    let mut defaults = BTreeMap::new();
    let mut overrides = BTreeMap::new();
    for node in types.root_element().children().filter(Node::is_element) {
        let kind = node.attribute("ContentType").unwrap();
        if node.has_tag_name((CT, "Default")) {
            assert!(
                defaults
                    .insert(node.attribute("Extension").unwrap(), kind)
                    .is_none()
            );
        } else {
            assert!(node.has_tag_name((CT, "Override")));
            let path = node
                .attribute("PartName")
                .unwrap()
                .strip_prefix('/')
                .unwrap();
            assert!(parts.contains_key(path), "{path}");
            assert!(overrides.insert(path, kind).is_none(), "{path}");
        }
    }
    assert_eq!(defaults["rels"], REL_TYPE);
    let kind = |path: &str| {
        overrides.get(path).copied().unwrap_or_else(|| {
            let extension = path.rsplit_once('.').unwrap().1;
            *defaults
                .get(extension)
                .unwrap_or_else(|| panic!("missing content type for {path}"))
        })
    };
    for path in parts.keys().filter(|path| *path != "[Content_Types].xml") {
        assert!(!kind(path).is_empty());
    }
    for (path, suffix) in [
        ("word/document.xml", "document.main+xml"),
        ("word/styles.xml", "styles+xml"),
        ("word/settings.xml", "settings+xml"),
        ("word/numbering.xml", "numbering+xml"),
        ("word/footnotes.xml", "footnotes+xml"),
        ("word/endnotes.xml", "endnotes+xml"),
        ("word/header1.xml", "header+xml"),
        ("word/footer1.xml", "footer+xml"),
    ] {
        if parts.contains_key(path) {
            assert_eq!(kind(path), format!("{WORD_TYPE}{suffix}"), "{path}");
        }
    }

    let mut relationships = BTreeMap::new();
    let mut targets = BTreeSet::new();
    assert!(parts.contains_key("word/_rels/document.xml.rels"));
    for rels in parts.keys().filter(|path| path.ends_with(".rels")) {
        let rels = rels.as_str();
        let base = if rels == "_rels/.rels" { "" } else { "word/" };
        let doc = xml(rels);
        assert!(
            doc.root_element()
                .has_tag_name((PACKAGE_REL, "Relationships"))
        );
        let mut ids = BTreeMap::new();
        for node in doc.root_element().children().filter(Node::is_element) {
            assert!(node.has_tag_name((PACKAGE_REL, "Relationship")));
            let id = node.attribute("Id").unwrap();
            let rel_type = node.attribute("Type").unwrap();
            let target = node.attribute("Target").unwrap();
            assert!(
                ids.insert(id.to_owned(), rel_type.to_owned()).is_none(),
                "{rels}: {id}"
            );
            if node.attribute("TargetMode") == Some("External") {
                assert_eq!(rel_type, format!("{OFFICE_REL}/hyperlink"));
                assert!(crate::external_link(target), "{target}");
            } else {
                assert!(node.attribute("TargetMode").is_none());
                let path = format!("{base}{target}");
                assert!(parts.contains_key(&path), "{rels}: {target}");
                let rel_kind = rel_type.rsplit_once('/').unwrap().1;
                match rel_kind {
                    "officeDocument" => assert_eq!(path, "word/document.xml"),
                    "styles" | "numbering" | "footnotes" | "endnotes" => {
                        assert_eq!(path, format!("word/{rel_kind}.xml"))
                    }
                    // Each kind of page has a pair of its own.
                    "header" | "footer" => {
                        assert!((1..=10).any(|pair| path == format!("word/{rel_kind}{pair}.xml")))
                    }
                    "settings" => {
                        assert_eq!(rel_type, format!("{OFFICE_REL}/settings"));
                        assert_eq!(rels, "word/_rels/document.xml.rels");
                        assert_eq!(path, "word/settings.xml");
                    }
                    "core-properties" => assert_eq!(
                        kind(&path),
                        "application/vnd.openxmlformats-package.core-properties+xml"
                    ),
                    "image" => assert!(kind(&path).starts_with("image/"), "{path}"),
                    _ => panic!("unexpected relationship type {rel_type}"),
                }
                targets.insert(path);
            }
        }
        relationships.insert(rels, ids);
    }
    assert_eq!(
        targets,
        parts
            .keys()
            .filter(|path| !path.ends_with(".rels") && *path != "[Content_Types].xml")
            .cloned()
            .collect()
    );

    let main = xml("word/document.xml");
    let styles = xml("word/styles.xml");
    let settings = xml("word/settings.xml");
    let settings = settings.root_element();
    assert!(settings.has_tag_name((WORD, "settings")));
    sequence(
        settings,
        &[
            "mirrorMargins",
            "autoHyphenation",
            "evenAndOddHeaders",
            "updateFields",
            "endnotePr",
            "compat",
        ],
        &["autoHyphenation"],
    );
    assert_eq!(word_children(settings, "autoHyphenation").count(), 1);
    assert_eq!(word_children(settings, "compat").count(), 1);
    let numbering = parts
        .contains_key("word/numbering.xml")
        .then(|| xml("word/numbering.xml"));
    let footnotes = parts
        .contains_key("word/footnotes.xml")
        .then(|| xml("word/footnotes.xml"));

    let endnotes = parts
        .contains_key("word/endnotes.xml")
        .then(|| xml("word/endnotes.xml"));

    let body = main.root_element().first_element_child().unwrap();
    assert!(main.root_element().has_tag_name((WORD, "document")));
    assert!(body.has_tag_name((WORD, "body")));
    assert_eq!(
        body.children()
            .filter(|n| n.has_tag_name((WORD, "sectPr")))
            .count(),
        1
    );
    assert!(
        body.last_element_child()
            .unwrap()
            .has_tag_name((WORD, "sectPr"))
    );
    assert!(styles.root_element().has_tag_name((WORD, "styles")));
    let style_ids = unique_ids(word_children(styles.root_element(), "style"), "styleId");
    let starts = unique_ids(word_children_in(body, "bookmarkStart"), "id");
    assert_eq!(
        starts,
        unique_ids(word_children_in(body, "bookmarkEnd"), "id")
    );
    let names = unique_ids(word_children_in(body, "bookmarkStart"), "name");
    assert!(names.iter().all(|name| {
        name.len() <= 40
            && (name.as_bytes()[0].is_ascii_alphabetic() || name.starts_with('_'))
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    }));
    let mut drawing_ids = BTreeSet::new();
    for node in main.descendants().filter(|n| n.has_tag_name((WP, "docPr"))) {
        assert!(drawing_ids.insert(node.attribute("id").unwrap()));
    }

    if let Some(numbering) = &numbering {
        let mut numbering_levels = BTreeMap::new();
        let root = numbering.root_element();
        assert!(root.has_tag_name((WORD, "numbering")));
        sequence(
            root,
            &["numPicBullet", "abstractNum", "num", "numIdMacAtCleanup"],
            &["numPicBullet", "abstractNum", "num"],
        );
        let abstract_ids = unique_ids(word_children(root, "abstractNum"), "abstractNumId");
        let num_ids = unique_ids(word_children(root, "num"), "numId");
        assert!(!num_ids.is_empty());
        let mut definitions = BTreeMap::new();
        for node in word_children(root, "abstractNum") {
            sequence(
                node,
                &[
                    "nsid",
                    "multiLevelType",
                    "tmpl",
                    "name",
                    "styleLink",
                    "numStyleLink",
                    "lvl",
                ],
                &["lvl"],
            );
            let levels = unique_ids(word_children(node, "lvl"), "ilvl");
            assert!(!levels.is_empty());
            for lvl in word_children(node, "lvl") {
                assert!(attr(lvl, "ilvl").parse::<u8>().unwrap() <= 8);
                sequence(
                    lvl,
                    &[
                        "start",
                        "numFmt",
                        "lvlRestart",
                        "pStyle",
                        "isLgl",
                        "suff",
                        "lvlText",
                        "lvlPicBulletId",
                        "legacy",
                        "lvlJc",
                        "pPr",
                        "rPr",
                    ],
                    &[],
                );
                for required in ["start", "numFmt", "lvlText"] {
                    assert!(word_children(lvl, required).next().is_some(), "{required}");
                }
            }
            definitions.insert(attr(node, "abstractNumId"), levels);
        }
        for node in word_children(root, "num") {
            sequence(node, &["abstractNumId", "lvlOverride"], &["lvlOverride"]);
            let id = attr(word_children(node, "abstractNumId").next().unwrap(), "val");
            assert!(abstract_ids.contains(id));
            numbering_levels.insert(attr(node, "numId"), &definitions[id]);
        }
        validate_numbering(body, &numbering_levels);
    } else {
        assert_eq!(word_children_in(body, "numPr").count(), 0);
    }

    for (kind, part) in [("footnote", &footnotes), ("endnote", &endnotes)] {
        let name = format!("{kind}Reference");
        let note_references = word_children_in(body, &name)
            .map(|node| attr(node, "id"))
            .collect::<BTreeSet<_>>();
        let Some(notes) = part else {
            assert!(note_references.is_empty());
            continue;
        };
        let root = notes.root_element();
        assert!(root.has_tag_name((WORD, format!("{kind}s").as_str())));
        unique_ids(word_children(root, kind), "id");
        assert_eq!(
            note_references,
            word_children(root, kind)
                .filter(|n| n.attribute((WORD, "type")).is_none_or(|ty| ty == "normal"))
                .map(|node| attr(node, "id"))
                .collect()
        );
    }
    let sections: Vec<_> = body
        .descendants()
        .filter(|node| node.has_tag_name((WORD, "sectPr")))
        .collect();
    for &section in &sections {
        for name in ["headerReference", "footerReference"] {
            let mut kinds = BTreeSet::new();
            for node in word_children(section, name) {
                let kind = attr(node, "type");
                assert!(["default", "even", "first"].contains(&kind), "{kind}");
                assert!(kinds.insert(kind), "{name} {kind}");
                reference(
                    node,
                    "word/_rels/document.xml.rels",
                    &relationships,
                    "id",
                    name.strip_suffix("Reference").unwrap(),
                );
            }
        }
        let order = [
            "footnotePr",
            "endnotePr",
            "type",
            "pgSz",
            "pgMar",
            "lnNumType",
            "pgNumType",
            "cols",
            "vAlign",
            "titlePg",
        ];
        let rest = section
            .children()
            .map(|node| node.tag_name().name())
            .skip_while(|name| name.ends_with("Reference"));
        let places: Vec<_> = rest
            .map(|name| order.iter().position(|other| *other == name).expect(name))
            .collect();
        assert!(places.is_sorted_by(|one, next| one < next), "{places:?}");
        assert!(places.contains(&3) && places.contains(&4));
    }
    let running: Vec<_> = parts
        .keys()
        .filter_map(|path| {
            let name = path.strip_prefix("word/")?;
            let root = match name.get(..6)? {
                "header" => "hdr",
                "footer" => "ftr",
                _ => return None,
            };
            let part = xml(path);
            assert!(part.root_element().has_tag_name((WORD, root)));
            assert!(word_children(part.root_element(), "p").next().is_some());
            Some((part, format!("word/_rels/{name}.rels")))
        })
        .collect();
    for (doc, path) in [
        (&main, Some("word/_rels/document.xml.rels")),
        (&styles, None),
    ]
    .into_iter()
    .chain(
        footnotes
            .as_ref()
            .map(|doc| (doc, Some("word/_rels/footnotes.xml.rels")))
            .into_iter()
            .chain(
                endnotes
                    .as_ref()
                    .map(|doc| (doc, Some("word/_rels/endnotes.xml.rels"))),
            ),
    )
    .chain(numbering.as_ref().map(|doc| (doc, None)))
    .chain(running.iter().map(|(doc, path)| (doc, Some(path.as_str()))))
    {
        for node in doc.descendants().filter(Node::is_element) {
            if node.tag_name().namespace() == Some(WORD) {
                match node.tag_name().name() {
                    "pPr" => sequence(
                        node,
                        &[
                            "pStyle",
                            "keepNext",
                            "keepLines",
                            "pageBreakBefore",
                            "widowControl",
                            "numPr",
                            "pBdr",
                            "shd",
                            "tabs",
                            "suppressAutoHyphens",
                            "bidi",
                            "spacing",
                            "ind",
                            "jc",
                            "outlineLvl",
                            "rPr",
                            "sectPr",
                        ],
                        &[],
                    ),
                    "rPr" => sequence(
                        node,
                        &[
                            "rStyle",
                            "rFonts",
                            "b",
                            "bCs",
                            "i",
                            "iCs",
                            "smallCaps",
                            "strike",
                            "noProof",
                            "color",
                            "sz",
                            "szCs",
                            "highlight",
                            "u",
                            "shd",
                            "vertAlign",
                            "rtl",
                            "lang",
                        ],
                        &[],
                    ),
                    "trPr" => sequence(
                        node,
                        &["gridAfter", "cantSplit", "trHeight", "tblHeader"],
                        &[],
                    ),
                    "pStyle" | "rStyle" | "basedOn" | "next" => {
                        assert!(style_ids.contains(attr(node, "val")))
                    }
                    "hyperlink" => {
                        if let Some(anchor) = node.attribute((WORD, "anchor")) {
                            assert!(names.contains(anchor), "{anchor}");
                        } else {
                            reference(node, path.unwrap(), &relationships, "id", "hyperlink");
                        }
                    }
                    _ => {}
                }
            } else if node.has_tag_name((DRAWING, "blip")) {
                reference(node, path.unwrap(), &relationships, "embed", "image");
            }
        }
    }
}

fn validate_numbering(body: Node<'_, '_>, levels: &BTreeMap<&str, &BTreeSet<&str>>) {
    for node in word_children_in(body, "numPr") {
        sequence(node, &["ilvl", "numId"], &[]);
        let level = attr(word_children(node, "ilvl").next().unwrap(), "val");
        let id = attr(word_children(node, "numId").next().unwrap(), "val");
        assert!(
            levels[id].contains(level),
            "missing level {level} in list {id}"
        );
    }
}

fn reference(
    node: Node<'_, '_>,
    path: &str,
    relationships: &BTreeMap<&str, BTreeMap<String, String>>,
    attribute: &str,
    kind: &str,
) {
    let id = node.attribute((OFFICE_REL, attribute)).unwrap();
    assert_eq!(relationships[path][id], format!("{OFFICE_REL}/{kind}"));
}

fn attr<'a>(node: Node<'a, '_>, name: &str) -> &'a str {
    node.attribute((WORD, name)).unwrap()
}

fn word_children<'a, 'input: 'a>(
    node: Node<'a, 'input>,
    name: &'a str,
) -> impl Iterator<Item = Node<'a, 'input>> + 'a {
    node.children()
        .filter(move |n| n.has_tag_name((WORD, name)))
}

fn word_children_in<'a, 'input: 'a>(
    node: Node<'a, 'input>,
    name: &'a str,
) -> impl Iterator<Item = Node<'a, 'input>> + 'a {
    node.descendants()
        .filter(move |n| n.has_tag_name((WORD, name)))
}

fn unique_ids<'a, 'input: 'a>(
    nodes: impl Iterator<Item = Node<'a, 'input>>,
    attribute: &str,
) -> BTreeSet<&'a str> {
    let mut ids = BTreeSet::new();
    for node in nodes {
        let id = attr(node, attribute);
        assert!(
            ids.insert(id),
            "duplicate {attribute} {id} on {}",
            node.tag_name().name()
        );
    }
    ids
}

fn sequence(node: Node<'_, '_>, order: &[&str], repeatable: &[&str]) {
    let mut previous = None;
    for child in node.children().filter(Node::is_element) {
        let name = child.tag_name().name();
        assert_eq!(child.tag_name().namespace(), Some(WORD));
        let index = order
            .iter()
            .position(|&candidate| candidate == name)
            .unwrap_or_else(|| panic!("unexpected child {name} in {}", node.tag_name().name()));
        if let Some(previous) = previous {
            assert!(
                previous < index || (previous == index && repeatable.contains(&name)),
                "{}: {name} follows {}",
                node.tag_name().name(),
                order[previous]
            );
        }
        previous = Some(index);
    }
}
