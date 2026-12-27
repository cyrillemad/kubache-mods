use super::*;
use crate::data::{CellTable, TEST_CAP};
use crate::state::OVERWORLD;
use crate::survey;
use crate::test_host::{
    AIR, BARS, BURNER, BURNER_LIT, Block, DOOR, DOOR_OPEN, FURNACE_LIT, GLASS, STONE, TestHost,
};
use climate_rules::rooms::Outside;
use climate_rules::search::Blocks;
use std::time::Duration;

pub(crate) const INSIDE: Pos = [6, 64, 6];
pub(crate) const FIRE: Pos = [7, 64, 7];

/// Puts blocks around a box of `size` cells from `min` on, over what is there.
pub(crate) fn shell(host: &mut TestHost, min: Pos, size: Pos, block: Block) {
    let ranges: [_; 3] = std::array::from_fn(|a| min[a] - 1..=min[a] + size[a]);
    let [xs, ys, zs] = ranges;
    for x in xs {
        for y in ys.clone() {
            for z in zs.clone() {
                let p = [x, y, z];
                let inside = (0..3).all(|a| (min[a]..min[a] + size[a]).contains(&p[a]));
                host.put(p, if inside { AIR } else { block });
            }
        }
    }
}

/// A greenhouse of 9×5×9 cells on the ground of chunk [0, 0], with a burner in the middle.
pub(crate) fn greenhouse(burner: Block) -> TestHost {
    let mut host = TestHost::running();
    host.add_chunk([0, 0], 64);
    shell(&mut host, [3, 64, 3], [9, 5, 9], GLASS);
    for x in 3..12 {
        for z in 3..12 {
            host.put([x, 63, z], STONE);
        }
    }
    host.put(FIRE, burner);
    host.load([0, 0]);
    host
}

fn warm() -> TestHost {
    let mut host = greenhouse(BURNER_LIT);
    host.ticks(600);
    assert_eq!(size(&host, INSIDE), Some((405, 0)));
    host
}

fn at(host: &TestHost, p: Pos) -> Reading {
    reading(host, host.level_ref(), p).expect("the chunk is loaded")
}

fn room(host: &TestHost, p: Pos) -> Option<Room> {
    match around(host, host.level_ref(), p)?.warmth {
        Warmth::Room(room) => Some(room),
        _ => None,
    }
}

fn size(host: &TestHost, p: Pos) -> Option<(u32, u32)> {
    room(host, p).map(|room| (room.cells, room.openings))
}

fn kept_sources(host: &mut TestHost, chunk: [i32; 2]) -> Option<Vec<Pos>> {
    let level = host.level_ref();
    let data = ground::chunk_data(host, level, chunk)?;
    let Tag::IntArray(sources) = get(&data, "sources")? else {
        return None;
    };
    let block = |s: &i32| {
        [
            chunk[0] * 16 + (s & 15),
            s >> 8,
            chunk[1] * 16 + (s >> 4 & 15),
        ]
    };
    Some(sources.iter().map(block).collect())
}

/// Stops the world and opens it again with the same saved data and blocks.
pub(crate) fn restart(host: &mut TestHost) {
    state::store_all(host);
    state::close();
    let level = host.levels[0].level;
    let here = host.here;
    host.enter(0);
    state::open(host, level);
    host.enter(here);
    let chunks: Vec<_> = host.levels[here].chunks.keys().copied().collect();
    for chunk in chunks {
        host.load(chunk);
    }
}

// Rooms.

#[test]
fn a_burner_that_was_there_before_the_mod_heats_its_greenhouse() {
    let mut host = greenhouse(BURNER_LIT);
    let outdoors = at(&host, INSIDE);
    assert_eq!(outdoors.place, Where::Outdoors);
    host.ticks(12);
    let found = room(&host, INSIDE).unwrap();
    assert_eq!((found.cells, found.openings, found.heat), (405, 0, 8000.0));
    // 4 walls and the roof of glass, the floor of stone.
    assert!(
        (found.loss - (261.0 + 81.0 * 0.6)).abs() < 0.1,
        "{}",
        found.loss
    );
    host.ticks(24_000);
    let warm = at(&host, INSIDE);
    assert_eq!(
        warm.place,
        Where::Room {
            cells: 405,
            openings: 0
        }
    );
    let more = warm.temperature - outdoors.temperature;
    assert!((more - 8000.0 / found.loss).abs() < 0.5, "{more}");
    assert_eq!(kept_sources(&mut host, [0, 0]), Some(vec![FIRE]));
}

