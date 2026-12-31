//! The files that a workbook names in its columns of files.

use std::{
    collections::{BTreeSet, HashMap},
    fs, io,
    path::{Component, Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock, PoisonError},
    time::{Duration, Instant, SystemTime},
};

use folio_format::{expand, parse, plain_texts, running_texts, shown_sources};
use sha2::{Digest as _, Sha256};
use sheet_format::{Documents, Package, hash_of, is_tab};

/// A larger file is not read, whatever names it.
const MAX_FILE: u64 = 256 << 20;

/// Where the files of a workbook are: in its folder, or in the workbook itself.
#[derive(Clone, Debug, Default)]
pub(crate) struct Home {
    /// The file of the workbook, once it has one.
    pub path: Option<PathBuf>,
    pub folder: Option<PathBuf>,
    /// What the workbook has under `assets/`.
    pub assets: HashMap<String, Arc<[u8]>>,
    /// The documents of the same folio.
    parts: Arc<Parts>,
    /// Whether they were given as they are now, and not taken from the file.
    is_given: bool,
    /// A `.fsheet` file, which has no place for the sources of answers.
    pub is_sheet: bool,
    /// What was read of the files, if nobody may wait for a disk.
    known: Option<Arc<Mutex<Known>>>,
}

/// The documents of the folio, and what each prints once somebody asks for one.
#[derive(Debug, Default)]
struct Parts {
    documents: Documents,
    read: OnceLock<Vec<Part>>,
}

#[derive(Debug)]
struct Part {
    text: Arc<str>,
    digest: String,
    /// The places of the sheets that it shows.
    sources: Vec<String>,
}

/// What is known of the files, by the paths that the cells have.
#[derive(Debug, Default)]
struct Known {
    /// The digest of each, or why it cannot be read.
    files: HashMap<String, Result<String, String>>,
    /// Those that somebody asked for and that are not read yet.
    unread: BTreeSet<String>,
}

/// Finds the files of a workbook where its cells cannot be reached.
#[derive(Clone, Debug)]
pub struct Papers(pub(crate) Home);

impl Papers {
    /// The file that a cell of a column of files names.
    pub fn document(&self, path: &str) -> Result<Document, String> {
        self.0.find(path)
    }
}

/// Reads the files of a workbook away from the interface, which goes on.
#[derive(Debug)]
pub struct Reader {
    home: Home,
    paths: Vec<String>,
}

/// A document that a workbook may read.
#[derive(Clone, Debug)]
pub enum Document {
    /// One of the same folio, by its file, with the text that it prints.
    Part(String, Arc<str>),
    File(PathBuf),
    /// One inside the workbook.
    Asset(Arc<[u8]>),
}

impl Parts {
    fn new(documents: Documents) -> Self {
        Self {
            documents,
            read: OnceLock::new(),
        }
    }

    /// The document that a cell names, by its file or by a name that no other has.
    fn named(&self, path: &str) -> Option<Result<usize, String>> {
        let list = &self.documents.list;
        let is_it = |name: &str| name.to_lowercase() == path.to_lowercase();
        if let Some(index) = list.iter().position(|document| is_it(&document.file)) {
            return Some(Ok(index));
        }
        let named: Vec<usize> = (0..list.len()).filter(|i| is_it(&list[*i].name)).collect();
        match named[..] {
            [] => None,
            [index] => Some(Ok(index)),
            _ => {
                let files: Vec<_> = named
                    .iter()
                    .map(|i| format!("`{}`", list[*i].file))
                    .collect();
                Some(Err(format!(
                    "several documents are called `{path}`: write the file of one, {}",
                    files.join(" or ")
                )))
            }
        }
    }

    fn read(&self, index: usize) -> &Part {
        let read = self.read.get_or_init(|| {
            let Documents {
                list,
                fields,
                lists,
            } = &self.documents;
            let documents = list.iter().map(|document| {
                let document = parse(&document.text);
                let sources: Vec<_> = shown_sources(&document, fields).into_iter().collect();
                let made = expand(&document, &|from| lists.get(from).cloned());
                (made.map_or(document, |made| made.document), sources)
            });
            let (documents, sources): (Vec<_>, Vec<_>) = documents.unzip();
            let around: String = running_texts(fields)
                .iter()
                .map(|l| format!("{l}\n"))
                .collect();
            let texts = plain_texts(&documents, fields).into_iter().zip(sources);
            let parts = texts.map(|(text, sources)| {
                let text = text + &around;
                Part {
                    digest: hash_of(&text),
                    text: text.into(),
                    sources,
                }
            });
            parts.collect()
        });
        &read[index]
    }
}

