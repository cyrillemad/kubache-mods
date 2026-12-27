//! Ground level and climate of a place, and the temperature outdoors.

use std::collections::{HashMap, HashSet, VecDeque};

use climate_rules::ambient::{Moment, Place, Profile, Realm};
use climate_rules::crops::Piece;
use climate_rules::rooms::Outside;
use climate_rules::search::{Blocks, Pos};
use mod_api::{ChunkSnapshot, Compound, Heightmap, Holder, LevelRef, ServerHost, Tag};

use crate::cells::View;
use crate::cover::Covers;
use crate::data::{self, CellTable};
use crate::fires::Fires;
use crate::growth::Plants;
use crate::heat::Heat;
use crate::heater::list::Heaters;
use crate::saved::{Saved, get, put};
use crate::sensor::list::Sensors;
use crate::state;
use crate::survey;

/// Ground level of a chunk's cells of 4x4 columns, x first: the height above the ground, like a
/// heightmap's.
pub(crate) type Heights = [i32; 16];

/// Of the chunk's saved data.
const VERSION: i32 = 1;

/// What is kept in a chunk: `v`, `ground`, and the lists of `survey`.
pub(crate) static CHUNK: Saved = Saved::new("kubache_climate:chunk");

/// The north-west corner of a chunk, and the chunk that it is looked at from.
type Corner = [[i32; 2]; 2];

/// What the climate keeps of one level while it is open.
#[derive(Default)]
pub struct LevelClimate {
    chunks: HashMap<[i32; 2], LoadedChunk>,
    /// Chunks to measure. An entry counts only while its chunk `waits`.
    queue: VecDeque<[i32; 2]>,
    /// Profiles of the north-west corners of chunks. Only corners of loaded chunks are kept.
    corners: HashMap<[i32; 2], Profile>,
    /// Profiles of corners that depend on chunks that are not loaded, by the chunk they are for,
    /// and the `epoch` they are of. The next one may say something else.
    provisional: HashMap<Corner, (Profile, u32)>,
    /// Counts the chunks that load and unload.
    epoch: u32,
    /// Corners that rooms have asked for.
    wanted: VecDeque<Corner>,
    is_wanted: HashSet<Corner>,
    pub(crate) heat: Heat,
    pub(crate) plants: Plants,
    pub(crate) heaters: Heaters,
    pub(crate) sensors: Sensors,
    pub(crate) fires: Fires,
    pub(crate) covers: Covers,
}

#[derive(Default)]
struct LoadedChunk {
    /// `None` until the ground is measured.
    ground: Option<Heights>,
    waits: bool,
}

impl LevelClimate {
    /// Whether a chunk waits to be measured.
    pub(crate) fn is_waiting(&mut self) -> bool {
        while let Some(chunk) = self.queue.front() {
            if self.chunks.get(chunk).is_some_and(|c| c.waits) {
                return true;
            }
            self.queue.pop_front();
        }
        false
    }

    fn enqueue(&mut self, chunk: [i32; 2]) {
        let loaded = self.chunks.entry(chunk).or_default();
        if !loaded.waits {
            loaded.waits = true;
            self.queue.push_back(chunk);
        }
    }

    /// Takes the next chunk to measure out of the queue.
    fn next(&mut self) -> Option<[i32; 2]> {
        while let Some(chunk) = self.queue.pop_front() {
            if let Some(loaded) = self.chunks.get_mut(&chunk).filter(|loaded| loaded.waits) {
                loaded.waits = false;
                return Some(chunk);
            }
        }
        None
    }

    fn measured(&mut self, chunk: [i32; 2], heights: Heights) {
        let (ground, waits) = (Some(heights), false);
        self.chunks.insert(chunk, LoadedChunk { ground, waits });
    }

    pub(crate) fn is_loaded(&self, chunk: [i32; 2]) -> bool {
        self.chunks.contains_key(&chunk)
    }

    pub(crate) fn load(&self) -> crate::probe::Load {
        let mut load = self.heat.load();
        load.queue += self.queue.len() + self.plants.waiting();
        load
    }

    /// Whether rooms wait for the climate of a corner.
    pub(crate) fn wants_corner(&self) -> bool {
        !self.wanted.is_empty()
    }

    fn want(&mut self, corner: Corner) {
        if self.is_wanted.insert(corner) {
            self.wanted.push_back(corner);
        }
    }

    /// The next corner that is really missing.
    fn next_corner(&mut self) -> Option<Corner> {
        while let Some(wanted) = self.wanted.pop_front() {
            self.is_wanted.remove(&wanted);
            let is_fresh = self.corner(wanted).is_some_and(|(_, is_fresh)| is_fresh);
            if !is_fresh && self.chunks.contains_key(&wanted[1]) {
                return Some(wanted);
            }
        }
        None
    }

    /// The profile of a corner and whether it still holds.
    fn corner(&self, corner: Corner) -> Option<(Profile, bool)> {
        if let Some(profile) = self.corners.get(&corner[0]) {
            return Some((*profile, true));
        }
        let (profile, epoch) = self.provisional.get(&corner)?;
        Some((*profile, *epoch == self.epoch))
    }

