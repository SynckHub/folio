//! The printed pages of each open folio: the page numbers in the table of
//! contents and the page in the status bar.
use std::{collections::HashMap, path::Path, time::Duration};

use folio_package::FolioDocument;
use folio_print::PageMap;
use gpui_kit::*;

use crate::{
    documents::{TextKind, parts_on_paper},
    workspace::Workspace,
};

/// How long typing must rest before the folio is laid out again.
const REST: Duration = Duration::from_millis(500);

/// The page of each entry of the table of contents, from one, by the file that it is in.
type ContentsPages = HashMap<String, Vec<usize>>;

/// A layout's pages, and those of the table of contents.
type Layout = (PageMap, ContentsPages);

/// Where one folio's text falls on its pages, as of its last layout.
#[derive(Default)]
pub(crate) struct FolioPages {
    map: PageMap,
    contents: ContentsPages,
    edits: usize,
    refresh: Option<Task<()>>,
}

impl FolioPages {
    pub(crate) fn contents(&self) -> &ContentsPages {
        &self.contents
    }
}

impl Workspace {
    /// Lay the folio out in the background once typing rests. One layout runs
    /// at a time, so a long folio never queues up work.
    pub(crate) fn schedule_pages(&mut self, root: &Path, cx: &mut Context<Self>) {
        let pages = self.pages.entry(root.to_owned()).or_default();
        pages.edits += 1;
        if pages.refresh.is_some() {
            return;
        }
        let root = root.to_owned();
        pages.refresh = Some(cx.spawn(async move |workspace, cx| {
            loop {
                let edits = |workspace: &Self| workspace.pages.get(&root).map(|pages| pages.edits);
                let Ok(Some(before)) = workspace.read_with(cx, |workspace, _| edits(workspace))
                else {
                    return;
                };
                cx.background_executor().timer(REST).await;
                let Ok(layout) = workspace.update(cx, |workspace, cx| {
                    (edits(workspace) == Some(before))
                        .then(|| workspace.layout_pages(&root, cx))
                        .flatten()
                }) else {
                    return;
                };
                let found = match layout {
                    Some(layout) => layout.await,
                    None => None,
                };
                let Ok(done) = workspace.update(cx, |workspace, cx| {
                    let Some(pages) = workspace.pages.get_mut(&root) else {
                        return true;
                    };
                    if let Some((map, contents)) = found {
                        pages.map = map;
                        pages.contents = contents;
                    }
                    let done = pages.edits == before;
                    if done {
                        pages.refresh = None;
                    }
                    workspace.refresh_contents(&root, cx);
                    cx.notify();
                    done
                }) else {
                    return;
                };
                if done {
                    return;
                }
            }
        }));
    }

    fn layout_pages(&self, root: &Path, cx: &mut Context<Self>) -> Option<Task<Option<Layout>>> {
        let tab = self
            .tabs
            .entries()
            .iter()
            .find(|tab| tab.read(cx).folio_path().as_deref() == Some(root))?
            .read(cx);
        let output = self.output_sources(tab, cx);
        let resources = tab.resource_loader(cx);
        let source = tab.editor.read(cx).snapshot().text();
        Some(cx.background_spawn(async move {
            // A folio that cannot be laid out says why in the output.
            let resources = resources().ok()?;
            let layout = output.pdf_layout(&source, &resources, TextKind::Folio);
            let layout = layout.ok()?;
            let files = parts_on_paper(&resources).map(FolioDocument::file);
            let files: Vec<_> = files.collect();
            let mut contents = ContentsPages::new();
            for (entry, page) in layout.contents() {
                if let Some(file) = files.get(entry.part) {
                    let pages = contents.entry((*file).to_owned()).or_default();
                    pages.push(*page);
                }
            }
            Some((layout.page_map(), contents))
        }))
    }

    /// Lay out the open folio at once, before the capture's only frame.
    #[cfg(debug_assertions)]
    pub(crate) fn stage_pages_capture(&mut self, cx: &mut Context<Self>) {
        let root = self.tabs.active().and_then(|tab| tab.read(cx).folio_path());
        if let Some(root) = root
            && let Some(layout) = self.layout_pages(&root, cx)
            && let Some((map, contents)) = cx.foreground_executor().block_on(layout)
        {
            let pages = self.pages.entry(root.clone()).or_default();
            pages.map = map;
            pages.contents = contents;
            self.refresh_contents(&root, cx);
        }
    }
}
