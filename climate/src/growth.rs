//! How plants grow by the temperature: what the game asks about each of them.
//!
//! The game asks in the middle of a tick, when nothing can be asked of the host. So where a plant
//! stands is found out in the climate's own time after the tick; until then the plant waits.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::rc::Rc;

use climate_rules::almanac::DAY;
use climate_rules::ambient::{Moment, Place, Realm};
use climate_rules::calendar::Season;
use climate_rules::crops::{Course, Crop, GRACE, Outcome, Piece};
use climate_rules::rooms::Past;
use climate_rules::search::Pos;
use climate_rules::tables::CropRow;

use mod_api::{BlockMetadata, BlockState, HostBlockStates, LevelRef, ServerHost};

use crate::data;
use crate::ground;
use crate::heat::{self, Warmth};
use crate::seeds::{Here, Need, Needs};
use crate::state::{self, Climate};
use crate::withered;

/// Ticks between two looks at a plant.
const LOOK_IN_ROOM: i64 = 1200;
const LOOK_OUTDOORS: i64 = 6000;
/// Ticks until a plant that waits is asked about again.
const AGAIN: i64 = 20;
/// Ticks for which a plant waits for its room of the save to be found.
const PATIENCE: i64 = 1200;
/// Ticks after which it is found out anew where a plant stands: the ground may have changed.
const STALE: i64 = 24_000;
/// A plant that was looked at within this time was all the while where it was then.
const JUST_NOW: i64 = 2 * LOOK_IN_ROOM;
/// Ticks for which the past of a room that is not all there may be used.
const FRESH: i64 = 10 * AGAIN;
/// Weather worked out for plants, kept for the next ones.
const MOST_COURSES: usize = 64;

/// What is asked about a plant.
#[derive(Clone, Copy, Debug)]
pub struct Ask<'a> {
    pub dimension: &'a str,
    pub pos: Pos,
    pub block: &'a str,
    /// What was before is accounted for.
    pub from: i64,
    pub now: i64,
    /// Ticks at full speed to the next stage; `None` for a plant that is ripe.
    pub left: Option<i64>,
    /// `harm` and `note` of the last answer, 0 for a new plant.
    pub harm: i64,
    pub note: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Still {
        left: Option<i64>,
        harm: i64,
        note: i32,
        /// When to ask again.
        look: i64,
    },
    /// The stage was over at `at`.
    Grown { at: i64, harm: i64, note: i32 },
    /// Not known yet. Nothing is accounted for.
    Wait { until: i64 },
    /// The block state that takes its place, as in commands, and an item that falls out.
    Dead { state: String, drop: Option<String> },
}

/// The needs of all plants, by block.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct CropTable {
    rows: Vec<CropRow>,
    /// The row of a block and the item it is planted from.
    blocks: HashMap<String, (usize, Option<String>)>,
    /// The row of an item that something is planted from.
    seeds: BTreeMap<String, usize>,
}

impl CropTable {
    /// A later row has the last word on a block.
    pub fn new(rows: impl IntoIterator<Item = CropRow>) -> Self {
        let mut table = CropTable::default();
        for (i, row) in rows.into_iter().enumerate() {
            for (block, seed) in &row.plants {
                table.blocks.insert(block.clone(), (i, seed.clone()));
            }
            table.rows.push(row);
        }
        // One item for blocks with different needs: always the same block decides.
        let blocks: BTreeMap<_, _> = table.blocks.iter().collect();
        let seeds = blocks.into_values().rev();
        let seeds = seeds.filter_map(|(row, seed)| Some((seed.clone()?, *row)));
        table.seeds = seeds.collect();
        table
    }

    pub fn is_seed(&self, item: &str) -> bool {
        self.seeds.contains_key(item)
    }

