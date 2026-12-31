//! One number, large, and what it is compared with.

use folio_format::{Chart, shows_a_date};

use super::{Colors, Measure, Text, color_of, cut, format, value};
use crate::SheetAlign;

/// How much wider bold letters are, which are measured as plain ones.
const BOLD: f32 = 1.07;
/// How high all of it is, for the size of the number, and how large the words below it are.
const HEIGHT: f32 = 2.1;
const SMALL: f32 = 0.35;
/// How far it is from the title.
const GAP: f32 = 4.;

/// The texts of a big number, each with its place below the title.
pub struct Big {
    pub number: Text,
    /// What it is compared with, by its name, and how much more or less it is than that.
    pub compared: Option<Text>,
    pub change: Option<Text>,
}

impl Big {
    pub fn texts(self) -> impl Iterator<Item = Text> {
        [Some(self.number), self.compared, self.change]
            .into_iter()
            .flatten()
    }
}

/// How much more or less one is than the other, in percent. Between percentages it would be taken
/// for the points between them, and between days it says nothing.
fn change(chart: &Chart, [first, second]: [(usize, usize); 2]) -> Option<String> {
    let is_plain = |(series, _): (usize, usize)| {
        let format = &chart.series[series].format;
        !format.contains('%') && !shows_a_date(format)
    };
    if !is_plain(first) || !is_plain(second) {
        return None;
    }
    let (now, was) = (
        value(chart, first.0, first.1)?,
        value(chart, second.0, second.1)?,
    );
    let change = (now - was) / was.abs();
    let digits = if change != 0. && change.abs() < 0.0095 {
        "0.0%"
    } else {
        "#,##0%"
    };
    let format = format!("+{digits};\"−\"{digits};0%");
    change
        .is_finite()
        .then(|| chart.writer.write(change, &format))
}

/// The number as large as the room lets it be. There is one if [`super::problem`] finds none.
pub fn big(
    chart: &Chart,
    (width, height): (f32, f32),
    zoom: f32,
    colors: &Colors,
    measure: Measure,
) -> Big {
    let [first, second] = chart.figures();
    let first = first.unwrap_or_default();
    let write = |(series, at): (usize, usize)| {
        value(chart, series, at).map(|value| format(chart, series, value))
    };
    let number = write(first).unwrap_or_else(|| "–".into());
    let top = GAP * zoom;
    let size = ((height - top) / HEIGHT).max(12. * zoom);
    let wide = measure(&number, size) * BOLD;
    let size = match wide > width {
        true => (size * width / wide).max(8. * zoom),
        false => size,
    };
    let own = chart.series.get(first.0).and_then(|own| own.look.color);
    let ink = own.and_then(|_| color_of(chart, first.0, 0, colors));
    let text = |text: String, at: (f32, f32), size: f32, bold: bool, color: [u8; 3]| Text {
        text,
        at,
        size,
        bold,
        color,
        align: SheetAlign::Left,
    };
    let small = (size * SMALL).max(11. * zoom);
    let below = top + size * 1.5;
    let said = second.and_then(|second| Some((second, write(second)?)));
    let change = said
        .as_ref()
        .and_then(|(second, _)| change(chart, [first, *second]))
        // What it is compared with says more, if there is no room for both.
        .filter(|change| measure(change, small) * BOLD <= width * 0.5);
    let wide = |text: &String, measure: Measure| measure(text, small) * BOLD;
    let gap = small * 0.7;
    let taken = change
        .as_ref()
        .map_or(0., |change| wide(change, measure) + gap);
    let compared = said.map(|(second, number)| {
        let words = format!("{} {number}", chart.figure_name(second));
        cut(words.trim(), small, (width - taken).max(1.), measure)
    });
    let after = compared
        .as_ref()
        .map_or(0., |words| measure(words, small) + gap);
    Big {
        number: text(
            cut(&number, size, (width / BOLD).max(1.), measure),
            (0., top),
            size,
            true,
            ink.unwrap_or(colors.ink),
        ),
        compared: compared.map(|words| text(words, (0., below), small, false, colors.muted)),
        change: change.map(|change| text(change, (after, below), small, true, colors.ink)),
    }
}

#[cfg(test)]
mod tests {
    use folio_format::{ChartKind, ChartSeries, ChartWriter};

    use super::*;

    fn texts(numbers: [Option<f64>; 2], format: &str, width: f32) -> Vec<String> {
        let series = numbers.map(|number| ChartSeries {
            name: "Last year".into(),
            values: vec![number],
            format: format.into(),
            ..Default::default()
        });
        let chart = Chart {
            kind: ChartKind::Number,
            title: None,
            labels: Vec::new(),
            series: series.into(),
            look: Default::default(),
            today: None,
            writer: ChartWriter {
                number: |value, format, _| match format.contains('%') {
                    true => format!("{:.1}%", value * 100.),
                    false => format!("{value}"),
                },
                numbers: Default::default(),
                word: |word| format!("{word:?}"),
            },
        };
        let mut measure = |text: &str, size: f32| text.len() as f32 * size * 0.5;
        let big = big(&chart, (width, 74.), 1., &Colors::PAPER, &mut measure);
        let texts: Vec<_> = big.texts().collect();
        let ends = texts
            .iter()
            .map(|text| text.at.0 + measure(&text.text, text.size));
        assert!(ends.fold(0., f32::max) <= width + 0.5, "{width}");
        texts.into_iter().map(|text| text.text).collect()
    }

    #[test]
    fn a_big_number_says_how_much_more_it_is() {
        let all = [Some(184.), Some(160.)];
        assert_eq!(texts(all, "0", 212.), ["184", "Last year 160", "15.0%"]);
        // Of these a percentage would say something else, or nothing.
        assert_eq!(texts(all, "0%", 300.).len(), 2);
        assert_eq!(texts(all, "d mmm yyyy", 300.).len(), 2);
        let zero = [Some(184.), Some(0.)];
        assert_eq!(texts(zero, "0", 212.), ["184", "Last year 0"]);
        // The other one never takes the place of one that is not there.
        assert_eq!(texts([None, Some(5.)], "0", 212.), ["–", "Last year 5"]);
        assert_eq!(texts([Some(5.), None], "0", 212.), ["5"]);
        texts([Some(123_456_789_012.), Some(1.)], "0", 90.);
    }
}
