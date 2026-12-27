//! The work of `Rooms::search`, cut into units of some tens of microseconds.
//!
//! A job searches one room again (or a new source, or a room of the save) in a volume per seed.
//! Rooms that its volumes run into join it, and in the end all volumes replace all of its rooms at
//! once.

use std::collections::VecDeque;

use super::columns::Column;
use super::sources::square_distance;
use super::store::{Sections, State};
use super::{
    Chunk, Outside, PATIENCE, Pending, Place, QUIET, RECHECK, Rooms, WEATHER_WAIT, Wait, Who,
    around, chunk_of,
};
use crate::search::{Blocks, CellSet, Found, FxMap, FxSet, Kind, Pos, Search};

/// Cells of a flood per unit.
pub(super) const FLOOD: u32 = 64;
/// Sections of dead rooms freed per unit.
const FREE: u32 = 64;
/// Blocks looked at for chores and for seeds per unit.
const CHORES: usize = 64;
const SEEDS: usize = 256;
/// How often a job looks for new seeds in the blocks changed since it began.
const REFILLS: u32 = 16;

enum Seed {
    Cell(Pos),
    /// The cells that the room of this key had at and beside a changed block.
    Beside(u32, Pos),
}

/// A finished flood.
pub(super) struct Volume {
    /// Its key if it becomes a room.
    pub key: u32,
    pub found: Found,
    /// Sections already compared; `None` once all are.
    pub compared: Option<usize>,
    /// Rooms it shares cells with, and how many.
    pub shared: Vec<(u32, u32)>,
    /// Pending rooms that are here.
    pub saved: Vec<u32>,
    /// Finished volumes of the same job that it shares cells with, and how many: the world changed
    /// between the two floods.
    pub crossed: Vec<(u32, u32)>,
    /// Whether it was put together from volumes of different moments.
    pub patched: bool,
}

/// An earlier volume on its way into a later one.
pub(super) struct Merge {
    pub key: u32,
    pub found: Found,
    pub sections: Sections,
    pub cells: u32,
}

impl Volume {
    pub fn contains(&self, p: Pos) -> bool {
        self.found.members.contains(p)
    }

    /// Adds the numbers of an earlier volume of `cells` cells whose cells are here now, as far as
    /// these were new.
    pub fn adopt(&mut self, other: Found, cells: u32) {
        let found = &mut self.found;
        let new = found.members.len() - found.cells;
        let share = new as f32 / cells.max(1) as f32;
        found.cells = found.members.len();
        found.openings += (other.openings as f32 * share) as u32;
        found.loss += other.loss * share;
        found.loss_k += other.loss_k * share;
        found.sources.extend(other.sources);
        found.unloaded.extend(other.unloaded);
        self.patched = true;
    }
}

/// A room, source or saved room that a job settles, with the wait it had before.
pub(super) struct Party {
    pub who: Who,
    wait: Option<Wait>,
    /// The changed blocks its seeds came from.
    dirt: FxSet<Pos>,
}

pub(super) struct Job {
    pub started: i64,
    recheck: bool,
    /// The first one is whom the job is for.
    pub parties: Vec<Party>,
    seeds: VecDeque<Seed>,
    /// Sources in walls, tried after all other seeds.
    walls: VecDeque<Pos>,
    flood: Option<Search>,
    comparing: Option<Volume>,
    pub merging: Option<Merge>,
    pub done: Vec<Volume>,
    /// Whether a volume was thrown away for a later one that is no room.
    pub torn: bool,
    refills: u32,
    /// Blocks changed in the volumes meanwhile.
    pub changed: FxMap<Pos, Wait>,
    /// Chunks loaded meanwhile.
    pub loaded: FxSet<Chunk>,
}

impl Job {
    fn new(started: i64, recheck: bool) -> Self {
        Job {
            started,
            recheck,
            parties: Vec::new(),
            seeds: VecDeque::new(),
            walls: VecDeque::new(),
            flood: None,
            comparing: None,
            merging: None,
            done: Vec::new(),
            torn: false,
            refills: 0,
            changed: FxMap::default(),
            loaded: FxSet::default(),
        }
    }

