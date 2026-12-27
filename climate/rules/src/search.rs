//! Flood search of one heated room, resumable so that a tick only pays for a portion of it.

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Block position.
pub type Pos = [i32; 3];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Passable and covered from above.
    Open,
    /// Passable with nothing but sky above.
    Sky,
    Wall,
    /// A door or a trapdoor.
    Door,
    Unloaded,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub kind: Kind,
    /// Heat lost through one face of a wall or a door (an open door already counts as open).
    pub loss: f32,
    pub heat: f32,
}

/// What the search reads of the world.
pub trait Blocks {
    fn cell(&self, p: Pos) -> Cell;
    /// How much the surface weather is felt at `p`.
    fn depth_k(&self, p: Pos) -> f32;
}

/// Loss of one face towards the open sky.
pub const OPENING_LOSS: f32 = 8.0;

const WORDS: usize = 64;

/// The Fx hash of rustc: the default hasher makes the search almost twice as slow.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Fx(u64);

impl Fx {
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl Hasher for Fx {
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.add(u64::from_le_bytes(word));
        }
    }

    fn write_usize(&mut self, n: usize) {
        self.add(n as u64);
    }

    fn finish(&self) -> u64 {
        // The multiplication leaves the low bits, which pick the bucket, the weakest.
        self.0.rotate_left(26)
    }
}

pub(crate) type FxMap<K, V = u32> = HashMap<K, V, BuildHasherDefault<Fx>>;
pub(crate) type FxSet<K> = HashSet<K, BuildHasherDefault<Fx>>;

/// A set of blocks: a 4096-bit map per 16×16×16 section. Bit `y·256 + z·16 + x` of a map is the
/// block at those coordinates inside the section.
#[derive(Debug, Default)]
pub struct CellSet {
    index: FxMap<Pos>,
    // Boxed so that growing the list never copies the maps.
    sections: Vec<(Pos, Box<[u64; WORDS]>)>,
    // The section of the previous lookup, usually the next one too. Atomic only to stay `Sync`.
    last: AtomicUsize,
    len: u32,
    /// The lowest and the highest section.
    height: Option<(i32, i32)>,
}

impl CellSet {
    pub fn contains(&self, p: Pos) -> bool {
        let (section, word, bit) = Self::split(p);
        self.find(section)
            .is_some_and(|i| self.sections[i].1[word] & bit != 0)
    }

    /// `false` if `p` was already in.
    pub fn insert(&mut self, p: Pos) -> bool {
        let (section, word, bit) = Self::split(p);
        let i = self
            .find(section)
            .unwrap_or_else(|| self.add_section(section, Box::new([0; WORDS])));
        let map = &mut self.sections[i].1[word];
        let new = *map & bit == 0;
        *map |= bit;
        self.len += u32::from(new);
        new
    }

    pub fn len(&self) -> u32 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The map of one section.
    pub fn section(&self, at: Pos) -> Option<&[u64; WORDS]> {
        self.find(at).map(|i| &*self.sections[i].1)
    }

    /// Section coordinates (block coordinates divided by 16, rounded down) with their maps.
    pub fn sections(&self) -> impl ExactSizeIterator<Item = (Pos, &[u64; WORDS])> {
        self.sections.iter().map(|(at, map)| (*at, &**map))
    }

    /// Whether a block of the chunk is in.
    pub(crate) fn in_chunk(&self, [x, z]: [i32; 2]) -> bool {
        self.height
            .is_some_and(|(low, high)| (low..=high).any(|y| self.index.contains_key(&[x, y, z])))
    }

    /// Adds the cells of one section. Returns those that were not in yet and whether the section
    /// itself is new.
    pub(crate) fn merge(&mut self, at: Pos, map: Box<[u64; WORDS]>) -> ([u64; WORDS], bool) {
        let mut fresh = *map;
        let known = self.find(at);
        if let Some(i) = known {
            for (new, word) in fresh.iter_mut().zip(&mut *self.sections[i].1) {
                *new &= !*word;
                *word |= *new;
            }
        } else {
            self.add_section(at, map);
        }
        self.len += fresh.iter().map(|word| word.count_ones()).sum::<u32>();
        (fresh, known.is_none())
    }

    fn add_section(&mut self, at: Pos, map: Box<[u64; WORDS]>) -> usize {
        let i = self.sections.len();
        self.sections.push((at, map));
        self.index.insert(at, i as u32);
        let (low, high) = self.height.unwrap_or((at[1], at[1]));
        self.height = Some((low.min(at[1]), high.max(at[1])));
        self.last.store(i, Ordering::Relaxed);
        i
    }

