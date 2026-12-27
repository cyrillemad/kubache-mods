//! All heated rooms of one dimension: when each is searched, how warm it is, and what heat sources
//! do that have no room.
//!
//! Events (`source`, `block_changed`, chunks) only take notes. `search` does the work they ask for
//! in small units, as long as its caller lets it go on; until a search is complete the old room
//! stays as it is. `balance` moves the temperatures.

mod columns;
mod compare;
mod past;
mod replace;
mod sources;
mod store;
mod work;

use std::collections::{BTreeSet, VecDeque};

use crate::crops::Piece;
use crate::search::{Cell, FxMap, Kind, Pos};
use columns::{Column, Columns};
use past::Supplies;
pub use past::{Fed, Past};
use sources::{HELD_BACK, Place, Sources};
use store::{Numbers, State, Store};
pub(crate) use store::{decay, equilibrium, held_loss};
use work::Job;

/// Ticks without a change before a search starts, and the longest wait for them.
const QUIET: i64 = 10;
const PATIENCE: i64 = 40;
/// Ticks until a room is checked without a reason and a failed search is tried again.
const RECHECK: i64 = 12_000;
/// Ticks between two steps of the temperature of a room.
const STEP: i64 = 20;
/// The longest wait of a room that was away for the weather it was in, before it is searched.
const WEATHER_WAIT: i64 = 200;
/// A change nearer than this to a source outside any room is worth another try.
const NEAR: i32 = 16;
/// Rooms without heat go once they are this close to the temperature outside.
const FADED: f32 = 0.5;
/// Degrees between two notices about a room.
const NOTICEABLE: f32 = 1.0;

type Chunk = [i32; 2];

#[derive(Clone, Debug, PartialEq)]
pub struct Room {
    pub id: u32,
    pub temp: f32,
    pub cells: u32,
    /// Faces towards the open sky.
    pub openings: u32,
    pub loss: f32,
    /// How much of the surface weather the walls feel.
    pub depth_k: f32,
    pub heat: f32,
    /// A cell of the room near its middle.
    pub center: Pos,
}