    pub fn has(&self, who: Who) -> bool {
        self.parties.iter().any(|party| party.who == who)
    }

    fn volumes(&self) -> impl Iterator<Item = &CellSet> {
        let flood = self.flood.iter().map(Search::members);
        let finished = self.comparing.iter().chain(&self.done);
        flood.chain(finished.map(|v| &v.found.members))
    }

    /// Whether a block is in or beside what has been flooded so far. Of a volume on its way into
    /// another only the sections are told apart.
    pub fn touches(&self, p: Pos) -> bool {
        let near = |at: Pos| (0..3).all(|a| (-1..=16).contains(&(p[a] - (at[a] << 4))));
        self.volumes()
            .any(|cells| cells.contains(p) || around(p).iter().any(|&q| cells.contains(q)))
            || self.merging().any(near)
    }

    /// The sections of a merge that are still to come.
    fn merging(&self) -> impl Iterator<Item = Pos> {
        let left = self.merging.iter().flat_map(|m| m.sections.as_slice());
        left.map(|(at, _)| *at)
    }

    /// Whether anything of the chunk has been flooded so far.
    fn is_in_chunk(&self, c: Chunk) -> bool {
        self.volumes().any(|cells| cells.in_chunk(c))
            || self.merging().any(|at| [at[0], at[2]] == c)
    }

    pub fn note(&mut self, p: Pos, wait: Wait) {
        if self.touches(p) {
            let before = self.changed.get(&p).copied();
            self.changed.insert(p, wait.and(before));
        }
    }

    /// The sky above a passable cell may have changed: notes it if a volume saw it otherwise.
    fn note_light(&mut self, p: Pos, lit: bool, wait: Wait) {
        let known = self.volumes().any(|cells| cells.contains(p));
        if known == lit {
            self.note(p, wait);
        }
    }
}

/// Where a source gives its heat.
enum Seat {
    /// It starts a room from this cell.
    Cell(Pos),
    /// Outdoors, unless there is a room in the chunk that is not loaded.
    Outdoor(Option<Chunk>),
    Away(Chunk),
}

fn seat(b: &impl Blocks, p: Pos) -> Seat {
    match b.cell(p).kind {
        Kind::Open => Seat::Cell(p),
        // A search takes no heat from doors.
        Kind::Sky | Kind::Door => Seat::Outdoor(None),
        Kind::Unloaded => Seat::Away(chunk_of(p)),
        Kind::Wall => {
            let mut away = None;
            for q in around(p) {
                match b.cell(q).kind {
                    Kind::Open => return Seat::Cell(q),
                    Kind::Unloaded => away = away.or(Some(chunk_of(q))),
                    _ => {}
                }
            }
            Seat::Outdoor(away)
        }
    }
}

/// The side of a source of a saved room that faces the middle of the room.
pub(super) fn seat_towards(b: &impl Blocks, p: Pos, center: Pos) -> Option<Pos> {
    if b.cell(p).kind != Kind::Wall {
        return None;
    }
    let distance = |q: &Pos| square_distance(*q, center);
    let open = |q: &Pos| b.cell(*q).kind == Kind::Open;
    around(p).into_iter().filter(open).min_by_key(distance)
}

enum Next {
    Flood(Pos),
    /// More seeds to look at in the next unit.
    More,
    Nothing,
}

impl Rooms {
    /// Works as long as there is something to do and `go_on` agrees, which is asked before every
    /// unit of work.
    pub fn search(
        &mut self,
        now: i64,
        b: &impl Blocks,
        outside: &dyn Outside,
        go_on: &mut dyn FnMut() -> bool,
    ) {
        while self.has_work(now) && go_on() {
            self.work(now, b, outside);
        }
    }