    /// The maps one by one, so that a big set need not be freed at once.
    pub(crate) fn into_sections(self) -> std::vec::IntoIter<(Pos, Box<[u64; WORDS]>)> {
        self.sections.into_iter()
    }

    fn split(p: Pos) -> (Pos, usize, u64) {
        let [x, y, z] = p.map(|c| (c & 15) as usize);
        let i = y << 8 | z << 4 | x;
        (p.map(|c| c >> 4), i / 64, 1 << (i % 64))
    }

    fn find(&self, section: Pos) -> Option<usize> {
        let last = self.last.load(Ordering::Relaxed);
        if self.sections.get(last).is_some_and(|s| s.0 == section) {
            return Some(last);
        }
        let i = *self.index.get(&section)? as usize;
        self.last.store(i, Ordering::Relaxed);
        Some(i)
    }

    /// A cell of the set close to `mean`: the nearest one of the nearest section.
    fn nearest(&self, mean: Pos) -> Option<Pos> {
        let square = |d: i32| i64::from(d) * i64::from(d);
        let (at, map) = self.sections().min_by_key(|(at, _)| {
            let low = at.map(|c| c << 4);
            let to_box: i64 = (0..3)
                .map(|a| square(mean[a] - mean[a].clamp(low[a], low[a] + 15)))
                .sum();
            let to_middle: i64 = (0..3).map(|a| square(mean[a] - (low[a] + 8))).sum();
            (to_box, to_middle, *at)
        })?;
        let cells = map.iter().enumerate().flat_map(|(word, &bits)| {
            std::iter::successors(Some(bits), |b| Some(b & b.wrapping_sub(1)))
                .take_while(|&b| b != 0)
                .map(move |b| {
                    let i = word as i32 * 64 + b.trailing_zeros() as i32;
                    [
                        (at[0] << 4) + (i & 15),
                        (at[1] << 4) + (i >> 8),
                        (at[2] << 4) + (i >> 4 & 15),
                    ]
                })
        });
        cells.min_by_key(|p| (0..3).map(|a| square(p[a] - mean[a])).sum::<i64>())
    }
}

#[derive(Debug, Default)]
pub struct Found {
    pub members: CellSet,
    pub cells: u32,
    /// Faces towards the open sky.
    pub openings: u32,
    pub loss: f32,
    /// Sum of loss × `depth_k`.
    pub loss_k: f32,
    pub center: Pos,
    pub sources: Vec<(Pos, f32)>,
    /// Doors with the number of their faces towards the room.
    pub doors: Vec<(Pos, u8)>,
    pub unloaded: Vec<[i32; 2]>,
    pub capped: bool,
}

/// A breadth-first search in progress.
pub struct Search {
    seeds: std::vec::IntoIter<Pos>,
    cap: u32,
    queue: VecDeque<Pos>,
    found: Found,
    // Summed wider than `Found` reports them: a room has hundreds of thousands of faces.
    loss: f64,
    loss_k: f64,
    sum: [i64; 3],
    door_at: FxMap<Pos>,
    wall_sources: FxSet<Pos>,
    unloaded: FxSet<[i32; 2]>,
}

impl Search {
    pub fn new(seeds: Vec<Pos>, cap: u32) -> Self {
        Search {
            seeds: seeds.into_iter(),
            cap,
            queue: VecDeque::new(),
            found: Found::default(),
            loss: 0.0,
            loss_k: 0.0,
            sum: [0; 3],
            door_at: FxMap::default(),
            wall_sources: FxSet::default(),
            unloaded: FxSet::default(),
        }
    }

    /// The cells reached so far.
    pub(crate) fn members(&self) -> &CellSet {
        &self.found.members
    }

    pub(crate) fn into_members(self) -> CellSet {
        self.found.members
    }

    /// Takes in at most `cells` seeds and room cells; `Some` once the room is complete or capped,
    /// after which the search is spent: further steps find an empty room.
    pub fn step(&mut self, b: &impl Blocks, cells: u32) -> Option<Found> {
        for _ in 0..cells {
            if let Some(seed) = self.seeds.next() {
                if !self.found.members.contains(seed) {
                    let cell = b.cell(seed);
                    if matches!(cell.kind, Kind::Open | Kind::Sky) {
                        self.enter(seed, cell.heat);
                    }
                }
            } else if let Some(p) = self.queue.pop_front() {
                self.expand(b, p);
            } else {
                break;
            }
            if self.found.capped {
                return Some(self.finish());
            }
        }
        (self.seeds.len() == 0 && self.queue.is_empty()).then(|| self.finish())
    }

