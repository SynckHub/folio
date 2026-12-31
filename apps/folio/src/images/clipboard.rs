use data_url::DataUrl;
use folio_editor::RichText;
use folio_format::clipboard::{PastedPicture, rtf_pictures};
use gpui_kit::{ClipboardEntry, ExternalPaths, Image, ImageFormat};
use html5ever::{
    tendril::StrTendril,
    tokenizer::{BufferQueue, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer},
};
use shell::clipboard;
use url::Url;

pub(crate) fn picture(text: Option<&str>) -> Option<ClipboardEntry> {
    #[cfg(target_os = "macos")]
    if let Some(image) = clipboard::image() {
        return Some(image);
    }
    let html = clipboard::html();
    picture_from_text(text, html.as_ref().map(|html| html.fragment.as_str()))
}

pub(crate) fn rich_text() -> Option<RichText> {
    let html = clipboard::html().map(|html| RichText::Html {
        fragment: html.fragment,
        context: html.context,
        source_url: html.source_url,
    });
    html.or_else(|| clipboard::rtf().map(RichText::Rtf))
}

pub(crate) fn picture_from_text(text: Option<&str>, html: Option<&str>) -> Option<ClipboardEntry> {
    html.and_then(html_picture)
        .or_else(|| text.and_then(|text| file_picture(text).or_else(|| html_picture(text))))
}

/// The bytes of the pictures in a paste, or none where they cannot be read.
pub(crate) fn picture_bytes(pictures: &[PastedPicture]) -> Vec<Option<Vec<u8>>> {
    read_pictures(pictures, clipboard::rtf)
}

/// Word names temporary files in its HTML, which belong to Word, and gives the
/// same pictures in its RTF.
fn read_pictures(
    pictures: &[PastedPicture],
    rtf: impl FnOnce() -> Option<Vec<u8>>,
) -> Vec<Option<Vec<u8>>> {
    let is_file = |picture: &&PastedPicture| matches!(picture, PastedPicture::Address(address) if !is_data(address));
    let files = pictures.iter().filter(is_file).count();
    let embedded = (files > 0)
        .then(rtf)
        .flatten()
        .map(|bytes| rtf_pictures(&bytes))
        .filter(|embedded| embedded.len() == files);
    let mut embedded = embedded.map(Vec::into_iter);
    pictures
        .iter()
        .map(|picture| match picture {
            PastedPicture::Bytes(bytes) => Some(bytes.clone()),
            PastedPicture::Address(address) if is_data(address) => {
                Some(DataUrl::process(address).ok()?.decode_to_vec().ok()?.0)
            }
            PastedPicture::Address(address) => match &mut embedded {
                Some(embedded) => embedded.next(),
                None => match file_picture(address)? {
                    ClipboardEntry::ExternalPaths(paths) => std::fs::read(&paths.paths()[0]).ok(),
                    _ => None,
                },
            },
        })
        .collect()
}

fn is_data(address: &str) -> bool {
    address
        .get(..5)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:"))
}

fn file_picture(text: &str) -> Option<ClipboardEntry> {
    let text = text.trim();
    if !text.get(..5)?.eq_ignore_ascii_case("file:") || text.chars().any(char::is_control) {
        return None;
    }
    let url = Url::parse(text).ok()?;
    // In particular, do not open a UNC path supplied through a file URL.
    if url.host().is_some() {
        return None;
    }
    let path = url.to_file_path().ok()?;
    (super::is_picture_path(&path) && path.is_file())
        .then(|| ClipboardEntry::ExternalPaths(ExternalPaths([path].into_iter().collect())))
}

fn html_picture(html: &str) -> Option<ClipboardEntry> {
    let html = html.trim_start();
    if !html.starts_with('<') {
        return None;
    }
    let mut buffer = BufferQueue::default();
    buffer.push_back(StrTendril::from(html));
    let mut tokenizer = Tokenizer::new(SingleImage::default(), Default::default());
    let _ = tokenizer.feed(&mut buffer);
    tokenizer.end();
    let SingleImage { src, other_content } = tokenizer.sink;
    let src = src.filter(|_| !other_content)?;
    if let Some(file) = file_picture(&src) {
        return Some(file);
    }
    let url = DataUrl::process(&src).ok()?;
    let mime = url.mime_type();
    let format = match (mime.type_.as_str(), mime.subtype.as_str()) {
        ("image", "png") => ImageFormat::Png,
        ("image", "jpeg") => ImageFormat::Jpeg,
        ("image", "gif") => ImageFormat::Gif,
        ("image", "webp") => ImageFormat::Webp,
        _ => return None,
    };
    let (bytes, _) = url.decode_to_vec().ok()?;
    Some(ClipboardEntry::Image(Image::from_bytes(format, bytes)))
}

