use super::*;
use crate::heat::tests::{FIRE, INSIDE, greenhouse, restart, shell};
use crate::state::OVERWORLD;
use crate::test_host::{AIR, BURNER, BURNER_LIT, GLASS, NETHER, STONE, TestHost};
use climate_rules::calendar::{Season, YEAR_TICKS};

const FIELD: Pos = [8, 64, 14];
const WHEAT: &str = "minecraft:wheat";
const STAGE: i64 = 10_000;
const DAYS: i64 = 24_000;
const MINUTE: i64 = 1200;

/// A plant as the game keeps it, with stages of `STAGE` ticks.
#[derive(Clone, Debug, PartialEq)]
struct Plant {
    p: Pos,
    block: &'static str,
    mark: i64,
    left: Option<i64>,
    harm: i64,
    note: i32,
    due: i64,
    stages: u32,
    dead: Option<Answer>,
}

impl Plant {
    fn new(host: &TestHost, p: Pos, block: &'static str) -> Self {
        Plant {
            p,
            block,
            mark: host.now,
            left: Some(STAGE),
            harm: 0,
            note: 0,
            due: host.now,
            stages: 0,
            dead: None,
        }
    }

    fn ask(&self, host: &TestHost) -> Answer {
        answer(Ask {
            dimension: host.levels[host.here].level.dimension_id(),
            pos: self.p,
            block: self.block,
            from: self.mark,
            now: host.now,
            left: self.left,
            harm: self.harm,
            note: self.note,
        })
    }

    /// What the game does in a tick.
    fn tick(&mut self, host: &TestHost) {
        while self.dead.is_none() && self.due <= host.now {
            match self.ask(host) {
                Answer::Still {
                    left,
                    harm,
                    note,
                    look,
                } => {
                    assert!(look > host.now);
                    (self.left, self.harm, self.note) = (left, harm, note);
                    (self.mark, self.due) = (host.now, look);
                }
                Answer::Grown { at, harm, note } => {
                    assert!((self.mark..=host.now).contains(&at));
                    (self.left, self.harm, self.note) = (Some(STAGE), harm, note);
                    (self.mark, self.stages) = (at, self.stages + 1);
                }
                Answer::Wait { until } => {
                    assert!(until > host.now);
                    self.due = until;
                }
                dead @ Answer::Dead { .. } => self.dead = Some(dead),
            }
        }
    }

    /// Stages and the part of the next one, as of the last look.
    fn grown(&self) -> f64 {
        f64::from(self.stages) + 1.0 - self.left.unwrap() as f64 / STAGE as f64
    }
}

fn run(host: &mut TestHost, plants: &mut [&mut Plant], ticks: i64) {
    for _ in 0..ticks {
        host.ticks(1);
        plants.iter_mut().for_each(|plant| plant.tick(host));
    }
}

/// Looks at the plants now, whenever they are due.
fn look(host: &mut TestHost, plants: &mut [&mut Plant]) {
    plants.iter_mut().for_each(|plant| plant.due = 0);
    run(host, plants, 60);
}

fn season(host: &mut TestHost, season: Season) {
    crate::api::set_season(host, season).unwrap();
}

/// The middle of winter in the plains: −3 °C on average.
fn midwinter(host: &mut TestHost) {
    season(host, Season::Winter);
    host.now += YEAR_TICKS / 8;
}

fn summer(host: &mut TestHost) {
    season(host, Season::Summer);
    host.now += YEAR_TICKS / 8;
}

fn field() -> TestHost {
    let mut host = TestHost::running();
    host.add_chunk([0, 0], 64);
    host
}

/// Loads the only chunk of `field`.
fn begin(host: &mut TestHost) {
    host.load([0, 0]);
    host.ticks(1);
}

#[test]
fn a_new_plant_waits_only_until_its_place_is_known() {
    let mut host = field();
    summer(&mut host);
    begin(&mut host);
    let mut plant = Plant::new(&host, FIELD, WHEAT);
    plant.tick(&host);
    assert_eq!(plant.due, host.now + AGAIN);
    run(&mut host, &mut [&mut plant], AGAIN);
    assert_eq!(plant.due, host.now + LOOK_OUTDOORS);
    assert!(plant.note != 0 && plant.left < Some(STAGE));
    // Without another place to find out, there is no work.
    assert_eq!(with_plants(|plants| plants.waiting()), 0);
}

fn with_plants<R>(f: impl FnOnce(&mut Plants) -> R) -> R {
    ground::with_level(OVERWORLD, |level| f(&mut level.plants)).unwrap()
}

