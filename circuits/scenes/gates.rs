//! The scenes of the gates.

use circuit_rules::gate::Kind;
use create_engine::ponder::builder::{SceneBuilder, Util};
use create_engine::ponder::geom::{Face, Pos, at};
use create_engine::ponder::live::Foreign;
use create_engine::ponder::scene::Pointing;
use create_engine::ponder::world::World;

use crate::MOD;
use crate::act::{note, place, start, switch};
use crate::live::Wired;
use crate::stage::{RED, clutch, floor, gate, lamp, lever, motor, plate, turning};

/// The mode of a gate with three inputs that only listens to its left and right.
const TWO_INPUTS: u8 = 2;

const MIDDLE: Pos = at(2, 1, 2);

pub const BASICS: Foreign = Foreign {
    items: &[
        "kubache_circuits:or_gate",
        "kubache_circuits:nor_gate",
        "kubache_circuits:not_gate",
        "kubache_circuits:and_gate",
        "kubache_circuits:nand_gate",
        "kubache_circuits:xor_gate",
        "kubache_circuits:xnor_gate",
        "kubache_circuits:buffer_gate",
        "kubache_circuits:multiplexer_gate",
        "kubache_circuits:pulse_former_gate",
        "kubache_circuits:repeater_gate",
    ],
    namespace: MOD,
    build: |world| {
        plate(world, [5, 5]);
        world.put(at(0, 1, 2), lever());
        for wire in [at(1, 1, 2), at(3, 1, 2), at(2, 1, 3)] {
            world.put(wire, floor(RED));
        }
        world.put(MIDDLE, floor(gate(Kind::Or, Face::East, 0)));
        world.put(at(4, 1, 2), lamp());
        world.put(at(2, 1, 4), lamp());
    },
    board: |scene, util| {
        start(scene, util, "gate_basics", "Using Logic Gates", 5);
        let line = [at(0, 1, 2), at(1, 1, 2), MIDDLE, at(3, 1, 2), at(4, 1, 2)];
        place(scene, util, &line, 4);
        place(scene, util, &[at(2, 1, 3), at(2, 1, 4)], 4);
        scene.idle(10);
        let text = "A gate takes signals at its sides and back and gives one at its front";
        note(scene, text, MIDDLE.center(), 90);
        scene.idle(35);
        switch(scene, util, &[at(0, 1, 2)]);
        scene.idle(65);

        let above = util.vector().top_of(MIDDLE);
        let click = scene.overlay().show_controls(above, Pointing::Down, 30);
        click.right_click().with_item("create:wrench");
        scene.idle(25);
        let turned = floor(gate(Kind::Or, Face::South, 0));
        scene.world().set_block(MIDDLE, turned, false);
        scene.idle(10);
        note(scene, "Turn it with a Wrench", MIDDLE.center(), 70);
        scene.idle(80);

        let click = scene.overlay().show_controls(above, Pointing::Down, 30);
        click.right_click().while_sneaking();
        scene.idle(25);
        let deaf = floor(gate(Kind::Or, Face::South, 1));
        scene.world().set_block(MIDDLE, deaf, false);
        scene.idle(10);
        let text = "Many gates have modes: sneak and right-click with an empty hand";
        note(scene, text, MIDDLE.center(), 90);
        scene.idle(100);
        scene.mark_as_finished();
    },
    live: || Box::new(Wired::new()),
};

/// Gates side by side with a lever on each side of each. The levers of a colour go together, so
/// each gate has the same two inputs.
const FIRST: [Pos; 2] = [at(1, 1, 0), at(1, 1, 4)];
const SECOND: [Pos; 2] = [at(1, 1, 2), at(1, 1, 6)];

fn three_gates(world: &mut World, kinds: [Kind; 3]) {
    for lever_at in FIRST.into_iter().chain(SECOND) {
        world.put(lever_at, lever());
    }
    for (z, kind) in [1, 3, 5].into_iter().zip(kinds) {
        world.put(at(1, 1, z), floor(gate(kind, Face::East, 0)));
        world.put(at(2, 1, z), lamp());
    }
}

