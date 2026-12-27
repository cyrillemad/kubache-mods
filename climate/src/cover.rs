//! Snow and ice by the temperature of the climate: what the game asks about the weather of a
//! place, the ice that froze by it, and the look of chunks that were away.
//!
//! The game asks in the middle of a tick, when nothing can be asked of the host. What a place
//! needs to be known is found out after the tick; until then the game goes by its own rules.

use std::cmp::Reverse;
use std::collections::{BTreeSet, BinaryHeap, HashMap, VecDeque};
use std::ops::ControlFlow;

use climate_rules::almanac::DAY;
use climate_rules::ambient::{Place, Profile, Realm};
use climate_rules::rooms::{Heated, Rooms};
use climate_rules::search::Pos;
use climate_rules::snow::{Cover, SETTLED, Sky};
use mod_api::{Heightmap, LevelRef, ServerHost, Tag};

use crate::data;
use crate::ground::{self, with_level};
use crate::heat::Warmth;
use crate::saved::get;
use crate::state::{self, Climate};
use crate::survey::pack;

/// In the data of a chunk: the ice that froze by itself, packed as in `survey`.
const ICE: &str = "ice";
/// The last tick known at which the chunk was there and looked as the weather had left it.
const COVER_AT: &str = "cover_at";
/// Ticks until the mark of a chunk that stays loaded is written again.
const AGAIN: i64 = DAY;
const COLUMNS: u16 = 256;

/// The snow and ice of one level.
#[derive(Default)]
pub(crate) struct Covers {
    /// The game time of the last tick, and whether it thundered.
    now: i64,
    thunder: bool,
    chunks: HashMap<[i32; 2], Covered>,
    /// Chunks whose data is not read yet.
    unread: VecDeque<[i32; 2]>,
    /// Chunks that were away for long. In both queues a chunk that has nothing to do is skipped.
    away: VecDeque<[i32; 2]>,
    /// When to mark the others again; an entry counts only if the chunk says the same.
    again: BinaryHeap<Reverse<(i64, [i32; 2])>>,
    /// Ice that froze and went since the last tick.
    notes: Vec<(Pos, bool)>,
    /// Chunks whose list of ice changed.
    changed: BTreeSet<[i32; 2]>,
}

#[derive(Default)]
struct Covered {
    /// `None` until the data is read.
    ice: Option<BTreeSet<i32>>,
    /// The next column to bring to what the weather has made of it, if that is still to be done.
    pass: Option<u16>,
    /// Nothing is known of its past: it may get snow, but keeps what it has.
    is_new: bool,
    /// Columns that changed since the chunk came. That pass leaves them as they are, unless the
    /// chunk is new: there it is the game that still changes them.
    touched: BTreeSet<u16>,
    /// Until when it looks as the weather has left it.
    at: i64,
    /// When to mark it again.
    due: i64,
}

impl Covered {
    /// The next column of the pass.
    fn next(&mut self) -> Option<u16> {
        let left = self.pass?..COLUMNS;
        let next = left
            .into_iter()
            .find(|column| self.is_new || !self.touched.contains(column));
        self.pass = Some(next.map_or(COLUMNS, |column| column + 1));
        next
    }
}

fn chunk_of([x, _, z]: Pos) -> [i32; 2] {
    [x >> 4, z >> 4]
}

/// What there is to do for a level.
enum Task {
    Read([i32; 2]),
    Mark([i32; 2]),
    Column([i32; 2]),
}

impl Covers {
    pub fn chunk_loaded(&mut self, chunk: [i32; 2]) {
        self.chunks.insert(chunk, Covered::default());
        self.unread.push_back(chunk);
    }

    pub fn chunk_unloaded(&mut self, chunk: [i32; 2]) {
        self.chunks.remove(&chunk);
    }

    fn may_melt(&self, p: Pos) -> bool {
        let ice = self.chunks.get(&chunk_of(p)).and_then(|c| c.ice.as_ref());
        ice.is_some_and(|ice| ice.contains(&pack(p)))
    }

