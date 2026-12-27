//! The rooms of a dimension: dense numbers for the balance, cells found by chunk, and maps of
//! dead rooms freed little by little.

use std::collections::VecDeque;

use super::past::{Fed, Memory};
use super::{Chunk, Outside, Room, STEP, Wait, chunk_of};
use crate::search::{CellSet, FxMap, FxSet, Pos};

const TICKS_PER_SECOND: f64 = 20.0;
/// Heat capacity of one cell.
const CAPACITY: f64 = 90.0;
/// No room keeps its heat for ever.
const LEAST_LOSS: f32 = 0.3;
/// Sources warm a room no further than this.
const WARMEST: f32 = 40.0;

/// The share of the difference to the equilibrium that is left after `ticks`.
pub(crate) fn decay(loss: f32, cells: u32, ticks: i64) -> f32 {
    let seconds = ticks as f64 / TICKS_PER_SECOND;
    let per_second = f64::from(held_loss(loss)) / (CAPACITY * f64::from(cells.max(1)));
    (-seconds * per_second).exp() as f32
}

/// The temperature once only `decay` of the difference to the equilibrium is left.
pub(super) fn approach(temp: f32, outside: f32, heat: f32, loss: f32, decay: f32) -> f32 {
    let equilibrium = equilibrium(outside, heat, loss);
    equilibrium + (temp - equilibrium) * decay
}

/// The heat lost for every °C.
pub(crate) fn held_loss(loss: f32) -> f32 {
    loss.max(LEAST_LOSS)
}

/// The temperature that a room ends up with.
pub(crate) fn equilibrium(outside: f32, heat: f32, loss: f32) -> f32 {
    (outside + heat / held_loss(loss)).min(outside.max(WARMEST))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
    Live,
    /// Some of its chunks are unloaded: the numbers stand still.
    Frozen,
    /// All chunks are back, the time away is not yet balanced.
    Back,
}

/// What the balance needs, one cache line per room.
pub(super) struct Numbers {
    pub room: Room,
    pub tick: i64,
    /// The temperature of the last notice.
    pub told: f32,
    /// The share of the difference left after `decay_ticks`, which are nearly always the same.
    decay: f32,
    decay_ticks: i64,
    /// The temperature outside at the last step.
    pub out: f32,
    /// The tick of the next step, and since when there was no time for it.
    pub due: i64,
    pub refused: Option<i64>,
    /// Since when a search waits for the weather of the time away.
    pub weather_wait: Option<i64>,
    pub state: State,
}

impl Numbers {
    /// `key` spreads the steps of the rooms over the ticks.
    pub fn new(key: u32, room: Room, tick: i64, told: f32, out: f32) -> Self {
        Numbers {
            room,
            tick,
            told,
            out,
            due: tick + 1 + i64::from(key) % STEP,
            refused: None,
            weather_wait: None,
            decay: 1.0,
            decay_ticks: 0,
            state: State::Live,
        }
    }

    pub fn add_loss(&mut self, loss: f32) {
        self.room.loss = (self.room.loss + loss).max(0.0);
        self.decay_ticks = 0;
    }

    pub fn next_due(&mut self, now: i64) {
        self.refused = None;
        if self.due <= now {
            self.due += ((now - self.due) / STEP + 1) * STEP;
        }
    }

    /// Brings the temperature to `now`; the temperature outside if any time has passed.
    pub fn advance(&mut self, now: i64, outside: &dyn Outside) -> Option<f32> {
        self.next_due(now);
        let ticks = now - self.tick;
        if ticks <= 0 {
            return None;
        }
        self.tick = now;
        let room = &mut self.room;
        if ticks != self.decay_ticks {
            self.decay = decay(room.loss, room.cells, ticks);
            self.decay_ticks = ticks;
        }
        let out = outside.known(room.center, room.depth_k);
        let out = out.unwrap_or(self.out);
        self.out = out;
        room.temp = approach(room.temp, out, room.heat, room.loss, self.decay);
        Some(out)
    }
}

