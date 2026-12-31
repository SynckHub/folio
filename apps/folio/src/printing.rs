use std::io;

use fluent_bundle::FluentArgs;
use gpui_kit::{AppContext, Context, SharedString, Window};
use shell::printing::{PrintJob, Printable, Submission};

use crate::{diagnostics::file_diagnostic, l10n::tr_args, workspace::Workspace};

/// Laid-out documents as the shell prints them, one after the other.
pub(crate) struct Printout {
    pub layouts: Vec<folio_print::PrintLayout>,
    pdf: Vec<u8>,
}

impl Printout {
    /// The layout with a page of the whole, and which of its pages that is.
    fn at(&self, mut page: usize) -> (&folio_print::PrintLayout, usize) {
        for layout in &self.layouts {
            if page < layout.page_count() {
                return (layout, page);
            }
            page -= layout.page_count();
        }
        panic!("no such page")
    }
}

impl Printable for Printout {
    fn pdf_bytes(&self) -> io::Result<&[u8]> {
        Ok(&self.pdf)
    }

    fn page_size(&self, page: usize) -> (f32, f32) {
        let (layout, page) = self.at(page);
        layout.page_size(page)
    }

    fn page_count(&self) -> usize {
        let layouts = self.layouts.iter();
        layouts.map(folio_print::PrintLayout::page_count).sum()
    }
}

impl Workspace {
    pub(crate) fn print_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.printing {
            return;
        }
        if let Some((title, pages)) = self.sheet_for_print(window, cx) {
            return self.print(title, move || Ok(vec![pages.layout()?]), window, cx);
        }
        let Some(document) = self.tabs.active().map(|tab| tab.read(cx)) else {
            return;
        };
        let title = Self::folio_name(document).unwrap_or_else(|| document.title.clone());
        let text = document.text_kind();
        let resources = document.resource_loader(cx);
        let source = document.editor.read(cx).snapshot().text();
        let output = self.output_sources(document, cx);
        let layout = move || Ok(vec![output.pdf_layout(&source, &resources()?, text)?]);
        self.print(title, layout, window, cx);
    }

    pub(crate) fn print(
        &mut self,
        title: SharedString,
        layouts: impl FnOnce() -> io::Result<Vec<folio_print::PrintLayout>> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.printing = true;
        cx.notify();

        let preparation = cx.background_spawn(async move {
            let layouts = layouts()?;
            let pdf = folio_print::pdf_of(&layouts).map_err(io::Error::other)?;
            Ok::<_, io::Error>(PrintJob {
                title,
                document: Printout { layouts, pdf },
            })
        });
        cx.spawn_in(window, async move |entity, cx| {
            let result = match preparation.await {
                Ok(job) => match cx.update(|window, cx| begin_print(job, window, cx)) {
                    Ok(Ok(submission)) => submission.await,
                    Ok(Err(error)) => Err(error),
                    Err(_) => return,
                },
                Err(error) => Err(error),
            };
            let _ = entity.update(cx, |workspace, cx| {
                workspace.printing = false;
                if let Err(error) = result {
                    let mut args = FluentArgs::new();
                    args.set("error", file_diagnostic(&error).render().to_string());
                    workspace.status = Some(tr_args("print-job-error", &args));
                }
                cx.notify();
            });
        })
        .detach();
    }
}

fn begin_print(job: PrintJob<Printout>, window: &mut Window, cx: &gpui_kit::App) -> Submission {
    #[cfg(test)]
    if let Some(sink) = cx.try_global::<PrintSink>() {
        return (sink.0)(job, window, cx);
    }
    shell::printing::print(job, window, cx)
}

#[cfg(test)]
pub(crate) struct PrintSink(
    pub(crate) fn(PrintJob<Printout>, &mut Window, &gpui_kit::App) -> Submission,
);

#[cfg(test)]
impl gpui_kit::Global for PrintSink {}