#[test]
fn a_field_outdoors_goes_by_the_daily_mean() {
    let mut host = field();
    midwinter(&mut host);
    begin(&mut host);
    host.day_time = 18_000;
    temperature_for_plants(OVERWORLD, FIELD);
    host.ticks(1);
    crate::api::tick(&mut host);
    let night = temperature_for_plants(OVERWORLD, FIELD).unwrap();
    host.day_time = 6000;
    assert_eq!(temperature_for_plants(OVERWORLD, FIELD), Some(night));
    assert!((night + 3.0).abs() < 0.1, "{night}");
    assert_eq!(speed_now(OVERWORLD, FIELD, WHEAT), Some(0.0));
}

#[test]
fn a_heat_source_nearby_warms_a_field() {
    let mut host = field();
    midwinter(&mut host);
    host.put([8, 64, 12], BURNER_LIT);
    begin(&mut host);
    host.ticks(60);
    temperature_for_plants(OVERWORLD, FIELD);
    host.ticks(1);
    let warm = temperature_for_plants(OVERWORLD, FIELD).unwrap();
    assert!(warm > 0.0, "{warm}");
    let mut plant = Plant::new(&host, FIELD, WHEAT);
    run(&mut host, &mut [&mut plant], 30 * MINUTE);
    assert_eq!(plant.dead, None);
    // Without it the field freezes.
    host.set([8, 64, 12], BURNER);
    run(&mut host, &mut [&mut plant], 27 * MINUTE);
    assert!(plant.dead.is_some());
}

#[test]
fn a_plant_in_a_room_goes_by_the_history_of_the_room() {
    let mut host = greenhouse(BURNER_LIT);
    midwinter(&mut host);
    host.ticks(12_000);
    let mut inside = Plant::new(&host, INSIDE, WHEAT);
    let mut outside = Plant::new(&host, FIELD, WHEAT);
    run(&mut host, &mut [&mut inside, &mut outside], 25_000);
    assert_eq!(inside.dead, None);
    assert_eq!(inside.stages, 2);
    assert_eq!(
        outside.dead,
        Some(Answer::Dead {
            state: "kubache_climate:withered_crop[crop=wheat]".to_owned(),
            drop: None,
        })
    );
    // Cooling down it grows ever slower: the parts add up, whenever one looks.
    host.set(FIRE, BURNER);
    let mut often = inside.clone();
    let start = inside.grown();
    for _ in 0..30 {
        run(&mut host, &mut [], 100);
        often.due = 0;
        often.tick(&host);
    }
    inside.due = 0;
    inside.tick(&host);
    let (once, often) = (inside.grown() - start, often.grown() - start);
    assert!((once - often).abs() < 0.01, "{once}, {often}");
    assert!(once < 0.95 * 3000.0 / STAGE as f64, "{once}");
}

/// Grown in three days with the chunk there or not.
fn three_days(is_there: bool, p: Pos, prepare: fn(&mut TestHost)) -> f64 {
    let mut host = greenhouse(BURNER_LIT);
    prepare(&mut host);
    host.ticks(12_000);
    let mut plant = Plant::new(&host, p, WHEAT);
    run(&mut host, &mut [&mut plant], 2 * MINUTE);
    let start = plant.grown();
    if is_there {
        run(&mut host, &mut [&mut plant], 3 * DAYS);
    } else {
        let blocks = host.unload([0, 0]);
        host.ticks(1);
        host.now += 3 * DAYS - 2;
        host.levels[0].chunks.insert([0, 0], blocks);
        host.load([0, 0]);
        host.ticks(1);
    }
    look(&mut host, &mut [&mut plant]);
    // The rooms need longer to come back, the plant must not take the time for a cold one.
    look(&mut host, &mut [&mut plant]);
    assert_eq!(plant.dead, None);
    plant.grown() - start
}

#[test]
fn the_time_away_is_the_same_as_the_time_present() {
    let spring: fn(&mut TestHost) = |host| {
        season(host, Season::Spring);
        host.now += YEAR_TICKS / 12;
    };
    let cases: [(Pos, fn(&mut TestHost)); 2] = [(INSIDE, midwinter), (FIELD, spring)];
    for (p, prepare) in cases {
        let there = three_days(true, p, prepare);
        let away = three_days(false, p, prepare);
        assert!(there > 1.0, "{there}");
        assert!((there - away).abs() < 0.02 * there, "{there}, {away}");
    }
}

