//! The entries of a folio that are JSON: its list of parts, its fields, and those of the version
//! that changes are shown against. Two people can change different members of one.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use folio_format::{Fields, SETTINGS, field_of};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::folio::TRACKED;

/// One entry, with the bytes that it has in the package.
#[derive(Clone, Debug, PartialEq)]
pub struct Json {
    value: Arc<Value>,
    bytes: Arc<[u8]>,
}

/// What differs between two states of an entry, by the names of its members and by the `id` of
/// what is in its lists.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JsonChange {
    New(Value),
    Gone,
    Do(Vec<JsonEdit>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JsonEdit {
    /// Gives a member this value. A new one goes after the member `after`, or first.
    Set {
        at: Vec<String>,
        value: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
    },
    Remove {
        at: Vec<String>,
    },
    /// The order of the members of `at`.
    Order {
        at: Vec<String>,
        keys: Vec<String>,
    },
}

/// How deep the members of an entry are apart from each other. A field is one value: half of
/// one person's and half of another's would be none.
fn depth(entry: &str) -> usize {
    match is_fields(entry) {
        true => 1,
        false => usize::MAX,
    }
}

fn is_fields(entry: &str) -> bool {
    Fields::is_entry(entry.strip_prefix(TRACKED).unwrap_or(entry))
}

/// Whether two people can begin this entry at the same time, and it then has what both put in.
fn is_shared_from_the_start(entry: &str) -> bool {
    Fields::is_entry(entry) && entry != SETTINGS
}

impl JsonChange {
    /// How deep the members are that it is about.
    pub(crate) fn depth(&self) -> usize {
        let Self::Do(edits) = self else {
            return 0;
        };
        let depths = edits.iter().map(|edit| match edit {
            JsonEdit::Set { at, .. } | JsonEdit::Remove { at } | JsonEdit::Order { at, .. } => {
                at.len()
            }
        });
        depths.max().unwrap_or(0)
    }
}

impl Json {
    pub fn read(bytes: &[u8]) -> Option<Self> {
        Some(Self {
            value: Arc::new(serde_json::from_slice(bytes).ok()?),
            bytes: bytes.into(),
        })
    }

    pub fn new(value: Value) -> Self {
        let mut bytes = serde_json::to_vec_pretty(&value).expect("any value can be written");
        bytes.push(b'\n');
        Self {
            value: Arc::new(value),
            bytes: bytes.into(),
        }
    }

    pub fn value(&self) -> &Value {
        &self.value
    }

    pub fn bytes(&self) -> &Arc<[u8]> {
        &self.bytes
    }

    /// The fields after a change of others, for those that somebody can come back to.
    pub(crate) fn follow_fields(
        fields: &Fields,
        changes: &BTreeMap<String, JsonChange>,
    ) -> Option<Fields> {
        let mut files: BTreeMap<String, Self> = (fields.entries())
            .filter_map(|(name, bytes)| Some((name, Self::read(&bytes)?)))
            .collect();
        for (name, change) in changes.iter().filter(|(name, _)| Fields::is_entry(name)) {
            match Self::changed(name, files.get(name), change) {
                Some(json) => drop(files.insert(name.clone(), json)),
                None => drop(files.remove(name)),
            }
        }
        let files = files
            .iter()
            .map(|(name, json)| (name.as_str(), &*json.bytes));
        Fields::from_entries(files).ok()
    }

    /// What differs between the settings and the fields of a state and others.
    pub(crate) fn fields_since(
        state: &BTreeMap<String, Self>,
        new: &Fields,
    ) -> BTreeMap<String, JsonChange> {
        let new: BTreeMap<String, Self> = (new.entries())
            .filter_map(|(name, bytes)| Some((name, Self::read(&bytes)?)))
            .collect();
        let old = state.keys().filter(|name| Fields::is_entry(name));
        let names: BTreeSet<&String> = old.chain(new.keys()).collect();
        let changes = names.into_iter().filter_map(|name| {
            let change = Self::difference(name, state.get(name), new.get(name))?;
            Some((name.clone(), change))
        });
        changes.collect()
    }

    pub fn difference(entry: &str, old: Option<&Self>, new: Option<&Self>) -> Option<JsonChange> {
        match (old, new) {
            (Some(old), Some(new))
                if old.value != new.value || !same_order(&old.value, &new.value) =>
            {
                let mut edits = Vec::new();
                compare(&old.value, &new.value, &[], depth(entry), &mut edits);
                Some(JsonChange::Do(edits))
            }
            (None, Some(new)) if is_shared_from_the_start(entry) => {
                let mut edits = Vec::new();
                let nothing = Value::Object(Map::new());
                compare(&nothing, &new.value, &[], depth(entry), &mut edits);
                Some(JsonChange::Do(edits))
            }
            (None, Some(new)) => Some(JsonChange::New((*new.value).clone())),
            (Some(_), None) => Some(JsonChange::Gone),
            _ => None,
        }
    }

    /// The entry after a change. What it is about can be gone.
    pub fn changed(entry: &str, old: Option<&Self>, change: &JsonChange) -> Option<Self> {
        match (change, old) {
            (JsonChange::Gone, _) => None,
            (JsonChange::New(value), None) => Some(Self::new(value.clone())),
            // Two people began the same, such as tracking changes: the first one did it.
            (JsonChange::New(_), Some(old)) => Some(old.clone()),
            (JsonChange::Do(edits), None) => {
                let is_said = |edit: &JsonEdit| matches!(edit, JsonEdit::Set { .. });
                let is_there = edits.is_empty() || edits.iter().any(is_said);
                let nothing = Self::new(Value::Object(Map::new()));
                (is_shared_from_the_start(entry) && is_there)
                    .then(|| Self::changed(entry, Some(&nothing), change))
                    .flatten()
            }
            (JsonChange::Do(edits), Some(old)) => {
                let mut value = (*old.value).clone();
                for edit in edits {
                    make(&mut value, edit);
                }
                if value == *old.value && same_order(&value, &old.value) {
                    return Some(old.clone());
                }
                let own = is_fields(entry)
                    .then(|| old.with_fields(entry, edits))
                    .flatten();
                let own = own.filter(|new| *new.value == value && same_order(&new.value, &value));
                Some(own.unwrap_or_else(|| Self::new(value)))
            }
        }
    }

    /// The fields that nobody changed keep their bytes.
    fn with_fields(&self, entry: &str, edits: &[JsonEdit]) -> Option<Self> {
        let entry = entry.strip_prefix(TRACKED).unwrap_or(entry);
        let mut fields = Fields::from_entries([(entry, &*self.bytes)]).ok()?;
        for edit in edits {
            match edit {
                JsonEdit::Set { at, value, .. } => {
                    let value = serde_json::from_value(value.clone()).ok()?;
                    fields
                        .set_field(&field_of(entry, at.first()?), value)
                        .ok()?;
                }
                JsonEdit::Remove { at } => drop(fields.remove(&field_of(entry, at.first()?))),
                JsonEdit::Order { .. } => return None,
            }
        }
        let mut files = fields.entries();
        Self::read(&files.find(|(name, _)| name == entry)?.1)
    }
}

/// `==` says nothing about the order of members.
fn same_order(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|((x, a), (y, b))| x == y && same_order(a, b))
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_order(a, b))
        }
        _ => true,
    }
}