/// The rest of a room.
pub(super) struct Body {
    pub key: u32,
    pub members: CellSet,
    pub sources: Vec<Pos>,
    /// Heat of the sources as they are now; the numbers of a room that is not live lag behind.
    pub heat: f64,
    pub lit: u32,
    /// Its unloaded chunks.
    pub missing: Vec<Chunk>,
    /// Unloaded chunks it waits for to be searched again.
    pub borders: Vec<Chunk>,
    /// Changed blocks at and beside its cells that no search has started from yet.
    pub dirt: FxSet<Pos>,
    pub wait: Option<Wait>,
    pub recheck: Option<i64>,
    /// Chunks where it has a source but perhaps no cells.
    pub touched: Vec<Chunk>,
    pub memory: Memory,
    /// Its sources as they were when it froze, until it is back.
    pub away: Vec<Fed>,
}

impl Body {
    /// The chunks it has cells or sources in, some more than once.
    pub fn chunks(&self) -> impl Iterator<Item = Chunk> {
        let cells = self.members.sections().map(|(at, _)| [at[0], at[2]]);
        cells.chain(self.touched.iter().copied())
    }

    pub fn new(key: u32, members: CellSet) -> Self {
        Body {
            key,
            members,
            sources: Vec::new(),
            heat: 0.0,
            lit: 0,
            missing: Vec::new(),
            borders: Vec::new(),
            dirt: FxSet::default(),
            wait: None,
            recheck: None,
            touched: Vec::new(),
            memory: Memory::default(),
            away: Vec::new(),
        }
    }

    /// One source changes from `old` to `new`.
    pub fn change_heat(&mut self, old: f32, new: f32) {
        self.lit = self.lit + u32::from(new > 0.0) - u32::from(old > 0.0);
        self.heat += f64::from(new) - f64::from(old);
        if self.lit == 0 {
            self.heat = 0.0;
        }
    }
}

pub(super) type Sections = std::vec::IntoIter<(Pos, Box<[u64; 64]>)>;

/// How many cells two maps have in common.
pub(super) fn common(a: &[u64; 64], b: &[u64; 64]) -> u32 {
    a.iter().zip(b).map(|(a, b)| (a & b).count_ones()).sum()
}

struct Dying {
    key: u32,
    sections: Sections,
    touched: Vec<Chunk>,
}

/// The "section" of a room in a chunk where it has only a source.
const NOWHERE: i32 = i32::MIN;

/// That a room has cells in a section.
struct Entry {
    height: i32,
    key: u32,
    /// The box around its cells there. A section can have dozens of small rooms, and asking each for
    /// its cells makes a search among them many times slower.
    low: [u8; 3],
    high: [u8; 3],
}

impl Entry {
    fn new(height: i32, key: u32) -> Self {
        Entry {
            height,
            key,
            low: [16; 3],
            high: [0; 3],
        }
    }

    /// Takes in the cells of a map.
    fn widen(&mut self, map: &[u64; 64]) {
        for (word, bits) in map.iter().enumerate() {
            // A word has four rows of 16 along x, one after the other along z.
            for row in 0..4 {
                let cells = (bits >> (16 * row)) as u16;
                if cells != 0 {
                    let (y, z) = ((word / 4) as u8, (word % 4 * 4 + row) as u8);
                    let (first, last) = (cells.trailing_zeros(), 15 - cells.leading_zeros());
                    for (axis, low, high) in [(0, first as u8, last as u8), (1, y, y), (2, z, z)] {
                        self.low[axis] = self.low[axis].min(low);
                        self.high[axis] = self.high[axis].max(high);
                    }
                }
            }
        }
    }

    fn may_have(&self, p: Pos) -> bool {
        let is_within = |a: usize| (self.low[a]..=self.high[a]).contains(&((p[a] & 15) as u8));
        p[1] >> 4 == self.height && (0..3).all(is_within)
    }
}

/// Rooms go by keys, which are never used twice: a key left in the index of chunks after its room
/// is gone, or put there before the room is ready, means nothing.
#[derive(Default)]
pub(super) struct Store {
    numbers: Vec<Numbers>,
    bodies: Vec<Body>,
    slots: FxMap<u32>,
    chunks: FxMap<Chunk, Vec<Entry>>,
    dying: VecDeque<Dying>,
    keys: u32,
    /// How many maps of cells were read to find rooms.
    #[cfg(test)]
    pub maps_read: std::cell::Cell<u32>,
}