#[test]
fn a_broken_wall_gives_twenty_minutes() {
    let mut host = greenhouse(BURNER);
    midwinter(&mut host);
    host.set(FIRE, BURNER_LIT);
    host.ticks(24_000);
    let mut plant = Plant::new(&host, INSIDE, WHEAT);
    run(&mut host, &mut [&mut plant], 5 * MINUTE + 777);
    assert!(temperature_for_plants(OVERWORLD, INSIDE).unwrap() > 18.0);
    // The whole wall and the fire.
    host.set(FIRE, AIR);
    for x in 2..13 {
        for y in 64..69 {
            host.set([x, y, 2], AIR);
        }
    }
    run(&mut host, &mut [&mut plant], 19 * MINUTE);
    assert_eq!(plant.dead, None);
    run(&mut host, &mut [&mut plant], 7 * MINUTE);
    assert!(plant.dead.is_some());
}

/// A greenhouse on the border of two chunks, with its burner in the second one.
fn border() -> TestHost {
    let mut host = TestHost::running();
    host.add_chunk([0, 0], 64);
    host.add_chunk([1, 0], 64);
    shell(&mut host, [12, 64, 3], [9, 5, 9], GLASS);
    for x in 12..21 {
        for z in 3..12 {
            host.put([x, 63, z], STONE);
        }
    }
    host.put([17, 64, 7], BURNER_LIT);
    midwinter(&mut host);
    host.load([0, 0]);
    host.load([1, 0]);
    host.ticks(24_000);
    host
}

/// `border` after a restart and `away` ticks, without its second chunk.
fn half_loaded(host: &mut TestHost, away: i64) {
    let blocks = host.levels[0].chunks[&[1, 0]].clone();
    // Not `unload`: it goes with the server.
    crate::state::store_all(host);
    host.levels[0].chunks.remove(&[1, 0]);
    restart(host);
    host.now += away;
    drop(blocks);
    host.ticks(1);
}

#[test]
fn a_plant_of_a_saved_room_waits_for_it_but_not_longer_than_a_minute() {
    let mut host = border();
    let mut plant = Plant::new(&host, [13, 64, 5], WHEAT);
    run(&mut host, &mut [&mut plant], 2 * MINUTE);
    let before = plant.grown();
    half_loaded(&mut host, 2 * DAYS);
    plant.due = 0;
    run(&mut host, &mut [&mut plant], PATIENCE - 100);
    assert_eq!(plant.grown(), before);
    run(&mut host, &mut [&mut plant], 200);
    // The burner went on all the time.
    assert_eq!(plant.dead, None);
    let grown = plant.grown() - before;
    assert!(grown > 0.9 * (2 * DAYS) as f64 / STAGE as f64, "{grown}");
}

#[test]
fn a_new_plant_near_a_lost_room_does_not_wait_for_ever() {
    let mut host = border();
    half_loaded(&mut host, 0);
    let mut plant = Plant::new(&host, [2, 64, 5], WHEAT);
    run(&mut host, &mut [&mut plant], PATIENCE + 100);
    assert!(matches!(Note::read(plant.note), Note::Outdoors(_)));
    run(&mut host, &mut [&mut plant], 21 * MINUTE);
    assert!(plant.dead.is_some());
}

#[test]
fn a_plant_in_a_room_that_is_half_there_grows_on() {
    let mut host = border();
    let mut plant = Plant::new(&host, [13, 64, 5], WHEAT);
    run(&mut host, &mut [&mut plant], 2 * MINUTE);
    let before = plant.grown();
    host.unload([1, 0]);
    run(&mut host, &mut [&mut plant], DAYS);
    assert_eq!(plant.dead, None);
    let grown = plant.grown() - before;
    assert!(grown > 0.85 * DAYS as f64 / STAGE as f64, "{grown}");
}

#[test]
fn a_jump_of_the_season_does_not_change_the_past() {
    let mut host = field();
    summer(&mut host);
    begin(&mut host);
    let mut plant = Plant::new(&host, FIELD, WHEAT);
    run(&mut host, &mut [&mut plant], 2 * AGAIN);
    let before = plant.grown();
    // Not at rest: a look is due only after the jump.
    run(&mut host, &mut [], 5000);
    midwinter(&mut host);
    host.now -= YEAR_TICKS / 8;
    look(&mut host, &mut [&mut plant]);
    let grown = plant.grown() - before;
    // At 25 °C the wheat grows with 7/8 of its speed.
    assert!((grown - 0.4375).abs() < 0.01, "{grown}");
}

