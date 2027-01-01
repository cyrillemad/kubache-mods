//! The scenes of the wires.

use circuit_rules::geometry::Side;
use create_engine::ponder::geom::{Face, Pos, at, v3};
use create_engine::ponder::live::Foreign;
use create_engine::ponder::scene::Pointing;
use create_engine::ponder::world::State;

use crate::act::{note, place, start, switch};
use crate::live::Wired;
use crate::stage::{RED, dust, floor, insulated, lamp, lever, nixie, plate, stone};
use crate::wiring::block;
use crate::{INSULATED, MOD, WIRES};

pub const RED_ALLOY: Foreign = Foreign {
    items: &["kubache_circuits:red_alloy_wire"],
    namespace: MOD,
    build: |world| {
        plate(world, [5, 5]);
        world.put(at(0, 1, 2), lever());
        world.put(at(1, 1, 2), floor(RED));
        world.put(at(2, 1, 2), floor(RED));
        // Up a wall, along the ceiling and round the edge of that onto its top.
        world.put(at(3, 1, 2), block(&[(Side::Down, RED), (Side::East, RED)]));
        world.put(at(3, 2, 2), block(&[(Side::East, RED), (Side::Up, RED)]));
        world.put(at(2, 2, 2), block(&[(Side::Up, RED)]));
        world.put(at(1, 3, 2), block(&[(Side::East, RED)]));
        world.put(at(2, 4, 2), floor(RED));
        world.put(at(3, 4, 2), floor(RED));
        world.put(at(4, 4, 2), lamp());
        for wall in WALL.into_iter().chain(CEILING) {
            world.put(wall, stone());
        }
    },
    board: |scene, util| {
        start(scene, util, "red_alloy", "Red Alloy Wire", 5);
        scene.scale_scene_view(0.8);
        place(scene, util, &[LEVER, at(1, 1, 2), at(2, 1, 2)], 4);
        let walls = util.select().from_to(at(4, 1, 2), at(4, 3, 2));
        let ceiling = util.select().from_to(at(2, 3, 2), at(3, 3, 2));
        scene.world().show_section(walls.add(ceiling), Face::West);
        scene.idle(10);
        place(scene, util, &[at(3, 1, 2), at(3, 2, 2), at(2, 2, 2)], 4);
        scene.idle(6);
        let text = "Red alloy wire runs along floors, walls and ceilings";
        note(scene, text, v3(3.9, 2.0, 2.5), 80);
        scene.idle(90);

        let over = [at(1, 3, 2), at(2, 4, 2), at(3, 4, 2), at(4, 4, 2)];
        place(scene, util, &over, 4);
        scene.idle(10);
        let text = "It also goes round outer corners";
        note(scene, text, v3(1.9, 4.0, 2.5), 70);
        scene.idle(30);
        switch(scene, util, &[LEVER]);
        scene.idle(50);
        switch(scene, util, &[LEVER]);
        scene.idle(25);
        switch(scene, util, &[LEVER]);
        scene.idle(30);

        for wall in WALL {
            scene.world().destroy_block(wall);
        }
        for y in [1.5, 2.5] {
            let drop = v3(3.5, y, 2.5);
            let to = v3(-0.05, 0.1, -0.05);
            let wire = "kubache_circuits:red_alloy_wire";
            scene.world().create_item_entity(drop, to, wire);
        }
        scene.idle(10);
        let text = "Without a block behind it, the wire drops";
        note(scene, text, v3(3.9, 2.0, 2.5), 80);
        scene.idle(90);
        scene.mark_as_finished();
    },
    live: || Box::new(Wired::new()),
};

const LEVER: Pos = at(0, 1, 2);
const WALL: [Pos; 2] = [at(4, 1, 2), at(4, 2, 2)];
const CEILING: [Pos; 3] = [at(4, 3, 2), at(3, 3, 2), at(2, 3, 2)];

/// How many blocks of dust and of wire lie side by side.
const LONG: i32 = 17;

