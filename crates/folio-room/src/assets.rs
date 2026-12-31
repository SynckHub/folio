//! Two people can add different pictures under one name at the same time. The later one gets another
//! name, and so does all that points at it.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::folio::{Blob, Change, case_key};

const ASSETS: &str = "assets/";

type Blobs = BTreeMap<String, Blob>;

/// The names that differ after what others did, with the new ones.
pub(crate) fn renamed(
    base: &Blobs,
    mine: &BTreeMap<String, Option<Blob>>,
    now: &Blobs,
) -> Vec<(String, String)> {
    let mut names = Vec::new();
    for (name, blob) in mine {
        // One that is still there only gets other contents.
        let is_there = base.contains_key(name) && now.contains_key(name);
        let Some(blob) = blob.as_ref().filter(|_| !is_there) else {
            continue;
        };
        let key = case_key(name);
        let theirs = in_assets(now).find(|(other, _)| case_key(other) == key);
        match theirs {
            Some((other, there)) if there == blob && other != name => {
                names.push((name.clone(), other.clone()));
            }
            Some((_, there)) if there != blob => {
                let to = named(name, blob);
                let key = case_key(&to);
                // The same picture can have that name already, also in this very change.
                let own = mine.iter().filter(|(_, blob)| blob.is_some());
                let there = in_assets(now).map(|(other, _)| other);
                let mut there = there.chain(own.map(|(other, _)| other));
                let known = there.find(|other| case_key(other) == key);
                names.push((name.clone(), known.cloned().unwrap_or(to)));
            }
            _ => {}
        }
    }
    // One that got another name before, for what was done after it.
    for (name, blob) in in_assets(base) {
        if mine.contains_key(name) || now.get(name) == Some(blob) {
            continue;
        }
        let key = case_key(&named(name, blob));
        let is_it = |(other, there): &(&String, &Blob)| *there == blob && case_key(other) == key;
        names.extend(
            in_assets(now)
                .find(is_it)
                .map(|(to, _)| (name.clone(), to.clone())),
        );
    }
    names
}

/// The change with the new names.
pub(crate) fn with_names(change: &Change, names: &[(String, String)], now: &Blobs) -> Change {
    if names.is_empty() {
        return change.clone();
    }
    let mut change = change.clone();
    let mut blobs = std::mem::take(&mut change.blobs);
    for (from, to) in names {
        if let Some(blob) = blobs.remove(from)
            && blob.as_ref() != now.get(to)
        {
            blobs.insert(to.clone(), blob);
        }
    }
    // The words that a comment is about follow from the text.
    let threads = std::mem::take(&mut change.threads);
    let mut json = serde_json::to_value(&change).expect("plain values");
    replace(&mut json, names);
    let mut change: Change = serde_json::from_value(json).expect("only words in it differ");
    change.blobs = blobs;
    change.threads = threads;
    change
}

fn in_assets(blobs: &Blobs) -> impl Iterator<Item = (&String, &Blob)> {
    let from = blobs.range(ASSETS.to_owned()..);
    from.take_while(|(name, _)| name.starts_with(ASSETS))
}

fn named(name: &str, blob: &Blob) -> String {
    let at = name.rfind('.').filter(|at| *at > ASSETS.len());
    let (stem, extension) = name.split_at(at.unwrap_or(name.len()));
    // A name in a package can have 255 bytes.
    let stem = &stem[..stem.floor_char_boundary(200)];
    format!("{stem}-{}{extension}", &blob.hash[..8])
}

fn replace(json: &mut Value, names: &[(String, String)]) {
    match json {
        Value::String(text) => {
            for (from, to) in names {
                *text = pointed(text, from, to);
                // As a document writes it.
                let escaped = |name: &str| name.replace('(', "\\(").replace(')', "\\)");
                if from.contains(['(', ')']) {
                    *text = pointed(text, &escaped(from), &escaped(to));
                }
            }
        }
        Value::Array(all) => all.iter_mut().for_each(|one| replace(one, names)),
        Value::Object(all) => all.values_mut().for_each(|one| replace(one, names)),
        _ => {}
    }
}

/// The text with another name where the whole name is this.
fn pointed(text: &str, from: &str, to: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(from) {
        let (before, after) = (&rest[..at], &rest[at + from.len()..]);
        // After `assets/plan`, a full stop can be the end of a sentence or go on with `.png`.
        let next = after.strip_prefix('.').unwrap_or(after);
        let goes_on = after.starts_with(['-', '_']) || next.starts_with(char::is_alphanumeric);
        let is_whole = !before.ends_with(char::is_alphanumeric) && !goes_on;
        out.push_str(before);
        out.push_str(if is_whole { to } else { from });
        rest = after;
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_names_get_the_new_one() {
        let names = [
            ("assets/plan".to_owned(), "assets/plan-1f".to_owned()),
            ("assets/a (1).png".into(), "assets/a (1)-2f.png".into()),
        ];
        let text = "![a](assets/plan) ![b](assets/plan.png) ![c](assets/plan-2) ![d](assets/a \\(1\\).png) see assets/plan.";
        let mut json = Value::from(text);
        replace(&mut json, &names);
        assert_eq!(
            json,
            "![a](assets/plan-1f) ![b](assets/plan.png) ![c](assets/plan-2) ![d](assets/a \\(1\\)-2f.png) see assets/plan-1f."
        );
    }
}