#[test]
fn a_restart_adds_neither_growth_nor_harm() {
    let mut host = field();
    midwinter(&mut host);
    begin(&mut host);
    let mut plant = Plant::new(&host, FIELD, WHEAT);
    run(&mut host, &mut [&mut plant], 10 * MINUTE);
    plant.due = 0;
    plant.tick(&host);
    let (left, harm) = (plant.left, plant.harm);
    assert!((9 * MINUTE..=10 * MINUTE).contains(&harm), "{harm}");
    restart(&mut host);
    host.ticks(1);
    look(&mut host, &mut [&mut plant]);
    assert_eq!(plant.left, left);
    assert!(plant.harm - harm <= 62, "{}", plant.harm);
    run(&mut host, &mut [&mut plant], 9 * MINUTE);
    assert_eq!(plant.dead, None);
    run(&mut host, &mut [&mut plant], 2 * MINUTE);
    assert!(plant.dead.is_some());
}

/// The plant grows at full speed and lives in the middle of winter.
#[track_caller]
fn undisturbed_in_winter(block: &'static str, note: i32) {
    let mut host = field();
    midwinter(&mut host);
    begin(&mut host);
    let mut plant = Plant::new(&host, FIELD, block);
    (plant.note, plant.harm) = (note, 23_000);
    run(&mut host, &mut [&mut plant], 3 * STAGE + 10);
    assert_eq!((plant.dead.clone(), plant.stages), (None, 3));
    assert_eq!(plant.harm, 0);
    plant.left = None;
    look(&mut host, &mut [&mut plant]);
    assert_eq!(plant.dead, None);
}

#[test]
fn a_plant_without_a_row_grows_as_before() {
    undisturbed_in_winter("minecraft:chorus_flower", 0);
    assert_eq!(speed_now(OVERWORLD, FIELD, "minecraft:chorus_flower"), None);
}

#[test]
fn a_plant_grows_as_before_when_its_row_is_gone() {
    undisturbed_in_winter("gone:crop", Note::Room(20.0).write());
}

#[test]
fn growth_by_temperature_can_be_switched_off() {
    data::TEST_CROPS.set((false, true));
    undisturbed_in_winter(WHEAT, 0);
    assert_eq!(speed_now(OVERWORLD, FIELD, WHEAT), None);
}

#[test]
fn death_can_be_switched_off() {
    data::TEST_CROPS.set((true, false));
    let mut host = field();
    midwinter(&mut host);
    begin(&mut host);
    let mut plant = Plant::new(&host, FIELD, WHEAT);
    run(&mut host, &mut [&mut plant], 30 * MINUTE);
    assert_eq!((plant.dead, plant.stages, plant.harm), (None, 0, 0));
}

#[test]
fn a_ripe_plant_dies_too_and_a_sapling_becomes_a_dead_bush() {
    let mut host = field();
    midwinter(&mut host);
    begin(&mut host);
    let mut wheat = Plant::new(&host, FIELD, WHEAT);
    wheat.left = None;
    let mut acacia = Plant::new(&host, [3, 64, 3], "minecraft:acacia_sapling");
    let mut spruce = Plant::new(&host, [4, 64, 3], "minecraft:spruce_sapling");
    let plants = &mut [&mut wheat, &mut acacia, &mut spruce];
    run(&mut host, plants, 21 * MINUTE);
    assert!(wheat.dead.is_some());
    let bush = Answer::Dead {
        state: "minecraft:dead_bush".to_owned(),
        drop: None,
    };
    assert_eq!((acacia.dead, spruce.dead), (Some(bush), None));
}

#[test]
fn the_nether_has_its_own_temperature() {
    let mut host = TestHost::running();
    host.enter(1);
    host.add_chunk([0, 0], 64);
    host.load([0, 0]);
    host.ticks(1);
    let mut wheat = Plant::new(&host, FIELD, WHEAT);
    let mut wart = Plant::new(&host, [3, 64, 3], "minecraft:nether_wart");
    run(&mut host, &mut [&mut wheat, &mut wart], 21 * MINUTE);
    assert!(wheat.dead.is_some());
    assert_eq!((wart.dead, wart.stages), (None, 2));
    assert_eq!(temperature_for_plants(NETHER, FIELD), Some(45.0));
}

#[test]
fn plants_of_a_chunk_that_goes_are_forgotten() {
    let mut host = field();
    begin(&mut host);
    let plant = Plant::new(&host, FIELD, WHEAT);
    plant.ask(&host);
    host.unload([0, 0]);
    host.ticks(1);
    assert!(with_plants(
        |plants| plants.chunks.is_empty() && !plants.is_waiting()
    ));
}

