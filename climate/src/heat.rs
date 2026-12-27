//! Heated rooms in the world.
//!
//! The hooks only take notes. The work is done after the tick of a level, while the game has it in
//! place and its saved data can be written, and all levels together get `search_micros` a tick.

use std::collections::{BTreeSet, VecDeque};
use std::time::Instant;

use climate_rules::away::Supply;
use climate_rules::crops::Piece;
use climate_rules::rooms::{Fed, Heated, Notice, Past, Room, Rooms, SavedRoom};
use climate_rules::search::{Cell, Pos};
use mod_api::{BlockState, Compound, Holder, LevelRef, ServerHost, Tag};

use crate::cells::{View, lost_change};
use crate::changes::{Change, Changes};
use crate::clock::{Clock, Step};
use crate::cover::Keeper;
use crate::data::{self, Tables};
use crate::fires;
use crate::ground::{self, Land, with_level};
use crate::probe;
use crate::saved::{Saved, get, put};
use crate::state;
use crate::survey::{Survey, Surveyor};

/// Of the format of the saved rooms.
const VERSION: i32 = 1;
/// Holds saved rooms of another format, for a version of the mod that can read it.
const UNREAD: &str = "unread";
/// Below more than this share of the deep ground a place is called underground.
const DEEP: f32 = 0.5;

/// The rooms of a level, saved with it.
pub(crate) static ROOMS: Saved = Saved::new("kubache_climate:rooms");

/// What the climate keeps of the rooms of one level.
#[derive(Default)]
pub(crate) struct Heat {
    /// `None` until the level ticks for the first time, and while they are being searched.
    rooms: Option<Box<Known>>,
    /// Chunks that came and went since the last tick.
    events: VecDeque<Event>,
    changes: Changes,
    pub survey: Survey,
    /// The blocks mean something else now.
    is_retold: bool,
    /// How often `save` was called.
    saves: u32,
}

struct Known {
    rooms: Rooms,
    /// Changed blocks that the rooms are yet to hear of: the rest of a column.
    told: VecDeque<(Pos, Cell, Cell)>,
    /// Whether the save has rooms, which must go if there are none any more.
    is_saved: bool,
    /// Data that this version cannot read.
    unread: Option<Compound>,
    /// Whether the save may be written. Not if it could not be read.
    is_ours: bool,
}

enum Event {
    Loaded([i32; 2]),
    Unloaded([i32; 2]),
    /// Blocks that changed in a chunk just before it was unloaded.
    Lost(Vec<(Pos, Change)>),
}

impl Heat {
    pub fn chunk_loaded(&mut self, chunk: [i32; 2], sources: Option<BTreeSet<i32>>) {
        self.events.push_back(Event::Loaded(chunk));
        self.survey.chunk_loaded(chunk, sources);
    }

    pub fn chunk_unloaded(&mut self, chunk: [i32; 2]) {
        let lost = self.changes.take_chunk(chunk);
        if !lost.is_empty() {
            self.events.push_back(Event::Lost(lost));
        }
        self.events.push_back(Event::Unloaded(chunk));
        self.survey.chunk_unloaded(chunk);
    }

    /// The table of cells has changed.
    pub fn retell(&mut self) {
        self.is_retold = true;
    }

    /// The room with the cell `p`.
    pub fn room_at(&self, p: Pos) -> Option<Room> {
        match self.rooms.as_ref()?.rooms.at(p) {
            Heated::Room(room) => Some(room.clone()),
            _ => None,
        }
    }

    /// How warm it was at `p` as far as rooms know, and what sources outdoors add there now.
    /// `None` until the rooms are read from the save.
    pub fn past(&self, p: Pos) -> Option<(Past<'_>, f32)> {
        let rooms = &self.rooms.as_ref()?.rooms;
        let more = match rooms.at(p) {
            Heated::Boost(more) | Heated::Unclosed(more) => more,
            Heated::Room(_) | Heated::None => 0.0,
        };
        Some((rooms.past(p), more))
    }

    /// Tells what a source has to burn from now on.
    pub fn supply(&mut self, now: i64, p: Pos, supply: Option<Supply>) {
        if let Some(known) = &mut self.rooms {
            known.rooms.supply(now, p, supply);
        }
    }

    /// Whether a source belongs to a room that is not all there or has not been found.
    pub fn is_away_source(&self, p: Pos) -> bool {
        let known = self.rooms.as_ref();
        known.is_some_and(|known| known.rooms.is_away_source(p))
    }