    fn enter(&mut self, p: Pos, heat: f32) {
        if self.found.members.len() >= self.cap {
            self.found.capped = true;
            return;
        }
        self.found.members.insert(p);
        for (sum, c) in self.sum.iter_mut().zip(p) {
            *sum += i64::from(c);
        }
        if heat > 0.0 {
            self.found.sources.push((p, heat));
        }
        self.queue.push_back(p);
    }

    /// Looks through the six faces of the room cell `p`.
    fn expand(&mut self, b: &impl Blocks, p: Pos) {
        let mut k = None;
        for (axis, way) in [(0, 1), (0, -1), (1, 1), (1, -1), (2, 1), (2, -1)] {
            let mut to = p;
            to[axis] += way;
            if self.found.members.contains(to) {
                continue;
            }
            let cell = b.cell(to);
            let loss = match cell.kind {
                Kind::Open => {
                    self.enter(to, cell.heat);
                    if self.found.capped {
                        return;
                    }
                    continue;
                }
                Kind::Sky => {
                    self.found.openings += 1;
                    OPENING_LOSS
                }
                Kind::Wall => {
                    if cell.heat > 0.0 && self.wall_sources.insert(to) {
                        self.found.sources.push((to, cell.heat));
                    }
                    cell.loss
                }
                Kind::Door => {
                    let i = *self.door_at.entry(to).or_insert_with(|| {
                        self.found.doors.push((to, 0));
                        self.found.doors.len() as u32 - 1
                    });
                    self.found.doors[i as usize].1 += 1;
                    cell.loss
                }
                Kind::Unloaded => {
                    let chunk = [to[0] >> 4, to[2] >> 4];
                    if self.unloaded.insert(chunk) {
                        self.found.unloaded.push(chunk);
                    }
                    continue;
                }
            };
            if loss != 0.0 {
                let k = *k.get_or_insert_with(|| b.depth_k(p));
                self.loss += f64::from(loss);
                self.loss_k += f64::from(loss) * f64::from(k);
            }
        }
    }

