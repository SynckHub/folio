//! What the document says once for all its lines. Word gives every line all of its look; Folio
//! says in the page setup what most lines have, and beside a line only what is different.

use folio_format::{
    BlockAlignment, Fields, HouseStyle, Kind, LevelLook, LineLook, Measure, PageFont, TabStop,
    TextLook, TextSize, is_dark, write_word,
};

use super::form::Form;

/// What a line is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Role {
    Text,
    Heading(u8),
    /// With a number or a bullet.
    Item,
}

/// A line of text as it looks in Word, with everything said.
#[derive(Clone, Debug)]
pub(super) struct Line {
    pub role: Role,
    /// In how many items it stands.
    pub depth: usize,
    /// How most of its text looks. What Word does not say is not there.
    pub text: TextLook,
    /// Whether all of it is bold.
    pub is_bold: bool,
    pub form: Form,
    pub length: usize,
}

/// What the document has at one place, from the top.
#[derive(Clone, Debug)]
pub(super) enum Entry {
    Line(Line),
    /// A line that can say nothing beside it, such as a quote.
    Plain,
    /// An empty line, with how high it is.
    Blank(f32),
    /// A table, a page break or anything else that is no line.
    Other,
}

impl Entry {
    /// What it is, if the space above it can be that below the line before it.
    pub fn place(&self) -> Option<(Role, usize)> {
        match self {
            Self::Line(line) => Some((line.role, line.depth)),
            Self::Plain | Self::Blank(_) => Some((Role::Text, 0)),
            Self::Other => None,
        }
    }
}

/// The room around a line in points, and whether it is there at all.
#[derive(Clone, Copy, Debug, Default)]
struct Room {
    above: f32,
    below: f32,
    is_left_out: bool,
}

#[derive(Clone)]
pub(super) struct House {
    pub style: HouseStyle,
    /// That of each entry.
    rooms: Vec<Room>,
    /// What most lines of the text and most items have above them. It is said as the space
    /// below what stands before them.
    above: [f32; 2],
    /// Whether Folio wrote the file, so every empty line in it is one.
    is_own: bool,
}

impl Default for House {
    fn default() -> Self {
        Self {
            style: HouseStyle::default(),
            rooms: Vec::new(),
            above: [0.; 2],
            is_own: false,
        }
    }
}

/// The value that counts most, the first one of those that count as much.
pub(super) fn most_of<T: PartialEq>(values: impl Iterator<Item = (T, usize)>) -> Option<T> {
    let mut counts: Vec<(T, usize)> = Vec::new();
    for (value, count) in values {
        match counts.iter_mut().find(|(other, _)| *other == value) {
            Some((_, all)) => *all += count,
            None => counts.push((value, count)),
        }
    }
    let mut best: Option<(T, usize)> = None;
    for (value, count) in counts {
        if best.as_ref().is_none_or(|(_, most)| count > *most) {
            best = Some((value, count));
        }
    }
    best.map(|(value, _)| value)
}

/// What all of them have, if they have the same.
fn all<T: PartialEq>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values.all(|value| value == first).then_some(first)
}

const fn kind(role: Role) -> Kind {
    match role {
        Role::Text => Kind::Paragraph,
        Role::Heading(level) => Kind::Heading(level),
        Role::Item => Kind::Clause,
    }
}

/// Whether an item with this below it has the space of a list there.
fn goes_on(depth: usize, next: Option<(Role, usize)>) -> bool {
    next.is_some_and(|(role, below)| role == Role::Item || below > depth)
}

fn cm(points: f32) -> Measure {
    Measure::of_points(points)
}

/// What is this far apart, in points, looks the same.
const NEAR: f32 = 0.6;

/// Room in points as Folio writes it: what Folio wrote is as it was, and that of any other
/// file goes to the nearest half point.
fn room(points: f32, is_own: bool) -> Measure {
    let parts = if is_own { 10. } else { 2. };
    Measure::new((points * parts).round() / parts)
}

