//! Who made each change since the earlier version of a tracked folio. The names stand beside
//! the texts, in `tracked/authors.json`.

mod entry;

use std::{mem, ops::Range, sync::Arc};

use chrono::{DateTime, SecondsFormat, SubsecRound, TimeDelta, Utc};
use folio_format::{commands::Edit, compare::compare, parse};

pub(super) use entry::{AUTHORS, all, problems, put, relocate, update};

/// Who changed something, and when.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Author {
    name: Arc<str>,
    time: DateTime<Utc>,
}

impl Author {
    /// `None` without a name. The time is kept in whole seconds.
    pub fn new(name: &str, time: DateTime<Utc>) -> Option<Self> {
        let name = name.trim();
        (!name.is_empty()).then(|| Self {
            name: name.into(),
            time: time.trunc_subsecs(0),
        })
    }

    pub fn now(name: &str) -> Option<Self> {
        Self::new(name, Utc::now())
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn time(&self) -> DateTime<Utc> {
        self.time
    }

    /// The time as a comment has it.
    pub fn time_text(&self) -> String {
        self.time.to_rfc3339_opts(SecondsFormat::Secs, true)
    }
}

/// A place in a text, and who added it there or took it out.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AuthorSpan {
    pub range: Range<usize>,
    pub author: Author,
}

