use std::{collections::HashMap, fmt::Write, io, path::Path, time::Instant};

use folio_format::{Fields, Kind, Node, PageFont, Records, Resources, RunKind, parse};
use folio_print::{
    DiagnosticKind, FolioPart, PrintLayout, SheetPart, layout, layout_folio, print_slides,
};
use hayro::hayro_syntax::{
    Pdf,
    object::{Array, Dict, MaybeRef, Name, ObjectIdentifier, String as PdfString},
};
use slide_format::Deck;

#[derive(Default)]
struct Files<'a> {
    assets: HashMap<&'a str, Vec<u8>>,
    fields: Option<Fields>,
    sellers: Option<Records>,
}

impl Resources for Files<'_> {
    fn asset(&self, path: &str) -> io::Result<Vec<u8>> {
        self.assets.get(path).cloned().ok_or_else(missing)
    }

    fn fields(&self) -> Option<&Fields> {
        self.fields.as_ref()
    }

    fn records(&self, from: &str) -> Option<Records> {
        self.sellers.clone().filter(|_| from == "Sellers")
    }
}

/// The settings and fields of a folio as one JSON.
fn fields(json: &str) -> Option<Fields> {
    Some(Fields::from_json(json.as_bytes()).unwrap())
}

fn missing() -> io::Error {
    io::ErrorKind::NotFound.into()
}

fn print(source: &str) -> PrintLayout {
    print_with("", source)
}

fn print_with(json: &str, source: &str) -> PrintLayout {
    let files = Files {
        fields: (!json.is_empty()).then(|| fields(json)).flatten(),
        ..Files::default()
    };
    layout(&parse(source), &files).unwrap_or_else(|error| panic!("{error}"))
}

fn page_text(layout: &PrintLayout, page: usize) -> Vec<&str> {
    layout
        .lines(page)
        .iter()
        .map(|line| line.text.as_str())
        .collect()
}

fn contents_pages(layout: &PrintLayout) -> Vec<usize> {
    layout.contents().iter().map(|(_, page)| *page).collect()
}

fn image() -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(480, 280, image::Rgba([30, 80, 110, 255]));
    let mut buffer = io::Cursor::new(Vec::new());
    image
        .write_to(&mut buffer, image::ImageFormat::Png)
        .unwrap();
    buffer.into_inner()
}