    /// `is_ice` tells whether the new block is.
    fn block_changed(&mut self, p: Pos, is_ice: impl FnOnce() -> bool) {
        let chunk = chunk_of(p);
        let Some(covered) = self.chunks.get_mut(&chunk) else {
            return;
        };
        if covered.pass.is_some() || covered.ice.is_none() {
            covered
                .touched
                .insert(((p[2] & 15) << 4 | p[0] & 15) as u16);
        }
        match &mut covered.ice {
            Some(ice) if !ice.contains(&pack(p)) => {}
            Some(ice) => {
                if !is_ice() {
                    ice.remove(&pack(p));
                    self.changed.insert(chunk);
                }
            }
            // It may be on the list.
            None if !is_ice() => self.notes.push((p, false)),
            None => {}
        }
    }

    /// The first task that is still one.
    fn task(&mut self, now: i64) -> Option<Task> {
        while let Some(chunk) = self.unread.front() {
            if self.chunks.get(chunk).is_some_and(|c| c.ice.is_none()) {
                return Some(Task::Read(*chunk));
            }
            self.unread.pop_front();
        }
        while let Some(&Reverse((due, chunk))) = self.again.peek()
            && due <= now
        {
            let covered = self.chunks.get(&chunk);
            if covered.is_some_and(|c| c.due == due && c.pass.is_none()) {
                return Some(Task::Mark(chunk));
            }
            self.again.pop();
        }
        while let Some(chunk) = self.away.front() {
            if self.chunks.get(chunk).is_some_and(|c| c.pass.is_some()) {
                return Some(Task::Column(*chunk));
            }
            self.away.pop_front();
        }
        None
    }

    pub fn is_waiting(&mut self, now: i64) -> bool {
        self.task(now).is_some()
    }

    fn marked(&mut self, chunk: [i32; 2], at: i64) {
        if let Some(covered) = self.chunks.get_mut(&chunk) {
            covered.pass = None;
            covered.is_new = false;
            covered.touched.clear();
            covered.at = at;
            covered.due = at + AGAIN;
            self.again.push(Reverse((covered.due, chunk)));
        }
    }

    /// The game does not tick this chunk, so it is as if away.
    fn passed_by(&mut self, chunk: [i32; 2], now: i64) {
        let Some(covered) = self.chunks.get_mut(&chunk) else {
            return;
        };
        if now - covered.at >= SETTLED {
            covered.pass = Some(0);
            self.away.push_back(chunk);
        } else {
            covered.due = now + AGAIN;
            self.again.push(Reverse((covered.due, chunk)));
        }
    }
}

impl Climate {
    /// `None` where the weather is the game's own, and as long as the place is not known.
    fn sky(&mut self, dimension: &str, p: Pos) -> Option<Sky> {
        if let Realm::Constant(_) = self.tables.realms.realm(dimension) {
            return None;
        }
        let level = self.levels.get_mut(dimension)?;
        let boost = match level.heat.warmth(p)? {
            Warmth::Boost(more) | Warmth::Unclosed(more) => more,
            Warmth::Room(_) | Warmth::None => 0.0,
        };
        let place = open_place(level.known_profile(p)?, p[1]);
        let Covers { now, thunder, .. } = level.covers;
        let temp = self.weather(&place, boost, now, now + 1).first()?.temp;
        let precipitation = self.journal.precipitation_at(now);
        Some(self.tables.snow.sky(temp, thunder, precipitation))
    }

    /// What the weather has made of a column that nobody saw. `None` if its climate is not known.
    fn cover(&mut self, dimension: &str, p: Pos, boost: f32, now: i64) -> Option<Cover> {
        let place = open_place(self.levels.get_mut(dimension)?.known_profile(p)?, p[1]);
        let pieces = self.weather(&place, boost, now - SETTLED, now);
        Some(self.tables.snow.after(&pieces, now))
    }
}