fn show_three_gates(scene: &mut SceneBuilder<'_>, util: Util) {
    for z in 0..7 {
        let row = util.select().from_to(at(1, 1, z), at(2, 1, z));
        scene.world().show_section(row, Face::Down);
        scene.idle(3);
    }
    scene.idle(20);
}

/// Two clicks that switch off the back input of gates as they are placed: with a signal on each side
/// only, an AND gate would wait for a third forever.
fn leave_two_inputs(scene: &mut SceneBuilder<'_>, util: Util, gates: &[(Pos, Kind)], front: Face) {
    let first = gates[0].0;
    let above = util.vector().top_of(first);
    let text = "Two clicks while sneaking switch off the back input";
    note(scene, text, first.center(), 75);
    let click = scene.overlay().show_controls(above, Pointing::Down, 45);
    click.right_click().while_sneaking();
    for mode in 1..=TWO_INPUTS {
        scene.idle(20);
        for (pos, kind) in gates {
            let clicked = floor(gate(*kind, front, mode));
            scene.world().set_block(*pos, clicked, false);
        }
    }
    scene.idle(40);
}

pub const AND_OR_XOR: Foreign = Foreign {
    items: &[
        "kubache_circuits:or_gate",
        "kubache_circuits:and_gate",
        "kubache_circuits:xor_gate",
    ],
    namespace: MOD,
    build: |world| {
        plate(world, [4, 7]);
        three_gates(world, [Kind::And, Kind::Or, Kind::Xor]);
    },
    board: |scene, util| {
        scene.title("gate_and_or_xor", "AND, OR and XOR");
        scene.configure_base_plate(-1, 0, 7);
        scene.remove_shadow();
        scene.world().show_section(util.select().layer(0), Face::Up);
        scene.idle(10);
        show_three_gates(scene, util);
        let gates = [(at(1, 1, 1), Kind::And), (at(1, 1, 3), Kind::Or)];
        leave_two_inputs(scene, util, &gates, Face::East);
        switch(scene, util, &FIRST);
        scene.idle(25);
        note(scene, "AND needs both signals", at(1, 1, 1).center(), 80);
        scene.idle(40);
        switch(scene, util, &SECOND);
        scene.idle(50);
        note(scene, "OR needs any of them", at(1, 1, 3).center(), 70);
        scene.idle(40);
        switch(scene, util, &FIRST);
        scene.idle(40);
        note(scene, "XOR needs exactly one", at(1, 1, 5).center(), 90);
        scene.idle(30);
        switch(scene, util, &FIRST);
        scene.idle(25);
        switch(scene, util, &FIRST);
        scene.idle(25);
        switch(scene, util, &SECOND);
        scene.idle(30);
        scene.mark_as_finished();
    },
    live: || Box::new(Wired::new()),
};

/// The ring of a NOT gate and a slow repeater, and the lever that stops it.
const NOT: Pos = at(5, 1, 2);
const STOP: Pos = at(4, 1, 1);
const SLOW: Pos = at(5, 1, 3);
const CLOSING: Pos = at(4, 1, 3);
/// The mode of a repeater that waits 16 ticks: a NOT gate looped straight would only flicker.
const SLOWLY: u8 = 4;

