use std::{collections::BTreeMap, io, path::Path};

use folio_format::{Evaluation, Fields, FormulaResult};
use folio_package::{Folio, FolioDocument, PartKind, Place};

use crate::document_view::DiskStamp;

pub(super) struct Contents {
    /// The documents and the sheets, in the order of the folio.
    pub parts: Vec<FolioDocument>,
    pub documents: Vec<FolioDocument>,
    pub fields: Vec<FieldsFile>,
    pub assets: BTreeMap<String, u64>,
    /// Where the files of fields, the assets and the properties are.
    pub places: Vec<Place>,
}

/// A file of fields.
pub(super) struct FieldsFile {
    pub name: String,
    /// How many of its fields have no value.
    pub unfilled: usize,
}

pub(super) fn fields_files(fields: &Fields) -> Vec<FieldsFile> {
    let mut evaluation = Evaluation::new(fields);
    let mut files: Vec<_> = (fields.files())
        .map(|name| FieldsFile {
            name: name.to_owned(),
            unfilled: 0,
        })
        .collect();
    for (key, _) in fields.iter() {
        if evaluation.field(key) == FormulaResult::Unfilled
            && let Some((name, _)) = key.split_once('.')
            && let Some(file) = files.iter_mut().find(|file| file.name == name)
        {
            file.unfilled += 1;
        }
    }
    files
}

impl Contents {
    pub fn load(root: &Path) -> io::Result<Self> {
        Folio::open(root).map(|folio| Self::from_folio(&folio))
    }

    pub fn from_folio(folio: &Folio) -> Self {
        let parts = folio.parts().iter();
        Self {
            parts: parts
                .filter(|part| part.kind() != PartKind::Other)
                .cloned()
                .collect(),
            documents: folio.documents().to_vec(),
            fields: fields_files(folio.fields().unwrap()),
            assets: folio
                .assets()
                .map(|(name, size)| (name.to_owned(), size))
                .collect(),
            places: folio.places().unwrap_or_default(),
        }
    }
}

pub(super) type Stamp = DiskStamp;

#[cfg(test)]
mod tests {
    use super::Contents;
    use crate::documents::Location;
    use folio_format::Resources;
    use folio_package::Folio;

    #[test]
    fn explorer_contents_use_list_order_names_and_assets() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("Draft.folio");
        let mut folio = Folio::create(&root, "Agreement").unwrap();
        let mut second = folio_package::FolioDocument::new("schedule.fdoc".into()).unwrap();
        second.rename("Schedule").unwrap();
        let entries = [second, folio.documents()[0].clone()];
        folio
            .write_documents(&entries, &[("schedule.fdoc", b"Schedule")], None)
            .unwrap();
        folio.add_asset("assets/data.csv", b"asset").unwrap();

        let contents = Contents::load(&root).unwrap();
        assert_eq!(contents.documents, entries);
        assert_eq!(contents.assets["assets/data.csv"], 5);
    }

    #[test]
    fn part_locations_read_and_save_with_package_resources() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Matter.folio");
        let mut package = Folio::create(&root, "Agreement\n").unwrap();
        package.add_asset("assets/test.png", b"asset").unwrap();
        let mut list = package.documents().to_vec();
        list.push(folio_package::FolioDocument::new("schedule.fdoc".into()).unwrap());
        package
            .write_documents(&list, &[("schedule.fdoc", b"Original\n")], None)
            .unwrap();
        let location = Location::folio_document(root.clone(), "schedule.fdoc");
        let (bytes, resources, stamp) = location.load().unwrap();
        assert_eq!(bytes, b"Original\n");
        assert_eq!(resources.asset("assets/test.png").unwrap(), b"asset");
        location
            .write(
                Some(b"Edited\n"),
                None,
                None,
                None,
                Some(stamp),
                publish::Publisher::default(),
            )
            .unwrap();
        let package = Folio::open(&root).unwrap();
        assert_eq!(package.document_text("schedule.fdoc").unwrap(), "Edited\n");
        assert_eq!(package.main_text().unwrap(), "Agreement\n");
        assert_eq!(package.asset("assets/test.png").unwrap(), b"asset");
    }
}
