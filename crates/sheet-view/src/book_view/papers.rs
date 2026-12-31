//! Columns that hold documents: choosing a file for a record, and a record for
//! each of many files. A path is kept from the folder of the workbook, and what
//! is not in there is copied beside it, since nothing else is ever read.
use std::{
    collections::BTreeSet,
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
};

use fluent_bundle::FluentArgs;
use gpui_kit::*;
use sheet_core::Id;
use sheet_format::Input;

use super::{BookEvent, BookView};
use crate::{
    answers::file_name,
    answers_panel::counted,
    frame::Hit,
    l10n::{tr, tr_args},
    shape::Sort,
};

/// The folder beside a workbook for what is copied, if its column has no other.
const FOLDER: &str = "Documents";
/// More files than these are not taken from a folder at once.
const MOST: usize = 5_000;

/// Which records get the files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum To {
    /// This one, whatever it has.
    Here(u32),
    /// The empty ones from this one on, and then new ones.
    From(u32),
    /// After the last one that has something.
    End,
}

/// What became of the files that somebody chose.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Placed {
    /// From the folder of the workbook.
    pub paths: Vec<String>,
    /// How many are copies, and in which folder.
    pub copied: usize,
    pub folder: String,
    /// Those that no question can read, and why the others failed.
    pub others: usize,
    pub failed: Option<String>,
}

fn is_document(path: &Path) -> bool {
    let kind = path.extension().and_then(|kind| kind.to_str());
    let kind = kind.map(str::to_lowercase);
    kind.is_some_and(|kind| sheet_tools::DOCUMENTS.contains(&&*kind))
}

fn is_hidden(name: &OsStr) -> bool {
    name.as_encoded_bytes().starts_with(b".")
}

/// Finds the documents among some files and folders, and copies those that are
/// not in `home` to its folder `to`.
pub(crate) fn place_files(home: &Path, to: &str, chosen: &[PathBuf]) -> Placed {
    let mut placed = Placed {
        folder: to.to_owned(),
        ..Placed::default()
    };
    let Ok(home) = fs::canonicalize(home) else {
        return placed;
    };
    let mut files = BTreeSet::new();
    for path in chosen {
        if !path.is_dir() {
            files.insert(path.clone());
            continue;
        }
        // Others in a folder are not what somebody chose.
        let mut folders = vec![path.clone()];
        while let Some(folder) = folders.pop().filter(|_| files.len() < MOST) {
            let there = fs::read_dir(folder).into_iter().flatten().flatten();
            for entry in there.filter(|entry| !is_hidden(&entry.file_name())) {
                match entry.file_type() {
                    Ok(kind) if kind.is_dir() => folders.push(entry.path()),
                    Ok(kind) if kind.is_file() && is_document(&entry.path()) => {
                        files.insert(entry.path());
                    }
                    _ => {}
                }
            }
        }
    }
    for file in files {
        if !is_document(&file) {
            placed.others += 1;
            continue;
        }
        let path = match inside(&home, &file) {
            Some(path) => Ok(path),
            None => copy(&home, to, &file).inspect(|_| placed.copied += 1),
        };
        match path {
            Ok(path) => placed.paths.push(path),
            Err(error) => {
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                placed.failed = Some(format!("{name}: {error}"));
            }
        }
    }
    placed
}

/// The path of a file from the folder that it is in.
fn inside(home: &Path, file: &Path) -> Option<String> {
    let file = fs::canonicalize(file).ok()?;
    let path = file.strip_prefix(home).ok()?;
    if path.iter().any(is_hidden) {
        return None;
    }
    let parts: Option<Vec<&str>> = path.iter().map(OsStr::to_str).collect();
    Some(parts?.join("/"))
}