    /// Whether `search` would do anything.
    pub fn has_work(&self, now: i64) -> bool {
        !self.late.is_empty()
            || !self.looks.is_empty()
            || !self.columns.is_empty()
            || self.store.has_dying()
            || self.active.is_some()
            || self.parked.is_some()
            || self.is_due(now)
            || self.rechecks.first().is_some_and(|(at, _)| *at <= now)
    }

    /// Whether the next job had better wait: what is still to be passed on belongs into it. Columns
    /// can keep coming, so they hold it up only for a while.
    fn is_early(&self, now: i64) -> bool {
        let fresh = |(at, _): &(i64, Who)| now < at.saturating_add(PATIENCE);
        !self.late.is_empty() || (!self.columns.is_empty() && self.due.first().is_some_and(fresh))
    }

    fn is_due(&self, now: i64) -> bool {
        self.due.first().is_some_and(|(at, _)| *at <= now)
    }

    /// One unit. Chores and freeing are small enough to go along with a piece of a job, so that
    /// neither of them can hold up the other.
    fn work(&mut self, now: i64, b: &impl Blocks, outside: &dyn Outside) {
        self.do_chores(now, b);
        self.store.free(FREE);
        if self.is_due(now)
            && self.parked.is_none()
            && self
                .active
                .as_ref()
                .is_some_and(|job| job.recheck && job.flood.is_some())
        {
            self.parked = self.active.take();
        }
        match self.active.take() {
            Some(job) => self.active = self.advance(now, b, outside, job),
            None if self.is_early(now) => {}
            None => self.choose(now, b, outside),
        }
    }

    fn do_chores(&mut self, now: i64, b: &impl Blocks) {
        let mut left = CHORES;
        while left > 0
            && let Some((p, wait)) = self.late.pop_front()
        {
            left -= 1;
            let queued = now;
            self.touch(p, Wait { queued, ..wait });
        }
        while left > 0
            && let Some(p) = self.looks.pop_front()
        {
            left -= 1;
            self.look(now, b, p);
        }
        while left > 0 && !self.columns.is_empty() {
            left -= 1;
            let Some(mut column) = self.columns.take() else {
                if let Some(at) = self.columns.next_turn()
                    && !self.matters(at)
                {
                    self.columns.skip_turn();
                }
                continue;
            };
            self.columns.take_over(&mut column);
            while self.walk_down(now, b, &mut column) {
                self.columns.take_over(&mut column);
                if left == 0 {
                    self.columns.interrupt(column);
                    break;
                }
                left -= 1;
            }
        }
    }

    /// Whether the light in a column can matter to anyone: whoever comes later sees it as it is
    /// then.
    fn matters(&self, [x, z]: [i32; 2]) -> bool {
        let beside = [[x, z], [x + 1, z], [x - 1, z], [x, z + 1], [x, z - 1]];
        beside.map(|[x, z]| [x >> 4, z >> 4]).iter().any(|&chunk| {
            self.store.is_in_chunk(chunk)
                || !self.sources.in_chunk(chunk).is_empty()
                || self.jobs().any(|job| job.is_in_chunk(chunk))
        })
    }

    /// Looks at one more cell of a column; `false` at its end.
    fn walk_down(&mut self, now: i64, b: &impl Blocks, column: &mut Column) -> bool {
        let [x, y, z] = column.at;
        let p = [x, y - 1, z];
        let kind = b.cell(p).kind;
        if kind == Kind::Unloaded {
            let list = self.lost_columns.entry(chunk_of(p)).or_default();
            list.push(Column { ..*column });
            return false;
        }
        column.at = p;
        column.left -= 1;
        let wait = Wait {
            queued: now,
            ..column.wait
        };
        let lit = match kind {
            Kind::Sky => true,
            Kind::Open => false,
            _ => return false,
        };
        for job in self.active.iter_mut().chain(&mut self.parked) {
            job.note_light(p, lit, wait);
        }
        match (self.store.find(p), lit) {
            (Some(key), true) => self.dirty(key, Some(p), wait),
            (None, false) => self.touch(p, wait),
            _ => {}
        }
        for q in std::iter::once(p).chain(around(p)) {
            let outdoor = self.sources.get(q).map(|s| s.place() == Place::Outdoor);
            if outdoor == Some(!lit) {
                self.wake(q, wait);
            }
        }
        column.left > 0
    }