    /// For the clients. Without what is deadly if plants do not die.
    pub fn needs(&self, dies: bool) -> Needs {
        let mut seeds: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        for (seed, row) in &self.seeds {
            seeds.entry(*row).or_default().push(seed.clone());
        }
        let rows = seeds.into_iter().map(|(row, seeds)| {
            let mut crop = self.rows[row].crop;
            if !dies {
                (crop.kill_low, crop.kill_high) = (None, None);
            }
            Need::new(seeds, &crop)
        });
        Needs {
            rows: rows.collect(),
        }
    }

    pub fn crop(&self, block: &str) -> Option<&Crop> {
        let (row, _) = self.blocks.get(block)?;
        Some(&self.rows[*row].crop)
    }

    /// Whether the game grows this block by chance instead of by a clock.
    fn is_random(&self, block: &str) -> bool {
        let row = self.blocks.get(block);
        row.is_some_and(|(row, _)| self.rows[*row].is_random)
    }

    fn seed(&self, block: &str) -> Option<&str> {
        self.blocks.get(block)?.1.as_deref()
    }
}

/// What a plant went through before the last look, in the number that the game keeps with it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Note {
    New,
    /// The temperature of its room.
    Room(f32),
    /// °C of the heat sources nearby.
    Outdoors(f32),
}

impl Note {
    fn read(note: i32) -> Self {
        let value = (note >> 2) as f32 / 10.0;
        match note & 3 {
            1 => Note::Outdoors(value),
            3 => Note::Room(value),
            _ => Note::New,
        }
    }

    fn write(self) -> i32 {
        let tenths = |value: f32| (value * 10.0).round() as i32;
        match self {
            Note::New => 0,
            Note::Outdoors(boost) => tenths(boost) << 2 | 1,
            Note::Room(temp) => tenths(temp) << 2 | 3,
        }
    }

    /// As it will be read.
    fn rounded(self) -> Self {
        Self::read(self.write())
    }
}

/// Where the plants of a level stand.
#[derive(Default)]
pub(crate) struct Plants {
    chunks: HashMap<[i32; 2], PlantsOfChunk>,
    /// Plants to find out about.
    queue: VecDeque<Pos>,
}

struct PlantsOfChunk {
    /// The first question about one of them, soon after the chunk was loaded.
    since: i64,
    spots: HashMap<Pos, Spot>,
}

#[derive(Default)]
struct Spot {
    /// And when that was found out.
    place: Option<(Place, i64)>,
    /// What a room was like that is not all there, and when that was worked out.
    past: Option<(i64, Vec<Piece>)>,
    is_queued: bool,
    wants_past: bool,
    /// The last harm of the plant, and when that was.
    harm: Option<(i64, i64)>,
}

fn chunk_of([x, _, z]: Pos) -> [i32; 2] {
    [x >> 4, z >> 4]
}

impl Plants {
    fn spot(&mut self, now: i64, p: Pos) -> (&mut Spot, i64) {
        let new = || PlantsOfChunk {
            since: now,
            spots: HashMap::new(),
        };
        let chunk = self.chunks.entry(chunk_of(p)).or_insert_with(new);
        (chunk.spots.entry(p).or_default(), chunk.since)
    }

    /// The place of a plant if it is known. Puts it in the queue if it is not, or was found out
    /// long ago.
    fn place(&mut self, now: i64, p: Pos) -> Option<Place> {
        let (spot, _) = self.spot(now, p);
        let known = spot.place;
        if known.is_none_or(|(_, at)| now - at > STALE) {
            self.want(now, p, false);
        }
        known.map(|(place, _)| place)
    }

    fn want(&mut self, now: i64, p: Pos, past: bool) {
        let (spot, _) = self.spot(now, p);
        spot.wants_past |= past;
        if !std::mem::replace(&mut spot.is_queued, true) {
            self.queue.push_back(p);
        }
    }

    pub fn is_waiting(&self) -> bool {
        !self.queue.is_empty()
    }

    pub fn waiting(&self) -> usize {
        self.queue.len()
    }

