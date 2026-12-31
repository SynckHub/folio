//! The sheets that a new one can start from.
use std::rc::Rc;

use sheet_format::{Package, TabFile};
use shell::{icons::regular, templates::Template};

use crate::l10n::tr;

/// The key of the name and of the description of each, and its text.
const TEMPLATES: &[(&str, &str, &str)] = &[
    (
        "template-three-statements",
        "about-three-statements",
        include_str!("../templates/three-statements.fsheet"),
    ),
    (
        "template-contract-review",
        "about-contract-review",
        include_str!("../templates/contract-review.fsheet"),
    ),
    (
        "template-buyout",
        "about-buyout",
        include_str!("../templates/buyout.fsheet"),
    ),
    (
        "template-dcf",
        "about-dcf",
        include_str!("../templates/dcf.fsheet"),
    ),
    (
        "template-merger",
        "about-merger",
        include_str!("../templates/merger.fsheet"),
    ),
    (
        "template-solar-farm",
        "about-solar-farm",
        include_str!("../templates/solar-farm.fsheet"),
    ),
    (
        "template-loan",
        "about-loan",
        include_str!("../templates/loan.fsheet"),
    ),
    (
        "template-budget",
        "about-budget",
        include_str!("../templates/budget.fsheet"),
    ),
    (
        "template-completion-statement",
        "about-completion-statement",
        include_str!("../templates/completion-statement.fsheet"),
    ),
];

/// Each with its sheet.
pub fn templates() -> Vec<Template<Rc<TabFile>>> {
    let rows = TEMPLATES.iter().map(|&(name, about, text)| Template {
        name: tr(name),
        description: Some(tr(about)),
        glyph: regular::DOCUMENT_TABLE,
        value: Rc::new(TabFile {
            file: Package::file_for(&tr(name), &[]),
            name: tr(name).to_string(),
            text: text.into(),
            ..TabFile::default()
        }),
    });
    rows.collect()
}
