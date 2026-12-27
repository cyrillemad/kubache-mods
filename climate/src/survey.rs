//! Where the heat sources of the loaded chunks are.
//!
//! A chunk keeps the positions of its blocks that can give heat, lit or not. A chunk without the
//! list is looked through, and every chunk again now and then: not every write to the world tells
//! `block_changed`.

use std::collections::{BTreeSet, HashMap, VecDeque};

use climate_rules::rooms::Rooms;
use climate_rules::search::Pos;
use mod_api::{Compound, LevelRef, ServerHost, Tag};

use crate::data::{self, CellTable};
use crate::ground;
use crate::saved::get;

/// Ticks until a chunk is looked through again.
const AGAIN: i64 = 12_000;
const SOURCES: &str = "sources";
/// Of the table that the list was made with, see `CellTable::sources_id`.
const TABLE: &str = "sources_of";

/// The list in the data of a chunk. `None` if it was not looked through yet, or with other blocks
/// in mind.
pub(crate) fn sources_of(data: &Compound, cells: &CellTable) -> Option<BTreeSet<i32>> {
    let is_valid =
        ground::is_readable(data) && get(data, TABLE) == Some(&Tag::Int(cells.sources_id()));
    match get(data, SOURCES)? {
        Tag::IntArray(sources) if is_valid => Some(sources.iter().copied().collect()),
        _ => None,
    }
}

/// A position in its chunk as one number.
pub(crate) fn pack([x, y, z]: Pos) -> i32 {
    y << 8 | (z & 15) << 4 | (x & 15)
}

fn unpack([cx, cz]: [i32; 2], packed: i32) -> Pos {
    [
        cx * 16 + (packed & 15),
        packed >> 8,
        cz * 16 + (packed >> 4 & 15),
    ]
}

#[derive(Default)]
struct Listed {
    /// `None` until the chunk is looked through.
    sources: Option<BTreeSet<i32>>,
    /// When to look through it again.
    due: i64,
    /// The `sources_id` of the table that the list was made with.
    table: i32,
}

/// A chunk that is being looked through.
struct Running {
    chunk: [i32; 2],
    /// The heights of the sections that are left.
    sections: Vec<i32>,
    /// Only where they are: what they give may change before the end.
    found: BTreeSet<i32>,
}

/// The sources of one level.
#[derive(Default)]
pub(crate) struct Survey {
    chunks: HashMap<[i32; 2], Listed>,
    /// Chunks whose list the rooms have not heard yet.
    untold: VecDeque<[i32; 2]>,
    /// Chunks to look through. In both queues a chunk that is not loaded any more is skipped.
    queue: VecDeque<[i32; 2]>,
    /// All others by the tick they are due; an entry counts only if the chunk says the same.
    again: VecDeque<(i64, [i32; 2])>,
    running: Option<Running>,
    /// Blocks that can give heat and that came or went.
    moved: Vec<(Pos, bool)>,
}

impl Survey {
    /// Whether the running survey has come across the source at `p`.
    #[cfg(test)]
    pub fn has_found(&self, p: Pos) -> bool {
        let running = self.running.as_ref();
        running.is_some_and(|r| r.found.iter().any(|q| unpack(r.chunk, *q) == p))
    }

    pub fn chunk_loaded(&mut self, chunk: [i32; 2], sources: Option<BTreeSet<i32>>) {
        self.stop(chunk);
        match &sources {
            Some(_) => self.untold.push_back(chunk),
            None => self.queue.push_back(chunk),
        }
        let listed = Listed {
            sources,
            due: 0,
            table: data::tables().cells.sources_id(),
        };
        self.chunks.insert(chunk, listed);
    }

    pub fn chunk_unloaded(&mut self, chunk: [i32; 2]) {
        self.chunks.remove(&chunk);
        self.stop(chunk);
    }

    /// Notes that a block that can give heat came to a place or left it.
    pub fn moved(&mut self, p: Pos, is_there: bool) {
        self.moved.push((p, is_there));
    }

    pub fn has_moved(&self) -> bool {
        !self.moved.is_empty()
    }

    /// The table of sources has changed.
    pub fn start_again(&mut self) {
        self.running = None;
        self.untold.clear();
        self.queue = self.chunks.keys().copied().collect();
    }