    /// A new source waits for its search only if it needs one.
    fn look(&mut self, now: i64, b: &impl Blocks, p: Pos) {
        let who = Who::Source(p);
        let wait = match self.sources.get(p) {
            Some(s) if s.is_free() && s.heat > 0.0 => s.wait,
            _ => return,
        };
        if wait.is_some() && self.settle(now, b, p).is_none() {
            self.set_wait(who, None);
        }
    }

    /// Finds the place of a source without a room. If that takes a search, returns its seed.
    fn settle(&mut self, now: i64, b: &impl Blocks, p: Pos) -> Option<Pos> {
        let who = Who::Source(p);
        let seed = match seat(b, p) {
            Seat::Cell(seed) => seed,
            Seat::Away(chunk) => {
                self.wait_for(who, &[chunk]);
                return None;
            }
            Seat::Outdoor(away) => {
                self.sources.set_place(p, Place::Outdoor);
                self.set_recheck(who, Some(now + RECHECK));
                self.wait_for(who, away.as_slice());
                return None;
            }
        };
        if self.is_anchor(p, |_| true) {
            // It comes back with its room.
            return None;
        }
        let Some(key) = self.store.find(seed) else {
            return Some(seed);
        };
        if self.store.state(key) == Some(State::Frozen) {
            let missing = self.store.body(key).map(|body| body.missing.clone());
            self.wait_for(who, &missing.unwrap_or_default());
        } else {
            self.give(p, key);
        }
        None
    }

    /// Makes a known source a part of a room.
    pub(super) fn give(&mut self, p: Pos, key: u32) {
        self.refused.remove(&Who::Source(p));
        self.set_wait(Who::Source(p), None);
        self.set_recheck(Who::Source(p), None);
        self.sources.set_place(p, Place::Room(key));
        let heat = self.sources.get(p).map_or(0.0, |s| s.heat);
        self.store.add_source(key, p, heat);
    }

    /// Whether a pending room that passes `counts` has `p` as a source or its centre.
    pub(super) fn is_anchor(&self, p: Pos, counts: impl Fn(u32) -> bool) -> bool {
        let list = self.anchors.get(&chunk_of(p));
        list.is_some_and(|list| list.iter().any(|&(q, key)| q == p && counts(key)))
    }

    /// Remembers that a source without a room stands in a volume over the cap. Only a change since
    /// `started` is a reason to try again before the recheck.
    pub(super) fn fail(&mut self, now: i64, p: Pos, started: i64) {
        self.sources.set_place(p, Place::Unclosed);
        self.set_recheck(Who::Source(p), Some(now + RECHECK));
        let wait = self.sources.get(p).and_then(|s| s.wait);
        self.set_wait(Who::Source(p), wait.filter(|w| w.last >= started));
    }

    /// Starts the next job. Searches go in the order in which they became due, so a room that
    /// changes all the time is searched once and then queues up behind the others.
    fn choose(&mut self, now: i64, b: &impl Blocks, outside: &dyn Outside) {
        if self.is_due(now) {
            if let Some((_, who)) = self.due.pop_first() {
                self.start(now, b, outside, who, false);
            }
        } else if self.parked.is_some() {
            self.active = self.parked.take();
        } else if self.rechecks.first().is_some_and(|(at, _)| *at <= now)
            && let Some((_, who)) = self.rechecks.pop_first()
        {
            self.start(now, b, outside, who, true);
        }
    }

