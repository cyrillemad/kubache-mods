//! Worlds for tests.

use std::collections::HashMap;

use crate::geometry::{Place, Pos, Side, Slot};
use crate::graph::{Circuits, Part, Surroundings};
use crate::net::Port;
use crate::wire::Wire;

/// Everything is open unless said otherwise.
#[derive(Default)]
pub struct Flat(pub HashMap<Pos, Option<bool>>);

impl Surroundings for Flat {
    fn is_open(&self, _: u16, pos: Pos) -> Option<bool> {
        self.0.get(&pos).copied().unwrap_or(Some(true))
    }
}

pub fn face(pos: Pos, side: Side) -> Place {
    Place {
        dim: 0,
        pos,
        slot: Slot::Face(side),
    }
}

pub fn floor(x: i32, y: i32, z: i32) -> Place {
    face([x, y, z], Side::Down)
}

pub const RED: Option<Part> = Some(Part::Wire(Wire::RedAlloy));

pub fn wires(at: impl IntoIterator<Item = Place>) -> Circuits {
    let mut circuits = Circuits::new();
    for at in at {
        circuits.set_part(at, RED, &Flat::default());
    }
    circuits
}

/// Wires in a row along x.
pub fn line(length: i32) -> Circuits {
    wires((0..length).map(|x| floor(x, 0, 0)))
}

/// What the world gives the wire `x` of a row.
pub fn port(x: i32) -> Port {
    Port {
        at: floor(x, 0, 0),
        edge: None,
    }
}

/// Numbers that look random and are the same in every run.
pub struct Dice(pub u64);

impl Dice {
    pub fn roll(&mut self, below: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 20) % u64::from(below)) as u32
    }

    /// A place in a cube of `size` blocks.
    pub fn place(&mut self, size: u32) -> Place {
        let pos = std::array::from_fn(|_| self.roll(size) as i32);
        face(pos, Side::ALL[self.roll(6) as usize])
    }

    pub fn wire(&mut self) -> Part {
        Part::Wire(match self.roll(4) {
            0 => Wire::Insulated(0),
            1 => Wire::Insulated(1),
            _ => Wire::RedAlloy,
        })
    }
}