    /// The next plant to find out about, and whether the past of its room is wanted.
    pub fn next(&mut self) -> Option<(Pos, bool)> {
        while let Some(p) = self.queue.pop_front() {
            let chunk = self.chunks.get_mut(&chunk_of(p));
            let Some(spot) = chunk.and_then(|chunk| chunk.spots.get_mut(&p)) else {
                continue;
            };
            // Its chunk may have been away meanwhile.
            if std::mem::take(&mut spot.is_queued) {
                return Some((p, std::mem::take(&mut spot.wants_past)));
            }
        }
        None
    }

    pub fn found(&mut self, now: i64, p: Pos, place: Place, past: Option<Vec<Piece>>) {
        let (spot, _) = self.spot(now, p);
        spot.place = Some((place, now));
        if let Some(past) = past {
            spot.past = Some((now, past));
        }
    }

    pub fn chunk_unloaded(&mut self, chunk: [i32; 2]) {
        self.chunks.remove(&chunk);
    }

    /// The climate of every place may be another one now.
    pub fn forget(&mut self) {
        for spot in self.chunks.values_mut().flat_map(|c| c.spots.values_mut()) {
            spot.place = None;
        }
    }
}

/// The weather that a kind of plant went through in places that are all but the same.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Weather {
    crop: usize,
    is_deadly: bool,
    /// Mean, season and day of the profile, height, share of the deep ground.
    place: [i32; 5],
    /// Tenths of a degree.
    boost: i32,
    /// In days, `to` not included.
    from: i64,
    to: i64,
}

/// See `Weather`. Worked out from the journal and the tables, so it goes when they change.
#[derive(Default)]
pub(crate) struct Courses {
    outdoors: HashMap<Weather, Rc<Course>>,
    /// By dimension.
    rooms: HashMap<String, HashMap<History, Rc<Course>>>,
}

/// What a kind of plant went through in a room. The stamp is of `Past::Room`.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct History {
    crop: usize,
    is_deadly: bool,
    stamp: (u32, u32),
}

impl Courses {
    pub fn clear(&mut self) {
        self.outdoors.clear();
        self.rooms.clear();
    }

    #[cfg(test)]
    fn histories(&self) -> usize {
        self.rooms.values().map(HashMap::len).sum()
    }

    fn in_room(
        &mut self,
        dimension: &str,
        history: History,
        new: impl FnOnce() -> Course,
    ) -> Rc<Course> {
        if !self.rooms.contains_key(dimension) {
            self.rooms.insert(dimension.to_owned(), HashMap::new());
        }
        let Some(rooms) = self.rooms.get_mut(dimension) else {
            return Rc::new(new());
        };
        if rooms.len() >= MOST_COURSES && !rooms.contains_key(&history) {
            rooms.clear();
        }
        rooms
            .entry(history)
            .or_insert_with(|| Rc::new(new()))
            .clone()
    }

    fn get(&mut self, weather: Weather, new: impl FnOnce() -> Course) -> Rc<Course> {
        if let Some(course) = self.outdoors.get(&weather) {
            return course.clone();
        }
        if self.outdoors.len() >= MOST_COURSES {
            self.outdoors.clear();
        }
        self.outdoors
            .entry(weather)
            .or_insert(Rc::new(new()))
            .clone()
    }
}

/// `place` as it stands for all places like it, and the numbers of that.
fn like(place: Place) -> (Place, [i32; 5]) {
    const STEPS: [f32; 5] = [4.0, 4.0, 4.0, 0.25, 64.0];
    let profile = place.profile;
    let exact = [
        profile.mean,
        profile.season,
        profile.day,
        place.y,
        place.depth_k,
    ];
    let numbers: [i32; 5] = std::array::from_fn(|i| (exact[i] * STEPS[i]).round() as i32);
    let [mean, season, day, y, depth_k] = std::array::from_fn(|i| numbers[i] as f32 / STEPS[i]);
    let mut like = place;
    like.profile.mean = mean;
    like.profile.season = season;
    like.profile.day = day;
    like.y = y;
    like.depth_k = depth_k;
    (like, numbers)
}