pub const RANGE: Foreign = Foreign {
    items: &WIRES,
    namespace: MOD,
    build: |world| {
        plate(world, [LONG + 2, 5]);
        for (z, wire) in [(1, dust()), (3, floor(RED))] {
            world.put(at(0, 1, z), lever());
            (1..=LONG).for_each(|x| world.put(at(x, 1, z), wire.clone()));
            world.put(at(LONG + 1, 1, z), nixie());
        }
    },
    board: |scene, util| {
        scene.title("range", "Signal Range");
        // The floor is no square, and a shadow would be one.
        scene.configure_base_plate(0, -7, LONG + 2);
        scene.remove_shadow();
        scene.scale_scene_view(0.5);
        scene.world().show_section(util.select().layer(0), Face::Up);
        scene.idle(10);
        for z in [1, 3] {
            let row = util.select().from_to(at(0, 1, z), at(LONG + 1, 1, z));
            scene.world().show_section(row, Face::Down);
            scene.idle(10);
        }
        scene.idle(10);
        switch(scene, util, &[at(0, 1, 1), at(0, 1, 3)]);
        scene.idle(25);
        let text = "Redstone dust fades after 15 blocks";
        note(scene, text, util.vector().top_of(at(LONG + 1, 1, 1)), 110);
        scene.idle(125);
        let text = "Wire loses only 1 level every 17 blocks";
        note(scene, text, util.vector().top_of(at(LONG + 1, 1, 3)), 110);
        scene.idle(125);
        scene.mark_as_finished();
    },
    live: || Box::new(Wired::new()),
};

const RED_COVERED: u8 = 14;
const LIME_COVERED: u8 = 5;
const BLUE_COVERED: u8 = 11;

pub const INSULATED_WIRES: Foreign = Foreign {
    items: &INSULATED,
    namespace: MOD,
    build: |world| {
        plate(world, [5, 5]);
        for (z, colour) in [(1, RED_COVERED), (2, BLUE_COVERED)] {
            world.put(at(0, 1, z), lever());
            (1..4).for_each(|x| world.put(at(x, 1, z), floor(insulated(colour))));
            world.put(at(4, 1, z), lamp());
        }
    },
    board: |scene, util| {
        let levers = [at(0, 1, 1), at(0, 1, 2)];
        start(scene, util, "insulated", "Insulated Wires", 5);
        for z in [1, 2] {
            let row = util.select().from_to(at(0, 1, z), at(4, 1, z));
            scene.world().show_section(row, Face::Down);
            scene.idle(12);
        }
        scene.idle(8);
        switch(scene, util, &levers[..1]);
        scene.idle(10);
        let text = "Insulated wires of different colours do not mix";
        note(scene, text, v3(0.9, 1.1, 2.0), 100);
        scene.idle(45);
        switch(scene, util, &levers);
        scene.idle(65);
        switch(scene, util, &levers[1..]);
        scene.idle(20);

        for z in [1, 2] {
            let middle = at(2, 1, z);
            scene.world().set_block(middle, floor(RED), false);
            scene.effects().indicate_success(middle);
        }
        scene.idle(15);
        let text = "Bare red alloy joins them";
        note(scene, text, v3(0.9, 1.1, 2.0), 90);
        scene.idle(25);
        switch(scene, util, &levers[..1]);
        scene.idle(85);
        scene.mark_as_finished();
    },
    live: || Box::new(Wired::new()),
};

/// The block with three wires.
const CELL: Pos = at(1, 1, 1);

pub const FACES: Foreign = Foreign {
    items: &WIRES,
    namespace: MOD,
    build: |world| {
        plate(world, [3, 3]);
        world.put(at(2, 1, 1), stone());
        world.put(at(1, 1, 2), stone());
        world.put(CELL, three(true));
    },
    board: |scene, util| {
        start(scene, util, "faces", "Six Sides of a Block", 3);
        scene.scale_scene_view(1.4);
        place(scene, util, &[at(2, 1, 1), at(1, 1, 2)], 5);
        scene.idle(10);
        let wires = util.select().position(CELL);
        scene.world().show_section(wires, Face::South);
        scene.idle(20);
        let text = "One block holds a wire on each of its six sides";
        note(scene, text, v3(1.5, 1.2, 1.5), 110);
        scene.idle(125);

        let east = v3(1.85, 1.5, 1.5);
        let click = scene.overlay().show_controls(east, Pointing::Down, 35);
        click.left_click();
        scene.idle(30);
        scene.world().set_block(CELL, three(false), false);
        let wire = "kubache_circuits:blue_insulated_wire";
        let to = v3(-0.05, 0.1, -0.05);
        scene.world().create_item_entity(east, to, wire);
        scene.idle(10);
        let text = "You break only the wire you look at";
        note(scene, text, east, 100);
        scene.idle(110);
        scene.mark_as_finished();
    },
    live: || Box::new(Wired::new()),
};

/// A wire on the floor and on two walls, or all but that of the eastern one.
fn three(is_whole: bool) -> State {
    let [red, lime, blue] = [RED_COVERED, LIME_COVERED, BLUE_COVERED].map(insulated);
    let all = [(Side::Down, red), (Side::South, lime), (Side::East, blue)];
    block(if is_whole { &all } else { &all[..2] })
}
