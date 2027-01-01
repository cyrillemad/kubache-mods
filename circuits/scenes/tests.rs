//! Every scene is played here as the game plays it.

use std::collections::{BTreeMap, BTreeSet};

use circuit_rules::gate::Kind;
use circuit_rules::graph::Part;
use circuits::parts::{PARTS, item_id, part};
use create_engine::ponder::geom::{Pos, at};
use create_engine::ponder::live::Foreign;
use create_engine::ponder::scene::{Scene, Words};
use create_engine::ponder::world::{State, World};

use crate::gates::{self, is_on};
use crate::live::{known, positions};
use crate::{MOD, all, wires, wiring};

/// Long enough for any scene.
const MANY: u32 = 2000;

/// Plays a scene to its end and looks at it after each tick.
fn play<T>(foreign: Foreign, mut look: impl FnMut(&World) -> T) -> Vec<T> {
    let mut scene = foreign.scene();
    let mut seen = vec![look(&scene.world)];
    for _ in 0..MANY {
        if scene.finished() {
            return seen;
        }
        scene.tick();
        seen.push(look(&scene.world));
    }
    panic!("{} does not end", scene.id);
}

/// What was seen for at least `least` ticks, one after the other.
fn story<T: PartialEq + Copy>(seen: &[T], least: usize) -> Vec<T> {
    let runs = seen
        .chunk_by(|a, b| a == b)
        .filter(|run| run.len() >= least);
    let mut story: Vec<T> = runs.map(|run| run[0]).collect();
    story.dedup();
    story
}

/// Longer than a gate and a lamp take to settle.
const SETTLED: usize = 10;

fn is_lit(world: &World, pos: Pos) -> bool {
    world.state(pos).and_then(|state| state.get("lit")) == Some("true")
}

fn lamps<const N: usize>(foreign: Foreign, at: [Pos; N]) -> Vec<[bool; N]> {
    play(foreign, |world| at.map(|pos| is_lit(world, pos)))
}

fn level(world: &World, pos: Pos) -> i32 {
    use create_engine::schematic::Nbt;
    match world
        .entity(pos)
        .and_then(|tube| tube.nbt.get("RedstoneStrength"))
    {
        Some(Nbt::Int(level)) => *level,
        _ => 0,
    }
}

const O: bool = false;
const I: bool = true;

#[test]
fn red_alloy_lights_the_lamp_until_its_wall_is_gone() {
    let seen = play(wires::RED_ALLOY, |world| {
        let on_wall = world.state(at(3, 2, 2)).map(wiring::parts);
        let on_wall = on_wall.unwrap_or_default();
        let holds = on_wall.contains_key(&circuit_rules::geometry::Side::East);
        (is_lit(world, at(4, 4, 2)), holds)
    });
    let told = [(O, I), (I, I), (O, I), (I, I), (O, O)];
    assert_eq!(story(&seen, SETTLED), told);
}

#[test]
fn dust_ends_before_the_wire_does() {
    let seen = play(wires::RANGE, |world| {
        [1, 3].map(|z| level(world, at(18, 1, z)))
    });
    assert_eq!(story(&seen, SETTLED), [[0, 0], [0, 15]]);
}

#[test]
fn insulated_wires_mix_only_through_red_alloy() {
    let seen = lamps(wires::INSULATED_WIRES, [at(4, 1, 1), at(4, 1, 2)]);
    assert_eq!(
        story(&seen, SETTLED),
        [[O, O], [I, O], [O, I], [O, O], [I, I]]
    );
}

#[test]
fn one_wire_of_three_is_broken() {
    use circuit_rules::geometry::Side;
    let seen = play(wires::FACES, |world| {
        let parts = world
            .state(at(1, 1, 1))
            .map(wiring::parts)
            .unwrap_or_default();
        [Side::Down, Side::South, Side::East].map(|side| parts.contains_key(&side))
    });
    assert_eq!(story(&seen, 1), [[I, I, I], [I, I, O]]);
}