    /// `None` until the rooms are read from the save.
    pub fn warmth(&self, p: Pos) -> Option<Warmth> {
        Some(match self.rooms.as_ref()?.rooms.at(p) {
            Heated::Room(room) => Warmth::Room(room.clone()),
            Heated::Boost(more) => Warmth::Boost(more),
            Heated::Unclosed(more) => Warmth::Unclosed(more),
            Heated::None => Warmth::None,
        })
    }

    /// Its rooms and what waits, chunks without a known ground apart.
    pub fn load(&self) -> probe::Load {
        let queue = self.changes.len() + self.survey.waiting();
        let Some(known) = &self.rooms else {
            return probe::Load {
                queue,
                ..Default::default()
            };
        };
        let (rooms, sources, searches) = known.rooms.counts();
        probe::Load {
            rooms,
            sources,
            queue: queue + searches + known.told.len(),
        }
    }

    fn has_data_to_save(&self) -> bool {
        let rooms = self.rooms.as_ref();
        self.survey.has_moved()
            || rooms.is_some_and(|k| k.is_ours && (k.is_saved || !k.rooms.is_empty()))
    }
}

/// Takes note of a changed block. Whether it sees the sky is found out later.
pub(crate) fn block_changed(dimension: &str, p: Pos, old: BlockState, new: BlockState) {
    state::with(|climate| {
        let cells = &climate.tables.cells;
        let came = cells.is_source(new);
        let moved = came != cells.is_source(old);
        if !moved && cells.alike(old, new) {
            return;
        }
        let Some(level) = climate.levels.get_mut(dimension) else {
            return;
        };
        if moved {
            level.heat.survey.moved(p, came);
        }
        if came || moved {
            level.fires.changed(p);
        }
        if !cells.alike(old, new) {
            level.heat.changes.add(p, old, new);
        }
    });
}

/// The rooms of a level, out of the state so that the host can be called. They go back even if
/// the work panics; the hooks take their notes meanwhile.
struct Borrowed<'a> {
    dimension: &'a str,
    known: Option<Box<Known>>,
}

impl Drop for Borrowed<'_> {
    fn drop(&mut self) {
        let known = self.known.take();
        with_level(self.dimension, |level| level.heat.rooms = known);
    }
}

/// The work of a level, right after its tick.
pub(crate) fn level_tick(host: &mut dyn ServerHost, level: LevelRef) {
    let tables = data::tables();
    // Without the tags nothing is known of any block.
    if tables.cells.is_empty() || !level.in_place(host) {
        return;
    }
    let Some(dimension) = level.dimension().id(host).map(str::to_owned) else {
        return;
    };
    let Some(now) = state::now(host) else {
        return;
    };
    let time = state::with(|climate| {
        climate.levels.get(&dimension)?;
        Some(climate.turns.time_for(&dimension))
    });
    let Some(time) = time.flatten() else {
        return;
    };
    let start = Instant::now();
    let known = with_level(&dimension, |level| level.heat.rooms.take()).flatten();
    let mut borrowed = Borrowed {
        dimension: &dimension,
        known: Some(known.unwrap_or_else(|| Box::new(read(host, level)))),
    };
    let (mut finished, mut cells) = (true, 0);
    if let Some(known) = &mut borrowed.known {
        let work = Work {
            tables: &tables,
            now,
            at: Surveyor {
                level,
                dimension: &dimension,
                now,
            },
        };
        let clock = Clock::new(start, time);
        finished = work.run(host, known, clock);
        cells = known.rooms.take_searched();
    }
    drop(borrowed);
    let time = start.elapsed();
    state::with(|climate| climate.turns.done(&dimension, time, finished));
    if probe::on() {
        probe::level(time, cells);
    }
}

struct Work<'a> {
    tables: &'a Tables,
    now: i64,
    at: Surveyor<'a>,
}

