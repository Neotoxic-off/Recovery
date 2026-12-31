use std::ops::Range;

use recovery_core::{Condition, FoundFile, Kind};
use serde::{Deserialize, Serialize};

const CELL_COUNT: u64 = 2400;

/// `src/disk-map.ts` lists the same states in the same order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    InUse,
    Free,
    Searched,
    Photo,
    Video,
}

/// Bytes of each sort in one cell.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Cell {
    free: u64,
    searched: u64,
    photos: u64,
    videos: u64,
}

/// The source cut into equal cells, for the interface to draw.
#[derive(Serialize, Deserialize)]
pub struct DiskMap {
    cell_length: u64,
    cells: Vec<Cell>,
}

impl DiskMap {
    pub fn new(source_size: u64) -> Self {
        let cell_length = source_size.div_ceil(CELL_COUNT).max(1);
        let count = usize::try_from(source_size.div_ceil(cell_length)).unwrap_or_default();
        Self { cell_length, cells: vec![Cell::default(); count] }
    }

    /// Whether this is the map of a source of that size, once read from a file.
    pub fn fits(&self, source_size: u64) -> bool {
        let expected = Self::new(source_size);
        self.cell_length == expected.cell_length && self.cells.len() == expected.cells.len()
    }

    /// Replaces what was known: a resumed scan reads the drive anew.
    pub fn set_free(&mut self, ranges: &[Range<u64>]) {
        for cell in &mut self.cells {
            (cell.free, cell.searched) = (0, 0);
        }
        for range in ranges {
            self.spread(range, |cell| &mut cell.free);
        }
    }

    pub fn add_searched(&mut self, range: &Range<u64>) {
        self.spread(range, |cell| &mut cell.searched);
    }

    /// Lost files have no place of their own any more.
    pub fn add_file(&mut self, file: &FoundFile) {
        if file.condition == Condition::Lost {
            return;
        }
        for place in file.content.places(u64::MAX) {
            self.spread(&place, |cell| match file.kind {
                Kind::Image => &mut cell.photos,
                Kind::Video => &mut cell.videos,
            });
        }
    }

    pub fn states(&self) -> Vec<u8> {
        self.cells.iter().map(|cell| self.state(cell) as u8).collect()
    }

    fn state(&self, cell: &Cell) -> State {
        // One file is enough to show: it would vanish in a cell of a large drive.
        if cell.photos + cell.videos > 0 {
            return if cell.videos > cell.photos { State::Video } else { State::Photo };
        }
        if cell.free * 2 < self.cell_length {
            State::InUse
        } else if cell.searched * 2 >= cell.free {
            State::Searched
        } else {
            State::Free
        }
    }

    fn spread(&mut self, range: &Range<u64>, field: impl Fn(&mut Cell) -> &mut u64) {
        let first = usize::try_from(range.start / self.cell_length).unwrap_or(usize::MAX);
        let mut start = range.start;
        for cell in self.cells.iter_mut().skip(first) {
            if start >= range.end {
                break;
            }
            let end = ((start / self.cell_length + 1) * self.cell_length).min(range.end);
            *field(cell) += end - start;
            start = end;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use recovery_core::{Content, Extent, Metadata, Origin};

    /// Cells of 10 bytes.
    fn map() -> DiskMap {
        DiskMap::new(CELL_COUNT * 10)
    }

    fn file(kind: Kind, condition: Condition, extents: Vec<Extent>) -> FoundFile {
        FoundFile {
            name: String::new(),
            folder: String::new(),
            kind,
            size: 0,
            modified: None,
            modified_is_local: false,
            metadata: Metadata::default(),
            condition,
            flaw: None,
            verdict: None,
            origin: Origin::Signature,
            mime: "",
            content: Content::Extents(extents),
        }
    }

    fn first_states(map: &DiskMap) -> [u8; 5] {
        let states = map.states();
        std::array::from_fn(|cell| states[cell])
    }

    #[test]
    fn cells_follow_what_fills_most_of_them() {
        let mut map = map();
        map.set_free(&[5..30, 36..40]);
        map.add_searched(&(5..15));
        let [in_use, free, searched] =
            [State::InUse, State::Free, State::Searched].map(|s| s as u8);
        assert_eq!(first_states(&map), [searched, searched, free, in_use, in_use]);
    }

    #[test]
    fn every_fragment_of_a_file_shows_but_lost_files_do_not() {
        let mut map = map();
        let extent = |offset, length| Extent { offset, length };
        let fragments = vec![extent(Some(8), 4), extent(None, 50), extent(Some(40), 1)];
        map.add_file(&file(Kind::Image, Condition::Partial, fragments));
        map.add_file(&file(Kind::Video, Condition::Good, vec![extent(Some(12), 5)]));
        map.add_file(&file(Kind::Video, Condition::Lost, vec![extent(Some(20), 10)]));
        let [in_use, photo, video] = [State::InUse, State::Photo, State::Video].map(|s| s as u8);
        assert_eq!(first_states(&map), [photo, video, in_use, in_use, photo]);
    }

    #[test]
    fn small_empty_and_overrun_sources_are_safe() {
        assert_eq!(DiskMap::new(0).states(), [0; 0]);
        let mut map = DiskMap::new(3);
        map.set_free(&[2..100, 500..600]);
        let [in_use, free] = [State::InUse, State::Free].map(|state| state as u8);
        assert_eq!(map.states(), [in_use, in_use, free]);
    }
}
