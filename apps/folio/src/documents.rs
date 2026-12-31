use folio_format::{Cover, Document, Fields, Lists, OwnPages, Records, Resources, parse};
use folio_package::{
    ChangeAuthors, CommentThread, Container, FileStamp, Folio, FolioDocument, PartKind, Publication,
};
use folio_print::FolioPart;
use gpui_kit::SharedString;
use publish::Publisher;
use serde::{Deserialize, Serialize};
use sheet_links::windows::{Windows, WithSheets};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
};

pub(crate) use crate::document_view::DocumentView;

pub(crate) const MAIN: &str = "text.fdoc";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Mode {
    #[default]
    RichText,
    PlainText,
    /// The printed pages alone.
    Output,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) enum Location {
    File(PathBuf),
    Folio(PathBuf),
    FolioDocument {
        package: PathBuf,
        file: String,
    },
    /// A folio with only sheets: its fields and its settings, and no text.
    Contents(PathBuf),
}

impl Location {
    pub(crate) fn from_path(path: PathBuf) -> Option<Self> {
        if path.is_file() && is_package(&path) {
            Some(Self::Folio(path))
        } else if path.is_file() && is_plain(&path) {
            Some(Self::File(path))
        } else {
            None
        }
    }

    pub(crate) fn folio_document(root: PathBuf, file: &str) -> Self {
        if file == MAIN {
            Self::Folio(root)
        } else {
            Self::FolioDocument {
                package: root,
                file: file.to_owned(),
            }
        }
    }

    pub(crate) fn document_file(&self) -> Option<String> {
        match self {
            Self::Folio(_) => Some(MAIN.to_owned()),
            Self::FolioDocument { file, .. } => Some(file.clone()),
            Self::File(_) | Self::Contents(_) => None,
        }
    }

    pub(crate) fn path(&self) -> &Path {
        match self {
            Self::File(path)
            | Self::Folio(path)
            | Self::Contents(path)
            | Self::FolioDocument { package: path, .. } => path,
        }
    }

    pub(crate) fn package_path(&self) -> Option<&Path> {
        match self {
            Self::Folio(path)
            | Self::Contents(path)
            | Self::FolioDocument { package: path, .. } => Some(path),
            Self::File(_) => None,
        }
    }

    pub(crate) fn destination(path: PathBuf) -> io::Result<Self> {
        if is_package(&path) {
            Ok(Self::Folio(path))
        } else if is_plain(&path) {
            Ok(Self::File(path))
        } else {
            Err(io::Error::other(
                crate::l10n::tr("unsupported-path").to_string(),
            ))
        }
    }

    pub(crate) fn load(&self) -> io::Result<(Vec<u8>, DocumentResources, FileStamp)> {
        if let Self::Contents(path) = self {
            let package = Folio::open(path)?;
            let stamp = package.file_stamp();
            return Ok((Vec::new(), DocumentResources::of(package), stamp));
        }
        let Some(file) = self.document_file() else {
            let (bytes, stamp) = publish::read_version(self.path())?;
            std::str::from_utf8(&bytes).map_err(folio_package::PackageError::InvalidText)?;
            return Ok((bytes, DocumentResources::Empty, stamp));
        };
        let package = Folio::open(self.path())?;
        let bytes = package.document_text(&file)?.into_bytes();
        let stamp = package.file_stamp();
        Ok((bytes, DocumentResources::of(package), stamp))
    }

    pub(crate) fn write(
        &self,
        bytes: Option<&[u8]>,
        fields: Option<&Fields>,
        threads: Option<&[CommentThread]>,
        authors: Option<&ChangeAuthors>,
        expected: Option<FileStamp>,
        publisher: Publisher<'_>,
    ) -> io::Result<Option<Publication>> {
        let Some(root) = self.package_path() else {
            return bytes
                .map(|bytes| {
                    folio_package::publish_file_checked(self.path(), bytes, expected, publisher)
                })
                .transpose();
        };
        if FileStamp::read(root)? != expected {
            return Err(folio_package::PackageError::ChangedOnDisk.into());
        }
        match Folio::open(root) {
            Ok(mut package) if Some(package.file_stamp()) == expected => {
                let documents = package.documents().to_vec();
                let parts = package.parts().to_vec();
                let file = self.document_file();
                let texts = file.as_deref().zip(bytes);
                let comments = with_id(&parts, file.as_deref(), threads)?;
                let authors = with_id(&parts, file.as_deref(), authors)?;
                package.publish_documents(
                    &documents,
                    texts.as_slice(),
                    fields,
                    comments.as_slice(),
                    authors.as_slice(),
                    publisher,
                )
            }
            Ok(_) => Err(folio_package::PackageError::ChangedOnDisk.into()),
            Err(error)
                if matches!(self, Self::Folio(_))
                    && expected.is_none()
                    && error.kind() == io::ErrorKind::NotFound
                    && let (Some(bytes), Some(fields)) = (bytes, fields) =>
            {
                let text = std::str::from_utf8(bytes).map_err(io::Error::other)?;
                let package = Folio::create_published(
                    root,
                    &default_document_name(1),
                    text,
                    fields,
                    &[],
                    threads.unwrap_or_default(),
                    publisher,
                )?;
                Ok(Some(Publication {
                    stamp: package.file_stamp(),
                    conflict: None,
                    cleanup_error: None,
                }))
            }
            Err(error) => Err(error),
        }
    }