impl Work<'_> {
    fn heat<R>(&self, f: impl FnOnce(&mut Heat) -> R) -> Option<R> {
        with_level(self.at.dimension, |level| f(&mut level.heat))
    }

    /// Whether nothing is left to do.
    fn run(&self, host: &mut dyn ServerHost, known: &mut Known, mut clock: Clock) -> bool {
        let now = self.now;
        self.take_events(known);
        if self.heat(|heat| heat.survey.has_moved()) == Some(true) {
            self.at.note_moved(host);
        }
        let covers = Keeper {
            level: self.at.level,
            dimension: self.at.dimension,
            now,
        };
        covers.note(host);
        // Each gets half of what is left while another one waits.
        let Known { rooms, told, .. } = known;
        let share = |clock: &Clock, others: bool| match others {
            true => clock.half(),
            false => clock.end,
        };
        let others = rooms.has_work(now) || self.has_changes(told) || self.is_new();
        let until = share(&clock, others);
        self.balance(host, rooms, &mut clock, until);
        let until = share(&clock, rooms.has_work(now) || self.is_new());
        self.tell_changes(host, rooms, told, &mut clock, until);
        let until = share(&clock, rooms.has_work(now));
        self.survey(host, rooms, &mut clock, until, false);
        let until = share(&clock, rooms.has_work(now));
        self.find_corners(host, &mut clock, until);
        let until = share(&clock, rooms.has_work(now));
        self.find_plants(host, rooms, &mut clock, until);
        self.search(host, rooms, &mut clock);
        let end = clock.end;
        self.tell_changes(host, rooms, told, &mut clock, end);
        self.survey(host, rooms, &mut clock, end, true);
        while covers.is_waiting() && clock.go(Step::Cover, end) && covers.go_on(host, rooms) {}
        self.heat(|heat| heat.changes.end_round());
        // Every tick, so that none pile up.
        let notices = rooms.notices();
        if !notices.is_empty() {
            with_level(self.at.dimension, |level| {
                for notice in &notices {
                    if let Notice::Spent { p, heat, away } = *notice {
                        level.heaters.spent(now, p, heat, away);
                    }
                }
            });
            for notice in &notices {
                if let Notice::Spent { p, away, .. } = *notice {
                    fires::spent(host, self.at.level, self.at.dimension, p, away);
                }
            }
            state::with(|climate| climate.watch.rooms(self.at.dimension, notices));
        }
        self.look_at_fires(host, rooms);
        !(rooms.has_work(now) || self.is_new() || self.has_changes(told) || covers.is_waiting())
    }

    fn look_at_fires(&self, host: &dyn ServerHost, rooms: &mut Rooms) {
        let (level, at) = (self.at.level, self.at.dimension);
        let Some(mut fires) = with_level(at, |level| std::mem::take(&mut level.fires)) else {
            return;
        };
        fires::look(host, level, at, self.tables, self.now, &mut fires, rooms);
        with_level(at, |level| level.fires = fires);
    }

    /// Notes of the hooks that cost next to nothing.
    fn take_events(&self, known: &mut Known) {
        let now = self.now;
        let rooms = &mut known.rooms;
        let taken = self.heat(|heat| {
            let is_retold = std::mem::take(&mut heat.is_retold);
            if is_retold {
                heat.survey.start_again();
            }
            (std::mem::take(&mut heat.events), is_retold)
        });
        let (events, is_retold) = taken.unwrap_or_default();
        if is_retold || !events.is_empty() {
            // They came before.
            for (p, old, new) in known.told.drain(..) {
                rooms.block_changed(now, p, old, new);
            }
        }
        for event in events {
            match event {
                Event::Loaded(chunk) => rooms.chunk_loaded(now, chunk),
                Event::Unloaded(chunk) => rooms.chunk_unloaded(now, chunk),
                Event::Lost(changes) => {
                    for (p, change) in changes {
                        let (p, old, new) = lost_change(&self.tables.cells, p, change);
                        rooms.block_changed(now, p, old, new);
                    }
                }
            }
        }
        if is_retold {
            rooms.recheck_all(now);
        }
    }

    fn balance(&self, host: &dyn ServerHost, rooms: &mut Rooms, clock: &mut Clock, until: Instant) {
        let view = self.view(host);
        if let Some(land) = Land::new(&view, self.now) {
            rooms.balance(self.now, &land, &mut || clock.spare(Step::Room, until));
        }
    }

    fn find_corners(&self, host: &dyn ServerHost, clock: &mut Clock, until: Instant) {
        let is_wanted =
            || with_level(self.at.dimension, |level| level.wants_corner()) == Some(true);
        if !is_wanted() {
            return;
        }
        let view = self.view(host);
        let Some(land) = Land::new(&view, self.now) else {
            return;
        };
        while is_wanted() && clock.go(Step::Corner, until) {
            land.next_corner();
        }
    }

    /// Finds out where the plants stand that the game asks about.
    fn find_plants(&self, host: &dyn ServerHost, rooms: &Rooms, clock: &mut Clock, until: Instant) {
        let at = self.at.dimension;
        let is_waiting = || with_level(at, |level| level.plants.is_waiting()) == Some(true);
        if !is_waiting() {
            return;
        }
        let view = self.view(host);
        let Some(land) = Land::new(&view, self.now) else {
            return;
        };
        while is_waiting() && clock.go(Step::Plant, until) {
            let next = with_level(at, |level| level.plants.next()).flatten();
            let Some((p, wants_past)) = next else {
                return;
            };
            let Some(place) = land.place_of(p) else {
                continue;
            };
            // Empty if there is no such room any more.
            let past = || rooms.saved_past(self.now, p, &land).unwrap_or_default();
            let past = wants_past.then(past);
            with_level(at, |level| level.plants.found(self.now, p, place, past));
        }
    }

    fn view<'h>(&'h self, host: &'h dyn ServerHost) -> View<'h> {
        View::new(host, self.at.level, self.at.dimension, self.tables)
    }

    /// Whether there is something the rooms should hear before the next search.
    fn has_changes(&self, told: &VecDeque<(Pos, Cell, Cell)>) -> bool {
        !told.is_empty()
            || self.heat(|heat| !heat.changes.is_empty() || heat.survey.is_untold()) == Some(true)
    }

    fn tell_changes(
        &self,
        host: &dyn ServerHost,
        rooms: &mut Rooms,
        told: &mut VecDeque<(Pos, Cell, Cell)>,
        clock: &mut Clock,
        until: Instant,
    ) {
        if !self.has_changes(told) {
            return;
        }
        let view = self.view(host);
        while self.has_changes(told) && clock.go(Step::Change, until) {
            // With many sources around, a single block is work enough for a step.
            if let Some((p, old, new)) = told.pop_front() {
                rooms.block_changed(self.now, p, old, new);
            } else if self.heat(|heat| heat.survey.is_untold()) == Some(true) {
                self.at.tell_next(host, &self.tables.cells, rooms);
            } else if let Some(column) = self.heat(|heat| heat.changes.next()).flatten() {
                told.extend(view.changes(&column));
            }
        }
    }

    /// Whether there are chunks that nothing is known of.
    fn is_new(&self) -> bool {
        let is_new = |level: &mut ground::LevelClimate| {
            level.is_waiting()
                || level.heat.survey.is_new()
                || level.wants_corner()
                || level.plants.is_waiting()
        };
        with_level(self.at.dimension, is_new) == Some(true)
    }

    /// `again` allows the chunks that were looked through before.
    fn survey(
        &self,
        host: &mut dyn ServerHost,
        rooms: &mut Rooms,
        clock: &mut Clock,
        until: Instant,
        again: bool,
    ) {
        loop {
            let level = |level: &mut ground::LevelClimate| {
                let survey = &level.heat.survey;
                let look = survey.is_new() || (again && survey.is_due(self.now));
                (level.is_waiting(), look)
            };
            let (measure, look) = with_level(self.at.dimension, level).unwrap_or_default();
            let step = if measure { Step::Ground } else { Step::Survey };
            if !(measure || look) || !clock.go(step, until) {
                return;
            }
            if measure {
                ground::measure_next(host, self.at.level, self.at.dimension);
            } else {
                self.at.go_on(host, rooms);
            }
        }
    }

    fn search(&self, host: &dyn ServerHost, rooms: &mut Rooms, clock: &mut Clock) {
        if rooms.has_work(self.now) {
            let view = self.view(host);
            let Some(land) = Land::new(&view, self.now) else {
                return;
            };
            let end = clock.end;
            rooms.search(self.now, &view, &land, &mut || clock.go(Step::Search, end));
        }
    }
}