#[test]
fn a_burner_is_heard_when_it_is_lit_and_put_out() {
    let mut host = greenhouse(BURNER);
    host.ticks(60);
    assert_eq!(size(&host, INSIDE), None);
    host.set(FIRE, BURNER_LIT);
    host.ticks(12);
    assert_eq!(size(&host, INSIDE), Some((405, 0)));
    host.set(FIRE, BURNER);
    host.ticks(1);
    assert_eq!(room(&host, INSIDE).unwrap().heat, 0.0);
}

#[test]
fn holes_in_the_roof_are_openings_and_bars_close_them() {
    let mut host = warm();
    let (roof, wall) = ([5, 69, 5], [2, 65, 5]);
    // The column under the hole sees the sky: 20 faces of it to the rest of the room.
    host.set(roof, AIR);
    host.ticks(12);
    assert_eq!(size(&host, INSIDE), Some((400, 20)));
    host.set(roof, BARS);
    host.ticks(12);
    assert_eq!(size(&host, INSIDE), Some((406, 1)));
    host.set(roof, GLASS);
    host.set(wall, AIR);
    host.ticks(12);
    // The hole itself has glass above.
    assert_eq!(size(&host, INSIDE), Some((406, 1)));
    host.set(wall, GLASS);
    host.ticks(12);
    assert_eq!(size(&host, INSIDE), Some((405, 0)));
}

#[test]
fn a_roof_built_in_one_tick_closes_a_room() {
    let mut host = greenhouse(BURNER_LIT);
    for x in 3..12 {
        for z in 3..12 {
            host.put([x, 68, z], AIR);
            host.put([x, 69, z], AIR);
        }
    }
    host.ticks(60);
    assert_eq!(size(&host, INSIDE), None);
    // Every column gets a block of glass that moves up by one before the tick is over.
    for x in 3..12 {
        for z in 3..12 {
            host.set([x, 68, z], GLASS);
            host.set([x, 69, z], GLASS);
            host.set([x, 68, z], AIR);
        }
    }
    host.ticks(12);
    assert_eq!(size(&host, INSIDE), Some((405, 0)));
}

#[test]
fn a_door_changes_the_loss_at_once() {
    let mut host = warm();
    host.set([2, 64, 5], DOOR);
    host.ticks(12);
    let closed = room(&host, INSIDE).unwrap();
    host.set([2, 64, 5], DOOR_OPEN);
    host.ticks(1);
    let open = room(&host, INSIDE).unwrap();
    assert!((open.loss - closed.loss - (8.0 - 0.3)).abs() < 0.01);
}

#[test]
fn a_furnace_in_the_wall_heats_the_room() {
    let mut host = greenhouse(BURNER);
    host.ticks(12);
    host.set([2, 64, 5], FURNACE_LIT);
    host.ticks(12);
    assert_eq!(room(&host, INSIDE).unwrap().heat, 1500.0);
    assert_eq!(kept_sources(&mut host, [0, 0]).map(|s| s.len()), Some(2));
    host.set([2, 64, 5], GLASS);
    host.ticks(1);
    assert_eq!(kept_sources(&mut host, [0, 0]), Some(vec![FIRE]));
    assert_eq!(room(&host, INSIDE).unwrap().heat, 0.0);
}

// What a place is.

#[test]
fn a_place_is_a_room_unclosed_underground_or_outdoors() {
    let mut host = greenhouse(BURNER_LIT);
    host.load([1, 0]);
    // A cave over the cap, whose ceiling is 4 blocks below the ground.
    shell(&mut host, [17, 50, 1], [14, 10, 14], STONE);
    assert!(14 * 10 * 14 > TEST_CAP);
    host.set([20, 59, 5], BURNER_LIT);
    host.set([28, 51, 12], BURNER_LIT);
    host.ticks(40);
    let place = |p| at(&host, p).place;
    let inside = Where::Room {
        cells: 405,
        openings: 0,
    };
    assert_eq!(place(INSIDE), inside);
    assert_eq!(place([20, 58, 5]), Where::Unclosed);
    assert_eq!(place([28, 58, 12]), Where::Outdoors);
    // Deep down, too, "not closed" tells the player more.
    assert_eq!(place([28, 50, 12]), Where::Unclosed);
    assert_eq!(place([20, 50, 5]), Where::Underground);
    assert_eq!(place([1, 64, 1]), Where::Outdoors);
    assert_eq!(reading(&host, host.level_ref(), [40, 64, 0]), None);
    // Warmer next to the burner.
    let cave = |p| at(&host, p).temperature - around(&host, host.level_ref(), p).unwrap().outdoors;
    assert!(cave([20, 58, 5]) > 10.0);
    assert_eq!(cave([28, 58, 12]), 0.0);
}

