use std::cell::Cell as Counter;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use super::*;
use crate::search::{Blocks, CellSet, Kind, Search};
use crate::test_world::{TestWorld, air, cell, wall};

const CAP: u32 = 500_000;
pub(super) const BURNER: f32 = 8000.0;
/// Balance of a glass greenhouse 9×5×9 on dirt.
pub(super) const GLASS: f32 = 285.3;

/// Counts how often the world is read: no reads means no search.
pub(super) struct Watched<W> {
    pub(super) world: W,
    reads: Counter<u32>,
}

impl<W: Blocks> Blocks for Watched<W> {
    fn cell(&self, p: Pos) -> Cell {
        self.reads.set(self.reads.get() + 1);
        self.world.cell(p)
    }

    fn depth_k(&self, p: Pos) -> f32 {
        self.world.depth_k(p)
    }
}

/// A server with one dimension: every tick the changes, then the search, balance every 20 ticks.
pub(super) struct Game<W = TestWorld> {
    pub(super) now: i64,
    pub(super) world: Watched<W>,
    pub(super) rooms: Rooms,
    outside: f32,
    /// Whether the weather outside is known; else it is only guessed, and guessed wrong.
    pub(super) is_known: bool,
    /// Rooms that `balance` has time for in a tick; `None` steps all of them every 20 ticks.
    steps: Option<u32>,
    /// Search work allowed per tick, in lots of `lot` units.
    units: u32,
    lot: u32,
    pub(super) notices: Vec<Notice>,
}

impl<W: Blocks> Game<W> {
    fn with(world: W, rooms: Rooms) -> Self {
        Game {
            now: 1000,
            world: Watched {
                world,
                reads: Counter::new(0),
            },
            rooms,
            outside: -8.0,
            is_known: true,
            steps: None,
            units: u32::MAX,
            lot: 256 / super::work::FLOOD,
            notices: Vec::new(),
        }
    }

    fn weather(&self) -> Weather {
        Weather {
            known: self.is_known.then_some(self.outside),
            guess: if self.is_known { self.outside } else { 30.0 },
        }
    }

    /// Returns how many units of work were done.
    fn search(&mut self) -> u32 {
        let (mut used, units) = (0, self.units.saturating_mul(self.lot));
        let weather = self.weather();
        self.rooms.search(self.now, &self.world, &weather, &mut || {
            used += 1;
            used <= units
        });
        self.notices.extend(self.rooms.notices());
        used.min(units)
    }

    pub(super) fn balance(&mut self) {
        let weather = self.weather();
        match self.steps {
            None => self.rooms.balance_all(self.now, &weather),
            Some(mut left) => self.rooms.balance(self.now, &weather, &mut || {
                let has_time = left > 0;
                left = left.saturating_sub(1);
                has_time
            }),
        }
        self.notices.extend(self.rooms.notices());
    }

    fn tick(&mut self) -> u32 {
        self.now += 1;
        let used = self.search();
        if self.steps.is_some() || self.now % 20 == 0 {
            self.balance();
        }
        used
    }

    pub(super) fn ticks(&mut self, n: u32) -> u32 {
        (0..n).map(|_| self.tick()).sum()
    }

    /// Ticks without balance, so that temperatures stay put.
    pub(super) fn searches(&mut self, n: u32) {
        for _ in 0..n {
            self.now += 1;
            self.search();
        }
    }

    pub(super) fn room(&self, p: Pos) -> Room {
        self.find(p)
            .unwrap_or_else(|| panic!("no room at {p:?}: {:?}", self.rooms.at(p)))
    }

    fn find(&self, p: Pos) -> Option<Room> {
        match self.rooms.at(p) {
            Heated::Room(room) => Some(room.clone()),
            _ => None,
        }
    }

    fn reads(&self) -> u32 {
        self.world.reads.replace(0)
    }

    /// `Appeared` and `Gone` since the last call.
    fn births(&mut self) -> Vec<Notice> {
        self.notices.extend(self.rooms.notices());
        let mut all = std::mem::take(&mut self.notices);
        all.retain(|n| matches!(n, Notice::Appeared(_) | Notice::Gone(_)));
        all
    }
}

impl Game {
    fn new(world: TestWorld) -> Self {
        Self::with(world, Rooms::new(CAP))
    }

    pub(super) fn set(&mut self, p: Pos, new: Cell) {
        let old = self.world.world.cell(p);
        self.world.world.set(p, new);
        self.rooms.block_changed(self.now, p, old, new);
    }

    pub(super) fn light(&mut self, p: Pos, heat: f32) {
        let mut cell = self.world.world.cell(p);
        cell.heat = heat;
        self.set(p, cell);
    }

    pub(super) fn unload(&mut self, chunk: [i32; 2]) {
        self.world.world.unload(chunk);
        self.rooms.chunk_unloaded(self.now, chunk);
    }

    pub(super) fn load(&mut self, chunk: [i32; 2]) {
        self.world.world.load(chunk);
        self.rooms.chunk_loaded(self.now, chunk);
    }
}

fn glass(min: Pos) -> TestWorld {
    let mut world = TestWorld::empty();
    world.add_box(min, [9, 5, 9], 1.0, 0.3);
    world
}

/// A greenhouse with a burner at [4, 0, 4], found and at its outdoor temperature.
pub(super) fn heated_greenhouse() -> Game {
    let mut game = Game::new(glass([0, 0, 0]));
    game.light([4, 0, 4], BURNER);
    game.searches(11);
    game
}

/// Two greenhouses with one glass wall between them, at x = 9.
fn twins() -> TestWorld {
    let mut world = glass([0, 0, 0]);
    world.add_box([10, 0, 0], [9, 5, 9], 1.0, 0.3);
    world
}

fn furnace(heat: f32) -> Cell {
    Cell { heat, ..wall(0.6) }
}

fn door(loss: f32) -> Cell {
    cell(Kind::Door, loss)
}

fn burner(heat: f32) -> Cell {
    Cell { heat, ..air() }
}

fn saved(now: i64, temp: f32, heat: f32, center: Pos, sources: Vec<Pos>) -> SavedRoom {
    SavedRoom {
        tick: now,
        temp,
        cells: 405,
        loss: GLASS,
        depth_k: 1.0,
        heat,
        center,
        sources,
        fed: Vec::new(),
        past: Vec::new(),
    }
}

/// The step of the design.
fn stepped(temp: f32, outside: f32, heat: f32, loss: f32, cells: u32, ticks: i64) -> f32 {
    let equal = (outside + heat / loss).min(outside.max(40.0));
    let part = (-(ticks as f64) / 20.0 * f64::from(loss) / (90.0 * f64::from(cells))).exp();
    equal + (temp - equal) * part as f32
}

#[track_caller]
pub(super) fn close(a: f32, b: f32, by: f32) {
    assert!((a - b).abs() <= by, "{a} is not {b}");
}

// The balance.

#[test]
fn a_kindled_burner_warms_a_greenhouse() {
    let mut game = heated_greenhouse();
    let new = game.room([0, 0, 0]);
    assert_eq!((new.cells, new.heat, new.temp), (405, BURNER, -8.0));
    close(new.loss, GLASS, 0.1);
    assert_eq!(new.depth_k, 1.0);
    game.ticks(24_000);
    close(game.room([8, 4, 8]).temp, 20.0, 0.3);
    close(game.room([8, 4, 8]).equilibrium(-8.0), 20.0, 0.1);
    assert!(matches!(game.rooms.at([9, 0, 0]), Heated::None));
}

#[test]
fn many_short_steps_equal_a_long_one() {
    // The stone hall needs 800 s to get near its equilibrium, the greenhouse is there long before.
    let hall = || TestWorld::boxed([64, 16, 64], 0.6, 0.6);
    let house = || glass([0, 0, 0]);
    for world in [hall as fn() -> TestWorld, house] {
        let [short, long] = [1200, 1].map(|steps| {
            let mut game = Game::new(world());
            game.light([4, 0, 4], BURNER);
            game.searches(11);
            for _ in 0..steps {
                game.now += 24_000 / steps;
                game.balance();
            }
            game.room([0, 0, 0]).temp
        });
        close(short, long, 0.05);
        assert!(short > -8.0);
    }
}

#[test]
fn it_never_passes_forty() {
    for (outside, warmest) in [(-8.0, 40.0), (45.0, 45.0)] {
        let mut game = Game::new(glass([0, 0, 0]));
        game.outside = outside;
        game.light([4, 0, 4], 160_000.0);
        game.ticks(24_000);
        close(game.room([0, 0, 0]).temp, warmest, 0.01);
    }
}

#[test]
fn a_dead_burner_lets_the_room_cool_and_go() {
    let mut game = heated_greenhouse();
    game.ticks(24_000);
    let warm = game.room([0, 0, 0]);
    assert_eq!(game.births(), [Notice::Appeared(warm.id)]);
    game.rooms.source(game.now, [4, 0, 4], 0.0);
    assert_eq!(game.room([0, 0, 0]).heat, 0.0);
    game.ticks(2000);
    let cooler = game.room([0, 0, 0]);
    assert_eq!(cooler.id, warm.id);
    assert!(cooler.temp < warm.temp - 5.0 && cooler.temp > -7.5);
    game.ticks(20_000);
    assert_eq!(game.births(), [Notice::Gone(warm.id)]);
    assert!(matches!(game.rooms.at([0, 0, 0]), Heated::None));
    // Lit again, the same burner makes a new room.
    game.rooms.source(game.now, [4, 0, 4], BURNER);
    game.world.world.set([4, 0, 4], burner(BURNER));
    game.ticks(11);
    assert_eq!(game.births(), [Notice::Appeared(game.room([0, 0, 0]).id)]);
}

#[test]
fn a_change_of_one_degree_is_told_once() {
    let mut game = heated_greenhouse();
    game.births();
    game.ticks(12_000);
    let id = game.room([0, 0, 0]).id;
    let mut last = -8.0;
    assert!(!game.notices.is_empty());
    for notice in &game.notices {
        let &Notice::Changed { id: of, from, to } = notice else {
            panic!("{notice:?}")
        };
        assert_eq!((of, from), (id, last));
        assert!(to - from >= 1.0);
        last = to;
    }
    assert!(game.room([0, 0, 0]).temp - last < 1.0);
}

#[test]
fn a_tight_room_still_leaks_a_little() {
    // Nothing is lost through these walls: G counts as 0.3.
    let mut game = Game::new(TestWorld::boxed([2, 2, 2], 0.0, 0.0));
    game.light([0, 0, 0], 3.0);
    game.searches(11);
    game.now += 10_000_000;
    game.balance();
    close(game.room([1, 1, 1]).temp, 2.0, 0.01);
}

#[test]
fn the_ground_around_softens_the_weather() {
    let mut world = glass([0, 0, 0]);
    world.set_depth_k(0.25);
    let mut game = Game::new(world);
    game.light([4, 0, 4], BURNER);
    game.searches(11);
    let room = game.room([0, 0, 0]);
    close(room.depth_k, 0.25, 1e-5);
    let asked = Counter::new(None);
    game.now += 20;
    game.rooms.balance_all(game.now, &|center: Pos, k: f32| {
        asked.set(Some((center, k)));
        0.0
    });
    assert_eq!(asked.get(), Some((room.center, room.depth_k)));
}

// Steps in portions.

/// `n` small heated rooms in a row, all just found.
fn row_of_rooms(n: i32) -> Game {
    let mut world = TestWorld::empty();
    for i in 0..n {
        world.add_box([i * 4, 0, 0], [2, 2, 2], 1.0, 1.0);
    }
    let mut game = Game::new(world);
    for i in 0..n {
        game.light([i * 4, 0, 0], 100.0);
    }
    game.searches(12);
    game
}

/// Balances one tick with time for `lots` rooms; which ones had a step.
fn stepped_rooms(game: &mut Game, outside: &dyn Outside, lots: u32) -> Vec<u32> {
    game.now += 1;
    let mut asked = 0;
    game.rooms.balance(game.now, outside, &mut || {
        asked += 1;
        asked <= lots
    });
    let numbers = game.rooms.store.iter().map(|(numbers, _)| numbers);
    let moved = numbers.filter(|numbers| numbers.tick == game.now);
    moved.map(|numbers| numbers.room.id).collect()
}

const COLD: &dyn Outside = &|_: Pos, _: f32| -8.0f32;

#[test]
fn every_room_has_a_step_in_twenty_ticks_and_no_tick_has_all() {
    let mut game = row_of_rooms(200);
    let mut steps: HashMap<u32, Vec<i64>> = HashMap::new();
    // Some were due already when they were found.
    for _ in 0..20 {
        stepped_rooms(&mut game, COLD, u32::MAX);
    }
    for _ in 0..60 {
        let rooms = stepped_rooms(&mut game, COLD, u32::MAX);
        assert_eq!(rooms.len(), 10);
        for id in rooms {
            steps.entry(id).or_default().push(game.now);
        }
    }
    assert_eq!(steps.len(), 200);
    for ticks in steps.values() {
        assert_eq!(ticks.len(), 3);
        assert!(ticks.windows(2).all(|pair| pair[1] - pair[0] == 20));
    }
}