    fn stop(&mut self, chunk: [i32; 2]) -> bool {
        let runs = self.running.as_ref().is_some_and(|r| r.chunk == chunk);
        if runs {
            self.running = None;
        }
        runs
    }

    pub fn is_untold(&self) -> bool {
        !self.untold.is_empty()
    }

    /// Chunks that were not looked through yet, or whose list the rooms have not heard.
    pub fn waiting(&self) -> usize {
        self.untold.len() + self.queue.len() + usize::from(self.running.is_some())
    }

    /// Whether there are chunks that were not looked through yet.
    pub fn is_new(&self) -> bool {
        self.running.is_some() || !self.queue.is_empty()
    }

    pub fn is_due(&self, now: i64) -> bool {
        self.again.front().is_some_and(|(at, _)| *at <= now)
    }

    /// The next chunk to look through.
    fn next(&mut self, now: i64) -> Option<[i32; 2]> {
        while let Some(chunk) = self.queue.pop_front() {
            if self.chunks.contains_key(&chunk) {
                return Some(chunk);
            }
        }
        while self.is_due(now)
            && let Some((at, chunk)) = self.again.pop_front()
        {
            if self.chunks.get(&chunk).is_some_and(|c| c.due == at) {
                return Some(chunk);
            }
        }
        None
    }

    fn look_again_later(&mut self, now: i64, chunk: [i32; 2]) {
        if let Some(listed) = self.chunks.get_mut(&chunk) {
            listed.due = now + AGAIN;
            self.again.push_back((listed.due, chunk));
        }
    }
}

/// The level in place whose survey goes on. The survey itself is in the state, so that the hooks
/// find it.
pub(crate) struct Surveyor<'a> {
    pub level: LevelRef,
    pub dimension: &'a str,
    pub now: i64,
}