pub const INVERTED: Foreign = Foreign {
    items: &[
        "kubache_circuits:nor_gate",
        "kubache_circuits:not_gate",
        "kubache_circuits:nand_gate",
        "kubache_circuits:xnor_gate",
    ],
    namespace: MOD,
    build: |world| {
        plate(world, [7, 7]);
        three_gates(world, [Kind::Nand, Kind::Nor, Kind::Xnor]);
        world.put(STOP, lever());
        for wire in [at(4, 1, 2), at(6, 1, 2), at(6, 1, 3)] {
            world.put(wire, floor(RED));
        }
        world.put(NOT, floor(gate(Kind::Not, Face::East, 0)));
        world.put(at(6, 1, 4), lamp());
    },
    board: |scene, util| {
        start(scene, util, "gate_inverted", "Inverted Gates", 7);
        show_three_gates(scene, util);
        let gates = [(at(1, 1, 1), Kind::Nand), (at(1, 1, 3), Kind::Nor)];
        leave_two_inputs(scene, util, &gates, Face::East);
        let text = "NAND, NOR and XNOR answer the other way round";
        note(scene, text, at(1, 1, 3).center(), 100);
        for levers in [FIRST, SECOND, FIRST, SECOND] {
            scene.idle(28);
            switch(scene, util, &levers);
        }
        scene.idle(28);

        let all = util.select().from_to(at(1, 1, 0), at(2, 1, 6));
        scene.world().hide_section(all, Face::Up);
        scene.idle(20);
        let line = [
            STOP,
            at(4, 1, 2),
            NOT,
            at(6, 1, 2),
            at(6, 1, 3),
            at(6, 1, 4),
        ];
        place(scene, util, &line, 3);
        scene.idle(12);
        let text = "NOT gives a signal while it gets none";
        note(scene, text, NOT.center(), 80);
        scene.idle(25);
        switch(scene, util, &[STOP]);
        scene.idle(30);
        switch(scene, util, &[STOP]);
        scene.idle(35);

        let slow = floor(gate(Kind::Repeater, Face::West, SLOWLY));
        for (pos, state) in [(SLOW, slow), (CLOSING, floor(RED))] {
            scene.world().set_block(pos, state, false);
            let at = util.select().position(pos);
            scene.world().show_section(at, Face::Down);
        }
        scene.idle(15);
        let text = "Looped through a slow repeater, it blinks";
        note(scene, text, SLOW.center(), 110);
        scene.idle(150);
        scene.mark_as_finished();
    },
    live: || Box::new(Wired::new()),
};

pub const ROUTING: Foreign = Foreign {
    items: &[
        "kubache_circuits:buffer_gate",
        "kubache_circuits:multiplexer_gate",
    ],
    namespace: MOD,
    build: |world| {
        plate(world, [6, 6]);
        // A lever and a lamp at each end of a buffer.
        world.put(at(0, 1, 1), lever());
        world.put(at(1, 1, 0), lamp());
        world.put(at(1, 1, 1), floor(RED));
        world.put(at(2, 1, 1), floor(gate(Kind::Buffer, Face::East, 0)));
        world.put(at(3, 1, 1), floor(RED));
        world.put(at(3, 1, 0), lever());
        world.put(at(4, 1, 1), lamp());
        // A multiplexer with a lever at each input; that behind it chooses.
        world.put(at(1, 1, 4), lever());
        world.put(at(2, 1, 3), lever());
        world.put(at(2, 1, 5), lever());
        world.put(at(2, 1, 4), floor(gate(Kind::Multiplexer, Face::East, 0)));
        world.put(at(3, 1, 4), floor(RED));
        world.put(at(4, 1, 4), lamp());
    },
    board: |scene, util| {
        let [near, far] = [at(0, 1, 1), at(3, 1, 0)];
        start(scene, util, "gate_routing", "Routing Signals", 6);
        let row = util.select().from_to(at(0, 1, 0), at(4, 1, 1));
        scene.world().show_section(row, Face::Down);
        scene.idle(20);
        let text = "A buffer lets a signal through one way only";
        note(scene, text, at(2, 1, 1).center(), 120);
        for lever in [near, near, far, far] {
            scene.idle(30);
            switch(scene, util, &[lever]);
        }
        scene.idle(25);

        let row = util.select().from_to(at(1, 1, 3), at(4, 1, 5));
        scene.world().show_section(row, Face::Down);
        scene.idle(20);
        let [chooses, left, right] = [at(1, 1, 4), at(2, 1, 3), at(2, 1, 5)];
        let text = "A multiplexer picks one of two inputs";
        note(scene, text, at(2, 1, 4).center(), 130);
        for lever in [left, chooses, chooses, right] {
            scene.idle(30);
            switch(scene, util, &[lever]);
        }
        scene.idle(50);
        scene.mark_as_finished();
    },
    live: || Box::new(Wired::new()),
};

