//! Heat sources: which room each belongs to, and what the ones without a room do outdoors.

use super::{Chunk, Wait, chunk_of};
use crate::search::{FxMap, Pos};

/// Degrees one source, and all of them together, add at most outdoors.
const MOST: f32 = 15.0;
const HEAT_PER_DEGREE: f32 = 400.0;
/// The heat of a source that only waits until its room is colder. The room has to stay: it is what
/// the source heats while nobody is there. Too little to be felt.
pub(super) const HELD_BACK: f32 = 1e-3;
/// Blocks at which the warmth of an outdoor source ends.
const REACH: i32 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Place {
    /// Not looked at yet, or waiting for a chunk.
    New,
    /// The key of a room.
    Room(u32),
    Outdoor,
    /// In a volume over the cap.
    Unclosed,
}

pub(super) struct Source {
    pub heat: f32,
    place: Place,
    pub wait: Option<Wait>,
    pub recheck: Option<i64>,
}

impl Source {
    pub fn place(&self) -> Place {
        self.place
    }

    pub fn is_free(&self) -> bool {
        !matches!(self.place, Place::Room(_))
    }
}

#[derive(Default)]
pub(super) struct Sources {
    all: FxMap<Pos, Source>,
    /// The ones without a room.
    free: FxMap<Chunk, Vec<Pos>>,
}

impl Sources {
    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    pub fn len(&self) -> usize {
        self.all.len()
    }

    pub fn get(&self, p: Pos) -> Option<&Source> {
        self.all.get(&p)
    }

    pub fn get_mut(&mut self, p: Pos) -> Option<&mut Source> {
        self.all.get_mut(&p)
    }

    /// Adds a new source without a room.
    pub fn insert(&mut self, p: Pos, heat: f32) {
        let source = Source {
            heat,
            place: Place::New,
            wait: None,
            recheck: None,
        };
        if self.all.insert(p, source).is_none_or(|old| !old.is_free()) {
            self.free.entry(chunk_of(p)).or_default().push(p);
        }
    }

    pub fn remove(&mut self, p: Pos) {
        if self.all.remove(&p).is_some_and(|s| s.is_free()) {
            self.unlist(p);
        }
    }

    pub fn set_place(&mut self, p: Pos, place: Place) {
        let Some(source) = self.all.get_mut(&p) else {
            return;
        };
        let was_free = source.is_free();
        source.place = place;
        match (was_free, source.is_free()) {
            (true, false) => self.unlist(p),
            (false, true) => self.free.entry(chunk_of(p)).or_default().push(p),
            _ => {}
        }
    }

    fn unlist(&mut self, p: Pos) {
        let chunk = chunk_of(p);
        if let Some(list) = self.free.get_mut(&chunk) {
            list.retain(|&q| q != p);
            if list.is_empty() {
                self.free.remove(&chunk);
            }
        }
    }

    /// The sources without a room.
    pub fn free(&self) -> impl Iterator<Item = Pos> {
        self.free.values().flatten().copied()
    }

    /// The sources without a room in a chunk.
    pub fn in_chunk(&self, chunk: Chunk) -> &[Pos] {
        self.free.get(&chunk).map_or(&[], Vec::as_slice)
    }

    /// The sources without a room nearer than `reach` blocks.
    pub fn near(&self, p: Pos, reach: i32) -> impl Iterator<Item = Pos> {
        let chunks = move |c: i32| (c - reach) >> 4..=(c + reach) >> 4;
        // Most changes happen where there are none at all.
        let some = if self.free.is_empty() { 0 } else { usize::MAX };
        chunks(p[0])
            .take(some)
            .flat_map(move |x| chunks(p[2]).map(move |z| [x, z]))
            .flat_map(|chunk| self.in_chunk(chunk))
            .copied()
            .filter(move |&q| square_distance(p, q) < i64::from(reach) * i64::from(reach))
    }

    /// Degrees that sources outdoors add at `p`, and whether an unclosed volume has a part in it.
    pub fn boost(&self, p: Pos) -> (f32, bool) {
        let (mut sum, mut unclosed) = (0.0, false);
        for q in self.near(p, REACH) {
            let source = &self.all[&q];
            if source.place == Place::New || source.heat <= 0.0 {
                continue;
            }
            let distance = (square_distance(p, q) as f32).sqrt();
            sum += (source.heat / HEAT_PER_DEGREE).min(MOST) * (1.0 - distance / REACH as f32);
            unclosed |= source.place == Place::Unclosed;
        }
        (sum.min(MOST), unclosed)
    }
}

pub(super) fn square_distance(p: Pos, q: Pos) -> i64 {
    (0..3)
        .map(|a| (i64::from(p[a]) - i64::from(q[a])).pow(2))
        .sum()
}
