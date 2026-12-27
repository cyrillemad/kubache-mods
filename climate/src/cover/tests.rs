use std::time::Duration;

use climate_rules::calendar::{EventValues, Season, YEAR_TICKS};

use super::*;
use crate::state::OVERWORLD;
use crate::test_host::{AIR, BURNER_LIT, ICE, NETHER, SNOW, STONE, TestHost, WATER};

const CHUNK: [i32; 2] = [0, 0];
/// The first air above the ground.
const TOP: Pos = [8, 64, 8];
const POND: Pos = [3, 63, 3];

fn season(host: &mut TestHost, season: Season) {
    crate::api::set_season(host, season).unwrap();
    host.now += YEAR_TICKS / 8;
}

/// A winter that is colder than others by this, from now on.
fn event(host: &mut TestHost, temperature_offset: f32, precipitation: f32) {
    let values = EventValues {
        temperature_offset,
        precipitation,
        wind: 1.0,
        year_speed: 1.0,
        fade_ticks: 0,
    };
    state::change(host, "event", |climate, now| {
        assert!(
            climate
                .journal
                .start_event(now, "cold", "Cold", values, YEAR_TICKS)
        );
    });
}

/// The middle of winter in the plains, −3 °C, with a pond.
fn winter() -> TestHost {
    let mut host = TestHost::running();
    host.add_chunk(CHUNK, 64);
    host.put(POND, WATER);
    host.load(CHUNK);
    host.ticks(40);
    // Nothing falls in these tests, so it is still bare.
    season(&mut host, Season::Winter);
    host.ticks(40);
    host
}

fn now_sky(p: Pos) -> Option<Sky> {
    sky(OVERWORLD, p)
}

/// The game freezes the water at `p`.
fn freeze(host: &mut TestHost, p: Pos) {
    host.set(p, ICE);
    note_ice(OVERWORLD, p, true);
}

fn saved(host: &mut TestHost, chunk: [i32; 2], key: &str) -> Option<Tag> {
    let level = host.level_ref();
    let data = ground::chunk_data(host, level, chunk)?;
    get(&data, key).cloned()
}

/// Takes the chunk away for this long.
fn away(host: &mut TestHost, chunk: [i32; 2], ticks: i64) {
    let blocks = host.unload(chunk);
    host.ticks(1);
    host.now += ticks;
    let here = host.here;
    host.levels[here].chunks.insert(chunk, blocks);
    host.load(chunk);
}

fn count(host: &TestHost, chunk: [i32; 2], y: i32, block: crate::test_host::Block) -> usize {
    let columns = (0..256).map(|i| [chunk[0] * 16 + i % 16, y, chunk[1] * 16 + i / 16]);
    columns.filter(|p| host.block(*p) == Some(block)).count()
}

#[test]
fn the_plains_have_snow_but_no_ice_in_winter() {
    let mut host = winter();
    let want = Sky {
        snows: true,
        freezes: false,
        thaws: false,
        layers: 1,
    };
    assert_eq!(now_sky(TOP), Some(want));
    season(&mut host, Season::Summer);
    host.ticks(1);
    let want = Sky {
        snows: false,
        freezes: false,
        thaws: true,
        layers: 1,
    };
    assert_eq!(now_sky(TOP), Some(want));
}

#[test]
fn a_cold_winter_freezes_the_plains() {
    let mut host = winter();
    event(&mut host, -6.0, 1.5);
    host.ticks(1);
    let sky = now_sky(TOP).unwrap();
    assert!(sky.snows && sky.freezes && !sky.thaws);
    assert_eq!(sky.layers, 4, "heavy snow");
}

#[test]
fn a_thunderstorm_brings_drifts() {
    let mut host = winter();
    host.thunders = true;
    host.ticks(1);
    assert_eq!(now_sky(TOP).unwrap().layers, 4);
    host.thunders = false;
    host.ticks(1);
    assert_eq!(now_sky(TOP).unwrap().layers, 1);
}

#[test]
fn a_heater_outdoors_keeps_water_open() {
    let mut host = winter();
    event(&mut host, -4.0, 1.0);
    host.ticks(1);
    assert!(now_sky(POND).unwrap().freezes);
    host.set([4, 64, 3], BURNER_LIT);
    host.ticks(60);
    assert!(!now_sky(POND).unwrap().freezes, "next to the heater");
    assert!(now_sky([15, 64, 15]).unwrap().freezes, "far from it");
}

