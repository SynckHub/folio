//! Going to a section, to a name or to cells that one writes.
use gpui_kit::SharedString;
use sheet_core::{Id, Kind};
use sheet_format::{Area, Cells};
use shell::quick_pick::PickItem;

use super::BookView;
use crate::l10n::tr;

/// Some cells of a section.
pub type Place = (Id, Cells);

/// What is needed to understand the cells that someone writes, such as `B2`,
/// `Sellers!B2:C4` or `Sellers B2`.
pub struct Places {
    here: Option<Id>,
    /// Each section by its name, with its rows and columns. One can go past those
    /// of a grid.
    sections: Vec<(String, Id, (u32, u32), bool)>,
}

impl Places {
    /// What to choose for the cells that someone writes.
    pub fn written(&self, text: &str) -> Option<PickItem<Place>> {
        Some(PickItem {
            id: "written".into(),
            label: text.trim().to_owned().into(),
            hint: Some(tr("go-to-cells")),
            words: SharedString::default(),
            value: self.find(text)?,
        })
    }

    fn find(&self, text: &str) -> Option<Place> {
        let text = text.trim();
        let (section, area) = match text.rsplit_once(['!', ' ']) {
            Some((name, area)) => {
                let name = name.trim().trim_matches('\'').to_lowercase();
                let there = self.sections.iter().find(|(of, ..)| *of == name)?;
                (there, area)
            }
            None => {
                let there = self
                    .sections
                    .iter()
                    .find(|(_, id, ..)| Some(*id) == self.here);
                (there?, text)
            }
        };
        let (_, id, (rows, columns), is_grid) = section;
        let cells = match Area::parse(&area.to_uppercase())? {
            Area::Cells(cells) if *is_grid => cells,
            area => area.within(*rows, *columns)?,
        };
        Some((*id, cells))
    }
}

impl BookView {
    /// The sections and the names of the book, and what finds the cells that one
    /// writes. `go_to` goes to what is chosen.
    pub fn places_to_go(&self) -> (Vec<PickItem<Place>>, Places) {
        let doc = self.book.doc();
        let mut items: Vec<PickItem<Place>> = Vec::new();
        let mut names = Vec::new();
        let mut sections = Vec::new();
        for tab in &doc.tabs {
            for section in tab.sections() {
                let kind = match section.kind {
                    Kind::Text(_) => tr("text"),
                    Kind::Grid(_) => tr("kind-grid"),
                    Kind::Table(_) => tr("kind-table"),
                    Kind::Report(_) => tr("kind-report"),
                    Kind::Charts(_) => tr("chart"),
                    Kind::Buttons(_) => tr("filter-buttons"),
                };
                let hint = if doc.tabs.len() > 1 {
                    format!("{kind} · {}", tab.name).into()
                } else {
                    kind
                };
                let item = |label: &str, hint: SharedString, cells| PickItem {
                    id: SharedString::from(format!("{} {label}", section.name)).into(),
                    label: label.to_owned().into(),
                    hint: Some(hint),
                    words: section.name.clone().into(),
                    value: (section.id, cells),
                };
                items.push(item(&section.name, hint, Cells::cell(1, 1)));
                for (name, of) in self.book.names(section.id) {
                    if let Some((_, cells)) = self.name_cells(section.id, &name) {
                        let hint = format!("{} {of}", section.name).into();
                        names.push(item(&name, hint, cells));
                    }
                }
                let is_grid = section.grid().is_some();
                let name = section.name.to_lowercase();
                sections.push((name, section.id, section.size(), is_grid));
            }
        }
        items.append(&mut names);
        let here = self.active().map(|(id, ..)| id);
        (items, Places { here, sections })
    }
}

#[cfg(test)]
mod tests {
    use super::Places;

    #[test]
    fn cells_are_understood_as_people_write_them() {
        let places = Places {
            here: Some(1),
            sections: vec![
                ("terms".into(), 1, (10, 4), true),
                ("open by client".into(), 2, (8, 3), false),
            ],
        };
        let found = |text: &str| {
            let (id, cells) = places.find(text)?;
            Some((id, cells.to_string()))
        };
        assert_eq!(found(" b2 "), Some((1, "B2".into())));
        assert_eq!(found("Terms!B2:C4"), Some((1, "B2:C4".into())));
        assert_eq!(found("open by client a1"), Some((2, "A1".into())));
        assert_eq!(found("'Open by client'!B:B"), Some((2, "B1:B8".into())));
        assert_eq!(found("Nothing!B2"), None);
        assert_eq!(found("terms"), None);
        // A grid goes on past its end.
        assert_eq!(found("Z99"), Some((1, "Z99".into())));
        assert_eq!(found("Open by client!Z99"), None);
    }
}
