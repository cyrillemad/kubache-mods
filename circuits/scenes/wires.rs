//! The scenes of the wires.

use circuit_rules::geometry::Side;
use create_engine::ponder::geom::{Face, at};
use create_engine::ponder::live::Foreign;

use crate::MOD;
use crate::live::Wired;
use crate::stage::{RED, lever, plate};
use crate::wiring::block;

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