#[test]
fn a_room_is_put_off_for_one_round_at_most() {
    let mut game = row_of_rooms(200);
    let start = game.now;
    let mut last: HashMap<u32, i64> = HashMap::new();
    for _ in 0..200 {
        for id in stepped_rooms(&mut game, COLD, 0) {
            let before = last.insert(id, game.now).unwrap_or(start);
            assert!(game.now - before <= 40, "{} ticks", game.now - before);
        }
    }
    assert_eq!(last.len(), 200);
    for _ in 0..20 {
        stepped_rooms(&mut game, COLD, u32::MAX);
    }
    // After a long time without ticks, not all in one either.
    game.now += 10_000;
    assert!(stepped_rooms(&mut game, COLD, 0).is_empty());
}

#[test]
fn portions_make_no_difference_to_a_room() {
    let mut portions = row_of_rooms(50);
    let mut starved = row_of_rooms(50);
    let mut together = row_of_rooms(50);
    for _ in 0..400 {
        stepped_rooms(&mut portions, COLD, u32::MAX);
        stepped_rooms(&mut starved, COLD, 0);
        together.now += 1;
    }
    for game in [&mut portions, &mut starved, &mut together] {
        game.balance();
    }
    for i in 0..50 {
        let [a, b, c] = [&portions, &starved, &together].map(|g| g.room([i * 4, 0, 0]).temp);
        close(a, c, 0.001);
        close(b, c, 0.001);
        assert!(a > -7.0);
    }
}

/// The weather outside, known or not yet.
struct Weather {
    known: Option<f32>,
    guess: f32,
}

impl Outside for Weather {
    fn known(&self, _: Pos, _: f32) -> Option<f32> {
        self.known
    }

    fn guess(&self, _: Pos, _: f32) -> f32 {
        self.guess
    }
}

#[test]
fn a_room_keeps_the_last_weather_until_the_new_one_is_known() {
    let mut game = heated_greenhouse();
    let expected = game.room([0, 0, 0]);
    let from = game.rooms.store.iter().next().expect("a room").0.tick;
    let unknown = Weather {
        known: None,
        guess: 30.0,
    };
    for _ in 0..100 {
        stepped_rooms(&mut game, &unknown, u32::MAX);
    }
    game.rooms.balance_all(game.now, &unknown);
    let ticks = game.now - from;
    let kept = stepped(expected.temp, -8.0, BURNER, expected.loss, 405, ticks);
    close(game.room([0, 0, 0]).temp, kept, 0.01);
}

#[test]
fn a_new_room_starts_with_a_guess() {
    let mut game = Game::new(glass([0, 0, 0]));
    game.light([4, 0, 4], BURNER);
    let unknown = Weather {
        known: None,
        guess: 12.0,
    };
    game.now += 10;
    game.rooms
        .search(game.now, &game.world, &unknown, &mut || true);
    assert_eq!(game.room([0, 0, 0]).temp, 12.0);
}

#[test]
fn a_room_that_was_away_waits_for_the_weather() {
    let mut game = border_greenhouse();
    let before = game.room([-4, 0, 0]);
    let from = game.now - game.now % 20;
    game.unload([-1, 0]);
    game.now += 24_000;
    game.load([-1, 0]);
    let mut weather = Weather {
        known: None,
        guess: 30.0,
    };
    for _ in 0..100 {
        stepped_rooms(&mut game, &weather, u32::MAX);
    }
    assert_eq!(game.room([-4, 0, 0]), before);
    weather.known = Some(0.0);
    game.rooms.balance_all(game.now, &weather);
    let after = game.room([-4, 0, 0]).temp;
    close(
        after,
        stepped(before.temp, 0.0, BURNER, before.loss, 405, game.now - from),
        0.01,
    );
}

#[test]
fn a_room_that_was_away_waits_for_the_weather_before_a_search_too() {
    for by_a_neighbour in [false, true] {
        let mut game = border_greenhouse();
        let before = game.room([-4, 0, 0]);
        let from = game.rooms.save(game.now)[0].tick;
        if by_a_neighbour {
            // A room next door that is about to be joined with it.
            game.world.world.add_box([6, 0, 0], [3, 5, 9], 1.0, 0.3);
            game.light([7, 0, 4], BURNER);
            game.searches(11);
            game.room([7, 0, 4]);
        }
        game.unload([-1, 0]);
        game.now += 24_000;
        game.is_known = false;
        game.load([-1, 0]);
        if by_a_neighbour {
            game.world.world.set([5, 0, 4], air());
            let key = game.rooms.store.find([7, 0, 4]).expect("a room");
            let at = Wait::at(game.now);
            game.rooms.dirty(key, Some([5, 0, 4]), at);
        } else {
            game.set([0, 0, 1], wall(1.0));
        }
        game.searches(100);
        assert_eq!(game.room([-4, 0, 0]).temp, before.temp);
        game.is_known = true;
        game.searches(20);
        let room = game.room([-4, 0, 0]);
        if !by_a_neighbour {
            let ticks = game.now - from;
            let expected = stepped(before.temp, -8.0, BURNER, before.loss, 405, ticks);
            close(room.temp, expected, 0.2);
        }
        assert!(room.temp < 25.0, "{room:?}");
        assert_eq!(room.cells, if by_a_neighbour { 541 } else { 404 });
    }
}

#[test]
fn a_room_that_was_away_does_not_wait_for_the_weather_for_ever() {
    let mut game = border_greenhouse();
    for _ in 0..2 {
        // The second time away it waits as long as the first.
        game.unload([-1, 0]);
        game.searches(500);
        game.is_known = false;
        game.load([-1, 0]);
        let old = game.world.world.cell([0, 0, 1]);
        let new = if old.kind == Kind::Open {
            wall(1.0)
        } else {
            air()
        };
        let cells = game.room([-4, 0, 0]).cells;
        game.set([0, 0, 1], new);
        game.searches(WEATHER_WAIT as u32 - 10);
        assert_eq!(game.room([-4, 0, 0]).cells, cells);
        game.searches(40);
        assert_ne!(game.room([-4, 0, 0]).cells, cells);
        game.is_known = true;
        game.ticks(40);
    }
}

// Heat and doors change without a search.

#[test]
fn a_flickering_burner_costs_no_search() {
    let mut game = heated_greenhouse();
    game.ticks(4000);
    game.births();
    game.reads();
    for n in 0..200 {
        let heat = [0.0, BURNER, 2.0 * BURNER][n % 3];
        game.light([4, 0, 4], heat);
        assert_eq!(game.room([0, 0, 0]).heat, heat);
        assert_eq!(game.ticks(7), 0);
    }
    assert_eq!(game.reads(), 0);
    assert_eq!(game.births(), []);
}

#[test]
fn opening_a_door_costs_heat_without_a_search() {
    let mut world = glass([0, 0, 0]);
    world.set([-1, 0, 4], door(0.3));
    let mut game = Game::new(world);
    game.light([4, 0, 4], BURNER);
    game.searches(11);
    let before = game.room([0, 0, 0]);
    game.set([-1, 0, 4], door(8.0));
    close(game.room([0, 0, 0]).loss, before.loss + 7.7, 0.01);
    assert_eq!(game.ticks(100), 0);
    game.set([-1, 0, 4], door(0.3));
    close(game.room([0, 0, 0]).loss, before.loss, 0.01);
    assert_eq!(game.ticks(100), 0);
}

#[test]
fn a_door_between_two_rooms_counts_for_both() {
    let mut world = twins();
    world.set([9, 0, 4], door(0.3));
    let mut game = Game::new(world);
    game.light([4, 0, 4], BURNER);
    game.light([14, 0, 4], BURNER);
    game.searches(11);
    let before = [game.room([0, 0, 0]).loss, game.room([10, 0, 0]).loss];
    game.set([9, 0, 4], door(8.0));
    close(game.room([0, 0, 0]).loss, before[0] + 7.7, 0.01);
    close(game.room([10, 0, 0]).loss, before[1] + 7.7, 0.01);
}

#[test]
fn a_new_burner_in_a_known_room_needs_no_flood() {
    let mut game = heated_greenhouse();
    game.births();
    game.reads();
    game.light([1, 0, 1], 1000.0);
    game.ticks(1);
    assert_eq!(game.room([0, 0, 0]).heat, BURNER + 1000.0);
    game.ticks(50);
    assert!(game.reads() < 10);
    assert_eq!(game.births(), []);
}

// When a search starts, and how much of it a tick does.

#[test]
fn quiet_waits_ten_ticks_and_never_more_than_forty() {
    let mut game = heated_greenhouse();
    game.reads();
    game.set([-1, 2, 4], air());
    game.ticks(9);
    // Only a glance at the column under the block.
    assert!(game.reads() < 5);
    assert_eq!(game.room([0, 0, 0]).openings, 0);
    game.ticks(1);
    assert_eq!(game.room([0, 0, 0]).openings, 1);

    game.reads();
    let start = game.now;
    while game.now < start + 39 {
        let holes = [air(), wall(1.0)];
        game.set([-1, 3, 4], holes[(game.now - start) as usize % 2]);
        game.tick();
    }
    // The column under the changed block is looked at, nothing is flooded.
    assert!(game.reads() < 100);
    assert_eq!(game.room([0, 0, 0]).openings, 1);
    game.set([-1, 3, 4], air());
    game.tick();
    assert_eq!(game.room([0, 0, 0]).openings, 2);
}

#[test]
fn building_without_pause_still_updates() {
    let mut game = Game::new(TestWorld::boxed([64, 16, 64], 0.6, 0.6));
    game.light([4, 0, 4], BURNER);
    game.searches(11);
    let before = game.room([0, 0, 0]);
    assert_eq!(before.cells, 65_536);
    game.units = 1;
    let mut updates = 0;
    let mut loss = before.loss;
    for n in 0..400 {
        // One more pane of glass in the stone wall.
        game.set([-1, n / 64, n % 64], wall(1.0));
        game.tick();
        let now = game.room([0, 0, 0]).loss;
        updates += u32::from(now != loss);
        loss = now;
    }
    assert!(updates >= 1);
    // And it is all there once the building stops.
    game.ticks(700);
    close(game.room([0, 0, 0]).loss, before.loss + 400.0 * 0.4, 0.5);
    assert_eq!(game.births(), [Notice::Appeared(before.id)]);
}

#[test]
fn a_huge_building_site_does_not_starve_a_small_room() {
    let mut world = TestWorld::boxed([64, 16, 64], 0.6, 0.6);
    world.add_box([100, 0, 0], [9, 5, 9], 1.0, 0.3);
    let mut game = Game::new(world);
    game.light([4, 0, 4], BURNER);
    game.light([104, 0, 4], BURNER);
    game.searches(11);
    game.units = 1;
    let mut waited = Vec::new();
    for n in 0..3000 {
        game.set(
            [-1, n / 64 % 16, n % 64],
            wall([1.0, 0.6][n as usize / 1024 % 2]),
        );
        if n % 1000 == 500 {
            game.set([99, n / 1000, 4], air());
            let openings = game.room([100, 0, 0]).openings;
            waited.push((game.now, openings, None));
        }
        game.tick();
        if let Some((since, openings, done @ None)) = waited.last_mut()
            && game.room([100, 0, 0]).openings > *openings
        {
            *done = Some(game.now - *since);
        }
    }
    assert_eq!(waited.len(), 3);
    for (_, _, took) in waited {
        // At most one search of the hall comes first.
        assert!(took.is_some_and(|t| t < 350), "{took:?}");
    }
}

#[test]
fn a_recheck_steps_aside_for_a_dirty_room() {
    let mut world = TestWorld::boxed([64, 16, 64], 0.6, 0.6);
    world.add_box([100, 0, 0], [9, 5, 9], 1.0, 0.3);
    let mut game = Game::new(world);
    game.light([4, 0, 4], BURNER);
    game.searches(11);
    game.now += 6000;
    game.light([104, 0, 4], BURNER);
    game.searches(11);
    let hall = game.room([0, 0, 0]);
    game.births();
    game.now += 6000;
    game.units = 1;
    game.reads();
    game.searches(50);
    assert!(game.reads() > 10_000, "the hall is being rechecked");
    game.set([99, 2, 4], air());
    game.searches(20);
    assert_eq!(game.room([100, 0, 0]).openings, 1);
    // The recheck goes on where it stopped and changes nothing.
    game.searches(400);
    let again = game.room([0, 0, 0]);
    assert_eq!(
        (again.id, again.cells, again.loss),
        (hall.id, hall.cells, hall.loss)
    );
    assert_eq!(game.births(), []);
    assert_eq!(game.search(), 0);
}

#[test]
fn nothing_is_done_when_there_is_no_time() {
    let mut game = Game::new(glass([0, 0, 0]));
    game.units = 0;
    game.light([4, 0, 4], BURNER);
    game.set([-1, 2, 4], air());
    game.ticks(100);
    assert_eq!(game.reads(), 0);
    assert!(matches!(game.rooms.at([0, 0, 0]), Heated::None));
    assert_eq!(game.births(), []);
    game.units = u32::MAX;
    game.tick();
    assert_eq!(game.room([0, 0, 0]).openings, 1);
}

#[test]
fn an_idle_world_asks_for_no_time() {
    let mut game = heated_greenhouse();
    assert_eq!(game.room([0, 0, 0]).heat, BURNER);
    game.reads();
    assert_eq!(game.ticks(5000), 0);
    assert_eq!(game.reads(), 0);
}

