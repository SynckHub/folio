// The integration executable runs without libtest so AppKit calls happen on
// the actual process main thread.
#[cfg(target_os = "macos")]
fn main() {
    use folio_spell::{Misspelling, SpellChecker};

    assert!(
        std::thread::spawn(|| SpellChecker::new().is_err())
            .join()
            .unwrap()
    );
    let checker = SpellChecker::new().expect("open macOS spell checker");
    let languages = checker.languages();
    assert!(languages.iter().all(|tag| !tag.contains('_')));

    let spanish = languages
        .iter()
        .find(|tag| *tag == "es" || tag.starts_with("es-"));
    if let Some(spanish) = spanish {
        assert!(checker.supports_language(spanish));
        assert!(
            checker
                .check("El contrato fue firmado.", Some(spanish))
                .is_empty()
        );
        assert_eq!(
            checker.check("El contrrato fue firmado.", Some(spanish)),
            [Misspelling { range: 3..12 }]
        );
        println!("Passed explicit Spanish spelling");
    } else {
        println!("Skipped Spanish spelling: macOS has no Spanish dictionary installed");
    }

    let Some(english) = languages
        .iter()
        .find(|tag| *tag == "en" || tag.starts_with("en-"))
    else {
        println!("Skipped English spelling: macOS has no English dictionary installed");
        return;
    };
    let english = if english == "en" { "en-US" } else { english };
    let language = Some(english);
    assert!(checker.supports_language(&english.to_ascii_uppercase()));
    assert!(!checker.supports_language("zxx"));
    assert!(
        checker
            .check("The agrement was signed.", Some("zxx"))
            .is_empty()
    );
    assert!(checker.suggestions("agrement", Some("zxx")).is_empty());
    assert_eq!(
        checker.check("The agrement was signed.", language),
        [Misspelling { range: 4..12 }]
    );
    assert_eq!(
        checker.check("The agrement was signed. The agrement was filed.", language),
        [Misspelling { range: 4..12 }, Misspelling { range: 29..37 }]
    );
    assert!(
        checker
            .suggestions("agrement", language)
            .iter()
            .any(|word| word == "agreement")
    );
    assert!(checker.check("agreement", language).is_empty());
    if let Some(spanish) = spanish {
        assert_eq!(
            checker.check("Se firmó el contrrato.", Some(spanish)),
            [Misspelling { range: 13..22 }]
        );
        assert_eq!(
            checker.check("The agrement was signed.", language),
            [Misspelling { range: 4..12 }]
        );
    }
    assert!(
        checker
            .check("Café 🇪🇸 agrement", language)
            .contains(&Misspelling { range: 15..23 })
    );

    checker.ignore("agrement");
    assert!(
        checker
            .check("The agrement was signed.", language)
            .is_empty()
    );
    let other = SpellChecker::new().expect("open a second macOS spell checker");
    assert_eq!(
        other.check("The agrement was signed.", language),
        [Misspelling { range: 4..12 }]
    );
    println!(
        "Passed English spelling, suggestions, byte ranges, and session isolation ({english})"
    );

    if std::env::args().any(|arg| arg == "--measure") {
        measure(&other, english);
    }
}

#[cfg(target_os = "windows")]
fn main() {}

#[cfg(target_os = "macos")]
fn measure(checker: &folio_spell::SpellChecker, english: &str) {
    use std::{hint::black_box, time::Instant};

    const CLAUSES: [&str; 4] = [
        "The parties agree that the buyer shall pay the purchase price on the closing date. The seller shall deliver possession of the property and all documents reasonably required to record the transfer. Each party shall bear its own costs and cooperate in good faith to complete the transaction as agreed.",
        "Any notice required under this agreement shall be in writing and delivered to the address most recently specified by the receiving party. A notice delivered after normal business hours shall be deemed received on the next business day. Either party may change its address by giving notice under this provision.",
        "If either party fails to perform a material obligation, the other party may give written notice describing the failure. The receiving party shall have thirty days to remedy the failure. If the failure remains unresolved, the other party may terminate the agreement and seek any relief available under applicable law.",
        "This agreement is governed by the law of the jurisdiction in which the property is situated. Each party submits to the jurisdiction of the courts of that place for any dispute arising from this agreement. The parties may seek interim relief from any court with authority to grant such relief.",
    ];
    let paragraphs: Vec<_> = (0..100)
        .map(|index| {
            let clause = CLAUSES[index % CLAUSES.len()];
            if index % 5 == 0 {
                clause.replacen("the ", "teh ", 1)
            } else {
                clause.to_owned()
            }
        })
        .collect();
    let document = paragraphs.join("\n\n");
    assert_eq!(document.split_whitespace().count(), 5_000);

    // Automatic language uses unified checking, which also returns non-spelling
    // results; a correctly spelled phrase must not be flagged.
    assert!(checker.check("Drafting note", None).is_empty());
    assert_eq!(
        checker.check("Drafting note\n\nKeep it confidntial.", None),
        [folio_spell::Misspelling { range: 23..34 }]
    );

    for (mode, language) in [
        ("system language preference", None),
        (english, Some(english)),
    ] {
        let results = checker.check(&document, language);
        println!("{mode}: {} spelling results in 5,000 words", results.len());
        for (label, inputs) in [
            ("5,000 words", vec![document.as_str(); 20]),
            (
                "50-word paragraph",
                paragraphs.iter().map(String::as_str).collect(),
            ),
        ] {
            let mut timings: Vec<_> = inputs
                .into_iter()
                .map(|input| {
                    let start = Instant::now();
                    black_box(checker.check(black_box(input), language));
                    start.elapsed()
                })
                .collect();
            timings.sort_unstable();
            let p50 = timings[timings.len().div_ceil(2) - 1].as_secs_f64() * 1_000.0;
            let p95 = timings[(timings.len() * 95).div_ceil(100) - 1].as_secs_f64() * 1_000.0;
            println!(
                "{label}: {p50:.3} ms p50 / {p95:.3} ms p95 ({} checks)",
                timings.len()
            );
        }
    }
}