    fn start(&mut self, now: i64, b: &impl Blocks, outside: &dyn Outside, who: Who, recheck: bool) {
        let mut job = Job::new(now, recheck);
        match who {
            Who::Room(key) => {
                if self.store.state(key) == Some(State::Frozen) {
                    self.set_recheck(who, Some(now + RECHECK));
                    return;
                }
                if self.lacks_weather(now, outside, who) {
                    return self.put_off(now, who);
                }
                self.join(now, &mut job, who);
            }
            Who::Source(p) => {
                match self.sources.get(p) {
                    Some(s) if !s.is_free() => return,
                    Some(s) if s.heat > 0.0 => {}
                    _ => return self.forget(p),
                }
                let Some(seed) = self.settle(now, b, p) else {
                    return self.set_wait(who, None);
                };
                self.join(now, &mut job, who);
                job.seeds.push_back(Seed::Cell(seed));
            }
            Who::Saved(key) => {
                if let Some(chunk) = self.away(b, key) {
                    self.set_wait(who, None);
                    self.wait_for(who, &[chunk]);
                    return;
                }
                if self.lacks_weather(now, outside, who) {
                    return self.put_off(now, who);
                }
                self.join(now, &mut job, who);
            }
        }
        self.active = Some(job);
    }

    fn put_off(&mut self, now: i64, who: Who) {
        let wait = self.wait_of(who).copied().flatten();
        self.set_wait(who, Some(put_off(now, wait)));
    }

    /// Whether a room that was away, or is from the save, had better wait: the weather it was in
    /// all that time is not known yet. After a while a guess has to do.
    fn lacks_weather(&mut self, now: i64, outside: &dyn Outside, who: Who) -> bool {
        let away = match who {
            Who::Room(key) => self.store.get(key).and_then(|(numbers, _)| {
                let is_back = numbers.state == State::Back;
                is_back.then_some((
                    &numbers.room.center,
                    numbers.room.depth_k,
                    &mut numbers.weather_wait,
                ))
            }),
            Who::Saved(key) => self.pending.get_mut(&key).map(|pending| {
                let room = &pending.room;
                (&room.center, room.depth_k, &mut pending.weather_wait)
            }),
            Who::Source(_) => None,
        };
        let Some((&center, depth_k, weather_wait)) = away else {
            return false;
        };
        outside.known(center, depth_k).is_none()
            && now - *weather_wait.get_or_insert(now) < WEATHER_WAIT
    }

    /// The first chunk that a pending room cannot be looked for without.
    pub(super) fn away(&self, b: &impl Blocks, key: u32) -> Option<Chunk> {
        let room = &self.pending.get(&key)?.room;
        std::iter::once(&room.center)
            .chain(&room.sources)
            .find(|&&p| b.cell(p).kind == Kind::Unloaded)
            .map(|&p| chunk_of(p))
    }

    /// Makes `who` a part of the job, with its seeds.
    pub(super) fn join(&mut self, now: i64, job: &mut Job, who: Who) {
        if self.parked.as_ref().is_some_and(|parked| parked.has(who))
            && let Some(parked) = self.parked.take()
        {
            self.cancel(now, parked, None);
        }
        let wait = self.wait_of(who).copied().flatten();
        self.set_wait(who, None);
        let mut dirt = FxSet::default();
        match who {
            Who::Source(_) => {}
            Who::Room(key) => {
                let Some((numbers, body)) = self.store.get(key) else {
                    return;
                };
                dirt = std::mem::take(&mut body.dirt);
                for &p in &body.sources {
                    if body.members.contains(p) {
                        job.seeds.push_back(Seed::Cell(p));
                    } else {
                        job.walls.push_back(p);
                    }
                }
                job.seeds.extend(dirt.iter().map(|&p| Seed::Beside(key, p)));
                job.seeds.push_back(Seed::Cell(numbers.room.center));
            }
            Who::Saved(key) => {
                if let Some(Pending { room, .. }) = self.pending.get(&key) {
                    // The centre first: a source in a wall may lead into the room next door.
                    job.seeds.push_back(Seed::Cell(room.center));
                    job.walls.extend(&room.sources);
                }
            }
        }
        job.parties.push(Party { who, wait, dirt });
    }