#[test]
fn ice_is_remembered_over_a_save() {
    let mut host = winter();
    assert!(!may_melt(OVERWORLD, POND));
    freeze(&mut host, POND);
    host.set([12, 63, 12], ICE);
    host.ticks(1);
    assert!(may_melt(OVERWORLD, POND));
    away(&mut host, CHUNK, 100);
    host.ticks(1);
    assert!(may_melt(OVERWORLD, POND));
    assert!(!may_melt(OVERWORLD, [12, 63, 12]), "a player's");
    note_ice(OVERWORLD, POND, false);
    host.ticks(1);
    assert!(!may_melt(OVERWORLD, POND));
}

#[test]
fn ice_broken_by_a_player_is_forgotten() {
    let mut host = winter();
    freeze(&mut host, POND);
    host.ticks(1);
    host.set(POND, AIR);
    host.set(POND, ICE);
    host.ticks(1);
    assert!(!may_melt(OVERWORLD, POND));
    // The same before the list of the chunk is read.
    freeze(&mut host, POND);
    host.ticks(1);
    away(&mut host, CHUNK, 100);
    host.set(POND, AIR);
    host.set(POND, ICE);
    host.ticks(1);
    assert!(!may_melt(OVERWORLD, POND));
}

#[test]
fn ice_that_freezes_before_the_list_is_read_is_added_to_it() {
    let mut host = winter();
    freeze(&mut host, POND);
    host.ticks(1);
    away(&mut host, CHUNK, 100);
    freeze(&mut host, [5, 63, 5]);
    host.ticks(1);
    assert!(may_melt(OVERWORLD, POND) && may_melt(OVERWORLD, [5, 63, 5]));
}

#[test]
fn settings_off_give_vanilla() {
    let mut host = winter();
    event(&mut host, -6.0, 1.0);
    host.ticks(1);
    data::TEST_COVER.set((true, false));
    let sky = now_sky(TOP).unwrap();
    assert!(sky.snows && !sky.freezes);
    data::TEST_COVER.set((false, true));
    assert_eq!(now_sky(TOP), None);
    away(&mut host, CHUNK, 2 * SETTLED);
    host.ticks(300);
    assert_eq!(count(&host, CHUNK, 64, SNOW), 0);
}

#[test]
fn the_nether_answers_nothing() {
    let mut host = winter();
    host.enter(1);
    host.load(CHUNK);
    host.ticks(40);
    assert_eq!(sky(NETHER, TOP), None);
    assert_eq!(sky("test:elsewhere", TOP), None);
}

#[test]
fn an_unknown_chunk_answers_nothing() {
    let mut host = winter();
    assert_eq!(now_sky([40, 64, 40]), None);
    host.load([2, 2]);
    assert_eq!(now_sky([40, 64, 40]), None, "nothing is known of it yet");
    host.ticks(40);
    assert!(now_sky([40, 64, 40]).is_some());
}

#[test]
fn a_chunk_back_in_winter_gets_its_snow() {
    let mut host = winter();
    away(&mut host, CHUNK, SETTLED);
    host.ticks(300);
    assert_eq!(count(&host, CHUNK, 64, SNOW), 255, "all but the pond");
    assert_eq!(host.block(POND), Some(WATER));
}

#[test]
fn a_chunk_back_in_spring_loses_snow_and_our_ice() {
    let mut host = winter();
    host.set(TOP, SNOW);
    let players = [12, 63, 12];
    host.set(players, ICE);
    freeze(&mut host, POND);
    host.ticks(1);
    away(&mut host, CHUNK, YEAR_TICKS / 4);
    host.ticks(300);
    assert_eq!(count(&host, CHUNK, 64, SNOW), 0);
    assert_eq!(host.block(POND), Some(WATER));
    assert_eq!(host.block(players), Some(ICE));
    assert!(!may_melt(OVERWORLD, POND));
}

#[test]
fn a_short_absence_changes_nothing() {
    let mut host = winter();
    away(&mut host, CHUNK, SETTLED / 2);
    host.ticks(300);
    assert_eq!(count(&host, CHUNK, 64, SNOW), 0);
}

#[test]
fn the_time_a_chunk_is_there_is_no_absence() {
    let mut host = winter();
    for _ in 0..8 {
        host.now += SETTLED / 4;
        host.ticks(2);
    }
    away(&mut host, CHUNK, 1000);
    host.ticks(300);
    assert_eq!(count(&host, CHUNK, 64, SNOW), 0);
}