impl Store {
    pub fn new_key(&mut self) -> u32 {
        self.keys += 1;
        self.keys
    }

    pub fn is_empty(&self) -> bool {
        self.numbers.is_empty()
    }

    pub fn len(&self) -> usize {
        self.numbers.len()
    }

    pub fn has(&self, key: u32) -> bool {
        self.slots.contains_key(&key)
    }

    pub fn body(&self, key: u32) -> Option<&Body> {
        self.slots.get(&key).map(|&i| &self.bodies[i as usize])
    }

    pub fn get(&mut self, key: u32) -> Option<(&mut Numbers, &mut Body)> {
        let i = *self.slots.get(&key)? as usize;
        Some((&mut self.numbers[i], &mut self.bodies[i]))
    }

    pub fn numbers(&self, key: u32) -> Option<&Numbers> {
        self.numbers.get(*self.slots.get(&key)? as usize)
    }

    pub fn state(&self, key: u32) -> Option<State> {
        self.slots
            .get(&key)
            .map(|&i| self.numbers[i as usize].state)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Numbers, &Body)> {
        self.numbers.iter().zip(&self.bodies)
    }

    pub fn numbers_mut(&mut self) -> &mut [Numbers] {
        &mut self.numbers
    }

    pub fn body_at(&mut self, slot: usize) -> &mut Body {
        &mut self.bodies[slot]
    }

    /// The room with the cell `p`.
    pub fn find(&self, p: Pos) -> Option<u32> {
        self.slot_at(p).map(|i| self.bodies[i].key)
    }

    pub fn room_at(&self, p: Pos) -> Option<&Room> {
        self.slot_at(p).map(|i| &self.numbers[i].room)
    }

    fn slot_at(&self, p: Pos) -> Option<usize> {
        self.chunks
            .get(&chunk_of(p))?
            .iter()
            .filter(|entry| entry.may_have(p))
            .filter_map(|entry| self.slots.get(&entry.key).map(|&i| i as usize))
            .find(|&i| {
                #[cfg(test)]
                self.maps_read.set(self.maps_read.get() + 1);
                self.bodies[i].members.contains(p)
            })
    }

    /// The rooms with a cell or a source in the chunk.
    pub fn in_chunk(&self, chunk: Chunk) -> Vec<u32> {
        let mut keys: Vec<u32> = self.chunks.get(&chunk).map_or(Vec::new(), |list| {
            list.iter()
                .map(|entry| entry.key)
                .filter(|&key| self.has(key))
                .collect()
        });
        keys.sort_unstable();
        keys.dedup();
        keys
    }

    /// Whether a room may have a cell or a source in the chunk.
    pub fn is_in_chunk(&self, chunk: Chunk) -> bool {
        self.chunks.contains_key(&chunk)
    }

    /// Calls `each` with every room that shares cells with the map of the section `at`.
    pub fn overlaps(&self, at: Pos, map: &[u64; 64], mut each: impl FnMut(u32, u32)) {
        for Entry { height, key, .. } in self.chunks.get(&[at[0], at[2]]).into_iter().flatten() {
            if *height != at[1] {
                continue;
            }
            if let Some(other) = self.body(*key).and_then(|b| b.members.section(at)) {
                match common(map, other) {
                    0 => {}
                    cells => each(*key, cells),
                }
            }
        }
    }

    /// Makes the cells of a room in a new section known; they are found only after `insert`.
    pub fn index(&mut self, key: u32, at: Pos, map: &[u64; 64]) {
        let mut entry = Entry::new(at[1], key);
        entry.widen(map);
        self.chunks.entry([at[0], at[2]]).or_default().push(entry);
    }

    /// The same for more cells in a section that is known already.
    pub fn index_more(&mut self, key: u32, at: Pos, map: &[u64; 64]) {
        let list = self.chunks.get_mut(&[at[0], at[2]]);
        let mut entries = list.into_iter().flatten();
        let entry = entries.find(|e| e.key == key && e.height == at[1]);
        debug_assert!(entry.is_some(), "section {at:?} of room {key} is not known");
        if let Some(entry) = entry {
            entry.widen(map);
        }
    }

