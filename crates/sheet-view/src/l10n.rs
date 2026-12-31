use fluent_bundle::FluentArgs;
use gpui_kit::SharedString;
use shell::l10n::Catalogue;

const EN_US: &str = include_str!("../locales/en-US/sheet.ftl");

thread_local! {
    /// The shell's strings and those of a sheet, in one bundle.
    static CATALOGUE: Catalogue = Catalogue::new(&[shell::l10n::EN_US, EN_US]);
}

pub(crate) fn tr(key: &str) -> SharedString {
    CATALOGUE.with(|catalogue| catalogue.translate(key, None))
}

pub(crate) fn tr_args(key: &str, args: &FluentArgs<'_>) -> SharedString {
    CATALOGUE.with(|catalogue| catalogue.translate(key, Some(args)))
}

/// A text with one value in it.
pub(crate) fn tr_with(
    key: &str,
    name: &'static str,
    value: impl std::fmt::Display,
) -> SharedString {
    let mut args = FluentArgs::new();
    args.set(name, value.to_string());
    tr_args(key, &args)
}

/// A text that depends on how many there are.
pub(crate) fn tr_count(key: &str, count: usize) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("count", count);
    tr_args(key, &args)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use shell::l10n::{References, defined_keys};

    use super::{CATALOGUE, EN_US};

    #[test]
    fn the_catalogue_has_what_a_sheet_says() {
        let defined = defined_keys(EN_US);
        let available = defined
            .union(&defined_keys(shell::l10n::EN_US))
            .cloned()
            .collect();
        let mut references = References::scan(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &["tr_with", "edit", "line", "lines"],
        );
        // The titles of the groups in the help with functions.
        let groups = include_str!("../locales/en-US/functions.txt").lines();
        let groups = groups.filter_map(|line| line.strip_prefix("# "));
        references.calls.extend(groups.map(str::to_owned));
        references.check(&defined, &available);
        CATALOGUE.with(|catalogue| assert!(defined.iter().all(|key| catalogue.has(key))));
    }
}