#[test]
fn a_gate_is_turned_and_gets_another_mode() {
    let seen = lamps(gates::BASICS, [at(4, 1, 2), at(2, 1, 4)]);
    assert_eq!(story(&seen, SETTLED), [[O, O], [I, O], [O, I], [O, O]]);
}

/// The lamps of three gates side by side.
const THREE: [Pos; 3] = [at(2, 1, 1), at(2, 1, 3), at(2, 1, 5)];

/// Whether the levers of both kinds are on, and the lamps that are lit then.
fn table(foreign: Foreign) -> BTreeSet<([bool; 2], [bool; 3])> {
    let seen = play(foreign, |world| {
        let levers = [0, 2].map(|z| world.state(at(1, 1, z)).is_some_and(is_on));
        (levers, THREE.map(|pos| is_lit(world, pos)))
    });
    story(&seen, SETTLED).into_iter().collect()
}

#[test]
fn gate_scenes_follow_the_truth_tables() {
    let and_or_xor = [
        ([O, O], [O, O, O]),
        ([O, I], [O, I, I]),
        ([I, O], [O, I, I]),
        ([I, I], [I, I, O]),
    ];
    assert_eq!(table(gates::AND_OR_XOR), BTreeSet::from(and_or_xor));
    let inverted = and_or_xor.map(|(levers, lit)| (levers, lit.map(|lit| !lit)));
    assert_eq!(table(gates::INVERTED), BTreeSet::from(inverted));
}

#[test]
fn not_is_lit_without_a_signal_and_then_blinks() {
    let seen = play(gates::INVERTED, |world| is_lit(world, at(6, 1, 4)));
    let told = story(&seen, SETTLED);
    // On, off by the lever, on again, and at least three times more.
    assert!(told.starts_with(&[I, O, I, O, I, O, I, O, I]), "{told:?}");
}

#[test]
fn a_buffer_stops_a_signal_from_the_front() {
    let seen = lamps(gates::ROUTING, [at(1, 1, 0), at(4, 1, 1)]);
    assert_eq!(
        story(&seen, SETTLED),
        [[O, O], [I, I], [O, O], [O, I], [O, O]]
    );
}

#[test]
fn the_multiplexer_follows_its_choice() {
    let seen = lamps(gates::ROUTING, [at(4, 1, 4)]);
    assert_eq!(story(&seen, SETTLED), [[O], [I], [O], [I]]);
}

#[test]
fn a_held_lever_gives_one_flash() {
    let seen = play(gates::TIMING, |world| {
        let lever = world.state(at(1, 1, 0)).is_some_and(is_on);
        (lever, is_lit(world, at(5, 1, 0)))
    });
    let flashes = seen.windows(2).filter(|w| !w[0].1 && w[1].1).count();
    let pulls = seen.windows(2).filter(|w| !w[0].0 && w[1].0).count();
    assert_eq!((flashes, pulls), (2, 2));
}

#[test]
fn three_repeaters_light_up_in_turn() {
    let seen = play(gates::TIMING, |world| {
        let lever = world.state(at(1, 1, 4)).is_some_and(is_on);
        (lever, [2, 4, 6].map(|z| is_lit(world, at(5, 1, z))))
    });
    let start = seen.iter().position(|(lever, _)| *lever).unwrap();
    let waits = [0, 1, 2].map(|n| seen[start..].iter().position(|(_, lit)| lit[n]));
    assert_eq!(waits, [Some(2), Some(16), Some(32)]);
}

#[test]
fn the_shaft_stops_with_both_levers_and_starts_with_one() {
    let seen = play(gates::CREATE, |world| {
        let levers = [1, 3].map(|x| world.state(at(x, 1, 2)).is_some_and(is_on));
        (levers, world.entity(at(0, 1, 3)).unwrap().speed())
    });
    let [runs, stands] = [([I, O], 32.0), ([I, I], 0.0)];
    // Twice: a shaft that stood once looks stuck.
    let told = [([O, O], 32.0), runs, stands, runs, stands, runs];
    assert_eq!(story(&seen, SETTLED), told);
}