#[test]
fn the_note_of_a_plant_survives_the_save() {
    for note in [
        Note::New,
        Note::Room(-12.3),
        Note::Room(20.0),
        Note::Outdoors(0.0),
        Note::Outdoors(7.9),
    ] {
        assert_eq!(Note::read(note.write()), note);
    }
}

#[test]
fn a_field_shares_the_work_on_its_weather() {
    let mut host = field();
    summer(&mut host);
    begin(&mut host);
    for round in 0..2 {
        for x in 0..16 {
            for z in 0..16 {
                Plant::new(&host, [x, 64, z], WHEAT).ask(&host);
            }
        }
        host.ticks(1);
        let courses = state::with(|climate| climate.courses.outdoors.len()).unwrap();
        assert!(courses <= round * 4, "{courses}");
    }
}

#[test]
fn a_greenhouse_shares_the_work_on_its_history() {
    let mut host = greenhouse(BURNER_LIT);
    midwinter(&mut host);
    host.ticks(12_000);
    let mut plants: Vec<Plant> = (0..3).map(|_| Plant::new(&host, INSIDE, WHEAT)).collect();
    let mut plants: Vec<&mut Plant> = plants.iter_mut().collect();
    host.ticks(100);
    plants[0].tick(&host);
    host.ticks(100);
    plants.iter_mut().for_each(|plant| plant.tick(&host));
    let histories = state::with(|climate| climate.courses.histories()).unwrap();
    assert_eq!(histories, 1);
    // All of them live by the same one, from whenever they were planted.
    assert!(plants.iter().all(|plant| plant.left < Some(STAGE)));
}

#[test]
fn another_mod_has_the_last_word_on_a_plant() {
    let row = |min| CropRow {
        plants: vec![(WHEAT.to_owned(), None)],
        crop: Crop {
            min,
            ..*data::tables().crops.crop(WHEAT).unwrap()
        },
        is_random: false,
    };
    let table = CropTable::new([row(1.0), row(2.0)]);
    assert_eq!(table.crop(WHEAT).unwrap().min, 2.0);
}

#[test]
fn bone_meal_works_unless_the_plant_stands_still() {
    let stops = |block| stops_bone_meal(OVERWORLD, FIELD, block);
    let mut host = field();
    midwinter(&mut host);
    begin(&mut host);
    assert!(!stops("minecraft:wheat"), "the place is not known yet");
    host.ticks(1);
    crate::api::tick(&mut host);
    assert!(stops("minecraft:wheat"));
    assert!(!stops("minecraft:short_grass"));
    data::TEST_CROPS.set((false, true));
    assert!(!stops("minecraft:wheat"));
    data::TEST_CROPS.set((true, true));
    season(&mut host, Season::Spring);
    host.now += YEAR_TICKS / 12;
    crate::api::tick(&mut host);
    // Slowly, but it grows.
    assert!(speed_now(OVERWORLD, FIELD, "minecraft:wheat").unwrap() < 1.0);
    assert!(!stops("minecraft:wheat"));
}

#[test]
fn wild_plants_take_only_a_part_of_their_chances() {
    const CANE: &str = "minecraft:sugar_cane";
    let missed = |block| {
        let rolls = (0..10_000).map(|n| n as f32 / 10_000.0);
        let missed = rolls.filter(|roll| misses_its_chance(OVERWORLD, FIELD, block, *roll));
        missed.count() as f32 / 10_000.0
    };
    let mut host = field();
    // Spring: too cool for the best speed, warm enough to grow.
    season(&mut host, Season::Spring);
    begin(&mut host);
    assert_eq!(missed(CANE), 0.0, "the place is not known yet");
    host.ticks(1);
    host.now += YEAR_TICKS / 12;
    crate::api::tick(&mut host);
    let speed = speed_now(OVERWORLD, FIELD, CANE).unwrap();
    assert!((0.1..0.9).contains(&speed), "{speed}");
    assert!((missed(CANE) - (1.0 - speed)).abs() < 0.03, "{speed}");
    // Its clock has the speed in it already.
    assert_eq!(missed("minecraft:wheat"), 0.0);
    crate::api::set_season(&mut host, Season::Winter).unwrap();
    host.now += YEAR_TICKS / 8;
    crate::api::tick(&mut host);
    assert_eq!(missed(CANE), 1.0);
}