impl Home {
    pub fn of(package: &Package) -> Self {
        Self::at(package.path(), package)
    }

    /// The home of a workbook that has this path, whose files are in `package`.
    pub fn at(path: Option<&Path>, package: &Package) -> Self {
        let folder = path.and_then(Path::parent);
        Self {
            path: path.map(Path::to_path_buf),
            folder: folder.and_then(|folder| fs::canonicalize(folder).ok()),
            assets: package.assets.iter().cloned().collect(),
            parts: Arc::new(Parts::new(package.documents())),
            is_given: false,
            is_sheet: path.is_some_and(is_tab),
            known: None,
        }
    }

    /// From now on nothing waits for a file: a [`Reader`] reads them.
    pub fn read_later(&mut self) {
        self.known.get_or_insert_default();
    }

    pub fn documents(&self) -> &Documents {
        &self.parts.documents
    }

    /// Takes the documents of the folio as they are now, and says whether they
    /// are other ones.
    pub fn give(&mut self, documents: Documents) -> bool {
        self.is_given = true;
        let is_other = *self.documents() != documents;
        if is_other {
            self.parts = Arc::new(Parts::new(documents));
        }
        is_other
    }

    /// Which document of the folio a path is, or why nobody can tell. `None` if
    /// it is a file outside of the folio.
    pub fn part(&self, path: &str) -> Option<Result<usize, String>> {
        self.parts.named(path)
    }

    /// The places of the sheets that a document of the folio shows.
    pub fn sources_of_part(&self, index: usize) -> &[String] {
        &self.parts.read(index).sources
    }

    /// Another home that reads its files as this one does.
    pub fn moved(&self, mut to: Self) -> Self {
        if self.is_given {
            to.parts = Arc::clone(&self.parts);
            to.is_given = true;
        }
        to.known = match to.folder == self.folder {
            true => self.known.clone(),
            false => self.known.as_ref().map(|_| Arc::default()),
        };
        to
    }