    fn forget_profiles(&mut self) {
        self.corners.clear();
        self.provisional.clear();
    }

    fn unloaded(&mut self, chunk: [i32; 2]) {
        self.chunks.remove(&chunk);
        self.epoch = self.epoch.wrapping_add(1);
        for corner in neighbours(chunk, 1) {
            self.provisional.remove(&[corner, chunk]);
            if !self.is_corner_of_loaded(corner) {
                self.corners.remove(&corner);
            }
        }
    }

    fn keep_corner(&mut self, corner: [i32; 2], profile: Profile) {
        if self.is_corner_of_loaded(corner) {
            self.corners.insert(corner, profile);
        }
    }

    fn is_corner_of_loaded(&self, corner: [i32; 2]) -> bool {
        neighbours(corner, -1).any(|chunk| self.chunks.contains_key(&chunk))
    }

    /// The mixed profile of the corners around a point, as far as they are known; the others are
    /// wanted now. `None` if its chunk is not loaded.
    pub(crate) fn known_profile(&mut self, p: Pos) -> Option<Profile> {
        if !self.is_loaded([p[0] >> 4, p[2] >> 4]) {
            return None;
        }
        let corners = corners_of(p).map(|corner| {
            let known = self.corner(corner);
            if !known.is_some_and(|(_, is_fresh)| is_fresh) {
                self.want(corner);
            }
            known.map(|(profile, _)| profile)
        });
        blend_at(p, corners)
    }

    fn height(&self, x: i32, z: i32) -> Option<i32> {
        let heights = self.chunks.get(&[x >> 4, z >> 4])?.ground.as_ref()?;
        Some(heights[cell_index(x, z)])
    }
}

/// `at` and the three next to it in direction `step` of both axes.
fn neighbours([x, z]: [i32; 2], step: i32) -> impl Iterator<Item = [i32; 2]> {
    [[0, 0], [step, 0], [0, step], [step, step]]
        .into_iter()
        .map(move |[dx, dz]| [x + dx, z + dz])
}

pub(crate) fn cell_index(x: i32, z: i32) -> usize {
    ((x & 15) >> 2 | (z & 15) & !3) as usize
}

/// A chunk came into the world: what is known of it is read from the save, the rest is put in the
/// queues.
pub(crate) fn chunk_loaded(host: &mut dyn ServerHost, dimension: &str, chunk: [i32; 2]) {
    let Some(level) = host.level(dimension) else {
        return;
    };
    let data = chunk_data(host, level, chunk);
    let heights = data.as_ref().and_then(heights_of);
    let tables = data::tables();
    let sources = data
        .as_ref()
        .and_then(|data| survey::sources_of(data, &tables.cells));
    state::with(|climate| {
        let level = level_of(climate, dimension);
        level.epoch = level.epoch.wrapping_add(1);
        match heights {
            Some(heights) => level.measured(chunk, heights),
            None => level.enqueue(chunk),
        }
        level.heat.chunk_loaded(chunk, sources);
        if let Realm::Seasonal = tables.realms.realm(dimension) {
            level.covers.chunk_loaded(chunk);
        }
    });
}

pub(crate) fn chunk_unloaded(dimension: &str, chunk: [i32; 2]) {
    state::with(|climate| {
        if let Some(level) = climate.levels.get_mut(dimension) {
            level.unloaded(chunk);
            level.plants.chunk_unloaded(chunk);
            level.heat.chunk_unloaded(chunk);
            level.heaters.chunk_unloaded(chunk);
            level.sensors.chunk_unloaded(chunk);
            level.covers.chunk_unloaded(chunk);
        }
    });
}

/// The measured ground of a loaded chunk.
pub(crate) fn known(dimension: &str, chunk: [i32; 2]) -> Option<Heights> {
    state::with(|climate| climate.levels.get(dimension)?.chunks.get(&chunk)?.ground).flatten()
}

pub(crate) fn level_of<'a>(
    climate: &'a mut state::Climate,
    dimension: &str,
) -> &'a mut LevelClimate {
    if !climate.levels.contains_key(dimension) {
        let level = LevelClimate::default();
        climate.levels.insert(dimension.to_owned(), level);
    }
    climate.levels.get_mut(dimension).expect("inserted above")
}

/// Runs `f` on a level that the climate knows, by the rules of `state::with`.
pub(crate) fn with_level<R>(dimension: &str, f: impl FnOnce(&mut LevelClimate) -> R) -> Option<R> {
    state::with(|climate| climate.levels.get_mut(dimension).map(f)).flatten()
}