impl Climate {
    /// The temperature of a place outdoors, day by day.
    pub(crate) fn weather(&mut self, place: &Place, boost: f32, from: i64, to: i64) -> Vec<Piece> {
        if let Realm::Constant(temp) = place.realm {
            let temp = temp + boost;
            return vec![Piece { from, temp }];
        }
        let constants = self.tables.constants;
        let temp = |moment: &Moment| moment.outdoor(&constants, place) + boost;
        self.almanac.pieces(&self.journal, from, to, temp)
    }

    fn grow(&mut self, ask: &Ask) -> Answer {
        let settings = data::settings().values;
        let tables = self.tables.clone();
        let row = tables.crops.blocks.get(ask.block);
        let Some(&(row, _)) = row.filter(|_| settings.crop_growth) else {
            return undisturbed(ask);
        };
        let mut crop = tables.crops.rows[row].crop;
        if !settings.crops_die {
            (crop.kill_low, crop.kill_high) = (None, None);
        }
        let &Ask {
            pos: p, from, now, ..
        } = ask;
        let wait = Answer::Wait { until: now + AGAIN };

        // Where it is.
        let Some(level) = self.levels.get_mut(ask.dimension) else {
            return wait;
        };
        let place = level.plants.place(now, p);
        let (Some(place), Some((past, boost))) = (place, level.heat.past(p)) else {
            return wait;
        };
        let note = Note::read(ask.note);
        let (spot, since) = level.plants.spot(now, p);
        let is_missing = match past {
            Past::Away => true,
            Past::Unknown if note == Note::New && now >= since + PATIENCE => false,
            Past::Unknown => !matches!(note, Note::Outdoors(_)),
            _ => false,
        };
        if is_missing && past == Past::Unknown && now < since + PATIENCE {
            return wait;
        }
        // The same for every plant of the room that is not older than what the room remembers.
        let shared = match past {
            Past::Room { pieces, stamp } if pieces.first().is_some_and(|p| p.from <= from) => {
                let history = History {
                    crop: row,
                    is_deadly: settings.crops_die,
                    stamp,
                };
                let new = || Course::new(&crop, pieces, i64::MAX);
                let course = self.courses.in_room(ask.dimension, history, new);
                pieces.last().map(|last| (course, last.temp))
            }
            _ => None,
        };
        let room: Option<Vec<Piece>> = match past {
            _ if shared.is_some() => None,
            Past::Room { pieces, .. } => Some(pieces.to_vec()),
            _ if is_missing => match &spot.past {
                Some((at, pieces)) if now - at <= FRESH => Some(pieces.clone()),
                _ => {
                    level.plants.want(now, p, true);
                    return wait;
                }
            },
            _ => None,
        };
        let room = room.filter(|pieces| !pieces.is_empty());

        // What it went through, and will if nothing changes.
        let is_in_room = room.is_some() || shared.is_some();
        let end = now
            + if is_in_room || past == Past::Unknown {
                LOOK_IN_ROOM
            } else {
                LOOK_OUTDOORS
            };
        let mut here = Note::Outdoors(boost).rounded();
        let mut pieces = Vec::new();
        let turn = match &room {
            Some(room) => room[0].from.max(from),
            None => now,
        };
        let was = match note {
            Note::Room(temp) if now - from <= JUST_NOW => Some(temp),
            _ => None,
        };
        let boost_of = |note| match note {
            Note::Outdoors(boost) => boost,
            _ => 0.0,
        };
        let course = if let Some((course, temp)) = shared {
            here = Note::Room(temp);
            course
        } else if room.is_none() && was.is_none() && (from == now || note == here) {
            self.course(row, &crop, &place, boost_of(here), from, end)
        } else {
            if turn > from {
                match was {
                    Some(temp) => pieces.push(Piece { from, temp }),
                    None => pieces.extend(self.weather(&place, boost_of(note), from, turn)),
                }
            }
            match &room {
                Some(room) => {
                    pieces.extend_from_slice(room);
                    here = Note::Room(room[room.len() - 1].temp);
                }
                None => pieces.extend(self.weather(&place, boost_of(here), now, end)),
            }
            Rc::new(Course::new(&crop, &pieces, end))
        };

        let answer = match course.run_to(now, from, ask.left, ask.harm) {
            Outcome::Dead { .. } => death(ask.block, tables.crops.seed(ask.block)),
            // The rest of the time is still to be accounted for, so what was noted holds.
            Outcome::Grown { at, harm } => Answer::Grown {
                at,
                harm,
                note: ask.note,
            },
            Outcome::Still { left, harm } => Answer::Still {
                left,
                harm,
                note: here.write(),
                look: match course.run_to(end, now, left, harm) {
                    Outcome::Dead { at } | Outcome::Grown { at, .. } => at.max(now + 1),
                    Outcome::Still { .. } => end,
                },
            },
        };
        if let Answer::Still { harm, .. } = answer
            && let Some(level) = self.levels.get_mut(ask.dimension)
        {
            let (spot, _) = level.plants.spot(now, p);
            (spot.harm, spot.past) = (Some((harm, now)), None);
        }
        answer
    }