#[derive(Default)]
struct SingleImage {
    src: Option<StrTendril>,
    other_content: bool,
}

impl TokenSink for SingleImage {
    type Handle = ();

    fn process_token(&mut self, token: Token, _line: u64) -> TokenSinkResult<()> {
        match token {
            Token::TagToken(tag) => match &*tag.name {
                "img" if tag.kind == TagKind::StartTag && self.src.is_none() => {
                    self.src = tag
                        .attrs
                        .into_iter()
                        .find_map(|attr| (attr.name.local.as_ref() == "src").then_some(attr.value));
                    self.other_content |= self.src.is_none();
                }
                "html" | "head" | "meta" | "body" | "a" | "div" | "span" | "p" | "figure" => {}
                _ => self.other_content = true,
            },
            Token::CharacterTokens(text) if text.trim().is_empty() => {}
            Token::CommentToken(_) | Token::DoctypeToken(_) | Token::EOFToken => {}
            _ => self.other_content = true,
        }
        TokenSinkResult::Continue
    }
}

#[cfg(test)]
mod tests {
    use super::{PastedPicture, html_picture, read_pictures};

    #[test]
    fn pictures_come_from_the_rtf_when_the_page_names_files() {
        let address = |text: &str| PastedPicture::Address(text.to_owned());
        let pictures = [
            address("file:///C:/Temp/clip_image001.png"),
            address("data:image/png;base64,AAEC"),
            address("file:///C:/Temp/clip_image002.png"),
        ];
        let pict = |hex| {
            format!(
                "{{\\*\\shppict{{\\pict\\pngblip\\picwgoal1440\\pichgoal720 {hex}}}}}{{\\nonshppict{{\\pict\\wmetafile8 0101}}}}"
            )
        };
        let png = "89504e470d0a1a0a";
        let rtf = format!(
            "{{\\rtf1 One {}\\par Two {}\\par}}",
            pict(&format!("{png}01")),
            pict(&format!("{png}02"))
        );
        let read = read_pictures(&pictures, || Some(rtf.into_bytes()));
        assert_eq!(read[0].as_ref().unwrap().last(), Some(&1));
        assert_eq!(read[1], Some(vec![0, 1, 2]));
        assert_eq!(read[2].as_ref().unwrap().last(), Some(&2));
        // Without as many pictures, it is unknown which is which.
        let read = read_pictures(&pictures, || Some(b"{\\rtf1 One}".to_vec()));
        assert_eq!([&read[0], &read[2]], [&None, &None]);
    }

    #[test]
    fn html_with_other_content_or_remote_images_stays_text() {
        let image = "<img src=\"data:image/png;base64,AA==\">";
        for html in [
            format!("<p>{image} caption</p>"),
            format!("{image}{image}"),
            "<img src='https://example.test/one.png'>".to_owned(),
            "<img src='file://server/share/one.png'>".to_owned(),
        ] {
            assert!(html_picture(&html).is_none(), "{html}");
        }
    }

    #[test]
    fn a_table_keeps_its_rows_styles_and_the_page_of_its_links() {
        let context = "<html><head><style>td.mark {font-weight:bold}</style></head><body><p>Unselected café</p><table>";
        let fragment = "<tr><th>Party</th><th>Terms</th></tr><tr><td class='mark'>Buyer</td><td><a href='notice'>Notice</a></td></tr>";
        let result = folio_format::clipboard::import_html_fragment(
            fragment,
            Some(context),
            Some("https://example.test/agreements/"),
        )
        .unwrap();
        assert_eq!(
            result.text,
            "|= Party |= Terms |\n| **Buyer** | [Notice](https://example.test/agreements/notice) |"
        );
    }
}