/// Forgets the profiles, which are made from the data files. The realms are too, so a chunk that
/// needed no ground may need it now.
pub(crate) fn data_changed() {
    let tables = data::tables();
    state::with(|climate| {
        let is_retold = tables.cells != climate.tables.cells;
        climate.tables = tables;
        climate.courses.clear();
        for level in climate.levels.values_mut() {
            level.forget_profiles();
            level.plants.forget();
            // Fuels may burn otherwise now.
            level.heaters.all_changed();
            if is_retold {
                level.heat.retell();
            }
            let unmeasured = level.chunks.iter().filter(|(_, c)| c.ground.is_none());
            let unmeasured: Vec<_> = unmeasured.map(|(chunk, _)| *chunk).collect();
            for chunk in unmeasured {
                level.enqueue(chunk);
            }
        }
    });
}

/// Finds out the ground of the next chunk in the queue of the level, which must be in place: only
/// then can it be read and saved.
pub(crate) fn measure_next(host: &mut dyn ServerHost, level: LevelRef, dimension: &str) {
    let next = |climate: &mut state::Climate| level_of(climate, dimension).next();
    if let Realm::Constant(_) = data::tables().realms.realm(dimension) {
        // The depth does not matter there.
        state::with(|climate| while next(climate).is_some() {});
        return;
    }
    let Some(chunk) = state::with(next).flatten() else {
        return;
    };
    // Its data was out of reach if it was loaded while another level was in place.
    let saved = chunk_data(host, level, chunk).and_then(|data| heights_of(&data));
    if let Some(heights) = saved.or_else(|| measure(host, level, chunk)) {
        state::with(|climate| level_of(climate, dimension).measured(chunk, heights));
    }
}

/// Measures the ground of a chunk again; the lowest and the highest level found. `None` if the
/// chunk is not loaded.
pub(crate) fn rescan(
    host: &mut dyn ServerHost,
    level: LevelRef,
    chunk: [i32; 2],
) -> Option<(i32, i32)> {
    let dimension = level.dimension().id(host)?.to_owned();
    let heights = measure(host, level, chunk)?;
    state::with(|climate| {
        let level = level_of(climate, &dimension);
        level.measured(chunk, heights);
        // The biome is read at ground level.
        level.forget_profiles();
    });
    Some((*heights.iter().min()?, *heights.iter().max()?))
}

/// What the save has for a loaded chunk.
pub(crate) fn chunk_data(
    host: &mut dyn ServerHost,
    level: LevelRef,
    chunk: [i32; 2],
) -> Option<Compound> {
    CHUNK
        .read(host, level, Holder::Chunk(chunk))
        .unwrap_or_else(|e| {
            CHUNK.log(&e, &format!("the data of chunk {chunk:?} is not read"));
            None
        })
}

/// Whether the data of a chunk is in the format of this version.
pub(crate) fn is_readable(data: &Compound) -> bool {
    get(data, "v") == Some(&Tag::Int(VERSION))
}

fn heights_of(data: &Compound) -> Option<Heights> {
    match (get(data, "v")?, get(data, "ground")?) {
        (Tag::Int(VERSION), Tag::IntArray(ground)) => ground.as_slice().try_into().ok(),
        _ => None,
    }
}

/// Puts values into the data of a chunk and leaves the rest of it as it is. `None` for data of a
/// newer version of the mod, which has to stay.
fn with_values<const N: usize>(
    data: Option<Compound>,
    values: [(&str, Tag); N],
) -> Option<Compound> {
    let version = data.as_ref().and_then(|data| get(data, "v"));
    let mut data = match version {
        Some(Tag::Int(VERSION)) => data.unwrap_or_default(),
        Some(Tag::Int(newer)) if *newer > VERSION => return None,
        _ => Compound::new(),
    };
    put(&mut data, "v", Tag::Int(VERSION));
    for (key, value) in values {
        put(&mut data, key, value);
    }
    Some(data)
}

/// Saves values with a chunk of the level in place.
pub(crate) fn keep<const N: usize>(
    host: &mut dyn ServerHost,
    level: LevelRef,
    chunk: [i32; 2],
    values: [(&str, Tag); N],
) {
    let holder = Holder::Chunk(chunk);
    let saved = CHUNK.read(host, level, holder).and_then(|data| {
        with_values(data, values).map_or(Ok(()), |data| CHUNK.write(host, level, holder, data))
    });
    if let Err(e) = saved {
        CHUNK.log(&e, &format!("the climate of chunk {chunk:?} is not saved"));
    }
}

/// Measures the ground of a loaded chunk and saves it with the chunk.
fn measure(host: &mut dyn ServerHost, level: LevelRef, chunk: [i32; 2]) -> Option<Heights> {
    let snapshot = level.chunk_ref(host, chunk)?.snapshot(host)?;
    let tables = data::tables();
    let heights: Heights = std::array::from_fn(|i| {
        let (x, z) = ((i as i32 & 3) * 4, (i as i32 >> 2) * 4);
        measure_cell(&snapshot, &tables.cells, x, z)
    });
    let value = Tag::IntArray(heights.to_vec());
    keep(host, level, chunk, [("ground", value)]);
    Some(heights)
}