    pub(crate) fn write_copy(
        &self,
        original: Option<&Self>,
        bytes: &[u8],
        fields: Option<&Fields>,
        threads: Option<&[CommentThread]>,
        authors: Option<&ChangeAuthors>,
        publisher: Publisher<'_>,
    ) -> io::Result<Publication> {
        let Self::Folio(path) = self else {
            return folio_package::publish_file_checked(
                self.path(),
                bytes,
                FileStamp::read(self.path())?,
                publisher,
            );
        };
        let fields = fields.expect("package field values");
        if let Some(original) = original
            && let Some(root) = original.package_path()
            && root.try_exists()?
        {
            let package = Folio::open(root)?;
            let file = original.document_file();
            let comments = with_id(package.parts(), file.as_deref(), threads)?;
            let authors = with_id(package.parts(), file.as_deref(), authors)?;
            return package.publish_copy(
                path,
                package.documents(),
                file.as_deref().map(|file| (file, bytes)).as_slice(),
                Some(fields),
                comments.as_slice(),
                authors.as_slice(),
                publisher,
            );
        }
        let text = std::str::from_utf8(bytes).map_err(io::Error::other)?;
        Folio::create_published(
            path,
            &default_document_name(1),
            text,
            fields,
            &[],
            threads.unwrap_or_default(),
            publisher,
        )
        .map(|folio| Publication {
            stamp: folio.file_stamp(),
            conflict: None,
            cleanup_error: None,
        })
    }
}

/// What is kept beside a document, with the identifier by which it is kept.
pub(crate) fn with_id<'a, T: ?Sized>(
    documents: &'a [folio_package::FolioDocument],
    file: Option<&str>,
    kept: Option<&'a T>,
) -> io::Result<Option<(&'a str, &'a T)>> {
    let of = file.zip(kept);
    of.map(|(file, kept)| {
        let id = documents
            .iter()
            .find(|entry| entry.file() == file)
            .ok_or_else(|| folio_package::PackageError::MissingFile(file.into()))?
            .id();
        Ok((id, kept))
    })
    .transpose()
}

pub(crate) use shell::workspace::path_name;

pub(crate) fn path_stem(path: &Path) -> SharedString {
    path.file_stem()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
        .into()
}

fn extension(path: &Path) -> &str {
    path.extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
}

pub(crate) fn is_package(path: &Path) -> bool {
    extension(path).eq_ignore_ascii_case("folio")
}

/// A document outside a folio.
pub(crate) fn is_document_file(path: &Path) -> bool {
    extension(path).eq_ignore_ascii_case("fdoc")
}

/// A presentation, in a folio or outside.
pub(crate) fn is_slides(file: &str) -> bool {
    extension(Path::new(file)).eq_ignore_ascii_case("fslides")
}

fn is_plain(path: &Path) -> bool {
    ["md", "txt"]
        .iter()
        .any(|ext| extension(path).eq_ignore_ascii_case(ext))
}

pub(crate) use shell::explorer::FileEntry;

pub(crate) struct FolioFiles;

impl shell::explorer::FileFilter for FolioFiles {
    fn accepts(path: &Path) -> bool {
        is_plain(path) || is_package(path) || crate::file_commands::is_import(path)
    }

    fn recent(path: &Path) -> bool {
        is_package(path)
    }

    fn recent_name(path: &Path) -> SharedString {
        if is_package(path) {
            path_stem(path)
        } else {
            path_name(path)
        }
    }
}

pub(crate) type FileTree = shell::explorer::FileTree<FolioFiles>;