#[test]
fn every_scene_lasts_fifteen_to_thirty_seconds() {
    for foreign in all() {
        let scene = foreign.scene();
        let time = scene.total_time();
        assert!((300..=600).contains(&time), "{}: {time}", scene.id);
    }
}

fn state_at(world: &World, pos: [i32; 3]) -> Option<&State> {
    world.state(crate::live::at(pos))
}

#[test]
fn every_block_of_a_scene_is_known() {
    for foreign in all() {
        play(foreign, |world| {
            for state in positions(world).filter_map(|pos| state_at(world, pos)) {
                assert!(known(state).is_some(), "{}", state.name);
                let written = state.props.len();
                let read = wiring::parts(state).len();
                assert!(state.name != wiring::ID || read == written, "{state:?}");
            }
        });
    }
}

/// What the living part has to change, not the storyboard.
fn answers(world: &World) -> BTreeMap<[i32; 3], (String, String)> {
    let all = positions(world).filter_map(|pos| {
        let state = state_at(world, pos)?;
        let keys: &[&str] = match state.name.as_str() {
            "minecraft:redstone_lamp" => &["lit"],
            "minecraft:redstone_wire" => &["power"],
            "create:clutch" => &["powered"],
            _ => &[],
        };
        let props = keys.iter().filter_map(|key| state.get(key)).collect();
        let entity = world.entity(crate::live::at(pos));
        let entity = entity.map(|entity| format!("{:?}", entity.nbt));
        Some((pos, (props, entity.unwrap_or_default())))
    });
    all.collect()
}

#[test]
fn a_storyboard_lights_nothing_itself() {
    for foreign in all() {
        let mut scene = foreign.scene();
        scene.live = None;
        scene.begin();
        let first = answers(&scene.world);
        while !scene.finished() {
            scene.tick();
            for (pos, now) in answers(&scene.world) {
                // A block that was put later has nothing to compare with.
                assert!(
                    first.get(&pos).is_none_or(|was| *was == now),
                    "{} {pos:?}",
                    scene.id
                );
            }
        }
    }
}

/// All the blocks and what is drawn of the wiring.
fn look(scene: &Scene) -> Vec<String> {
    let live = scene.live.as_ref().unwrap();
    let all = positions(&scene.world).filter_map(|pos| {
        let pos = crate::live::at(pos);
        let state = scene.world.state(pos)?;
        let faces = live.draws(state).then(|| live.faces(&scene.world, pos));
        let nbt = scene.world.entity(pos).map(|entity| &entity.nbt);
        Some(format!("{pos:?} {state:?} {nbt:?} {faces:?}"))
    });
    all.collect()
}

#[test]
fn a_second_showing_and_a_rewind_are_the_same() {
    for foreign in all() {
        let mut scene = foreign.scene();
        let end = scene.total_time();
        let moments: Vec<u32> = (1..end).step_by(37).collect();
        let play = |scene: &mut Scene| -> Vec<_> {
            let looks = moments.iter().map(|moment| {
                scene.seek_to(*moment);
                look(scene)
            });
            looks.collect()
        };
        let first = play(&mut scene);
        scene.begin();
        assert!(play(&mut scene) == first, "{} again", scene.id);
        for (moment, was) in moments.iter().zip(&first).rev() {
            scene.seek_to(*moment);
            assert!(look(&scene) == *was, "{} back at {moment}", scene.id);
        }
    }
}

#[test]
fn a_scene_is_drawn_within_the_engine_s_bounds() {
    for foreign in all() {
        let mut scene = foreign.scene();
        let mut most = 0;
        while !scene.finished() {
            scene.seek_to(scene.time() + 20);
            let live = scene.live.as_ref().unwrap();
            let positions = positions(&scene.world).map(crate::live::at);
            let drawn =
                positions.filter(|pos| scene.world.state(*pos).is_some_and(|s| live.draws(s)));
            most = most.max(drawn.map(|pos| live.faces(&scene.world, pos).len()).sum());
            if scene.time() >= scene.total_time() {
                break;
            }
        }
        // SCENE_MAX_FACES, with room for what Create draws.
        assert!((1..12_000).contains(&most), "{}: {most}", scene.id);
    }
}