/// Ground level of the cell of 4x4 columns with this one, taken in the middle of the cell.
pub(crate) fn measure_cell(chunk: &ChunkSnapshot, cells: &CellTable, x: i32, z: i32) -> i32 {
    let (x, z) = ((x & 12) as u8 + 2, (z & 12) as u8 + 2);
    let height = |kind| chunk.heightmap(kind, x, z).unwrap_or(chunk.min_y());
    let is_ground = |y| {
        let state = chunk.block_state(x, y, z);
        state.is_some_and(|state| cells.is_ground(state))
    };
    let surface = height(Heightmap::WorldSurface);
    ground_below(chunk.min_y(), surface, is_ground).unwrap_or_else(|| height(Heightmap::OceanFloor))
}

/// The height above the highest ground block below `surface`.
fn ground_below(bottom: i32, surface: i32, is_ground: impl Fn(i32) -> bool) -> Option<i32> {
    let top = (bottom..surface).rev().find(|y| is_ground(*y))?;
    Some(top + 1)
}

/// Where a point is, for the temperature. `None` if its chunk is not loaded; never loads one.
#[cfg(test)]
fn place(host: &dyn ServerHost, level: LevelRef, p: Pos) -> Option<Place> {
    with_land(host, level, |land| land.place_of(p))?
}

/// Runs `f` on a level as it is now. `None` if the climate is off.
pub(crate) fn with_land<R>(
    host: &dyn ServerHost,
    level: LevelRef,
    f: impl FnOnce(&Land) -> R,
) -> Option<R> {
    let dimension = level.dimension().id(host)?;
    let tables = data::tables();
    let view = View::new(host, level, dimension, &tables);
    Some(f(&Land::new(&view, state::now(host)?)?))
}

/// Profiles at the corners of a chunk, west to east, then north to south, mixed at a point
/// inside: 0 is the west or north corner, 1 the other.
fn blend([nw, ne, sw, se]: [Profile; 4], east: f32, south: f32) -> Profile {
    nw.lerp(ne, east).lerp(sw.lerp(se, east), south)
}

/// The corners of the chunk of a point, in the order of `blend`.
fn corners_of([x, _, z]: Pos) -> [Corner; 4] {
    let own = [x >> 4, z >> 4];
    [[0, 0], [1, 0], [0, 1], [1, 1]].map(|[dx, dz]| [[own[0] + dx, own[1] + dz], own])
}

/// `None` if one of the corners is.
fn blend_at([x, _, z]: Pos, [nw, ne, sw, se]: [Option<Profile>; 4]) -> Option<Profile> {
    let [east, south] = [x, z].map(|c| (c & 15) as f32 / 16.0);
    Some(blend([nw?, ne?, sw?, se?], east, south))
}

/// What the biome of a column says of its climate.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Probe {
    Unloaded,
    /// The biome takes the climate of its neighbour.
    Inherits,
    Own(Profile),
}

/// Distances at which a neighbour is looked for.
const RINGS: [i32; 4] = [16, 32, 48, 64];

/// The profile of a column and whether all it depends on is loaded. `None`: the column is not.
fn inherit(
    probe: impl Fn(i32, i32) -> Probe,
    [x, z]: [i32; 2],
    fallback: Profile,
) -> Option<(Profile, bool)> {
    match probe(x, z) {
        Probe::Unloaded => return None,
        Probe::Own(profile) => return Some((profile, true)),
        Probe::Inherits => {}
    }
    let mut all_loaded = true;
    for ring in RINGS {
        // The diagonals are as far away as the straight directions.
        let slant = (ring as f32 * std::f32::consts::FRAC_1_SQRT_2).round() as i32;
        let straight = [[ring, 0], [-ring, 0], [0, ring], [0, -ring]];
        let diagonal = [
            [slant, slant],
            [-slant, slant],
            [slant, -slant],
            [-slant, -slant],
        ];
        for [dx, dz] in straight.into_iter().chain(diagonal) {
            match probe(x + dx, z + dz) {
                Probe::Unloaded => all_loaded = false,
                Probe::Own(profile) => return Some((profile, all_loaded)),
                Probe::Inherits => {}
            }
        }
    }
    Some((fallback, all_loaded))
}

/// The climate of a level at one moment.
pub(crate) struct Land<'a> {
    view: &'a View<'a>,
    moment: Moment,
}

impl<'a> Land<'a> {
    /// `None` if the climate is off.
    pub fn new(view: &'a View<'a>, now: i64) -> Option<Self> {
        let day_time = view.level.day_time(view.host);
        let moment = state::with(|climate| Moment::new(&climate.journal, now, day_time))?;
        Some(Land { view, moment })
    }

    pub fn outdoor(&self, place: &Place) -> f32 {
        self.moment.outdoor(&self.view.tables.constants, place)
    }

    /// The temperature around a room, whatever it takes to find out.
    pub fn outside(&self, center: Pos, depth_k: f32) -> f32 {
        let profile = self.profile(center).unwrap_or(self.fallback());
        self.around(center, depth_k, profile)
    }