pub(crate) fn index_documents(
    root: Option<PathBuf>,
    recent: Vec<PathBuf>,
    cancelled: impl Fn() -> bool,
) -> Vec<PathBuf> {
    let mut documents: Vec<_> = recent
        .into_iter()
        .filter(|path| Location::from_path(path.clone()).is_some())
        .collect();
    let mut seen: std::collections::HashSet<_> = documents.iter().cloned().collect();
    let mut pending = Vec::from_iter(root);
    while let Some(folder) = pending.pop() {
        if cancelled() {
            break;
        }
        if let Ok(children) = shell::explorer::entries::<FolioFiles>(&folder) {
            for entry in children {
                if entry.folder {
                    pending.push(entry.path);
                } else if !crate::file_commands::is_import(&entry.path)
                    && seen.insert(entry.path.clone())
                {
                    documents.push(entry.path);
                }
            }
        }
    }
    documents
}

pub(crate) struct StagedFolio {
    path: PathBuf,
    number: usize,
    /// The name that somebody gave it.
    named: Mutex<Option<String>>,
    /// The file that it was made of.
    source: Option<PathBuf>,
    /// The hash of the folio as it was made of that file.
    opened: Option<u64>,
}

/// Of a file that was opened, whose name it has.
const FILE_STAGE_PREFIX: &str = "file-";
const TEMPLATE_STAGE_PREFIX: &str = "template-";
const UNTITLED_STAGE_PREFIX: &str = "untitled-";
/// Beside the folio, for after a crash: the path of the file that it was made of.
const SOURCE: &str = "source";
/// Beside it too: the name that somebody gave it.
const NAME: &str = "name";
/// Beside one that is open again when the app has started again. Nobody has changed it.
const KEPT: &str = "kept";

fn regional_fields() -> Fields {
    let mut fields = Fields::default();
    fields
        .set("paper", crate::paper::regional())
        .expect("a valid field name");
    if let Some(language) = crate::language::only_one() {
        fields
            .set("language", &language)
            .expect("a valid field name");
    }
    fields
}

impl StagedFolio {
    pub(crate) fn new(recovery: &Path) -> io::Result<(Self, Folio)> {
        let name = crate::l10n::tr("untitled-filename");
        Self::stage_package(Path::new(&*name), recovery, UNTITLED_STAGE_PREFIX, |path| {
            let fields = regional_fields();
            Folio::create_named(path, &default_document_name(1), "", &fields, &[], &[])
        })
    }

    /// A new folio with a document, a sheet and a presentation, all of them empty.
    pub(crate) fn with_one_of_each(recovery: &Path) -> io::Result<Self> {
        let (stage, _) = Self::new(recovery)?;
        let mut package = sheet_format::Package::open(&stage.path)?;
        package.tabs = sheet_view::new_sheets();
        package.save(Publisher::default())?;
        let name = default_presentation_name(1);
        Folio::open(&stage.path)?.add_slides(&name, slide_format::NEW.as_bytes())?;
        Ok(stage)
    }

    /// A new folio that holds a document from outside one.
    pub(crate) fn from_document(document: &Path, recovery: &Path) -> io::Result<Self> {
        let text = String::from_utf8(std::fs::read(document)?).map_err(io::Error::other)?;
        let name = path_stem(document);
        let folio = PathBuf::from(document.with_extension("folio").file_name().unwrap());
        Self::stage_package(&folio, recovery, FILE_STAGE_PREFIX, |path| {
            Folio::create_named(path, &name, &text, &regional_fields(), &[], &[])
        })
        .and_then(|(stage, _)| stage.made_of(document))
    }

    /// The documents of a Word file become a new folio.
    pub(crate) fn from_word(
        import: &folio_docx::Import,
        file: &Path,
        recovery: &Path,
    ) -> io::Result<Self> {
        use crate::l10n::{tr, tr_args};

        let label = match &import.earlier {
            Some(earlier) if !earlier.authors.is_empty() => {
                let mut args = fluent_bundle::FluentArgs::new();
                args.set("authors", earlier.authors.join(", "));
                tr_args("word-changes-by", &args)
            }
            _ => tr("word-changes"),
        };
        let (cover, contents) = (tr("cover-page"), tr("contents-page"));
        let names = folio_docx::DocumentNames {
            cover: &cover,
            contents: &contents,
            other: &|number| default_document_name(number).to_string(),
        };
        let folio = PathBuf::from(file.with_extension("folio").file_name().unwrap());
        Self::stage_package(&folio, recovery, FILE_STAGE_PREFIX, |path| {
            import.create(path, &names, &label)
        })
        .and_then(|(stage, _)| stage.made_of(file))
    }