pub const TIMING: Foreign = Foreign {
    items: &[
        "kubache_circuits:pulse_former_gate",
        "kubache_circuits:repeater_gate",
    ],
    namespace: MOD,
    build: |world| {
        plate(world, [7, 7]);
        world.put(at(1, 1, 0), lever());
        world.put(at(2, 1, 0), floor(RED));
        world.put(at(3, 1, 0), floor(gate(Kind::Pulse, Face::East, 0)));
        world.put(at(4, 1, 0), floor(RED));
        world.put(at(5, 1, 0), lamp());
        // One lever for three repeaters that wait 2, 16 and 32 ticks.
        world.put(at(1, 1, 4), lever());
        (2..7).for_each(|z| world.put(at(2, 1, z), floor(RED)));
        for (z, mode) in [(2, 0), (4, 4), (6, 5)] {
            let repeater = gate(Kind::Repeater, Face::East, mode);
            world.put(at(3, 1, z), floor(repeater));
            world.put(at(4, 1, z), floor(RED));
            world.put(at(5, 1, z), lamp());
        }
    },
    board: |scene, util| {
        start(scene, util, "gate_timing", "Pulses and Delays", 7);
        let row = util.select().from_to(at(1, 1, 0), at(5, 1, 0));
        scene.world().show_section(row, Face::Down);
        scene.idle(20);
        let text = "A pulse former flashes once, however long the signal lasts";
        note(scene, text, at(3, 1, 0).center(), 110);
        scene.idle(30);
        switch(scene, util, &[at(1, 1, 0)]);
        scene.idle(60);
        switch(scene, util, &[at(1, 1, 0)]);
        scene.idle(20);
        switch(scene, util, &[at(1, 1, 0)]);
        scene.idle(30);

        let rows = util.select().from_to(at(1, 1, 2), at(5, 1, 6));
        scene.world().show_section(rows, Face::Down);
        scene.idle(20);
        let text = "A repeater passes the signal on later; its mode sets the delay";
        note(scene, text, at(3, 1, 4).center(), 130);
        scene.idle(25);
        for _ in 0..3 {
            switch(scene, util, &[at(1, 1, 4)]);
            scene.idle(50);
        }
        scene.mark_as_finished();
    },
    live: || Box::new(Wired::new()),
};

pub const CREATE: Foreign = Foreign {
    items: &["kubache_circuits:and_gate"],
    namespace: MOD,
    build: |world| {
        plate(world, [5, 5]);
        motor(world, at(4, 1, 3), 32.0);
        world.put(at(3, 1, 3), turning("create:shaft"));
        world.put(at(2, 1, 3), clutch());
        world.put(at(1, 1, 3), turning("create:shaft"));
        world.put(at(0, 1, 3), turning("create:cogwheel"));
        world.put(MIDDLE, floor(gate(Kind::And, Face::South, 0)));
        world.put(at(1, 1, 2), lever());
        world.put(at(3, 1, 2), lever());
    },
    board: |scene, util| {
        let levers = [at(1, 1, 2), at(3, 1, 2)];
        start(scene, util, "gate_create", "Gates and Create", 5);
        let line = util.select().from_to(at(0, 1, 3), at(4, 1, 3));
        scene.world().show_section(line, Face::Down);
        scene.idle(12);
        place(scene, util, &[levers[0], MIDDLE, levers[1]], 5);
        scene.idle(10);
        leave_two_inputs(scene, util, &[(MIDDLE, Kind::And)], Face::South);
        let text = "Gates control Create's machines too";
        note(scene, text, at(0, 1, 3).center(), 80);
        scene.idle(40);
        switch(scene, util, &levers[..1]);
        scene.idle(50);

        let text = "With both levers on, the clutch stops the shaft";
        note(scene, text, at(0, 1, 3).center(), 100);
        // Twice, or the shaft looks stuck.
        for pause in [30, 40, 40, 40] {
            scene.idle(pause);
            switch(scene, util, &levers[1..]);
        }
        scene.idle(50);
        scene.mark_as_finished();
    },
    live: || Box::new(Wired::new()),
};

/// A lever that is on, for the tests.
#[cfg(test)]
pub fn is_on(state: &create_engine::ponder::world::State) -> bool {
    state.get("powered") == Some("true")
}