impl House {
    /// What the page setup says of these lines, and how the document looks with that.
    pub fn of(entries: &[Entry]) -> (Fields, Self) {
        let mut fields = Fields::default();
        let mut set = |name: &str, value: String| fields.set(name, &value).unwrap();
        let usual = HouseStyle::default();
        let next = |at: usize| entries.get(at + 1).and_then(Entry::place);
        let lines = || {
            entries
                .iter()
                .enumerate()
                .filter_map(|(at, entry)| match entry {
                    Entry::Line(line) => Some((at, line)),
                    _ => None,
                })
        };
        let texts = || lines().filter(|(_, line)| !matches!(line.role, Role::Heading(_)));
        let font = most_of(texts().filter_map(|(_, line)| Some((line.text.font?, line.length))));
        let font = font.unwrap_or(usual.font);
        if font != usual.font {
            set("font", font.name().into());
        }
        let size = most_of(texts().filter_map(|(_, line)| Some((line.text.size?, line.length))));
        let size = size.map_or(usual.size, TextSize::points);
        if size != usual.size {
            set("font_size", size.to_string());
        }
        let color = most_of(texts().filter_map(|(_, line)| Some((line.text.color?, line.length))));
        // Light words are on a dark ground, and the others would not be seen.
        let color = color.filter(|color| is_dark(color.rgb()));
        let color = color.unwrap_or(usual.color);
        if color != usual.color {
            set("font_color", color.to_string());
        }
        let spacing = |line: &Line| Some(Measure::new(spacing_of(line, font, size)?));
        let line_spacing = most_of(texts().filter_map(|(_, line)| Some((spacing(line)?, 1))));
        let line_spacing = line_spacing.unwrap_or(Measure::new(1.));
        if line_spacing != Measure::new(1.) {
            set("line_spacing", line_spacing.to_string());
        }
        let above = [Role::Text, Role::Item].map(|role| {
            let after_line = |at: usize| at > 0 && entries[at - 1].place().is_some();
            let own = lines().filter(|(at, line)| line.role == role && after_line(*at));
            most_of(own.map(|(_, line)| (line.form.above, 1))).unwrap_or(0.)
        });
        let house = Self {
            style: usual,
            rooms: Vec::new(),
            above,
            is_own: false,
        };
        let below = |at: usize, line: &Line| {
            let points = line.form.below.max(house.moved_up(entries, at + 1));
            room(points.min(72.), false)
        };
        let in_list =
            |at: usize, line: &Line| line.role == Role::Item && goes_on(line.depth, next(at));
        let own = texts().filter(|(at, line)| !in_list(*at, line) && next(*at).is_some());
        let paragraph = most_of(own.map(|(at, line)| (below(at, line), 1)));
        // A document of one line, or one that ends each line with something else.
        let paragraph = paragraph.or_else(|| {
            let own = texts().filter(|(at, line)| !in_list(*at, line));
            most_of(own.map(|(at, line)| (below(at, line), 1)))
        });
        let paragraph = paragraph.unwrap_or_default();
        if paragraph != Measure::ZERO {
            set("paragraph_spacing", paragraph.to_string());
        }
        let own = texts().filter(|(at, line)| in_list(*at, line));
        let list = most_of(own.map(|(at, line)| (below(at, line), 1)));
        if let Some(list) = list.filter(|list| *list != paragraph) {
            set("list_spacing", list.to_string());
        }

        let level = |role: Role, depth: usize| {
            let own = || {
                lines().filter(move |(_, line)| {
                    line.role == role && (role != Role::Item || line.depth.min(5) == depth)
                })
            };
            let is_heading = matches!(role, Role::Heading(_));
            let mut look = LevelLook::default();
            if role != Role::Text {
                let of_font = most_of(own().filter_map(|(_, line)| Some((line.text.font?, 1))));
                look.text.font = of_font.filter(|own| *own != font);
                let usual = match role {
                    Role::Heading(level) => {
                        HouseStyle::HEADINGS[usize::from(level - 1)] * size / 12.
                    }
                    _ => size,
                };
                let of_size = most_of(own().filter_map(|(_, line)| Some((line.text.size?, 1))));
                look.text.size = of_size.filter(|own| (own.points() - usual).abs() > 0.05);
                let own_color = most_of(own().filter_map(|(_, line)| Some((line.text.color?, 1))));
                look.text.color = own_color.filter(|own| *own != color);
                look.text.small_caps =
                    all(own().map(|(_, line)| line.text.small_caps)).unwrap_or(false);
                let own =
                    own().map(|(at, line)| (room(house.free_above(entries, at, line), false), 1));
                look.line.above = most_of(own).filter(|above| *above != Measure::ZERO);
            }
            if is_heading {
                let bold = most_of(own().map(|(_, line)| (line.is_bold, 1)));
                look.text.bold = bold.filter(|bold| !bold);
                let below = most_of(own().map(|(at, line)| (below(at, line), 1)));
                look.line.below = below.filter(|below| *below != paragraph);
                let times = most_of(own().filter_map(|(_, line)| Some((spacing(line)?, 1))));
                look.line.line_spacing = times.filter(|times| *times != line_spacing);
                if let Some((fill, sides)) =
                    all(own().map(|(_, line)| (line.form.fill, line.form.lines)))
                {
                    (look.line.fill, look.line.lines) = (fill, sides);
                }
            }
            look.alignment = most_of(own().map(|(_, line)| (line.form.alignment, 1))).flatten();
            let stand = most_of(own().map(|(_, line)| {
                let form = &line.form;
                ((cm(form.left), cm(form.right), cm(form.first)), 1)
            }));
            if let Some((left, right, first)) = stand {
                let is_usual = role == Role::Item && is_usual_item(depth, left, first)
                    || role != Role::Item && left == Measure::ZERO;
                if role != Role::Text && !(is_usual && right == Measure::ZERO) {
                    look.line.indent = Some([left, right]);
                }
                if !(first == Measure::ZERO && role != Role::Item || is_usual && role == Role::Item)
                {
                    look.line.first_line = Some(first);
                }
            }
            look
        };
        let paragraphs = level(Role::Text, 0);
        let mut headings: [LevelLook; 6] =
            std::array::from_fn(|at| level(Role::Heading(at as u8 + 1), 0));
        let items: [LevelLook; 6] = std::array::from_fn(|depth| level(Role::Item, depth));
        let is_there =
            |at: usize| lines().any(|(_, line)| line.role == Role::Heading(at as u8 + 1));
        let there: Vec<_> = (0..6).filter(|at| is_there(*at)).collect();
        // What all headings have is said for all.
        if let Some(Some(font)) = all(there.iter().map(|at| headings[*at].text.font)) {
            set("heading_font", font.name().into());
            headings.iter_mut().for_each(|look| look.text.font = None);
        }
        if let Some(Some(color)) = all(there.iter().map(|at| headings[*at].text.color)) {
            set("heading_color", color.to_string());
            headings.iter_mut().for_each(|look| look.text.color = None);
        }
        for (name, looks) in [("heading", headings), ("item", items)] {
            for (at, look) in looks.iter().enumerate() {
                if *look != LevelLook::default() {
                    set(&format!("{name}_{}", at + 1), look.to_string());
                }
            }
        }
        if paragraphs != LevelLook::default() {
            set("paragraph", paragraphs.to_string());
        }
        let house = Self {
            style: fields.house_style(),
            rooms: Vec::new(),
            above,
            is_own: false,
        };
        (fields, house.over(entries))
    }