impl Room {
    /// The temperature it ends up with if everything stays as it is.
    pub fn equilibrium(&self, outside: f32) -> f32 {
        store::equilibrium(outside, self.heat, self.loss)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SavedRoom {
    /// When the room had this temperature.
    pub tick: i64,
    pub temp: f32,
    pub cells: u32,
    pub loss: f32,
    pub depth_k: f32,
    pub heat: f32,
    pub center: Pos,
    pub sources: Vec<Pos>,
    /// What the sources had to burn at `tick`. Empty in saves of the first version of the mod.
    pub fed: Vec<Fed>,
    /// What it was like before `tick`, if it has not been all there since the first of these.
    pub past: Vec<Piece>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Notice {
    Appeared(u32),
    /// One degree or more since the last notice.
    Changed {
        id: u32,
        from: f32,
        to: f32,
    },
    Gone(u32),
    /// A room is back, and this source of it was in an unloaded chunk for `away` ticks. It burned
    /// `heat` there, power times ticks.
    Spent {
        p: Pos,
        heat: f64,
        away: i64,
    },
}

/// What warms a place.
#[derive(Clone, Copy, Debug)]
pub enum Heated<'a> {
    Room(&'a Room),
    /// Sources outdoors nearby, °C on top of the weather.
    Boost(f32),
    /// The same, but at least one of them stands in a volume too big for a room.
    Unclosed(f32),
    None,
}

/// The temperature around a room: at its centre, for a share of surface weather.
pub trait Outside {
    /// `None` if finding it out takes longer than a step of a room may; it is there some time
    /// later.
    fn known(&self, center: Pos, depth_k: f32) -> Option<f32>;

    /// The best that can be said of it at once.
    fn guess(&self, center: Pos, depth_k: f32) -> f32;

    /// Day by day from one tick to another, at least one piece, which starts at `from`.
    fn days(&self, center: Pos, depth_k: f32, from: i64, _to: i64) -> Vec<Piece> {
        let temp = self.known(center, depth_k);
        let temp = temp.unwrap_or_else(|| self.guess(center, depth_k));
        vec![Piece { from, temp }]
    }
}

impl<F: Fn(Pos, f32) -> f32> Outside for F {
    fn known(&self, center: Pos, depth_k: f32) -> Option<f32> {
        Some(self(center, depth_k))
    }

    fn guess(&self, center: Pos, depth_k: f32) -> f32 {
        self(center, depth_k)
    }
}

/// Since when, and until when last, something has been changing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Wait {
    first: i64,
    last: i64,
    /// Whoever was already searched meanwhile queues up behind the others from here.
    queued: i64,
}

impl Wait {
    fn at(now: i64) -> Self {
        Wait {
            first: now,
            last: now,
            queued: now,
        }
    }

    fn due(self) -> i64 {
        (self.last + QUIET)
            .min(self.first + PATIENCE)
            .max(self.queued)
    }

    fn and(self, other: Option<Wait>) -> Self {
        other.map_or(self, |other| Wait {
            first: self.first.min(other.first),
            last: self.last.max(other.last),
            queued: self.queued.max(other.queued),
        })
    }
}

/// Who a search is for. Rooms and saved rooms go by internal keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Who {
    Room(u32),
    Source(Pos),
    Saved(u32),
}

/// A room from the save whose place in the world has not been found yet.
struct Pending {
    room: SavedRoom,
    wait: Option<Wait>,
    /// Since when only the weather is missing.
    weather_wait: Option<i64>,
}

pub struct Rooms {
    cap: u32,
    ids: u32,
    store: Store,
    sources: Sources,
    supplies: Supplies,
    /// Sources that something happened to while their rooms are not all there, and since when.
    stirred: FxMap<Pos, i64>,
    pending: FxMap<u32, Pending>,
    /// The centre and the sources of every pending room.
    anchors: FxMap<Chunk, Vec<(Pos, u32)>>,
    /// Searches asked for, by the tick they are due.
    due: BTreeSet<(i64, Who)>,
    /// Checks without a reason, done when nothing else is due.
    rechecks: BTreeSet<(i64, Who)>,
    /// Who is to be searched again when an unloaded chunk appears.
    waiters: FxMap<Chunk, Vec<Who>>,
    /// Whose search ran into a room that is not all there, and until when changes are no reason to
    /// try again.
    refused: FxMap<Who, i64>,
    /// Blocks changed during a search, to be passed on to the new rooms before the next one.
    late: VecDeque<(Pos, Wait)>,
    /// New sources: whether they need a search at all is seen at once.
    looks: VecDeque<Pos>,
    /// Cells under changed blocks, to be looked at before the searches they lead to.
    columns: Columns,
    /// Columns whose chunk was unloaded before that.
    lost_columns: FxMap<Chunk, Vec<Column>>,
    active: Option<Job>,
    /// A recheck interrupted by something more urgent.
    parked: Option<Job>,
    notices: Vec<Notice>,
    /// Cells that searches took in since the last call of `take_searched`.
    searched: u32,
}

impl Rooms {
    /// `cap` is the largest number of cells of a room.
    pub fn new(cap: u32) -> Self {
        Rooms {
            cap,
            ids: 0,
            store: Store::default(),
            sources: Sources::default(),
            supplies: Supplies::default(),
            stirred: FxMap::default(),
            pending: FxMap::default(),
            anchors: FxMap::default(),
            due: BTreeSet::new(),
            rechecks: BTreeSet::new(),
            waiters: FxMap::default(),
            refused: FxMap::default(),
            late: VecDeque::new(),
            looks: VecDeque::new(),
            columns: Columns::default(),
            lost_columns: FxMap::default(),
            active: None,
            parked: None,
            notices: Vec::new(),
            searched: 0,
        }
    }

    /// The rooms, the known heat sources, and the searches that run or wait.
    pub fn counts(&self) -> (usize, usize, usize) {
        let searches = self.due.len() + self.jobs().count();
        (self.store.len(), self.sources.len(), searches)
    }

    /// Cells that searches took in since the last call.
    pub fn take_searched(&mut self) -> u32 {
        std::mem::take(&mut self.searched)
    }

