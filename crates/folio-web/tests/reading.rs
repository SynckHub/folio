use folio_package::{Container, Entries};
use folio_web::Reading;
use sheet_format::{Package, TabFile};

const SHEET: &str = "\
::: text About
# <b>Terms</b> & **conditions**
:::

::: grid Terms {rows=5 columns=3}
A {width=180}
B1:B3 {format=\"£#,##0.00\"}
B1:B3 {scale=\"#f8696b #ffeb84 50% #63be7b\"}
A5 {link=\"javascript:alert(1)\"}
C5 {link=\"https://example.org/?a=\\\"><script>\"}
A2 {bold fill=#f0f4fa}

| <img src=x onerror=alert(1)> | 1200.5 | a
| Escrow | =B1*2 | b
| *Late* | 3 | c
| Joined | < | d
| Bad | 1 | Good
:::

::: table Payments
Client
Paid {number format=\"#,##0\" total=sum}
Contract {file}

| Anna | 40 | Deals/Lease.pdf
| Ben | 60 |
:::
";

/// A folio with one of each.
fn folio() -> Vec<u8> {
    let mut entries = Entries::new();
    let text = b"# Agreement\n\nThe seller delivers.\n\n1. One\n1. Two\n";
    Container::add_document(&mut entries, "Agreement", text).unwrap();
    Container::add_document(&mut entries, "Annex", b"1. Three\n").unwrap();
    let deck = b"::: slide\n# Offer\nFor the buyer\n:::\n\n::: slide\n# Price\n:::\n";
    Container::add_slides(&mut entries, "Pitch", deck).unwrap();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("Deal.folio");
    folio_package::write_file(&path, &Container::to_bytes(&entries).unwrap()).unwrap();
    let mut package = Package::open(&path).unwrap();
    package.tabs.push(TabFile {
        file: "Prices.fsheet".into(),
        name: "Prices".into(),
        text: SHEET.into(),
        ..TabFile::default()
    });
    package.save(Default::default()).unwrap();
    std::fs::read(&path).unwrap()
}

/// The file can come from anybody, so what it says never becomes part of the page's own code.
#[test]
fn a_folio_from_anybody_is_read_in_a_page() {
    let bytes = folio();
    if let Some(to) = std::env::var_os("FOLIO_WEB_EXAMPLE") {
        std::fs::write(to, &bytes).unwrap();
    }
    let reading = Reading::open(&bytes).unwrap();
    let names: Vec<_> = reading.parts().map(|part| part.name()).collect();
    assert_eq!(names, ["Agreement", "Annex", "Pitch", "Prices"]);
    for index in 0..3 {
        assert!(reading.pdf(index).unwrap().starts_with(b"%PDF"));
    }
    assert!(reading.pdf(3).is_err());
    let page = reading.sheet(3).unwrap();
    assert_eq!(page.left_out, 0);
    let html = page.html;
    for wanted in [
        "&lt;b&gt;Terms&lt;/b&gt; &amp; <b>conditions</b>",
        "&lt;img src=x onerror=alert(1)&gt;",
        "£2,401.00",
        "background-color:#f0f4fa",
        "<i>Late</i>",
        ">Lease.pdf<",
        ">100</td>",
    ] {
        assert!(html.contains(wanted), "{wanted}\n{html}");
    }
    for never in ["<script", "<img src=x", "javascript:"] {
        assert!(!html.contains(never), "{never}\n{html}");
    }
}