    /// `None` if the chunk is not loaded.
    pub fn place_of(&self, p: Pos) -> Option<Place> {
        let View { host, level, .. } = *self.view;
        if !level.chunk_ref(host, [p[0] >> 4, p[2] >> 4])?.loaded(host) {
            return None;
        }
        let profile = match self.realm() {
            Realm::Constant(_) => self.fallback(),
            Realm::Seasonal => self.profile(p)?,
        };
        Some(self.at(p, self.view.depth_k(p), profile))
    }

    /// Finds out the climate of the next corner that a room waits for.
    pub fn next_corner(&self) {
        if let Some(corner) = self.level(|level| level.next_corner()).flatten() {
            self.corner(corner);
        }
    }

    fn level<R>(&self, f: impl FnOnce(&mut LevelClimate) -> R) -> Option<R> {
        with_level(self.view.dimension, f)
    }

    fn realm(&self) -> Realm {
        self.view.tables.realms.realm(self.view.dimension)
    }

    fn fallback(&self) -> Profile {
        self.view.tables.biomes.fallback()
    }

    fn at(&self, p: Pos, depth_k: f32, profile: Profile) -> Place {
        Place {
            realm: self.realm(),
            profile,
            y: p[1] as f32,
            depth_k,
        }
    }

    fn around(&self, center: Pos, depth_k: f32, profile: Profile) -> f32 {
        self.outdoor(&self.at(center, depth_k, profile))
    }

    /// The profile of a point, whatever it takes to find out. `None` if its chunk is not loaded.
    fn profile(&self, p: Pos) -> Option<Profile> {
        blend_at(p, corners_of(p).map(|corner| self.corner(corner)))
    }

    /// Ground level of a column. `None` if its chunk is not loaded.
    fn ground(&self, x: i32, z: i32) -> Option<i32> {
        let known = self.level(|level| level.height(x, z)).flatten();
        known.or_else(|| self.view.ground(x, z))
    }

    fn probe(&self, x: i32, z: i32) -> Probe {
        let View { host, level, .. } = *self.view;
        let Some(ground) = self.ground(x, z) else {
            return Probe::Unloaded;
        };
        let y = level.sea_level(host).map_or(ground, |sea| ground.max(sea));
        let Some(biome) = level.biome_at(host, [x, y, z]) else {
            return Probe::Unloaded;
        };
        let biomes = &self.view.tables.biomes;
        let Some(properties) = level.biome_properties(host, &biome) else {
            return Probe::Own(biomes.fallback());
        };
        match biomes.profile(&biome, properties.temperature) {
            Some(profile) => Probe::Own(profile),
            None => Probe::Inherits,
        }
    }

    /// The profile of a corner, looked up if it is not known: up to 33 columns.
    fn corner(&self, corner: Corner) -> Option<Profile> {
        if let Some((profile, true)) = self.level(|level| level.corner(corner)).flatten() {
            return Some(profile);
        }
        let [at, own] = corner;
        let probe = |x, z| self.probe(x, z);
        let column = at.map(|c| c * 16);
        let (profile, is_final) = match inherit(probe, column, self.fallback()) {
            Some(known) => known,
            None => {
                let column = nearest_own(column, own);
                (inherit(probe, column, self.fallback())?.0, false)
            }
        };
        self.level(|level| {
            if is_final {
                level.provisional.remove(&corner);
                level.keep_corner(at, profile);
            } else if level.chunks.contains_key(&own) {
                let kept = (profile, level.epoch);
                level.provisional.insert(corner, kept);
            }
        });
        Some(profile)
    }
}

impl Outside for Land<'_> {
    /// Puts the corners that are missing on the list. One that may be out of date will do.
    fn known(&self, center: Pos, depth_k: f32) -> Option<f32> {
        if let Realm::Constant(temperature) = self.realm() {
            return Some(temperature);
        }
        Some(self.around(center, depth_k, self.known_profile(center)?))
    }

    /// The climate of its own column stands in for corners that are not known.
    fn guess(&self, center: Pos, depth_k: f32) -> f32 {
        self.around(center, depth_k, self.guessed_profile(center))
    }

    fn days(&self, center: Pos, depth_k: f32, from: i64, to: i64) -> Vec<Piece> {
        if let Realm::Constant(temp) = self.realm() {
            return vec![Piece { from, temp }];
        }
        let profile = self.known_profile(center);
        let profile = profile.unwrap_or_else(|| self.guessed_profile(center));
        self.past(&self.at(center, depth_k, profile), from, to)
    }
}

