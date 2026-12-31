use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use fluent_bundle::FluentArgs;
use gpui_kit::{Context, IntoElement, SharedString, Window};
use serde::{Deserialize, Serialize};
use shell::recovery::{DraftRow, Drafts, RecoveryPrompt, RecoveryWorkspace};

pub(crate) use shell::recovery::{hash, remove};

use crate::{
    documents::{Location, StagedFolio, path_name},
    l10n::{tr, tr_args},
    palette::Palette,
    workspace::{Overlay, Workspace},
};

#[derive(Serialize, Deserialize)]
pub(crate) struct Draft {
    pub location: Option<Location>,
    pub saved_hash: String,
    time: u64,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// The files of the folio with its settings and fields.
    pub fields: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_fields_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comments: Option<Vec<folio_package::CommentThread>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_comments_hash: Option<String>,
    /// The sheets of the folio. The draft is of them and of no document then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheets: Option<Vec<crate::books::SheetDraft>>,
    /// The name of what it is a draft of, for the list.
    #[serde(skip)]
    title: SharedString,
    /// The folio that it is in.
    #[serde(skip)]
    folio: Option<SharedString>,
}

impl Draft {
    pub fn new(location: Option<Location>, saved: &[u8], source: Vec<u8>) -> Self {
        Self {
            location,
            saved_hash: hash(saved),
            time: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            source: String::from_utf8(source).expect("editor emits UTF-8"),
            fields: None,
            saved_fields_hash: None,
            comments: None,
            saved_comments_hash: None,
            sheets: None,
            title: SharedString::default(),
            folio: None,
        }
    }

    fn name(&mut self, folio: Option<&folio_package::Folio>) {
        let Some(location) = &self.location else {
            self.title = tr("untitled");
            return;
        };
        let Some(root) = location.package_path() else {
            self.title = path_name(location.path());
            return;
        };
        let name = root.file_stem().unwrap_or(root.as_os_str());
        let name: SharedString = name.to_string_lossy().into_owned().into();
        self.title = if let Some(sheets) = &self.sheets {
            let names: Vec<_> = sheets.iter().map(|sheet| sheet.name()).collect();
            names.join(", ").into()
        } else if let Some(file) = location.document_file() {
            let parts = folio.into_iter();
            let parts: Vec<_> = parts
                .flat_map(|folio| folio.documents().iter().chain(folio.parts()))
                .collect();
            match parts.iter().find(|part| part.file() == file) {
                Some(_) if parts.len() == 1 => name.clone(),
                Some(part) => part.name().to_owned().into(),
                None => file.into(),
            }
        } else {
            name.clone()
        };
        self.folio = Some(name).filter(|name| *name != self.title);
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        publish::create_directories(path.parent().unwrap())?;
        folio_package::write_file(path, &serde_json::to_vec(self)?)
    }

    pub(crate) fn replace(&self, record: &Path, previous: &Path) -> io::Result<()> {
        self.write(record)?;
        if previous != record {
            remove(previous)?;
        }
        Ok(())
    }
}

pub(crate) fn load(directory: &Path) -> io::Result<Drafts<Draft>> {
    let mut drafts = shell::recovery::load(
        directory,
        StagedFolio::is_stage_directory,
        |draft: &Draft| draft.time,
    )?;
    let mut folios = std::collections::HashMap::new();
    for (_, draft) in &mut drafts.records {
        let root = draft.location.as_ref().and_then(Location::package_path);
        let folio = root.map(ToOwned::to_owned).and_then(|root| {
            let open = |root: &PathBuf| folio_package::Folio::open(root).ok();
            folios.entry(root).or_insert_with_key(open).as_ref()
        });
        draft.name(folio);
    }
    Ok(drafts)
}

