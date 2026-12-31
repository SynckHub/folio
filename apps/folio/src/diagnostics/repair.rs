use folio_package::{Damage, Harm, Thing};
use gpui_kit::SharedString;

use super::Message;

/// What is not as it was in a repaired folio.
pub(crate) fn damage(damage: &Damage) -> SharedString {
    let (thing, harm) = match damage {
        Damage::List => return Message::new("repair-list").render(),
        Damage::Fields(names) if names.is_empty() => {
            return Message::new("repair-fields").render();
        }
        Damage::Fields(names) => {
            return Message::new("repair-fields-lost")
                .arg("names", names.join(", "))
                .render();
        }
        Damage::In(thing, harm) => (thing, harm),
    };
    let thing = match thing {
        Thing::Part(name) | Thing::File(name) => name.clone().into(),
        Thing::Comments(name) => Message::new("repair-comments")
            .arg("name", name.as_str())
            .render(),
        Thing::Answers(name) => Message::new("repair-answers")
            .arg("name", name.as_str())
            .render(),
        Thing::Picture(name) => Message::new("repair-picture")
            .arg("name", name.as_str())
            .render(),
    };
    let message = match harm {
        Harm::Mended => Message::new("repair-mended"),
        Harm::Wrong(Some(line)) => Message::new("repair-wrong-line").arg("line", *line),
        Harm::Wrong(None) => Message::new("repair-wrong"),
        Harm::Cut => Message::new("repair-cut"),
        Harm::Lost => Message::new("repair-lost"),
        Harm::Unlisted => Message::new("repair-unlisted"),
        Harm::Twice => Message::new("repair-twice"),
    };
    message.arg("thing", thing.as_ref()).render()
}