#[test]
fn a_recheck_finds_what_no_event_told() {
    let mut game = heated_greenhouse();
    game.births();
    game.world.world.set([-1, 2, 4], air());
    let id = game.room([0, 0, 0]).id;
    game.ticks(11_980);
    assert_eq!(game.room([0, 0, 0]).openings, 0);
    game.ticks(20);
    let room = game.room([0, 0, 0]);
    assert_eq!((room.id, room.openings), (id, 1));
    assert_eq!(game.births(), []);
    // The next one finds nothing new.
    game.ticks(11_980);
    game.reads();
    assert!(game.ticks(40) > 0);
    let again = game.room([0, 0, 0]);
    assert_eq!((again.id, again.loss, again.cells), (id, room.loss, 406));
    assert_eq!(game.births(), []);
}

#[test]
fn a_change_during_a_search_is_not_lost() {
    let mut world = TestWorld::boxed([64, 16, 64], 0.6, 0.6);
    world.set([-1, 0, 5], door(0.3));
    let mut game = Game::new(world);
    game.light([4, 0, 4], BURNER);
    game.searches(11);
    let stone = game.room([0, 0, 0]).loss;
    game.units = 1;
    for change in [door(8.0), door(0.3)] {
        game.set([-1, 0, 40], wall(1.0));
        game.searches(100);
        // Near the burner, flooded long ago.
        let before = game.room([0, 0, 0]).loss;
        game.set([-1, 0, 5], change);
        close(
            game.room([0, 0, 0]).loss,
            before + change.loss - if change.loss > 1.0 { 0.3 } else { 8.0 },
            0.1,
        );
        game.set([-1, 1, 5], wall(if change.loss > 1.0 { 1.0 } else { 0.6 }));
        game.searches(700);
        assert_eq!(game.search(), 0);
        let expected = if change.loss > 1.0 {
            stone + 0.4 + 7.7 + 0.4
        } else {
            stone + 0.4
        };
        close(game.room([0, 0, 0]).loss, expected, 0.1);
    }
}

#[test]
fn a_change_during_the_first_search_is_not_lost() {
    let mut game = Game::new(TestWorld::boxed([64, 16, 64], 0.6, 0.6));
    game.light([4, 0, 4], BURNER);
    game.units = 1;
    game.searches(100);
    game.set([-1, 0, 4], air());
    game.light([5, 0, 4], 1000.0);
    game.light([4, 0, 4], 500.0);
    game.searches(700);
    let room = game.room([0, 0, 0]);
    assert_eq!((room.openings, room.heat), (1, 1500.0));
}

#[test]
fn a_burner_put_out_during_its_first_search_heats_nothing() {
    let mut game = Game::new(TestWorld::boxed([64, 16, 64], 0.6, 0.6));
    game.light([4, 0, 4], BURNER);
    game.light([5, 0, 4], 1000.0);
    game.units = 1;
    game.searches(100);
    game.light([4, 0, 4], 0.0);
    game.searches(300);
    assert_eq!(game.room([0, 0, 0]).heat, 1000.0);
}

#[test]
fn freeing_a_big_room_is_shared_among_units() {
    // Every other section of a long dark tunnel system: 20 000 cells in 1250 sections.
    let mut world = TestWorld::empty();
    world.add_box([0, 0, 0], [20_000, 1, 1], 0.6, 0.6);
    let mut game = Game::new(world);
    game.light([0, 0, 0], BURNER);
    game.searches(11);
    game.set([10_000, 0, 0], wall(0.6));
    game.searches(9);
    (game.units, game.lot) = (1, 1);
    game.now += 1;
    let mut units = 0;
    while game.room([0, 0, 0]).cells == 20_000 {
        units += game.search();
        assert!(units < 1000);
    }
    let mut after = 0;
    while game.search() > 0 {
        after += 1;
    }
    assert!(after >= 10, "1250 maps freed in {after} units");
    assert_eq!(game.room([0, 0, 0]).cells, 10_000);
    assert_eq!(game.room([19_999, 0, 0]).cells, 9_999);
}

// Joins and splits.

#[test]
fn joined_rooms_mix_by_volume() {
    let mut world = twins();
    // Each burner holds its room just where it is.
    world.set([4, 0, 4], burner(28.0 * GLASS));
    world.set([14, 0, 4], burner(8.0 * GLASS));
    let rooms = Rooms::load(
        CAP,
        vec![
            saved(1000, 20.0, 28.0 * GLASS, [4, 2, 4], vec![[4, 0, 4]]),
            saved(1000, 0.0, 8.0 * GLASS, [14, 2, 4], vec![[14, 0, 4]]),
        ],
    );
    let mut game = Game::with(world, rooms);
    game.searches(11);
    let [a, b] = [game.room([0, 0, 0]), game.room([10, 0, 0])];
    close(a.temp, 20.0, 0.01);
    close(b.temp, 0.0, 0.01);
    game.births();
    game.set([9, 2, 4], air());
    game.searches(10);
    let one = game.room([0, 0, 0]);
    assert_eq!((one.cells, one.id), (811, game.room([10, 0, 0]).id));
    close(one.temp, 9.98, 0.05);
    close(one.heat, 36.0 * GLASS, 0.5);
    let gone = if one.id == a.id { b.id } else { a.id };
    assert_eq!(game.births(), [Notice::Gone(gone)]);
}

#[test]
fn a_cut_off_part_keeps_its_warmth() {
    let mut game = Game::new(glass([0, 0, 0]));
    game.light([1, 0, 1], BURNER);
    game.ticks(24_000);
    let whole = game.room([0, 0, 0]);
    game.births();
    for y in 0..5 {
        for z in 0..9 {
            game.set([5, y, z], wall(0.3));
        }
    }
    game.searches(10);
    let (near, far) = (game.room([0, 0, 0]), game.room([8, 0, 0]));
    assert_eq!((near.cells, far.cells), (225, 135));
    // The bigger part is the old room.
    assert_eq!(near.id, whole.id);
    assert_eq!(game.births(), [Notice::Appeared(far.id)]);
    close(near.temp, whole.temp, 0.1);
    close(far.temp, near.temp, 0.001);
    assert_eq!((near.heat, far.heat), (BURNER, 0.0));
    game.ticks(1200);
    assert!(game.room([8, 0, 0]).temp < far.temp - 5.0);
    game.ticks(24_000);
    assert_eq!(game.births(), [Notice::Gone(far.id)]);
    assert!(game.find([0, 0, 0]).is_some());
}

#[test]
fn the_biggest_part_of_a_cut_room_keeps_its_id() {
    let mut game = heated_greenhouse();
    game.ticks(2000);
    let whole = game.room([0, 0, 0]);
    game.births();
    // The burner ends up in the smaller part.
    for y in 0..5 {
        for z in 0..9 {
            game.set([2, y, z], wall(0.3));
        }
    }
    game.light([4, 0, 4], 0.0);
    game.light([0, 0, 0], BURNER);
    game.searches(10);
    assert_eq!(game.room([8, 0, 0]).id, whole.id);
    let small = game.room([0, 0, 0]);
    assert_eq!((small.cells, small.heat), (90, BURNER));
    assert_eq!(game.births(), [Notice::Appeared(small.id)]);
}

#[test]
fn a_furnace_heats_only_one_room() {
    let mut game = Game::new(twins());
    let burners = [[4, 0, 4], [14, 0, 4]];
    for p in burners {
        game.light(p, BURNER);
    }
    game.ticks(4000);
    for p in burners {
        game.light(p, 0.0);
    }
    game.set([9, 0, 4], furnace(1500.0));
    let sum = |game: &Game| game.room([0, 0, 0]).heat + game.room([10, 0, 0]).heat;
    game.searches(10);
    assert_eq!(sum(&game), 1500.0);
    // Whichever room is searched again, it stays that way.
    for p in [[-1, 2, 2], [19, 2, 2], [9, 3, 3]] {
        let owner = game.room([0, 0, 0]).heat;
        game.set(p, wall(0.6));
        game.searches(10);
        assert_eq!((sum(&game), game.room([0, 0, 0]).heat), (1500.0, owner));
    }
}

#[test]
fn a_furnace_starts_from_its_first_covered_side() {
    // Sky at +x, the greenhouse at −x.
    let mut game = Game::new(glass([0, 0, 0]));
    game.set([9, 0, 4], furnace(1500.0));
    game.searches(11);
    let room = game.room([0, 0, 0]);
    assert_eq!((room.cells, room.heat), (405, 1500.0));
    // Without any covered side it only warms its surroundings.
    game.set([30, 0, 30], furnace(1500.0));
    game.searches(11);
    assert!(matches!(game.rooms.at([30, 0, 30]), Heated::Boost(b) if b == 3.75));
}

#[test]
fn a_broken_wall_furnace_leaves_the_room() {
    let mut game = Game::new(glass([0, 0, 0]));
    game.set([9, 0, 4], furnace(1500.0));
    game.ticks(4000);
    game.set([9, 0, 4], wall(1.0));
    assert_eq!(game.room([0, 0, 0]).heat, 0.0);
    game.ticks(24_000);
    assert!(game.find([0, 0, 0]).is_none());
}

// The sky.

#[test]
fn a_campfire_outdoors_warms_nearby() {
    let mut world = TestWorld::empty();
    for n in 0..10 {
        world.set([100 + n % 2, n / 2, 0], cell(Kind::Sky, 0.0));
    }
    let mut game = Game::new(world);
    let fire = |heat| Cell {
        heat,
        ..cell(Kind::Sky, 0.0)
    };
    game.set([0, 0, 0], fire(1000.0));
    game.search();
    let boost = |game: &Game, p| match game.rooms.at(p) {
        Heated::Boost(b) => b,
        Heated::None => 0.0,
        other => panic!("{other:?}"),
    };
    close(boost(&game, [0, 0, 0]), 2.5, 1e-5);
    close(boost(&game, [0, 0, 3]), 1.25, 1e-5);
    close(boost(&game, [-3, 0, 0]), 1.25, 1e-5);
    close(boost(&game, [2, 1, 2]), 1.25, 1e-5);
    assert_eq!(boost(&game, [0, 6, 0]), 0.0);
    assert_eq!(boost(&game, [4, 4, 4]), 0.0);
    for n in 0..10 {
        game.set([100 + n % 2, n / 2, 0], fire(BURNER));
    }
    game.search();
    assert_eq!(boost(&game, [100, 2, 0]), 15.0);
    // Out again.
    game.set([0, 0, 0], fire(0.0));
    assert_eq!(boost(&game, [0, 0, 0]), 0.0);
    assert_eq!(game.ticks(50), 0);
}

/// An open yard 9×9 with walls of stone on dirt, no roof, and a lit burner in the middle.
fn yard() -> Game {
    let mut world = TestWorld::empty();
    for x in -1..10 {
        for z in -1..10 {
            world.set([x, -1, z], wall(0.3));
            if x < 0 || z < 0 || x > 8 || z > 8 {
                for y in 0..5 {
                    world.set([x, y, z], wall(1.0));
                }
            }
        }
    }
    let mut game = Game::new(world);
    let mut fire = cell(Kind::Sky, 0.0);
    fire.heat = BURNER;
    game.set([4, 0, 4], fire);
    game.searches(11);
    game
}

/// Puts a roof block at height 5, or takes it away: the column below changes without an event.
fn roof(game: &mut Game, x: i32, z: i32, closed: bool) {
    for y in 0..5 {
        let old = game.world.world.cell([x, y, z]);
        let kind = if closed { Kind::Open } else { Kind::Sky };
        game.world.world.set([x, y, z], Cell { kind, ..old });
    }
    let new = if closed {
        wall(1.0)
    } else {
        cell(Kind::Sky, 0.0)
    };
    game.set([x, 5, z], new);
}

#[test]
fn a_roof_over_a_burner_makes_a_room() {
    let mut game = yard();
    assert!(matches!(game.rooms.at([4, 0, 4]), Heated::Boost(_)));
    for x in 0..9 {
        for z in 0..9 {
            roof(&mut game, x, z, true);
        }
    }
    game.searches(10);
    let room = game.room([4, 0, 4]);
    assert_eq!((room.cells, room.openings, room.heat), (405, 0, BURNER));
    close(room.loss, GLASS, 0.1);
}

#[test]
fn a_mended_roof_is_noticed() {
    let mut game = yard();
    for x in 0..9 {
        for z in 0..9 {
            roof(&mut game, x, z, true);
        }
    }
    game.searches(10);
    let id = game.room([4, 0, 4]).id;
    roof(&mut game, 2, 2, false);
    game.searches(11);
    let holed = game.room([4, 0, 4]);
    assert_eq!((holed.cells, holed.openings), (400, 20));
    roof(&mut game, 2, 2, true);
    game.searches(11);
    let mended = game.room([4, 0, 4]);
    assert_eq!((mended.cells, mended.openings, mended.id), (405, 0, id));
    // A hole right above the burner puts it outdoors.
    roof(&mut game, 4, 4, false);
    game.searches(11);
    assert_eq!(game.room([0, 0, 0]).heat, 0.0);
    assert!(matches!(game.rooms.at([4, 0, 4]), Heated::Boost(b) if b == 15.0));
}