    /// The same for a file of Folio, whose styles say it. `line` is one with a style.
    pub fn of_styles<E>(
        entries: &[Entry],
        line: impl Fn(&str, Role, usize) -> Result<Option<Line>, E>,
    ) -> Result<(Fields, Self), E> {
        let mut fields = Fields::default();
        let mut set = |name: &str, value: String| fields.set(name, &value).unwrap();
        let usual = HouseStyle::default();
        let mut house = Self::default();
        let Some(normal) = line("Normal", Role::Text, 0)? else {
            return Ok(Self::of(entries));
        };
        let font = normal.text.font.unwrap_or(usual.font);
        if font != usual.font {
            set("font", font.name().into());
        }
        let size = normal.text.size.map_or(usual.size, TextSize::points);
        if size != usual.size {
            set("font_size", size.to_string());
        }
        let color = normal.text.color.unwrap_or(usual.color);
        if color != usual.color {
            set("font_color", color.to_string());
        }
        (house.style.font, house.style.size, house.style.color) = (font, size, color);
        let times = |line: &Line| spacing_of(line, font, size).map(Measure::new);
        let line_spacing = times(&normal).unwrap_or(Measure::new(1.));
        if line_spacing != Measure::new(1.) {
            set("line_spacing", line_spacing.to_string());
        }
        let below = room(normal.form.below.min(72.), true);
        if below != Measure::ZERO {
            set("paragraph_spacing", below.to_string());
        }
        let mut in_list = below;
        if let Some(item) = line("FolioItem1", Role::Item, 0)? {
            in_list = room(item.form.below.min(72.), true);
            if in_list != below {
                set("list_spacing", in_list.to_string());
            }
        }
        let level = |own: Option<Line>| {
            let mut look = LevelLook::default();
            let Some(own) = own else { return look };
            let form = &own.form;
            let expected = house.text(own.role, own.depth);
            look.text = own.text.beyond(expected);
            look.text.fill = None;
            // Word has sizes in half points.
            let usual = house.style.line_size(kind(own.role));
            let is_own = |size: &TextSize| (size.points() - usual).abs() > 0.3;
            look.text.size = own.text.size.filter(is_own);
            let is_heading = matches!(own.role, Role::Heading(_));
            look.text.bold = (is_heading && !own.is_bold).then_some(false);
            (look.line.fill, look.line.lines) = (form.fill, form.lines);
            look.line.above = Some(room(form.above, true)).filter(|own| *own != Measure::ZERO);
            let usual = if own.role == Role::Item {
                in_list
            } else {
                below
            };
            look.line.below = Some(room(form.below, true)).filter(|own| *own != usual);
            look.line.line_spacing = times(&own).filter(|own| *own != line_spacing);
            look.alignment = form.alignment;
            let (left, right, first) = (cm(form.left), cm(form.right), cm(form.first));
            let is_item = own.role == Role::Item;
            let is_usual = is_item && is_usual_item(own.depth, left, first);
            if !is_usual && (is_item || left != Measure::ZERO) || right != Measure::ZERO {
                look.line.indent = Some([left, right]);
            }
            if !is_usual && (is_item || first != Measure::ZERO) {
                look.line.first_line = Some(first);
            }
            look
        };
        let mut looks = Vec::new();
        for at in 0..6 {
            let heading = line(&format!("Heading{}", at + 1), Role::Heading(at + 1), 0)?;
            looks.push((format!("heading_{}", at + 1), level(heading)));
        }
        // What all headings have is said for all.
        if let Some(Some(font)) = all(looks.iter().map(|(_, look)| look.text.font)) {
            set("heading_font", font.name().into());
            looks.iter_mut().for_each(|(_, look)| look.text.font = None);
        }
        if let Some(Some(color)) = all(looks.iter().map(|(_, look)| look.text.color)) {
            set("heading_color", color.to_string());
            looks
                .iter_mut()
                .for_each(|(_, look)| look.text.color = None);
        }
        for at in 0..6 {
            let item = line(&format!("FolioItem{}", at + 1), Role::Item, at)?;
            looks.push((format!("item_{}", at + 1), level(item)));
        }
        looks.push((
            "paragraph".into(),
            level(line(crate::export::TEXT, Role::Text, 0)?),
        ));
        for (name, look) in looks {
            if look != LevelLook::default() {
                set(&name, look.to_string());
            }
        }
        house.style = fields.house_style();
        house.is_own = true;
        Ok((fields, house.over(entries)))
    }