#[test]
fn a_burner_under_the_sky_warms_the_air_around() {
    let mut host = TestHost::running();
    host.load([0, 0]);
    host.set(FIRE, BURNER_LIT);
    host.ticks(1);
    let near = around(&host, host.level_ref(), INSIDE).unwrap();
    assert!(matches!(near.warmth, Warmth::Boost(more) if more > 10.0));
    assert_eq!(at(&host, INSIDE).place, Where::Outdoors);
}

#[test]
fn the_nether_has_rooms_without_a_ground() {
    let mut host = TestHost::running();
    host.enter(1);
    host.add_chunk([0, 0], 64);
    shell(&mut host, [3, 40, 3], [9, 5, 9], STONE);
    host.put([7, 40, 7], BURNER_LIT);
    host.load([0, 0]);
    host.ticks(600);
    let reading = at(&host, [6, 41, 6]);
    let closed = Where::Room {
        cells: 405,
        openings: 0,
    };
    assert_eq!(reading.place, closed);
    // The equilibrium is that of the outside, which is above 40.
    assert!((reading.temperature - 45.0).abs() < 0.1);
}

// Saving.

#[test]
fn rooms_come_back_after_a_restart() {
    let mut host = warm();
    let before = room(&host, INSIDE).unwrap();
    assert!(before.temp > 5.0 + at(&host, [1, 64, 1]).temperature);
    restart(&mut host);
    assert_eq!(size(&host, INSIDE), None);
    host.ticks(2);
    let after = room(&host, INSIDE).unwrap();
    // One step of the temperatures lies between them.
    assert!((after.temp - before.temp).abs() < 0.3);
    assert_eq!((after.cells, after.heat), (405, 8000.0));
}

#[test]
fn saved_rooms_survive_the_way_through_nbt() {
    let room = |tick, sources: Vec<Pos>| SavedRoom {
        tick,
        temp: 19.25,
        cells: 499_999,
        loss: 285.3,
        depth_k: 0.75,
        heat: 9500.0,
        center: [-5, 64, 1_000_000],
        sources,
        fed: vec![
            Fed {
                p: [1, -60, 3],
                supply: Supply {
                    heat: 8000.0,
                    fuel: 1.5e12,
                    limit: Some(-3.5),
                },
                since: Some(-7),
                gone: 1 << 33,
            },
            Fed {
                p: [-4, 5, 6],
                supply: Supply {
                    heat: 1000.0,
                    fuel: f64::INFINITY,
                    limit: None,
                },
                since: None,
                gone: 0,
            },
        ],
        past: vec![
            Piece {
                from: -5,
                temp: 20.5,
            },
            Piece {
                from: 1 << 35,
                temp: -3.25,
            },
        ],
    };
    let rooms = vec![
        room(-3, vec![]),
        room(1 << 40, vec![[1, -60, 3], [-4, 5, 6]]),
    ];
    let data = to_nbt(&rooms, None);
    assert_eq!(from_nbt(&data), Some(rooms.clone()));

    let mut newer = data.clone();
    put(&mut newer, "v", Tag::Int(VERSION + 1));
    assert_eq!(from_nbt(&newer), None);
    let kept = to_nbt(&rooms, Some(&newer));
    assert_eq!(get(&kept, UNREAD), Some(&Tag::Compound(newer)));
    assert_eq!(from_nbt(&Compound::new()), None);
}

#[test]
fn a_save_of_the_first_version_has_no_supplies() {
    let mut host = warm();
    state::store_all(&mut host);
    let level = host.level_ref();
    let data = ROOMS.read(&mut host, level, Holder::Level).unwrap();
    let mut rooms = from_nbt(&data.unwrap()).unwrap();
    assert_eq!(rooms[0].fed[0].p, FIRE);
    rooms[0].fed.clear();
    let mut old = Compound::new();
    put(&mut old, "v", Tag::Int(VERSION));
    let mut new = to_nbt(&rooms, None);
    let Some(Tag::List(list)) = new.remove(&"rooms".into()) else {
        panic!("no rooms");
    };
    let without = list.into_iter().map(|room| match room {
        Tag::Compound(mut room) => {
            assert!(room.remove(&"fed".into()).is_some());
            Tag::Compound(room)
        }
        other => other,
    });
    put(&mut old, "rooms", Tag::List(without.collect()));
    assert_eq!(from_nbt(&old), Some(rooms));
}