    /// Blocks changed since the rooms joined may have cut off a part that no flood has reached:
    /// they are seeds too. `false` if there are none.
    fn refill(&mut self, job: &mut Job) -> bool {
        if job.refills == REFILLS {
            return false;
        }
        let before = job.seeds.len();
        for party in &mut job.parties {
            if let Who::Room(key) = party.who
                && let Some((_, body)) = self.store.get(key)
            {
                let wait = body.wait.unwrap_or(Wait::at(job.started));
                for p in body.dirt.drain() {
                    job.seeds.push_back(Seed::Beside(key, p));
                    party.dirt.insert(p);
                    // The volumes so far may have seen it before the change.
                    let known = job.changed.get(&p).copied();
                    job.changed.insert(p, wait.and(known));
                }
            }
        }
        job.refills += u32::from(job.seeds.len() > before);
        job.seeds.len() > before
    }

    /// Whether the job cannot go on without the chunk.
    pub(super) fn suffers(&self, job: &Job, c: Chunk) -> bool {
        job.is_in_chunk(c)
            || job.parties.iter().any(|party| match party.who {
                Who::Room(key) => self.store.state(key) == Some(State::Frozen),
                Who::Source(p) => chunk_of(p) == c,
                Who::Saved(_) => false,
            })
    }

    /// Gives up a job; everything stays as it was. Whom it was for is tried again at once or, with
    /// `chunks`, when one of them is loaded.
    pub(super) fn cancel(&mut self, now: i64, job: Job, chunks: Option<&[Chunk]>) {
        // A chunk that has appeared meanwhile will not appear again.
        let chunks = chunks.filter(|chunks| !chunks.iter().any(|c| job.loaded.contains(c)));
        for (i, Party { who, wait, dirt }) in job.parties.into_iter().enumerate() {
            if let Who::Room(key) = who
                && let Some((_, body)) = self.store.get(key)
            {
                body.dirt.extend(dirt);
            }
            match chunks {
                Some(chunks) if i == 0 => {
                    self.wait_for(who, chunks);
                    self.refused.insert(who, now + RECHECK);
                    self.set_recheck(who, Some(now + RECHECK));
                    // Changes since the search began have to wait as well.
                    if let Some(wait) = self.wait_of(who).copied().flatten() {
                        self.ask(who, wait);
                    }
                }
                _ => {
                    if let Some(wait) = wait {
                        self.ask(who, wait);
                    } else if i == 0 && job.recheck {
                        self.set_recheck(who, Some(now));
                    }
                }
            }
        }
        if let Some(flood) = job.flood {
            let key = self.store.new_key();
            self.store.retire(key, flood.into_members(), Vec::new());
        }
        if let Some(merge) = job.merging {
            self.store.retire_sections(merge.key, merge.sections);
        }
        for volume in job.comparing.into_iter().chain(job.done) {
            self.retire(volume);
        }
    }

    pub(super) fn retire(&mut self, volume: Volume) {
        self.store
            .retire(volume.key, volume.found.members, Vec::new());
    }