/// The rooms of a level as they were saved.
fn read(host: &mut dyn ServerHost, level: LevelRef) -> Known {
    let cap = data::settings().values.room_cap;
    let mut known = Known {
        rooms: Rooms::new(cap),
        told: VecDeque::new(),
        is_saved: false,
        unread: None,
        is_ours: true,
    };
    let data = match ROOMS.read(host, level, Holder::Level) {
        Ok(Some(data)) => data,
        Ok(None) => return known,
        Err(e) => {
            // New ones would overwrite those that are there.
            ROOMS.log(
                &e,
                "the saved rooms are out of reach, new ones are not saved",
            );
            known.is_ours = false;
            return known;
        }
    };
    known.is_saved = true;
    match from_nbt(&data) {
        Some(rooms) => {
            known.rooms = Rooms::load(cap, rooms);
            if let Some(Tag::Compound(unread)) = get(&data, UNREAD) {
                known.unread = Some(unread.clone());
            }
        }
        None => {
            log::error!(
                "Kubache Climate: the saved rooms are of another version or damaged. \
                 They are found anew, the old data is kept as \"{UNREAD}\""
            );
            known.unread = Some(data);
        }
    }
    known
}

/// The levels that `save` has something to write for.
pub(crate) fn unsaved() -> Vec<String> {
    let unsaved = state::with(|climate| {
        let levels = climate.levels.iter();
        let unsaved = levels.filter(|(_, level)| level.heat.has_data_to_save());
        unsaved.map(|(id, _)| id.clone()).collect()
    });
    unsaved.unwrap_or_default()
}

