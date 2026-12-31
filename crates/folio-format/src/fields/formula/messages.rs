use fluent_bundle::{FluentArgs, FluentBundle, FluentResource};

use super::FormulaError;

thread_local! {
    static CATALOG: FluentBundle<FluentResource> = {
        let mut bundle = FluentBundle::new(vec!["en-US".parse().expect("locale")]);
        bundle.set_use_isolating(false);
        let source = include_str!("../../../locales/en-US/formulas.ftl");
        bundle.add_resource(FluentResource::try_new(source.to_owned()).expect("Fluent syntax"))
            .expect("unique Fluent keys");
        bundle
    };
}

pub(super) fn text(key: &str, args: Option<&FluentArgs<'_>>) -> String {
    CATALOG.with(|bundle| {
        let pattern = bundle
            .get_message(key)
            .and_then(|message| message.value())
            .expect("formula translation");
        bundle
            .format_pattern(pattern, args, &mut Vec::new())
            .into_owned()
    })
}

pub(super) fn error(error: &FormulaError) -> String {
    let (key, name) = match error {
        FormulaError::Syntax(byte) => {
            let mut args = FluentArgs::new();
            args.set("byte", (byte + 1).to_string());
            return text("formula-syntax", Some(&args));
        }
        FormulaError::UnknownName(name) => ("formula-unknown-name", name),
        FormulaError::UnknownFunction(name) => ("formula-unknown-function", name),
        FormulaError::Arguments(name) => ("formula-arguments", name),
        FormulaError::Type(name) => ("formula-type", name),
        FormulaError::DivisionByZero => return text("formula-division-by-zero", None),
        FormulaError::Cycle(name) => ("formula-cycle", name),
        FormulaError::Range => return text("formula-range", None),
        FormulaError::Format(name) => ("formula-format", name),
    };
    let mut args = FluentArgs::new();
    args.set("name", name.as_str());
    text(key, Some(&args))
}