    /// A new folio with sheets and no document. Those of a file outside a folio
    /// give it their name.
    /// `support` has the names of those that go to Support.
    pub(crate) fn with_sheets(
        tabs: Vec<sheet_format::TabFile>,
        support: &[String],
        pictures: Vec<(String, Arc<[u8]>)>,
        fields: &Fields,
        recovery: &Path,
        file: Option<&Path>,
    ) -> io::Result<Self> {
        let (name, prefix) = match file {
            Some(file) => (
                PathBuf::from(file.with_extension("folio").file_name().unwrap()),
                FILE_STAGE_PREFIX,
            ),
            None => (
                PathBuf::from(&*crate::l10n::tr("untitled-filename")),
                UNTITLED_STAGE_PREFIX,
            ),
        };
        Self::stage_package(&name, recovery, prefix, |path| {
            let mut package = sheet_format::Package::default();
            package.tabs = tabs;
            package.assets = pictures;
            package.add_fields(fields)?;
            package.save_as(path, false, Publisher::default())?;
            Folio::open(path)?.support_sheets(|part| support.iter().any(|name| name == part.name()))
        })
        .and_then(|(stage, _)| match file {
            // A template has only a name.
            Some(file) if file.is_absolute() => stage.made_of(file),
            _ => Ok(stage),
        })
    }

    /// A presentation outside a folio becomes a new folio.
    pub(crate) fn from_slides(file: &Path, recovery: &Path) -> io::Result<Self> {
        Self::with_slides(&std::fs::read(file)?, recovery, Some(file))
    }

    /// A new folio with a presentation and no document.
    pub(crate) fn with_slides(
        bytes: &[u8],
        recovery: &Path,
        file: Option<&Path>,
    ) -> io::Result<Self> {
        let (folio, name, prefix) = match file {
            Some(file) => (
                PathBuf::from(file.with_extension("folio").file_name().unwrap()),
                path_stem(file),
                FILE_STAGE_PREFIX,
            ),
            None => (
                PathBuf::from(&*crate::l10n::tr("untitled-filename")),
                default_presentation_name(1),
                UNTITLED_STAGE_PREFIX,
            ),
        };
        Self::stage_package(&folio, recovery, prefix, |path| {
            let mut entries = folio_package::Entries::default();
            Container::add_slides(&mut entries, &name, bytes)?;
            Container::write(path, &entries, None, Publisher::default())
        })
        .and_then(|(stage, _)| match file {
            Some(file) => stage.made_of(file),
            None => Ok(stage),
        })
    }

    /// The slides of a PowerPoint file become a new folio.
    pub(crate) fn from_powerpoint(
        import: &slide_powerpoint::Import,
        file: &Path,
        recovery: &Path,
    ) -> io::Result<Self> {
        let folio = PathBuf::from(file.with_extension("folio").file_name().unwrap());
        Self::stage_package(&folio, recovery, FILE_STAGE_PREFIX, |path| {
            let mut entries = folio_package::Entries::default();
            import.put_in(&mut entries, &path_stem(file))?;
            Container::write(path, &entries, None, Publisher::default())
        })
        .and_then(|(stage, _)| stage.made_of(file))
    }

    /// What can be read of a damaged folio becomes a new one.
    pub(crate) fn from_repair(
        repair: &folio_package::Repair,
        file: &Path,
        recovery: &Path,
    ) -> io::Result<Self> {
        let mut args = fluent_bundle::FluentArgs::new();
        args.set("name", path_stem(file).to_string());
        let name = crate::l10n::tr_args("repair-filename", &args);
        let folio = PathBuf::from(format!("{name}.folio"));
        Self::stage_package(&folio, recovery, FILE_STAGE_PREFIX, |path| {
            repair.write(path, Publisher::default())
        })
        .map(|(stage, _)| stage)
    }

    pub(crate) fn from_template(template: &Path, recovery: &Path) -> io::Result<Self> {
        let bytes = crate::file_commands::template_bytes(template)?;
        let name = template.file_name().unwrap();
        Self::stage_package(Path::new(name), recovery, TEMPLATE_STAGE_PREFIX, |path| {
            folio_package::write_file(path, bytes)
        })
        .and_then(|(mut stage, ())| {
            stage.opened = Some(hash_of(&stage.path)?);
            Ok(stage)
        })
    }

