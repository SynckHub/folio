//! What differs between two looks. Each attribute is by itself: one person can make a cell bold
//! while another one colors it.

use serde::{Deserialize, Serialize};
use sheet_format::{Attribute, Emphasis, Look, ONLY_MARKS};

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct LookPatch {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub set: Vec<(String, String)>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub gone: Vec<String>,
    /// The number format is only the one that a number shows by how it is written.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub spelled: bool,
    /// Marks around the words, that come and that go.
    #[serde(skip_serializing_if = "is_none")]
    pub on: u8,
    #[serde(skip_serializing_if = "is_none")]
    pub off: u8,
    /// All the words that say nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unknown: Option<Vec<String>>,
}

fn is_none(marks: &u8) -> bool {
    *marks == 0
}

impl LookPatch {
    /// What makes the second look of the first one.
    pub fn between(from: &Look, to: &Look) -> Self {
        let mut patch = Self::default();
        let mut said = Emphasis::NONE;
        for (attribute, value) in to.iter() {
            let is_spelled = attribute == Attribute::Format && to.has_spelled_format();
            let was_spelled = attribute == Attribute::Format && from.has_spelled_format();
            if from.get(attribute) != Some(value) || is_spelled != was_spelled {
                patch.set.push((attribute.name().into(), value.into()));
                patch.spelled |= is_spelled;
                said |= attribute.emphasis();
            }
        }
        let gone = from.iter().filter(|(a, _)| to.get(*a).is_none());
        patch.gone = gone.map(|(attribute, _)| attribute.name().into()).collect();
        let (from_marks, to_marks) = (from.marks(), to.marks());
        patch.on = (to_marks - (from_marks - said)).bits();
        let gone = Attribute::of_words(Emphasis::ALL).filter(|a| to.get(*a).is_none());
        let gone = gone.fold(said, |all, attribute| all | attribute.emphasis());
        patch.off = (from_marks - to_marks - gone).bits();
        if from.unknown() != to.unknown() {
            patch.unknown = Some(to.unknown().to_vec());
        }
        patch
    }

    /// All of a look.
    pub fn whole(look: &Look) -> Self {
        Self::between(&Look::default(), look)
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn apply(&self, look: &mut Look) {
        for (name, value) in &self.set {
            let Some(attribute) = Attribute::named(name) else {
                continue;
            };
            if look.try_set(attribute, value).is_ok()
                && attribute == Attribute::Format
                && self.spelled
            {
                let format = look.get(attribute).unwrap_or_default().to_owned();
                look.set_spelled_format(&format);
            }
        }
        for attribute in self.gone.iter().filter_map(|name| Attribute::named(name)) {
            look.remove(attribute);
        }
        let off = Emphasis::from_bits(self.off) & look.marks();
        for attribute in Attribute::of_words(off) {
            // It is bold still, but not by the marks.
            if let Some(value) = look.get(attribute).map(str::to_owned) {
                look.set(attribute, &value);
            }
        }
        look.unmark(off & ONLY_MARKS);
        look.mark(Emphasis::from_bits(self.on));
        if let Some(unknown) = &self.unknown {
            look.take_unknown();
            look.add_unknown(unknown);
        }
    }

    pub fn look(&self) -> Look {
        let mut look = Look::default();
        self.apply(&mut look);
        look
    }

    /// Without what the other one says something about.
    pub fn without(&mut self, other: &Self) {
        let is_said = |name: &String| {
            other.gone.contains(name) || other.set.iter().any(|(there, _)| there == name)
        };
        self.set.retain(|(name, _)| !is_said(name));
        self.gone.retain(|name| !is_said(name));
        let marks = other.on | other.off;
        self.on &= !marks;
        self.off &= !marks;
        if other.unknown.is_some() {
            self.unknown = None;
        }
    }

    /// Only the attributes for which this holds.
    pub fn only(&self, keep: impl Fn(Attribute) -> bool) -> Self {
        let is_kept = |name: &str| Attribute::named(name).is_some_and(&keep);
        let mut patch = self.clone();
        patch.set.retain(|(name, _)| is_kept(name));
        patch.gone.retain(|name| is_kept(name));
        patch
    }
}