/// What the present text of a document has from its earlier one, what was taken out and what
/// was added, with who did it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ChangeAuthors {
    /// Both texts in one, in their order.
    pieces: Vec<Piece>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Piece {
    side: Side,
    len: usize,
    /// `None` for what changed without Folio.
    author: Option<Author>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Side {
    Both,
    Earlier,
    Present,
}

/// Changes of one person that follow each other within this time are one.
const TOGETHER: TimeDelta = TimeDelta::seconds(60);

impl ChangeAuthors {
    /// The differences between the texts, made by nobody known.
    pub fn new(earlier: &str, present: &str) -> Self {
        Self::with(earlier, present, &[], &[])
    }

    /// The differences between the texts, of which these are by somebody: places of `earlier`
    /// that were taken out, and places of `present` that were added, each in order.
    pub fn with(
        earlier: &str,
        present: &str,
        removed: &[AuthorSpan],
        added: &[AuthorSpan],
    ) -> Self {
        let (old, removed) = without(earlier, removed);
        let (new, added) = without(present, added);
        let mut names = Self::default();
        names.push(Piece::both(old.len()));
        let edits = difference(&old, &new);
        names.change(Side::Present, by(&edits, None));
        names.change(Side::Earlier, removed);
        names.change(Side::Present, added);
        names.settle(earlier, present);
        names
    }

    /// Follows edits of the present text by one person. They are in order and in places of the
    /// text as it was before all of them. `present` becomes the text after them.
    ///
    /// What somebody added and is taken out again leaves no trace, and neither does what was
    /// taken out and is written again.
    pub fn edit(
        &mut self,
        earlier: &str,
        present: &mut String,
        edits: &[Edit],
        author: Option<&Author>,
    ) {
        self.start_again_unless_about(earlier, present);
        let edits = refined(present, edits);
        self.change(Side::Present, by(&edits, author));
        apply(present, &edits);
        self.settle(earlier, present);
    }

    /// The same where only the text after the edits is known.
    pub fn follow(
        &mut self,
        earlier: &str,
        present: &mut String,
        new: &str,
        author: Option<&Author>,
    ) {
        let edits = difference(present, new);
        self.edit(earlier, present, &edits, author);
    }

    /// Follows edits of the earlier text, which is how a change is accepted: the earlier text
    /// says it too then, and nobody has to be known for it. A change is rejected by an edit of
    /// the present text.
    pub fn accept(&mut self, earlier: &mut String, edits: &[Edit], present: &str) {
        self.start_again_unless_about(earlier, present);
        let edits = refined(earlier, edits);
        self.change(Side::Earlier, by(&edits, None));
        apply(earlier, &edits);
        self.settle(earlier, present);
    }

    /// The places of the present text that somebody added.
    pub fn added(&self) -> Vec<AuthorSpan> {
        self.spans(Side::Present)
    }

    /// The places of the earlier text that somebody took out.
    pub fn removed(&self) -> Vec<AuthorSpan> {
        self.spans(Side::Earlier)
    }

    /// Who made the change that takes `removed` out of the earlier text and has `added` in the
    /// present one, each once, with the last time.
    pub fn of(&self, removed: &Range<usize>, added: &Range<usize>) -> Vec<Author> {
        let of = |touches: fn(&Range<usize>, &Range<usize>) -> bool| {
            let mut authors: Vec<Author> = Vec::new();
            for (side, change) in [(Side::Earlier, removed), (Side::Present, added)] {
                for (_, author) in self
                    .named(side)
                    .filter(|(range, _)| !change.is_empty() && touches(range, change))
                {
                    match authors.iter_mut().find(|one| one.name == author.name) {
                        Some(one) => one.time = one.time.max(author.time),
                        None => authors.push(author.clone()),
                    }
                }
            }
            authors
        };
        let authors = of(|a, b| a.start < b.end && b.start < a.end);
        if !authors.is_empty() {
            return authors;
        }
        // Of two words that are the same, a comparison may take the other one for the new one.
        of(|a, b| a.len() == b.len() && (a.end == b.start || b.end == a.start))
    }

    /// How many bytes others than this person added and took out.
    pub fn of_others(&self, name: &str) -> usize {
        let pieces = self.pieces.iter();
        let others = pieces.filter(|piece| {
            let author = piece.author.as_ref();
            author.is_some_and(|author| author.name() != name)
        });
        others.map(|piece| piece.len).sum()
    }

    /// What somebody took out of the earlier text and added to the present one, in whole words,
    /// as a comparison of the words shows it: who made "cats" of "cat" took "cat" out.
    pub fn whole_words(&self, earlier: &str, present: &str) -> [Vec<AuthorSpan>; 2] {
        if !self.is_about(earlier, present) {
            return Default::default();
        }
        let is_word = |ch: Option<char>| ch.is_some_and(char::is_alphanumeric);
        let mut whole = Self::default();
        let mut at = [0, 0];
        for (index, piece) in self.pieces.iter().enumerate() {
            let len = piece.len;
            if piece.side != Side::Both {
                at[usize::from(piece.side == Side::Present)] += len;
                whole.push(piece.clone());
                continue;
            }
            let texts = [&earlier[..at[0]], &present[..at[1]]];
            let same = &present[at[1]..at[1] + len];
            at = at.map(|at| at + len);
            let after = [&earlier[at[0]..], &present[at[1]..]];
            // How much of it is of a word that the change before or after it is in.
            let word = |ch: char| ch.is_alphanumeric();
            let mut first = 0;
            if index > 0 && texts.iter().any(|text| is_word(text.chars().next_back())) {
                first = len - same.trim_start_matches(word).len();
            }
            let mut last = 0;
            let is_followed = index + 1 < self.pieces.len();
            if is_followed && after.iter().any(|text| is_word(text.chars().next())) {
                last = (len - same.trim_end_matches(word).len()).min(len - first);
            }
            let author = |pieces: &mut dyn Iterator<Item = &Piece>| {
                let mut hunk = pieces.take_while(|piece| piece.side != Side::Both);
                hunk.find_map(|piece| piece.author.clone())
            };
            let before = author(&mut self.pieces[..index].iter().rev());
            let next = author(&mut self.pieces[index + 1..].iter());
            let changed = |whole: &mut Self, len, author: Option<Author>| {
                for side in [Side::Earlier, Side::Present] {
                    let author = author.clone();
                    whole.push(Piece { side, len, author });
                }
            };
            changed(&mut whole, first, before);
            whole.push(Piece::both(len - first - last));
            changed(&mut whole, last, next);
        }
        [whole.removed(), whole.added()].map(|spans| {
            let mut joined: Vec<AuthorSpan> = Vec::new();
            for span in spans {
                match joined.last_mut() {
                    Some(last)
                        if last.range.end == span.range.start && last.author == span.author =>
                    {
                        last.range.end = span.range.end;
                    }
                    _ => joined.push(span),
                }
            }
            joined
        })
    }

    fn spans(&self, side: Side) -> Vec<AuthorSpan> {
        let named = self.named(side);
        named
            .map(|(range, author)| AuthorSpan {
                range,
                author: author.clone(),
            })
            .collect()
    }

    fn named(&self, side: Side) -> impl Iterator<Item = (Range<usize>, &Author)> {
        let mut at = 0;
        let pieces = self.pieces.iter().filter(move |piece| piece.is_in(side));
        pieces.filter_map(move |piece| {
            let start = at;
            at += piece.len;
            Some((start..at, piece.author.as_ref()?))
        })
    }

    /// Whether it can be about these texts.
    pub fn is_about(&self, earlier: &str, present: &str) -> bool {
        let len = |side| {
            let pieces = self.pieces.iter().filter(move |piece| piece.is_in(side));
            pieces.map(|piece| piece.len).sum::<usize>()
        };
        len(Side::Earlier) == earlier.len() && len(Side::Present) == present.len()
    }

    fn start_again_unless_about(&mut self, earlier: &str, present: &str) {
        if !self.is_about(earlier, present) {
            *self = Self::new(earlier, present);
        }
    }

    /// Replaces ranges of one of the texts, in order, by so many new bytes.
    fn change(&mut self, side: Side, edits: impl IntoIterator<Item = Written>) {
        let other = match side {
            Side::Present => Side::Earlier,
            _ => Side::Present,
        };
        let mut old = mem::take(&mut self.pieces).into_iter().peekable();
        // Gives the next piece up to a place, and all that is only in the other text there.
        let mut at = 0;
        let mut next = |end: usize| {
            let piece = old.peek_mut()?;
            if !piece.is_in(side) {
                return old.next();
            }
            if at == end {
                return None;
            }
            let len = piece.len.min(end - at);
            at += len;
            if len == piece.len {
                return old.next();
            }
            piece.len -= len;
            Some(Piece {
                len,
                ..piece.clone()
            })
        };
        for (range, len, author) in edits {
            while let Some(piece) = next(range.start) {
                self.push(piece);
            }
            while let Some(piece) = next(range.end) {
                match piece.side {
                    Side::Both => self.push(Piece {
                        side: other,
                        author: author.clone(),
                        ..piece
                    }),
                    own if own == side => {}
                    _ => self.push(piece),
                }
            }
            self.push(Piece { side, len, author });
        }
        while let Some(piece) = next(usize::MAX) {
            self.push(piece);
        }
    }

    /// Between two places that stayed, what was taken out comes before what was added, and
    /// the words that both begin or end with have stayed too.
    fn settle(&mut self, earlier: &str, present: &str) {
        let old = mem::take(&mut self.pieces);
        self.pieces.reserve(old.len());
        let mut changed = [Vec::new(), Vec::new()];
        let mut at = [0, 0];
        for piece in old.into_iter().chain([Piece::both(0)]) {
            match piece.side {
                Side::Earlier => changed[0].push(piece),
                Side::Present => changed[1].push(piece),
                Side::Both => {
                    let len = |pieces: &[Piece]| pieces.iter().map(|piece| piece.len).sum();
                    let lens: [usize; 2] = [len(&changed[0]), len(&changed[1])];
                    let old = at[0]..at[0] + lens[0];
                    let new = at[1]..at[1] + lens[1];
                    let (start, end) = same_ends([earlier, present], [old, new]);
                    self.push(Piece::both(start));
                    for (pieces, len) in changed.iter_mut().zip(lens) {
                        let mut skip = start;
                        let mut left = len - start - end;
                        for mut piece in pieces.drain(..) {
                            let skipped = skip.min(piece.len);
                            skip -= skipped;
                            piece.len = left.min(piece.len - skipped);
                            left -= piece.len;
                            self.push(piece);
                        }
                    }
                    self.push(Piece::both(end));
                    at = [at[0] + lens[0] + piece.len, at[1] + lens[1] + piece.len];
                    self.push(piece);
                }
            }
        }
    }

    fn push(&mut self, mut piece: Piece) {
        if piece.len == 0 {
            return;
        }
        while let Some(last) = self.pieces.last() {
            let time = match (&last.author, &piece.author) {
                _ if last.side != piece.side => break,
                (None, None) => None,
                (Some(a), Some(b)) if a.name == b.name && (a.time - b.time).abs() <= TOGETHER => {
                    Some(a.time.max(b.time))
                }
                _ => break,
            };
            piece.len += last.len;
            if let (Some(author), Some(time)) = (&mut piece.author, time) {
                author.time = time;
            }
            self.pieces.pop();
        }
        self.pieces.push(piece);
    }
}

impl Piece {
    fn both(len: usize) -> Self {
        Self {
            side: Side::Both,
            len,
            author: None,
        }
    }

    fn is_in(&self, side: Side) -> bool {
        self.side == Side::Both || self.side == side
    }
}

/// Where so many bytes were written over others, and by whom.
type Written = (Range<usize>, usize, Option<Author>);

fn by(edits: &[Edit], author: Option<&Author>) -> impl Iterator<Item = Written> {
    let edits = edits.iter();
    edits.map(move |(of, with)| (of.clone(), with.len(), author.cloned()))
}

/// How many bytes two places begin and end with that are the same, in whole words. A word that
/// is another now has changed as a whole, even if some of its letters are the same.
fn same_ends([a, b]: [&str; 2], [old, new]: [Range<usize>; 2]) -> (usize, usize) {
    if a[old.clone()] == b[new.clone()] {
        return (old.len(), 0);
    }
    let is_word_end = |text: &str, at: usize| {
        let last = text[..at].chars().next_back();
        !last.is_some_and(char::is_alphanumeric) || !text[at..].starts_with(char::is_alphanumeric)
    };
    let (mut start, mut len) = (0, 0);
    let pairs = a[old.clone()].chars().zip(b[new.clone()].chars());
    for (ch, _) in pairs.take_while(|(a, b)| a == b) {
        len += ch.len_utf8();
        if is_word_end(a, old.start + len) && is_word_end(b, new.start + len) {
            start = len;
        }
    }
    let (mut end, mut len) = (0, 0);
    let ends = [
        &a[old.start + start..old.end],
        &b[new.start + start..new.end],
    ];
    let pairs = ends[0].chars().rev().zip(ends[1].chars().rev());
    for (ch, _) in pairs.take_while(|(a, b)| a == b) {
        len += ch.len_utf8();
        if is_word_end(a, old.end - len) && is_word_end(b, new.end - len) {
            end = len;
        }
    }
    (start, end)
}

/// The text without the spans, and each span as an addition to it.
fn without(text: &str, spans: &[AuthorSpan]) -> (String, Vec<Written>) {
    let mut kept = String::with_capacity(text.len());
    let mut end = 0;
    let added = spans.iter().map(|span| {
        kept.push_str(&text[end..span.range.start]);
        end = span.range.end;
        let at = kept.len();
        (at..at, span.range.len(), Some(span.author.clone()))
    });
    let added = added.collect();
    kept.push_str(&text[end..]);
    (kept, added)
}

/// The edits that make one text of the other.
fn difference(old: &str, new: &str) -> Vec<Edit> {
    if old == new {
        return Vec::new();
    }
    let changes = compare(&parse(old), &parse(new)).changes.into_iter();
    let edits: Vec<Edit> = changes
        .map(|change| (change.old, new[change.new].to_owned()))
        .collect();
    let mut text = old.to_owned();
    apply(&mut text, &edits);
    match text == new {
        true => edits,
        false => vec![(0..old.len(), new.to_owned())],
    }
}

/// So many bytes can be compared while somebody types.
const COMPARED: usize = 100_000;

/// The edits without what they write again as it was, such as most words of a line that is
/// written anew.
fn refined(text: &str, edits: &[Edit]) -> Vec<Edit> {
    let mut refined = Vec::with_capacity(edits.len());
    for (range, with) in edits {
        let old = &text[range.clone()];
        let mut add = |start: usize, old: &str, new: &str| {
            let edits = difference(old, new).into_iter();
            refined.extend(edits.map(|(of, with)| (start + of.start..start + of.end, with)));
        };
        if old.is_empty() || with.is_empty() {
            refined.push((range.clone(), with.clone()));
        } else if old.len().max(with.len()) <= COMPARED {
            add(range.start, old, with);
        } else if old.lines().count() == with.lines().count() {
            // One command changed something in many lines.
            let mut start = range.start;
            for (old, new) in old.split_inclusive('\n').zip(with.split_inclusive('\n')) {
                add(start, old, new);
                start += old.len();
            }
        } else {
            refined.push((range.clone(), with.clone()));
        }
    }
    refined
}

fn apply(text: &mut String, edits: &[Edit]) {
    if let [(range, with)] = edits {
        text.replace_range(range.clone(), with);
        return;
    }
    let mut new = String::with_capacity(text.len());
    let mut end = 0;
    for (range, with) in edits {
        new += &text[end..range.start];
        new += with;
        end = range.end;
    }
    new += &text[end..];
    *text = new;
}