/// The members of an object, or of a list in which each has its own `id`.
fn members(value: &Value) -> Option<Vec<(&str, &Value)>> {
    match value {
        Value::Object(members) => Some(members.iter().map(|(key, v)| (&**key, v)).collect()),
        Value::Array(list) => {
            let members: Option<Vec<_>> = list
                .iter()
                .map(|value| Some((value.get("id")?.as_str()?, value)))
                .collect();
            let members = members?;
            let mut keys: Vec<&str> = members.iter().map(|(key, _)| *key).collect();
            keys.sort_unstable();
            keys.dedup();
            (keys.len() == members.len() && !keys.is_empty()).then_some(members)
        }
        _ => None,
    }
}

fn compare(old: &Value, new: &Value, at: &[String], depth: usize, edits: &mut Vec<JsonEdit>) {
    if old == new && same_order(old, new) {
        return;
    }
    let is_same_kind = old.is_object() == new.is_object();
    let (Some(was), Some(now), true) = (members(old), members(new), is_same_kind && depth > 0)
    else {
        edits.push(JsonEdit::Set {
            at: at.to_vec(),
            value: new.clone(),
            after: None,
        });
        return;
    };
    let with = |key: &str| {
        let mut path = at.to_vec();
        path.push(key.to_owned());
        path
    };
    let find = |all: &[(&str, &Value)], key: &str| all.iter().any(|(other, _)| *other == key);
    let mut order: Vec<&str> = Vec::new();
    for (key, _) in &was {
        match find(&now, key) {
            true => order.push(key),
            false => edits.push(JsonEdit::Remove { at: with(key) }),
        }
    }
    let mut after: Option<&str> = None;
    for (key, value) in &now {
        match was.iter().find(|(other, _)| other == key) {
            Some((_, old)) => compare(old, value, &with(key), depth - 1, edits),
            None => {
                edits.push(JsonEdit::Set {
                    at: with(key),
                    value: (*value).clone(),
                    after: after.map(str::to_owned),
                });
                let place = after.and_then(|after| order.iter().position(|key| *key == after));
                order.insert(place.map_or(0, |place| place + 1), key);
            }
        }
        after = Some(key);
    }
    if !order.iter().copied().eq(now.iter().map(|(key, _)| *key)) {
        edits.push(JsonEdit::Order {
            at: at.to_vec(),
            keys: now.iter().map(|(key, _)| (*key).to_owned()).collect(),
        });
    }
}