    pub fn load(cap: u32, saved: Vec<SavedRoom>) -> Self {
        let mut rooms = Self::new(cap);
        for (key, room) in (0..).zip(saved) {
            let fed = room.fed.iter().map(|fed| &fed.p);
            let center = std::iter::once(&room.center);
            for &p in center.chain(&room.sources).chain(fed) {
                let list = rooms.anchors.entry(chunk_of(p)).or_default();
                list.push((p, key));
            }
            let pending = Pending {
                room,
                wait: None,
                weather_wait: None,
            };
            rooms.pending.insert(key, pending);
            rooms.ask(Who::Saved(key), Wait::at(i64::MIN / 2));
        }
        rooms
    }

    /// All rooms, those of the previous save that are still being looked for included. The ticks
    /// are those of the last balance, not `now`: the time since is made up for after `load`.
    pub fn save(&self, now: i64) -> Vec<SavedRoom> {
        let known = self.store.iter().map(|(numbers, body)| {
            let room = &numbers.room;
            let lit = |p: &Pos| self.sources.get(*p).is_some_and(|s| s.heat > 0.0);
            let mut fed = match numbers.state {
                State::Live => self.feed(now, body.key),
                _ => body.away.clone(),
            };
            // Whoever opens this save has none of the chunks yet.
            for fed in &mut fed {
                fed.since.get_or_insert(now);
            }
            SavedRoom {
                tick: numbers.tick.min(now),
                temp: room.temp,
                cells: room.cells,
                loss: room.loss,
                depth_k: room.depth_k,
                heat: room.heat,
                center: room.center,
                sources: body.sources.iter().copied().filter(lit).collect(),
                fed,
                past: match numbers.state {
                    State::Live => Vec::new(),
                    _ => body.memory.worked_out(numbers.tick),
                },
            }
        });
        known
            .chain(self.pending.values().map(|pending| {
                let mut room = pending.room.clone();
                for fed in &mut room.fed {
                    fed.since.get_or_insert(now);
                }
                room
            }))
            .collect()
    }

    /// Whether there is nothing to save.
    pub fn is_empty(&self) -> bool {
        self.store.is_empty() && self.pending.is_empty()
    }

    /// Tells the heat of the source at `p`; 0 means there is none, or one that is held back.
    pub fn source(&mut self, now: i64, p: Pos, heat: f32) {
        let heat = match heat > 0.0 {
            true => heat,
            false if self.supplies.is_held_back(p) => HELD_BACK,
            false => 0.0,
        };
        let Some(source) = self.sources.get_mut(p) else {
            // A running search may have seen it lit already: then its room must learn better.
            if heat > 0.0 || self.jobs().any(|job| job.touches(p)) {
                self.sources.insert(p, heat);
                self.ask(Who::Source(p), Wait::at(now));
                self.looks.push_back(p);
            }
            if heat > 0.0 {
                self.stir(now, p);
            }
            return;
        };
        let old = std::mem::replace(&mut source.heat, heat);
        let is_news = old != heat;
        match source.place() {
            Place::Room(key) => {
                if let Some((numbers, body)) = self.store.get(key) {
                    body.change_heat(old, heat);
                    if numbers.state == State::Live {
                        numbers.room.heat = body.heat as f32;
                    }
                }
            }
            Place::Outdoor if heat == 0.0 => self.forget(p),
            // The entry of an unclosed source also remembers the failure.
            Place::Outdoor | Place::Unclosed | Place::New => {}
        }
        if is_news {
            self.stir(now, p);
        }
    }

    pub fn block_changed(&mut self, now: i64, p: Pos, old: Cell, new: Cell) {
        if old.heat != new.heat || (old.kind != new.kind && new.heat > 0.0) {
            self.source(now, p, new.heat);
        }
        if old.kind == new.kind && old.loss == new.loss {
            return;
        }
        for job in self.active.iter_mut().chain(&mut self.parked) {
            job.note(p, Wait::at(now));
        }
        let wait = Wait::at(now);
        if old.kind == Kind::Door && new.kind == Kind::Door {
            for q in around(p) {
                if let Some(key) = self.store.find(q) {
                    self.door_changed(key, p, new.loss - old.loss, wait);
                }
            }
            return;
        }
        self.touch(p, wait);
        let near: Vec<Pos> = self.sources.near(p, NEAR).collect();
        for source in near {
            self.wake(source, wait);
        }
        let nobody = self.store.is_empty() && self.sources.is_empty();
        // Also under a roof: the column of an earlier change above may have ended at this block
        // before it was told, and then nobody has looked below it.
        if old.kind != new.kind && !nobody {
            self.columns.push(Column::under(p, wait));
        }
    }