#[test]
fn lines_print_once_for_each_record() {
    let source = "::: for each seller in Sellers\n#. **[[seller.Name]]** sells.\n:::\n#. End\n";
    let row = |name: &str| vec![name.to_owned()];
    let sellers = |rows| Files {
        sellers: Some(Records {
            names: row("Name"),
            rows,
        }),
        ..Files::default()
    };
    let print = |files: &Files| layout(&parse(source), files).unwrap();
    let text = |layout: &PrintLayout| page_text(layout, 0).concat().replace(['\t', ' '], "");
    let two = print(&sellers(vec![row("Ada*"), row("Bo")]));
    assert_eq!(text(&two), "1.Ada*sells.2.Bosells.3.End");
    assert!(two.diagnostics().is_empty());
    assert_eq!(text(&print(&sellers(Vec::new()))), "1.End");
    // A repeat has one number, and the lines that it makes are counted in it.
    let numbered = |source: &str, rows| {
        let files = Files {
            fields: fields(r#"{"line_numbers": "written"}"#),
            ..sellers(rows)
        };
        let layout = layout(&parse(source), &files).unwrap();
        let labels = layout.line_numbers(0).map(|(label, _)| label.to_owned());
        labels.collect::<Vec<_>>()
    };
    let names = vec![row("Ada"), row("Bo")];
    let lines = "Two\n\n::: for each s in Sellers\nBy [[s.Name]]\n\n:::\n| A |\n::: for each s in Sellers\n| [[s.Name]] |\n:::\nEnd\n";
    let expected = ["1", "2", "3-1", "3-2", "3-3", "3-4", "4", "5-1", "5-2", "6"];
    assert_eq!(numbered(lines, names), expected);
    assert_eq!(numbered(lines, Vec::new()), ["1", "2", "4", "6"]);
    // Nobody knows them: it says so, and hides nothing.
    let unknown = print(&Files::default());
    assert!(text(&unknown).contains("[[seller.Name]]"));
    let diagnostics = unknown.diagnostics().iter();
    let kinds = Vec::from_iter(diagnostics.map(|diagnostic| &diagnostic.kind));
    assert!(!kinds.is_empty());
    assert!(
        kinds
            .iter()
            .all(|kind| matches!(kind, DiagnosticKind::NotRepeated(_)))
    );
}

#[test]
fn explicit_break_paper_and_margins() {
    let a4 = print("# First\n[page break]\nSecond paragraph");
    assert_eq!(a4.page_count(), 2);
    assert_eq!(page_text(&a4, 0), ["First"]);
    assert_eq!(page_text(&a4, 1), ["Second paragraph"]);
    assert_eq!(a4.lines(1)[0].bounds.top, 72.);
    let (width, height) = a4.page_size(0);
    assert!((width - 595.276).abs() < 0.001 && (height - 841.89).abs() < 0.001);

    let letter = print_with(r#"{"paper": "letter", "margins": "compact"}"#, "First\n");
    assert_eq!(letter.page_size(0), (612., 792.));
    assert_eq!(letter.lines(0)[0].bounds.top, 36.);
    let pdf = Pdf::new(letter.pdf().unwrap()).unwrap();
    assert_eq!(pdf.pages()[0].base_dimensions(), letter.page_size(0));

    let own = print_with(r#"{"margins": "2 in"}"#, "First\n");
    assert_eq!(own.lines(0)[0].bounds.left, 144.);
    assert_eq!(own.lines(0)[0].bounds.top, 144.);
    let wide = print_with(r#"{"margins": "wide"}"#, "First\n");
    assert_eq!(wide.lines(0)[0].bounds.top, 108.);
    assert_eq!(print("").page_count(), 1);
}

#[test]
fn text_prints_in_its_own_color_font_and_size() {
    let printed = print("Plain\nA [big]{size=24} word\nPlain\n[Red]{color=red}\n");
    let height = |line: usize| printed.lines(0)[line].bounds.height;
    assert_eq!(height(0), height(2));
    assert!((height(1) - 2. * height(0)).abs() < 0.1, "{}", height(1));
    // The next line stands below the large word.
    let lines = printed.lines(0);
    assert!(lines[2].bounds.top >= lines[1].bounds.top + height(1) - 0.1);

    let scale = 4.;
    let image = printed.rasterize(0, scale).unwrap();
    let reddish = |line: usize| {
        let bounds = lines[line].bounds;
        let rows = (bounds.top * scale) as u32..((bounds.top + bounds.height) * scale) as u32;
        image
            .enumerate_pixels()
            .filter(|(_, y, pixel)| {
                rows.contains(y) && i32::from(pixel[0]) - i32::from(pixel[1]) > 80
            })
            .count()
    };
    assert_eq!(reddish(0), 0);
    assert!(reddish(3) > 50);

    let width = |source: &str| print(source).lines(0)[0].bounds.width;
    let courier = width("[iiii]{font=\"Courier New\"}\n");
    assert!(courier > 2. * width("iiii\n"));
    assert_eq!(courier, width("iiii {font=\"Courier New\"}\n"));
    let headed = print_with(r#"{"heading_font": "Courier New"}"#, "# iiii\niiii\n");
    let plain = print("# iiii\niiii\n");
    assert!(headed.lines(0)[0].bounds.width > 2. * plain.lines(0)[0].bounds.width);
    assert_eq!(
        headed.lines(0)[1].bounds.width,
        plain.lines(0)[1].bounds.width
    );
}

#[test]
fn pdf_scripts_have_smaller_glyphs_on_shifted_baselines() {
    let printed = print("2 ^2^ ~2~");
    let scale = 4.;
    let image = printed.rasterize(0, scale).unwrap();
    let line = &printed.lines(0)[0];
    assert_eq!(line.text, "2 2 2");
    let ink = |at| {
        let cluster = line
            .clusters
            .iter()
            .find(|cluster| cluster.source.bytes.start == at)
            .unwrap();
        let left = (cluster.left * scale).floor() as u32;
        let right = (cluster.right * scale).ceil() as u32;
        let top = (line.bounds.top * scale) as u32;
        let bottom = ((line.bounds.top + line.bounds.height) * scale).ceil() as u32;
        let ink_rows: Vec<_> = (top..bottom)
            .filter(|&y| (left..right).any(|x| image.get_pixel(x, y)[0] < 128))
            .collect();
        (*ink_rows.first().unwrap(), *ink_rows.last().unwrap())
    };
    let (top, bottom) = ink(0);
    let (super_top, super_bottom) = ink(3);
    let (sub_top, sub_bottom) = ink(7);
    assert!(super_top < top && super_bottom < bottom);
    assert!(sub_top > top && sub_bottom > bottom);
    let full_height = bottom - top;
    for height in [super_bottom - super_top, sub_bottom - sub_top] {
        assert!((0.6..0.8).contains(&(height as f32 / full_height as f32)));
    }
}

/// For what depends on the width of the letters.
const TIMES: &str = r#"{"font": "Times New Roman"}"#;

#[test]
fn repeats_header_and_keeps_each_row_together() {
    let mut table = String::from("# Services\n\n|= Service |= Status {align=right} |");
    for number in 1..=45 {
        write!(table, "\n| Station {number:02} | One contact checks this queue at the start and end of each staffed shift. |").unwrap();
    }
    let layout = print_with(TIMES, &table);
    assert!(layout.page_count() >= 2);
    let status_count = print_with(TIMES, "|= A |= B |\n| Station 01 | One contact checks this queue at the start and end of each staffed shift. |").lines(0).len() - 3;
    for page in 0..layout.page_count() {
        let header = if page == 0 { 2 } else { 0 };
        let lines = layout.lines(page);
        assert_eq!(lines[header].text, "Service");
        assert_eq!(lines[header + 1].text, "Status");
        assert_eq!(lines[header].bounds.top, lines[header + 1].bounds.top);
        assert!(lines[header + 1].bounds.left > layout.page_size(0).0 / 2.);
        let rows = &lines[header + 2..];
        assert!(!rows.is_empty());
        for row in rows.chunks_exact(1 + status_count) {
            assert!(row[0].text.starts_with("Station "));
            assert_eq!(row[0].bounds.top, row[1].bounds.top);
        }
        assert_eq!(rows.len() % (status_count + 1), 0);
        assert!(
            lines
                .iter()
                .all(|line| line.bounds.top + line.bounds.height
                    <= layout.page_size(0).1 - 72. + 0.01)
        );
    }
    assert!(page_text(&layout, layout.page_count() - 1).contains(&"Station 45"));
}

#[test]
fn oversized_table_row_flows_at_full_size_across_pages_with_repeated_headers() {
    let body = format!("{}end", "text ".repeat(1200));
    let source = format!("|= Service |= Status |\n| Station | {body} |\n| Next | Ready |",);
    let layout = print(&source);
    assert!(layout.diagnostics().is_empty());
    assert_eq!(layout.page_count(), 2);
    assert_eq!(
        &page_text(&layout, 0)[..3],
        ["Service", "Status", "Station"]
    );
    assert_eq!(&page_text(&layout, 1)[..2], ["Service", "Status"]);
    let first = &layout.lines(0)[3..];
    let second = &layout.lines(1)[2..layout.lines(1).len() - 2];
    assert_eq!(first.len(), 43);
    assert_eq!(
        first.last().unwrap().source.bytes.end,
        second[0].source.bytes.start
    );
    assert_eq!(
        first
            .iter()
            .chain(second)
            .map(|line| line.text.as_str())
            .collect::<String>(),
        body
    );
    assert!(
        first
            .iter()
            .chain(second)
            .all(|line| line.bounds.height == 15.)
    );
    assert_eq!(
        &page_text(&layout, 1)[layout.lines(1).len() - 2..],
        ["Next", "Ready"]
    );
}

#[test]
fn figure_and_caption_move_as_a_unit_and_missing_image_has_a_source_span() {
    let source = format!(
        "{}![A chart](assets/check.png \"Figure 1. Station results\")",
        "A station record.\n\n".repeat(22)
    );
    let document = parse(&source);
    let files = Files {
        assets: HashMap::from([("assets/check.png", image())]),
        ..Files::default()
    };
    let layout = layout(&document, &files).unwrap();
    assert_eq!(layout.page_count(), 2);
    assert_eq!(page_text(&layout, 1), ["Figure 1. Station results"]);
    let caption = &layout.lines(1)[0];
    assert_eq!(caption.bounds.top, 72. + 280. * 0.75 + 4.);
    assert_eq!(&source[caption.source.bytes.clone()], caption.text);
    let page = layout.rasterize(1, 1.).unwrap();
    assert_eq!(page.get_pixel(290, 120).0, [30, 80, 110, 255]);

    let missing = print(&source);
    assert!(page_text(&missing, 0).contains(&"A chart"));
    let diagnostic = &missing.diagnostics()[0];
    assert!(matches!(
        &diagnostic.kind,
        DiagnosticKind::MissingAsset { path, error: folio_print::AssetError::Read(_) } if path == "assets/check.png"
    ));
    assert_eq!(
        &source[diagnostic.source.bytes.clone()],
        document.blocks().last().unwrap().text()
    );
}

#[test]
fn figure_width_and_alignment_control_pdf_bounds_and_pagination() {
    let files = Files {
        assets: HashMap::from([("assets/check.png", image())]),
        fields: fields(r#"{"paper": "letter"}"#),
        ..Files::default()
    };
    let source = "![Chart](assets/check.png \"Natural\")\n\n\
                  ![Chart](assets/check.png \"Centered\") {width=50% align=center}\n\n\
                  ![Chart](assets/check.png \"Right\") {width=30% align=right}";
    let pages = layout(&parse(source), &files).unwrap();
    assert_eq!(pages.page_count(), 1);
    assert_eq!(
        page_text(&pages, 0),
        ["Natural", "", "Centered", "", "Right"]
    );
    assert_eq!(pages.lines(0)[0].bounds.top, 72. + 210. + 4.);
    let page = pages.rasterize(0, 2.).unwrap();
    let color = [30, 80, 110, 255];
    let mut previous_bottom = 0;
    for (caption, (label, left, width)) in pages
        .lines(0)
        .iter()
        .filter(|line| !line.text.is_empty())
        .zip([
            ("Natural", 72., 360.),
            ("Centered", 189., 234.),
            ("Right", 399.6, 140.4),
        ])
    {
        assert_eq!(caption.text, label);
        let height = width * 280. / 480.;
        let top = caption.bounds.top - 4. - height;
        let raster_edge = |point: f32| (2. * point).round() as u32;
        let middle = raster_edge(top + height / 2.);
        let y = (previous_bottom..page.height())
            .find(|&y| page.get_pixel(raster_edge(left + width / 2.), y).0 == color)
            .unwrap();
        assert!(y.abs_diff(raster_edge(top)) <= 1);
        previous_bottom = (y..page.height())
            .find(|&y| page.get_pixel(raster_edge(left + width / 2.), y).0 != color)
            .unwrap();
        assert!(previous_bottom.abs_diff(raster_edge(top + height)) <= 1);
        let row: Vec<_> = (0..page.width())
            .filter(|&x| page.get_pixel(x, middle).0 == color)
            .collect();
        assert!(row[0].abs_diff(raster_edge(left)) <= 1);
        assert!((row.last().unwrap() + 1).abs_diff(raster_edge(left + width)) <= 1);
    }

    let prelude = "A station record.\n\n".repeat(18);
    for (width, count) in [("", 2), (" {width=30% align=right}", 1)] {
        let source =
            format!("{prelude}![A chart](assets/check.png \"Figure 1. Station results\"){width}");
        let pages = layout(&parse(&source), &files).unwrap();
        assert_eq!(pages.page_count(), count);
        assert_eq!(
            pages.lines(count - 1).last().unwrap().text,
            "Figure 1. Station results"
        );
    }
}

#[test]
fn a_tall_figure_at_full_width_shrinks_to_the_page() {
    let tall = image::RgbaImage::from_pixel(100, 2000, image::Rgba([30, 80, 110, 255]));
    let mut bytes = io::Cursor::new(Vec::new());
    tall.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    let files = Files {
        assets: HashMap::from([("assets/tall.png", bytes.into_inner())]),
        fields: fields(r#"{"paper": "letter"}"#),
        ..Files::default()
    };
    let source = "![Tall](assets/tall.png \"Exhibit\") {width=100%}";
    let pages = layout(&parse(source), &files).unwrap();
    assert_eq!(pages.page_count(), 1);
    let caption = &pages.lines(0)[0];
    assert_eq!(caption.text, "Exhibit");
    // Letter is 792 pt tall with 72 pt margins: the image and caption fit.
    assert!(caption.bounds.top + caption.bounds.height <= 792. - 72. + 0.5);
}

fn body_lines_per_page() -> usize {
    print(&"A station record.\n".repeat(100)).lines(0).len()
}

#[test]
fn natural_flow_keeps_headings_and_avoids_single_line_fragments() {
    let capacity = body_lines_per_page();
    let mut source = "A station record.\n".repeat(capacity - 1);
    source.push_str("## Follow-up\n\n");
    let paragraph_start = source.len();
    source.push_str(&"A station needs a follow-up before the next shift. ".repeat(275));
    let layout = print(&source);
    assert!(layout.page_count() >= 3);
    assert_eq!(page_text(&layout, 1)[0], "Follow-up");
    let mut last_end = paragraph_start;
    for page in 1..layout.page_count() {
        let lines: Vec<_> = layout
            .lines(page)
            .iter()
            .filter(|line| line.source.bytes.start >= paragraph_start)
            .collect();
        assert!(lines.len() >= 2);
        for line in lines {
            assert_eq!(line.source.bytes.start, last_end);
            assert!(line.bounds.top + line.bounds.height <= layout.page_size(0).1 - 72. + 0.01);
            last_end = line.source.bytes.end;
        }
    }
    assert_eq!(last_end, source.len());

    // Only one line fits below the preceding blocks. The first fragment must move.
    let mut source = "A station record.\n".repeat(capacity - 1);
    source.push_str(
        &"Follow up with each station before the end of the next staffed shift. ".repeat(5),
    );
    let layout = print(&source);
    assert_eq!(layout.page_count(), 2);
    assert_eq!(layout.lines(0).len(), capacity - 1);
    assert!(layout.lines(1).len() >= 2);
}

#[test]
fn heading_moves_with_a_three_line_paragraph_that_must_stay_intact() {
    let capacity = body_lines_per_page();
    let paragraph = (2..12)
        .map(|count| "A station needs a follow-up before the next shift. ".repeat(count))
        .find(|paragraph| print(paragraph).lines(0).len() == 3)
        .unwrap();
    let source = format!(
        "{}###### Follow-up\n{paragraph}",
        "A station record.\n".repeat(capacity - 3)
    );
    let layout = print(&source);
    assert_eq!(layout.page_count(), 2);
    assert_eq!(layout.lines(0).len(), capacity - 3);
    let lines = page_text(&layout, 1);
    assert_eq!(lines[0], "Follow-up");
    assert_eq!(lines[1..].concat(), paragraph);
    assert_eq!(lines.len(), 4);
}

#[test]
fn widow_and_orphan_control_choose_the_exact_paragraph_break() {
    let paragraph = (2..24)
        .map(|count| "A station needs a follow-up before the next shift. ".repeat(count))
        .find(|paragraph| print(paragraph).lines(0).len() == 5)
        .unwrap();
    let solo = print(&paragraph);
    let capacity = body_lines_per_page();
    for (available, keep) in [(1, 0), (2, 2), (3, 3), (4, 3)] {
        let filler = "A station record.\n".repeat(capacity - available);
        let layout = print(&format!("{filler}{paragraph}"));
        assert_eq!(layout.page_count(), 2);
        assert_eq!(layout.lines(0).len(), capacity - available + keep);
        assert_eq!(layout.lines(1).len(), 5 - keep);
        assert_eq!(
            layout.lines(1)[0].source.bytes.start,
            filler.len() + solo.lines(0)[keep].source.bytes.start
        );
    }
}

#[test]
fn a_clause_number_or_title_on_its_own_line_moves_with_the_next_block() {
    let filler = "A station record.\n".repeat(body_lines_per_page() - 1);
    for (title, printed) in [("{#evidence}", "1. "), ("**Evidence**", "1. Evidence")] {
        let source = format!("{filler}#. {title}\n   Supporting evidence.");
        let layout = print(&source);
        assert_eq!(layout.page_count(), 2);
        assert_eq!(layout.lines(0).len(), body_lines_per_page() - 1);
        let lines = page_text(&layout, 1);
        assert_eq!(lines, [printed, "Supporting evidence."]);
        assert_eq!(layout.lines(1)[0].source.bytes.start, filler.len());
    }
}

#[test]
fn a_heading_stays_with_all_leading_table_headers_and_the_first_row() {
    let filler = "A station record.\n".repeat(body_lines_per_page() - 5);
    let source = format!(
        "{filler}###### Evidence\n|= Heading 1 |\n|= Heading 2 |\n|= Heading 3 |\n| Body |\n"
    );
    let layout = print(&source);
    assert_eq!(layout.page_count(), 2);
    assert_eq!(layout.lines(0).len(), body_lines_per_page() - 5);
    assert_eq!(
        page_text(&layout, 1),
        ["Evidence", "Heading 1", "Heading 2", "Heading 3", "Body"]
    );
    assert_eq!(
        layout.lines(1)[0].source.bytes.start,
        filler.len() + "###### ".len()
    );
}

#[test]
fn justified_text_hyphenates_with_document_patterns_and_keeps_source_ranges() {
    let body = "Each party must confirm receipt of the required documentation, including the recommendation about internationalization. ".repeat(6);
    let source = format!("{body}{{align=justify}}");
    let layout = print_with(TIMES, &source);
    let lines = layout.lines(0);
    assert_eq!(lines[0].bounds.left, 72.);
    assert!(lines.last().unwrap().bounds.width < layout.page_size(0).0 - 144. - 1.);
    let mut breaks = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let input = &source[line.source.bytes.clone()];
        if line.text != input {
            assert_eq!(line.text.strip_suffix('-'), Some(input));
            let hyphen = line.clusters.last().unwrap();
            assert_eq!(
                hyphen.source.bytes,
                line.source.bytes.end..line.source.bytes.end
            );
            breaks.push(line.source.bytes.end);
        }
        if index + 1 != lines.len() {
            assert!(
                (line.bounds.left + line.bounds.width - (layout.page_size(0).0 - 72.)).abs() < 0.02
            );
            assert_eq!(line.source.bytes.end, lines[index + 1].source.bytes.start);
        }
    }
    assert_eq!(breaks, [87, 177, 266, 354, 442, 532, 619, 709]);
    let again = print_with(TIMES, &source);
    assert_eq!(layout.pdf().unwrap(), again.pdf().unwrap());
    let spanish = print_with(
        r#"{"font": "Times New Roman", "language": "es-ES"}"#,
        &source,
    );
    let last_hyphen = spanish
        .lines(0)
        .iter()
        .rfind(|line| line.text.ends_with('-'))
        .unwrap();
    assert_eq!(last_hyphen.source.bytes.end, 708);
    let unsupported = print_with(r#"{"language":"ja-JP"}"#, &source);
    assert!(
        unsupported
            .lines(0)
            .iter()
            .all(|line| line.text == source[line.source.bytes.clone()])
    );
}

#[test]
fn numbers_fields_and_clusters_preserve_original_source() {
    let source = "#. First {#first}\n   #. Second\n      #. Third\n\n{{buyer}} owes {{amount}} under clause [](#first).\n";
    let layout = print_with(r#"{"buyer": "Acme Corporation"}"#, source);
    assert_eq!(
        page_text(&layout, 0),
        [
            "1. First",
            "1.1 Second",
            "(a) Third",
            "",
            "Acme Corporation owes [amount] under clause 1."
        ]
    );
    let lines = layout.lines(0);
    assert_eq!(lines[1].bounds.left - lines[0].bounds.left, 24.);
    assert_eq!(lines[2].bounds.left - lines[1].bounds.left, 24.);
    assert!(lines[4].clusters.iter().take(4).all(|cluster| {
        &source[cluster.source.bytes.clone()] == "{{buyer}}" && cluster.left < cluster.right
    }));
    assert_eq!(layout.diagnostics().len(), 1);
    let diagnostic = &layout.diagnostics()[0];
    assert!(matches!(&diagnostic.kind, DiagnosticKind::UnfilledField(name) if name == "amount"));
    assert_eq!(&source[diagnostic.source.bytes.clone()], "{{amount}}");
}

#[test]
fn a_tab_reaches_the_next_stop_and_prints_no_sign() {
    let layout = print("Our ref:\tAB/1234\nTo:\tAna\n");
    let lines = layout.lines(0);
    let after = |line: usize, text: &str| {
        let line = &lines[line];
        let at = line.source.bytes.start + line.text.find(text).unwrap();
        let cluster = line
            .clusters
            .iter()
            .find(|cluster| cluster.source.bytes.start == at)
            .unwrap();
        cluster.left - lines[0].bounds.left
    };
    assert!((after(0, "AB") - 72.).abs() < 0.01, "{}", after(0, "AB"));
    assert!((after(1, "Ana") - 36.).abs() < 0.01, "{}", after(1, "Ana"));
}

#[test]
fn hanging_indents_align_wrapped_lines_and_indent_child_paragraphs() {
    let source = format!(
        "#. {}\n   Final line\n- {}\n",
        "Body text ".repeat(12),
        "Bullet text ".repeat(15)
    );
    let layout = print(&source);
    let lines = layout.lines(0);
    let body_start = source.find("Body").unwrap();
    let body_x = lines[0]
        .clusters
        .iter()
        .find(|cluster| cluster.source.bytes.start == body_start)
        .unwrap()
        .left;
    assert!((lines[1].bounds.left - body_x).abs() < 0.01);
    let final_line = lines.iter().find(|line| line.text == "Final line").unwrap();
    assert_eq!(final_line.bounds.left - lines[0].bounds.left, 24.);
    let bullet = lines
        .iter()
        .position(|line| line.text.starts_with('•'))
        .unwrap();
    let bullet_start = source.find("Bullet").unwrap();
    let bullet_x = lines[bullet]
        .clusters
        .iter()
        .find(|cluster| cluster.source.bytes.start == bullet_start)
        .unwrap()
        .left;
    assert!((lines[bullet + 1].bounds.left - bullet_x).abs() < 0.01);
}

#[test]
fn three_documents_start_new_pages_and_share_numbering_and_references() {
    let first = parse("#. First {start=5}");
    let second = parse("#. Second {#second}");
    let third = parse("#. Third\n\nSee [](#second).");
    let ordered = [
        (Some("third.fdoc"), &third),
        (Some("text.fdoc"), &first),
        (Some("second.fdoc"), &second),
    ];
    let print = folio_print::layout_documents(&ordered, &Files::default()).unwrap();
    assert_eq!(print.page_count(), 3);
    assert_eq!(page_text(&print, 0), ["1. Third", "", "See 6."]);
    assert_eq!(page_text(&print, 1), ["5. First"]);
    assert_eq!(page_text(&print, 2), ["6. Second"]);
    for (page, (file, _)) in ordered.iter().enumerate() {
        assert_eq!(print.lines(page)[0].bounds.top, 72.);
        assert_eq!(print.lines(page)[0].source.part.as_deref(), *file);
    }
}

#[test]
fn footnotes_follow_the_reference_page_and_reserve_space() {
    let source = format!(
        "{}A term[footnote: First in order \\ continued].\n[page break]\nAnother term[footnote: Second in order]; and more.",
        "A station record.\n".repeat(body_lines_per_page() - 1)
    );
    let layout = print(&source);
    assert_eq!(layout.page_count(), 3);
    assert!(
        !page_text(&layout, 0)
            .iter()
            .any(|text| text.contains("in order"))
    );
    assert_eq!(
        page_text(&layout, 1),
        ["A term1.", "1. First in order", "continued"]
    );
    assert_eq!(
        page_text(&layout, 2),
        ["Another term2; and more.", "2. Second in order"]
    );
    for page in 1..layout.page_count() {
        let note_bounds = layout.lines(page).last().unwrap().bounds;
        assert!(
            (note_bounds.top + note_bounds.height - (layout.page_size(0).1 - 72.)).abs() < 0.01
        );
    }
}

#[test]
fn footnotes_are_numbered_over_the_whole_folio() {
    let first = folio_format::parse(
        "Main[footnote: See [](#later) and {{= 1 + 2}}].\n\n#. Later[footnote: Second.] {#later}\n",
    );
    let second = folio_format::parse("|= Title |\n| Annex[footnote: *Third* note.]. |\n");
    let layout = folio_print::layout_documents(
        &[(Some("text.fdoc"), &first), (Some("annex.fdoc"), &second)],
        &Files::default(),
    )
    .unwrap();
    assert_eq!(
        page_text(&layout, 0),
        ["Main1.", "", "1. Later2", "1. See 1 and 3", "2. Second."]
    );
    assert_eq!(
        page_text(&layout, 1),
        ["Title", "Annex3.", "3. Third note."]
    );
}

#[test]
fn pdf_link_annotation_points_at_the_target_page_and_text() {
    let source = "See [](#payment), [outside](https://example.test/) and [dangling](#lost).\n[page break]\n\nBefore.\n\n## #. Payment {#payment}";
    let layout = print_with(r#"{"title": "Supplier Terms"}"#, source);
    assert_eq!(layout.diagnostics().len(), 1);
    assert!(matches!(
        &layout.diagnostics()[0].kind,
        DiagnosticKind::UnresolvedCrossReference(target) if target == "lost"
    ));
    assert_eq!(page_text(&layout, 0), ["See 1, outside and dangling."]);
    let pdf = Pdf::new(layout.pdf().unwrap()).unwrap();
    let pages = pdf.pages();
    let annotations = pages[0].raw().get::<Array>("Annots").unwrap();
    let annotations: Vec<_> = annotations.iter::<Dict>().collect();
    assert_eq!(annotations.len(), 2);
    let dest = annotations[0].get::<Array>("Dest").unwrap();
    let MaybeRef::Ref(reference) = dest.raw_iter().next().unwrap() else {
        panic!("expected a page reference")
    };
    assert_eq!(
        Some(ObjectIdentifier::from(reference)),
        pages[1].raw().obj_id()
    );
    let mut operands = dest.raw_iter().skip(1).map(|operand| {
        let MaybeRef::NotRef(operand) = operand else {
            panic!("expected direct destination operands")
        };
        operand
    });
    assert_eq!(
        operands.next().unwrap().into_name().unwrap().as_ref(),
        b"XYZ"
    );
    let coords: Vec<_> = operands.filter_map(|operand| operand.into_f32()).collect();
    let pos = layout
        .lines(1)
        .iter()
        .find(|line| line.text.ends_with("Payment"))
        .unwrap()
        .bounds;
    assert!((coords[0] - pos.left).abs() < 0.01);
    assert!((coords[1] - (layout.page_size(0).1 - pos.top)).abs() < 0.01);
    let action = annotations[1].get::<Dict>("A").unwrap();
    assert_eq!(action.get::<Name>("S").unwrap().as_ref(), b"URI");
    let info = pdf
        .objects()
        .into_iter()
        .filter_map(|obj| obj.into_dict())
        .find(|dict| dict.contains_key("Title"))
        .unwrap();
    assert_eq!(
        info.get::<PdfString>("Title").unwrap().as_bytes(),
        b"Supplier Terms"
    );
    assert!(!info.contains_key("CreationDate"));
}

#[test]
fn signs_print_in_every_font() {
    for source in ["☐ ☑ ☒ ✓ → Read", "**☐ ☑ ☒ ✓ → Read**", "`☐ ☑ ☒ ✓ → Read`"]
    {
        for font in PageFont::ALL.map(PageFont::name) {
            let layout = print_with(&format!(r#"{{"font": "{font}"}}"#), source);
            assert_eq!(layout.diagnostics().len(), 0, "{source} {font}");
        }
    }
}

#[test]
fn every_font_prints_in_its_own_letters_in_all_four_styles() {
    let families = [
        "LiberationSans",
        "LiberationSerif",
        "Carlito",
        "Caladea",
        "LiberationMono",
        "EBGaramond",
        "Gelasio",
        "SourceSerif4",
    ];
    for (font, family) in PageFont::ALL.into_iter().zip(families) {
        let fields = format!(r#"{{"font": "{}"}}"#, font.name());
        let layout = print_with(&fields, "Plain **bold** *italic* ***both***\n");
        let bytes = layout.pdf().unwrap();
        let pdf = Pdf::new(bytes).unwrap();
        let mut names: Vec<String> = pdf
            .objects()
            .into_iter()
            .filter_map(|object| object.into_dict()?.get::<Name>("FontName"))
            .map(|name| name.as_str().split('+').next_back().unwrap().to_owned())
            .collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 4, "{family}: {names:?}");
        for name in names {
            assert!(name.replace(['-', ' '], "").starts_with(family), "{name}");
        }
    }
}

#[test]
fn system_fallback_shapes_and_renders_mixed_scripts() {
    let source = "Café · 中文 · 日本語の文章です。 · 한글 · العربية · שלום · 👩‍💻 😀";
    let layout = print(source);
    let missing: Vec<_> = layout
        .diagnostics()
        .iter()
        .filter(|diagnostic| matches!(diagnostic.kind, DiagnosticKind::MissingGlyph(_)))
        .collect();
    assert!(missing.is_empty(), "Missing glyphs: {missing:?}");
    assert_eq!(page_text(&layout, 0), [source]);
    assert!(
        layout.lines(0)[0]
            .clusters
            .iter()
            .any(|cluster| cluster.rtl)
    );
    assert!(
        layout.lines(0)[0]
            .clusters
            .iter()
            .all(|cluster| source.get(cluster.source.bytes.clone()).is_some())
    );
    let pdf = Pdf::new(layout.pdf().unwrap()).unwrap();
    let fonts: std::collections::BTreeSet<_> = pdf
        .objects()
        .into_iter()
        .filter_map(|obj| obj.into_dict()?.get::<Name>("BaseFont"))
        .map(|name| String::from_utf8_lossy(name.as_ref()).into_owned())
        .collect();
    eprintln!("Mixed-script PDF fonts: {fonts:?}");
    let page = layout.rasterize(0, 2.).unwrap();
    let line = &layout.lines(0)[0];
    for script in [
        "中文",
        "日本語の文章です。",
        "한글",
        "العربية",
        "שלום",
        "👩‍💻",
    ] {
        let start = source.find(script).unwrap();
        let mut left = f32::INFINITY;
        let mut right: f32 = 0.;
        for cluster in &line.clusters {
            if (start..start + script.len()).contains(&cluster.source.bytes.start) {
                left = left.min(cluster.left);
                right = right.max(cluster.right);
            }
        }
        let x = (left * 2.).ceil() as u32..(right * 2.).floor() as u32;
        let mut y = (line.bounds.top * 2.).floor() as u32
            ..((line.bounds.top + line.bounds.height) * 2.).ceil() as u32;
        assert!(
            y.any(|y| x.clone().any(|x| page.get_pixel(x, y).0 != [255; 4])),
            "No visible ink for {script}"
        );
    }
}

const AGREEMENT: &str = include_str!("fixtures/agreement.fdoc");

#[test]
fn agreement_raster_and_deterministic_pdf() {
    let layout = print(AGREEMENT);
    let bytes = layout.pdf().unwrap();
    assert_eq!(bytes, layout.pdf().unwrap());
    assert_eq!(bytes, print(AGREEMENT).pdf().unwrap());
    assert_eq!(layout.page_count(), 1);
    let raster = layout.rasterize(0, 2.).unwrap();
    assert_eq!(raster.dimensions(), (1190, 1683));
    assert!(raster.pixels().any(|pixel| pixel.0[0] < 50));
    assert_eq!(raster.get_pixel(0, 0).0, [255; 4]);
    assert!(layout.rasterize(1, 1.).is_err());
    assert!(layout.rasterize(0, f32::NAN).is_err());
    if let Some(path) = std::env::var_os("FOLIO_PRINT_AGREEMENT_PNG") {
        raster.save(path).unwrap();
    }
}

#[test]
fn every_realistic_corpus_block_is_printed_in_order() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/format/corpus");
    let corpus: Vec<_> = directory
        .read_dir()
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("prose-")
                && path.extension().unwrap() == "fdoc"
        })
        .collect();
    assert_eq!(corpus.len(), 5);
    for path in corpus {
        let source = std::fs::read_to_string(&path).unwrap();
        let document = parse(&source);
        let printed = layout(&document, &Files::default()).unwrap();
        let actual: Vec<_> = (0..printed.page_count())
            .flat_map(|page| printed.lines(page))
            .collect();
        let mut cursor = 0;
        for node in document
            .blocks()
            .filter(|node| !matches!(node.kind(), Kind::Blank | Kind::PageBreak))
        {
            let expected = match node.kind() {
                Kind::Table => node
                    .children()
                    .filter(|row| matches!(row.kind(), Kind::HeaderRow | Kind::Row))
                    .flat_map(Node::children)
                    .filter(|cell| matches!(cell.kind(), Kind::Cell | Kind::HeaderCell))
                    .collect(),
                _ => vec![node],
            };
            for unit in expected {
                let unrepeated: Vec<_> = actual[cursor..]
                    .iter()
                    .enumerate()
                    .filter(|(_, line)| {
                        let span = unit.span();
                        span.start <= line.source.bytes.start && span.end >= line.source.bytes.end
                    })
                    .collect();
                let (last_seen, _) = unrepeated
                    .first()
                    .unwrap_or_else(|| panic!("{path:?}: missing {unit:?}"));
                let first = &actual[cursor + *last_seen];
                // Compare one contiguous rendering of this unit. A repeated table
                // header may legitimately appear later with the same source span.
                let extracted = actual[cursor + *last_seen..]
                    .iter()
                    .take_while(|line| {
                        let span = unit.span();
                        span.start <= line.source.bytes.start && span.end >= line.source.bytes.end
                    })
                    .map(|line| line.text.as_str())
                    .collect::<String>();
                let expected: String = unit
                    .visible_runs()
                    .into_iter()
                    .filter_map(|run| match run.kind {
                        RunKind::Visible(_) => Some(&source[run.source]),
                        RunKind::Break | RunKind::Hidden => None,
                    })
                    .collect();
                let normalize = |text: &str| {
                    text.chars()
                        .filter(|ch| !ch.is_whitespace() && *ch != '•')
                        .collect::<String>()
                };
                assert_eq!(
                    normalize(&extracted),
                    normalize(&expected),
                    "{path:?}: {first:?}"
                );
                cursor += *last_seen + 1;
            }
        }
        assert_eq!(
            Pdf::new(printed.pdf().unwrap()).unwrap().pages().len(),
            printed.page_count()
        );
    }
}

#[test]
fn all_conformance_fixtures_export_without_panicking() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/format/corpus");
    for path in directory
        .read_dir()
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "fdoc"))
    {
        let text = std::fs::read_to_string(&path).unwrap();
        let document = parse(&text);
        let layout = layout(&document, &Files::default())
            .unwrap_or_else(|error| panic!("{path:?}: {error}"));
        layout
            .pdf()
            .unwrap_or_else(|error| panic!("{path:?}: {error}"));
    }
}

#[test]
#[ignore = "release layout and PDF timing for a 100-page contract"]
fn hundred_page_pdf() {
    let agreement = AGREEMENT.trim_end();
    let mut document = String::new();
    for page in 1..=100 {
        if page > 1 {
            document.push_str("\n\n[page break]\n\n");
        }
        write!(document, "{agreement}\n\n## Schedule {page}").unwrap();
        for clause in 1..=22 {
            write!(
                document,
                "\n\n{clause}. Each party keeps a copy of the signed schedule and its attachments."
            )
            .unwrap();
        }
    }
    let document = parse(&document);
    let start = Instant::now();
    let layout = layout(&document, &Files::default()).unwrap();
    let shaped = start.elapsed();
    assert_eq!(layout.page_count(), 100);
    let pdf = layout.pdf().unwrap();
    eprintln!(
        "100 pages: layout {shaped:?}, PDF {:?}, total {:?}, {} bytes",
        start.elapsed() - shaped,
        start.elapsed(),
        pdf.len()
    );
}

#[test]
fn agreement_lines_and_blank_lines_print_at_regular_line_spacing() {
    let source = concat!(
        "**Agreement date:** {{agreement_date}}\r\n",
        "**Company:** {{company_name}}\n",
        "**Buyer:** {{buyer_name}}\r\n",
        "\r\n",
        " \t\n",
        "End"
    );
    let layout = print(source);
    assert_eq!(layout.page_count(), 1);
    assert_eq!(
        page_text(&layout, 0),
        [
            "Agreement date: [agreement_date]",
            "Company: [company_name]",
            "Buyer: [buyer_name]",
            "",
            "",
            "End",
        ]
    );
    let mut at = 0;
    for (index, source_line) in source.split_inclusive('\n').enumerate() {
        let line = &layout.lines(0)[index];
        let range = line.source.bytes.clone();
        assert!(range.start >= at);
        assert!(range.end <= at + source_line.len());
        at += source_line.len();
        if let Some(next) = layout.lines(0).get(index + 1) {
            assert_eq!(line.bounds.top + line.bounds.height, next.bounds.top);
        }
    }
}

#[test]
fn table_grid_preserves_alignment_in_preview_and_pdf() {
    let source = "|= Item {from=Plans} |= Centered {align=center} |= Right {align=right} |\n| **Plan** | x | 9 |\n| *Work* | longer | 100 |\n";
    let layout = print(source);
    let lines = layout.lines(0);
    assert_eq!(
        page_text(&layout, 0),
        [
            "Item", "Centered", "Right", "Plan", "x", "9", "Work", "longer", "100"
        ]
    );
    let upper = &lines[3..6];
    let lower = &lines[6..9];
    let equal = |a: f32, b: f32| assert!((a - b).abs() < 0.01, "{a} differs from {b}");
    equal(upper[0].bounds.left, lower[0].bounds.left);
    let middle = |line: &folio_print::TextLine| line.bounds.left + line.bounds.width / 2.;
    equal(middle(&upper[1]), middle(&lower[1]));
    let right = |line: &folio_print::TextLine| line.bounds.left + line.bounds.width;
    equal(right(&upper[2]), right(&lower[2]));
    assert_eq!(Pdf::new(layout.pdf().unwrap()).unwrap().pages().len(), 1);
    let rendered = layout.rasterize(0, 1.).unwrap();
    assert!(
        rendered
            .pixels()
            .any(|pixel| pixel.0[..3] == [243, 245, 247])
    );
}

#[test]
fn columns_print_as_wide_as_the_document_says() {
    let room = folio_format::Fields::default().page(false).text_width();
    let starts = |source: &str| -> Vec<f32> {
        let layout = print(source);
        let lines = layout.lines(0);
        let first = lines[0].bounds.left;
        let share = |line: &folio_print::TextLine| (line.bounds.left - first) / room * 100.;
        lines.iter().map(share).collect()
    };
    for (source, expected) in [
        ("| A {width=60%} | B {width=15%} | C |\n", [0., 60., 75.]),
        ("| A | B {width=30%} | C {width=30%} |\n", [0., 40., 70.]),
        // Too much for the page: each gives way in proportion.
        (
            "| A {width=100%} | B {width=50%} | C {width=50%} |\n",
            [0., 50., 75.],
        ),
    ] {
        for (actual, expected) in starts(source).into_iter().zip(expected) {
            assert!((actual - expected).abs() < 0.2, "{source}: {actual}");
        }
    }
}

#[test]
fn joined_cells_cover_their_place_and_cells_have_lines() {
    let layout = print(concat!(
        "|= Service |= Fees {align=center} |< |\n",
        "| Advice \\ Calls | 1 | 2 |\n",
        "|^ | 3 | 4 |\n",
        "| Total |< | 5 |\n",
    ));
    assert_eq!(
        page_text(&layout, 0),
        [
            "Service", "Fees", "Advice", "Calls", "1", "2", "3", "4", "Total", "5"
        ]
    );
    let line = |text: &str| {
        let lines = layout.lines(0);
        lines.iter().find(|line| line.text == text).unwrap().bounds
    };
    assert_eq!(line("Advice").left, line("Calls").left);
    assert_eq!(
        line("Calls").top,
        line("Advice").top + line("Advice").height
    );
    assert!(line("3").top > line("Calls").top);
    // The heading stands over the middle of its two columns.
    let fees = line("Fees");
    let middle = fees.left + fees.width / 2.;
    assert!(line("1").left < middle && middle < line("2").left);
}

#[test]
fn a_cell_joined_downwards_goes_on_over_a_page_break() {
    let source = format!(
        "|= Kind |= Item |\n| All | 0 |\n{}",
        "|^ | x |\n".repeat(60)
    );
    let layout = print(&source);
    assert!(layout.page_count() > 1);
    assert_eq!(&page_text(&layout, 1)[..3], ["Kind", "Item", "x"]);
    let texts: Vec<_> = (0..layout.page_count())
        .flat_map(|page| page_text(&layout, page))
        .collect();
    assert_eq!(texts.iter().filter(|text| **text == "All").count(), 1);
    assert_eq!(texts.iter().filter(|text| **text == "x").count(), 60);
}

struct FormulaFields(folio_format::Fields);
impl Resources for FormulaFields {
    fn asset(&self, _: &str) -> io::Result<Vec<u8>> {
        Err(missing())
    }
    fn fields(&self) -> Option<&folio_format::Fields> {
        Some(&self.0)
    }
}

#[test]
fn print_and_pdf_draw_formula_values_and_keep_their_source_anchors() {
    let fields = FormulaFields(
        folio_format::Fields::from_json(
            br#"{
        "price":{"type":"money","currency":"GBP","value":"1.00"},
        "payment":{"type":"money","currency":"GBP","formula":"price * 2.5"},
        "rate":{"type":"number"}
    }"#,
        )
        .unwrap(),
    );
    let source = "Payment {{payment}}, or {{= payment / price | words}}.";
    let calculated = layout(&parse(source), &fields).unwrap();
    let literal = print("Payment £2.50, or two point five.");
    assert_eq!(page_text(&calculated, 0), page_text(&literal, 0));
    assert_eq!(
        calculated.rasterize(0, 2.).unwrap(),
        literal.rasterize(0, 2.).unwrap()
    );
    let line = &calculated.lines(0)[0];
    let formula_sources: Vec<_> = line
        .clusters
        .iter()
        .filter_map(|cluster| {
            let hint = calculated.formula_hint(&cluster.source)?;
            Some((
                &source[cluster.source.bytes.clone()],
                hint.expression.as_str(),
            ))
        })
        .collect();
    assert!(formula_sources.contains(&("{{payment}}", "price * 2.5")));
    assert!(
        formula_sources.contains(&("{{= payment / price | words}}", "payment / price | words"))
    );
    assert!(calculated.diagnostics().is_empty());

    let markers = layout(&parse("{{= payment * rate}} {{= 1 / 0}}"), &fields).unwrap();
    assert_eq!(page_text(&markers, 0), ["Unfilled formula Formula error"]);
    assert!(matches!(
        markers.diagnostics(),
        [
            folio_print::Diagnostic { kind: DiagnosticKind::UnfilledFormula(expression), .. },
            folio_print::Diagnostic { kind: DiagnosticKind::FormulaError(folio_format::FormulaError::DivisionByZero), .. },
        ] if expression == "payment * rate"
    ));
    let error = markers
        .formula_hint(&markers.diagnostics()[1].source)
        .unwrap();
    assert_eq!(
        error.error,
        Some(folio_format::FormulaError::DivisionByZero)
    );
}

#[test]
fn print_and_pdf_keep_formula_results_and_diagnostics_inside_table_cells() {
    let source =
        "|= Result {align=right} |= Pending |\n| **{{= 0.25 | percent}}** | {{= rate}} |\n";
    let fields =
        FormulaFields(folio_format::Fields::from_json(br#"{"rate":{"type":"number"}}"#).unwrap());
    let layout = layout(&parse(source), &fields).unwrap();
    assert_eq!(
        page_text(&layout, 0),
        ["Result", "Pending", "25%", "Unfilled formula"]
    );
    let lines = layout.lines(0);
    assert_eq!(lines[2].bounds.top, lines[3].bounds.top);
    let right = |line: &folio_print::TextLine| line.bounds.left + line.bounds.width;
    assert!((right(&lines[0]) - right(&lines[2])).abs() < 0.01);
    for (line, marker, expression) in [
        (&lines[2], "{{= 0.25 | percent}}", "0.25 | percent"),
        (&lines[3], "{{= rate}}", "rate"),
    ] {
        let source_range = &line.clusters[0].source;
        assert_eq!(&source[source_range.bytes.clone()], marker);
        assert_eq!(
            layout.formula_hint(source_range).unwrap().expression,
            expression
        );
    }
    let [diagnostic] = layout.diagnostics() else {
        panic!("expected one diagnostic")
    };
    assert!(
        matches!(&diagnostic.kind, DiagnosticKind::UnfilledFormula(expression) if expression == "rate")
    );
    assert_eq!(&source[diagnostic.source.bytes.clone()], "{{= rate}}");
    assert_eq!(Pdf::new(layout.pdf().unwrap()).unwrap().pages().len(), 1);
    assert!(
        layout
            .rasterize(0, 1.)
            .unwrap()
            .pixels()
            .any(|pixel| pixel.0[..3] == [255, 239, 154])
    );
}

/// Dark pixels between two heights of a page, at one pixel a point.
fn raster_ink(layout: &PrintLayout, page: usize, top: f32, bottom: f32) -> usize {
    let image = layout.rasterize(page, 1.).unwrap();
    image
        .enumerate_rows()
        .filter(|(y, _)| (top..bottom).contains(&(*y as f32)))
        .flat_map(|(_, row)| row)
        .filter(|(_, _, pixel)| pixel.0[..3].iter().any(|&channel| channel < 200))
        .count()
}

#[test]
fn headers_and_footers_print_on_every_page_inside_the_margins() {
    let source = "First\n[page break]\nSecond";
    let plain = print_with(r#"{"footer": "none"}"#, source);
    let (_, height) = plain.page_size(0);
    for page in 0..2 {
        assert_eq!(raster_ink(&plain, page, 0., 72.), 0);
        assert_eq!(raster_ink(&plain, page, height - 72., height), 0);
    }
    let set = print_with(
        r#"{"ref": "AB/12", "header": "{{ref}} | Right", "footer": "Page {{page}} of {{pages}}"}"#,
        source,
    );
    assert!(set.diagnostics().is_empty());
    for page in 0..2 {
        assert!(raster_ink(&set, page, 20., 52.) > 0);
        assert!(raster_ink(&set, page, height - 52., height - 20.) > 0);
        // Running text does not move the body or appear as document text.
        assert_eq!(page_text(&set, page), page_text(&plain, page));
        assert_eq!(set.lines(page)[0].bounds, plain.lines(page)[0].bounds);
    }
    // The page number is the default.
    let default = print(source);
    assert!(raster_ink(&default, 1, height - 52., height - 20.) > 0);
}

#[test]
fn every_text_size_stays_on_the_page() {
    for size in ["6", "13.5", "72"] {
        let json = format!(r#"{{"font_size": "{size}", "header": "Alder | Draft"}}"#);
        let layout = print_with(&json, "# Agreement\n\n#. Some words about the price\n");
        let (width, height) = layout.page_size(0);
        for page in 0..layout.page_count() {
            // The header keeps clear of the edge and of the text.
            assert_eq!(raster_ink(&layout, page, 0., 18.), 0, "{size}");
            assert!(raster_ink(&layout, page, 18., 60.) > 0, "{size}");
            for line in layout.lines(page) {
                let (left, top) = (line.bounds.left, line.bounds.top);
                assert!(
                    left >= 71. && left + line.bounds.width <= width - 71.,
                    "{size}"
                );
                assert!(
                    top >= 71. && top + line.bounds.height <= height - 71.,
                    "{size}"
                );
            }
        }
    }
}

#[test]
fn a_long_header_wraps_inside_its_own_side() {
    let long = "Agreement for the sale and purchase of shares ".repeat(3);
    let json = format!(r#"{{"header": "{long} | Right"}}"#);
    let layout = print_with(&json, "Text");
    let image = layout.rasterize(0, 1.).unwrap();
    // The gap between the left half and the short text at the right stays clear.
    let middle = (layout.page_size(0).0 / 2.) as u32 + 4;
    let ink = (0..72)
        .flat_map(|y| (middle..middle + 150).map(move |x| (x, y)))
        .filter(|&(x, y)| image.get_pixel(x, y).0[0] < 200)
        .count();
    assert_eq!(ink, 0);
}

#[test]
fn a_watermark_sits_behind_unchanged_text() {
    let plain = print("Text");
    let marked = print_with(r#"{"watermark": "DRAFT"}"#, "Text");
    assert_eq!(page_text(&marked, 0), ["Text"]);
    let (before, after) = (
        plain.rasterize(0, 1.).unwrap(),
        marked.rasterize(0, 1.).unwrap(),
    );
    let centre = |image: &image::RgbaImage| {
        let (width, height) = image.dimensions();
        (height / 4..height * 3 / 4)
            .flat_map(|y| (width / 4..width * 3 / 4).map(move |x| (x, y)))
            .filter(|&(x, y)| image.get_pixel(x, y).0[0] < 250)
            .count()
    };
    assert_eq!(centre(&before), 0);
    assert!(centre(&after) > 1_000);
    // It never hides or darkens the text: no pixel of ink changes.
    for (a, b) in before.pixels().zip(after.pixels()) {
        assert!(a.0[0] >= 100 || b.0[0].abs_diff(a.0[0]) <= 8);
    }
}

#[test]
fn the_house_style_sets_size_spacing_font_and_numbers() {
    let source = "#. One\n   #. Two\n      #. Three\nText that is long enough to compare\n";
    let default = print(source);
    let styled = print_with(
        r#"{"font_size": "10", "line_spacing": "2", "numbering": "decimal"}"#,
        source,
    );
    assert_eq!(default.lines(0)[0].bounds.height, 15.);
    assert_eq!(styled.lines(0)[0].bounds.height, 25.);
    assert!(page_text(&default, 0)[2].starts_with("(a)"));
    assert!(page_text(&styled, 0)[2].starts_with("1.1.1"));
    let width = |layout: &PrintLayout| layout.lines(0)[3].bounds.width;
    assert!((width(&styled) / width(&default) - 10. / 12.).abs() < 0.01);
    let serif = print_with(TIMES, source);
    assert!(width(&default) > width(&serif) * 1.05);
}

#[test]
fn contents_lists_titles_with_their_page_numbers() {
    let long = "A very long heading ".repeat(8);
    let source = format!(
        "# Agreement\n[contents]\n[page break]\n#. Sale\n   Text\n[page break]\n# Schedule\n## {long}\n"
    );
    let layout = print(&source);
    let lines = page_text(&layout, 0);
    assert_eq!(lines[0], "Agreement");
    assert_eq!(lines[1], "1. Sale");
    assert_eq!(lines[2], "Schedule");
    let numbers: Vec<_> = layout
        .lines(0)
        .iter()
        .filter(|line| line.text.contains(" . ."))
        .collect();
    assert_eq!(numbers.len(), 3);
    for (line, page) in numbers.iter().zip(["2", "3", "3"]) {
        assert!(line.text.ends_with(&format!(". {page}")), "{}", line.text);
        // Every number ends at the right margin.
        let right = line.bounds.left + line.bounds.width;
        assert!((right - (layout.page_size(0).0 - 72.)).abs() < 0.5);
        assert_eq!(&source[line.source.bytes.clone()], "[contents]\n");
    }
    // A long title wraps, and its number stands on the last line.
    let last = layout
        .lines(0)
        .iter()
        .rfind(|line| line.text.contains("heading"))
        .unwrap();
    assert_eq!(numbers[2].bounds.top, last.bounds.top);
    assert!(last.bounds.top > numbers[1].bounds.top + 20.);
    assert_eq!(contents_pages(&layout), [2, 3, 3]);

    let pdf = Pdf::new(layout.pdf().unwrap()).unwrap();
    let annotations: Array = pdf.pages()[0].raw().get("Annots").unwrap();
    assert!(annotations.iter::<Dict>().count() >= 3);
}

#[test]
fn a_folio_prints_one_contents_table_and_its_entries_lead_to_their_pages() {
    let once = print("[contents]\n[page break]\n# Sale\n[page break]\n# Price\n");
    let twice = print("[contents]\n[contents]\n[page break]\n# Sale\n[page break]\n# Price\n");
    for page in 0..3 {
        assert_eq!(page_text(&once, page), page_text(&twice, page));
    }
    assert_eq!(contents_pages(&twice), [2, 3]);
    let targets: Vec<_> = twice.page_links(0).iter().map(|link| link.1).collect();
    assert_eq!(targets, [1, 2]);

    let source = "One\n[page break]\nTwo\n[page break]\nThree\n";
    let map = print(source).page_map();
    assert_eq!(map.page_count(), 3);
    for (text, page) in [("One", 0), ("Two", 1), ("Three", 2)] {
        let offset = source.find(text).unwrap() + 1;
        assert_eq!(map.page_at(None, offset), Some(page), "{text}");
    }
}

#[test]
fn sheets_and_slides_have_their_place_among_the_documents() {
    struct Folio(Fields, &'static str);
    impl Resources for Folio {
        fn asset(&self, _: &str) -> io::Result<Vec<u8>> {
            Err(missing())
        }
        fn fields(&self) -> Option<&Fields> {
            Some(&self.0)
        }
        fn is_printed(&self, file: Option<&str>) -> bool {
            file != Some(self.1)
        }
    }
    let first = parse("[contents]\n#. Sale\n   Text\n");
    let middle = parse("#. Price\n   Text\n");
    let last = parse("#. Notices\n   See [](#there).\n#. There {#there}\n   Text\n");
    let sheet = [SheetPart::Text(parse("One\n[page break]\nTwo\n"))];
    let deck = Deck::parse("::: slide\n# Hello\n:::\n\n::: slide\n# Prices\n:::\n");
    let titles = [(0, "Hello".to_owned()), (1, "Prices".to_owned())];
    let made = |left_out| {
        let json = r#"{"footer": "{{page}} of {{pages}}"}"#;
        let folio = Folio(fields(json).unwrap(), left_out);
        let parts = [
            FolioPart::Document(Some("first.fdoc"), &first),
            FolioPart::Sheet {
                file: "sheet.fsheet",
                name: "Numbers",
                parts: &sheet,
            },
            FolioPart::Document(Some("middle.fdoc"), &middle),
            FolioPart::Slides {
                file: "slides.fslides",
                name: "Deck",
                deck: &deck,
                titles: &titles,
                resources: &folio,
            },
            FolioPart::Document(Some("last.fdoc"), &last),
        ];
        layout_folio(&parts, &folio).unwrap()
    };
    let listed = |layout: &PrintLayout| {
        let entries = layout.contents().iter();
        let entries = entries.map(|(entry, page)| {
            let number = entry.number.as_deref().unwrap_or_default();
            format!("{number}{} {page}", entry.title)
        });
        entries.collect::<Vec<_>>()
    };

    let all = made("");
    assert_eq!(all.page_count(), 7);
    assert_eq!(
        listed(&all),
        [
            "1.Sale 1",
            "Numbers 2",
            "2.Price 4",
            "Deck 5",
            "Hello 5",
            "Prices 6",
            "3.Notices 7",
            "4.There 7"
        ]
    );
    let mut targets: Vec<_> = all.page_links(0).iter().map(|link| link.1).collect();
    targets.dedup();
    assert_eq!(targets, [0, 1, 3, 4, 5, 6]);
    assert_eq!(all.running(2).next().unwrap().0, "3 of 7");
    assert_eq!(all.running(6).next().unwrap().0, "7 of 7");
    // Each slide lies on the paper of the folio, with all of it scaled.
    let near = |one: (f32, f32), other: (f32, f32)| {
        (one.0 - other.0).abs() < 0.1 && (one.1 - other.1).abs() < 0.1
    };
    assert!(near(all.page_size(4), (841.89, 595.28)));
    let screen = Folio(
        fields(r#"{"output": "screen", "sides": "two"}"#).unwrap(),
        "",
    );
    let shown = print_slides(&deck, &screen).unwrap();
    assert_eq!(shown.page_size(0), (960., 540.));
    let scale = 841.89 / 960.;
    let (small, large) = (all.lines(4)[0].bounds, shown.lines(0)[0].bounds);
    assert!(near(
        (small.left, small.top),
        (
            large.left * scale,
            (595.28 - 540. * scale) / 2. + large.top * scale
        )
    ));
    assert!((small.width - large.width * scale).abs() < 0.1);
    // A screen has no back, so no empty page comes before the next document.
    let two = [
        FolioPart::Document(Some("first.fdoc"), &first),
        FolioPart::Document(Some("last.fdoc"), &last),
    ];
    assert_eq!(layout_folio(&two, &screen).unwrap().page_count(), 2);
    assert_eq!(all.page_map().page_at(Some("last.fdoc"), 0), Some(6));
    assert_eq!(Pdf::new(all.pdf().unwrap()).unwrap().pages().len(), 7);

    // What is left out keeps its numbers, so the text reads as it does in the folio.
    let less = made("middle.fdoc");
    assert_eq!(less.page_count(), 6);
    assert_eq!(listed(&less)[5], "3.Notices 6");
    assert!(!listed(&less).iter().any(|line| line.contains("Price ")));
    assert!(!listed(&made("sheet.fsheet"))[1].contains("Numbers"));
}

#[test]
fn a_contents_table_longer_than_a_page_continues_on_the_next() {
    let headings: String = (0..80).map(|n| format!("# Part {n}\n")).collect();
    let layout = print(&format!("[contents]\n[page break]\n{headings}"));
    assert_eq!(contents_pages(&layout).len(), 80);
    assert_eq!(contents_pages(&layout)[0], 3);
    assert!(page_text(&layout, 1).contains(&"Part 79"));
}

#[test]
#[ignore = "release benchmark"]
fn pages_of_a_long_agreement() {
    let clause = "   #. The Buyer shall inspect the equipment within ten business days of \
                  delivery and tell the Seller of any defect it finds, as [](#sale) says.\n";
    let source = "# Agreement\n[contents]\n[page break]\n#. Sale {#sale}\n   #. The Seller sells.\n"
        .to_owned() + &format!("#. Inspection\n{}", clause.repeat(12)).repeat(150);
    print(&source);
    let start = std::time::Instant::now();
    let layout = print(&source);
    let map = layout.page_map();
    eprintln!(
        "{} KB, {} pages, {} contents entries: {:.0?}",
        source.len() / 1000,
        map.page_count(),
        contents_pages(&layout).len(),
        start.elapsed()
    );
}

#[test]
#[ignore = "release benchmark"]
fn drawing_one_page_of_a_long_agreement() {
    let clause = "   #. The Buyer shall inspect the equipment within ten business days of \
                  delivery and tell the Seller of any defect it finds, as [](#sale) says.\n";
    for sections in [5, 150] {
        let source = "# Agreement\n#. Sale {#sale}\n   #. The Seller sells.\n".to_owned()
            + &format!("#. Inspection\n{}", clause.repeat(12)).repeat(sections);
        for round in 0..3 {
            let start = std::time::Instant::now();
            let layout = print(&source);
            let laid_out = start.elapsed();
            let image = layout.rasterize(1, 2. * 96. / 72.).unwrap();
            eprintln!(
                "{round}: {} pages laid out in {laid_out:.1?}, one drawn at {}x{} in {:.1?}",
                layout.page_count(),
                image.width(),
                image.height(),
                start.elapsed() - laid_out
            );
        }
    }
}

fn numbers(json: &str, source: &str) -> Vec<Vec<String>> {
    let layout = print_with(json, source);
    let page = |page| layout.line_numbers(page).map(|(text, _)| text.to_owned());
    (0..layout.page_count())
        .map(|index| page(index).collect())
        .collect()
}

#[test]
fn line_numbers_count_as_written_or_as_printed() {
    let long = "A sentence that goes on for some time. ".repeat(6);
    let source = format!("# Title\n\n{long}\nShort\n[page break]\nLast\n");
    let written = r#"{"line_numbers": "written"}"#;
    // One number for each line of the document, however many rows it takes.
    assert_eq!(
        numbers(written, &source),
        [vec!["1", "2", "3", "4"], vec!["6"]]
    );
    let crlf = source.replace('\n', "\r\n");
    assert_eq!(numbers(written, &crlf), numbers(written, &source));

    let rows = print(&source).lines(0).len();
    let counted = |from: usize, to: usize| (from..=to).map(|n| n.to_string()).collect::<Vec<_>>();
    let page = r#"{"line_numbers": "page"}"#;
    assert_eq!(numbers(page, &source), [counted(1, rows), counted(1, 1)]);
    let document = r#"{"line_numbers": "document"}"#;
    let through = [counted(1, rows), counted(rows + 1, rows + 1)];
    assert_eq!(numbers(document, &source), through);
    let fifth = r#"{"line_numbers": "page", "line_number_step": "5"}"#;
    assert_eq!(numbers(fifth, &source)[0], ["5"]);
    assert!(numbers("{}", &source).iter().all(Vec::is_empty));

    // The two edges of a box are lines too, and so are those of code.
    let boxed = format!(
        "One\n::: box {{fill=#eef3f8}}\n{long}\nTwo\n\nThree\n:::\nLast\n```\none\n\n```\nEnd"
    );
    assert_eq!(numbers(written, &boxed), [counted(1, 13)]);
    let rows = print(&boxed).lines(0).len();
    assert!(rows > 13);
    assert_eq!(numbers(document, &boxed), [counted(1, rows)]);
}

#[test]
fn a_box_moves_its_lines_in_and_goes_on_on_the_next_page() {
    let lines = "Line\n".repeat(42);
    let table = "| A | B |\n".repeat(12);
    let source = format!(
        "Before\n::: box {{fill=#ff0000 corner=8 padding=10,20}}\n- Item\n{table}{lines}:::\nAfter\n"
    );
    let layout = print(&source);
    assert_eq!(layout.page_count(), 2);
    let edge = layout.lines(0)[0].bounds;
    // The line between them is the upper edge, which runs through its middle.
    let half = edge.height / 2.;
    let first = layout.lines(0)[2].bounds;
    assert!((first.left - edge.left - 20.).abs() < 0.1);
    assert!((first.top - edge.top - edge.height - half - 10.).abs() < 0.1);
    // The text on the second page starts below the room in the box.
    let below = layout.lines(1)[0].bounds;
    assert!((below.top - edge.top - 10.).abs() < 0.1);
    let last = layout.lines(1).last().unwrap().bounds;
    assert!((last.left - edge.left).abs() < 0.1);
    // Red from the first line in the box to the last, on both pages, and nowhere else.
    let red = |page: usize| {
        let image = layout.rasterize(page, 1.).unwrap();
        let x = edge.left as u32 + 10;
        let rows = (0..image.height()).filter(|&y| image.get_pixel(x, y).0[..3] == [255, 0, 0]);
        let rows: Vec<_> = rows.collect();
        assert_eq!(rows.len() as u32, rows[rows.len() - 1] - rows[0] + 1);
        (rows[0] as f32, rows[rows.len() - 1] as f32 + 1.)
    };
    let (top, bottom) = red(0);
    assert!((top - edge.top - edge.height - half).abs() < 1.5);
    let foot = layout.lines(0).last().unwrap().bounds;
    assert!((bottom - foot.top - foot.height - 10.).abs() < 1.5);
    let (top, bottom) = red(1);
    assert!((top - edge.top).abs() < 1.5);
    assert!((last.top - bottom - half).abs() < 1.5);
}

#[test]
fn code_is_monospaced_between_its_edges() {
    let layout = print("#. Item\n   ```rust\n   iii\n     MMM\n   ```\nEnd\n");
    let words = page_text(&layout, 0);
    assert_eq!(words[2..4], ["iii", "  MMM"]);
    let lines = layout.lines(0);
    // The item, the edge, two lines, the edge and the end.
    assert_eq!(lines.len(), 6);
    let width = |line: usize| lines[line].bounds.width;
    assert!((width(3) - width(2) * 5. / 3.).abs() < 0.1);
}

#[test]
fn line_numbers_stand_in_the_margin_beside_their_line_and_move_nothing() {
    let source = "# Title\nText\n\n|= A |= B |\n| one | two |\n";
    let plain = print(source);
    let numbered = print_with(r#"{"line_numbers": "written"}"#, source);
    assert_eq!(page_text(&numbered, 0), page_text(&plain, 0));
    for (a, b) in numbered.lines(0).iter().zip(plain.lines(0)) {
        assert_eq!(a.bounds, b.bounds);
    }
    let labels: Vec<_> = numbered.line_numbers(0).collect();
    assert_eq!(
        labels.iter().map(|label| label.0).collect::<Vec<_>>(),
        ["1", "2", "3", "4", "5"]
    );
    let title = plain.lines(0)[0].bounds;
    assert!(labels[0].1 > title.top && labels[0].1 < title.top + title.height);
    assert!(labels.windows(2).all(|pair| pair[0].1 < pair[1].1));
    // Ink in the left margin, and none in the plain print.
    let ink = |layout: &PrintLayout| {
        let image = layout.rasterize(0, 2.).unwrap();
        let marked = image
            .enumerate_pixels()
            .filter(|(x, y, pixel)| (72..140).contains(x) && *y < 1000 && pixel.0[0] < 230);
        marked.count()
    };
    assert_eq!(ink(&plain), 0);
    assert!(ink(&numbered) > 20);
}

#[test]
fn line_numbers_keep_away_from_the_text_and_the_edge_of_the_paper() {
    // The first and last ink left of the text, in points.
    let ink = |json: &str, lines: usize| {
        let layout = print_with(json, &"Text\n".repeat(lines));
        let margin = layout.lines(0)[0].bounds.left;
        let image = layout.rasterize(layout.page_count() - 1, 2.).unwrap();
        let columns: Vec<_> = image
            .enumerate_pixels()
            .filter(|(x, y, pixel)| *x < (margin * 2.) as u32 - 1 && *y < 1500 && pixel.0[0] < 230)
            .map(|(x, ..)| x as f32 / 2.)
            .collect();
        let first = columns.iter().copied().fold(f32::MAX, f32::min);
        (first, margin - columns.into_iter().fold(0., f32::max))
    };
    let (_, gap) = ink(r#"{"line_numbers": "written"}"#, 9);
    assert!((17.0..21.).contains(&gap), "{gap}");
    let compact = r#"{"line_numbers": "written", "margins": "MARGIN", "line_number_size": "12"}"#;
    let (edge, gap) = ink(&compact.replace("MARGIN", "compact"), 500);
    assert!(edge >= 9. && gap >= 5., "{edge} {gap}");
}

#[test]
fn a_footnote_has_no_line_number() {
    let source = "Text[footnote: Note. \\ More.].\nNext\n";
    for count in ["written", "page"] {
        let house = format!(r#"{{"line_numbers": "{count}"}}"#);
        assert_eq!(numbers(&house, source), [["1", "2"]], "{count}");
    }
}

#[test]
fn the_text_after_a_footnote_is_in_its_line_and_not_at_the_foot_of_the_page() {
    let source = "First\nText[footnote: Note.] and after\n";
    let layout = print(source);
    let (_, down) = layout
        .place_of(None, source.find("after").unwrap())
        .unwrap();
    let line = layout.lines(0)[1].bounds;
    assert!((line.top..line.top + line.height).contains(&down), "{down}");
}

#[test]
fn text_at_is_the_way_back_from_place_of() {
    let line = "The buyer inspects the goods within ten days of their arrival at the port. ";
    let source = format!("# Title\n{}\n", format!("{}\n", line.repeat(5)).repeat(30));
    let layout = print(&source);
    assert!(layout.page_count() > 1);
    let mut last = 0;
    for page in 0..layout.page_count() {
        for step in 0..200 {
            let down = layout.page_size(0).1 * step as f32 / 200.;
            let (part, offset) = layout.text_at(page, down).unwrap();
            assert_eq!(part, None);
            assert!(
                offset >= last,
                "page {page} at {down}: {offset} before {last}"
            );
            last = offset;
        }
        for line in layout.lines(page) {
            let middle = line.bounds.top + line.bounds.height / 2.;
            let (_, offset) = layout.text_at(page, middle).unwrap();
            let (back, down) = layout.place_of(None, offset).unwrap();
            assert_eq!(back, page);
            // Within one letter of the line.
            let letter = line.bounds.height / line.source.bytes.len() as f32;
            assert!((down - middle).abs() <= letter, "{down} for {middle}");
        }
    }
}

#[test]
fn every_side_can_have_a_margin_and_every_paragraph_some_room() {
    let layout = print_with(
        r#"{"paper": "legal", "margins": "normal, top 2 in, left 1.5 in"}"#,
        "Text\n",
    );
    assert_eq!(layout.page_size(0), (612., 1008.));
    let bounds = layout.lines(0)[0].bounds;
    assert_eq!((bounds.left, bounds.top), (108., 144.));

    let source = "# Title\nOne\n\n- Two\n|= A |\n| b |\nEnd\n";
    let (plain, roomy) = (
        print(source),
        print_with(r#"{"paragraph_spacing": "10"}"#, source),
    );
    let top = |layout: &PrintLayout, line: usize| layout.lines(0)[line].bounds.top;
    // Under the title, the text, the empty line and the bullet, and not under
    // a row of a table.
    for (line, more) in [0., 10., 20., 30., 40., 40., 40.].into_iter().enumerate() {
        let moved = top(&roomy, line) - top(&plain, line);
        assert!((moved - more).abs() < 0.01, "line {line} moved {moved}");
    }
    // Between two lines is the larger of their two rooms, not both.
    let source = "One\nTwo {above=6}\nThree {above=18 below=4}\nFour {above=5}\n";
    let (plain_text, spaced) = (
        print("One\nTwo\nThree\nFour\n"),
        print_with(r#"{"paragraph_spacing": "10"}"#, source),
    );
    for (line, more) in [0., 10., 28., 33.].into_iter().enumerate() {
        let moved = top(&spaced, line) - top(&plain_text, line);
        assert!((moved - more).abs() < 0.01, "line {line} moved {moved}");
    }
    // The last line of a page needs no room under it.
    let count = |json: &str| {
        let layout = print_with(json, &"Line\n".repeat(200));
        layout.lines(0).len()
    };
    let height = plain.lines(0)[1].bounds.height;
    let room = 841.8898 - 144.;
    assert_eq!(count("{}"), (room / height) as usize);
    let expected = ((room + 10.) / (height + 10.)) as usize;
    assert_eq!(count(r#"{"paragraph_spacing": "10"}"#), expected);
}

/// The header and footer of each page, with where they start.
fn running(layout: &PrintLayout) -> Vec<Vec<(&str, i32)>> {
    let page = |page| layout.running(page).map(|(text, x)| (text, x as i32));
    (0..layout.page_count())
        .map(|index| page(index).collect())
        .collect()
}

#[test]
fn the_back_of_a_sheet_has_its_edges_the_other_way_round() {
    let source = "One\n[page break]\nTwo\n[page break]\nThree\n";
    let two = print_with(
        r#"{"paper": "letter", "sides": "two", "margins": "normal, left 2 in", "header": "Ref | Title", "footer": "none", "line_numbers": "page"}"#,
        source,
    );
    let left = |page: usize| two.lines(page)[0].bounds.left;
    assert_eq!([left(0), left(1), left(2)], [144., 72., 144.]);
    let edges = running(&two);
    assert_eq!(edges[0], edges[2]);
    assert_eq!(edges[0][0], ("Ref", 144));
    assert_eq!(edges[1][0], ("Title", 72));
    // Both end where the text of the page ends.
    assert!(edges[1][1].0 == "Ref" && edges[1][1].1 > 400);
    assert!(edges[0][1].0 == "Title" && edges[0][1].1 > 400);
}

#[test]
fn a_header_goes_on_into_the_next_documents_until_one_has_its_own() {
    let two = "Text\n[page break]\nMore\n";
    let documents = [
        ("text", two.to_owned()),
        (
            "own",
            // It holds for the whole document, wherever it stands.
            "Text\n[page break]\nMore\n[header]\n  Own\n[header] {pages=first}\n  First\n".into(),
        ),
        ("same", two.to_owned()),
        ("cover.fdoc", "[footer]\n  Private\nAgreement\n".into()),
        (
            "after",
            format!("[footer]\n[footer] {{pages=first}}\n  Sign\n{two}"),
        ),
        ("wide", format!("[header] {{pages=even}}\n  Even\n{two}")),
    ];
    let parsed = documents
        .each_ref()
        .map(|(file, text)| (*file, parse(text)));
    let documents: Vec<_> = parsed
        .iter()
        .map(|(file, text)| (Some(*file), text))
        .collect();
    let resources = Bound {
        fields: Fields::from_json(br#"{"header": "Folio"}"#).unwrap(),
        cover: folio_format::Cover::Top,
    };
    let layout = folio_print::layout_documents(&documents, &resources).unwrap();
    let texts = |page: usize| {
        let edges = layout.running(page).map(|(text, _)| text);
        let mut edges: Vec<_> = edges.collect();
        edges.sort();
        edges.join(" ")
    };
    assert_eq!(
        (0..layout.page_count()).map(texts).collect::<Vec<_>>(),
        [
            // Those of the folio.
            "1 Folio", "2 Folio", // Its own.
            "3 First", "4 Own", // That of the document before.
            "5 Own", "6 Own",   // A cover has only its own.
            "Private", // What stood before the cover goes on.
            "Own Sign", "Own", // Only the even pages have its own.
            "Folio", "Even",
        ]
    );
    // Its lines are no lines of the text.
    assert_eq!(layout.lines(3).len(), 1);
}

/// A folio whose documents have a kind of page each.
struct Bound {
    fields: Fields,
    cover: folio_format::Cover,
}

impl Resources for Bound {
    fn asset(&self, _: &str) -> io::Result<Vec<u8>> {
        Err(missing())
    }

    fn fields(&self) -> Option<&Fields> {
        Some(&self.fields)
    }

    fn cover(&self, file: Option<&str>) -> Option<folio_format::Cover> {
        (file == Some("cover.fdoc")).then_some(self.cover)
    }
}

#[test]
fn a_cover_has_no_edges_and_does_not_count() {
    use folio_format::Cover;

    let cover = parse("# Agreement\nBetween us[footnote: Note]\n");
    let text = parse("[contents]\n[page break]\n# Sale\nText\n");
    let bound = |json: &str, cover_at| {
        let resources = Bound {
            fields: Fields::from_json(json.as_bytes()).unwrap(),
            cover: cover_at,
        };
        let documents = [(Some("cover.fdoc"), &cover), (Some("text.fdoc"), &text)];
        folio_print::layout_documents(&documents, &resources).unwrap()
    };
    let json = r#"{"footer": "{{page}} of {{pages}}", "line_numbers": "page"}"#;
    let top = bound(json, Cover::Top);
    assert_eq!(top.page_count(), 3);
    let texts: Vec<Vec<_>> = running(&top)
        .into_iter()
        .map(|page| page.into_iter().map(|(text, _)| text).collect())
        .collect();
    assert_eq!(texts, [vec![], vec!["1 of 2"], vec!["2 of 2"]]);
    assert_eq!(contents_pages(&top), [2]);
    assert_eq!(top.line_numbers(0).count(), 0);
    assert_eq!(top.line_numbers(1).next().unwrap().0, "1");

    // The text moves down as one, and the note stays at the foot.
    let (middle, bottom) = (bound(json, Cover::Middle), bound(json, Cover::Bottom));
    let at = |layout: &PrintLayout, line: usize| layout.lines(0)[line].bounds.top;
    let moved = at(&bottom, 0) - at(&top, 0);
    assert!(moved > 500.);
    assert!((at(&middle, 0) - at(&top, 0) - moved / 2.).abs() < 0.01);
    assert!((at(&bottom, 1) - at(&top, 1) - moved).abs() < 0.01);
    assert_eq!(at(&bottom, 2), at(&top, 2));
    assert_eq!(
        bottom.place_of(Some("cover.fdoc"), 0).unwrap().1,
        at(&bottom, 0)
    );

    // On both sides of the paper, the back of the cover is empty.
    let two = bound(r#"{"sides": "two", "watermark": "DRAFT"}"#, Cover::Top);
    assert_eq!(two.page_count(), 4);
    assert!(two.lines(1).is_empty());
    assert_eq!(contents_pages(&two), [2]);
    let blank = two.rasterize(1, 1.).unwrap();
    assert!(blank.pixels().all(|pixel| pixel.0[0] > 250));
    assert_eq!(running(&two)[2][0].0, "1");
}

/// Prices are printed sideways.
struct SidewaysPrices(Fields);

impl Resources for SidewaysPrices {
    fn asset(&self, _: &str) -> io::Result<Vec<u8>> {
        Err(io::ErrorKind::NotFound.into())
    }

    fn fields(&self) -> Option<&Fields> {
        Some(&self.0)
    }

    fn pages(&self, file: Option<&str>) -> folio_format::OwnPages {
        folio_format::OwnPages {
            landscape: file == Some("prices.fdoc"),
            ..Default::default()
        }
    }
}

#[test]
fn each_document_prints_on_pages_of_its_own_direction() {
    let fields = Fields::from_json(
        br#"{"paper": "letter", "header": "Left | Right", "watermark": "DRAFT"}"#,
    )
    .unwrap();
    let resources = SidewaysPrices(fields);
    let long = "A sentence that runs on until it needs another line of the page. ".repeat(6);
    let agreement = parse(&format!(
        "[contents]\n\n# Agreement\n\n{long}[footnote: {long}]"
    ));
    let prices = parse(&format!(
        "# Prices\n\n{long}[footnote: {long}]\n\n[page break]\n\nMore"
    ));
    let layout = folio_print::layout_documents(
        &[
            (Some("text.fdoc"), &agreement),
            (Some("prices.fdoc"), &prices),
            (Some("end.fdoc"), &agreement),
        ],
        &resources,
    )
    .unwrap();
    let sizes: Vec<_> = (0..layout.page_count())
        .map(|page| layout.page_size(page))
        .collect();
    let (upright, sideways) = ((612., 792.), (792., 612.));
    assert_eq!(sizes, [upright, sideways, sideways, upright]);
    for (page, (width, height)) in sizes.iter().enumerate() {
        let lines = layout.lines(page);
        let right = lines
            .iter()
            .map(|line| line.bounds.left + line.bounds.width);
        let right = right.fold(0., f32::max);
        let last = lines
            .iter()
            .map(|line| line.bounds.top + line.bounds.height);
        let last = last.fold(0., f32::max);
        assert!(right <= width - 72. + 0.5, "page {page} runs to {right}");
        if page != 2 {
            // The text fills the page's own width, and the note stands at its foot.
            assert!(
                right > width - 72. - 60.,
                "page {page} only runs to {right}"
            );
            assert!(
                (last - (height - 72.)).abs() < 0.01,
                "page {page} ends at {last}"
            );
        }
    }
    assert_eq!(contents_pages(&layout), [1, 2, 4]);
    let pdf = Pdf::new(layout.pdf().unwrap()).unwrap();
    for (page, size) in pdf.pages().iter().zip(&sizes) {
        assert_eq!(page.base_dimensions(), *size);
    }
}

/// Every document in two columns, with its footnotes at its end.
struct InColumns;

impl Resources for InColumns {
    fn asset(&self, _: &str) -> io::Result<Vec<u8>> {
        Err(missing())
    }

    fn pages(&self, _: Option<&str>) -> folio_format::OwnPages {
        folio_format::OwnPages {
            columns: folio_format::Columns::Two,
            notes: folio_format::NotePlace::End,
            ..Default::default()
        }
    }
}

#[test]
fn text_in_columns_goes_on_beside_itself_and_its_notes_come_last() {
    let mut text = "First[footnote: Once] line\n".to_owned();
    text.push_str(&"A line\n".repeat(60));
    text.push_str("[page break]\nAfter[footnote: Twice]\n");
    let document = parse(&text);
    let layout = folio_print::layout(&document, &InColumns).unwrap();
    // The second column takes what the first has no room for, and a break ends both.
    assert_eq!(layout.page_count(), 2);
    let lines = layout.lines(0);
    let lefts: std::collections::BTreeSet<_> =
        lines.iter().map(|line| line.bounds.left as i32).collect();
    assert_eq!(lefts.len(), 2, "{lefts:?}");
    let second = lines
        .iter()
        .position(|line| line.bounds.left as i32 != *lefts.first().unwrap())
        .unwrap();
    assert_eq!(lines[second].bounds.top, lines[0].bounds.top);
    // The notes follow the last line, numbered as in the text.
    let last = layout.lines(1);
    assert_eq!(last.len(), 3);
    let words = |line: &folio_print::TextLine| &text[line.source.bytes.clone()];
    assert!(words(&last[1]).contains("Once"));
    assert!(words(&last[2]).contains("Twice"));
}