/// Copies a file into a folder of the workbook. One that is there already with
/// the same bytes is taken as it is.
fn copy(home: &Path, to: &str, file: &Path) -> io::Result<String> {
    let folder = home.join(to);
    fs::create_dir_all(&folder)?;
    // A link there could lead out of the folder.
    if !fs::canonicalize(&folder)?.starts_with(home) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let name = |part: Option<&OsStr>| -> io::Result<String> {
        let part = part.and_then(OsStr::to_str).map(str::to_owned);
        part.ok_or(io::Error::from(io::ErrorKind::InvalidFilename))
    };
    let (stem, kind) = (name(file.file_stem())?, name(file.extension())?);
    let size = fs::metadata(file)?.len();
    for number in 1.. {
        let name = match number {
            1 => format!("{stem}.{kind}"),
            _ => format!("{stem} {number}.{kind}"),
        };
        let new = folder.join(&name);
        let path = format!("{to}/{name}");
        let mut from = fs::File::open(file)?;
        match fs::File::create_new(&new) {
            Ok(mut into) => {
                io::copy(&mut from, &mut into)?;
                return Ok(path);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                let is_same =
                    fs::metadata(&new)?.len() == size && fs::read(&new)? == fs::read(file)?;
                if is_same {
                    return Ok(path);
                }
            }
            Err(error) => return Err(error),
        }
    }
    unreachable!("a name is free at some time")
}

fn is_picture(path: &Path) -> bool {
    let known = ["png", "jpg", "jpeg", "gif", "webp"];
    let end = path.extension().and_then(|end| end.to_str());
    end.is_some_and(|end| known.iter().any(|known| end.eq_ignore_ascii_case(known)))
}

impl BookView {
    /// The first column with documents of a table.
    fn document_column(&self, id: Id) -> Option<u32> {
        let columns = self.book.section(id).ok()?.columns();
        let index = columns.iter().position(|column| column.typed().is_file())?;
        Some(index as u32 + 1)
    }

    /// Where the documents of a workbook are, or says that it needs a place.
    fn home_of_documents(&mut self, cx: &mut Context<Self>) -> Option<PathBuf> {
        let folder = self.book.folder().map(Path::to_path_buf);
        if folder.is_none() {
            self.notice = Some(tr("documents-need-place"));
            cx.emit(BookEvent::SaveFirst);
            cx.notify();
        }
        folder
    }