/// Loaded, but out of reach of the game's own snowfall and thaw.
#[test]
fn a_chunk_that_does_not_tick_catches_up_while_loaded() {
    let mut host = winter();
    host.is_idle = true;
    for _ in 0..13 {
        host.now += SETTLED / 4;
        host.ticks(2);
    }
    host.ticks(300);
    assert_eq!(count(&host, CHUNK, 64, SNOW), 255);
    season(&mut host, Season::Summer);
    for _ in 0..13 {
        host.now += SETTLED / 4;
        host.ticks(2);
    }
    host.ticks(300);
    assert_eq!(count(&host, CHUNK, 64, SNOW), 0);
}

#[test]
fn a_new_or_old_world_chunk_has_snow_in_winter() {
    let mut host = winter();
    let new = [3, 3];
    host.add_chunk(new, 64);
    host.load(new);
    host.ticks(300);
    assert_eq!(count(&host, new, 64, SNOW), 256);
    let now = host.now;
    let Some(Tag::Long(since)) = saved(&mut host, new, COVER_AT) else {
        panic!("not saved");
    };
    assert!((now - 300..=now).contains(&since));
}

/// Leaves settle and grass spreads for a while in a chunk that was just made.
#[test]
fn a_new_chunk_that_still_changes_has_no_gaps_in_its_snow() {
    let mut host = winter();
    let new = [3, 3];
    host.add_chunk(new, 64);
    host.load(new);
    for x in 48..64 {
        host.set([x, 63, 50], STONE);
    }
    host.ticks(300);
    assert_eq!(count(&host, new, 64, SNOW), 256);
}

/// The snow that was made with the world stays until the game thaws it.
#[test]
fn a_new_chunk_keeps_its_snow_in_summer() {
    let mut host = winter();
    season(&mut host, Season::Summer);
    let new = [3, 3];
    host.add_chunk(new, 64);
    host.put([50, 64, 50], SNOW);
    host.load(new);
    host.ticks(300);
    assert_eq!(count(&host, new, 64, SNOW), 1);
}

#[test]
fn a_new_chunk_is_left_alone_without_snow_by_the_climate() {
    let mut host = winter();
    data::TEST_COVER.set((false, true));
    let new = [3, 3];
    host.add_chunk(new, 64);
    host.load(new);
    host.ticks(300);
    assert_eq!(count(&host, new, 64, SNOW), 0);
}

#[test]
fn the_work_is_shared_between_ticks() {
    let mut host = winter();
    away(&mut host, CHUNK, SETTLED);
    host.ticks(1);
    // The first tick had time for everything but the climate of the corners.
    let before = count(&host, CHUNK, 64, SNOW);
    let left = 255 - before;
    for i in 1..=left.min(20) {
        host.now += 1;
        host.work(Duration::ZERO);
        let snow = count(&host, CHUNK, 64, SNOW);
        assert!(snow <= before + i, "a column a tick");
    }
    for _ in 0..600 {
        host.now += 1;
        host.work(Duration::ZERO);
    }
    assert_eq!(count(&host, CHUNK, 64, SNOW), 255);
}

#[test]
fn an_unloaded_chunk_goes_on_later() {
    let mut host = winter();
    away(&mut host, CHUNK, SETTLED);
    let since = saved(&mut host, CHUNK, COVER_AT);
    for _ in 0..100 {
        host.now += 1;
        host.work(Duration::ZERO);
    }
    let some = count(&host, CHUNK, 64, SNOW);
    assert!((1..255).contains(&some), "{some}");
    assert_eq!(saved(&mut host, CHUNK, COVER_AT), since);
    away(&mut host, CHUNK, 10);
    host.ticks(300);
    assert_eq!(count(&host, CHUNK, 64, SNOW), 255);
    assert_ne!(saved(&mut host, CHUNK, COVER_AT), since);
}

#[test]
fn a_player_change_during_the_pass_is_kept() {
    let mut host = winter();
    away(&mut host, CHUNK, SETTLED);
    // The last column, which has its turn at the end. Under a roof that is gone again.
    let p = [15, 64, 15];
    host.set(p, STONE);
    host.set(p, AIR);
    host.ticks(300);
    assert_eq!(host.block(p), Some(AIR));
    assert_eq!(count(&host, CHUNK, 64, SNOW), 254);
}

#[test]
fn a_clock_that_was_set_back_makes_a_chunk_new() {
    let mut host = winter();
    away(&mut host, CHUNK, -YEAR_TICKS / 16);
    host.ticks(300);
    assert_eq!(count(&host, CHUNK, 64, SNOW), 255);
    let now = host.now;
    let Some(Tag::Long(since)) = saved(&mut host, CHUNK, COVER_AT) else {
        panic!("not saved");
    };
    assert!((now - 300..=now).contains(&since));
}