fn language(name: &str) -> BTreeMap<String, String> {
    let folder = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../mods/circuits/assets/kubache_circuits/lang"
    );
    let text = std::fs::read_to_string(format!("{folder}/{name}.json")).unwrap();
    let mut all: BTreeMap<String, String> = serde_json::from_str(&text).unwrap();
    all.retain(|key, _| key.starts_with("kubache_circuits.ponder."));
    all
}

#[test]
fn every_caption_is_in_both_languages() {
    let mut told = BTreeMap::new();
    for foreign in all() {
        let scene = foreign.scene();
        assert_eq!(scene.namespace, MOD);
        let key = format!("{MOD}.ponder.{}", scene.id);
        told.insert(format!("{key}.header"), scene.title.clone());
        for text in scene.all_texts() {
            if let Words::Scene(n, english) = &text.words {
                told.insert(format!("{key}.text_{n}"), english.clone());
            }
        }
    }
    assert_eq!(language("en_us"), told);
    let russian = language("ru_ru");
    assert!(russian.keys().eq(told.keys()));
    let cyrillic = |text: &String| text.chars().any(|c| ('а'..='я').contains(&c));
    assert!(russian.values().all(cyrillic), "{russian:?}");
}

#[test]
fn every_item_of_the_mod_has_its_scenes() {
    let scenes = |item: &str| -> Vec<String> {
        let of = all()
            .into_iter()
            .filter(|scene| scene.items.contains(&item));
        of.map(|scene| scene.scene().id).collect()
    };
    for n in 0..PARTS {
        let item = item_id(part(n));
        let name = item.trim_start_matches("kubache_circuits:");
        let second: &[&str] = match name {
            "red_alloy_wire" => &["red_alloy", "range", "faces"],
            _ if name.ends_with("_wire") => &["insulated", "range", "faces"],
            "and_gate" => &["gate_basics", "gate_and_or_xor", "gate_create"],
            "or_gate" | "xor_gate" => &["gate_basics", "gate_and_or_xor"],
            "nor_gate" | "nand_gate" | "xnor_gate" | "not_gate" => {
                &["gate_basics", "gate_inverted"]
            }
            "buffer_gate" | "multiplexer_gate" => &["gate_basics", "gate_routing"],
            _ => &["gate_basics", "gate_timing"],
        };
        assert_eq!(scenes(&item), second, "{item}");
    }
}

/// The gates of a world, and the mode each is in.
fn modes(world: &World) -> Vec<(Kind, u8)> {
    let blocks = positions(world).filter_map(|pos| state_at(world, pos));
    let parts = blocks.flat_map(|state| wiring::parts(state).into_values());
    let gates = parts.filter_map(|part| match part {
        Part::Gate(gate) => Some((gate.kind, gate.mode)),
        _ => None,
    });
    gates.collect()
}

#[test]
fn a_scene_starts_with_gates_as_they_are_placed() {
    for foreign in all() {
        let scene = foreign.scene();
        for (kind, mode) in modes(&scene.world) {
            // How long a repeater waits is seen on it and told.
            assert!(
                kind == Kind::Repeater || mode == 0,
                "{}: {kind:?}",
                scene.id
            );
        }
    }
}

#[test]
fn two_clicks_are_seen_before_a_gate_has_two_inputs() {
    let scenes = [
        (gates::AND_OR_XOR, Kind::And),
        (gates::INVERTED, Kind::Nand),
        (gates::CREATE, Kind::And),
    ];
    for (foreign, kind) in scenes {
        let seen = play(foreign, |world| {
            modes(world).iter().find(|(of, _)| *of == kind).unwrap().1
        });
        assert_eq!(story(&seen, 1), [0, 1, 2], "{kind:?}");
    }
}