    /// Asks for the file of the active record.
    pub(crate) fn choose_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let here = self
            .active()
            .filter(|(id, row, column)| *row > 1 && self.holds_files(*id, *column));
        let Some((id, row, column)) = here else {
            self.notice = Some(tr("documents-need-column"));
            cx.notify();
            return;
        };
        self.ask_for_files(id, Some(column), To::Here(row), window, cx);
    }

    /// Asks for files, and makes a record for each.
    pub(crate) fn add_documents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let table = self.active().filter(|(id, ..)| {
            let section = self.book.section(*id);
            section.is_ok_and(|section| section.table().is_some())
        });
        let Some((id, _, column)) = table else {
            self.notice = Some(tr("documents-need-column"));
            cx.notify();
            return;
        };
        let column = Some(column).filter(|column| self.holds_files(id, *column));
        let column = column.or_else(|| self.document_column(id));
        self.ask_for_files(id, column, To::End, window, cx);
    }

    fn ask_for_files(
        &mut self,
        id: Id,
        column: Option<u32>,
        to: To,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.home_of_documents(cx).is_none() {
            return;
        }
        let many = !matches!(to, To::Here(_));
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            // Windows cannot ask for both.
            directories: many && cfg!(target_os = "macos"),
            multiple: many,
            prompt: None,
        });
        cx.spawn_in(window, async move |view, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                let _ = view.update_in(cx, |view, window, cx| {
                    view.take_documents(id, column, to, paths, window, cx);
                });
            }
        })
        .detach();
    }

    /// Asks for files for a search, and copies those that are elsewhere.
    pub(super) fn choose_documents(
        &mut self,
        to: WeakEntity<super::finding::FindBox>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(home) = self.home_of_documents(cx) else {
            return;
        };
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: cfg!(target_os = "macos"),
            multiple: true,
            prompt: None,
        });
        cx.spawn_in(window, async move |view, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let work = async move { place_files(&home, FOLDER, &paths) };
            let placed = cx.background_executor().spawn(work).await;
            let _ = view.update(cx, |view, cx| {
                view.notice = view.about_documents(&placed, placed.paths.len(), 0);
                cx.notify();
            });
            let _ = to.update(cx, |to, cx| to.add_files(placed.paths, cx));
        })
        .detach();
    }

    /// Where files would go that are let go at a point.
    fn drop_place(&self, at: Point<Pixels>) -> Option<(Id, u32, To)> {
        let frames = self.pane.frame.grids.iter();
        let mut there = frames.filter_map(|frame| Some((frame, frame.hit(at, None, self.zoom)?)));
        let (frame, hit) = there.next()?;
        let id = frame.id();
        let to = match hit {
            Hit::Cell(row, _) | Hit::Row(row) if row > 1 => To::From(row),
            _ => To::End,
        };
        let here = match hit {
            Hit::Cell(_, column) | Hit::Column(column) | Hit::Menu(column) => Some(column),
            _ => None,
        };
        let here = here.filter(|column| self.holds_files(id, *column));
        Some((id, here.or_else(|| self.document_column(id))?, to))
    }

    /// Shows which column would get the files that are over the page.
    pub(super) fn files_over(&mut self, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let place = at.and_then(|at| self.drop_place(at));
        let place = place.map(|(id, column, _)| (id, column));
        if self.drop_on != place {
            self.drop_on = place;
            cx.notify();
        }
    }

    fn is_grid_at(&self, at: Point<Pixels>) -> bool {
        let mut grids = self.pane.frame.grids.iter();
        grids.any(|frame| frame.shape.sort == Sort::Grid && frame.clip.contains(&at))
    }

    pub(crate) fn drop_files(
        &mut self,
        paths: Vec<PathBuf>,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drop_on = None;
        cx.notify();
        match self.drop_place(at) {
            Some((id, column, to)) => {
                self.take_documents(id, Some(column), to, paths, window, cx);
            }
            None if self.is_grid_at(at) && paths.iter().all(|path| is_picture(path)) => {
                cx.emit(BookEvent::DropPictures(paths, at));
            }
            None => self.notice = Some(tr("documents-need-column")),
        }
    }

    /// Puts files in the records of a table, and copies those that are elsewhere
    /// while one goes on.
    pub(super) fn take_documents(
        &mut self,
        id: Id,
        column: Option<u32>,
        to: To,
        files: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.commit(window, cx) {
            return;
        }
        let Some(home) = self.home_of_documents(cx) else {
            return;
        };
        let folder = self.usual_folder(id, column);
        let work = async move { place_files(&home, &folder, &files) };
        let work = cx.background_executor().spawn(work);
        cx.spawn(async move |view, cx| {
            let placed = work.await;
            let _ = view.update(cx, |view, cx| {
                view.put_documents(id, column, to, placed, cx)
            });
        })
        .detach();
    }

    /// The folder where the documents of a column are.
    fn usual_folder(&self, id: Id, column: Option<u32>) -> String {
        let rows = self.book.section(id).map_or(0, |section| section.size().0);
        let paths = column.into_iter().flat_map(|column| {
            let paths = (2..=rows).rev();
            paths.filter_map(move |row| self.book.path_in(id, row, column))
        });
        let mut folders = paths.filter_map(|path| Some(path.rsplit_once('/')?.0.to_owned()));
        folders
            .find(|folder| !folder.starts_with("assets"))
            .unwrap_or_else(|| FOLDER.into())
    }

    fn put_documents(
        &mut self,
        id: Id,
        column: Option<u32>,
        to: To,
        placed: Placed,
        cx: &mut Context<Self>,
    ) {
        let Ok(section) = self.book.section(id) else {
            return;
        };
        let rows = section.size().0;
        let at = column.unwrap_or(1);
        let known: BTreeSet<String> = match (column, to) {
            (Some(column), To::From(_) | To::End) => (2..=rows)
                .filter_map(|row| self.book.path_in(id, row, column))
                .collect(),
            _ => BTreeSet::new(),
        };
        let mut paths = placed.paths.clone();
        paths.retain(|path| !known.contains(path));
        let there = placed.paths.len() - paths.len();
        if matches!(to, To::Here(_)) {
            paths.truncate(1);
        }
        let is_empty = |row: u32| column.is_none_or(|at| self.book.path_in(id, row, at).is_none());
        let last = (2..=rows).rev().find(|row| match column {
            Some(_) => !is_empty(*row),
            // Without such a column any value counts.
            None => (1..=section.size().1).any(|column| self.book.is_filled(id, *row, column)),
        });
        let from = match to {
            To::Here(row) => row,
            To::From(row) if is_empty(row) => row,
            To::From(_) | To::End => last.map_or(2, |last| last + 1),
        };
        let mut free: Vec<u32> = match to {
            To::Here(row) => vec![row],
            _ => (from..=rows).filter(|row| is_empty(*row)).collect(),
        };
        let new = paths.len().saturating_sub(free.len()) as u32;
        free.extend(rows + 1..=rows + new);
        let count = paths.len();
        if count > 0 {
            let first = free[0];
            let done = self.edit("step-documents", cx, |book| {
                if column.is_none() {
                    book.add_column(id, 1, Some(&tr("document")))?;
                    book.set_column_look(id, 1, &super::questions::of_files())?;
                }
                book.insert_records(id, rows + 1, new)?;
                for (row, path) in free.iter().zip(paths) {
                    book.set_input(id, *row, at, Input::Text(path))?;
                }
                Ok(())
            });
            if done.is_none() {
                return;
            }
            let cells = sheet_format::Cells {
                row: first,
                last_row: free[count - 1],
                column: at,
                last_column: at,
            };
            self.select_cells(id, cells, cx);
        }
        self.notice = self.about_documents(&placed, count, there);
        cx.notify();
    }

    /// What is worth saying of files that were added, if anything is.
    fn about_documents(&self, placed: &Placed, new: usize, there: usize) -> Option<SharedString> {
        let mut said: Vec<String> = Vec::new();
        if let Some(why) = &placed.failed {
            let mut args = FluentArgs::new();
            args.set("why", why.clone());
            said.push(tr_args("documents-failed", &args).into());
        }
        if placed.copied > 0 && new > 0 {
            let mut args = FluentArgs::new();
            args.set("count", placed.copied);
            args.set("folder", placed.folder.clone());
            said.push(tr_args("documents-copied", &args).into());
        }
        if there > 0 {
            said.push(counted("documents-there", &[("count", there)]).into());
        }
        if placed.others > 0 {
            said.push(counted("documents-others", &[("count", placed.others)]).into());
        }
        (!said.is_empty()).then(|| said.join(" ").into())
    }

    /// The whole path of a document, which its cell does not show.
    pub(crate) fn path_note(&self, id: Id, (row, column): (u32, u32)) -> Option<SharedString> {
        let path = self.book.path_in(id, row, column)?;
        (row > 1 && self.holds_files(id, column) && file_name(&path) != path).then(|| path.into())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::place_files;

    #[test]
    fn files_are_named_from_the_folder_and_others_are_copied_there() {
        let outside = tempfile::tempdir().unwrap();
        let home = outside.path().join("deal");
        fs::create_dir_all(home.join("papers/.keys")).unwrap();
        let write = |path: &str, text: &str| {
            let path = outside.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            path
        };
        let own = write("deal/papers/a.txt", "a");
        write("deal/papers/.keys/b.txt", "hidden");
        let other = write("mail/a.txt", "another");
        let same = write("desk/a.txt", "another");
        let sheet = write("mail/list.xlsx", "");
        let placed = place_files(&home, "papers", &[own, other, sheet]);
        assert_eq!(placed.paths, ["papers/a.txt", "papers/a 2.txt"]);
        assert_eq!((placed.copied, placed.others), (1, 1));
        // The same bytes are not copied again, and hidden files stay hidden.
        let placed = place_files(&home, "papers", &[same]);
        assert_eq!(placed.paths, ["papers/a 2.txt"]);
        let placed = place_files(&home, "papers", &[home.join("papers")]);
        assert_eq!(placed.paths, ["papers/a 2.txt", "papers/a.txt"]);
        assert_eq!(placed.copied, 0);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.path().join("mail"), home.join("away")).unwrap();
            let file = write("desk/c.txt", "c");
            let placed = place_files(&home, "away", &[file]);
            assert!(placed.paths.is_empty() && placed.failed.is_some());
        }
    }
}