#[test]
fn a_room_away_goes_through_the_days_of_the_journal() {
    let mut host = warm();
    let before = room(&host, INSIDE).unwrap();
    let start = host.now;
    let place = |host: &TestHost, from: i64| {
        let level = host.level_ref();
        ground::with_land(host, level, |land| {
            Outside::days(land, before.center, before.depth_k, from, host.now)
        })
        .unwrap()
    };
    host.now += 480_000;
    let calm = place(&host, start);
    assert!(calm.len() >= 20 && calm[0].from == start, "{calm:?}");
    let values = climate_rules::calendar::EventValues {
        temperature_offset: -20.0,
        precipitation: 1.0,
        wind: 1.0,
        year_speed: 1.0,
        fade_ticks: 0,
    };
    state::change(&mut host, "test", |climate, _| {
        let from = start + 100_000;
        assert!(
            climate
                .journal
                .start_event(from, "a:b", "B", values, 200_000)
        );
    });
    let cold = place(&host, start);
    let at = |days: &[climate_rules::crops::Piece], tick: i64| {
        days.iter()
            .rfind(|day| day.from <= start + tick)
            .unwrap()
            .temp
    };
    assert!(at(&cold, 200_000) < at(&calm, 200_000) - 15.0);
    assert!((at(&cold, 50_000) - at(&calm, 50_000)).abs() < 0.01);
    assert!((at(&cold, 400_000) - at(&calm, 400_000)).abs() < 0.01);
}

#[test]
fn rooms_of_another_format_are_kept_beside_the_new_ones() {
    let mut host = greenhouse(BURNER_LIT);
    let level = host.level_ref();
    let mut newer = Compound::new();
    put(&mut newer, "v", Tag::Int(VERSION + 1));
    let written = ROOMS.write(&mut host, level, Holder::Level, newer.clone());
    assert_eq!(written, Ok(()));
    host.ticks(12);
    for _ in 0..2 {
        restart(&mut host);
        host.ticks(12);
        let data = ROOMS
            .read(&mut host, level, Holder::Level)
            .unwrap()
            .unwrap();
        assert_eq!(get(&data, UNREAD), Some(&Tag::Compound(newer.clone())));
        assert_eq!(from_nbt(&data).unwrap().len(), 1);
    }
}

#[test]
fn a_room_with_a_number_that_is_not_finite_is_damaged() {
    let room = SavedRoom {
        tick: 5,
        temp: 20.0,
        cells: 27,
        loss: 1.0,
        depth_k: 0.5,
        heat: 3.0,
        center: INSIDE,
        sources: vec![FIRE],
        fed: Vec::new(),
        past: Vec::new(),
    };
    assert_eq!(
        from_nbt(&to_nbt(&[room.clone()], None)),
        Some(vec![room.clone()])
    );
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let damages: [fn(&mut SavedRoom, f32); 4] = [
            |room, bad| room.temp = bad,
            |room, bad| room.loss = bad,
            |room, bad| room.depth_k = bad,
            |room, bad| room.heat = bad,
        ];
        for damage in damages {
            let mut damaged = room.clone();
            damage(&mut damaged, bad);
            assert_eq!(from_nbt(&to_nbt(&[room.clone(), damaged], None)), None);
        }
    }
}

#[test]
fn rooms_that_cannot_be_read_are_not_overwritten() {
    let mut host = warm();
    state::store_all(&mut host);
    let level = host.level_ref();
    let saved = ROOMS.read(&mut host, level, Holder::Level).unwrap();
    state::close();
    state::open(&mut host, level);
    host.load([0, 0]);
    host.saved.broken = true;
    host.ticks(30);
    host.saved.broken = false;
    state::store_all(&mut host);
    assert_eq!(ROOMS.read(&mut host, level, Holder::Level).unwrap(), saved);
}

#[test]
fn rooms_of_a_level_that_is_not_in_place_are_saved_there() {
    let mut host = warm();
    let level = host.level_ref();
    host.enter(1);
    state::store_all(&mut host);
    let command = "execute in minecraft:overworld run climate save";
    assert_eq!(host.commands.ran, [command]);
    host.enter(0);
    assert_eq!(ROOMS.read(&mut host, level, Holder::Level), Ok(None));
    state::store_all(&mut host);
    assert_eq!(host.commands.ran.len(), 1);
    let data = ROOMS
        .read(&mut host, level, Holder::Level)
        .unwrap()
        .unwrap();
    assert_eq!(from_nbt(&data).unwrap()[0].sources, [FIRE]);
}

#[test]
fn a_save_command_that_does_nothing_is_noticed() {
    let mut host = warm();
    let level = host.level_ref();
    // The test host only writes commands down.
    assert!(!state::save_rooms_in(&mut host, OVERWORLD));
    assert!(save(&mut host, level, OVERWORLD));
    assert!(!state::save_rooms_in(&mut host, OVERWORLD));
}