    /// Points as this document has them.
    pub fn room(&self, points: f32) -> Measure {
        room(points, self.is_own)
    }

    /// The same look, over other lines.
    pub fn over(mut self, entries: &[Entry]) -> Self {
        self.rooms = self.rooms(entries);
        self
    }

    fn rooms(&self, entries: &[Entry]) -> Vec<Room> {
        let mut rooms: Vec<_> = entries
            .iter()
            .enumerate()
            .map(|(at, entry)| match entry {
                Entry::Line(line) => Room {
                    above: self.free_above(entries, at, line),
                    below: line.form.below.max(self.moved_up(entries, at + 1)),
                    is_left_out: false,
                },
                _ => Room::default(),
            })
            .collect();
        let height = |at: usize| match entries[at] {
            Entry::Blank(height) => Some(height),
            _ => None,
        };
        let line = |at: usize| match entries.get(at) {
            Some(Entry::Line(line)) => Some(&line.form),
            _ => None,
        };
        let one = self.blank();
        let mut start = 0;
        while start < entries.len() {
            let blanks: Vec<_> = (start..entries.len()).map_while(height).collect();
            if blanks.is_empty() {
                start += 1;
                continue;
            }
            let end = start + blanks.len();
            let before = start.checked_sub(1).filter(|at| line(*at).is_some());
            let after = line(end);
            // Those of Word are not as high as Folio's. The lines around them have the rest of
            // the room, and where there is too little of it they are fewer.
            let all = before.and_then(line).map_or(0., |form| form.below)
                + blanks.iter().sum::<f32>()
                + after.map_or(0., |form| form.above);
            let kept = match (before, after) {
                _ if self.is_own => blanks.len(),
                // Nobody sees those at the end.
                _ if end == entries.len() => 0,
                (None, None) => blanks.len(),
                _ => blanks.len().min(((all + 2.) / one) as usize),
            };
            for room in &mut rooms[start + kept..end] {
                room.is_left_out = true;
            }
            let left = (all - kept as f32 * one).max(0.);
            if end < entries.len() {
                let below = match (before, after) {
                    (Some(at), Some(_)) => rooms[at].below.min(left),
                    (Some(_), None) => left,
                    (None, _) => 0.,
                };
                if let Some(at) = before {
                    rooms[at].below = below;
                }
                rooms[end].above = left - below;
            }
            start = end;
        }
        rooms
    }