    /// The next unit of a job; `None` once it is over.
    fn advance(
        &mut self,
        now: i64,
        b: &impl Blocks,
        outside: &dyn Outside,
        mut job: Job,
    ) -> Option<Job> {
        if let Some(flood) = &mut job.flood {
            let before = flood.members().len();
            let found = flood.step(b, FLOOD);
            let after = found.as_ref().map_or(flood.members().len(), |f| f.cells);
            self.searched = self.searched.saturating_add(after - before);
            if let Some(found) = found {
                job.flood = None;
                job.comparing = Some(Volume {
                    key: self.store.new_key(),
                    found,
                    compared: Some(0),
                    shared: Vec::new(),
                    saved: Vec::new(),
                    crossed: Vec::new(),
                    patched: false,
                });
            }
            return Some(job);
        }
        if let Some(mut volume) = job.comparing.take() {
            if !self.compare(now, b, &mut volume, &job) || !self.absorb(&mut job, &mut volume) {
                job.comparing = Some(volume);
                return Some(job);
            }
            self.recognize(b, &job, &mut volume);
            let hold = self.admit(now, b, &mut job, &volume);
            let rooms = volume.shared.iter().map(|&(key, _)| Who::Room(key));
            let mut mixed = rooms.chain(volume.saved.iter().map(|&key| Who::Saved(key)));
            let is_early =
                !volume.found.capped && mixed.any(|who| self.lacks_weather(now, outside, who));
            job.done.push(volume);
            if let Some(chunks) = hold {
                self.cancel(now, job, Some(&chunks));
                return None;
            }
            if is_early {
                for (i, party) in job.parties.iter_mut().enumerate() {
                    if i == 0 || party.wait.is_some() {
                        party.wait = Some(put_off(now, party.wait));
                    }
                }
                self.cancel(now, job, None);
                return None;
            }
            return Some(job);
        }
        match self.next_seed(b, &mut job) {
            Next::Flood(seed) => job.flood = Some(Search::new(vec![seed], self.cap)),
            Next::More => {}
            Next::Nothing => {
                self.replace(now, b, outside, job);
                return None;
            }
        }
        Some(job)
    }

    fn next_seed(&mut self, b: &impl Blocks, job: &mut Job) -> Next {
        let mut left = SEEDS;
        while left > 0 {
            left = left.saturating_sub(1 + job.done.len());
            if let Some(seed) = job.seeds.pop_front() {
                match seed {
                    Seed::Beside(key, p) => {
                        if let Some(body) = self.store.body(key) {
                            for q in std::iter::once(p).chain(around(p)) {
                                if body.members.contains(q) {
                                    job.seeds.push_front(Seed::Cell(q));
                                }
                            }
                        }
                    }
                    Seed::Cell(p) => {
                        if !job.done.iter().any(|v| v.contains(p)) && b.cell(p).kind == Kind::Open {
                            return Next::Flood(p);
                        }
                    }
                }
            } else if let Some(p) = job.walls.pop_front() {
                let listed = |v: &Volume| {
                    !v.found.capped && (v.contains(p) || around(p).iter().any(|&q| v.contains(q)))
                };
                if job.done.iter().any(listed) || self.sources.get(p).is_none_or(|s| s.heat <= 0.0)
                {
                    continue;
                }
                let seed = match (seat(b, p), job.parties.first()) {
                    // It had a room before: rather that one than the first.
                    (
                        Seat::Cell(_),
                        Some(Party {
                            who: Who::Saved(key),
                            ..
                        }),
                    ) => self
                        .pending
                        .get(key)
                        .and_then(|saved| seat_towards(b, p, saved.room.center)),
                    (Seat::Cell(seed), _) => Some(seed),
                    _ => None,
                };
                if let Some(seed) = seed
                    && !job.done.iter().any(|v| v.contains(seed))
                    // A source that now belongs to another room moves there without a search.
                    && self.store.find(seed).is_none_or(|key| job.has(Who::Room(key)))
                {
                    return Next::Flood(seed);
                }
            } else if !self.refill(job) {
                return Next::Nothing;
            }
        }
        Next::More
    }
}

/// The wait of someone who cannot be searched just now.
fn put_off(now: i64, wait: Option<Wait>) -> Wait {
    Wait {
        queued: now + QUIET,
        ..wait.unwrap_or(Wait::at(now))
    }
}

/// Whether the source at `p` stands in the volume or would start from one of its cells.
pub(super) fn reaches(b: &impl Blocks, found: &Found, p: Pos) -> bool {
    found.members.contains(p)
        || matches!(seat(b, p), Seat::Cell(seed) if found.members.contains(seed))
}