#[test]
fn the_last_room_leaves_the_save_too() {
    let mut host = warm();
    state::store_all(&mut host);
    host.set(FIRE, AIR);
    host.ticks(200_000 / 20 * 3);
    assert_eq!(size(&host, INSIDE), None);
    assert_eq!(unsaved(), [OVERWORLD]);
    state::store_all(&mut host);
    let level = host.level_ref();
    let data = ROOMS
        .read(&mut host, level, Holder::Level)
        .unwrap()
        .unwrap();
    assert_eq!(from_nbt(&data), Some(vec![]));
    assert!(unsaved().is_empty());
}

// Chunks and lists of sources.

#[test]
fn a_room_waits_for_its_chunk() {
    let mut host = warm();
    let before = room(&host, INSIDE).unwrap();
    host.set([5, 69, 5], AIR);
    let blocks = host.unload([0, 0]);
    host.ticks(3000);
    host.levels[0].chunks.insert([0, 0], blocks);
    host.load([0, 0]);
    host.ticks(1);
    let back = room(&host, INSIDE).unwrap();
    assert_eq!((back.id, back.heat), (before.id, 8000.0));
    assert!(back.temp > before.temp + 5.0, "it was heated all the time");
    // The hole made in the last tick of the chunk is not forgotten.
    host.ticks(12);
    assert_eq!(size(&host, INSIDE), Some((400, 20)));
}

#[test]
fn a_list_that_is_wrong_is_corrected() {
    let mut host = warm();
    // Without an event, as a bulk write does it.
    host.put(FIRE, AIR);
    host.put([5, 64, 5], BURNER_LIT);
    host.ticks(11_000);
    assert_eq!(kept_sources(&mut host, [0, 0]), Some(vec![FIRE]));
    host.ticks(1100);
    let moved = vec![[5, 64, 5]];
    assert_eq!(kept_sources(&mut host, [0, 0]), Some(moved.clone()));
    assert_eq!(room(&host, INSIDE).unwrap().heat, 8000.0);

    // At once if the chunk loads with a list that does not fit.
    host.put([5, 64, 5], AIR);
    host.put(FIRE, BURNER_LIT);
    restart(&mut host);
    host.ticks(12);
    assert_eq!(kept_sources(&mut host, [0, 0]), Some(vec![FIRE]));
    assert_eq!(room(&host, INSIDE).unwrap().heat, 8000.0);
}

#[test]
fn a_change_of_the_data_reaches_every_room() {
    let mut host = warm();
    let before = room(&host, INSIDE).unwrap();
    ground::data_changed();
    host.snapshots.set(0);
    host.ticks(15);
    assert_eq!(host.snapshots.get(), 0, "the same data asks for nothing");
    data::use_test_cells(2.0);
    ground::data_changed();
    host.ticks(15);
    let after = room(&host, INSIDE).unwrap();
    assert_eq!(after.id, before.id);
    assert!((after.loss - before.loss - 261.0).abs() < 0.1);
    data::use_test_cells(1.0);
}

// Time.

#[test]
fn without_time_every_tick_does_one_step() {
    let mut host = greenhouse(BURNER_LIT);
    for tick in 0..500 {
        host.now += 1;
        host.snapshots.set(0);
        host.work(Duration::ZERO);
        assert!(host.snapshots.get() <= 2, "tick {tick}");
    }
    assert_eq!(size(&host, INSIDE), Some((405, 0)));
}

#[test]
fn an_idle_world_reads_no_chunk() {
    let mut host = warm();
    host.snapshots.set(0);
    host.ticks(1000);
    // The profile of the room is known, too.
    assert_eq!(host.snapshots.get(), 0);
}

#[test]
fn changes_that_mean_nothing_to_rooms_are_not_kept() {
    let mut host = warm();
    let waits = || with_level(OVERWORLD, |level| !level.heat.changes.is_empty()).unwrap();
    host.set([5, 64, 5], crate::test_host::LEAVES);
    assert!(!waits());
    host.set([5, 64, 5], BARS);
    assert!(waits(), "bars cover the sky");
}

#[test]
fn rooms_go_back_when_the_work_panics() {
    let mut host = warm();
    let before = room(&host, INSIDE);
    let broken = std::panic::catch_unwind(|| {
        let known = with_level(OVERWORLD, |level| level.heat.rooms.take()).flatten();
        let _borrowed = Borrowed {
            dimension: OVERWORLD,
            known,
        };
        panic!("a bug in the search");
    });
    assert!(broken.is_err());
    assert_eq!(room(&host, INSIDE), before);
    host.ticks(1);
}