impl Land<'_> {
    /// The temperature of a place outdoors, day by day.
    pub fn past(&self, place: &Place, from: i64, to: i64) -> Vec<Piece> {
        let constants = &self.view.tables.constants;
        let pieces = state::with(|climate| {
            let temp = |moment: &Moment| moment.outdoor(constants, place);
            climate.almanac.pieces(&climate.journal, from, to, temp)
        });
        let now = || {
            vec![Piece {
                from,
                temp: self.outdoor(place),
            }]
        };
        pieces.unwrap_or_else(now)
    }

    fn known_profile(&self, p: Pos) -> Option<Profile> {
        self.level(|level| level.known_profile(p)).flatten()
    }

    fn guessed_profile(&self, center: Pos) -> Profile {
        let own = match self.probe(center[0], center[2]) {
            Probe::Own(profile) => profile,
            Probe::Unloaded | Probe::Inherits => self.fallback(),
        };
        let corners = corners_of(center).map(|corner| {
            let known = self.level(|level| level.corner(corner)).flatten();
            Some(known.map_or(own, |(profile, _)| profile))
        });
        blend_at(center, corners).unwrap_or(own)
    }
}

/// The column of chunk `own` nearest to `at` whose biome does not depend on other chunks: the
/// game picks a biome up to two blocks away.
fn nearest_own(at: [i32; 2], own: [i32; 2]) -> [i32; 2] {
    std::array::from_fn(|i| at[i].clamp(own[i] * 16 + 2, own[i] * 16 + 13))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_host::{AIR, STONE, TestHost};
    use climate_rules::ambient;
    use std::time::Duration;

    const TEMPERATE: Profile = profile(11.0, 14.0, 5.0);
    const ARID: Profile = profile(28.0, 6.0, 10.0);

    const fn profile(mean: f32, season: f32, day: f32) -> Profile {
        Profile { mean, season, day }
    }

    #[test]
    fn a_river_takes_the_climate_of_the_nearest_land() {
        // A river 40 wide along z in a savanna, plains farther east.
        let map = |x: i32, _: i32| match x {
            -20..20 => Probe::Inherits,
            100.. => Probe::Own(TEMPERATE),
            _ => Probe::Own(ARID),
        };
        assert_eq!(inherit(map, [0, 0], TEMPERATE), Some((ARID, true)));
        assert_eq!(inherit(map, [500, 0], ARID), Some((TEMPERATE, true)));
        let only_rivers = |_, _| Probe::Inherits;
        assert_eq!(
            inherit(only_rivers, [0, 0], TEMPERATE),
            Some((TEMPERATE, true))
        );
    }

    #[test]
    fn a_neighbour_counts_up_to_64_blocks_away() {
        let from = |distance: f32| {
            move |x: i32, z: i32| {
                if (x as f32).hypot(z as f32) >= distance {
                    Probe::Own(ARID)
                } else {
                    Probe::Inherits
                }
            }
        };
        assert_eq!(inherit(from(63.9), [0, 0], TEMPERATE), Some((ARID, true)));
        assert_eq!(
            inherit(from(66.0), [0, 0], TEMPERATE),
            Some((TEMPERATE, true))
        );
    }

    #[test]
    fn what_depends_on_an_unloaded_chunk_is_not_final() {
        let map = |x: i32, _: i32| match x {
            16.. => Probe::Unloaded,
            -20..16 => Probe::Inherits,
            _ => Probe::Own(ARID),
        };
        assert_eq!(inherit(map, [0, 0], TEMPERATE), Some((ARID, false)));
        assert_eq!(inherit(map, [16, 0], TEMPERATE), None);
        // What lies beyond the answer does not matter.
        assert_eq!(inherit(map, [-30, 0], TEMPERATE), Some((ARID, true)));
    }

    #[test]
    fn profiles_mix_between_the_corners_without_a_step() {
        let all = [ARID, TEMPERATE, ARID, TEMPERATE];
        let middle = profile(19.5, 10.0, 7.5);
        assert_eq!(blend(all, 0.5, 0.0), middle);
        assert_eq!(blend(all, 0.5, 0.7), middle);
        assert_eq!(blend([ARID, ARID, TEMPERATE, TEMPERATE], 0.3, 0.5), middle);
        // The far side of a chunk is the near side of the next.
        let next = [TEMPERATE, ARID, TEMPERATE, ARID];
        assert_eq!(blend(all, 1.0, 0.25), blend(next, 0.0, 0.25));
    }

    #[test]
    fn the_nearest_own_column_stays_clear_of_the_neighbours() {
        assert_eq!(nearest_own([32, 48], [1, 2]), [29, 45]);
        assert_eq!(nearest_own([16, 32], [1, 2]), [18, 34]);
        assert_eq!(nearest_own([0, -16], [-1, -1]), [-3, -14]);
    }

    #[test]
    fn a_chunk_that_unloads_leaves_the_queue() {
        let mut level = LevelClimate::default();
        level.enqueue([0, 0]);
        level.enqueue([1, 0]);
        level.enqueue([2, 0]);
        level.unloaded([0, 0]);
        level.unloaded([2, 0]);
        level.enqueue([2, 0]);
        let order: Vec<_> = std::iter::from_fn(|| level.next()).collect();
        assert_eq!(order, [[1, 0], [2, 0]]);
    }

    #[test]
    fn corners_go_with_the_last_chunk_that_has_them() {
        let mut level = LevelClimate::default();
        for x in 0..50 {
            level.enqueue([x, 0]);
            for corner in neighbours([x, 0], 1) {
                level.keep_corner(corner, ARID);
            }
            if x > 0 {
                level.unloaded([x - 1, 0]);
            }
            assert!(level.corners.contains_key(&[x, 0]));
            assert!(level.corners.len() <= 4, "{}", level.corners.len());
        }
        level.unloaded([49, 0]);
        assert!(level.corners.is_empty() && level.chunks.is_empty());
        level.keep_corner([0, 0], ARID);
        assert!(level.corners.is_empty());
    }

    #[test]
    fn ground_is_the_highest_ground_block() {
        // Stone up to 60, a hall with a roof at 80.
        let is_ground = |y| y <= 60;
        assert_eq!(ground_below(-64, 81, is_ground), Some(61));
        assert_eq!(ground_below(-64, 61, is_ground), Some(61));
        assert_eq!(ground_below(-64, 81, |_| false), None);
        assert_eq!(ground_below(-64, -64, is_ground), None);
    }

    #[test]
    fn heights_belong_to_cells_of_four_columns() {
        let mut level = LevelClimate::default();
        level.measured([-1, 2], std::array::from_fn(|i| i as i32));
        assert_eq!(level.height(-16, 32), Some(0));
        assert_eq!(level.height(-13, 35), Some(0));
        assert_eq!(level.height(-12, 32), Some(1));
        assert_eq!(level.height(-16, 36), Some(4));
        assert_eq!(level.height(-1, 47), Some(15));
        assert_eq!(level.height(0, 32), None);
    }

    #[test]
    fn the_ground_of_a_chunk_is_saved_beside_its_other_data() {
        let heights: Heights = std::array::from_fn(|i| 60 + i as i32);
        let data = with_values(None, [("ground", ints(&heights))]).unwrap();
        assert_eq!(heights_of(&data), Some(heights));
        assert_eq!(get(&data, "sources"), None);

        let mut data = data;
        put(&mut data, "sources", Tag::IntArray(vec![7]));
        let data = with_values(Some(data), [("ground", ints(&[1; 16]))]).unwrap();
        assert_eq!(heights_of(&data), Some([1; 16]));
        assert_eq!(get(&data, "sources"), Some(&Tag::IntArray(vec![7])));

        let mut newer = data;
        put(&mut newer, "v", Tag::Int(VERSION + 1));
        assert_eq!(heights_of(&newer), None);
        assert_eq!(heights_of(&Compound::new()), None);
    }

    fn ints(numbers: &[i32]) -> Tag {
        Tag::IntArray(numbers.to_vec())
    }

    const PLAINS_GROUND: i32 = 64;

    /// Loads flat chunks of the level in place and tells the mod.
    fn load(host: &mut TestHost, chunks: impl IntoIterator<Item = [i32; 2]>) {
        let dimension = host.level_ref().dimension_id();
        for chunk in chunks {
            if !host.levels[host.here].chunks.contains_key(&chunk) {
                host.add_chunk(chunk, PLAINS_GROUND);
            }
            chunk_loaded(host, dimension, chunk);
        }
    }

    fn work_all(host: &mut TestHost) {
        host.work(Duration::from_secs(3600));
    }

    fn chunk_data(host: &mut TestHost, chunk: [i32; 2]) -> Option<Compound> {
        let level = host.level_ref();
        super::chunk_data(host, level, chunk)
    }

    fn known_height(host: &TestHost, x: i32, z: i32) -> Option<i32> {
        let dimension = host.level_ref().dimension_id();
        state::with(|climate| climate.levels.get(dimension)?.height(x, z)).flatten()
    }

    #[test]
    fn the_ground_is_measured_once_and_kept_with_the_chunk() {
        let mut host = TestHost::running();
        load(&mut host, [[0, 0]]);
        assert_eq!(known_height(&host, 0, 0), None);
        work_all(&mut host);
        assert_eq!(known_height(&host, 0, 0), Some(PLAINS_GROUND));

        chunk_unloaded(state::OVERWORLD, [0, 0]);
        host.put([2, 90, 2], STONE);
        load(&mut host, [[0, 0]]);
        work_all(&mut host);
        assert_eq!(known_height(&host, 0, 0), Some(PLAINS_GROUND));
        let level = host.level_ref();
        assert_eq!(rescan(&mut host, level, [0, 0]), Some((PLAINS_GROUND, 91)));
        assert_eq!(known_height(&host, 0, 0), Some(91));
    }

    #[test]
    fn a_chunk_that_loads_away_from_its_level_keeps_its_saved_ground() {
        let mut host = TestHost::running();
        load(&mut host, [[0, 0]]);
        work_all(&mut host);
        let saved = chunk_data(&mut host, [0, 0]).unwrap();
        chunk_unloaded(state::OVERWORLD, [0, 0]);
        host.put([2, 90, 2], STONE);
        host.enter(1);
        chunk_loaded(&mut host, state::OVERWORLD, [0, 0]);
        work_all(&mut host);
        host.enter(0);
        work_all(&mut host);
        assert_eq!(known_height(&host, 0, 0), Some(PLAINS_GROUND));
        let kept = chunk_data(&mut host, [0, 0]).unwrap();
        assert_eq!(get(&kept, "ground"), get(&saved, "ground"));
    }

    #[test]
    fn without_time_one_chunk_is_measured() {
        let mut host = TestHost::running();
        load(&mut host, (0..3).map(|x| [x, 0]));
        for done in 1..=3 {
            host.work(Duration::ZERO);
            let known = (0..3).filter(|x| known_height(&host, x * 16, 0).is_some());
            assert_eq!(known.count(), done);
        }
    }

    #[test]
    fn work_leaves_the_chunks_of_other_levels_alone() {
        let mut host = TestHost::running();
        load(&mut host, [[0, 0]]);
        host.enter(1);
        work_all(&mut host);
        host.enter(0);
        assert_eq!(chunk_data(&mut host, [0, 0]), None);
        work_all(&mut host);
        assert!(chunk_data(&mut host, [0, 0]).is_some());
    }

    #[test]
    fn data_of_a_newer_version_stays_as_it_is() {
        let mut host = TestHost::running();
        let mut newer = Compound::new();
        put(&mut newer, "v", Tag::Int(VERSION + 1));
        put(&mut newer, "ground", Tag::String("another way".into()));
        let level = host.level_ref();
        let holder = Holder::Chunk([0, 0]);
        CHUNK
            .write(&mut host, level, holder, newer.clone())
            .unwrap();
        load(&mut host, [[0, 0]]);
        work_all(&mut host);
        rescan(&mut host, level, [0, 0]).unwrap();
        assert_eq!(chunk_data(&mut host, [0, 0]), Some(newer));
        assert_eq!(known_height(&host, 0, 0), Some(PLAINS_GROUND));
    }

    #[test]
    fn a_chunk_whose_data_cannot_be_read_is_measured_for_now() {
        let mut host = TestHost::running();
        host.saved.broken = true;
        load(&mut host, [[0, 0]]);
        work_all(&mut host);
        assert_eq!(known_height(&host, 0, 0), Some(PLAINS_GROUND));
        host.saved.broken = false;
        assert_eq!(chunk_data(&mut host, [0, 0]), None);
    }

    #[test]
    fn a_realm_of_one_temperature_has_no_ground() {
        let mut host = TestHost::running();
        host.enter(1);
        load(&mut host, [[0, 0]]);
        work_all(&mut host);
        assert_eq!(known_height(&host, 0, 0), None);
        let ground = chunk_data(&mut host, [0, 0]).and_then(|data| get(&data, "ground").cloned());
        assert_eq!(ground, None);
        let place = place(&host, host.level_ref(), [0, 10, 0]).unwrap();
        assert_eq!((place.realm, place.depth_k), (Realm::Constant(45.0), 0.0));
    }

    fn tables_profile(biome: &str) -> Profile {
        data::tables().biomes.profile(biome, 0.8).unwrap()
    }

    #[test]
    fn a_place_knows_its_depth_below_the_ground() {
        let mut host = TestHost::running();
        load(&mut host, [[0, 0]]);
        work_all(&mut host);
        host.put([4, 63, 4], AIR);
        host.put([5, 60, 5], AIR);
        let at = |p| place(&host, host.level_ref(), p);
        let surface = at([3, 64, 3]).unwrap();
        assert_eq!((surface.depth_k, surface.y), (0.0, 64.0));
        assert_eq!(surface.profile, tables_profile("minecraft:plains"));
        // A pit is outdoors, a cave is not.
        assert_eq!(at([4, 63, 4]).unwrap().depth_k, 0.0);
        let constants = data::tables().constants;
        let cave = at([5, 60, 5]).unwrap().depth_k;
        assert_eq!(cave, ambient::depth_factor(&constants, 4.0, false));
        assert!(cave > 0.0);
        assert_eq!(at([16, 64, 0]), None);
    }

    #[test]
    fn a_corner_on_an_unloaded_chunk_is_taken_from_the_own_one() {
        let mut host = TestHost::running();
        // Desert from x = 16 on.
        host.levels[0].biome = |x, _| match x {
            16.. => "minecraft:desert",
            _ => "minecraft:plains",
        };
        load(&mut host, [[0, 0]]);
        work_all(&mut host);
        let edge = [15, 64, 0];
        let plains = tables_profile("minecraft:plains");
        let desert = tables_profile("minecraft:desert");
        let profile = |host: &TestHost| place(host, host.level_ref(), edge).unwrap().profile;
        assert_eq!(profile(&host), plains);
        // Not kept: with the neighbours there the corner is a desert.
        load(&mut host, [[1, 0], [0, 1], [1, 1]]);
        work_all(&mut host);
        assert_eq!(profile(&host), plains.lerp(desert, 15.0 / 16.0));
    }
}