/// How often the rooms of a level were handed to the game.
pub(crate) fn saves(dimension: &str) -> Option<u32> {
    with_level(dimension, |level| level.heat.saves)
}

/// Hands the rooms of the level in place to the game; whether it took them.
pub(crate) fn save(host: &mut dyn ServerHost, level: LevelRef, dimension: &str) -> bool {
    let Some(now) = state::now(host) else {
        return false;
    };
    let surveyor = Surveyor {
        level,
        dimension,
        now,
    };
    surveyor.note_moved(host);
    let data = with_level(dimension, |level| {
        level.heat.saves = level.heat.saves.wrapping_add(1);
        let known = level.heat.rooms.as_mut().filter(|known| known.is_ours)?;
        let rooms = known.rooms.save(now);
        if rooms.is_empty() && !known.is_saved {
            return None;
        }
        let is_saved = !rooms.is_empty() || known.unread.is_some();
        Some((to_nbt(&rooms, known.unread.as_ref()), is_saved))
    });
    let Some((data, is_saved)) = data.flatten() else {
        return true;
    };
    match ROOMS.write(host, level, Holder::Level, data) {
        Ok(()) => {
            with_level(dimension, |level| {
                if let Some(known) = &mut level.heat.rooms {
                    known.is_saved = is_saved;
                }
            });
            true
        }
        Err(e) => {
            ROOMS.log(&e, &format!("the rooms of {dimension} are not saved"));
            false
        }
    }
}

fn to_nbt(rooms: &[SavedRoom], unread: Option<&Compound>) -> Compound {
    let float = |number: f32| Tag::Float(number.to_bits());
    let fed = |fed: &Fed| {
        let Supply { heat, fuel, limit } = fed.supply;
        let mut data = Compound::new();
        put(&mut data, "p", Tag::IntArray(fed.p.to_vec()));
        put(&mut data, "heat", float(heat));
        put(&mut data, "gone", Tag::Long(fed.gone));
        // What is not there is without end.
        if fuel.is_finite() {
            put(&mut data, "fuel", Tag::Double(fuel.to_bits()));
        }
        if let Some(limit) = limit {
            put(&mut data, "limit", float(limit));
        }
        if let Some(since) = fed.since {
            put(&mut data, "since", Tag::Long(since));
        }
        Tag::Compound(data)
    };
    let room = |room: &SavedRoom| {
        let past = &room.past;
        let temps = past.iter().map(|piece| piece.temp.to_bits() as i32);
        let past = past.iter().map(|piece| piece.from);
        Tag::compound([
            ("past_from", Tag::LongArray(past.collect())),
            ("past_temp", Tag::IntArray(temps.collect())),
            ("tick", Tag::Long(room.tick)),
            ("temp", float(room.temp)),
            ("cells", Tag::Int(room.cells as i32)),
            ("loss", float(room.loss)),
            ("depth_k", float(room.depth_k)),
            ("heat", float(room.heat)),
            ("center", Tag::IntArray(room.center.to_vec())),
            ("sources", Tag::IntArray(room.sources.concat())),
            ("fed", Tag::List(room.fed.iter().map(fed).collect())),
        ])
    };
    let mut data = Compound::new();
    put(&mut data, "v", Tag::Int(VERSION));
    let rooms = rooms.iter().map(room).collect();
    put(&mut data, "rooms", Tag::List(rooms));
    if let Some(unread) = unread {
        put(&mut data, UNREAD, Tag::Compound(unread.clone()));
    }
    data
}