    fn course(
        &mut self,
        row: usize,
        crop: &Crop,
        place: &Place,
        boost: f32,
        from: i64,
        end: i64,
    ) -> Rc<Course> {
        if let Realm::Constant(_) = place.realm {
            return Rc::new(Course::new(
                crop,
                &self.weather(place, boost, from, end),
                end,
            ));
        }
        let (place, numbers) = like(*place);
        let weather = Weather {
            crop: row,
            is_deadly: crop.kill_low.is_some() || crop.kill_high.is_some(),
            place: numbers,
            boost: (boost * 10.0).round() as i32,
            from: from.div_euclid(DAY),
            to: end.div_euclid(DAY) + 1,
        };
        let mut courses = std::mem::take(&mut self.courses);
        let course = courses.get(weather, || {
            let [from, to] = [weather.from, weather.to].map(|day| day * DAY);
            Course::new(crop, &self.weather(&place, boost, from, to), to)
        });
        self.courses = courses;
        course
    }
}

/// How it grows without the climate.
fn undisturbed(ask: &Ask) -> Answer {
    let (harm, note) = (0, 0);
    let Some(left) = ask.left else {
        return Answer::Still {
            left: None,
            harm,
            note,
            look: ask.now + LOOK_OUTDOORS,
        };
    };
    let at = ask.from + left;
    if at <= ask.now {
        return Answer::Grown { at, harm, note };
    }
    Answer::Still {
        left: Some(at - ask.now),
        harm,
        note,
        look: at,
    }
}

fn death(block: &str, seed: Option<&str>) -> Answer {
    let (state, drop) = withered::remains(block, seed);
    Answer::Dead { state, drop }
}

/// What a plant went through since `from`. Must be asked on the server thread.
pub fn answer(ask: Ask) -> Answer {
    state::with(|climate| climate.grow(&ask)).unwrap_or_else(|| undisturbed(&ask))
}

/// How fast a plant would grow there now, from 0 to 1. `None` if the climate has no say in it, or
/// does not know the place yet.
pub fn speed_now(dimension: &str, p: Pos, block: &str) -> Option<f32> {
    if !data::settings().values.crop_growth {
        return None;
    }
    let crop = state::with(|climate| climate.tables.crops.crop(block).copied()).flatten()?;
    Some(crop.speed(temperature_for_plants(dimension, p)?))
}