/// A place under the open sky of a dimension with seasons.
fn open_place(profile: Profile, y: i32) -> Place {
    Place {
        realm: Realm::Seasonal,
        profile,
        y: y as f32,
        depth_k: 0.0,
    }
}

/// What the weather does at `p`, which is under the open sky. `None` leaves it to the game.
pub fn sky(dimension: &str, p: Pos) -> Option<Sky> {
    let settings = data::settings().values;
    if !settings.snow_cover {
        return None;
    }
    let mut sky = state::with(|climate| climate.sky(dimension, p)).flatten()?;
    sky.freezes &= settings.water_freezes;
    Some(sky)
}

/// Remembers that water froze at `p`, or that this ice is gone.
pub fn note_ice(dimension: &str, p: Pos, is_there: bool) {
    with_level(dimension, |level| level.covers.notes.push((p, is_there)));
}

/// Whether the ice at `p` is some that froze by itself.
pub fn may_melt(dimension: &str, p: Pos) -> bool {
    with_level(dimension, |level| level.covers.may_melt(p)) == Some(true)
}

/// `is_ice` tells whether the new block is, by the rules of `state::with`.
pub(crate) fn block_changed(dimension: &str, p: Pos, is_ice: impl FnOnce() -> bool) {
    with_level(dimension, |level| level.covers.block_changed(p, is_ice));
}

/// The level in place whose snow and ice is looked after.
pub(crate) struct Keeper<'a> {
    pub level: LevelRef,
    pub dimension: &'a str,
    pub now: i64,
}

