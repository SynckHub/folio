use folio_format::{Fields, parse, terms};
use std::hint::black_box;
use std::time::Instant;

#[test]
#[ignore = "release benchmark"]
fn parse_and_edit_100000_lines() {
    let section = concat!(
        "## 4.2 Payment terms {#payment}\n",
        "\n",
        "The **buyer** will pay within 30 days of invoice.\n",
        "The amount is due in euros unless otherwise agreed.\n",
        "\n",
        "#. Confirm [the terms](#payment) with {{buyer}}.\n",
        "   #. Record *any exceptions*.\n",
        "\n",
        "- Send the signed copy to both parties.\n",
        "\n",
    );
    let source = section.repeat(10_000);
    assert_eq!(source.lines().count(), 100_000);
    let middle = section.len() * 5_000 + section.find("within").unwrap();
    let mut parse_times = Vec::new();
    let mut edit_times = Vec::new();
    for _ in 0..11 {
        let start = Instant::now();
        let mut document = black_box(parse(black_box(&source)));
        parse_times.push(start.elapsed());
        let start = Instant::now();
        let changes = black_box(document.edit(middle..middle, "x").unwrap());
        edit_times.push(start.elapsed());
        assert_eq!(changes.old.len(), 2);
        assert_eq!(changes.new.len(), 2);
        assert_eq!(
            document,
            parse(&[&source[..middle], "x", &source[middle..]].concat())
        );
    }
    parse_times.sort();
    edit_times.sort();
    println!(
        "{} lines, {} bytes, median of 11: full parse {:.3} ms, one-byte insertion {:.3} ms",
        source.lines().count(),
        source.len(),
        parse_times[5].as_secs_f64() * 1000.,
        edit_times[5].as_secs_f64() * 1000.
    );
}

/// A folio-wide analysis runs on the window's thread, so it must fit a frame.
#[test]
#[ignore = "release benchmark"]
fn terms_of_a_long_agreement() {
    let mut source = String::new();
    for index in 0..60 {
        source += &format!(
            "#. **\"Special Term {}\"** means something.\n",
            letters(index)
        );
    }
    for index in 0..3_000 {
        source += &format!(
            "#. The Seller shall, under Special Term {}, deliver to the Buyer every Closing \
             Document and **all** other papers on the date in clause [](#x) that the parties \
             agree in writing, and the Special Term {} applies to the Closing Document.\n",
            letters(index % 60),
            letters((index * 7) % 60),
        );
    }
    let document = parse(&source);
    let fields = Fields::default();
    let mut times: Vec<_> = (0..20)
        .map(|_| {
            let start = Instant::now();
            let found = terms(std::iter::once(&document), &fields);
            assert_eq!(found.terms.len(), 60);
            start.elapsed()
        })
        .collect();
    times.sort();
    println!(
        "{} KB: median {:?}",
        source.len() / 1024,
        times[times.len() / 2]
    );
}

fn letters(index: usize) -> String {
    let letter = |index: usize| char::from(b'a' + index as u8);
    format!("X{}{}", letter(index / 26), letter(index % 26))
}
