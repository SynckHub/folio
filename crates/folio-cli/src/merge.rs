//! `folio merge`: two versions of a file that were both made of the same earlier one.

use std::{collections::BTreeMap, fs, path::Path};

use folio_merge::{Kind, Report, Side};

use crate::{messages, parts::Result};

/// The files that come together, and the one to make of them, if there is to be one.
pub struct Files<'a> {
    pub base: &'a Path,
    pub mine: &'a Path,
    pub theirs: &'a Path,
    pub output: Option<&'a Path>,
}

/// `ID=mine` or `ID=theirs`.
pub fn take(text: &str) -> Result<(String, Side)> {
    let take = text
        .rsplit_once('=')
        .and_then(|(id, side)| Some((id.to_owned(), side_of(side)?)));
    take.ok_or_else(|| messages::no_take(text))
}

pub fn side_of(text: &str) -> Option<Side> {
    match text {
        "mine" => Some(Side::Mine),
        "theirs" => Some(Side::Theirs),
        _ => None,
    }
}

/// Makes the output, which must not be there, and says what each side changed and what both did.
pub fn merge(files: &Files<'_>, takes: &BTreeMap<String, Side>) -> Result<Report> {
    let sources = [files.base, files.mine, files.theirs];
    let kind = Kind::of(files.base).ok_or_else(|| messages::no_merge_kind(files.base))?;
    for path in sources.into_iter().chain(files.output) {
        if Kind::of(path) != Some(kind) {
            return Err(messages::other_merge_kind(files.base, path));
        }
    }
    if let Some(output) = files.output
        && output.symlink_metadata().is_ok()
    {
        return Err(messages::there_already(output));
    }
    let mut read = sources
        .into_iter()
        .map(|path| fs::read(path).map_err(|error| messages::file_failed(path, &error)));
    let mut next = || read.next().expect("one for each file");
    let (base, mine, theirs) = (next()?, next()?, next()?);
    let merged = folio_merge::merge(kind, &base, &mine, &theirs, takes);
    let merged = merged.map_err(|error| error.to_string())?;
    if let Some(output) = files.output {
        folio_package::write_file_checked(output, &merged.bytes, None)
            .map_err(|error| messages::file_failed(output, &error))?;
    }
    Ok(merged.report)
}

pub fn written(report: &Report) -> String {
    let text = serde_json::to_string_pretty(report).expect("plain values");
    text + "\n"
}