#[test]
fn a_change_during_a_search_waits_for_the_next_tick() {
    let mut host = warm();
    let known = with_level(OVERWORLD, |level| level.heat.rooms.take()).flatten();
    let borrowed = Borrowed {
        dimension: OVERWORLD,
        known,
    };
    host.set([5, 69, 5], AIR);
    drop(borrowed);
    host.ticks(12);
    assert_eq!(size(&host, INSIDE), Some((400, 20)));
}

#[test]
fn the_view_agrees_with_what_was_built() {
    let host = greenhouse(BURNER_LIT);
    let tables = data::tables();
    let view = View::new(&host, host.level_ref(), OVERWORLD, &tables);
    assert_eq!(view.cell(FIRE).heat, 8000.0);
}

// A survey that takes several ticks.

/// Lights the burner of a greenhouse or puts it out between two sections of a survey of its
/// chunk, and lets the room settle.
fn switched_during_a_survey(before: Block, after: Block) -> TestHost {
    let mut host = greenhouse(before);
    // Another section to look through.
    host.put([14, 50, 14], BURNER);
    host.ticks(600);
    let running = || with_level(OVERWORLD, |level| level.heat.survey.has_found(FIRE)) == Some(true);
    let mut ticks = 0;
    while !running() {
        host.now += 1;
        host.work(Duration::ZERO);
        ticks += 1;
        assert!(ticks < 13_000, "the chunk is not looked through again");
    }
    host.set(FIRE, after);
    host.ticks(400);
    host
}

#[test]
fn a_burner_that_goes_out_during_a_survey_stays_out() {
    let host = switched_during_a_survey(BURNER_LIT, BURNER);
    assert_eq!(room(&host, INSIDE).unwrap().heat, 0.0);
}

#[test]
fn a_burner_lit_during_a_survey_stays_lit() {
    let host = switched_during_a_survey(BURNER, BURNER_LIT);
    assert_eq!(room(&host, INSIDE).unwrap().heat, 8000.0);
}

// Rivers.

/// Loads a square of chunks around the greenhouse in a land of rivers only.
fn river_greenhouse() -> TestHost {
    let mut host = greenhouse(BURNER_LIT);
    host.levels[0].biome = |_, _| "minecraft:river";
    for x in -5..=5 {
        for z in -5..=5 {
            if [x, z] != [0, 0] {
                host.load([x, z]);
            }
        }
    }
    host
}

#[test]
fn a_reading_among_rivers_takes_each_chunk_once() {
    let host = river_greenhouse();
    // Nothing is measured yet. The rings around the four corners meet 57 chunks.
    host.snapshots.set(0);
    at(&host, INSIDE);
    assert!(host.snapshots.get() <= 57, "{}", host.snapshots.get());
}

#[test]
fn dropped_profiles_come_back_one_corner_a_step() {
    let mut host = river_greenhouse();
    host.ticks(600);
    let before = room(&host, INSIDE).unwrap();
    ground::data_changed();
    let mut read = 0;
    for tick in 0..60 {
        host.now += 1;
        host.biomes.set(0);
        host.work(Duration::ZERO);
        // The corner itself and 8 columns in each of 4 rings.
        assert!(
            host.biomes.get() <= 33,
            "{} in tick {tick}",
            host.biomes.get()
        );
        read += host.biomes.get();
    }
    assert!(
        read >= 4 * 33,
        "the corners are not looked up again: {read}"
    );
    let after = room(&host, INSIDE).unwrap();
    assert!((after.temp - before.temp).abs() < 1.0);
}

#[test]
fn a_saved_room_by_a_river_was_in_the_climate_around_all_the_time() {
    let mut host = river_greenhouse();
    host.levels[0].biome = |x, _| match x.abs() < 32 {
        true => "minecraft:river",
        false => "minecraft:desert",
    };
    host.ticks(30_000);
    let before = room(&host, INSIDE).unwrap();
    state::store_all(&mut host);
    host.now += 100_000;
    restart(&mut host);
    host.ticks(40);
    let after = room(&host, INSIDE).unwrap();
    assert!(
        (after.temp - before.temp).abs() < 1.0,
        "{} became {}",
        before.temp,
        after.temp
    );
}

// Many of one kind.

/// A hole in the roof and a pillar below it: five changes in one column.
fn rebuild_a_column(host: &mut TestHost) {
    host.set([5, 69, 5], AIR);
    for y in 64..68 {
        host.set([5, y, 5], STONE);
    }
    host.now += 1;
}