#[test]
fn a_roof_mended_just_before_its_chunk_leaves_is_noticed() {
    // The room ends at x = −1, the column of sky beside it is in the next chunk.
    let mut world = TestWorld::empty();
    world.add_box([-4, 0, 0], [4, 5, 9], 1.0, 0.3);
    for y in 0..5 {
        world.set([1, y, 4], wall(1.0));
    }
    let mut game = Game::new(world);
    roof(&mut game, 0, 4, false);
    game.light([-2, 0, 4], BURNER);
    game.searches(11);
    let holed = game.room([-1, 0, 0]);
    assert_eq!((holed.cells, holed.openings), (180, 5));
    roof(&mut game, 0, 4, true);
    game.unload([0, 0]);
    game.searches(50);
    game.load([0, 0]);
    game.searches(11);
    let mended = game.room([-1, 0, 0]);
    assert_eq!((mended.cells, mended.openings), (185, 0));
}

/// A greenhouse with a hole at the foot of a wall into a shaft of 9 blocks, open at the top.
fn greenhouse_beside_a_shaft() -> Game {
    let mut game = heated_greenhouse();
    for y in -1..9 {
        for [x, z] in [[11, 4], [10, 3], [10, 5]] {
            game.set([x, y, z], wall(1.0));
        }
    }
    for y in 6..9 {
        game.set([9, y, 4], wall(1.0));
    }
    game.set([10, -1, 4], wall(0.3));
    game.set([9, 0, 4], air());
    game.searches(11);
    let room = game.room([0, 0, 0]);
    assert_eq!((room.cells, room.openings), (406, 1));
    game
}

/// Closes the shaft at height `top` in the world only.
fn close_shaft(game: &mut Game, top: i32) {
    let world = &mut game.world.world;
    world.set([10, top, 4], wall(1.0));
    for y in 0..top {
        if world.cell([10, y, 4]).kind == Kind::Sky {
            world.set([10, y, 4], air());
        }
    }
}

#[test]
fn a_block_below_a_new_roof_that_is_told_late_hides_nothing() {
    for between in 0..60 {
        let mut game = greenhouse_beside_a_shaft();
        close_shaft(&mut game, 8);
        let sky = cell(Kind::Sky, 0.0);
        let roof = wall(1.0);
        game.rooms.block_changed(game.now, [10, 8, 4], sky, roof);
        // The world has the lower block already, the rooms do not know of it.
        close_shaft(&mut game, 6);
        game.units = 1;
        game.searches(between);
        game.rooms.block_changed(game.now, [10, 6, 4], air(), roof);
        game.units = u32::MAX;
        game.searches(60);
        let room = game.room([0, 0, 0]);
        assert_eq!((room.cells, room.openings), (412, 0), "{between} ticks");
    }
}

#[test]
fn blocks_that_come_and_go_under_a_roof_do_not_hold_up_a_search() {
    // A tall shaft far from any room, and a block in it that changes every tick.
    let mut game = heated_greenhouse();
    game.world.world.add_box([40, 0, 40], [1, 300, 1], 1.0, 0.3);
    game.set([9, 0, 4], air());
    let changed = game.now;
    let mut solid = false;
    while game.room([0, 0, 0]).openings == 0 {
        solid = !solid;
        let new = if solid { wall(1.0) } else { air() };
        game.set([40, 299, 40], new);
        game.units = 4;
        game.searches(1);
        assert!(game.now - changed <= 60, "the room waits for ever");
    }
    // And they ask for no search of their own.
    game.units = u32::MAX;
    game.searches(60);
    let births = |game: &Game| game.rooms.store.iter().next().expect("a room").1.key;
    let key = births(&game);
    for i in 0..100 {
        let new = if i % 2 == 0 { wall(1.0) } else { air() };
        game.set([40, 299, 40], new);
        game.searches(1);
    }
    assert_eq!(births(&game), key);
}

/// A place in one of 20 dark shafts beside the greenhouse.
fn shaft(i: i32, y: i32) -> Pos {
    [13 + i % 2 * 2, y, i / 2 * 2 - 1]
}

fn toggle_shafts(game: &mut Game, solid: bool) {
    let new = if solid { wall(1.0) } else { air() };
    for i in 0..20 {
        game.set(shaft(i, 99), new);
    }
}

#[test]
fn deep_columns_that_change_all_the_time_hold_up_nothing() {
    let mut game = greenhouse_beside_a_shaft();
    for i in 0..20 {
        game.world.world.add_box(shaft(i, 0), [1, 100, 1], 1.0, 0.3);
    }
    game.units = 4;
    let mut most = 0;
    for i in 0..600 {
        toggle_shafts(&mut game, i % 2 == 0);
        game.searches(1);
        most = most.max(game.rooms.columns.len());
        if i % 200 == 199 {
            println!(
                "{} columns wait after {} ticks",
                game.rooms.columns.len(),
                i + 1
            );
        }
    }
    close_shaft(&mut game, 8);
    let sky = cell(Kind::Sky, 0.0);
    game.rooms
        .block_changed(game.now, [10, 8, 4], sky, wall(1.0));
    let changed = game.now;
    let is_closed = |game: &Game| {
        let room = game.room([0, 0, 0]);
        (room.cells, room.openings) == (414, 0)
    };
    while !is_closed(&game) && game.now < changed + 2000 {
        let solid = game.now % 2 == 0;
        toggle_shafts(&mut game, solid);
        game.searches(1);
    }
    println!("the roof counts after {} ticks", game.now - changed);
    assert!(most <= 80, "{most} columns wait");
    assert!(game.now - changed <= 60);
}

/// Turns covered stone of 32×32×32 blocks into air. Returns the blocks read for it.
fn hollow_out(game: &mut Game) -> u32 {
    let min = [32, 0, 32];
    let blocks = |a: usize| min[a]..min[a] + 32;
    game.world.world.add_box(min, [32, 32, 32], 0.6, 0.6);
    for x in blocks(0) {
        for z in blocks(2) {
            for y in blocks(1).rev() {
                let p = [x, y, z];
                game.rooms.block_changed(game.now, p, wall(0.6), air());
            }
        }
    }
    game.reads();
    game.searches(200);
    game.reads()
}

#[test]
fn a_big_covered_fill_is_looked_through_once() {
    let mut game = heated_greenhouse();
    // Something in every chunk that a column could matter to.
    for (x, z) in [(40, 40), (56, 40), (40, 56), (56, 56)] {
        let mut fire = cell(Kind::Sky, 0.0);
        fire.heat = 1000.0;
        game.set([x, 80, z], fire);
    }
    game.searches(20);
    let reads = hollow_out(&mut game);
    println!("{reads} blocks read");
    assert!(reads < 40_000, "{reads}");
}

#[test]
fn a_big_fill_far_from_everything_is_not_looked_at() {
    let mut game = heated_greenhouse();
    let reads = hollow_out(&mut game);
    println!("{reads} blocks read");
    assert!(reads < 100, "{reads}");
}

#[test]
fn a_lower_change_behind_a_wall_is_not_lost_behind_a_higher_one() {
    for higher_first in [false, true] {
        let mut game = greenhouse_beside_a_shaft();
        // Both are in the world before any of them is told, with a wall in between.
        close_shaft(&mut game, 8);
        close_shaft(&mut game, 7);
        close_shaft(&mut game, 6);
        let mut told = [([10, 6, 4], air()), ([10, 8, 4], cell(Kind::Sky, 0.0))];
        if higher_first {
            told.reverse();
        }
        for (p, old) in told {
            game.rooms.block_changed(game.now, p, old, wall(1.0));
        }
        game.searches(60);
        let room = game.room([0, 0, 0]);
        assert_eq!((room.cells, room.openings), (412, 0));
    }
}

#[test]
fn a_roof_closed_far_from_the_source_during_the_first_search_counts() {
    // The end of the hall is two chunks away, and only the search knows of it.
    for moment in 0..60 {
        let mut world = TestWorld::empty();
        world.add_box([0, 0, 0], [40, 5, 9], 1.0, 0.3);
        world.set([40, 0, 4], air());
        for y in -1..9 {
            for p in [[42, y, 4], [41, y, 3], [41, y, 5]] {
                world.set(p, wall(1.0));
            }
        }
        for y in [-1, 6, 7, 8] {
            world.set([if y < 0 { 41 } else { 40 }, y, 4], wall(1.0));
        }
        let mut game = Game::new(world);
        game.light([1, 0, 4], BURNER);
        game.searches(9);
        game.units = 1;
        game.lot = 1;
        game.searches(moment);
        for y in 0..8 {
            game.world.world.set([41, y, 4], air());
        }
        game.set([41, 8, 4], wall(1.0));
        game.units = u32::MAX;
        game.searches(60);
        let room = game.room([0, 0, 0]);
        assert_eq!((room.cells, room.openings), (1809, 0), "moment {moment}");
    }
}

// Volumes over the cap.

/// A dark cave of 64 000 cells where only 1000 are allowed, a burner at [3, 0, 0].
fn cave() -> Game {
    let world = TestWorld::boxed([40, 40, 40], 0.6, 0.6);
    let mut game = Game::with(world, Rooms::new(1000));
    game.light([3, 0, 0], BURNER);
    game.searches(10);
    game
}

#[test]
fn an_open_cave_is_not_searched_every_tick() {
    let mut game = cave();
    assert!(game.reads() > 1000);
    match game.rooms.at([3, 0, 3]) {
        Heated::Unclosed(b) => close(b, 7.5, 1e-5),
        other => panic!("{other:?}"),
    }
    assert!(matches!(game.rooms.at([3, 0, 7]), Heated::None));
    assert_eq!(game.births(), []);
    // Freeing the flooded cells still takes a moment.
    game.search();
    game.reads();
    assert_eq!(game.ticks(11_999), 0);
    // A flicker is no reason to try again.
    game.light([3, 0, 0], 0.0);
    assert!(matches!(game.rooms.at([3, 0, 0]), Heated::None));
    game.light([3, 0, 0], BURNER);
    assert!(matches!(game.rooms.at([3, 0, 0]), Heated::Unclosed(_)));
    assert_eq!(game.reads(), 0);
    game.ticks(1);
    assert!(game.reads() > 1000);

    game.set([3, 0, 5], wall(0.6));
    game.reads();
    game.ticks(9);
    assert!(game.reads() < 100);
    game.ticks(1);
    assert!(game.reads() > 1000);
    game.set([3, 0, 17], wall(0.6));
    game.ticks(1);
    game.reads();
    game.ticks(50);
    assert_eq!(game.reads(), 0);
}

#[test]
fn a_closed_off_corner_of_a_cave_becomes_a_room() {
    let mut game = cave();
    for x in 0..8 {
        for y in 0..8 {
            game.set([x, y, 7], wall(0.6));
            game.set([7, x, y], wall(0.6));
            game.set([x, 7, y], wall(0.6));
        }
    }
    game.searches(10);
    let room = game.room([3, 0, 0]);
    assert_eq!((room.cells, room.heat), (343, BURNER));
    // Breaking through makes it unclosed again.
    game.births();
    game.set([3, 0, 7], air());
    game.searches(10);
    assert!(matches!(game.rooms.at([3, 0, 0]), Heated::Unclosed(_)));
    assert_eq!(game.births(), [Notice::Gone(room.id)]);
}

#[test]
fn one_search_fails_every_source_it_reached() {
    let mut game = Game::with(TestWorld::boxed([40, 40, 40], 0.6, 0.6), Rooms::new(10_000));
    for x in 0..5 {
        game.light([x, 0, 1], BURNER);
        // In the wall, seeding from the cave.
        game.set([x, 0, -1], furnace(1500.0));
    }
    game.searches(10);
    let reads = game.reads();
    assert!(reads < 2 * 10_000 * 6, "{reads}");
    let near = |game: &Game| matches!(game.rooms.at([0, 0, 0]), Heated::Unclosed(_));
    assert!(near(&game));
    game.searches(200);
    assert_eq!(game.reads(), 0);
}

#[test]
fn a_source_the_capped_list_missed_is_not_searched_every_tick() {
    // The flood stops at the cap before it looks at the walls around its last cells.
    let mut game = cave();
    game.search();
    let world = Watched {
        world: TestWorld::boxed([40, 40, 40], 0.6, 0.6),
        reads: Counter::new(0),
    };
    let found = Search::new(vec![[3, 0, 0]], 1000)
        .step(&world, u32::MAX)
        .expect("capped");
    let edge = (0..40)
        .map(|x| [x, -1, 0])
        .rfind(|p| found.members.contains([p[0], 0, 0]))
        .expect("the floor under the flood");
    game.now += 100;
    game.world.world.set(edge, furnace(1500.0));
    game.rooms.source(game.now, edge, 1500.0);
    game.searches(10);
    assert!(matches!(game.rooms.at(edge), Heated::Unclosed(_)));
    game.search();
    game.reads();
    game.searches(11_800);
    assert_eq!(game.reads(), 0);
}

// Chunks.

/// A greenhouse half in chunk [−1, 0], half in [0, 0], with a burner in the second.
pub(super) fn border_greenhouse() -> Game {
    let mut game = Game::new(glass([-4, 0, 0]));
    game.light([1, 0, 4], BURNER);
    game.searches(11);
    game.ticks(600);
    game
}