pub(crate) fn publish_notice(
    target: &Path,
    conflict: Option<&Path>,
    cleanup_error: Option<io::Error>,
) -> Option<SharedString> {
    let conflict = conflict.map(|copy| {
        let mut args = FluentArgs::new();
        args.set("path", target.display().to_string());
        args.set("copy", copy.display().to_string());
        tr_args("disk-conflicted-copy", &args)
    });
    let error = cleanup_error.map(|error| {
        crate::diagnostics::file_error(target, crate::diagnostics::file_diagnostic(&error).render())
    });
    match (conflict, error) {
        (Some(conflict), Some(error)) => Some(format!("{conflict} {error}").into()),
        (notice, error) => notice.or(error),
    }
}

/// Import the complete staged archive so all members, fields and assets survive.
/// The journal name gives retries the same recovery record and package path.
fn import_publish(
    directory: &Path,
    journal: &Path,
    target: &Path,
    bytes: Vec<u8>,
) -> io::Result<()> {
    let name = journal.file_stem().ok_or(io::ErrorKind::InvalidData)?;
    if target.starts_with(directory) && target.extension().is_some_and(|ext| ext == "json") {
        serde_json::from_slice::<Draft>(&bytes)?;
        let record = target.parent().unwrap().join(name).with_extension("json");
        return folio_package::write_file(&record, &bytes);
    }
    let location = Location::destination(target.to_owned())?;
    if location.package_path().is_some() {
        let archive = folio_package::FolioArchive::from_bytes(&bytes)?;
        let mut texts = archive.documents().iter().chain(archive.parts());
        let first = texts.find(|part| part.kind() != folio_package::PartKind::Sheet);
        let source = first.map_or(Ok(&[][..]), |part| archive.document_bytes(part.file()))?;
        std::str::from_utf8(source).map_err(io::Error::other)?;
        let stage = directory.join(format!("untitled-{}", name.to_string_lossy()));
        publish::create_directories(&stage)?;
        let path = stage.join(target.file_name().unwrap());
        folio_package::write_file(&path, &bytes)?;
        Draft::new(Some(Location::Folio(path)), source, source.to_vec())
            .write(&stage.join("published.json"))
    } else {
        std::str::from_utf8(&bytes).map_err(io::Error::other)?;
        Draft::new(Some(location), &[], bytes).write(&directory.join(name).with_extension("json"))
    }
}

pub(crate) fn publish_directory(recovery: &Path) -> PathBuf {
    recovery.with_file_name("Publishing")
}

pub(crate) fn restore_publishes(directory: &Path) -> Vec<SharedString> {
    let notices = std::cell::RefCell::new(Vec::new());
    let restore = |journal: &Path| {
        publish::Publisher::recover(
            journal,
            |record, target, _, bytes| import_publish(directory, record, target, bytes),
            |target, copy| {
                notices
                    .borrow_mut()
                    .extend(publish_notice(target, Some(copy), None))
            },
            |path, error| {
                notices
                    .borrow_mut()
                    .extend(publish_notice(path, None, Some(error)))
            },
        );
    };
    restore(&publish_directory(directory));
    // Recovery records publish beside their destination, including records in
    // first-save staging directories.
    restore(directory);
    if let Ok(entries) = fs::read_dir(directory) {
        for entry in entries.flatten() {
            if StagedFolio::is_stage_directory(&entry.path()) {
                restore(&entry.path());
            }
        }
    }
    notices.into_inner()
}

impl RecoveryWorkspace for Workspace {
    fn dismiss_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_overlay(window, cx);
    }

    fn drafts(&self) -> usize {
        match &self.overlay {
            Some(Overlay::Recovery(drafts)) => drafts.len(),
            _ => 0,
        }
    }

    fn resolve_draft(
        &mut self,
        index: usize,
        restore: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.resolve_draft(index, restore, window, cx);
    }
}

pub(crate) fn prompt(
    drafts: &[(PathBuf, Draft)],
    workspace: &Workspace,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    RecoveryPrompt {
        drafts: drafts
            .iter()
            .map(|(_, draft)| DraftRow {
                title: draft.title.clone(),
                file: draft.folio.clone(),
                kept: Duration::from_secs(draft.time),
            })
            .collect(),
        first: &workspace.recovery_restore_focus,
        overlay: &workspace.overlay_focus,
        scroll: &workspace.recovery_scroll,
    }
    .render(p, cx)
}