/// `None` for another version and for data that is not whole.
fn from_nbt(data: &Compound) -> Option<Vec<SavedRoom>> {
    if get(data, "v") != Some(&Tag::Int(VERSION)) {
        return None;
    }
    let rooms = state::list(data, "rooms")?.iter();
    let ints = |room: &Tag, key: &str| match room.get(key)? {
        Tag::IntArray(numbers) => Some(numbers.clone()),
        _ => None,
    };
    // `None` for a number that is there and damaged.
    fn maybe<T>(fed: &Tag, key: &str, read: impl Fn(&Tag, &str) -> Option<T>) -> Option<Option<T>> {
        match fed.get(key) {
            None => Some(None),
            Some(_) => read(fed, key).map(Some),
        }
    }
    let fed = |fed: &Tag| {
        let supply = Supply {
            heat: state::float(fed, "heat")?,
            fuel: maybe(fed, "fuel", state::double)?.unwrap_or(f64::INFINITY),
            limit: maybe(fed, "limit", state::float)?,
        };
        Some(Fed {
            p: ints(fed, "p")?.try_into().ok()?,
            supply,
            since: maybe(fed, "since", state::long)?,
            gone: state::long(fed, "gone")?,
        })
    };
    let room = |room: &Tag| {
        let sources = ints(room, "sources")?;
        let (sources, []) = sources.as_chunks::<3>() else {
            return None;
        };
        let Tag::Int(cells) = room.get("cells")? else {
            return None;
        };
        Some(SavedRoom {
            tick: state::long(room, "tick")?,
            temp: state::float(room, "temp")?,
            cells: u32::try_from(*cells).ok()?,
            loss: state::float(room, "loss")?,
            depth_k: state::float(room, "depth_k")?,
            heat: state::float(room, "heat")?,
            center: ints(room, "center")?.try_into().ok()?,
            sources: sources.to_vec(),
            fed: match room.get("fed") {
                Some(Tag::List(list)) => list.iter().map(fed).collect::<Option<_>>()?,
                // Saved by the first version of the mod.
                None => Vec::new(),
                Some(_) => return None,
            },
            past: match (room.get("past_from"), room.get("past_temp")) {
                (Some(Tag::LongArray(from)), Some(Tag::IntArray(temps))) => {
                    let pieces = from.iter().zip(temps);
                    let pieces = pieces.map(|(&from, &temp)| Piece {
                        from,
                        temp: f32::from_bits(temp as u32),
                    });
                    pieces.filter(|piece| piece.temp.is_finite()).collect()
                }
                (None, None) => Vec::new(),
                _ => return None,
            },
        })
    };
    rooms.map(room).collect()
}

/// What a place is, for the one who stands there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Where {
    Room {
        cells: u32,
        openings: u32,
    },
    /// Near a heat source in a volume that is too big for a room.
    Unclosed,
    Underground,
    Outdoors,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    pub temperature: f32,
    pub place: Where,
}

/// The temperature at a point now. `None` if its chunk is not loaded.
pub fn reading(host: &dyn ServerHost, level: LevelRef, p: Pos) -> Option<Reading> {
    let around = around(host, level, p)?;
    let (temperature, place) = match around.warmth {
        Warmth::Room(room) => {
            let Room {
                cells, openings, ..
            } = room;
            (room.temp, Where::Room { cells, openings })
        }
        warmth => {
            let (more, unclosed) = match warmth {
                Warmth::Boost(more) => (more, false),
                Warmth::Unclosed(more) => (more, true),
                _ => (0.0, false),
            };
            let place = match unclosed {
                true => Where::Unclosed,
                false if around.depth_k > DEEP => Where::Underground,
                false => Where::Outdoors,
            };
            (around.outdoors + more, place)
        }
    };
    Some(Reading { temperature, place })
}

/// What warms a place, see `Heated`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Warmth {
    Room(Room),
    Boost(f32),
    Unclosed(f32),
    None,
}

pub(crate) struct Around {
    pub warmth: Warmth,
    pub depth_k: f32,
    /// The temperature without any source.
    pub outdoors: f32,
}

pub(crate) fn around(host: &dyn ServerHost, level: LevelRef, p: Pos) -> Option<Around> {
    let (place, outdoors) = ground::with_land(host, level, |land| {
        let place = land.place_of(p)?;
        Some((place, land.outdoor(&place)))
    })??;
    let dimension = level.dimension().id(host)?;
    let warmth = with_level(dimension, |level| level.heat.warmth(p));
    Some(Around {
        warmth: warmth.flatten().unwrap_or(Warmth::None),
        depth_k: place.depth_k,
        outdoors,
    })
}

/// The temperature that the walls of a room feel.
pub(crate) fn outside_of(host: &dyn ServerHost, level: LevelRef, room: &Room) -> Option<f32> {
    ground::with_land(host, level, |land| land.outside(room.center, room.depth_k))
}

#[cfg(test)]
pub(crate) mod tests;