#[test]
fn half_unloaded_room_does_not_jump() {
    let mut game = border_greenhouse();
    game.births();
    let before = game.room([-4, 0, 0]);
    let left = game.now - game.now % 20;
    assert!(before.temp < 15.0);
    game.unload([-1, 0]);
    game.reads();
    for _ in 0..1200 {
        game.now += 20;
        game.rooms.search(
            game.now,
            &game.world,
            &|_: Pos, _: f32| panic!("asked for a frozen room"),
            &mut || true,
        );
        game.rooms.balance_all(game.now, &|_: Pos, _: f32| {
            panic!("asked for a frozen room")
        });
        assert_eq!(game.room([4, 0, 0]), before);
        assert_eq!(game.room([-4, 0, 0]), before);
    }
    game.load([-1, 0]);
    assert_eq!(game.room([4, 0, 0]), before);
    game.balance();
    let after = game.room([4, 0, 0]);
    let ticks = game.now - left;
    let expected = stepped(before.temp, -8.0, BURNER, before.loss, 405, ticks);
    close(after.temp, expected, 0.01);
    assert_eq!(after.id, before.id);
    assert_eq!(game.reads(), 0);
    assert_eq!(game.births(), []);
}

#[test]
fn a_frozen_room_hears_only_of_its_sources_until_it_is_back() {
    let mut game = border_greenhouse();
    let before = game.room([-4, 0, 0]);
    game.unload([-1, 0]);
    game.light([1, 0, 4], 0.0);
    game.set([5, 2, 4], air());
    game.ticks(200);
    let frozen = game.room([4, 0, 0]);
    let same = Room {
        temp: before.temp,
        ..frozen.clone()
    };
    assert_eq!(same, before);
    close(frozen.temp, before.temp, 0.5);
    game.load([-1, 0]);
    game.balance();
    // The burner has been out for most of the time away.
    let back = game.room([4, 0, 0]);
    assert!(back.temp < before.temp);
    assert_eq!(back.heat, 0.0);
    game.searches(10);
    let searched = game.room([4, 0, 0]);
    assert_eq!((searched.openings, searched.id), (1, before.id));
}

#[test]
fn a_loading_neighbour_chunk_extends_the_room() {
    let mut world = glass([-4, 0, 0]);
    world.unload([-1, 0]);
    let mut game = Game::new(world);
    game.light([1, 0, 4], BURNER);
    game.searches(11);
    let half = game.room([0, 0, 0]);
    assert_eq!(half.cells, 225);
    game.load([-1, 0]);
    game.searches(9);
    assert_eq!(game.room([0, 0, 0]).cells, 225);
    game.searches(1);
    let whole = game.room([-4, 0, 0]);
    assert_eq!((whole.cells, whole.id), (405, half.id));
}

#[test]
fn an_unload_in_the_middle_of_a_search_does_not_cut_the_room() {
    let mut game = Game::new(TestWorld::boxed([64, 16, 64], 0.6, 0.6));
    game.light([4, 0, 4], BURNER);
    game.searches(11);
    let before = game.room([0, 0, 0]);
    game.births();
    game.set([-1, 2, 2], wall(1.0));
    game.searches(9);
    game.units = 1;
    game.searches(100);
    game.unload([3, 3]);
    game.searches(700);
    assert_eq!(game.room([0, 0, 0]), before);
    game.load([3, 3]);
    game.searches(700);
    let after = game.room([0, 0, 0]);
    assert_eq!((after.cells, after.id), (before.cells, before.id));
    close(after.loss, before.loss + 0.4, 0.1);
    assert_eq!(game.births(), []);
}

#[test]
fn a_room_that_meets_a_frozen_one_waits_for_it() {
    // The second greenhouse reaches into chunk [1, 0].
    let mut game = Game::new(twins());
    game.light([4, 0, 4], BURNER);
    game.light([11, 0, 4], BURNER);
    game.searches(11);
    let [a, b] = [game.room([0, 0, 0]), game.room([10, 0, 0])];
    game.unload([1, 0]);
    game.set([9, 2, 4], air());
    game.searches(200);
    assert_eq!(game.room([0, 0, 0]).id, a.id);
    assert_eq!(game.room([10, 0, 0]), b);
    game.reads();
    game.searches(200);
    assert_eq!(game.reads(), 0);
    game.load([1, 0]);
    game.searches(11);
    assert_eq!(game.room([0, 0, 0]).cells, 811);
    assert_eq!(game.room([0, 0, 0]).heat, 2.0 * BURNER);
}

#[test]
fn outdoor_sources_leave_and_return_with_their_chunk() {
    let mut game = yard();
    game.unload([0, 0]);
    assert!(matches!(game.rooms.at([4, 0, 4]), Heated::None));
    game.load([0, 0]);
    game.rooms.source(game.now, [4, 0, 4], BURNER);
    game.search();
    assert!(matches!(game.rooms.at([4, 0, 4]), Heated::Boost(_)));

    // A failure is remembered across it.
    let mut game = cave();
    game.search();
    game.unload([0, 0]);
    assert!(matches!(game.rooms.at([3, 0, 0]), Heated::None));
    game.ticks(100);
    game.load([0, 0]);
    game.rooms.source(game.now, [3, 0, 0], BURNER);
    game.reads();
    game.ticks(100);
    assert_eq!(game.reads(), 0);
    assert!(matches!(game.rooms.at([3, 0, 0]), Heated::Unclosed(_)));
}

// Saving.

/// The game as it is after a restart, `away` ticks later.
pub(super) fn restart(mut game: Game, away: i64) -> Game {
    let saved = game.rooms.save(game.now);
    game.now += away;
    game.rooms = Rooms::load(CAP, saved);
    game.notices.clear();
    game
}

#[test]
fn rooms_survive_a_save() {
    let mut game = heated_greenhouse();
    game.ticks(1000);
    let before = game.room([0, 0, 0]);
    let mut game = restart(game, 0);
    assert!(matches!(game.rooms.at([0, 0, 0]), Heated::None));
    game.rooms.source(game.now, [4, 0, 4], BURNER);
    game.search();
    let after = game.room([0, 0, 0]);
    close(after.temp, before.temp, 0.1);
    assert_eq!((after.cells, after.heat), (405, BURNER));
    game.ticks(100);
    assert_eq!(game.births(), [Notice::Appeared(after.id)]);

    // The time away is one step.
    let before = game.room([0, 0, 0]);
    let tick = game.now - game.now % 20;
    let mut game = restart(game, 3000);
    game.search();
    let expected = stepped(before.temp, -8.0, BURNER, before.loss, 405, game.now - tick);
    close(game.room([0, 0, 0]).temp, expected, 0.01);
}

#[test]
fn a_saved_room_waits_for_the_weather() {
    let mut game = heated_greenhouse();
    game.ticks(1000);
    let before = game.room([0, 0, 0]);
    let kept = game.rooms.save(game.now);
    let mut game = restart(game, 3000);
    game.rooms.source(game.now, [4, 0, 4], BURNER);
    game.is_known = false;
    game.searches(100);
    assert!(game.find([0, 0, 0]).is_none());
    assert_eq!(game.rooms.save(game.now), kept);
    // It does not use up the time of others: one unit now and then.
    assert!(game.ticks(20) <= 2 * 4);
    game.is_known = true;
    game.searches(10);
    let after = game.room([0, 0, 0]);
    let ticks = game.now - kept[0].tick;
    let expected = stepped(before.temp, -8.0, BURNER, before.loss, 405, ticks);
    close(after.temp, expected, 0.05);
}

#[test]
fn a_saved_room_does_not_wait_for_the_weather_for_ever() {
    let mut game = heated_greenhouse();
    game.ticks(1000);
    let mut game = restart(game, 100_000);
    game.is_known = false;
    game.searches(WEATHER_WAIT as u32 + 20);
    // As the guess has it.
    close(game.room([0, 0, 0]).temp, 40.0, 0.1);
}

#[test]
fn a_saved_room_waits_for_the_weather_anew_when_its_chunk_is_back() {
    let mut game = heated_greenhouse();
    game.ticks(1000);
    let mut game = restart(game, 100_000);
    game.is_known = false;
    game.searches(20);
    game.unload([0, 0]);
    game.searches(WEATHER_WAIT as u32 * 2);
    game.load([0, 0]);
    game.searches(100);
    assert!(game.find([0, 0, 0]).is_none());
}

#[test]
fn a_saved_room_found_by_a_new_burner_waits_for_the_weather_too() {
    let mut game = heated_greenhouse();
    game.ticks(1000);
    let before = game.room([0, 0, 0]);
    let from = game.rooms.save(game.now)[0].tick;
    let mut game = restart(game, 3000);
    game.is_known = false;
    game.rooms.source(game.now, [4, 0, 4], BURNER);
    game.searches(1);
    // Its search comes before the next look at the saved room.
    game.set([1, 0, 1], burner(0.0));
    game.light([1, 0, 1], 1000.0);
    game.searches(60);
    assert!(game.find([0, 0, 0]).is_none());
    game.is_known = true;
    game.searches(20);
    let after = game.room([0, 0, 0]);
    let ticks = game.now - from;
    let expected = stepped(before.temp, -8.0, BURNER, before.loss, 405, ticks);
    close(after.temp, expected, 0.1);
    assert_eq!(after.heat, BURNER + 1000.0);
}

#[test]
fn a_saved_room_without_sources_goes_on_cooling() {
    let mut game = heated_greenhouse();
    game.ticks(4000);
    game.light([4, 0, 4], 0.0);
    let before = game.room([0, 0, 0]);
    let mut game = restart(game, 0);
    game.search();
    close(game.room([0, 0, 0]).temp, before.temp, 0.1);
    game.ticks(24_000);
    let births = game.births();
    assert!(
        matches!(births[..], [Notice::Appeared(a), Notice::Gone(b)] if a == b),
        "{births:?}"
    );
}

#[test]
fn a_saved_room_waits_for_all_its_chunks() {
    let mut game = border_greenhouse();
    let before = game.room([0, 0, 0]);
    let kept = game.rooms.save(game.now);
    for chunk in [[-1, 0], [0, 0]] {
        game.world.world.unload(chunk);
    }
    let mut game = restart(game, 0);
    game.searches(20);
    game.load([0, 0]);
    game.rooms.source(game.now, [1, 0, 4], BURNER);
    game.searches(50);
    assert!(game.find([0, 0, 0]).is_none());
    let mut again = game.rooms.save(game.now);
    // Its burner has been back since the first chunk was there.
    assert_eq!(
        (again[0].fed[0].since, again[0].fed[0].gone),
        (Some(game.now), 20)
    );
    again[0].fed.clone_from(&kept[0].fed);
    assert_eq!(again, kept);
    game.reads();
    game.searches(50);
    assert_eq!(game.reads(), 0);
    game.load([-1, 0]);
    game.searches(10);
    let after = game.room([-4, 0, 0]);
    let expected = stepped(
        before.temp,
        -8.0,
        BURNER,
        before.loss,
        405,
        game.now - kept[0].tick,
    );
    close(after.temp, expected, 0.05);
    assert_eq!((after.cells, after.heat), (405, BURNER));
    assert_eq!(game.births(), [Notice::Appeared(after.id)]);
}

#[test]
fn a_saved_wall_furnace_returns_to_its_own_room() {
    // Its first covered side is the other room's.
    let mut game = Game::new(twins());
    game.light([4, 0, 4], BURNER);
    game.searches(11);
    game.set([9, 0, 4], furnace(1500.0));
    game.set([9, 0, 4], furnace(1500.0));
    game.rooms.source(game.now, [9, 0, 4], 1500.0);
    game.set([9, 0, 5], wall(0.6));
    game.searches(10);
    let first = game.room([0, 0, 0]).heat;
    game.light([14, 0, 4], 1000.0);
    game.searches(11);
    let heats = |game: &Game| [game.room([0, 0, 0]).heat, game.room([10, 0, 0]).heat];
    let before = heats(&game);
    assert_eq!((before[0], before[0] + before[1]), (first, BURNER + 2500.0));
    let mut game = restart(game, 0);
    for (p, heat) in [
        ([14, 0, 4], 1000.0),
        ([9, 0, 4], 1500.0),
        ([4, 0, 4], BURNER),
    ] {
        game.rooms.source(game.now, p, heat);
    }
    game.searches(30);
    assert_eq!(heats(&game), before);
}

// Changes in the middle of a search.

/// Follows which room every cell belongs to, and that no swap makes or loses heat: a new room is
/// as warm as its cells were, new ones coming in as outside.
#[derive(Default)]
struct Ledger {
    cells: HashMap<Pos, u32>,
    temps: HashMap<u32, f32>,
    swaps: u32,
}

