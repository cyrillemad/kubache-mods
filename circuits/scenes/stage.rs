//! The blocks that the scenes are built of.

use circuit_rules::gate::{Gate, Kind};
use circuit_rules::geometry::Side;
use circuit_rules::graph::Part;
use circuit_rules::wire::Wire;
use create_engine::ponder::geom::{Face, Pos, at};
use create_engine::ponder::world::{State, World};

use crate::wiring::block;

pub const RED: Part = Part::Wire(Wire::RedAlloy);

/// Insulated wires, by the place of their colour in `circuits::parts::COLOURS`.
pub const fn insulated(colour: u8) -> Part {
    Part::Wire(Wire::Insulated(colour))
}

/// A gate on the floor that gives its signal to `front`.
pub fn gate(kind: Kind, front: Face, mode: u8) -> Part {
    let turn = match front {
        Face::West => 1,
        Face::North => 2,
        Face::East => 3,
        _ => 0,
    };
    Part::Gate(Gate { kind, turn, mode })
}

pub fn floor(part: Part) -> State {
    block(&[(Side::Down, part)])
}

pub fn stone() -> State {
    State::of("minecraft:smooth_stone")
}

/// A lever that stands on the floor.
pub fn lever() -> State {
    State::of("minecraft:lever")
        .with("face", "floor")
        .with("facing", "west")
        .with("powered", false)
}

pub fn lamp() -> State {
    State::of("minecraft:redstone_lamp").with("lit", false)
}

/// Dust in a line from west to east.
pub fn dust() -> State {
    let dust = State::of("minecraft:redstone_wire").with("power", 0);
    let dust = dust.with("east", "side").with("west", "side");
    dust.with("north", "none").with("south", "none")
}

/// A tube that shows its level to the north, where a scene is seen from.
pub fn nixie() -> State {
    State::of("create:nixie_tube")
        .facing(Face::North)
        .with("double_face", "floor")
}

/// The floor of a scene, laid as in Create's own.
pub fn plate(world: &mut World, [width, depth]: [i32; 2]) {
    for (x, z) in (0..width).flat_map(|x| (0..depth).map(move |z| (x, z))) {
        let block = match (x + z) % 2 {
            0 => "minecraft:white_concrete",
            _ => "minecraft:snow_block",
        };
        world.put(at(x, 0, z), State::of(block));
    }
}

/// A motor that turns what stands in a line to its west.
pub fn motor(world: &mut World, pos: Pos, speed: f32) {
    world.put(pos, State::of("create:creative_motor").facing(Face::West));
    if let Some(motor) = world.entity_mut(pos) {
        motor.put_float("Speed", speed);
    }
}

pub fn clutch() -> State {
    let clutch = State::of("create:clutch").with("axis", "x");
    clutch.with("powered", false)
}

pub fn turning(name: &str) -> State {
    State::of(name).with("axis", "x")
}
