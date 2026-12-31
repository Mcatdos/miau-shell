//! Where each tile of the grid goes, when the list has parts with a name above each one.

use gtk4::gdk::Key;

/// A part of the list. Without a title there is nothing above it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Section {
    pub title: String,
    pub count: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Rows {
    pub columns: usize,
    /// Height of a row of tiles.
    pub row: i32,
    /// Height of a title.
    pub head: i32,
    pub sections: Vec<Section>,
}

/// A section, once placed.
pub struct Part {
    /// Its first tile.
    pub first: usize,
    pub count: usize,
    /// Of its title, or of its tiles if it does not have one.
    pub top: i32,
    /// Of its tiles.
    pub tiles: i32,
}

impl Rows {
    fn wide(&self) -> usize {
        self.columns.max(1)
    }

    pub fn count(&self) -> usize {
        self.sections.iter().map(|s| s.count).sum()
    }

    pub fn parts(&self) -> impl Iterator<Item = Part> + '_ {
        let (mut first, mut top) = (0, 0);
        self.sections.iter().map(move |s| {
            let tiles = top + if s.title.is_empty() { 0 } else { self.head };
            let part = Part { first, count: s.count, top, tiles };
            first += s.count;
            top = tiles + s.count.div_ceil(self.wide()) as i32 * self.row;
            part
        })
    }

    pub fn height(&self) -> i32 {
        self.parts().last().map_or(0, |p| p.tiles + p.count.div_ceil(self.wide()) as i32 * self.row)
    }

    /// Top and column of a tile.
    pub fn place(&self, index: usize) -> (i32, usize) {
        let part = self.parts().find(|p| index < p.first + p.count);
        part.map_or((0, 0), |p| {
            let at = index - p.first;
            (p.tiles + (at / self.wide()) as i32 * self.row, at % self.wide())
        })
    }

    /// The tiles between two heights, as first and one after the last.
    pub fn between(&self, from: f64, to: f64) -> (usize, usize) {
        let row = self.row.max(1) as f64;
        let mut range: Option<(usize, usize)> = None;
        for p in self.parts() {
            let rows = p.count.div_ceil(self.wide());
            let above = |y: f64| ((y - p.tiles as f64) / row).max(0.0);
            let (first, last) = ((above(from) as usize).min(rows), (above(to).ceil() as usize).min(rows));
            if first < last {
                let end = p.first + (last * self.wide()).min(p.count);
                range = Some((range.map_or(p.first + first * self.wide(), |r| r.0), end));
            }
        }
        range.unwrap_or((0, 0))
    }

    /// Where an arrow key goes from a tile.
    pub fn step(&self, from: Option<usize>, key: Key) -> Option<usize> {
        let (count, wide) = (self.count(), self.wide());
        let Some(at) = from else { return (count > 0 && key == Key::Down).then_some(0) };
        match key {
            Key::Left => at.checked_sub(1),
            Key::Right => Some(at + 1).filter(|n| *n < count),
            Key::Down | Key::Up => {
                let parts: Vec<Part> = self.parts().filter(|p| p.count > 0).collect();
                let here = parts.iter().position(|p| at < p.first + p.count)?;
                let p = &parts[here];
                let (row, column) = ((at - p.first) / wide, (at - p.first) % wide);
                let last = (p.count - 1) / wide;
                // The last row of a part may be shorter
                let to = |p: &Part, row: usize| p.first + (row * wide + column).min(p.count - 1);
                match key {
                    Key::Down if row < last => Some(to(p, row + 1)),
                    Key::Down => parts.get(here + 1).map(|p| to(p, 0)),
                    _ if row > 0 => Some(to(p, row - 1)),
                    _ => here.checked_sub(1).map(|n| to(&parts[n], (parts[n].count - 1) / wide)),
                }
            }
            _ => None,
        }
    }
}