impl Ledger {
    /// One tick with one unit of search. Time stands still for the temperatures, and every new
    /// room gets one of its own, so that a wrong share shows.
    fn tick<W: Blocks>(&mut self, game: &mut Game<W>, cap: u32) {
        game.now += 1;
        for numbers in game.rooms.store.numbers_mut() {
            numbers.tick = game.now;
        }
        game.units = 1;
        game.search();
        let keys: Vec<u32> = game.rooms.store.iter().map(|(_, body)| body.key).collect();
        if keys.len() == self.temps.len() && keys.iter().all(|k| self.temps.contains_key(k)) {
            return;
        }
        self.swaps += 1;
        let mut cells = HashMap::new();
        for (_, body) in game.rooms.store.iter() {
            for p in cells_of(&body.members) {
                let twice = cells.insert(p, body.key);
                assert_eq!(twice, None, "tick {}: {p:?} is in two rooms", game.now);
                let found = game.rooms.store.find(p);
                assert_eq!(found, Some(body.key), "tick {}: {p:?}", game.now);
            }
        }
        let mut sums: HashMap<u32, f64> = HashMap::new();
        for (p, key) in &cells {
            let old = self.cells.get(p).map(|old| self.temps[old]);
            *sums.entry(*key).or_default() += f64::from(old.unwrap_or(-8.0));
        }
        for (numbers, body) in game.rooms.store.iter() {
            let mean = (sums[&body.key] / f64::from(numbers.room.cells)) as f32;
            let what = format!("tick {}: {:?} should have {mean}", game.now, numbers.room);
            assert!((numbers.room.temp - mean).abs() < 0.01, "{what}");
        }
        // A cell that was warm and is still in a closed volume must not be forgotten.
        let mut seen: Vec<Pos> = Vec::new();
        for p in self.cells.keys().filter(|p| !cells.contains_key(*p)) {
            if game.world.cell(*p).kind == Kind::Open && !seen.contains(p) {
                let found = Search::new(vec![*p], cap)
                    .step(&game.world, u32::MAX)
                    .expect("finished");
                assert!(found.capped, "tick {}: {p:?} lost its room", game.now);
                seen.extend(cells_of(&found.members));
            }
        }
        self.cells = cells;
        self.temps.clear();
        for (i, key) in keys.into_iter().enumerate() {
            let numbers = &mut game.rooms.store.numbers_mut()[i];
            numbers.room.temp = (key * 37 % 48) as f32 - 8.0;
            self.temps.insert(key, numbers.room.temp);
        }
    }

    fn ticks<W: Blocks>(&mut self, game: &mut Game<W>, cap: u32, n: u32) {
        for _ in 0..n {
            self.tick(game, cap);
        }
    }
}

fn cells_of(set: &CellSet) -> Vec<Pos> {
    let mut all = Vec::new();
    for (at, map) in set.sections() {
        for i in 0..4096 {
            if map[i / 64] >> (i % 64) & 1 == 1 {
                let i = i as i32;
                let within = [i & 15, i >> 8, i >> 4 & 15];
                all.push([0, 1, 2].map(|a| (at[a] << 4) + within[a]));
            }
        }
    }
    all
}

/// A long low hall, 64×4×16: 4096 cells, 16 units of flood.
fn low_hall() -> TestWorld {
    TestWorld::boxed([64, 4, 16], 0.6, 0.6)
}

#[test]
fn a_chunk_may_load_at_any_moment_of_the_search_for_a_saved_room() {
    let mut game = Game::new(low_hall());
    game.light([4, 0, 4], BURNER);
    game.searches(11);
    game.now += 4000;
    game.balance();
    let warm = game.room([0, 0, 0]);
    let kept = game.rooms.save(game.now);
    // The centre is in chunk [2, 0], the burner in [0, 0].
    for step in 0..40 {
        let mut world = low_hall();
        world.set([4, 0, 4], burner(BURNER));
        world.unload([3, 0]);
        let mut game = Game::with(world, Rooms::load(CAP, kept.clone()));
        game.now = kept[0].tick;
        game.rooms.source(game.now, [4, 0, 4], BURNER);
        game.units = 1;
        game.searches(step);
        game.load([3, 0]);
        game.searches(120);
        let room = game.find([0, 0, 0]);
        let room = room.unwrap_or_else(|| panic!("not found after a load at unit {step}"));
        assert_eq!((room.cells, room.heat), (4096, BURNER), "unit {step}");
        close(room.temp, warm.temp, 1.0);
    }
}

#[test]
fn the_counts_tell_what_was_done_and_what_waits() {
    let mut game = Game::new(low_hall());
    game.light([4, 0, 4], BURNER);
    game.units = 1;
    game.searches(9);
    assert_eq!(game.rooms.counts(), (0, 1, 1));
    game.searches(40);
    assert_eq!(game.rooms.counts(), (1, 1, 0));
    assert_eq!(game.rooms.take_searched(), 4096);
    assert_eq!(game.rooms.take_searched(), 0);
}

#[test]
fn a_cut_finished_at_any_moment_of_the_search_keeps_both_parts() {
    let cut = |world: &mut TestWorld| {
        for y in 0..4 {
            for z in 0..16 {
                world.set([40, y, z], wall(0.6));
            }
        }
        world.set([40, 0, 8], air());
    };
    for step in 0..60 {
        let mut world = low_hall();
        cut(&mut world);
        let mut game = Game::new(world);
        let mut ledger = Ledger::default();
        game.light([4, 0, 4], BURNER);
        ledger.ticks(&mut game, CAP, 60);
        game.set([-1, 2, 2], wall(1.0));
        ledger.ticks(&mut game, CAP, step);
        game.set([40, 0, 8], wall(0.6));
        ledger.ticks(&mut game, CAP, 120);
        let sizes = [[0, 0, 0], [63, 0, 0]].map(|p| game.room(p).cells);
        assert_eq!(sizes, [40 * 64, 23 * 64], "unit {step}");
    }
}

#[test]
fn a_wall_opened_at_any_moment_of_the_search_makes_no_heat() {
    // The warm room is cut at x = 40 and its far part opened to a cold room behind x = 64.
    for step in 0..80 {
        let mut world = low_hall();
        world.add_box([65, 0, 0], [16, 4, 16], 0.6, 0.6);
        let mut game = Game::new(world);
        let mut ledger = Ledger::default();
        game.light([4, 0, 4], BURNER);
        game.light([70, 0, 4], BURNER);
        ledger.ticks(&mut game, CAP, 60);
        for y in 0..4 {
            for z in 0..16 {
                game.set([40, y, z], wall(0.6));
            }
        }
        game.set([64, 0, 8], air());
        ledger.ticks(&mut game, CAP, step);
        game.set([40, 0, 8], air());
        ledger.ticks(&mut game, CAP, 150);
        let room = game.room([0, 0, 0]);
        assert_eq!(room.cells, 63 * 64 + 1 + 1 + 1024, "unit {step}");
        assert_eq!(room.id, game.room([80, 0, 0]).id);
    }
}

#[test]
fn a_frozen_room_in_the_way_may_come_back_at_any_moment_of_the_search() {
    // The cold room behind x = 64 is opened to the warm hall, whose other end is unloaded.
    for step in 0..40 {
        let mut world = low_hall();
        world.add_box([65, 0, 0], [16, 4, 16], 0.6, 0.6);
        let mut game = Game::new(world);
        let mut ledger = Ledger::default();
        game.light([60, 0, 4], BURNER);
        game.light([70, 0, 4], BURNER);
        ledger.ticks(&mut game, CAP, 60);
        game.unload([0, 0]);
        game.set([64, 0, 8], air());
        ledger.ticks(&mut game, CAP, step);
        game.load([0, 0]);
        ledger.ticks(&mut game, CAP, 150);
        assert_eq!(game.room([0, 0, 0]).cells, 4096 + 1 + 1024, "unit {step}");
    }
}

#[test]
fn a_wall_that_comes_and_goes_during_the_search_makes_no_heat() {
    for step in 0..60 {
        let mut world = low_hall();
        for y in 0..4 {
            for z in 0..16 {
                world.set([40, y, z], wall(0.6));
            }
        }
        world.set([40, 0, 8], air());
        let mut game = Game::new(world);
        let mut ledger = Ledger::default();
        game.light([4, 0, 4], BURNER);
        game.light([60, 0, 4], BURNER);
        ledger.ticks(&mut game, CAP, 60);
        game.set([40, 0, 8], wall(0.6));
        ledger.ticks(&mut game, CAP, 10 + step);
        for n in 0..40 {
            game.set([40, 0, 8], if n % 2 == 0 { air() } else { wall(0.6) });
            ledger.ticks(&mut game, CAP, 1 + (step + n) % 5);
        }
        ledger.ticks(&mut game, CAP, 150);
        let sizes = [[0, 0, 0], [63, 0, 0]].map(|p| game.room(p).cells);
        assert_eq!(sizes, [40 * 64, 23 * 64], "unit {step}");
        assert!(ledger.swaps < 40);
    }
}

#[test]
fn many_changes_in_one_search_need_one_more_search() {
    // One block in 5 ticks at the ceiling, each with 60 cells below; then 4 a tick on the floor.
    for ceiling in [true, false] {
        let mut game = Game::new(TestWorld::boxed([64, 60, 64], 0.6, 0.6));
        game.light([4, 0, 4], BURNER);
        game.searches(11);
        game.units = 20;
        let mut placed = 0;
        let mut place = |game: &mut Game| {
            let (x, z) = (placed % 60 + 2, placed / 60 + 8);
            game.set([x, if ceiling { 59 } else { 0 }, z], wall(0.6));
            placed += 1;
        };
        for tick in 0..400 {
            if !ceiling {
                (0..4).for_each(|_| place(&mut game));
            } else if tick % 5 == 0 {
                place(&mut game);
            }
            game.searches(1);
        }
        let key = |game: &Game| game.rooms.store.find([0, 0, 0]);
        let (mut swaps, mut last) = (0, key(&game));
        for _ in 0..600 {
            game.searches(1);
            swaps += u32::from(key(&game) != last);
            last = key(&game);
        }
        assert!(swaps <= 2, "{swaps} swaps after the building stopped");
        assert_eq!(game.room([0, 0, 0]).cells, 64 * 60 * 64 - placed as u32);
    }
}

#[test]
fn bars_in_a_roof_hole_close_it_to_the_sky() {
    let mut game = yard();
    for x in 0..9 {
        for z in 0..9 {
            roof(&mut game, x, z, true);
        }
    }
    roof(&mut game, 2, 2, false);
    game.searches(20);
    assert_eq!(game.room([4, 0, 4]).openings, 20);
    // Air can pass, light cannot: the hole and all cells below it are covered now.
    for y in 0..5 {
        game.world.world.set([2, y, 2], air());
    }
    game.set([2, 5, 2], air());
    game.searches(11);
    let room = game.room([4, 0, 4]);
    // The bars are a cell of the room too, with the sky above.
    assert_eq!((room.cells, room.openings), (406, 1));
}

#[test]
fn a_machine_in_a_frozen_room_does_not_pile_up_work() {
    let mut game = border_greenhouse();
    game.unload([-1, 0]);
    for n in 0..3000 {
        for z in 0..9 {
            for y in 1..5 {
                game.set([2, y, z], if n % 2 == 0 { wall(0.6) } else { air() });
            }
        }
        game.searches(1);
    }
    let dirt = game.rooms.store.iter().map(|(_, body)| body.dirt.len());
    assert!(dirt.sum::<usize>() <= 36);
    game.load([-1, 0]);
    game.searches(60);
    assert_eq!(game.room([4, 0, 0]).cells, 405);
}

#[test]
fn a_room_refused_by_a_frozen_one_is_not_searched_for_every_change() {
    let mut game = Game::new(twins());
    game.light([4, 0, 4], BURNER);
    game.light([11, 0, 4], BURNER);
    game.searches(11);
    game.unload([1, 0]);
    game.set([9, 2, 4], air());
    game.searches(50);
    let refused = game.now;
    game.reads();
    while game.now < refused + 11_900 {
        let glass = [1.0, 0.6][(game.now / 100 % 2) as usize];
        game.set([-1, 2, 2], wall(glass));
        game.reads();
        game.searches(100);
        assert!(game.reads() < 20, "tick {}", game.now - refused);
    }
    game.searches(200);
    assert!(game.reads() > 400, "once in 12 000 ticks it is");
    game.set([-1, 2, 2], wall(0.6));
    game.load([1, 0]);
    game.searches(11);
    let room = game.room([0, 0, 0]);
    assert_eq!((room.cells, room.heat), (811, 2.0 * BURNER));
}

#[test]
fn a_saved_room_with_a_filled_centre_is_known_by_its_furnace() {
    // The first covered side of the furnace is the other greenhouse.
    let kept = saved(1000, 19.5, 1500.0, [4, 2, 4], vec![[9, 0, 4]]);
    let mut world = twins();
    world.set([9, 0, 4], furnace(1500.0));
    world.set([4, 2, 4], wall(0.6));
    let mut game = Game::with(world, Rooms::load(CAP, vec![kept]));
    game.rooms.source(game.now, [9, 0, 4], 1500.0);
    game.searches(11);
    let room = game.room([0, 0, 0]);
    assert_eq!((room.cells, room.heat), (404, 1500.0));
    close(room.temp, 19.5, 0.5);
    assert!(game.find([10, 0, 0]).is_none());
}

// Everything at once: random building, compared with a fresh look at the world.

const SIDE: i32 = 20;

/// Blocks on an endless floor under a real sky: a cell sees it when neither a solid block nor bars
/// are above, or bars in the cell itself.
#[derive(Default)]
struct Blocky {
    solid: HashMap<Pos, Cell>,
    bars: HashSet<Pos>,
    heat: HashMap<Pos, f32>,
    unloaded: Vec<[i32; 2]>,
}