/// The temperature that plants go by: that of the room, else the mean of the day and what the heat
/// sources nearby add. `None` if the place is not known yet.
pub fn temperature_for_plants(dimension: &str, p: Pos) -> Option<f32> {
    state::with(|climate| {
        let now = climate.now;
        let level = climate.levels.get_mut(dimension)?;
        let boost = match level.heat.warmth(p)? {
            Warmth::Room(room) => return Some(room.temp),
            Warmth::Boost(more) | Warmth::Unclosed(more) => more,
            Warmth::None => 0.0,
        };
        let place = level.plants.place(now, p)?;
        Some(climate.weather(&place, boost, now, now + 1).first()?.temp)
    })
    .flatten()
}

/// Whether bone meal does nothing to the plant because of the cold or the heat. An unknown place
/// does not stop it.
pub(crate) fn stops_bone_meal(dimension: &str, p: Pos, block: &str) -> bool {
    speed_now(dimension, p, block) == Some(0.0)
}

/// Whether a wild plant, which the game grows by chance and not by a clock, misses this chance.
/// `roll` is any number from 0 up to 1.
pub(crate) fn misses_its_chance(dimension: &str, p: Pos, block: &str, roll: f32) -> bool {
    let is_random = state::with(|climate| climate.tables.crops.is_random(block));
    is_random == Some(true) && speed_now(dimension, p, block).is_some_and(|speed| roll >= speed)
}

/// What the climate does to a plant, for the one who asks.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PlantReport {
    pub is_in_room: bool,
    pub temperature: f32,
    pub speed: f32,
    /// Ticks until it dies if it stays like this.
    pub dies_in: Option<i64>,
}

/// `None` if the plant is not in the tables or its chunk is not loaded.
pub(crate) fn report(
    host: &dyn ServerHost,
    level: LevelRef,
    p: Pos,
    block: &str,
) -> Option<PlantReport> {
    let mut crop = *data::tables().crops.crop(block)?;
    if !data::settings().values.crops_die {
        (crop.kill_low, crop.kill_high) = (None, None);
    }
    let place = ground::with_land(host, level, |land| land.place_of(p))??;
    let (is_in_room, temperature) = temperature_at(host, level, p, &place)?;
    let dies_in = crop.is_deadly(temperature).then(|| {
        let harm = || {
            let now = state::now(host)?;
            let dimension = level.dimension().id(host)?;
            ground::with_level(dimension, |level| {
                let chunk = level.plants.chunks.get(&chunk_of(p))?;
                let (harm, at) = chunk.spots.get(&p)?.harm?;
                Some(harm + now - at)
            })?
        };
        (GRACE - harm().unwrap_or(0)).max(0)
    });
    Some(PlantReport {
        is_in_room,
        temperature,
        speed: crop.speed(temperature),
        dies_in,
    })
}

/// Whether this is in a room, and the temperature that plants go by.
fn temperature_at(
    host: &dyn ServerHost,
    level: LevelRef,
    p: Pos,
    place: &Place,
) -> Option<(bool, f32)> {
    let more = match heat::around(host, level, p)?.warmth {
        Warmth::Room(room) => return Some((true, room.temp)),
        Warmth::Boost(more) | Warmth::Unclosed(more) => more,
        Warmth::None => 0.0,
    };
    let now = state::now(host)?;
    let mean = |climate: &mut Climate| climate.weather(place, more, now, now + 1);
    Some((false, state::with(mean)?.first()?.temp))
}

/// What seeds tell of this place. `None` if its chunk is not loaded.
pub(crate) fn here(host: &dyn ServerHost, level: LevelRef, p: Pos) -> Option<Here> {
    let place = ground::with_land(host, level, |land| land.place_of(p))??;
    let (_, temp) = temperature_at(host, level, p, &place)?;
    let constants = data::tables().constants;
    let outdoors = |season| Moment::of_season(season).outdoor(&constants, &place);
    Some(Here {
        temp,
        by_season: Season::ALL.map(outdoors),
    })
}

/// The id of the block of a state.
pub(crate) fn id_of(host: &dyn ServerHost, state: BlockState) -> Option<String> {
    let states = HostBlockStates::block_states(host);
    states.name(state.block()).ok().map(str::to_owned)
}

#[cfg(test)]
mod tests;