    pub(crate) fn from_version(bytes: &[u8], package: bool, recovery: &Path) -> io::Result<Self> {
        let name = crate::l10n::tr("untitled-filename");
        Self::stage_package(Path::new(&*name), recovery, TEMPLATE_STAGE_PREFIX, |path| {
            if package {
                folio_package::write_file(path, bytes)?;
            } else {
                let text = std::str::from_utf8(bytes).map_err(io::Error::other)?;
                Folio::create_named(
                    path,
                    &default_document_name(1),
                    text,
                    &Fields::default(),
                    &[],
                    &[],
                )?;
            }
            Ok(())
        })
        .map(|(stage, ())| stage)
    }

    fn stage_package<T>(
        name: &Path,
        recovery: &Path,
        prefix: &str,
        write: impl FnOnce(&Path) -> io::Result<T>,
    ) -> io::Result<(Self, T)> {
        publish::create_directories(recovery)?;
        let directory = tempfile::Builder::new()
            .prefix(prefix)
            .tempdir_in(recovery)?;
        publish::sync_directory(recovery)?;
        let path = directory.path().join(name);
        let package = write(&path)?;
        let _ = directory.keep();
        let stage = Self {
            path,
            number: 1,
            named: Mutex::new(None),
            source: None,
            opened: None,
        };
        Ok((stage, package))
    }

    fn made_of(mut self, file: &Path) -> io::Result<Self> {
        if let Some(file) = file.to_str() {
            fs::write(self.recovery_directory().join(SOURCE), file)?;
        }
        self.source = Some(file.to_owned());
        self.opened = Some(hash_of(&self.path)?);
        Ok(self)
    }

    pub(crate) fn from_recovery(path: PathBuf) -> Self {
        let source = path.with_file_name(SOURCE);
        let name = fs::read_to_string(path.with_file_name(NAME)).ok();
        let was_kept = fs::remove_file(path.with_file_name(KEPT)).is_ok();
        Self {
            number: 1,
            named: Mutex::new(name),
            source: fs::read_to_string(source).ok().map(PathBuf::from),
            opened: was_kept.then(|| hash_of(&path).ok()).flatten(),
            path,
        }
    }

    /// Whether it stays on the disk without drafts, for when the app has started again.
    pub(crate) fn keep(&self, is_kept: bool) -> io::Result<()> {
        let mark = self.recovery_directory().join(KEPT);
        match is_kept {
            true => fs::write(mark, ""),
            false => crate::recovery::remove(&mark),
        }
    }

    /// The folder of the file that it was made of, to save beside it. Not one
    /// where another program puts what it opens, such as what came with a mail:
    /// nobody finds it there again.
    pub(crate) fn source_folder(&self) -> Option<&Path> {
        let folder = self.source.as_deref()?.parent()?;
        (folder.is_dir() && !is_passing(folder, &passing_places())).then_some(folder)
    }

    /// Whether the file or the template that it was made of has all that is in
    /// it, so that nothing is lost without it.
    pub(crate) fn is_as_opened(&self) -> bool {
        self.source.as_deref().is_none_or(Path::is_file)
            && self.opened.is_some()
            && hash_of(&self.path).ok() == self.opened
    }

    pub(crate) fn path(&self) -> PathBuf {
        self.path.clone()
    }

    pub(crate) fn with_number(mut self, number: usize) -> Self {
        self.number = number;
        self
    }

    fn has_prefix(directory: &Path, prefixes: &[&str]) -> bool {
        let name = directory.file_name().and_then(|name| name.to_str());
        name.is_some_and(|name| prefixes.iter().any(|prefix| name.starts_with(prefix)))
    }

    /// Whether it is not from a file, which would give it its name.
    pub(crate) fn is_untitled(&self) -> bool {
        !Self::has_prefix(self.recovery_directory(), &[FILE_STAGE_PREFIX])
    }

    pub(crate) fn number(&self) -> usize {
        self.number
    }

    /// Gives it a name, which it has until it is saved.
    pub(crate) fn rename(&self, name: &str) -> io::Result<()> {
        fs::write(self.recovery_directory().join(NAME), name)?;
        *self.named.lock().unwrap() = Some(name.to_owned());
        Ok(())
    }

    pub(crate) fn name(&self) -> SharedString {
        use crate::l10n::{tr, tr_args};

        if let Some(name) = &*self.named.lock().unwrap() {
            return name.clone().into();
        }
        if !self.is_untitled() {
            path_stem(&self.path).to_string().into()
        } else if self.number == 1 {
            tr("untitled")
        } else {
            let mut args = fluent_bundle::FluentArgs::new();
            args.set("number", self.number.to_string());
            tr_args("untitled-numbered", &args)
        }
    }