    fn finish(&mut self) -> Found {
        self.seeds = Vec::new().into_iter();
        self.queue.clear();
        let mut found = std::mem::take(&mut self.found);
        found.cells = found.members.len();
        found.loss = std::mem::take(&mut self.loss) as f32;
        found.loss_k = std::mem::take(&mut self.loss_k) as f32;
        let n = i64::from(found.cells);
        if n > 0 {
            let mean = self.sum.map(|s| (2 * s + n).div_euclid(2 * n) as i32);
            found.center = found.members.nearest(mean).unwrap_or_default();
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::test_world::{TestWorld, air, cell, wall};

    const CAP: u32 = 500_000;

    fn run(world: &TestWorld, seeds: Vec<Pos>, cap: u32) -> Found {
        Search::new(seeds, cap)
            .step(world, u32::MAX)
            .expect("an unlimited step finishes")
    }

    fn greenhouse() -> TestWorld {
        TestWorld::boxed([9, 5, 9], 1.0, 0.3)
    }

    fn close(a: f32, b: f32) {
        assert!((a - b).abs() < 0.1, "{a} is not {b}");
    }

    #[test]
    fn a_glass_greenhouse_adds_up() {
        let found = run(&greenhouse(), vec![[1, 0, 1]], CAP);
        assert_eq!((found.cells, found.openings), (405, 0));
        assert_eq!(found.members.len(), 405);
        close(found.loss, 285.3);
        close(found.loss_k, 285.3);
        assert_eq!(found.center, [4, 2, 4]);
        assert!(!found.capped);
        assert!(found.sources.is_empty() && found.doors.is_empty() && found.unloaded.is_empty());
    }

    #[test]
    fn depth_is_asked_once_per_cell_that_loses_heat() {
        let mut world = greenhouse();
        world.set_depth_k(0.5);
        let found = run(&world, vec![[1, 0, 1]], CAP);
        close(found.loss_k, 285.3 * 0.5);
        // All cells but the inner 7×3×7.
        assert_eq!(world.depth_asked(), 405 - 147);
    }

    #[test]
    fn depth_is_asked_for_the_cell_inside() {
        let mut world = greenhouse();
        world.set_depth_slope(1.0);
        // `depth_k` is 1 + y: the floor, 36 wall faces on each of five levels, the ceiling.
        let k = 24.3 + 36.0 * 15.0 + 81.0 * 5.0;
        close(run(&world, vec![[1, 0, 1]], CAP).loss_k, k);
    }

    #[test]
    fn a_hole_is_an_opening_not_the_end_of_the_room() {
        let mut world = greenhouse();
        world.set([-1, 2, 4], air());
        world.set([-1, 3, 4], air());
        let found = run(&world, vec![[1, 0, 1]], CAP);
        assert_eq!((found.cells, found.openings), (407, 2));
        close(found.loss, 305.3);
        assert!(!found.capped);
    }

    #[test]
    fn a_door_bounds_the_room() {
        let mut world = greenhouse();
        world.add_box([10, 0, 0], [9, 5, 9], 1.0, 0.3);
        world.set([9, 0, 4], cell(Kind::Door, 0.3));
        let found = run(&world, vec![[1, 0, 1]], CAP);
        assert_eq!(found.cells, 405);
        assert_eq!(found.doors, vec![([9, 0, 4], 1)]);
        close(found.loss, 285.3 - 1.0 + 0.3);
    }

    #[test]
    fn a_door_counts_each_face() {
        let mut world = greenhouse();
        world.set([4, 0, 4], cell(Kind::Door, 0.3));
        let found = run(&world, vec![[1, 0, 1]], CAP);
        assert_eq!(found.doors, vec![([4, 0, 4], 5)]);
    }

    #[test]
    fn a_field_under_the_sky_is_not_flooded() {
        let mut world = TestWorld::empty();
        world.set([0, -1, 0], wall(0.3));
        let mut seed = cell(Kind::Sky, 0.0);
        seed.heat = 1000.0;
        world.set([0, 0, 0], seed);
        let found = run(&world, vec![[0, 0, 0]], CAP);
        assert_eq!((found.cells, found.openings), (1, 5));
        close(found.loss, 5.0 * OPENING_LOSS + 0.3);
        assert_eq!(found.sources, vec![([0, 0, 0], 1000.0)]);
        assert_eq!(found.center, [0, 0, 0]);
    }

    #[test]
    fn heat_behind_a_door_or_in_the_sky_is_not_a_source() {
        let mut world = greenhouse();
        let mut door = cell(Kind::Door, 0.3);
        door.heat = 5.0;
        world.set([-1, 0, 0], door);
        world.set([-1, 2, 4], air());
        let mut sky = cell(Kind::Sky, 0.0);
        sky.heat = 7.0;
        world.set([-2, 2, 4], sky);
        assert!(run(&world, vec![[1, 0, 1]], CAP).sources.is_empty());
    }

    #[test]
    fn a_big_cave_is_capped() {
        let mut world = TestWorld::boxed([40, 40, 40], 0.6, 0.6);
        let mut burner = air();
        burner.heat = 100.0;
        world.set([3, 0, 0], burner);
        let found = run(&world, vec![[0, 0, 0]], 1000);
        assert!(found.capped);
        assert_eq!((found.cells, found.members.len()), (1000, 1000));
        assert_eq!(found.sources, vec![([3, 0, 0], 100.0)]);
        assert!(found.members.contains(found.center));
    }

    #[test]
    fn an_endless_dark_is_capped() {
        let mut world = TestWorld::empty();
        world.sky_above(false);
        let found = run(&world, vec![[0, 0, 0]], 100);
        assert!(found.capped);
        assert_eq!(found.cells, 100);
    }

    #[test]
    fn a_room_of_exactly_the_cap_is_complete() {
        let found = run(&greenhouse(), vec![[1, 0, 1]], 405);
        assert!(!found.capped);
        assert_eq!(found.cells, 405);
        assert!(run(&greenhouse(), vec![[1, 0, 1]], 404).capped);
    }

    #[test]
    fn an_unloaded_chunk_is_a_blank_border() {
        let mut world = TestWorld::boxed([32, 4, 4], 1.0, 0.3);
        world.unload([1, 0]);
        let found = run(&world, vec![[0, 0, 0]], CAP);
        assert_eq!((found.cells, found.openings), (256, 0));
        // Floor, ceiling, two long sides and one end of the loaded half.
        close(found.loss, 64.0 * 0.3 + 64.0 + 128.0 + 16.0);
        assert_eq!(found.unloaded, vec![[1, 0]]);
    }

    #[test]
    fn a_furnace_in_the_wall_counts_once() {
        let mut world = greenhouse();
        let mut furnace = wall(0.6);
        furnace.heat = 1500.0;
        world.set([2, 0, 2], furnace);
        let found = run(&world, vec![[1, 0, 1]], CAP);
        assert_eq!(found.cells, 404);
        assert_eq!(found.sources, vec![([2, 0, 2], 1500.0)]);
    }

    #[test]
    fn unusable_seeds_give_an_empty_room() {
        let mut world = greenhouse();
        world.set([0, 0, 0], cell(Kind::Door, 0.3));
        world.unload([5, 5]);
        let seeds = vec![[-1, 0, 0], [0, 0, 0], [80, 0, 80]];
        let found = run(&world, seeds, CAP);
        assert_eq!((found.cells, found.openings, found.loss), (0, 0, 0.0));
        assert!(found.members.is_empty() && found.unloaded.is_empty() && !found.capped);
        assert_eq!(run(&world, Vec::new(), CAP).cells, 0);
    }

    #[test]
    fn a_wall_seed_is_skipped_and_the_rest_flood_one_volume() {
        let seeds = vec![[-1, 0, 0], [1, 0, 1], [1, 0, 1], [7, 3, 7]];
        let found = run(&greenhouse(), seeds, CAP);
        assert_eq!((found.cells, found.openings), (405, 0));
        close(found.loss, 285.3);
        assert_eq!(found.center, [4, 2, 4]);
    }

    #[test]
    fn negative_coordinates_cross_a_section_border() {
        let mut world = TestWorld::empty();
        world.add_box([-20, -18, -19], [8, 4, 6], 1.0, 0.3);
        let found = run(&world, vec![[-13, -15, -14]], CAP);
        assert_eq!((found.cells, found.openings), (192, 0));
        close(found.loss, 48.0 * 0.3 + 48.0 + 2.0 * 32.0 + 2.0 * 24.0);
        assert!(found.members.contains([-20, -18, -19]));
        assert!(found.members.contains([-13, -15, -14]));
        assert!(!found.members.contains([-21, -18, -19]));
        for a in 0..3 {
            let mean = [-16.5, -16.5, -16.5][a];
            assert!(
                (found.center[a] as f32 - mean).abs() <= 1.0,
                "{:?}",
                found.center
            );
        }
        // x, y and z each cross a border: eight sections.
        let sections: Vec<_> = found.members.sections().collect();
        assert_eq!(sections.len(), 8);
        let bits: u32 = sections
            .iter()
            .flat_map(|(_, map)| map.iter())
            .map(|word| word.count_ones())
            .sum();
        assert_eq!(bits, 192);
    }

    #[test]
    fn a_set_takes_each_cell_once() {
        let mut set = CellSet::default();
        assert!(set.is_empty());
        assert!(set.insert([-1, -1, -1]));
        assert!(set.insert([0, 0, 0]));
        assert!(!set.insert([-1, -1, -1]));
        assert_eq!(set.len(), 2);
        assert!(set.contains([0, 0, 0]) && !set.contains([0, -1, 0]));
        // Bit index in a section is y·256 + z·16 + x.
        let mut set = CellSet::default();
        set.insert([-13, 18, 37]);
        let (section, map) = set.sections().next().expect("one section");
        assert_eq!(section, [-1, 1, 2]);
        let bit = 2 * 256 + 5 * 16 + 3;
        assert_eq!(map[bit / 64], 1 << (bit % 64));
    }

    #[test]
    fn the_centre_of_a_ring_is_one_of_its_cells() {
        let mut world = TestWorld::boxed([40, 1, 40], 0.6, 0.6);
        for x in 1..39 {
            for z in 1..39 {
                world.set([x, 0, z], wall(0.6));
            }
        }
        let found = run(&world, vec![[0, 0, 0]], CAP);
        assert_eq!(found.cells, 156);
        assert!(found.members.contains(found.center), "{:?}", found.center);
    }

    #[test]
    fn the_centre_does_not_depend_on_the_seed() {
        // The middle section is empty and two of the others are equally near to the mean.
        let mut world = TestWorld::boxed([47, 1, 47], 0.6, 0.6);
        for x in 1..46 {
            for z in 1..46 {
                world.set([x, 0, z], wall(0.6));
            }
        }
        let centers = [[0, 0, 0], [46, 0, 0], [0, 0, 46], [46, 0, 46]]
            .map(|seed| run(&world, vec![seed], CAP).center);
        assert_eq!(centers, [centers[0]; 4]);
    }

    #[test]
    fn a_spent_search_finds_nothing() {
        let world = greenhouse();
        for cap in [CAP, 100] {
            let mut search = Search::new(vec![[1, 0, 1]], cap);
            assert!(search.step(&world, u32::MAX).is_some_and(|f| f.cells > 0));
            let found = search.step(&world, u32::MAX).expect("still finished");
            assert_eq!((found.cells, found.openings, found.capped), (0, 0, false));
            assert_eq!((found.loss, found.loss_k), (0.0, 0.0));
            assert!(found.members.is_empty() && found.sources.is_empty());
        }
    }

    #[test]
    fn a_merge_tells_which_cells_are_new() {
        let mut set = CellSet::default();
        set.insert([1, 0, 0]);
        let mut map = Box::new([0; WORDS]);
        map[0] = 0b110;
        let (fresh, new) = set.merge([0, 0, 0], map.clone());
        assert_eq!((fresh[0], new, set.len()), (0b100, false, 2));
        let (fresh, new) = set.merge([0, -1, 0], map);
        assert_eq!((fresh[0], new, set.len()), (0b110, true, 4));
        assert!(set.contains([2, 0, 0]) && set.contains([2, -16, 0]));
        assert!(set.in_chunk([0, 0]) && !set.in_chunk([1, 0]));
    }

    #[test]
    fn a_section_is_found_by_its_position() {
        let mut set = CellSet::default();
        set.insert([-1, 0, 17]);
        set.insert([5, 0, 0]);
        let map = set.section([-1, 0, 1]).expect("a section with a cell");
        assert_eq!(map[0], 1 << (16 + 15));
        assert!(map[1..].iter().all(|&word| word == 0));
        assert!(set.section([1, 0, 1]).is_none());
    }

    #[test]
    fn steps_give_the_same_room_as_one_run() {
        let mut world = greenhouse();
        world.add_box([10, 0, 0], [20, 5, 9], 1.0, 0.3);
        world.set([9, 0, 4], air());
        world.set([-1, 2, 4], air());
        world.set([4, 5, 4], cell(Kind::Door, 0.3));
        let mut furnace = wall(0.6);
        furnace.heat = 1500.0;
        world.set([2, 0, 2], furnace);
        world.unload([1, 0]);
        let seeds = vec![[1, 0, 1], [3, 0, 3]];

        let whole = run(&world, seeds.clone(), CAP);
        let mut search = Search::new(seeds, CAP);
        let mut portions = 1;
        let stepped = loop {
            match search.step(&world, 7) {
                Some(found) => break found,
                None => portions += 1,
            }
        };
        assert!(portions >= whole.cells / 7, "{portions} portions");
        assert_eq!(stepped.cells, whole.cells);
        assert_eq!(stepped.openings, whole.openings);
        assert_eq!(stepped.loss, whole.loss);
        assert_eq!(stepped.loss_k, whole.loss_k);
        assert_eq!(stepped.center, whole.center);
        assert_eq!(stepped.sources, whole.sources);
        assert_eq!(stepped.doors, whole.doors);
        assert_eq!(stepped.unloaded, whole.unloaded);
        assert_eq!(stepped.capped, whole.capped);
        let maps = |f: &Found| -> Vec<(Pos, [u64; WORDS])> {
            f.members.sections().map(|(at, map)| (at, *map)).collect()
        };
        assert_eq!(maps(&stepped), maps(&whole));
    }

    #[test]
    #[ignore = "a measurement, run with --release"]
    fn search_cost() {
        let world = TestWorld::boxed([64, 16, 64], 0.6, 0.6);
        let (mut total, mut slowest, mut last) = (Duration::ZERO, Duration::ZERO, Duration::ZERO);
        let (mut cells, mut worst) = (0u64, Vec::new());
        for _ in 0..20 {
            let mut search = Search::new(vec![[1, 1, 1]], CAP);
            let mut round = Duration::ZERO;
            loop {
                let start = Instant::now();
                let found = search.step(&world, 256);
                let took = start.elapsed();
                total += took;
                round = round.max(took);
                if let Some(found) = found {
                    cells += u64::from(found.cells);
                    last = last.max(took);
                    break;
                }
            }
            slowest = slowest.max(round);
            worst.push(round);
        }
        worst.sort();
        println!(
            "{} ns per cell; portion of 256: slowest {slowest:?}, median slowest of a search {:?}, slowest last {last:?}",
            total.as_nanos() / u128::from(cells),
            worst[worst.len() / 2],
        );
    }
}