fn untold(host: &TestHost) -> usize {
    let dimension = host.level_ref().dimension_id();
    let told = with_level(dimension, |level| {
        level.heat.rooms.as_ref().map(|k| k.told.len())
    });
    told.flatten().unwrap()
}

#[test]
fn a_column_is_told_block_by_block() {
    let mut host = warm();
    rebuild_a_column(&mut host);
    for left in [5, 4, 3] {
        host.work(Duration::ZERO);
        assert_eq!(untold(&host), left);
    }
    host.ticks(1);
    assert_eq!(untold(&host), 0);
}

#[test]
fn a_column_half_told_survives_an_unload() {
    let mut whole = warm();
    rebuild_a_column(&mut whole);
    whole.ticks(60);
    let mut half = warm();
    rebuild_a_column(&mut half);
    half.work(Duration::ZERO);
    half.work(Duration::ZERO);
    let blocks = half.unload([0, 0]);
    half.ticks(5);
    assert_eq!(untold(&half), 0);
    half.levels[0].chunks.insert([0, 0], blocks);
    half.load([0, 0]);
    half.ticks(60);
    assert!(size(&whole, INSIDE).is_some_and(|size| size.1 > 0));
    assert_eq!(size(&half, INSIDE), size(&whole, INSIDE));
}

#[test]
fn many_new_sources_in_a_chunk_are_listed_fast() {
    let time = |layers: i32| {
        let mut host = TestHost::running();
        host.load([0, 0]);
        host.ticks(100);
        for i in 0..layers * 256 {
            host.set([i & 15, 70 + (i >> 8), i >> 4 & 15], BURNER);
        }
        host.now += 1;
        let start = Instant::now();
        host.work(Duration::ZERO);
        let took = start.elapsed();
        let sources = kept_sources(&mut host, [0, 0]).unwrap();
        assert_eq!(sources.len() as i32, layers * 256);
        took
    };
    let best = |layers| (0..5).map(|_| time(layers)).min().unwrap();
    // 16 times as many: a step that is quadratic takes 256 times as long.
    let (few, many) = (best(4), best(64));
    assert!(many < few * 64, "{few:?} for 1024, {many:?} for 16384");
}

// Failures and old data.

#[test]
fn rooms_that_were_not_written_are_still_unsaved() {
    let mut host = warm();
    state::store_all(&mut host);
    host.set(FIRE, AIR);
    host.ticks(30_000);
    assert_eq!(size(&host, INSIDE), None);
    host.saved.broken = true;
    state::store_all(&mut host);
    host.saved.broken = false;
    assert_eq!(unsaved(), [OVERWORLD]);
}

#[test]
fn a_chunk_that_missed_a_change_of_the_sources_is_looked_through_again() {
    let mut host = greenhouse(BURNER_LIT);
    host.put([2, 64, 5], FURNACE_LIT);
    data::use_test_tables(CellTable::for_tests(1.0, false));
    ground::data_changed();
    host.ticks(600);
    assert_eq!(kept_sources(&mut host, [0, 0]), Some(vec![FIRE]));
    let blocks = host.unload([0, 0]);
    host.ticks(1);
    // Furnaces give heat from now on.
    data::use_test_cells(1.0);
    ground::data_changed();
    host.ticks(1);
    host.levels[0].chunks.insert([0, 0], blocks);
    host.load([0, 0]);
    host.ticks(60);
    assert_eq!(kept_sources(&mut host, [0, 0]).map(|s| s.len()), Some(2));
    assert_eq!(room(&host, INSIDE).unwrap().heat, 9500.0);
}

#[test]
fn a_list_that_only_noted_a_change_is_not_good_for_the_next_load() {
    let mut host = greenhouse(BURNER_LIT);
    host.put([2, 64, 5], FURNACE_LIT);
    data::use_test_tables(CellTable::for_tests(1.0, false));
    ground::data_changed();
    host.ticks(600);
    // Furnaces give heat from now on, and the chunk goes before anyone looks for them.
    data::use_test_cells(1.0);
    ground::data_changed();
    host.set([3, 64, 5], BURNER_LIT);
    host.work(Duration::ZERO);
    assert_eq!(kept_sources(&mut host, [0, 0]).map(|s| s.len()), Some(2));
    let level = host.level_ref();
    let data = ground::chunk_data(&mut host, level, [0, 0]).unwrap();
    assert!(survey::sources_of(&data, &data::tables().cells).is_none());
}