    pub(crate) fn filename(&self) -> SharedString {
        let mut args = fluent_bundle::FluentArgs::new();
        args.set("name", self.name().to_string());
        crate::l10n::tr_args("untitled-folio-filename", &args)
    }

    /// The directory of one that had something in it from the start.
    pub(crate) fn template_directory(&self) -> Option<&Path> {
        let path = self.recovery_directory();
        Self::has_prefix(path, &[TEMPLATE_STAGE_PREFIX, FILE_STAGE_PREFIX]).then_some(path)
    }

    pub(crate) fn recovery_directory(&self) -> &Path {
        self.path.parent().unwrap()
    }

    pub(crate) fn is_stage_directory(path: &Path) -> bool {
        let prefixes = [
            TEMPLATE_STAGE_PREFIX,
            FILE_STAGE_PREFIX,
            UNTITLED_STAGE_PREFIX,
        ];
        Self::has_prefix(path, &prefixes)
    }

    pub(crate) fn remove_if_no_drafts(directory: &Path) {
        // A crash leaves the package beside its draft records. Keep it until
        // those records have all been saved or discarded.
        if directory.join(KEPT).exists() {
            return;
        }
        if let Ok(mut entries) = fs::read_dir(directory)
            && entries.all(|entry| {
                entry.is_ok_and(|entry| {
                    entry
                        .path()
                        .extension()
                        .is_none_or(|ext| ext != "json" && ext != "publish")
                })
            })
        {
            let _ = fs::remove_dir_all(directory);
        }
    }
}

fn hash_of(path: &Path) -> io::Result<u64> {
    let mut hasher = std::hash::DefaultHasher::new();
    std::hash::Hasher::write(&mut hasher, &fs::read(path)?);
    Ok(std::hash::Hasher::finish(&hasher))
}

/// Where programs put what they open for a moment.
fn passing_places() -> Vec<PathBuf> {
    let variable = |name| std::env::var_os(name).map(PathBuf::from);
    let mut places = vec![std::env::temp_dir()];
    if cfg!(target_os = "windows") {
        places.extend(variable("LOCALAPPDATA"));
    } else if let Some(home) = variable("HOME") {
        let library = ["Caches", "Containers", "Group Containers"];
        places.extend(library.map(|name| home.join("Library").join(name)));
    }
    places
}

pub(crate) fn is_passing(folder: &Path, places: &[PathBuf]) -> bool {
    places.iter().any(|place| {
        folder.starts_with(place)
            || dunce::canonicalize(place).is_ok_and(|place| folder.starts_with(place))
    })
}

impl Drop for StagedFolio {
    fn drop(&mut self) {
        Self::remove_if_no_drafts(self.recovery_directory());
    }
}

/// Resources shared by the documents of an open folio.
pub(crate) enum DocumentResources {
    Folio(Box<FolioResources>),
    Empty,
}

pub(crate) struct FolioResources {
    folio: Folio,
    /// The fields, and what the sheets have for the text that repeats, where they are not those
    /// of the file.
    fields: Option<Arc<Fields>>,
    lists: Arc<Lists>,
    /// The only document that is printed, where that is one in Support which is not printed with
    /// the others.
    alone: Option<String>,
}

impl DocumentResources {
    pub(crate) fn of(folio: Folio) -> Self {
        Self::Folio(Box::new(FolioResources {
            folio,
            fields: None,
            lists: Arc::default(),
            alone: None,
        }))
    }

    pub(crate) fn open(location: Option<&Location>) -> io::Result<Self> {
        match location {
            Some(
                Location::Folio(path)
                | Location::Contents(path)
                | Location::FolioDocument { package: path, .. },
            ) => Ok(Self::of(Folio::open(path)?)),
            Some(Location::File(_)) | None => Ok(Self::Empty),
        }
    }

    fn own(&self) -> Option<&FolioResources> {
        match self {
            Self::Folio(own) => Some(own),
            Self::Empty => None,
        }
    }

    pub(crate) fn folio(&self) -> Option<&Folio> {
        self.own().map(|own| &own.folio)
    }

    pub(crate) fn with_fields(mut self, fields: Option<Arc<Fields>>) -> Self {
        if let Self::Folio(own) = &mut self {
            own.fields = fields;
        }
        self
    }

    pub(crate) fn lists(&self) -> &Lists {
        static NONE: LazyLock<Lists> = LazyLock::new(Lists::new);
        self.own().map_or(&NONE, |own| &own.lists)
    }

    pub(crate) fn with_lists(mut self, lists: Arc<Lists>) -> Self {
        if let Self::Folio(own) = &mut self {
            own.lists = lists;
        }
        self
    }

