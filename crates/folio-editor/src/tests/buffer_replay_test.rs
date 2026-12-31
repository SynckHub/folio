use std::ops::RangeInclusive;

use super::buffer_replay::{replay, session_count};

#[test]
fn buffer_matches_reference_sessions() {
    let fixture = std::env::var_os("FOLIO_BUFFER_REPLAY_CORPUS").map_or_else(
        || include_str!("../../tests/fixtures/buffer-replay.txt").to_owned(),
        |path| std::fs::read_to_string(path).unwrap(),
    );
    let sessions = session_count();
    let mut lines = fixture.lines();
    let mut checked = [0; 3];
    let mut violations = [0; 3];
    let mut first = [None, None, None];
    let mut was_live = Vec::new();
    replay(sessions, |session, step, observable, doc, neighbors| {
        let (expected, anchors) = lines
            .next()
            .expect("reference step")
            .split_once('\t')
            .unwrap();
        assert_eq!(observable, expected, "session {session}, step {step}");
        let mut anchors = anchors.split_ascii_whitespace();
        if step == 0 {
            was_live.clear();
        }
        was_live.extend([true; 2]);
        for (index, (characters, at)) in neighbors.iter().enumerate() {
            let left = at
                .checked_sub(1)
                .map(|i| characters[i].1)
                .unwrap_or_else(|| doc.buffer.anchor_before(0));
            let right = characters
                .get(*at)
                .map(|pair| pair.0)
                .unwrap_or_else(|| doc.buffer.anchor_after(doc.buffer.len()));
            for (side, anchor) in [left, right].into_iter().enumerate() {
                let expected = anchors.next().unwrap();
                let actual = doc.buffer.resolve(anchor).unwrap();
                let visible = doc.buffer.resolve_visible(anchor);
                let live = &mut was_live[2 * index + side];
                let (property, valid) = if let Some((lo, hi)) = expected.split_once(':') {
                    let gap =
                        RangeInclusive::new(lo.parse::<usize>().unwrap(), hi.parse().unwrap());
                    (
                        1,
                        visible.is_none()
                            && gap.contains(&actual)
                            && doc.buffer.is_char_boundary(actual),
                    )
                } else {
                    (
                        if *live { 0 } else { 2 },
                        Some(expected.parse().unwrap()) == visible && visible == Some(actual),
                    )
                };
                *live = property != 1;
                checked[property] += 1;
                if !valid {
                    violations[property] += 1;
                    first[property].get_or_insert_with(|| format!(
                        "session {session}, step {step}, anchor from step {index}, side {side}, expected {expected}, resolved {actual}, visible {visible:?}"
                    ));
                }
            }
        }
        assert!(anchors.next().is_none());
    });
    eprintln!(
        "{sessions} sessions. Anchor checks {checked:?}, violations {violations:?}, first {first:?}"
    );
    assert_eq!(violations, [0; 3]);
}

/// Many edits at once, such as Replace All, against a plain string. Every text
/// comes back through undo and redo, and so does every place in it.
#[test]
fn batches_of_edits_reverse_exactly() {
    use super::buffer_replay::Random;
    use crate::buffer::{Anchor, Bias, Buffer, Inverses};

    struct State {
        text: String,
        places: Vec<(usize, Anchor, Anchor)>,
    }
    fn state(buffer: &Buffer) -> State {
        let text = buffer.text();
        assert_eq!(buffer.authoritative_text(), text);
        let places = text
            .char_indices()
            .map(|(at, ch)| {
                let end = at + ch.len_utf8();
                let [before, after] = [
                    buffer.anchor_at(end, Bias::Left),
                    buffer.anchor_at(at, Bias::Right),
                ];
                (at, before, after)
            })
            .collect();
        State { text, places }
    }
    fn same(buffer: &Buffer, expected: &State, session: usize) {
        assert_eq!(buffer.text(), expected.text, "session {session}");
        assert_eq!(buffer.authoritative_text(), expected.text);
        for &(at, before, after) in &expected.places {
            let end = at + expected.text[at..].chars().next().unwrap().len_utf8();
            assert_eq!(
                buffer.resolve_visible(before),
                Some(end),
                "session {session}"
            );
            assert_eq!(buffer.resolve_visible(after), Some(at), "session {session}");
        }
    }

    for session in 0..session_count() {
        let mut random = Random((session as u64 + 1).wrapping_mul(0x9e3779b97f4a7c15));
        let mut buffer = Buffer::new(["abcdefghij\n", "é🌍日z\nab🌸", ""][session % 3]);
        let mut undo: Vec<(State, Inverses)> = Vec::new();
        for _ in 0..12 {
            let before = state(&buffer);
            let mut group = Inverses::default();
            for _ in 0..=random.choose(2) {
                let old = buffer.text();
                let mut cuts: Vec<_> = (0..2 * random.choose(5))
                    .map(|_| {
                        let ends = old.char_indices().map(|(at, _)| at).chain([old.len()]);
                        ends.clone().nth(random.choose(ends.count())).unwrap()
                    })
                    .collect();
                cuts.sort_unstable();
                let (mut expected, mut from) = (String::new(), 0);
                let mut edits = Vec::new();
                for cut in cuts.chunks(2) {
                    let text = ["", "x", "yz", "é", "🌍\n"][random.choose(5)];
                    expected.push_str(&old[from..cut[0]]);
                    expected.push_str(text);
                    from = cut[1];
                    edits.push((cut[0]..cut[1], text.into()));
                }
                expected.push_str(&old[from..]);
                let (edits, inverses) = buffer.edit(edits, &[]);
                assert_eq!(buffer.text(), expected, "session {session}");
                let mut rebuilt = old.clone();
                for edit in edits.iter().rev() {
                    rebuilt.replace_range(edit.old.clone(), &expected[edit.new.clone()]);
                }
                assert_eq!(rebuilt, expected);
                group.append(inverses);
            }
            undo.push((before, group));

            // Undo some steps, redo them, and leave some undone.
            let steps = random.choose(undo.len() + 1);
            let mut redo = Vec::new();
            for _ in 0..steps {
                let (before, inverses) = undo.pop().unwrap();
                let after = state(&buffer);
                let (_, inverses) = buffer.reverse(inverses);
                same(&buffer, &before, session);
                redo.push((before, after, inverses));
            }
            for _ in 0..steps - random.choose(steps.min(2) + 1) {
                let (before, after, inverses) = redo.pop().unwrap();
                let (_, inverses) = buffer.reverse(inverses);
                same(&buffer, &after, session);
                undo.push((before, inverses));
            }
        }
    }
}