impl Blocks for Blocky {
    fn cell(&self, p: Pos) -> Cell {
        if self.unloaded.contains(&[p[0] >> 4, p[2] >> 4]) {
            return cell(Kind::Unloaded, 0.0);
        }
        let heat = self.heat.get(&p).copied().unwrap_or(0.0);
        if p[1] < 0 {
            return wall(0.3);
        }
        if let Some(&solid) = self.solid.get(&p) {
            return Cell { heat, ..solid };
        }
        let covered = self.bars.contains(&p)
            || (p[1] + 1..8).any(|y| {
                let above = [p[0], y, p[2]];
                self.solid.contains_key(&above) || self.bars.contains(&above)
            });
        let kind = if covered { Kind::Open } else { Kind::Sky };
        Cell {
            heat,
            ..cell(kind, 0.0)
        }
    }

    fn depth_k(&self, _: Pos) -> f32 {
        1.0
    }
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, n: u32) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) % u64::from(n)) as u32
    }
}

impl Game<Blocky> {
    fn toggle_chunk(&mut self, c: [i32; 2], lit: &[Pos]) {
        let away = &mut self.world.world.unloaded;
        if let Some(i) = away.iter().position(|&x| x == c) {
            away.remove(i);
            self.rooms.chunk_loaded(self.now, c);
            for &p in lit.iter().filter(|p| [p[0] >> 4, p[2] >> 4] == c) {
                let heat = self.world.world.heat.get(&p).copied().unwrap_or(0.0);
                self.rooms.source(self.now, p, heat);
            }
        } else {
            away.push(c);
            self.rooms.chunk_unloaded(self.now, c);
        }
    }

    /// Whether nothing waits, not even for its time to come.
    fn is_idle(&self) -> bool {
        let rooms = &self.rooms;
        let pending = rooms.active.is_some() || rooms.parked.is_some() || rooms.store.has_dying();
        !pending && rooms.due.is_empty() && rooms.late.is_empty() && rooms.columns.is_empty()
    }

    fn edit(&mut self, p: Pos, edit: impl FnOnce(&mut Blocky)) {
        let old = self.world.world.cell(p);
        if old.kind == Kind::Unloaded {
            return;
        }
        edit(&mut self.world.world);
        let new = self.world.world.cell(p);
        if old != new {
            self.rooms.block_changed(self.now, p, old, new);
        }
    }

    /// Every room is what a search from its centre finds, every lit source counts once, the
    /// notices add up and no work is left behind.
    fn check(&mut self, seed: u64, cap: u32, alive: &mut Vec<u32>) {
        // The balance after the last search may have let a room go, whose cells are still to free.
        let gone = self.rooms.store.has_dying();
        let used = self.search();
        assert!(used == 0 || gone, "seed {seed}, tick {}", self.now);
        let rooms = &self.rooms;
        assert!(rooms.due.is_empty() && rooms.waiters.is_empty() && rooms.lost_columns.is_empty());
        assert!(rooms.pending.is_empty() && rooms.anchors.is_empty() && rooms.store.is_tidy());
        for notice in self.births() {
            match notice {
                Notice::Appeared(id) => alive.push(id),
                Notice::Gone(id) => {
                    let i = alive.iter().position(|&a| a == id);
                    alive.swap_remove(i.expect("it had appeared"));
                }
                Notice::Changed { .. } | Notice::Spent { .. } => {}
            }
        }
        let mut ids = Vec::new();
        let mut sum = 0.0;
        for (numbers, body) in self.rooms.store.iter() {
            let room = &numbers.room;
            let what = format!("seed {seed}, tick {}: {room:?}", self.now);
            let cells = cells_of(&body.members);
            assert_eq!(cells.len() as u32, room.cells, "{what}");
            for p in cells {
                assert_eq!(self.find(p).map(|r| r.id), Some(room.id), "{what}");
            }
            let found = Search::new(vec![room.center], cap)
                .step(&self.world, u32::MAX)
                .expect("finished");
            assert!(!found.capped, "{what}");
            assert_eq!(room.cells, found.cells, "{what}");
            assert_eq!(room.openings, found.openings, "{what}");
            close(room.loss, found.loss, 0.01);
            ids.push(room.id);
            // A room that is back from unloaded chunks shows its heat after the next balance.
            if numbers.state == State::Live {
                assert_eq!(room.heat, body.heat as f32, "{what}");
            }
            sum += body.heat as f32;
        }
        ids.sort_unstable();
        alive.sort_unstable();
        assert_eq!(&ids, alive, "seed {seed}, tick {}", self.now);

        let (mut heat, mut most) = (0.0, 0.0);
        let lit: Vec<(Pos, f32)> = self
            .world
            .world
            .heat
            .iter()
            .map(|(p, h)| (*p, *h))
            .collect();
        for (p, h) in lit {
            let cell = self.world.cell(p);
            most += h;
            let beside = [
                [1, 0, 0],
                [-1, 0, 0],
                [0, 1, 0],
                [0, -1, 0],
                [0, 0, 1],
                [0, 0, -1],
            ]
            .map(|d| [p[0] + d[0], p[1] + d[1], p[2] + d[2]]);
            let housed = match cell.kind {
                Kind::Open => self.find(p).is_some(),
                Kind::Wall => beside
                    .into_iter()
                    .find(|&q| self.world.cell(q).kind == Kind::Open)
                    .is_some_and(|q| self.find(q).is_some()),
                _ => false,
            };
            if housed {
                heat += h;
            } else if h > 0.0 && matches!(cell.kind, Kind::Open | Kind::Sky) {
                let at = self.rooms.at(p);
                let right = match cell.kind {
                    Kind::Open => matches!(at, Heated::Unclosed(_)),
                    _ => matches!(at, Heated::Boost(_) | Heated::Unclosed(_)),
                };
                assert!(right, "seed {seed}, tick {}: {p:?} {at:?}", self.now);
            }
        }
        // A furnace whose first side failed may still heat a room on its other side.
        assert!(
            sum >= heat && sum <= most,
            "seed {seed}, tick {}: {heat} <= {sum} <= {most}",
            self.now
        );
    }
}

#[test]
fn random_building_ends_like_a_fresh_look() {
    small_buildings(0..12, false);
}

/// The same with the balance that the game has, in portions, and with weather that is not always
/// known.
#[test]
fn random_building_with_the_balance_in_portions_ends_like_a_fresh_look() {
    small_buildings(0..12, true);
}

#[test]
#[ignore = "many more seeds, run with --release"]
fn random_building_with_many_seeds() {
    small_buildings(12..2000, false);
    small_buildings(12..2000, true);
    big_buildings(4..300);
}

fn small_buildings(seeds: std::ops::Range<u64>, in_portions: bool) {
    for seed in seeds {
        let mut dice = Dice(seed * 7919 + 1);
        let mut game = Game::with(Blocky::default(), Rooms::new(300));
        game.units = 1 + dice.roll(6);
        let mut lit: Vec<Pos> = Vec::new();
        let mut alive = Vec::new();
        for round in 0..400 {
            if in_portions {
                game.steps = Some(dice.roll(3));
                game.is_known = dice.roll(4) > 0;
            }
            for _ in 0..dice.roll(6) {
                let p = [
                    dice.roll(SIDE as u32) as i32 - 10,
                    dice.roll(5) as i32,
                    dice.roll(SIDE as u32) as i32,
                ];
                match dice.roll(14) {
                    0..4 => {
                        // Walls and roofs around a spot, so that rooms close often.
                        let size = 1 + dice.roll(3) as i32;
                        for x in -size - 1..=size + 1 {
                            for y in 0..4 {
                                for z in -size - 1..=size + 1 {
                                    let shell = x.abs() > size || z.abs() > size || y == 3;
                                    let q = [p[0] + x, y, p[2] + z];
                                    if shell {
                                        game.edit(q, |w| {
                                            w.solid.insert(q, wall(0.6));
                                        });
                                    }
                                }
                            }
                        }
                    }
                    4..8 => game.edit(p, |w| {
                        w.solid.remove(&p);
                        w.bars.remove(&p);
                    }),
                    12.. => {
                        // Often right in the hole of a roof.
                        let p = [p[0], if p[1] > 2 { 3 } else { p[1] }, p[2]];
                        game.edit(p, |w| {
                            w.solid.remove(&p);
                            w.bars.insert(p);
                        });
                    }
                    8 => {
                        let loss = [0.3, 8.0][dice.roll(2) as usize];
                        game.edit(p, |w| {
                            w.solid.insert(p, door(loss));
                        });
                    }
                    _ => {
                        let heat = [0.0, 1000.0, 1500.0][dice.roll(3) as usize];
                        lit.push(p);
                        game.edit(p, |w| {
                            w.heat.insert(p, heat);
                        });
                    }
                }
            }
            if dice.roll(20) == 0 {
                let c = [-(dice.roll(2) as i32), dice.roll(2) as i32];
                game.toggle_chunk(c, &lit);
            }
            if dice.roll(100) == 0 {
                game.now += RECHECK;
            }
            if dice.roll(80) == 0 {
                // Other data files: blocks are something else without an event.
                for _ in 0..40 {
                    let p = [
                        dice.roll(SIDE as u32) as i32 - 10,
                        dice.roll(4) as i32,
                        dice.roll(SIDE as u32) as i32,
                    ];
                    if game.world.world.solid.remove(&p).is_none() {
                        game.world.world.solid.insert(p, wall(0.6));
                    }
                }
                game.rooms.recheck_all(game.now);
            }
            if dice.roll(60) == 0 {
                game.rooms = Rooms::load(300, game.rooms.save(game.now));
                game.notices.clear();
                alive.clear();
                for &p in &lit {
                    let cell = game.world.world.cell(p);
                    if cell.kind != Kind::Unloaded {
                        game.rooms.source(game.now, p, cell.heat);
                    }
                }
            }
            let quiet = if dice.roll(10) == 0 { 60 } else { dice.roll(8) };
            game.ticks(quiet);
            if round % 40 == 39 && game.world.world.unloaded.is_empty() {
                game.units = u32::MAX;
                game.is_known = true;
                game.ticks(60);
                game.check(seed, 300, &mut alive);
                game.units = 1 + dice.roll(6);
            }
        }
    }
}

/// Halls of up to 9000 cells in one building over nine chunks, searched in one unit per tick while
/// walls, holes and chunks come and go. The ledger checks the heat at every swap.
#[test]
fn random_changes_during_long_searches_keep_the_heat() {
    big_buildings(0..4);
}

fn big_buildings(seeds: std::ops::Range<u64>) {
    const WIDE: i32 = 40;
    const HIGH: i32 = 6;
    let mut swaps = 0;
    for seed in seeds {
        let mut dice = Dice(seed * 104_729 + 7);
        let mut world = Blocky::default();
        for x in -1..=WIDE {
            for z in -1..=WIDE {
                let wall_here = x < 0 || z < 0 || x == WIDE || z == WIDE;
                for y in if wall_here {
                    0..HIGH + 1
                } else {
                    HIGH..HIGH + 1
                } {
                    world.solid.insert([x, y, z], wall(0.6));
                }
            }
        }
        let mut game = Game::with(world, Rooms::new(CAP));
        let mut ledger = Ledger::default();
        let mut alive = Vec::new();
        let mut lit: Vec<Pos> = Vec::new();
        let put = |game: &mut Game<Blocky>, p: Pos, solid: bool| {
            game.edit(p, |w| {
                if solid {
                    w.solid.insert(p, wall(0.6));
                } else {
                    w.solid.remove(&p);
                    w.bars.remove(&p);
                }
            });
        };
        for round in 0..60 {
            for _ in 0..1 + dice.roll(3) {
                let at = 1 + dice.roll(WIDE as u32 - 2) as i32;
                let spot = [
                    dice.roll(WIDE as u32) as i32,
                    dice.roll(HIGH as u32) as i32,
                    dice.roll(WIDE as u32) as i32,
                ];
                match dice.roll(10) {
                    // A whole wall across, built, taken down or only opened.
                    kind @ 0..4 => {
                        let along_x = dice.roll(2) == 0;
                        for n in 0..WIDE {
                            for y in 0..HIGH {
                                let p = if along_x { [n, y, at] } else { [at, y, n] };
                                put(&mut game, p, kind != 0);
                            }
                        }
                        if kind == 1 {
                            let n = dice.roll(WIDE as u32) as i32;
                            let p = if along_x { [n, 0, at] } else { [at, 0, n] };
                            put(&mut game, p, false);
                        }
                    }
                    // A hole in the roof, or bars in one.
                    4 => put(&mut game, [spot[0], HIGH, spot[2]], false),
                    5 => {
                        let p = [spot[0], HIGH, spot[2]];
                        game.edit(p, |w| {
                            w.solid.remove(&p);
                            w.bars.insert(p);
                        });
                    }
                    6 => {
                        lit.push(spot);
                        let heat = [0.0, BURNER][dice.roll(2) as usize];
                        game.edit(spot, |w| {
                            w.heat.insert(spot, heat);
                        });
                    }
                    // One block that comes and goes.
                    _ => {
                        for n in 0..dice.roll(8) {
                            put(&mut game, [spot[0], spot[1], at], n % 2 == 0);
                            ledger.ticks(&mut game, CAP, dice.roll(6));
                        }
                    }
                }
                ledger.ticks(&mut game, CAP, dice.roll(30));
            }
            for _ in 0..dice.roll(3) {
                let c = [dice.roll(3) as i32, dice.roll(3) as i32];
                game.toggle_chunk(c, &lit);
                ledger.ticks(&mut game, CAP, dice.roll(20));
            }
            if round % 10 == 9 {
                for c in game.world.world.unloaded.clone() {
                    game.toggle_chunk(c, &lit);
                    ledger.ticks(&mut game, CAP, dice.roll(20));
                }
                while !game.is_idle() {
                    ledger.tick(&mut game, CAP);
                }
                game.check(seed, CAP, &mut alive);
            }
        }
        swaps += ledger.swaps;
    }
    println!("{swaps} swaps");
}

