//! Where the rows or the columns of a section are.

/// Rows or columns next to each other that are not as wide or tall as usual.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Run {
    pub first: u32,
    pub last: u32,
    pub size: f64,
}

/// One direction of a section, in pixels on the screen. Rows and columns count
/// from 1.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Axis {
    pub count: u32,
    usual: f64,
    /// With where each starts.
    runs: Vec<(Run, f64)>,
}

impl Axis {
    /// The runs are in order and do not overlap.
    pub fn new(count: u32, usual: f64, runs: impl IntoIterator<Item = Run>) -> Self {
        let mut axis = Self {
            count,
            usual,
            runs: Vec::new(),
        };
        let (mut next, mut at) = (1, 0.);
        for run in runs {
            let last = run.last.min(count);
            if run.first > last {
                continue;
            }
            debug_assert!(run.first >= next);
            at += f64::from(run.first - next) * usual;
            axis.runs.push((Run { last, ..run }, at));
            at += f64::from(last - run.first + 1) * run.size;
            next = last + 1;
        }
        axis
    }

    /// The run that this one is in or after.
    fn before(&self, index: u32) -> Option<&(Run, f64)> {
        let after = self.runs.partition_point(|(run, _)| run.first <= index);
        after.checked_sub(1).map(|at| &self.runs[at])
    }

    /// Where a row or column starts. The one after the last says how long all
    /// are, and further ones are as usual.
    pub fn start(&self, index: u32) -> f64 {
        let index = index.max(1);
        match self.before(index) {
            Some((run, at)) if index <= run.last => at + f64::from(index - run.first) * run.size,
            Some((run, at)) => {
                let end = at + f64::from(run.last - run.first + 1) * run.size;
                end + f64::from(index - run.last - 1) * self.usual
            }
            None => f64::from(index - 1) * self.usual,
        }
    }

    pub fn size(&self, index: u32) -> f64 {
        match self.before(index) {
            Some((run, _)) if index <= run.last => run.size,
            _ => self.usual,
        }
    }

    pub fn total(&self) -> f64 {
        self.start(self.count + 1)
    }

    /// The row or column at a distance from the start, one after the last for
    /// what is past it.
    pub fn at(&self, distance: f64) -> u32 {
        if distance < 0. {
            return self.visible(1, true);
        }
        let run = self.runs.partition_point(|(_, at)| *at <= distance);
        let (first, start) = match run.checked_sub(1).map(|index| &self.runs[index]) {
            Some((run, at)) => {
                let end = at + f64::from(run.last - run.first + 1) * run.size;
                if distance < end {
                    return run.first + ((distance - at) / run.size) as u32;
                }
                (run.last + 1, end)
            }
            None => (1, 0.),
        };
        let index = first.saturating_add(((distance - start) / self.usual) as u32);
        index.min(self.count + 1)
    }

    /// The one at a distance, which can be past the last.
    pub fn reach(&self, distance: f64) -> u32 {
        let past = distance - self.total();
        if past < 0. {
            return self.at(distance);
        }
        self.count + 1 + (past / self.usual) as u32
    }

    /// How many it takes to fill a distance, also with ones after the last.
    pub fn filling(&self, distance: f64) -> u32 {
        let last = self.runs.last().map_or(0, |(run, _)| run.last);
        let end = self.start(last + 1);
        if distance > end {
            return last + ((distance - end) / self.usual).ceil() as u32;
        }
        self.at(distance)
    }

    pub fn is_hidden(&self, index: u32) -> bool {
        self.size(index) == 0.
    }

    /// This one, or else the next one in a direction that is not hidden. Without
    /// one there, the last that was.
    pub fn visible(&self, index: u32, forward: bool) -> u32 {
        let mut at = index.clamp(1, self.count.max(1));
        while self.is_hidden(at) {
            let run = self.before(at).expect("what is hidden is in a run").0;
            if forward {
                if run.last >= self.count {
                    return index;
                }
                at = run.last + 1;
            } else {
                if run.first == 1 {
                    return index;
                }
                at = run.first - 1;
            }
        }
        at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn axis() -> Axis {
        let run = |first, last, size| Run { first, last, size };
        Axis::new(100, 20., [run(3, 3, 50.), run(5, 8, 0.), run(90, 200, 10.)])
    }

    #[test]
    fn a_place_leads_back_to_its_row() {
        let axis = axis();
        assert_eq!(axis.start(3), 40.);
        assert_eq!(axis.start(4), 90.);
        assert_eq!(axis.start(5), axis.start(9));
        assert_eq!(axis.total(), 20. * (89 - 5) as f64 + 50. + 110.);
        for index in (1..=100).filter(|index| !axis.is_hidden(*index)) {
            let start = axis.start(index);
            assert_eq!(axis.at(start), index);
            assert_eq!(axis.at(start + axis.size(index) - 0.01), index);
            assert_eq!(axis.start(index + 1), start + axis.size(index));
        }
        assert_eq!(axis.at(1e9), 101);
        assert_eq!(axis.filling(axis.start(41)), 41);
        assert_eq!(axis.filling(axis.total() + 41.), 103);
    }

    #[test]
    fn what_is_hidden_is_jumped_over() {
        let axis = axis();
        assert_eq!(axis.visible(5, true), 9);
        assert_eq!(axis.visible(8, false), 4);
        assert_eq!(axis.visible(3, true), 3);
    }
}