    /// One face of a room towards a door loses `more` than before.
    fn door_changed(&mut self, key: u32, p: Pos, more: f32, wait: Wait) {
        let searched = self.jobs().any(|job| job.has(Who::Room(key)));
        let Some((numbers, _)) = self.store.get(key) else {
            return;
        };
        let live = numbers.state == State::Live;
        if live {
            numbers.add_loss(more);
        }
        if searched || !live {
            self.dirty(key, Some(p), wait);
        }
    }

    pub fn chunk_loaded(&mut self, now: i64, c: [i32; 2]) {
        for job in self.active.iter_mut().chain(&mut self.parked) {
            job.loaded.insert(c);
        }
        self.saved_chunk(now, c, true);
        for key in self.store.in_chunk(c) {
            self.returns(now, key, c);
            let Some((numbers, body)) = self.store.get(key) else {
                continue;
            };
            body.missing.retain(|&m| m != c);
            if numbers.state == State::Frozen && body.missing.is_empty() {
                numbers.state = State::Back;
                if let Some(wait) = body.wait {
                    self.due.insert((wait.due(), Who::Room(key)));
                }
            }
        }
        let columns = self.lost_columns.remove(&c).unwrap_or_default();
        for column in columns {
            self.columns.push(column);
        }
        for who in self.waiters.remove(&c).unwrap_or_default() {
            if let Who::Room(key) = who
                && let Some((_, body)) = self.store.get(key)
            {
                body.borders.retain(|&b| b != c);
            }
            if self.refused.remove(&who).is_some() {
                self.requeue(now, who);
            }
            self.ask(who, Wait::at(now));
        }
    }

    pub fn chunk_unloaded(&mut self, now: i64, c: [i32; 2]) {
        for job in self.active.iter_mut().chain(&mut self.parked) {
            job.loaded.remove(&c);
        }
        self.saved_chunk(now, c, false);
        for key in self.store.in_chunk(c) {
            self.leaves(now, key, c);
            let Some((numbers, body)) = self.store.get(key) else {
                continue;
            };
            numbers.state = State::Frozen;
            numbers.weather_wait = None;
            if !body.missing.contains(&c) {
                body.missing.push(c);
            }
            if let Some(wait) = body.wait {
                self.due.remove(&(wait.due(), Who::Room(key)));
            }
        }
        for (_, key) in self.anchors.get(&c).into_iter().flatten() {
            if let Some(pending) = self.pending.get_mut(key) {
                pending.weather_wait = None;
            }
        }
        for p in self.sources.in_chunk(c).to_vec() {
            let place = self.sources.get(p).map(|s| s.place());
            if place == Some(Place::Unclosed) {
                // The failure is remembered for when the chunk is back.
                self.set_wait(Who::Source(p), None);
                if let Some(source) = self.sources.get_mut(p) {
                    source.heat = 0.0;
                }
            } else {
                self.forget(p);
            }
        }
        self.supplies.drop_chunk(c);
        // At once, not in `search`: what the search has read by now is only a part.
        if self.active.as_ref().is_some_and(|job| self.suffers(job, c))
            && let Some(job) = self.active.take()
        {
            self.cancel(now, job, None);
        }
        if self.parked.as_ref().is_some_and(|job| self.suffers(job, c))
            && let Some(job) = self.parked.take()
        {
            self.cancel(now, job, None);
        }
    }

    /// Has every room searched and every source without one judged again: the same blocks may mean
    /// something else now. Until its turn comes each keeps its numbers.
    pub fn recheck_all(&mut self, now: i64) {
        // What they have read so far is of the old meaning.
        for job in [self.active.take(), self.parked.take()] {
            if let Some(job) = job {
                self.cancel(now, job, None);
            }
        }
        for (who, _) in std::mem::take(&mut self.refused) {
            self.requeue(now, who);
        }
        let wait = Wait::at(now);
        let rooms: Vec<_> = self
            .store
            .iter()
            .map(|(n, b)| (b.key, n.room.center))
            .collect();
        for (key, center) in rooms {
            // The centre itself may be a wall now.
            self.dirty(key, Some(center), wait);
        }
        for p in self.sources.free().collect::<Vec<_>>() {
            self.wake(p, wait);
        }
        for key in self.pending.keys().copied().collect::<Vec<_>>() {
            self.ask(Who::Saved(key), wait);
        }
    }

