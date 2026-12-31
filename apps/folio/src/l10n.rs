use fluent_bundle::FluentArgs;
use gpui_kit::SharedString;
use shell::l10n::Catalogue;

pub(crate) use shell::l10n::{key, short_date};

const EN_US: &str = include_str!("../locales/en-US/folio.ftl");

thread_local! {
    /// The shell's strings and Folio's, in one bundle.
    static CATALOG: Catalogue = Catalogue::new(&[shell::l10n::EN_US, EN_US]);
}

pub(crate) fn tr(key: &str) -> SharedString {
    CATALOG.with(|catalogue| catalogue.translate(key, None))
}

pub(crate) fn tr_args(key: &str, args: &FluentArgs<'_>) -> SharedString {
    CATALOG.with(|catalogue| catalogue.translate(key, Some(args)))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use shell::l10n::{References, defined_keys};

    use super::{CATALOG, EN_US};

    #[test]
    fn folio_catalogue_matches_production_references() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut references = References::scan(
            &root,
            &[
                "config_error",
                "setting_row",
                "empty",
                "review_error",
                "Message::new",
                "ExchangeNotice::new",
            ],
        );
        references.strings.extend(
            crate::commands::MENUS
                .iter()
                .map(|(key, _)| (*key).to_owned()),
        );
        let defined = defined_keys(EN_US);
        let available = defined
            .union(&defined_keys(shell::l10n::EN_US))
            .cloned()
            .collect();
        references.check(&defined, &available);
        CATALOG.with(|catalogue| assert!(defined.iter().all(|key| catalogue.has(key))));
    }
}
