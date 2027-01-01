//! The scenes of the wires.

use circuit_rules::geometry::Side;
use circuit_rules::graph::Part;
use circuit_rules::wire::Wire;
use create_engine::ponder::geom::{Face, at};
use create_engine::ponder::live::Foreign;
use create_engine::ponder::world::{State, World};

use crate::MOD;
use crate::live::Wired;
use crate::wiring::block;

const RED: Part = Part::Wire(Wire::RedAlloy);

/// The floor of a scene, as Create's own are laid.
fn plate(world: &mut World, [width, depth]: [i32; 2]) {
    for (x, z) in (0..width).flat_map(|x| (0..depth).map(move |z| (x, z))) {
        let block = match (x + z) % 2 {
            0 => "minecraft:white_concrete",
            _ => "minecraft:snow_block",
        };
        world.put(at(x, 0, z), State::of(block));
    }
}

fn lever() -> State {
    State::of("minecraft:lever")
        .with("face", "floor")
        .with("facing", "west")
        .with("powered", false)
}

pub const RED_ALLOY: Foreign = Foreign {
    items: &["kubache_circuits:red_alloy_wire"],
    namespace: MOD,
    build: |world| {
        plate(world, [5, 5]);
        world.put(at(0, 1, 2), lever());
        for x in 1..4 {
            world.put(at(x, 1, 2), block(&[(Side::Down, RED)]));
        }
    },
    board: |scene, util| {
        scene.title("red_alloy", "Red Alloy Wire");
        scene.configure_base_plate(0, 0, 5);
        scene.show_base_plate();
        scene.idle(10);
        let wires = util.select().layers_from(1);
        scene.world().show_section(wires, Face::Down);
        scene.idle(60);
        for _ in 0..4 {
            let lever = util.select().position(at(0, 1, 2));
            scene.world().toggle_redstone_power(lever);
            scene.idle(60);
        }
        scene.mark_as_finished();
    },
    live: || Box::new(Wired::new()),
};