    /// One step towards the equilibrium for every room that is due, each every `STEP` ticks at a
    /// time of its own. A room that `go_on` refuses comes again in the next tick, and after `STEP`
    /// more ticks without asking.
    pub fn balance(&mut self, now: i64, outside: &dyn Outside, go_on: &mut dyn FnMut() -> bool) {
        self.catch_up(now, outside, go_on);
        let mut has_time = true;
        self.balance_those(now, outside, |numbers| {
            if now < numbers.due {
                return false;
            }
            let refused = *numbers.refused.get_or_insert(now);
            if now - refused >= STEP {
                return true;
            }
            has_time = has_time && go_on();
            has_time
        });
    }

    /// One step of every room at once.
    #[cfg(test)]
    fn balance_all(&mut self, now: i64, outside: &dyn Outside) {
        self.catch_up(now, outside, &mut || true);
        self.balance_those(now, outside, |_| true);
    }

    fn balance_those(
        &mut self,
        now: i64,
        outside: &dyn Outside,
        mut is_next: impl FnMut(&mut Numbers) -> bool,
    ) {
        let mut faded = Vec::new();
        let mut back = Vec::new();
        let mut changed = Vec::new();
        for (slot, numbers) in self.store.numbers_mut().iter_mut().enumerate() {
            if numbers.state == State::Frozen || !is_next(numbers) {
                continue;
            }
            // What it was like before the room was away says nothing of the time since. Its numbers
            // can stand still a little longer.
            let is_back = numbers.state == State::Back;
            if is_back
                && outside
                    .known(numbers.room.center, numbers.room.depth_k)
                    .is_none()
            {
                continue;
            }
            if is_back {
                numbers.next_due(now);
                back.push(slot);
                continue;
            }
            let Some(out) = numbers.advance(now, outside) else {
                continue;
            };
            let room = &numbers.room;
            if (room.temp - numbers.told).abs() >= NOTICEABLE {
                self.notices.push(Notice::Changed {
                    id: room.id,
                    from: numbers.told,
                    to: room.temp,
                });
                numbers.told = room.temp;
                changed.push((slot, room.temp));
            }
            if room.heat <= 0.0 && (room.temp - out).abs() < FADED {
                faded.push(slot);
            }
        }
        for (slot, temp) in changed {
            self.store.body_at(slot).memory.push(now, temp);
        }
        for slot in back {
            let key = self.store.body_at(slot).key;
            self.bring_back(now, key, outside);
        }
        let faded: Vec<u32> = faded
            .into_iter()
            .map(|slot| self.store.body_at(slot).key)
            .collect();
        for key in faded {
            if let Some((numbers, body)) = self.remove_room(key) {
                self.notices.push(Notice::Gone(numbers.room.id));
                for p in body.sources {
                    self.sources.remove(p);
                }
            }
        }
    }

    pub fn at(&self, p: Pos) -> Heated<'_> {
        if let Some(room) = self.store.room_at(p) {
            return Heated::Room(room);
        }
        match self.sources.boost(p) {
            (0.0, _) => Heated::None,
            (boost, true) => Heated::Unclosed(boost),
            (boost, false) => Heated::Boost(boost),
        }
    }

    /// What has happened since the last call.
    pub fn notices(&mut self) -> Vec<Notice> {
        std::mem::take(&mut self.notices)
    }

    fn jobs(&self) -> impl Iterator<Item = &Job> {
        self.active.iter().chain(&self.parked)
    }

    /// Marks the rooms at and beside a changed block.
    fn touch(&mut self, p: Pos, wait: Wait) {
        for q in std::iter::once(p).chain(around(p)) {
            if let Some(key) = self.store.find(q) {
                self.dirty(key, Some(p), wait);
            }
        }
    }

    fn dirty(&mut self, key: u32, p: Option<Pos>, wait: Wait) {
        if let Some((_, body)) = self.store.get(key)
            && let Some(p) = p
        {
            body.dirt.insert(p);
        }
        self.ask(Who::Room(key), wait);
    }