/// Joins the ones in a row that have the same name. With `few`, the ones next to each other are together until
/// they are that many, with a name for all of them: "A – C".
pub fn group(names: impl Iterator<Item = String>, few: usize) -> Vec<Section> {
    let mut same: Vec<Section> = Vec::new();
    for title in names {
        match same.last_mut() {
            Some(s) if s.title == title => s.count += 1,
            _ => same.push(Section { title, count: 1 }),
        }
    }
    if few == 0 {
        return same;
    }
    // From, to and how many
    let mut joined: Vec<(String, String, usize)> = Vec::new();
    for s in same {
        match joined.last_mut() {
            Some(j) if j.2 < few => (j.1, j.2) = (s.title, j.2 + s.count),
            _ => joined.push((s.title.clone(), s.title, s.count)),
        }
    }
    // Two or three alone at the end are not worth a title
    if joined.len() > 1 && joined.last().is_some_and(|j| j.2 < few / 2) {
        let rest = joined.pop().unwrap_or_default();
        if let Some(j) = joined.last_mut() {
            (j.1, j.2) = (rest.1, j.2 + rest.2);
        }
    }
    let title = |a: String, b: String| if a == b { a } else { format!("{a} – {b}") };
    joined.into_iter().map(|(a, b, count)| Section { title: title(a, b), count }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three tiles without a title; five, and one, with it. Three columns.
    fn rows() -> Rows {
        let part = |title: &str, count| Section { title: title.into(), count };
        Rows { columns: 3, row: 100, head: 30, sections: vec![part("", 3), part("A", 5), part("B", 1)] }
    }

    #[test]
    fn everything_has_its_place() {
        let r = rows();
        assert_eq!((r.count(), r.height()), (9, 100 + 30 + 200 + 30 + 100));
        assert_eq!([0, 2, 3, 7, 8].map(|i| r.place(i)), [(0, 0), (0, 2), (130, 0), (230, 1), (360, 0)]);
        assert_eq!((Rows::default().height(), Rows::default().place(4)), (0, (0, 0)));
    }

    #[test]
    fn only_what_is_in_sight() {
        let r = rows();
        assert_eq!(r.between(0.0, 50.0), (0, 3));
        // Up to the title of the next one
        assert_eq!(r.between(0.0, 125.0), (0, 3));
        assert_eq!(r.between(50.0, 131.0), (0, 6));
        assert_eq!(r.between(235.0, 1000.0), (6, 9));
        assert_eq!(r.between(335.0, 355.0), (0, 0));
        assert_eq!(r.between(-200.0, 1000.0), (0, 9));
    }

    #[test]
    fn arrows_go_through_the_parts() {
        let r = rows();
        let go = |from, key| r.step(Some(from), key);
        assert_eq!((r.step(None, Key::Down), r.step(None, Key::Up)), (Some(0), None));
        assert_eq!([2, 5, 7, 8].map(|i| go(i, Key::Down)), [Some(5), Some(7), Some(8), None]);
        assert_eq!([1, 4, 7, 8].map(|i| go(i, Key::Up)), [None, Some(1), Some(4), Some(6)]);
        assert_eq!((go(0, Key::Left), go(2, Key::Right), go(8, Key::Right)), (None, Some(3), None));
    }

    #[test]
    fn letters_together() {
        let names = |t: &str| t.chars().map(String::from).collect::<Vec<_>>().into_iter();
        let of = |t: &str, few| group(names(t), few).into_iter().map(|s| (s.title, s.count)).collect::<Vec<_>>();
        let want = |all: &[(&str, usize)]| all.iter().map(|(t, n)| (t.to_string(), *n)).collect::<Vec<_>>();
        assert_eq!(of("AAB", 0), want(&[("A", 2), ("B", 1)]));
        assert_eq!(of("AABCDDDDDEEEEE", 4), want(&[("A – C", 4), ("D", 5), ("E", 5)]));
        // The last ones, with the ones before
        assert_eq!(of("AAAAB", 4), want(&[("A – B", 5)]));
        assert!(of("", 4).is_empty());
    }
}
