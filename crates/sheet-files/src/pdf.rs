//! The text of a PDF, as the PDF reader selects it.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use pdfcraft_render::{
    OpenError, PageRenderer, RenderConfig, RenderRequest, RequestKind, check_pages, looks_like_pdf,
};

use crate::{MAX_TEXT, Read, messages};

pub fn read(name: &str, bytes: Vec<u8>, stop: &AtomicBool) -> Result<Read, String> {
    if !looks_like_pdf(&bytes) {
        return Err(messages::no_pdf(name));
    }
    let bytes = Arc::new(bytes);
    let mut renderer = PageRenderer::new(Arc::clone(&bytes), RenderConfig::default());
    let count = renderer.page_count();
    if count == 0 {
        // The renderer does not say why it has no pages.
        return Err(match check_pages(bytes, None, 1) {
            Err(OpenError::NeedsPassword | OpenError::WrongPassword) => messages::locked(name),
            Err(OpenError::Unsupported(_)) => messages::unsupported_lock(name),
            _ => messages::damaged(name),
        });
    }
    let mut pages = Vec::new();
    let (mut without, mut cut, mut failed) = (Vec::new(), Vec::new(), Vec::new());
    let mut length = 0;
    for page in 0..count {
        if stop.load(Ordering::Relaxed) {
            return Err(messages::slow(name));
        }
        let rendered = renderer.render(RenderRequest {
            page,
            kind: RequestKind::Text,
            scale: 1.,
            ..Default::default()
        });
        let text = match rendered.text {
            Some(text) => {
                if text.truncated {
                    cut.push(page + 1);
                }
                let text = text.plain_text();
                if text.trim().is_empty() {
                    without.push(page + 1);
                }
                text
            }
            None => {
                failed.push(page + 1);
                String::new()
            }
        };
        length += text.len();
        if length > MAX_TEXT {
            return Err(messages::long_text(name));
        }
        pages.push(text);
    }
    if failed.len() == count {
        return Err(messages::damaged(name));
    }
    if without.len() + failed.len() == count {
        return Err(messages::scanned(name));
    }
    let mut notes = Vec::new();
    for (pages, say) in [
        (
            without,
            messages::pages_without_text as fn(&[usize]) -> String,
        ),
        (cut, messages::pages_cut),
        (failed, messages::pages_failed),
    ] {
        if !pages.is_empty() {
            notes.push(say(&pages));
        }
    }
    Ok((pages, notes))
}