    /// For the pages that are made from this document.
    pub(crate) fn in_front(mut self, file: Option<&str>) -> Self {
        if let Self::Folio(own) = &mut self {
            let mut documents = own.folio.documents().iter();
            let front = documents.find(|entry| Some(entry.file()) == file);
            let alone = front.filter(|entry| entry.is_support() && !entry.is_printed());
            own.alone = alone.map(|entry| entry.file().to_owned());
        }
        self
    }

    /// The document in Support that is printed on its own.
    pub(crate) fn alone(&self) -> Option<&str> {
        self.own()?.alone.as_deref()
    }
}

impl Resources for DocumentResources {
    fn fields(&self) -> Option<&Fields> {
        let own = self.own()?;
        own.fields.as_deref().or_else(|| own.folio.fields())
    }

    fn pages(&self, file: Option<&str>) -> OwnPages {
        let pages = self.folio().map(|folio| folio.pages(file));
        pages.unwrap_or_default()
    }

    fn cover(&self, file: Option<&str>) -> Option<Cover> {
        self.folio()?.cover(file)
    }

    fn is_listed(&self, file: Option<&str>) -> bool {
        match self.alone() {
            Some(alone) => file == Some(alone),
            None => self.folio().is_none_or(|folio| folio.is_listed(file)),
        }
    }

    fn is_printed(&self, file: Option<&str>) -> bool {
        match self.alone() {
            Some(alone) => file == Some(alone),
            None => self.folio().is_none_or(|folio| folio.is_printed(file)),
        }
    }

    fn asset(&self, path: &str) -> io::Result<Vec<u8>> {
        match self.folio() {
            Some(folio) => folio.asset(path),
            None => Err(io::ErrorKind::NotFound.into()),
        }
    }

    fn records(&self, from: &str) -> Option<Records> {
        self.own()?.lists.get(from).cloned()
    }

    fn assets(&self) -> Vec<String> {
        let folio = self.folio().into_iter();
        let assets = folio.flat_map(|folio| folio.assets());
        assets.map(|(path, _)| path.to_owned()).collect()
    }
}

/// How a text is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextKind {
    Folio,
    Plain,
    Slides,
}

/// A snapshot of open editors and the order to use for folio-wide output.
#[derive(Clone, Default)]
pub(crate) struct OutputSources {
    pub open: BTreeMap<String, String>,
    pub open_comments: BTreeMap<String, Vec<CommentThread>>,
    pub open_authors: BTreeMap<String, ChangeAuthors>,
    /// What the slides show of the sheets.
    pub windows: Option<Arc<Windows>>,
    /// The presentations that are open.
    pub open_slides: BTreeMap<String, String>,
    /// The sheets, while they are printed with the documents.
    pub sheets: Option<Arc<SheetsOnPaper>>,
}

/// The sheets of a folio by their files, as they go on paper.
pub(crate) type SheetsOnPaper = BTreeMap<String, Vec<folio_print::SheetPart>>;

/// The parts that go on pages together, in their order. Only the documents do, unless the folio
/// says that everything does.
pub(crate) fn parts_on_paper(
    resources: &DocumentResources,
) -> impl Iterator<Item = &FolioDocument> {
    let has_all = resources.fields().is_some_and(Fields::prints_everything);
    let parts = resources.folio().map_or(&[][..], |folio| folio.parts());
    parts.iter().filter(move |part| match part.kind() {
        PartKind::Document => true,
        PartKind::Sheet | PartKind::Slides => has_all,
        PartKind::Other => false,
    })
}

impl OutputSources {
    /// Read the folio's other documents as the editor would open them, so a
    /// place in the layout is the same place in the editor.
    pub(crate) fn read_closed(&mut self, resources: &DocumentResources) -> io::Result<()> {
        let Some(folio) = resources.folio() else {
            return Ok(());
        };
        for document in folio.documents() {
            let file = document.file();
            if !self.open.contains_key(file) {
                let text = folio.document_text(file)?;
                self.open.insert(file.to_owned(), text);
            }
        }
        Ok(())
    }

