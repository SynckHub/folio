//! Numbers as `2 3/4`, which the formats `# ?/?` and `# ?/8` ask for.

/// What a section of a format says of a fraction.
struct Pattern<'a> {
    before: &'a str,
    /// There is a place for the whole part, and whether it shows a zero.
    whole: Option<bool>,
    /// The digits of the lower part at most, or the lower part itself.
    lower: Lower,
    after: &'a str,
}

enum Lower {
    Digits(usize),
    Fixed(u64),
}

fn is_place(c: char) -> bool {
    matches!(c, '#' | '?' | '0')
}

impl<'a> Pattern<'a> {
    fn read(section: &'a str) -> Option<Self> {
        let section = match section.strip_prefix('[') {
            Some(rest) => rest.split_once(']')?.1,
            None => section,
        };
        let (upper, lower) = section.split_once('/')?;
        let rest = upper.trim_end_matches(is_place);
        if rest.len() == upper.len() {
            return None;
        }
        let left = rest.trim_end_matches(' ');
        let before = match left.len() < rest.len() {
            true => left.trim_end_matches(is_place),
            false => rest,
        };
        let whole =
            (left.len() < rest.len() && before.len() < left.len()).then(|| left.ends_with('0'));
        let end = lower
            .find(|c: char| !is_place(c) && !c.is_ascii_digit())
            .unwrap_or(lower.len());
        let (digits, after) = lower.split_at(end);
        let lower = match digits.parse::<u64>() {
            Ok(fixed) if fixed > 0 => Lower::Fixed(fixed),
            _ if !digits.is_empty() && digits.chars().all(is_place) => {
                Lower::Digits(digits.len().min(4))
            }
            _ => return None,
        };
        let before = if whole.is_some() { before } else { rest };
        Some(Self {
            before,
            whole,
            lower,
            after,
        })
    }
}

/// The nearest fraction with a lower part up to `most`, the simplest first.
fn nearest(value: f64, most: u64) -> (u64, u64) {
    let mut best = (value.round() as u64, 1);
    let mut far = (value - value.round()).abs();
    for lower in 2..=most {
        let upper = (value * lower as f64).round();
        let distance = (value - upper / lower as f64).abs();
        if distance < far - 1e-12 {
            (best, far) = ((upper as u64, lower), distance);
        }
    }
    best
}

/// The text of a number in a section that asks for a fraction. Nothing in another one, and for
/// a number that is too large to have a part.
pub(super) fn write(value: f64, section: &str) -> Option<String> {
    let pattern = Pattern::read(section)?;
    let size = value.abs();
    if size >= 1e11 {
        return None;
    }
    let whole = if pattern.whole.is_some() {
        size.trunc()
    } else {
        0.0
    };
    let rest = size - whole;
    let (mut upper, lower) = match pattern.lower {
        Lower::Fixed(lower) => ((rest * lower as f64).round() as u64, lower),
        Lower::Digits(digits) => nearest(rest, 10_u64.pow(digits as u32) - 1),
    };
    let mut whole = whole as u64;
    if pattern.whole.is_some() && upper == lower {
        (whole, upper) = (whole + 1, 0);
    }
    let sign = if value < 0.0 && whole + upper > 0 {
        "-"
    } else {
        ""
    };
    let number = match pattern.whole {
        None => format!("{upper}/{lower}"),
        Some(_) if upper == 0 => whole.to_string(),
        Some(false) if whole == 0 => format!(" {upper}/{lower}"),
        Some(_) => format!("{whole} {upper}/{lower}"),
    };
    let plain = |text: &str| text.replace(['"', '\\'], "");
    Some(format!(
        "{sign}{}{number}{}",
        plain(pattern.before),
        plain(pattern.after)
    ))
}