impl Surveyor<'_> {
    fn with<R>(&self, f: impl FnOnce(&mut Survey) -> R) -> Option<R> {
        ground::with_level(self.dimension, |level| f(&mut level.heat.survey))
    }

    fn save(
        &self,
        host: &mut dyn ServerHost,
        chunk: [i32; 2],
        sources: &BTreeSet<i32>,
        table: i32,
    ) {
        let sources = Tag::IntArray(sources.iter().copied().collect());
        let values = [(SOURCES, sources), (TABLE, Tag::Int(table))];
        ground::keep(host, self.level, chunk, values);
    }

    /// Puts the blocks that came and went into the lists.
    pub fn note_moved(&self, host: &mut dyn ServerHost) {
        let changed = self.with(|survey| {
            let mut changed = BTreeSet::new();
            for (p, is_there) in std::mem::take(&mut survey.moved) {
                let chunk = [p[0] >> 4, p[2] >> 4];
                if survey.stop(chunk) {
                    survey.queue.push_front(chunk);
                }
                let listed = survey.chunks.get_mut(&chunk);
                let Some(sources) = listed.and_then(|listed| listed.sources.as_mut()) else {
                    continue;
                };
                let is_new = match is_there {
                    true => sources.insert(pack(p)),
                    false => sources.remove(&pack(p)),
                };
                if is_new {
                    changed.insert(chunk);
                }
            }
            let lists = changed.into_iter().filter_map(|chunk| {
                let listed = survey.chunks.get(&chunk)?;
                Some((chunk, listed.sources.clone()?, listed.table))
            });
            lists.collect::<Vec<_>>()
        });
        for (chunk, sources, table) in changed.unwrap_or_default() {
            self.save(host, chunk, &sources, table);
        }
    }

    /// Tells the rooms the list of the next loaded chunk.
    pub fn tell_next(&self, host: &dyn ServerHost, cells: &CellTable, rooms: &mut Rooms) {
        let next = self.with(|survey| {
            let chunk = survey.untold.pop_front()?;
            let sources = survey.chunks.get(&chunk)?.sources.clone()?;
            Some((chunk, sources))
        });
        let Some((chunk, sources)) = next.flatten() else {
            return;
        };
        let mut is_right = true;
        for source in sources {
            is_right &= self.tell(host, cells, rooms, unpack(chunk, source));
        }
        self.with(|survey| {
            if is_right {
                survey.look_again_later(self.now, chunk);
            } else {
                survey.queue.push_back(chunk);
            }
        });
    }

    /// Tells the rooms what the block at `p` gives now. Whether it can give heat at all.
    fn tell(&self, host: &dyn ServerHost, cells: &CellTable, rooms: &mut Rooms, p: Pos) -> bool {
        let state = self.level.block_state(host, p);
        let source = state.filter(|state| cells.is_source(*state));
        if let Some(state) = source {
            rooms.source(self.now, p, cells.cell(state).heat);
        }
        source.is_some()
    }

    /// Looks through one more section, or finds out which ones of the next chunk to look through.
    pub fn go_on(&self, host: &mut dyn ServerHost, rooms: &mut Rooms) {
        let tables = data::tables();
        let running = self.with(|survey| survey.running.take()).flatten();
        let mut running = match running {
            Some(running) => running,
            None => {
                let Some(chunk) = self.with(|survey| survey.next(self.now)).flatten() else {
                    return;
                };
                let Some(sections) = self.sections(host, chunk, &tables.cells) else {
                    return;
                };
                let found = BTreeSet::new();
                Running {
                    chunk,
                    sections,
                    found,
                }
            }
        };
        if let Some(section) = running.sections.pop() {
            self.look_through(host, &tables.cells, section, &mut running);
        }
        if running.sections.is_empty() {
            self.finish(host, &tables.cells, rooms, running);
        } else {
            self.with(|survey| survey.running = Some(running));
        }
    }

    /// The sections of a chunk that may have sources. `None` if it is not loaded.
    fn sections(
        &self,
        host: &dyn ServerHost,
        chunk: [i32; 2],
        cells: &CellTable,
    ) -> Option<Vec<i32>> {
        let chunk = self.level.chunk_ref(host, chunk)?;
        let mut sections = Vec::new();
        for block in cells.sources() {
            sections.extend(chunk.sections_with_block(host, *block)?);
        }
        sections.sort_unstable();
        sections.dedup();
        Some(sections)
    }

    fn look_through(
        &self,
        host: &dyn ServerHost,
        cells: &CellTable,
        section: i32,
        running: &mut Running,
    ) {
        let chunk = self.level.chunk_ref(host, running.chunk);
        let Some(snapshot) = chunk.and_then(|chunk| chunk.snapshot(host)) else {
            return;
        };
        let index = section - (snapshot.min_y() >> 4);
        let Some(blocks) = usize::try_from(index)
            .ok()
            .and_then(|i| snapshot.section(i))
        else {
            return;
        };
        for at in 0..4096 {
            let [x, y, z] = [at & 15, at >> 8, at >> 4 & 15];
            if let Some(state) = blocks.block_state(x as u8, y as u8, z as u8)
                && cells.is_source(state)
            {
                running.found.insert(pack([x, section * 16 + y, z]));
            }
        }
    }

    /// Corrects the list of a chunk and tells the rooms.
    fn finish(
        &self,
        host: &mut dyn ServerHost,
        cells: &CellTable,
        rooms: &mut Rooms,
        Running { chunk, found, .. }: Running,
    ) {
        let table = cells.sources_id();
        let listed = self.with(|survey| {
            survey.look_again_later(self.now, chunk);
            let listed = survey.chunks.get_mut(&chunk)?;
            let table_before = std::mem::replace(&mut listed.table, table);
            Some((listed.sources.replace(found.clone()), table_before))
        });
        let Some((before, table_before)) = listed.flatten() else {
            return;
        };
        for source in &found {
            self.tell(host, cells, rooms, unpack(chunk, *source));
        }
        for gone in before.iter().flatten().filter(|p| !found.contains(p)) {
            rooms.source(self.now, unpack(chunk, *gone), 0.0);
        }
        if table_before != table || before.as_ref() != Some(&found) {
            self.save(host, chunk, &found, table);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_position_fits_into_one_number() {
        for p in [[0, 0, 0], [-1, -64, 17], [31, 319, -16], [5, -1, 9]] {
            assert_eq!(unpack([p[0] >> 4, p[2] >> 4], pack(p)), p);
        }
    }
}
