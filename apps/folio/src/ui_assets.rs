use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

pub(crate) use shell::icons::{
    COLOR_BOOK, COLOR_DOCUMENT, COLOR_DOCUMENT_TEXT, COLOR_FIELDS, COLOR_FILES, COLOR_FOLDER,
    COLOR_FOLDER_OPEN, COLOR_FOLIO, COLOR_IMAGE, COLOR_SLIDES, COLOR_SYNCKHUB, COLOR_TABLE,
    COLOR_TEMPLATE, regular,
};

pub(crate) struct FolioAssets;

impl AssetSource for FolioAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(shell::icons::load(path))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(shell::icons::list(path).collect())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui_kit::SvgRenderer;

    use super::*;
    use crate::commands::Command;

    #[test]
    fn all_folio_icon_paths_resolve_to_valid_svgs() {
        let assets = FolioAssets;
        let renderer = SvgRenderer::new(Arc::new(FolioAssets));
        let paths = assets.list("").unwrap();
        for path in &paths {
            let bytes = assets.load(path).unwrap().expect(path);
            renderer
                .parse_svg(&bytes)
                .unwrap_or_else(|error| panic!("{path}: {error}"));
        }
        for glyph in Command::ALL.iter().filter_map(|command| command.glyph()) {
            assert!(paths.iter().any(|path| path.as_str() == glyph), "{glyph}");
        }
    }
}