    /// Something changed near a source without a room: it may have one now.
    fn wake(&mut self, p: Pos, wait: Wait) {
        match self.sources.get(p) {
            Some(s) if !s.is_free() => {}
            Some(s) if s.heat == 0.0 && s.place() == Place::Unclosed => self.forget(p),
            Some(_) => self.ask(Who::Source(p), wait),
            None => {}
        }
    }

    fn forget(&mut self, p: Pos) {
        self.refused.remove(&Who::Source(p));
        self.set_wait(Who::Source(p), None);
        self.set_recheck(Who::Source(p), None);
        self.sources.remove(p);
    }

    fn remove_room(&mut self, key: u32) -> Option<(store::Numbers, store::Body)> {
        let who = Who::Room(key);
        self.refused.remove(&who);
        self.set_wait(who, None);
        self.set_recheck(who, None);
        let (numbers, body) = self.store.remove(key)?;
        for chunk in &body.borders {
            if let Some(list) = self.waiters.get_mut(chunk) {
                list.retain(|&w| w != who);
                if list.is_empty() {
                    self.waiters.remove(chunk);
                }
            }
        }
        Some((numbers, body))
    }

    /// Asks for a search on top of what has been asked before.
    fn ask(&mut self, who: Who, wait: Wait) {
        let mut wait = wait.and(self.wait_of(who).copied().flatten());
        if let Some(&until) = self.refused.get(&who) {
            wait.queued = wait.queued.max(until);
        }
        self.set_wait(who, Some(wait));
    }

    /// Lets the wait of someone who was refused end as if it had been searched just now.
    fn requeue(&mut self, now: i64, who: Who) {
        let wait = self.wait_of(who).copied().flatten();
        let queued = now;
        self.set_wait(who, wait.map(|wait| Wait { queued, ..wait }));
    }

    fn wait_of(&mut self, who: Who) -> Option<&mut Option<Wait>> {
        match who {
            Who::Room(key) => self.store.get(key).map(|(_, body)| &mut body.wait),
            Who::Source(p) => self.sources.get_mut(p).map(|s| &mut s.wait),
            Who::Saved(key) => self.pending.get_mut(&key).map(|p| &mut p.wait),
        }
    }

    /// Frozen rooms keep their wait but are not due until they are back.
    fn set_wait(&mut self, who: Who, wait: Option<Wait>) {
        let Some(slot) = self.wait_of(who) else {
            return;
        };
        if let Some(old) = std::mem::replace(slot, wait) {
            self.due.remove(&(old.due(), who));
        }
        let frozen = matches!(who, Who::Room(key) if self.store.state(key) == Some(State::Frozen));
        if let Some(wait) = wait
            && !frozen
        {
            self.due.insert((wait.due(), who));
        }
    }

    fn set_recheck(&mut self, who: Who, at: Option<i64>) {
        let slot = match who {
            Who::Room(key) => self.store.get(key).map(|(_, body)| &mut body.recheck),
            Who::Source(p) => self.sources.get_mut(p).map(|s| &mut s.recheck),
            Who::Saved(_) => None,
        };
        let Some(slot) = slot else {
            return;
        };
        if let Some(old) = std::mem::replace(slot, at) {
            self.rechecks.remove(&(old, who));
        }
        if let Some(at) = at {
            self.rechecks.insert((at, who));
        }
    }

    /// Asks for `who` again as soon as one of the chunks is loaded.
    fn wait_for(&mut self, who: Who, chunks: &[Chunk]) {
        for &chunk in chunks {
            let list = self.waiters.entry(chunk).or_default();
            if list.contains(&who) {
                continue;
            }
            list.push(who);
            if let Who::Room(key) = who
                && let Some((_, body)) = self.store.get(key)
            {
                body.borders.push(chunk);
            }
        }
    }
}

fn chunk_of(p: Pos) -> Chunk {
    [p[0] >> 4, p[2] >> 4]
}

/// The neighbours of a block, in the order in which a heat source in a wall picks its room.
fn around([x, y, z]: Pos) -> [Pos; 6] {
    [
        [x + 1, y, z],
        [x - 1, y, z],
        [x, y + 1, z],
        [x, y - 1, z],
        [x, y, z + 1],
        [x, y, z - 1],
    ]
}

#[cfg(test)]
mod tests;