    pub fn has(&self, at: usize) -> bool {
        self.rooms.get(at).is_none_or(|room| !room.is_left_out)
    }

    fn above_of(&self, next: Option<(Role, usize)>) -> f32 {
        match next {
            Some((Role::Text, _)) => self.above[0],
            Some((Role::Item, _)) => self.above[1],
            _ => 0.,
        }
    }

    /// What of the space above this one is said below the line before it.
    fn moved_up(&self, entries: &[Entry], at: usize) -> f32 {
        let Some(entry) = entries.get(at) else {
            return 0.;
        };
        let usual = self.above_of(entry.place());
        match entry {
            Entry::Line(line) => usual.min(line.form.above),
            _ => usual,
        }
    }

    /// What is above a line, unless as much is said below the one before it.
    fn free_above(&self, entries: &[Entry], at: usize, line: &Line) -> f32 {
        let before = at.checked_sub(1).and_then(|before| entries[before].place());
        let moved = before.map_or(0., |_| self.above_of(Some((line.role, line.depth))));
        if line.form.above > moved {
            line.form.above
        } else {
            0.
        }
    }

    /// How text looks where nothing beside it says otherwise.
    pub fn text(&self, role: Role, depth: usize) -> TextLook {
        let usual = TextLook {
            color: Some(self.style.color),
            font: Some(self.style.font),
            size: TextSize::new(self.style.line_size(kind(role))),
            fill: None,
            small_caps: false,
            language: None,
            bold: Some(matches!(role, Role::Heading(_))),
        };
        usual.with(self.style.level(kind(role), depth).text)
    }

    /// The words that a line needs beside it so that it looks as it does in Word. `entries` are
    /// those of the whole document, where the line is a part of `at`.
    pub fn words(
        &self,
        line: &Line,
        (entries, at): (&[Entry], Option<usize>),
        (is_first, is_last): (bool, bool),
        extra: f32,
        has_tabs: bool,
    ) -> Vec<String> {
        let kind = kind(line.role);
        let of_level = self.style.level(kind, line.depth);
        let expected = self.text(line.role, line.depth);
        let mut text = line.text.beyond(expected);
        text.fill = None;
        text.bold = (expected.bold == Some(true) && !line.is_bold).then_some(false);
        let form = &line.form;
        let mut look = LineLook::default();
        if form.fill != of_level.line.fill {
            look.fill = form.fill;
        }
        if form.lines != of_level.line.lines {
            look.lines = form.lines;
        }
        let differs = |own: f32, usual: f32| (own - usual).abs() > NEAR;
        let room = at.and_then(|at| self.rooms.get(at)).copied();
        let room = room.unwrap_or(Room {
            above: form.above,
            below: form.below,
            is_left_out: false,
        });
        let above = if is_first { room.above } else { 0. };
        let above = (above + extra).max(0.);
        if differs(above, of_level.line.above.map_or(0., Measure::value)) {
            look.above = Some(self.room(above.min(200.)));
        }
        let next = match is_last {
            true => at.and_then(|at| entries.get(at + 1)?.place()),
            // Another line of the same paragraph.
            false => Some((
                Role::Text,
                line.depth + usize::from(line.role == Role::Item),
            )),
        };
        let below = if is_last { room.below } else { 0. };
        let in_list = line.role == Role::Item && goes_on(line.depth, next);
        let usual = self.style.list_spacing.filter(|_| in_list);
        let usual = usual.unwrap_or(self.style.paragraph_spacing);
        let usual = of_level.line.below.map_or(usual, Measure::value);
        // Nothing sees the space below the last line.
        if differs(below, usual) && (next.is_some() || at.is_none() || below > usual) {
            look.below = Some(self.room(below.min(200.)));
        }
        let usual = of_level.line.line_spacing;
        let usual = usual.map_or(self.style.line_spacing, Measure::value);
        let size = self.style.size;
        if let Some(times) = spacing_of(line, self.style.font, size)
            && (times - usual).abs() > 0.02
        {
            let range = HouseStyle::LINE_SPACINGS;
            look.line_spacing = Some(Measure::new(times.clamp(*range.start(), *range.end())));
        }
        self.stand(line, of_level, &mut look);
        let align = (form.alignment != of_level.alignment).then(|| {
            let name = form.alignment.map_or("left", BlockAlignment::name);
            format!("align={name}")
        });
        let tabs = has_tabs.then(|| tabs(form)).flatten();
        [Some(text.to_string()), align, Some(look.to_string()), tabs]
            .into_iter()
            .flatten()
            .filter(|words| !words.is_empty())
            .collect()
    }