/// The value at a place, if it is there.
fn at<'a>(mut value: &'a mut Value, path: &[String]) -> Option<&'a mut Value> {
    for key in path {
        value = match value {
            Value::Object(members) => members.get_mut(key)?,
            Value::Array(list) => {
                let mut list = list.iter_mut();
                list.find(|value| value.get("id").and_then(Value::as_str) == Some(key))?
            }
            _ => return None,
        };
    }
    Some(value)
}

fn make(value: &mut Value, edit: &JsonEdit) {
    match edit {
        JsonEdit::Set {
            at: path,
            value: new,
            after,
        } => {
            let Some((key, holder)) = path.split_last() else {
                *value = new.clone();
                return;
            };
            if let Some(there) = at(value, path) {
                *there = new.clone();
                return;
            }
            match at(value, holder) {
                Some(Value::Object(members)) => {
                    let place = after.as_ref().and_then(|after| place_in(members, after));
                    let place = match after {
                        Some(_) => place.map_or(members.len(), |place| place + 1),
                        None => 0,
                    };
                    members.shift_insert(place, key.clone(), new.clone());
                }
                Some(Value::Array(list)) => {
                    let is = |value: &Value, id: &str| value["id"].as_str() == Some(id);
                    let place = match after {
                        Some(after) => {
                            let place = list.iter().position(|value| is(value, after));
                            place.map_or(list.len(), |place| place + 1)
                        }
                        None => 0,
                    };
                    list.insert(place, new.clone());
                }
                _ => {}
            }
        }
        JsonEdit::Remove { at: path } => {
            let Some((key, holder)) = path.split_last() else {
                return;
            };
            match at(value, holder) {
                Some(Value::Object(members)) => drop(members.shift_remove(key)),
                Some(Value::Array(list)) => {
                    list.retain(|value| value.get("id").and_then(Value::as_str) != Some(key));
                }
                _ => {}
            }
        }
        JsonEdit::Order { at: path, keys } => {
            // What somebody else added stays after what it stood after.
            let place = |key: &str| keys.iter().position(|other| other == key);
            match at(value, path) {
                Some(Value::Object(members)) => {
                    let all = std::mem::take(members).into_iter().collect();
                    *members = in_order(all, |(key, _)| place(key)).into_iter().collect();
                }
                Some(Value::Array(list)) => {
                    let all = std::mem::take(list);
                    *list = in_order(all, |value| place(value.get("id")?.as_str()?));
                }
                _ => {}
            }
        }
    }
}

fn place_in(members: &Map<String, Value>, key: &str) -> Option<usize> {
    members.keys().position(|other| other == key)
}

/// Puts the ones that have a place in its order. Each of the others stays behind the one that it
/// stood behind.
fn in_order<T>(all: Vec<T>, place: impl Fn(&T) -> Option<usize>) -> Vec<T> {
    let mut first = Vec::new();
    let mut groups: Vec<(usize, Vec<T>)> = Vec::new();
    for one in all {
        match (place(&one), groups.last_mut()) {
            (Some(place), _) => groups.push((place, vec![one])),
            (None, Some((_, group))) => group.push(one),
            (None, None) => first.push(one),
        }
    }
    groups.sort_by_key(|(place, _)| *place);
    first.extend(groups.into_iter().flat_map(|(_, group)| group));
    first
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A calculation takes what it is given in the order of its inputs.
    #[test]
    fn another_order_of_inputs_is_a_change() {
        let entry = "fields/price.json";
        let of = |inputs: &str| {
            let text = format!(
                r#"{{"late":{{"type":"number","inputs":{{{inputs}}},"formula":"days * rate"}}}}"#
            );
            Json::read(text.as_bytes()).unwrap()
        };
        let old = of(r#""days":"number","rate":"percent""#);
        let new = of(r#""rate":"percent","days":"number""#);
        let change = Json::difference(entry, Some(&old), Some(&new)).unwrap();
        let there = Json::changed(entry, Some(&old), &change).unwrap();
        assert!(same_order(&there.value, &new.value));
    }
}