/// 512 rooms of 3×3×3 that share their walls, with a source in each: the block at `p`.
fn honeycomb(p: Pos) -> Cell {
    let is_inside = p.iter().all(|c| (0..32).contains(c) && c & 3 != 3);
    match (is_inside, p.map(|c| c & 3) == [1, 0, 1]) {
        (_, true) => burner(BURNER),
        (true, _) => air(),
        _ => wall(1.0),
    }
}

/// All blocks of the honeycomb, walls included.
fn honeycomb_blocks() -> impl Iterator<Item = Pos> {
    (0..33 * 33 * 33).map(|i: i32| [i / 33 / 33, i / 33 % 33, i % 33].map(|c| c - 1))
}

#[test]
fn a_look_among_many_rooms_reads_the_near_ones_only() {
    let mut world = TestWorld::empty();
    for p in honeycomb_blocks() {
        world.set(p, wall(1.0));
    }
    let mut game = Game::new(world);
    for p in honeycomb_blocks() {
        game.set(p, honeycomb(p));
    }
    game.ticks(100);
    game.rooms.store.maps_read.set(0);
    // 64 rooms have cells in the section of each.
    for p in honeycomb_blocks().filter(|p| p.iter().all(|c| *c >= 0)) {
        let is_warm = honeycomb(p).kind == Kind::Open;
        assert_eq!(game.find(p).is_some(), is_warm, "{p:?}");
    }
    let read = game.rooms.store.maps_read.get();
    assert!(read <= 32 * 32 * 32, "{read} maps read");
}

// Measurements.

#[test]
#[ignore = "a measurement, run with --release"]
fn cost_of_ten_thousand_rooms() {
    let mut world = TestWorld::empty();
    let mut at = Vec::new();
    // One shell takes seconds to look up in 10 000 boxes, so the rooms are set cell by cell.
    for x in 0..100 {
        for z in 0..100 {
            let min = [x * 12, 0, z * 12];
            at.push(min);
            for dx in -1..5 {
                for dy in -1..4 {
                    for dz in -1..5 {
                        let inside =
                            (0..4).contains(&dx) && (0..3).contains(&dy) && (0..4).contains(&dz);
                        let p = [min[0] + dx, dy, min[2] + dz];
                        world.set(p, if inside { air() } else { wall(1.0) });
                    }
                }
            }
        }
    }
    let mut game = Game::new(world);
    for &p in &at {
        game.light(p, BURNER);
    }
    game.searches(11);
    assert!(at.iter().all(|&p| game.find(p).is_some()));
    game.balance();
    let mut runs: Vec<_> = (0..200)
        .map(|_| {
            game.now += 20;
            let start = Instant::now();
            game.rooms.balance_all(game.now, &|_: Pos, _: f32| -8.0);
            let took = start.elapsed();
            game.rooms.notices();
            took
        })
        .collect();
    runs.sort();
    println!("balance: median {:?}, slowest {:?}", runs[100], runs[199]);
    let start = Instant::now();
    for _ in 0..1000 {
        assert_eq!(game.search(), 0);
    }
    println!("idle search: {:?}", start.elapsed() / 1000);
    let start = Instant::now();
    let warm = at
        .iter()
        .filter(|p| matches!(game.rooms.at(**p), Heated::Room(_)))
        .count();
    println!("at, inside: {:?}", start.elapsed() / warm as u32);
    let start = Instant::now();
    let cold = at
        .iter()
        .filter(|p| matches!(game.rooms.at([p[0] + 8, 0, p[2]]), Heated::None))
        .count();
    println!("at, outside: {:?}", start.elapsed() / cold as u32);
}

#[test]
#[ignore = "a measurement, run with --release"]
fn cost_of_big_searches() {
    let mut dark = TestWorld::empty();
    dark.sky_above(false);
    let hall = TestWorld::boxed([128, 30, 128], 0.6, 0.6);
    for (what, world) in [("over the cap", dark), ("a hall, twice", hall)] {
        let mut game = Game::new(world);
        game.light([0, 0, 0], BURNER);
        for _ in 0..2 {
            game.now += 10;
            let mut units: Vec<Duration> = Vec::new();
            let mut last = Instant::now();
            game.rooms
                .search(game.now, &game.world, &|_: Pos, _: f32| -8.0, &mut || {
                    units.push(last.elapsed());
                    last = Instant::now();
                    true
                });
            let sum: Duration = units.iter().sum();
            units.sort();
            let worst = &units[units.len().saturating_sub(3)..];
            println!(
                "{what}: {} units in {sum:?}, slowest {worst:?}",
                units.len()
            );
            game.set([-1, 2, 2], wall(1.0));
        }
    }
}

#[test]
#[ignore = "a measurement, run with --release"]
fn cost_of_rooms_wall_to_wall() {
    // Built slab after slab, as `clone` does, all the time.
    let mut world = TestWorld::empty();
    for p in honeycomb_blocks() {
        world.set(p, wall(1.0));
    }
    let mut game = Game::new(world);
    let mut units: Vec<Duration> = Vec::new();
    for round in 0..6 {
        for x in -1..32 {
            game.now += 1;
            for p in honeycomb_blocks().filter(|p| p[0] == x) {
                let is_gone = round % 2 == 1 && p.iter().sum::<i32>() % 3 == 0;
                game.set(p, if is_gone { wall(2.0) } else { honeycomb(p) });
            }
            for _ in 0..4 {
                game.now += 1;
                let mut last = Instant::now();
                let mut left = 40;
                game.rooms
                    .search(game.now, &game.world, &|_: Pos, _: f32| -8.0, &mut || {
                        units.push(last.elapsed());
                        last = Instant::now();
                        left -= 1;
                        left > 0
                    });
                game.rooms.notices();
            }
        }
    }
    units.sort();
    let at = |share: f64| units[(units.len() as f64 * share) as usize];
    println!(
        "{} units: median {:?}, p99 {:?}, slowest {:?}",
        units.len(),
        at(0.5),
        at(0.99),
        units[units.len() - 1]
    );
}

// A change of the data files.

/// Greenhouses in a row along x, 20 blocks apart, all found.
fn street(houses: i32) -> Game {
    let mut world = TestWorld::empty();
    for i in 0..houses {
        world.add_box([i * 20, 0, 0], [9, 5, 9], 1.0, 0.3);
    }
    let mut game = Game::new(world);
    for i in 0..houses {
        game.light([i * 20 + 4, 0, 4], BURNER);
    }
    game.searches(11);
    game.ticks(600);
    game
}

/// The blocks mean something else now, which no event tells: every house has a loss of its own.
fn other_walls(game: &mut Game, houses: i32) {
    for i in 0..houses {
        for x in 0..9 {
            game.world.world.set([i * 20 + x, 5, 4], wall(5.0));
        }
    }
}

#[test]
fn after_a_change_of_the_data_every_room_is_searched_a_little_at_a_time() {
    let mut game = street(20);
    let before: Vec<Room> = (0..20).map(|i| game.room([i * 20, 0, 0])).collect();
    other_walls(&mut game, 20);
    game.births();
    game.rooms.recheck_all(game.now);
    for (i, room) in (0..).zip(&before) {
        assert_eq!(&game.room([i * 20, 0, 0]), room);
    }
    game.units = 4;
    game.searches(10);
    let done = |game: &Game| {
        let rooms = (0..).zip(&before);
        rooms
            .filter(|(i, room)| game.room([i * 20, 0, 0]).loss != room.loss)
            .count()
    };
    assert!(done(&game) < 5, "{} at once", done(&game));
    game.searches(100);
    assert_eq!(done(&game), 20);
    for (i, room) in (0..).zip(&before) {
        let after = game.room([i * 20, 0, 0]);
        assert_eq!(after.id, room.id);
        close(after.temp, room.temp, 1.2);
        close(after.loss, room.loss + 9.0 * 4.0, 0.1);
    }
    assert_eq!(game.births(), []);
    game.reads();
    game.searches(50);
    assert_eq!(game.reads(), 0);
}

#[test]
fn a_change_of_the_data_judges_sources_again() {
    // Outdoors, until the roof counts as one.
    let mut game = yard();
    for x in 0..9 {
        for z in 0..9 {
            game.world.world.set([x, 5, z], wall(1.0));
            for y in 0..5 {
                let old = game.world.world.cell([x, y, z]);
                let kind = Kind::Open;
                game.world.world.set([x, y, z], Cell { kind, ..old });
            }
        }
    }
    game.searches(50);
    assert!(matches!(game.rooms.at([4, 0, 4]), Heated::Boost(_)));
    game.rooms.recheck_all(game.now);
    game.searches(10);
    assert_eq!(game.room([4, 0, 4]).cells, 405);

    // In a volume too big for a room, until something in it counts as a wall.
    let mut game = cave();
    for x in 0..40 {
        for y in 0..40 {
            game.world.world.set([x, y, 5], wall(0.6));
        }
    }
    for y in 0..40 {
        for z in 0..5 {
            game.world.world.set([5, y, z], wall(0.6));
        }
    }
    game.searches(50);
    assert!(matches!(game.rooms.at([3, 0, 0]), Heated::Unclosed(_)));
    game.rooms.recheck_all(game.now);
    game.searches(10);
    assert_eq!(game.room([3, 0, 0]).cells, 5 * 40 * 5);
}

#[test]
fn a_change_of_the_data_leaves_a_frozen_room_alone_until_it_is_back() {
    let mut game = border_greenhouse();
    let before = game.room([-4, 0, 0]);
    game.unload([-1, 0]);
    game.world.world.set([1, 5, 1], wall(5.0));
    game.rooms.recheck_all(game.now);
    game.reads();
    game.ticks(200);
    assert_eq!(game.room([4, 0, 0]), before);
    assert_eq!(game.reads(), 0);
    game.load([-1, 0]);
    game.balance();
    game.searches(10);
    let after = game.room([4, 0, 0]);
    assert_eq!(after.id, before.id);
    close(after.loss, before.loss + 4.0, 0.1);
}

#[test]
fn a_change_of_the_data_keeps_a_saved_room_that_is_not_found_yet() {
    let mut game = border_greenhouse();
    let kept = game.rooms.save(game.now);
    for chunk in [[-1, 0], [0, 0]] {
        game.world.world.unload(chunk);
    }
    let mut game = restart(game, 0);
    game.searches(20);
    game.rooms.recheck_all(game.now);
    game.searches(20);
    assert_eq!(game.rooms.save(game.now), kept);
    for chunk in [[-1, 0], [0, 0]] {
        game.load(chunk);
    }
    game.rooms.source(game.now, [1, 0, 4], BURNER);
    game.searches(20);
    assert_eq!(game.room([0, 0, 0]).heat, BURNER);
}

#[test]
fn a_change_of_the_data_at_any_moment_of_a_search_is_not_lost() {
    let mut moment = 0;
    loop {
        let mut game = Game::new(low_hall());
        game.light([4, 0, 4], BURNER);
        game.now += QUIET;
        game.units = moment;
        let used = game.search();
        game.units = u32::MAX;
        for x in 0..4 {
            game.world.world.set([x, -1, 0], wall(5.0));
        }
        game.rooms.recheck_all(game.now);
        game.searches(30);
        let found = game.room([4, 0, 4]);
        let mut fresh = Game::with(game.world.world, Rooms::new(CAP));
        fresh.rooms.source(fresh.now, [4, 0, 4], BURNER);
        fresh.searches(11);
        let expected = fresh.room([4, 0, 4]);
        assert_eq!(found.cells, expected.cells, "after {moment} units");
        close(found.loss, expected.loss, 0.1);
        if used < moment {
            break;
        }
        moment += 1;
    }
    assert!(moment > 5);
}

#[test]
fn a_refused_room_is_tried_again_after_a_change_of_the_data() {
    // The hole to a frozen room is closed by what fills it according to the new data.
    let mut game = Game::new(twins());
    game.light([4, 0, 4], BURNER);
    game.light([11, 0, 4], BURNER);
    game.searches(11);
    let before = game.room([4, 0, 4]);
    game.unload([1, 0]);
    game.set([9, 2, 4], air());
    game.searches(50);
    game.world.world.set([9, 2, 4], wall(5.0));
    game.searches(50);
    assert_eq!(game.room([4, 0, 4]), before);
    game.rooms.recheck_all(game.now);
    game.searches(10);
    let after = game.room([4, 0, 4]);
    assert_eq!((after.id, after.cells), (before.id, 405));
    close(after.loss, before.loss + 4.0, 0.1);
}