impl Keeper<'_> {
    fn with<R>(&self, f: impl FnOnce(&mut Covers) -> R) -> Option<R> {
        with_level(self.dimension, |level| f(&mut level.covers))
    }

    /// Puts what froze and went into the lists of the chunks, every tick.
    pub fn note(&self, host: &mut dyn ServerHost) {
        let thunder = self.level.is_thundering(host) == Some(true);
        let notes = self.with(|covers| {
            (covers.now, covers.thunder) = (self.now, thunder);
            std::mem::take(&mut covers.notes)
        });
        for (p, is_there) in notes.unwrap_or_default() {
            let chunk = chunk_of(p);
            self.read(host, chunk);
            self.with(|covers| {
                let covered = covers.chunks.get_mut(&chunk);
                let Some(ice) = covered.and_then(|covered| covered.ice.as_mut()) else {
                    return;
                };
                let is_new = match is_there {
                    true => ice.insert(pack(p)),
                    false => ice.remove(&pack(p)),
                };
                if is_new {
                    covers.changed.insert(chunk);
                }
            });
        }
        let changed = self.with(|covers| {
            let changed = std::mem::take(&mut covers.changed).into_iter();
            let lists = changed.filter_map(|chunk| {
                let ice = covers.chunks.get(&chunk)?.ice.as_ref()?;
                Some((chunk, ice.iter().copied().collect()))
            });
            lists.collect::<Vec<_>>()
        });
        for (chunk, ice) in changed.unwrap_or_default() {
            ground::keep(host, self.level, chunk, [(ICE, Tag::IntArray(ice))]);
        }
    }

    /// Reads the data of a chunk if that was not done yet.
    fn read(&self, host: &mut dyn ServerHost, chunk: [i32; 2]) {
        let is_unread = |covers: &mut Covers| covers.chunks.get(&chunk).map(|c| c.ice.is_none());
        if self.with(is_unread).flatten() != Some(true) {
            return;
        }
        let data = ground::chunk_data(host, self.level, chunk).filter(ground::is_readable);
        let read = |key| data.as_ref().and_then(|data| get(data, key));
        let ice = match read(ICE) {
            Some(Tag::IntArray(ice)) => ice.iter().copied().collect(),
            _ => BTreeSet::new(),
        };
        let since = match read(COVER_AT) {
            Some(Tag::Long(at)) => Some(*at),
            _ => None,
        };
        let since = since.filter(|at| *at <= self.now);
        let is_on = data::settings().values.snow_cover;
        self.with(|covers| {
            let Some(covered) = covers.chunks.get_mut(&chunk) else {
                return;
            };
            covered.ice = Some(ice);
            match since {
                Some(at) if !is_on || self.now - at < SETTLED => covers.marked(chunk, at),
                None if !is_on => covers.marked(chunk, self.now),
                _ => {
                    covered.is_new = since.is_none();
                    covered.pass = Some(0);
                    covers.away.push_back(chunk);
                }
            }
        });
        // The game is going to ask about it.
        with_level(self.dimension, |level| {
            level.known_profile([chunk[0] * 16, 0, chunk[1] * 16]);
        });
    }

    /// Writes down that the chunk looks as it should.
    fn mark(&self, host: &mut dyn ServerHost, chunk: [i32; 2]) {
        self.with(|covers| covers.marked(chunk, self.now));
        // Without snow by the climate the chunk is as if away: it catches up once there is.
        if data::settings().values.snow_cover {
            let at = Tag::Long(self.now);
            ground::keep(host, self.level, chunk, [(COVER_AT, at)]);
        }
    }

    pub fn is_waiting(&self) -> bool {
        self.with(|covers| covers.is_waiting(self.now)) == Some(true)
    }

    /// One small step of the work. `false` if it has to wait for the climate of a chunk.
    pub fn go_on(&self, host: &mut dyn ServerHost, rooms: &Rooms) -> bool {
        match self.with(|covers| covers.task(self.now)).flatten() {
            Some(Task::Read(chunk)) => self.read(host, chunk),
            Some(Task::Mark(chunk)) => {
                let p = [chunk[0] * 16, 0, chunk[1] * 16];
                let is_on = data::settings().values.snow_cover;
                if is_on && self.level.entity_ticking(host, p) == Some(false) {
                    self.with(|covers| covers.passed_by(chunk, self.now));
                } else {
                    self.mark(host, chunk);
                }
            }
            Some(Task::Column(chunk)) => return self.column(host, rooms, chunk),
            None => {}
        }
        true
    }

    /// Brings the next column of a chunk to what the weather has made of it.
    fn column(&self, host: &mut dyn ServerHost, rooms: &Rooms, chunk: [i32; 2]) -> bool {
        let next = self.with(|covers| {
            let covered = covers.chunks.get_mut(&chunk)?;
            Some((covered.next()?, covered.is_new))
        });
        let Some((column, is_new)) = next.flatten() else {
            self.mark(host, chunk);
            return true;
        };
        let (x, z) = (i32::from(column & 15), i32::from(column >> 4));
        let (x, z) = (chunk[0] * 16 + x, chunk[1] * 16 + z);
        let mut top = None;
        let read = |_: (i32, i32), y| {
            top = y;
            ControlFlow::Break(())
        };
        let columns = [(x, z)];
        let kind = Heightmap::MotionBlocking;
        let level = self.level;
        let is_read = level.visit_surface_heights(host, &columns, kind, &mut { read });
        let Some(y) = top.filter(|_| is_read.is_ok()) else {
            return true;
        };
        let p = [x, y, z];
        let boost = match rooms.at(p) {
            Heated::Boost(more) | Heated::Unclosed(more) => more,
            Heated::Room(_) | Heated::None => 0.0,
        };
        let cover = state::with(|climate| climate.cover(self.dimension, p, boost, self.now));
        let is_snowy = match cover.flatten() {
            Some(Cover::Keep) => return true,
            Some(Cover::Bare) if is_new => return true,
            Some(Cover::Bare) => false,
            Some(Cover::Layer) => true,
            None => {
                // It is on the list of what to find out now.
                self.with(|covers| {
                    if let Some(covered) = covers.chunks.get_mut(&chunk) {
                        covered.pass = Some(column);
                    }
                    covers.away.rotate_left(1);
                });
                return false;
            }
        };
        if let Err(e) = level.settle_snow(host, p, is_snowy) {
            log::debug!("Kubache Climate: the snow at {p:?} stays as it is: {e:?}");
        }
        true
    }
}

#[cfg(test)]
mod tests;
