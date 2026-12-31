use std::{collections::HashMap, io};

use folio_package::{Comment, CommentAnchor, CommentThread, Container, Entries, Folio};
use publish::Publisher;
use slide_format::{
    Deck,
    motion::{Act, Effect, Motion, MotionLook, Repeat, Transition, Turn},
};
use slide_powerpoint::{Loss, export, import};

#[derive(Default)]
struct Files(HashMap<String, Vec<u8>>, folio_format::Fields);

impl folio_format::Resources for Files {
    fn asset(&self, path: &str) -> io::Result<Vec<u8>> {
        let bytes = self.0.get(path).cloned();
        bytes.ok_or(io::ErrorKind::NotFound.into())
    }

    fn fields(&self) -> Option<&folio_format::Fields> {
        Some(&self.1)
    }
}

const DECK: &str = "\
::: look {font=Arial accent=#1f4e79 footer=\"Project Alder\" guides=x2,x14,y1.25}
:::

::: slide {cover}
# Project Alder
## Discussion materials
:::

::: slide
# Six buyers could pay more
[text] {at=1,2 box=6x4}
  - All consents are in
    - For **eighteen** months
      or more
    of all of them
  1. First sign
     and then pay

  A link to [the site](https://example.com).
[table] {at=8,2 box=7x3}
  |= Buyer {width=50%} |= Offer {width=50% align=right} |
  | Alder | 4.2 |
  | Birch | < |
[speaker]
  Start with Alder:

  1. **who** they are
     - and [where](https://example.com)
     and since when
  2. what they pay
:::

::: slide {fill=accent-10 fade=\"#ffffff out\" hidden}
# A slide to keep back
[text] {shape=arrow fill=accent align=center vertical=middle at=1,3 box=3x1}
  Next
[text] {shape=rounded fill=#eff7fc fade=\"accent-20 down-left\" line-spacing=1.5 paragraph-spacing=12 margin=10,8,6,40 at=5,3 box=6x3}
  **Painful,** but there
  A second line
[text] {shape=right-triangle fill=accent flip=horizontal shadow at=1,6 box=2x2}
[text] {shape=callout fill=accent flip=both shadow turn=20 at=4,6.5 box=3x1.5}
[text] {at=8,7 box=4x1}
  In another font {font=Georgia}
:::
";

#[test]
fn a_deck_comes_back_from_powerpoint_as_it_was() {
    let out = export(&Deck::parse(DECK), &Files::default(), &[]).unwrap();
    assert_eq!(out.losses, []);
    let back = import(&out.bytes, &|_| false).unwrap();
    assert_eq!(back.losses, []);
    assert_eq!(back.source, DECK);
    // The font of a whole text comes back as that of its words.
    let whole = DECK
        .replace("at=8,7 box=4x1", "font=Georgia at=8,7 box=4x1")
        .replace("another font {font=Georgia}", "another font");
    let out = export(&Deck::parse(&whole), &Files::default(), &[]).unwrap();
    assert_eq!(import(&out.bytes, &|_| false).unwrap().source, DECK);
}

#[test]
fn comments_go_there_and_back_with_their_answers() {
    let thread = |about: &str, words: &[(&str, &str)], resolved| {
        let start = DECK.find(about).unwrap();
        let anchor = CommentAnchor::at(DECK, start..start + about.len()).unwrap();
        let mut comments = words.iter().map(|(author, text)| {
            let created = "2026-12-20T09:30:00Z".to_owned();
            Comment::at((*author).into(), created, (*text).into()).unwrap()
        });
        let mut thread = CommentThread::new(anchor, comments.next().unwrap()).unwrap();
        thread.comments.extend(comments);
        thread.resolved = resolved;
        thread
    };
    let threads = [
        thread(
            "eighteen",
            &[("Ana Ruiz", "Is it <24> & not 18?"), ("Ben", "Eighteen.")],
            false,
        ),
        thread("Birch", &[("Ben", "Did they ask?")], false),
        thread("Next", &[("Ben", "Done")], true),
    ];
    let out = export(&Deck::parse(DECK), &Files::default(), &threads).unwrap();
    assert_eq!(out.losses, [Loss::Comments(1)]);

    let back = import(&out.bytes, &|_| false).unwrap();
    let mut entries = Entries::default();
    let file = back.put_in(&mut entries, "Alder").unwrap();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Alder.folio");
    Container::write(&path, &entries, None, Publisher::default()).unwrap();
    let folio = Folio::open(&path).unwrap();
    let part = folio.parts().iter().find(|part| part.file() == file);
    let said: Vec<Vec<_>> = folio
        .comments(part.unwrap().id())
        .unwrap()
        .iter()
        .map(|thread| {
            let all = thread.comments.iter();
            all.map(|own| (own.author.clone(), own.created.clone(), own.text.clone()))
                .collect()
        })
        .collect();
    let at = "2026-12-20T09:30:00Z";
    let own = |author: &str, text: &str| (author.to_owned(), at.to_owned(), text.to_owned());
    assert_eq!(
        said,
        [
            vec![
                own("Ana Ruiz", "Is it <24> & not 18?"),
                own("Ben", "Eighteen.")
            ],
            vec![own("Ben", "Did they ask?")],
        ]
    );
}

#[test]
fn a_picture_takes_a_free_name_and_a_missing_one_is_said() {
    let mut png = Vec::new();
    let picture = image::RgbImage::from_pixel(4, 2, image::Rgb([200, 30, 30]));
    picture
        .write_to(&mut io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let source = "\
::: slide
# Pictures
![](assets/mine.png) {at=1,2 box=4x2}
![](assets/gone.png) {at=8,2 box=4x2}
:::
";
    let files = Files(
        HashMap::from([("assets/mine.png".into(), png.clone())]),
        Default::default(),
    );
    let out = export(&Deck::parse(source), &files, &[]).unwrap();
    assert_eq!(out.losses, [Loss::Picture(1, "assets/gone.png".into())]);
    let back = import(&out.bytes, &|path| path == "assets/image1.png").unwrap();
    assert_eq!(back.assets, [("assets/image2.png".to_owned(), png)]);
    assert!(back.source.contains("assets/image2.png"), "{}", back.source);
}

/// Knows one part of a sheet: a waterfall that goes below zero.
struct Sheets;

impl folio_format::Resources for Sheets {
    fn asset(&self, _: &str) -> io::Result<Vec<u8>> {
        Err(io::ErrorKind::NotFound.into())
    }

    fn window(&self, _: &folio_format::Window) -> Option<folio_format::Seen> {
        use folio_format::{
            Chart, ChartKind, ChartSeries, ChartWord, ChartWriter, Shown, ShownBody,
        };
        let chart = Chart {
            kind: ChartKind::Waterfall,
            title: Some("Result".into()),
            labels: ["2025", "Costs", "2026"].map(str::to_owned).to_vec(),
            series: vec![ChartSeries {
                name: "Result".into(),
                values: vec![Some(40.), Some(-65.), Some(-25.)],
                format: "#,##0".into(),
                ..Default::default()
            }],
            look: Default::default(),
            today: None,
            writer: ChartWriter {
                number: |value, _, _| format!("{value}"),
                numbers: Default::default(),
                word: |word| match word {
                    ChartWord::Up => "More".into(),
                    ChartWord::Down => "Less".into(),
                    _ => "Sum".into(),
                },
            },
        };
        Some(Ok(std::sync::Arc::new(Shown {
            body: ShownBody::Chart(chart),
            rows: Vec::new(),
            columns: Vec::new(),
            is_grid: false,
            left_out: 0,
        })))
    }
}

#[test]
fn a_part_of_a_sheet_becomes_a_chart_of_powerpoint() {
    let deck = Deck::parse("::: slide\n# Result\n[window Result]\n:::\n");
    let out = export(&deck, &Sheets, &[]).unwrap();
    assert_eq!(out.losses, []);
    let text = |name: &str| {
        let mut file = zip::ZipArchive::new(io::Cursor::new(&out.bytes)).unwrap();
        let mut part = file.by_name(name).unwrap();
        let mut bytes = Vec::new();
        io::Read::read_to_end(&mut part, &mut bytes).unwrap();
        bytes
    };
    let chart = String::from_utf8(text("ppt/charts/chart1.xml")).unwrap();
    // What goes down stands on both sides of zero, with its whole number once.
    for value in ["<c:v>40</c:v>", "<c:v>-25</c:v>", "<a:t>-65</a:t>"] {
        assert!(chart.contains(value), "{value}: {chart}");
    }
    assert_eq!(chart.matches("<a:t>-65</a:t>").count(), 1);
    // The numbers are in the Excel file behind it too.
    assert!(!text("ppt/embeddings/Microsoft_Excel_Sheet1.xlsx").is_empty());
}

#[test]
fn what_moves_comes_back_as_it_was() {
    let source = "\
::: look {font=Arial accent=#1f4e79}
:::

::: slide {transition=\"push left 0.5s\"}
# Three steps to completion
[text] {at=1,2 box=6x3 enter=\"1 fade one-by-one\"}
  - All consents are in
    - For eighteen months
  - Escrow is agreed at 10%
[text] {shape=rounded fill=accent at=1,6 box=3x2 enter=\"2 fly left; 4 zoom\" emphasis=\"2.1 pulse x3\"}
  Sign
[text] {shape=oval fill=orange align=center at=9,5 box=3x2 move=\"3 0,-2 3,-2 1.5s\" exit=\"4 fade 0.5s +0.25s\"}
  Pay
[text] {at=9,2 box=4x2 enter=\"0,5,5.1 wipe left\"}
  With the slide
  Then this
  And this
:::

::: slide {next=10s}
# A group and two that move with it
[text] {shape=rectangle fill=accent group=g1 at=1,3 box=2x2 enter=\"1 fly\"}
[text] {shape=oval fill=accent group=g1 at=4,3 box=2x2 enter=\"1 fly\"}
:::

::: slide {transition=\"morph 1.5s\" next=0.5s}
# Completion
:::
";
    let out = export(&Deck::parse(source), &Files::default(), &[]).unwrap();
    assert_eq!(out.losses, []);
    let back = import(&out.bytes, &|_| false).unwrap();
    assert_eq!(back.losses, []);
    assert_eq!(back.source, source);
}

/// Each effect with each of its ways is known again.
#[test]
fn each_effect_and_transition_has_one_of_powerpoint() {
    let looks = |effect: Effect, act: Option<Act>| {
        let mut looks = vec![MotionLook::new(effect)];
        // The first way is the one that needs no word.
        let ways = effect.ways(act).iter();
        let ways = ways.skip(usize::from(!matches!(effect, Effect::Fade | Effect::Cut)));
        looks.extend(ways.map(|way| MotionLook {
            way: Some(*way),
            ..MotionLook::new(effect)
        }));
        if let Some((_, usual)) = effect.amount().filter(|_| act.is_some()) {
            looks.push(MotionLook {
                amount: Some(usual * 2.),
                seconds: 3.,
                repeat: Repeat::Always,
                ..MotionLook::new(effect)
            });
        }
        for look in &mut looks {
            look.color = effect.has_color().then(|| "red".into());
        }
        looks
    };
    let mut source = "::: look {font=Arial accent=#1f4e79}\n:::\n".to_owned();
    for act in [Act::Enter, Act::Emphasis, Act::Exit] {
        for look in act.effects().iter().flat_map(|own| looks(*own, Some(act))) {
            // It stays as long as the slide does, and nobody can say how fast it comes.
            let mut look = look;
            if look.effect == Effect::Transparent {
                look.seconds = MotionLook::new(look.effect).seconds;
                look.amount = look.amount.map(|_| 80.);
            }
            let motion = Motion {
                turns: vec![Turn { click: 1, after: 0 }],
                one_by_one: false,
                look,
            };
            let name = act.name();
            let text = Motion::write_all(act, &[motion]);
            source += &format!(
                "\n::: slide\n[text] {{shape=oval fill=accent at=1,1 box=2x2 {name}=\"{text}\"}}\n:::\n"
            );
        }
    }
    for look in Effect::TRANSITIONS.iter().flat_map(|own| looks(*own, None)) {
        let text = Transition(look).to_string();
        let text = match text.contains(' ') {
            true => format!("\"{text}\""),
            false => text,
        };
        source += &format!("\n::: slide {{transition={text}}}\n# Slide\n:::\n");
    }
    let out = export(&Deck::parse(&source), &Files::default(), &[]).unwrap();
    let back = import(&out.bytes, &|_| false).unwrap();
    assert_eq!(back.losses, []);
    for (own, was) in back.source.lines().zip(source.lines()) {
        assert_eq!(own, was);
    }
    assert_eq!(back.source, source);
}

#[test]
fn the_languages_of_slides_go_to_powerpoint_and_back() {
    let deck = "\
::: slide
# El precio se pagará al cierre {language=es-ES}
[text] {at=1,2 box=6x4}
  The price is payable at the closing of the sale
  In [force majeure]{language=fr} [Zubr]{language=none} pays
[table] {at=8,2 box=7x3}
  |= Price {width=50%} |= [Precio]{language=es-ES} {width=50%} |
  | One | Two |
:::
";
    for language in [None, Some("en-GB")] {
        let mut files = Files::default();
        if let Some(language) = language {
            files.1.set("language", language).unwrap();
        }
        let out = export(&Deck::parse(deck), &files, &[]).unwrap();
        let back = import(&out.bytes, &|_| false).unwrap();
        assert_eq!(
            back.source
                .split_once(":::\n\n")
                .map_or(&*back.source, |(_, own)| own),
            deck
        );
        assert_eq!(back.language.as_deref(), language);
    }
}