    pub fn insert(&mut self, numbers: Numbers, body: Body) {
        self.slots.insert(body.key, self.bodies.len() as u32);
        self.numbers.push(numbers);
        self.bodies.push(body);
    }

    /// Adds a source to a room.
    pub fn add_source(&mut self, key: u32, p: Pos, heat: f32) {
        let Some(&slot) = self.slots.get(&key) else {
            return;
        };
        let (numbers, body) = (
            &mut self.numbers[slot as usize],
            &mut self.bodies[slot as usize],
        );
        body.sources.push(p);
        body.change_heat(0.0, heat);
        if numbers.state == State::Live {
            numbers.room.heat = body.heat as f32;
        }
        let chunk = chunk_of(p);
        let list = self.chunks.entry(chunk).or_default();
        if !list.iter().any(|entry| entry.key == key) {
            list.push(Entry::new(NOWHERE, key));
            body.touched.push(chunk);
        }
    }

    /// Takes the room out at once and leaves its cells to `free`.
    pub fn remove(&mut self, key: u32) -> Option<(Numbers, Body)> {
        let slot = self.slots.remove(&key)? as usize;
        let numbers = self.numbers.swap_remove(slot);
        let mut body = self.bodies.swap_remove(slot);
        if let Some(moved) = self.bodies.get(slot) {
            self.slots.insert(moved.key, slot as u32);
        }
        let touched = std::mem::take(&mut body.touched);
        self.retire(key, std::mem::take(&mut body.members), touched);
        Some((numbers, body))
    }

    /// Cells that belong to no room, indexed or not.
    pub fn retire(&mut self, key: u32, members: CellSet, touched: Vec<Chunk>) {
        self.dying.push_back(Dying {
            key,
            sections: members.into_sections(),
            touched,
        });
    }

    /// The same for what is left of a set.
    pub fn retire_sections(&mut self, key: u32, sections: Sections) {
        self.dying.push_back(Dying {
            key,
            sections,
            touched: Vec::new(),
        });
    }

    /// Whether the index of chunks holds live rooms only.
    #[cfg(test)]
    pub fn is_tidy(&self) -> bool {
        self.chunks
            .values()
            .flatten()
            .all(|entry| self.has(entry.key))
    }

    pub fn has_dying(&self) -> bool {
        !self.dying.is_empty()
    }

    /// Frees at most `sections` maps of dead rooms.
    pub fn free(&mut self, sections: u32) {
        for _ in 0..sections {
            let Some(dying) = self.dying.front_mut() else {
                return;
            };
            let chunk = match dying.sections.next() {
                Some((at, _)) => [at[0], at[2]],
                None => match dying.touched.pop() {
                    Some(chunk) => chunk,
                    None => {
                        self.dying.pop_front();
                        continue;
                    }
                },
            };
            let key = dying.key;
            self.unindex(key, chunk);
        }
    }

    /// Forgets that a dead room had cells in the chunk.
    pub fn unindex(&mut self, key: u32, chunk: Chunk) {
        if let Some(list) = self.chunks.get_mut(&chunk) {
            list.retain(|entry| entry.key != key);
            if list.is_empty() {
                self.chunks.remove(&chunk);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_that_come_later_are_found_too() {
        let cells = [[33, 5, 7], [40, 0, 15], [32, 15, 0], [47, 9, 9]];
        let mut store = Store::default();
        let key = store.new_key();
        let mut members = CellSet::default();
        for (i, p) in cells.into_iter().enumerate() {
            let mut alone = CellSet::default();
            alone.insert(p);
            for (at, map) in alone.sections() {
                match i {
                    0 => store.index(key, at, map),
                    _ => store.index_more(key, at, map),
                }
                members.merge(at, Box::new(*map));
            }
        }
        let room = Room {
            id: 1,
            temp: 20.0,
            cells: members.len(),
            openings: 0,
            loss: 1.0,
            depth_k: 1.0,
            heat: 0.0,
            center: cells[0],
        };
        store.insert(
            Numbers::new(key, room, 0, 20.0, 0.0),
            Body::new(key, members),
        );
        assert_eq!(cells.map(|p| store.find(p)), [Some(key); 4]);
        assert_eq!(store.find([34, 5, 7]), None);
        assert_eq!(store.find([33, 21, 7]), None);
    }
}