    /// Where it starts and ends, if not as others of its level.
    fn stand(&self, line: &Line, of_level: LevelLook, look: &mut LineLook) {
        let form = &line.form;
        let is_item = line.role == Role::Item;
        let (left, right, first) = (cm(form.left), cm(form.right), cm(form.first));
        let of_item = line
            .depth
            .checked_sub(1)
            .filter(|_| !is_item)
            .map(|above| &self.style.item_levels[above.min(5)].line);
        let usual = of_level.line.indent.or_else(|| {
            let [left, _] = of_item?.indent?;
            Some([left, Measure::ZERO])
        });
        let is_near = |a: Measure, b: Measure| (a.points() - b.points()).abs() <= NEAR;
        if usual.is_none() && is_item && is_usual_item(line.depth, left, first) {
            if right != Measure::ZERO {
                look.indent = Some([left, right]);
                look.first_line = Some(first);
            }
            return;
        }
        let steps = line.depth as f32 * HouseStyle::INDENT;
        let is_said = usual.is_some();
        let [usual, usual_right] = usual.unwrap_or([cm(steps), Measure::ZERO]);
        // Under an item its words start somewhere after the number.
        let is_under = !is_said && line.depth > 0 && !is_item && left.points() >= steps - NEAR;
        let is_same = is_near(left, usual) && (is_said || !is_item)
            || is_under && left.points() <= steps + 14.;
        if !(is_same && is_near(right, usual_right)) {
            look.indent = Some([left, right]);
        }
        let usual = of_level.line.first_line;
        if !(usual.is_none() && !is_item && first == Measure::ZERO)
            && usual.is_none_or(|usual| !is_near(usual, first))
        {
            look.first_line = Some(first);
        }
    }

    /// The height of an empty line of Folio, with the space below it.
    pub fn blank(&self) -> f32 {
        let style = &self.style;
        style.size * 1.25 * style.line_spacing + style.paragraph_spacing
    }
}

/// How far apart its lines are, beside Folio's own.
fn spacing_of(line: &Line, font: PageFont, size: f32) -> Option<f32> {
    let font = line.text.font.unwrap_or(font);
    let size = line.text.size.map_or(size, TextSize::points);
    line.form.line_spacing(font, size)
}

/// Whether an item stands where Folio puts one of its level by itself.
fn is_usual_item(depth: usize, left: Measure, first: Measure) -> bool {
    let marker = left.points() + first.points();
    (marker - depth as f32 * HouseStyle::INDENT).abs() <= 1.
        && (17. ..=31.).contains(&-first.points())
}

fn tabs(form: &Form) -> Option<String> {
    let stops: Vec<_> = form
        .tabs
        .iter()
        .filter(|(at, _)| *at > form.left + form.first.min(0.) + 0.5)
        .map(|(at, stop)| TabStop {
            at: cm(at - form.left),
            ..*stop
        })
        .collect();
    (!stops.is_empty()).then(|| write_word("tabs", &TabStop::write_all(&stops)))
}
