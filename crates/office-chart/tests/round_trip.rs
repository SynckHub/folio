//! What is written says the same when it is read again.

use folio_format::{
    AxisLook, CellLine, Chart, ChartKind, ChartLook, ChartSeries, ChartWord, ChartWriter, Legend,
    SeriesLook, SeriesMark, TextColor,
};
use folio_print::chart::Colors;
use office_chart::{Labels, Name, Theme, Written, read, series};

fn chart(kind: ChartKind) -> Chart {
    let looks = [
        SeriesLook {
            color: Some(Some(TextColor::Rgb([1, 2, 3]))),
            ..Default::default()
        },
        SeriesLook {
            // With an area it would be a chart of areas with lines, which looks the same.
            mark: (kind.mixes() && kind != ChartKind::Line).then_some(SeriesMark::Area),
            is_right: kind.mixes(),
            line: Some(CellLine::read("3 dashed").unwrap()),
            has_trend: !kind.is_stacked(),
            color: Some(Some(TextColor::Rgb([40, 50, 60]))),
            numbers: Some(true),
            ..Default::default()
        },
        SeriesLook {
            mark: kind.mixes().then_some(SeriesMark::Line),
            is_smooth: kind.mixes() || kind == ChartKind::Scatter,
            is_joined: kind == ChartKind::Scatter,
            points: Some(kind != ChartKind::Scatter),
            color: Some(Some(TextColor::Rgb([70, 80, 90]))),
            ..Default::default()
        },
    ];
    let looks = looks
        .into_iter()
        .take(if kind.has_one_series() { 1 } else { 3 });
    let series = looks.enumerate().map(|(at, look)| ChartSeries {
        name: format!("A & {at}"),
        values: vec![Some(1.5), None, Some(3.)],
        across: match kind {
            ChartKind::Scatter => vec![Some(1.), Some(2.), Some(4.)],
            _ => Vec::new(),
        },
        format: "0.0".into(),
        look,
        ..Default::default()
    });
    let axis = |title: &str| AxisLook {
        title: Some(title.into()),
        least: Some(0.),
        most: Some(9.5),
        format: Some("0.00".into()),
    };
    Chart {
        kind,
        title: Some("Sales & more".into()),
        labels: ["a", "b", "c"].map(str::to_owned).to_vec(),
        series: series.collect(),
        look: ChartLook {
            x: AxisLook {
                title: Some("Month".into()),
                ..Default::default()
            },
            y: axis("Money"),
            right: if kind.mixes() {
                axis("Share")
            } else {
                AxisLook::default()
            },
            legend: Some(Legend::Bottom),
        },
        today: None,
        writer: ChartWriter {
            number: |value, _, _| value.to_string(),
            numbers: Default::default(),
            word: |word: ChartWord| format!("{word:?}"),
        },
    }
}

#[test]
fn every_kind_says_the_same_again() {
    let colors = Colors {
        ink: [0; 3],
        muted: [90; 3],
        border: [200; 3],
        paper: [255; 3],
        is_dark: false,
        accent: None,
    };
    // Office has no timeline and no big number.
    let kinds = ChartKind::ALL.into_iter();
    for kind in kinds.filter(|kind| kind.is_round() || kind.has_axes()) {
        let own = chart(kind);
        let mut all = series(&own, &colors, true);
        for (at, one) in all.iter_mut().enumerate() {
            one.values_from = Some(format!("'My sheet'!$B${at}"));
            one.name_from = Some(format!("Names!$A${at}"));
        }
        let xml = Written {
            chart: &own,
            title_from: (kind == ChartKind::Line).then(|| "Names!$C$1".into()),
            labels: Labels {
                from: Some("Names!$A$1:$B$3".into()),
                is_wide: kind == ChartKind::Column,
            },
            series: all,
            has_hidden: false,
            colors,
            fill: &|[red, green, blue], _| {
                format!(r#"<a:solidFill><a:srgbClr val="{red:02X}{green:02X}{blue:02X}"/></a:solidFill>"#)
            },
            font: "Arial",
            text: 10.,
            ground: Some([255; 3]),
            border: None,
            tail: String::new(),
        }
        .xml();
        let found = read(&xml, &Theme::default()).unwrap_or_else(|| panic!("{kind:?}"));
        if kind == ChartKind::Waterfall {
            assert_eq!(found.kind, ChartKind::Stacked);
            continue;
        }
        assert_eq!(found.kind, kind);
        assert!(!found.is_other, "{kind:?}");
        let title = match kind {
            ChartKind::Line => Name::From("Names!$C$1".into()),
            _ => Name::Text("Sales & more".into()),
        };
        assert_eq!(found.title, Some(title));
        assert_eq!(found.series.len(), own.series.len());
        for (at, one) in found.series.iter().enumerate() {
            assert_eq!(one.name, Some(Name::From(format!("Names!$A${at}"))));
            assert_eq!(one.values, Some(format!("'My sheet'!$B${at}")));
            assert_eq!(one.kept, [Some(1.5), None, Some(3.)]);
        }
        if kind.is_round() {
            continue;
        }
        assert_eq!(found.look, own.look, "{kind:?}");
        for (one, own) in found.series.iter().zip(&own.series) {
            let mut look = own.look.clone();
            // It says what is drawn there by itself.
            look.mark = look.mark.filter(|mark| *mark != kind.mark());
            if kind.mark() == SeriesMark::Column && !kind.mixes() {
                (look.points, look.is_smooth) = (None, false);
            }
            if look.mark.unwrap_or(kind.mark()) == SeriesMark::Column {
                look.points = None;
            }
            // The points of a line have another word for what is usual.
            if look.mark.unwrap_or(kind.mark()) == SeriesMark::Line {
                look.points = look
                    .points
                    .filter(|own| *own != (kind == ChartKind::Scatter));
                if kind == ChartKind::Scatter && !look.is_joined {
                    look.is_joined = look.line.is_some();
                }
            } else if let Some(Some(line)) = &mut look.line {
                // The edge of a block has a colour of its own.
                line.color = Some(TextColor::Black);
            }
            assert_eq!(one.look, look, "{kind:?}");
        }
    }
}