    pub(crate) fn pdf_layout(
        &self,
        source: &str,
        resources: &DocumentResources,
        text: TextKind,
    ) -> io::Result<folio_print::PrintLayout> {
        match text {
            TextKind::Folio => {}
            TextKind::Plain => {
                return folio_print::layout(&folio_format::parse_plain_text(source), resources)
                    .map_err(io::Error::other);
            }
            TextKind::Slides => {
                let deck = slide_format::Deck::parse(source);
                return self
                    .with_windows(resources, |from| folio_print::print_slides(&deck, from))
                    .map_err(io::Error::other);
            }
        }
        let Some(folio) = resources.folio() else {
            return folio_print::layout(&parse(source), resources).map_err(io::Error::other);
        };
        let documents = self.parse(source, resources)?;
        let mut documents = documents.iter();
        let none = Fields::default();
        let fields = resources.fields().unwrap_or(&none);
        // The titles and the deck of every presentation that is printed.
        let mut decks = BTreeMap::new();
        for part in parts_on_paper(resources).filter(|part| part.kind() == PartKind::Slides) {
            let file = part.file();
            let deck = match self.open_slides.get(file) {
                Some(text) => slide_format::Deck::parse(text),
                None => slide_format::Deck::parse(&folio.document_text(file)?),
            };
            decks.insert(file, (crate::slides::printed_titles(&deck, fields), deck));
        }
        self.with_windows(resources, |from| {
            let parts = parts_on_paper(resources).map(|part| {
                let (file, name) = (part.file(), part.name());
                Ok(match part.kind() {
                    PartKind::Sheet => FolioPart::Sheet {
                        file,
                        name,
                        parts: match self.sheets.as_ref().and_then(|sheets| sheets.get(file)) {
                            Some(parts) => parts,
                            None if resources.is_printed(Some(file)) => {
                                return Err(io::Error::other(
                                    crate::l10n::tr("print-sheets-missing").to_string(),
                                ));
                            }
                            None => &[],
                        },
                    },
                    PartKind::Slides => FolioPart::Slides {
                        file,
                        name,
                        deck: &decks[file].1,
                        titles: &decks[file].0,
                        resources: from,
                    },
                    _ => {
                        let (file, document) = documents.next().expect("every document is read");
                        FolioPart::Document(file.as_deref(), document)
                    }
                })
            });
            let parts = parts.collect::<io::Result<Vec<_>>>()?;
            folio_print::layout_folio(&parts, resources).map_err(io::Error::other)
        })
    }

    pub(crate) fn with_windows<T>(
        &self,
        from: &DocumentResources,
        with: impl FnOnce(&dyn Resources) -> T,
    ) -> T {
        match &self.windows {
            Some(windows) => with(&WithSheets {
                from,
                windows,
                // The documents get theirs from the resources.
                lists: &Lists::new(),
                alone: None,
            }),
            None => with(from),
        }
    }

    /// Who made the changes of the open documents, by their identifiers.
    pub(crate) fn authors(&self, folio: &Folio) -> BTreeMap<String, ChangeAuthors> {
        let documents = folio.documents().iter();
        documents
            .filter_map(|document| {
                let authors = self.open_authors.get(document.file())?;
                Some((document.id().to_owned(), authors.clone()))
            })
            .collect()
    }

    /// Each document's threads, for an output that holds comments.
    pub(crate) fn comments(
        &self,
        resources: &DocumentResources,
        included: bool,
    ) -> io::Result<Vec<Vec<CommentThread>>> {
        let Some(folio) = resources.folio() else {
            return Ok(Vec::new());
        };
        folio
            .documents()
            .iter()
            .map(|document| match self.open_comments.get(document.file()) {
                _ if !included => Ok(Vec::new()),
                Some(threads) => Ok(threads.clone()),
                None => folio.comments(document.id()),
            })
            .collect()
    }

    pub(crate) fn parse(
        &self,
        source: &str,
        resources: &DocumentResources,
    ) -> io::Result<Vec<(Option<String>, Document)>> {
        let Some(folio) = resources.folio() else {
            return Ok(vec![(None, parse(source))]);
        };
        folio
            .documents()
            .iter()
            .map(|document| {
                let file = document.file();
                let text = if let Some(text) = self.open.get(file) {
                    std::borrow::Cow::Borrowed(text.as_str())
                } else {
                    std::borrow::Cow::Owned(folio.document_text(file)?)
                };
                Ok((Some(file.to_owned()), parse(&text)))
            })
            .collect()
    }
}

pub(crate) fn default_document_name(number: usize) -> SharedString {
    default_name("explorer-default-document-name", number)
}

pub(crate) fn default_presentation_name(number: usize) -> SharedString {
    default_name("default-presentation-name", number)
}

fn default_name(name: &str, number: usize) -> SharedString {
    let mut args = fluent_bundle::FluentArgs::new();
    args.set("number", number.to_string());
    crate::l10n::tr_args(name, &args)
}