#[test]
fn a_list_checked_after_a_change_of_the_sources_is_good_for_the_next_load() {
    let mut host = warm();
    data::use_test_tables(CellTable::for_tests(1.0, false));
    ground::data_changed();
    host.ticks(60);
    let level = host.level_ref();
    let data = ground::chunk_data(&mut host, level, [0, 0]).unwrap();
    assert!(survey::sources_of(&data, &data::tables().cells).is_some());
    data::use_test_cells(1.0);
    assert!(survey::sources_of(&data, &data::tables().cells).is_none());
}

mod api {
    use super::*;

    use crate::api::{self, ApiError, Change, Sky};
    use std::cell::{Cell, RefCell};
    use std::sync::Once;

    const COLD: &str = "kubache_climate:cold_winter";

    thread_local! {
        static TOLD: RefCell<Vec<Change>> = const { RefCell::new(Vec::new()) };
    }

    /// What was told of the rooms since the last call, at the end of a server tick.
    fn told(host: &mut TestHost) -> Vec<Change> {
        api::tick(host);
        TOLD.take()
    }

    fn listen() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            api::subscribe(|_, change| TOLD.with_borrow_mut(|told| told.push(change.clone())));
        });
        TOLD.take();
    }

    #[test]
    fn rooms_are_told_and_read() {
        listen();
        let mut host = warm();
        let found = room(&host, INSIDE).unwrap();
        let level = OVERWORLD.to_owned();
        let changes = told(&mut host);
        let id = found.id;
        let appeared = Change::RoomAppeared {
            level: level.clone(),
            id,
        };
        assert_eq!(changes.first(), Some(&appeared));
        assert!(changes.len() > 1, "it has warmed up");
        for change in &changes[1..] {
            let Change::RoomTemperature {
                id: of,
                from,
                to,
                level,
            } = change
            else {
                panic!("{change:?}");
            };
            assert_eq!((*of, level.as_str()), (id, OVERWORLD));
            assert!((to - from).abs() >= 1.0, "{from} {to}");
        }

        let info = api::room(OVERWORLD, INSIDE).unwrap();
        assert_eq!((info.id, info.temp), (id, found.temp));
        assert_eq!((info.cells, info.openings), (405, 0));
        assert_eq!((info.loss, info.heat), (found.loss, found.heat));
        assert_eq!(api::room(OVERWORLD, [6, 80, 6]), None);
        assert_eq!(api::room("a:nowhere", INSIDE), None);
        let reading = api::temperature(&host, host.level_ref(), INSIDE).unwrap();
        assert_eq!(reading.temperature, found.temp);

        // The room of a chunk that is away stands still, and is not answered for.
        let blocks = host.unload([0, 0]);
        assert_eq!(api::room(OVERWORLD, INSIDE), None);
        assert_eq!(api::temperature(&host, host.level_ref(), INSIDE), None);
        host.levels[0].chunks.insert([0, 0], blocks);
        host.load([0, 0]);
        host.ticks(50);
        assert_eq!(told(&mut host), []);

        host.set([6, 69, 6], AIR);
        for x in 3..12 {
            for z in 3..12 {
                host.set([x, 69, z], AIR);
            }
        }
        host.ticks(100);
        let gone = Change::RoomGone { level, id };
        assert!(told(&mut host).contains(&gone));
        assert_eq!(api::room(OVERWORLD, INSIDE), None);
        state::close();
    }

    /// What a subscriber got from the calls it made: the room, the mean, stop and release.
    type Asked = (bool, bool, Result<(), ApiError>, Result<(), ApiError>);

    thread_local! {
        static ASKS: Cell<bool> = const { Cell::new(false) };
        static ASKED: RefCell<Vec<Asked>> = const { RefCell::new(Vec::new()) };
    }

    #[test]
    fn a_subscriber_reads_rooms_and_the_past_and_ends_things() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            api::subscribe(|host, change| {
                if !ASKS.get() || !matches!(change, Change::RoomAppeared { .. }) {
                    return;
                }
                let level = host.level(OVERWORLD).unwrap();
                let asked = (
                    api::room(OVERWORLD, INSIDE).is_some(),
                    api::outdoor_daily_mean(host, level, INSIDE, 0).is_some(),
                    api::stop_event(host, COLD),
                    api::release_weather(host),
                );
                ASKED.with_borrow_mut(|all| all.push(asked));
            });
        });
        let mut host = warm();
        api::start_event(&mut host, COLD, None).unwrap();
        api::force_weather(&mut host, Sky::Rain, None).unwrap();
        ASKS.set(true);
        api::tick(&mut host);
        ASKS.set(false);
        assert_eq!(ASKED.take(), [(true, true, Ok(()), Ok(()))]);
        assert_eq!(api::release_weather(&mut host), Err(ApiError::NotRunning));
        state::close();
    }
}