    fn known(&self) -> Option<MutexGuard<'_, Known>> {
        let known = self.known.as_ref()?;
        Some(known.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The digest of a file. With `wait` it is read now, if nobody did yet.
    pub fn digest(&self, path: &str, wait: bool) -> Result<String, String> {
        if let Some(part) = self.part(path) {
            return part.map(|index| self.parts.read(index).digest.clone());
        }
        if let Some(mut known) = self.known() {
            if let Some(found) = known.files.get(path) {
                return found.clone();
            }
            if !wait {
                known.unread.insert(path.into());
                return Err(format!("`{path}` is still being read"));
            }
        }
        let digest = self.find(path).and_then(|document| {
            let digest = document.digest();
            digest.map_err(|error| format!("`{path}` cannot be read ({error})"))
        });
        if let Some(mut known) = self.known() {
            known.unread.remove(path);
            known.files.insert(path.into(), digest.clone());
        }
        digest
    }

    /// Why a file cannot be read, as far as it is known.
    pub fn problem(&self, path: &str) -> Option<String> {
        if let Some(part) = self.part(path) {
            return part.err();
        }
        let Some(mut known) = self.known() else {
            return self.find(path).err();
        };
        match known.files.get(path) {
            Some(found) => found.clone().err(),
            None => {
                known.unread.insert(path.into());
                None
            }
        }
    }

    /// Who reads what is not read yet, or with `again` all of it, to see what
    /// changed.
    pub fn reader(&self, again: bool) -> Option<Reader> {
        let known = self.known()?;
        let old = known.files.keys().filter(|_| again);
        let paths: Vec<String> = known.unread.iter().chain(old).cloned().collect();
        drop(known);
        (!paths.is_empty()).then(|| Reader {
            home: self.clone(),
            paths,
        })
    }

    /// Finds a document by the path that a cell has: one of the folio, or a file.
    /// Nothing outside the folder of the workbook is one, whatever the path says
    /// or a link leads to.
    pub fn find(&self, path: &str) -> Result<Document, String> {
        if let Some(part) = self.part(path) {
            return part.map(|index| {
                let file = &self.documents().list[index].file;
                let text = Arc::clone(&self.parts.read(index).text);
                Document::Part(file.clone(), text)
            });
        }
        let wrong = |why: &str| {
            Err(format!(
                "`{path}` {why}: write the path from the folder of the folio, such as `contracts/a.pdf`"
            ))
        };
        if path.contains("://") {
            return wrong("is an address, and only files are read");
        }
        if path.contains('\\') {
            return wrong("has a `\\`, and `/` goes between folders");
        }
        let is_plain = |part| matches!(part, Component::Normal(_) | Component::CurDir);
        let is_odd = path.contains(|c: char| c == ':' || c.is_control());
        if is_odd || !Path::new(path).components().all(is_plain) {
            return wrong("is not a path inside the folder of the folio");
        }
        // Programs keep keys and passwords in those.
        if path
            .split('/')
            .any(|part| part.len() > 1 && part.starts_with('.'))
        {
            return wrong("is hidden, and hidden files are not read");
        }
        if let Some(bytes) = self.assets.get(path) {
            return Ok(Document::Asset(Arc::clone(bytes)));
        }
        let Some(folder) = &self.folder else {
            return Err(format!(
                "`{path}` cannot be found, because the folio is not saved yet: save it in the folder that has the files"
            ));
        };
        let list = &self.documents().list;
        let kind = Path::new(path).extension();
        let is_like_a_part = kind.is_none_or(|kind| kind.eq_ignore_ascii_case("fdoc"));
        let found = fs::canonicalize(folder.join(path)).map_err(|error| match error.kind() {
            io::ErrorKind::NotFound if is_like_a_part && !list.is_empty() => {
                let names: Vec<_> = list.iter().map(|d| format!("`{}`", d.name)).collect();
                format!(
                    "`{path}` is not there: the documents of this folio are {}",
                    names.join(", ")
                )
            }
            io::ErrorKind::NotFound => format!(
                "`{path}` is not there: put the file in the folder of the folio, or correct the path"
            ),
            _ => format!("`{path}` cannot be opened ({error})"),
        })?;
        let Ok(inside) = found.strip_prefix(folder) else {
            return wrong("leads out of the folder of the folio");
        };
        // A link can lead to one too.
        if inside
            .iter()
            .any(|part| part.as_encoded_bytes().starts_with(b"."))
        {
            return wrong("is hidden, and hidden files are not read");
        }
        // Another thing, such as a pipe, could wait for ever.
        let about = fs::metadata(&found).ok().filter(fs::Metadata::is_file);
        let Some(about) = about else {
            return wrong("is not a file");
        };
        if about.len() > MAX_FILE {
            return Err(format!(
                "`{path}` is larger than 256 MB: split it into smaller files"
            ));
        }
        Ok(Document::File(found))
    }
}

impl Reader {
    /// Reads them for so long at most, and one at least. Says whether anything
    /// is another than it was, and gives what is left.
    pub fn read(mut self, most: Duration) -> (bool, Option<Self>) {
        let start = Instant::now();
        let mut is_other = false;
        let fresh = Home {
            known: None,
            ..self.home.clone()
        };
        while let Some(path) = self.paths.pop() {
            let digest = fresh.digest(&path, true);
            let Some(mut known) = self.home.known() else {
                break;
            };
            known.unread.remove(&path);
            let old = known.files.insert(path, digest.clone());
            is_other |= old != Some(digest);
            if start.elapsed() >= most {
                break;
            }
        }
        (is_other, (!self.paths.is_empty()).then_some(self))
    }
}

impl Document {
    /// The SHA-256 of its bytes, or of the text that a document of the folio
    /// prints. A file that did not change is read once.
    pub fn digest(&self) -> io::Result<String> {
        match self {
            Self::Part(_, text) => Ok(hash_of(text)),
            Self::File(path) => digest_file(path),
            Self::Asset(bytes) => Ok(format!("{:x}", Sha256::digest(bytes))),
        }
    }
}

fn digest_file(path: &Path) -> io::Result<String> {
    type Seen = HashMap<PathBuf, (u64, SystemTime, String)>;
    static SEEN: LazyLock<Mutex<Seen>> = LazyLock::new(Mutex::default);
    let seen = || {
        SEEN.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    let about = fs::metadata(path)?;
    let (size, changed) = (about.len(), about.modified()?);
    if let Some((of_size, at, digest)) = seen().get(path)
        && (*of_size, *at) == (size, changed)
    {
        return Ok(digest.clone());
    }
    let mut hash = Sha256::new();
    io::copy(&mut fs::File::open(path)?, &mut hash)?;
    let digest = format!("{:x}", hash.finalize());
    // One that was written just now can change again without another time.
    let is_old = changed.elapsed().is_ok_and(|e| e > Duration::from_secs(2));
    if is_old {
        seen().insert(path.into(), (size, changed, digest.clone()));
    }
    Ok(digest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_read_away_from_the_interface() {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("a.txt"), "one").unwrap();
        let path = folder.path().join("Deal.folio");
        let mut home = Home::at(Some(&path), &Package::default());
        home.read_later();
        assert!(home.digest("a.txt", false).unwrap_err().contains("still"));
        assert_eq!(home.problem("b.txt"), None);
        let read = |reader: Option<Reader>| reader.unwrap().read(Duration::MAX).0;
        let (is_other, rest) = home.reader(false).unwrap().read(Duration::ZERO);
        assert!(is_other && read(rest));
        assert!(home.reader(false).is_none());
        assert_eq!(
            home.digest("a.txt", false).unwrap(),
            sheet_format::hash_of("one")
        );
        assert!(home.problem("b.txt").unwrap().contains("is not there"));
        assert!(!read(home.reader(true)));
        fs::write(folder.path().join("b.txt"), "two").unwrap();
        assert!(read(home.reader(true)));
        assert_eq!(home.problem("b.txt"), None);
        // It is known in the same folder, and not in another one.
        let same = home.moved(Home::at(Some(&path), &Package::default()));
        assert!(same.digest("a.txt", false).is_ok());
        assert!(home.moved(Home::default()).digest("a.txt", false).is_err());
    }

    #[test]
    fn only_what_is_in_the_folder_is_found() {
        let outside = tempfile::tempdir().unwrap();
        let folder = outside.path().join("deal");
        fs::create_dir_all(folder.join("papers")).unwrap();
        fs::write(folder.join("papers/a.txt"), "inside").unwrap();
        fs::write(outside.path().join("secret.txt"), "outside").unwrap();
        fs::create_dir(folder.join(".keys")).unwrap();
        fs::write(folder.join(".keys/a.txt"), "hidden").unwrap();
        fs::write(folder.join("Deal.fsheet"), "").unwrap();
        let mut package = Package::open(&folder.join("Deal.fsheet")).unwrap();
        package
            .assets
            .push(("assets/logo.txt".into(), (*b"asset").into()));
        let home = Home::of(&package);
        assert!(home.is_sheet);
        let digest = |path: &str| home.find(path).unwrap().digest().unwrap();
        assert_eq!(digest("papers/a.txt"), sheet_format::hash_of("inside"));
        assert_eq!(digest("./papers/a.txt"), sheet_format::hash_of("inside"));
        assert_eq!(digest("assets/logo.txt"), sheet_format::hash_of("asset"));
        let absolute = outside.path().join("secret.txt");
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(&absolute, folder.join("link.txt")).unwrap();
            symlink(outside.path(), folder.join("up")).unwrap();
            symlink("papers/a.txt", folder.join("good.txt")).unwrap();
            symlink(".keys/a.txt", folder.join("keys.txt")).unwrap();
            assert_eq!(digest("good.txt"), sheet_format::hash_of("inside"));
            for path in [
                "link.txt",
                "up/secret.txt",
                "up/deal/../secret.txt",
                "keys.txt",
            ] {
                assert!(home.find(path).is_err(), "{path}");
            }
        }
        let large = fs::File::create(folder.join("large.txt")).unwrap();
        large.set_len(MAX_FILE + 1).unwrap();
        for (path, say) in [
            (absolute.to_str().unwrap(), "from the folder"),
            ("../secret.txt", "from the folder"),
            ("papers/../../secret.txt", "from the folder"),
            ("papers/../papers/a.txt", "from the folder"),
            ("C:\\a.txt", "goes between folders"),
            ("C:a.txt", "not a path inside"),
            ("https://example.org/a.txt", "an address"),
            ("file:///etc/hosts", "an address"),
            (".keys/a.txt", "is hidden"),
            ("papers", "is not a file"),
            ("papers/a.txt\nb", "not a path inside"),
            ("large.txt", "larger than 256 MB"),
            ("nowhere.txt", "is not there"),
            ("assets/none.txt", "is not there"),
        ] {
            let error = home.find(path).unwrap_err();
            assert!(error.contains(say), "{path}: {error}");
        }
        assert!(
            Home::default()
                .find("a.txt")
                .unwrap_err()
                .contains("save it")
        );
    }
}
