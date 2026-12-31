use gpui_kit::SharedString;
use slide_powerpoint::{ImportLoss, ImportLossKind, Loss};

use super::Message;

pub(crate) fn powerpoint_import_loss(loss: &ImportLoss) -> SharedString {
    import_message(loss).render()
}

pub(crate) fn powerpoint_export_loss(loss: &Loss) -> SharedString {
    export_message(loss).render()
}

/// The names of the losses in the statistics.
pub(crate) fn powerpoint_import_key(loss: &ImportLoss) -> &'static str {
    import_message(loss).key
}

pub(crate) fn powerpoint_export_key(loss: &Loss) -> &'static str {
    export_message(loss).key
}

fn import_message(loss: &ImportLoss) -> Message<'_> {
    let numbers: Vec<_> = loss.slides.iter().map(usize::to_string).collect();
    let on_slides = |id| {
        Message::new(id)
            .arg("count", loss.slides.len())
            .arg("slides", numbers.join(", "))
    };
    match &loss.kind {
        ImportLossKind::Charts => on_slides("powerpoint-loss-charts"),
        ImportLossKind::Pictures => on_slides("powerpoint-loss-pictures"),
        ImportLossKind::Media => on_slides("powerpoint-loss-media"),
        ImportLossKind::Objects => on_slides("powerpoint-loss-objects"),
        ImportLossKind::Movement => on_slides("powerpoint-loss-movement"),
        ImportLossKind::Comments => Message::new("powerpoint-loss-comments"),
        ImportLossKind::Paper => Message::new("powerpoint-loss-paper"),
        ImportLossKind::Font(font, own) => Message::new("powerpoint-loss-font")
            .arg("font", font.as_str())
            .arg("own", *own),
    }
}

fn export_message(loss: &Loss) -> Message<'_> {
    match loss {
        Loss::Window(slide, name) => Message::new("powerpoint-export-window")
            .arg("slide", *slide)
            .arg("name", name.as_str()),
        Loss::Picture(slide, path) => Message::new("powerpoint-export-picture")
            .arg("slide", *slide)
            .arg("name", path.as_str()),
        Loss::Comments(count) => Message::new("powerpoint-export-comments").arg("count", *count),
    }
}
