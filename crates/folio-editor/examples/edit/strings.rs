pub struct Strings {
    pub title: &'static str,
    pub usage: &'static str,
    pub open_error: &'static str,
    pub save_error: &'static str,
    pub window_error: &'static str,
}

pub const EN: Strings = Strings {
    title: "Folio Editor",
    usage: "Usage: cargo run -p folio-editor --example edit -- <path>",
    open_error: "Could not open",
    save_error: "Could not save",
    window_error: "Could not open the editor window",
};
