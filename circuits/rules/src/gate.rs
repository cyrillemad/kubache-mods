//! Logic gates: what each of them gives for what it is given.
//!
//! Edges before the turn: 0 front, 1 right, 2 back, 3 left. A set of edges is a mask of four bits.

use crate::net::SourceId;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Or,
    Nor,
    Not,
    And,
    Nand,
    Xor,
    Xnor,
    Buffer,
    Multiplexer,
    Pulse,
    Repeater,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Gate {
    pub kind: Kind,
    /// Edge `r` of the gate is edge `r + turn` of its face.
    pub turn: u8,
    /// Which edges are switched off, or how long a repeater waits.
    pub mode: u8,
}

const FRONT: u8 = 1;
const RIGHT: u8 = 2;
const BACK: u8 = 4;
const LEFT: u8 = 8;

/// By mode, in ticks.
const REPEATER_DELAYS: [u64; 9] = [2, 4, 6, 8, 16, 32, 64, 128, 256];

impl Kind {
    /// In the order they are saved in: add new ones at the end.
    pub const ALL: [Kind; 11] = [
        Kind::Or,
        Kind::Nor,
        Kind::Not,
        Kind::And,
        Kind::Nand,
        Kind::Xor,
        Kind::Xnor,
        Kind::Buffer,
        Kind::Multiplexer,
        Kind::Pulse,
        Kind::Repeater,
    ];
}

impl Gate {
    /// How many modes this kind has, from 0.
    pub fn modes(self) -> u8 {
        match self.kind {
            Kind::Or | Kind::Nor | Kind::Not | Kind::And | Kind::Nand => 7,
            Kind::Buffer => 4,
            Kind::Repeater => REPEATER_DELAYS.len() as u8,
            Kind::Xor | Kind::Xnor | Kind::Multiplexer | Kind::Pulse => 1,
        }
    }

    /// The same gate after one more click with a screwdriver.
    pub fn next_mode(self) -> Gate {
        let mode = match self.kind {
            // One edge off, then two; never all three.
            Kind::Or | Kind::Nor | Kind::Not | Kind::And | Kind::Nand => match self.mode {
                0 => 1,
                1 => 2,
                2 => 4,
                4 => 5,
                5 => 6,
                6 => 3,
                _ => 0,
            },
            _ => (self.mode + 1) % self.modes(),
        };
        Gate { mode, ..self }
    }

    /// The edges of its face that it listens to.
    pub fn inputs(self) -> u8 {
        self.to_face(self.own_inputs())
    }

    /// The edges of its face that it gives a signal to.
    pub fn outputs(self) -> u8 {
        self.to_face(match self.kind {
            Kind::Not => without([RIGHT, FRONT, LEFT], self.mode),
            Kind::Buffer => without([RIGHT, LEFT, 0], self.mode) | FRONT,
            _ => FRONT,
        })
    }

    fn own_inputs(self) -> u8 {
        match self.kind {
            Kind::Or | Kind::Nor | Kind::And | Kind::Nand => {
                without([RIGHT, BACK, LEFT], self.mode)
            }
            Kind::Xor | Kind::Xnor => RIGHT | LEFT,
            Kind::Multiplexer => RIGHT | BACK | LEFT,
            Kind::Not | Kind::Buffer | Kind::Pulse | Kind::Repeater => BACK,
        }
    }

    /// Whether the gate is to give a signal when these edges of its face get one. A pulse former
    /// answers whether it is given anything: it gives a signal only when that begins.
    pub(crate) fn is_on(self, given: u8) -> bool {
        let inputs = self.own_inputs();
        let given = turned(given, 4 - self.turn % 4) & inputs;
        let has = |edge| given & edge != 0;
        match self.kind {
            Kind::Or | Kind::Buffer | Kind::Pulse | Kind::Repeater => given != 0,
            Kind::Nor | Kind::Not => given == 0,
            Kind::And => given == inputs,
            Kind::Nand => given != inputs,
            Kind::Xor => has(RIGHT) != has(LEFT),
            Kind::Xnor => has(RIGHT) == has(LEFT),
            Kind::Multiplexer if has(BACK) => has(LEFT),
            Kind::Multiplexer => has(RIGHT),
        }
    }

    /// Ticks from a new input to the answer.
    pub(crate) fn delay(self) -> u64 {
        match self.kind {
            Kind::Repeater => REPEATER_DELAYS[usize::from(self.mode) % REPEATER_DELAYS.len()],
            _ => 2,
        }
    }

    fn to_face(self, edges: u8) -> u8 {
        turned(edges, self.turn % 4)
    }
}

/// The edges that bits 0, 1 and 2 of `mode` have not switched off.
fn without(edges: [u8; 3], mode: u8) -> u8 {
    let on = edges.iter().enumerate();
    on.filter(|(bit, _)| mode >> bit & 1 == 0)
        .map(|(_, edge)| edge)
        .sum()
}

fn turned(edges: u8, turn: u8) -> u8 {
    (edges << turn | edges >> (4 - turn)) & 0xF
}

/// What a gate keeps between ticks.
#[derive(Debug, Default)]
pub(crate) struct Memory {
    /// It gives a signal.
    pub is_lit: bool,
    /// A pulse former has seen its input on.
    pub was_on: bool,
    /// The tick it is to switch at.
    pub due: Option<u64>,
    /// The edges that got a signal when it last looked. Found again after loading.
    pub seen: u8,
    /// What the world gives each edge of its face.
    pub given: [u8; 4],
    /// The source of each edge it gives a signal to.
    pub sources: [Option<SourceId>; 4],
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Side;
    use crate::graph::{Circuits, Part};
    use crate::net::Port;
    use crate::test_world::{Flat, floor, trace};

    /// The edges that are off in each mode of a gate that can switch off three of them.
    const OFF: [&str; 7] = ["", "a", "b", "ab", "c", "ac", "bc"];

    /// Edges by letter: front, right, back, left.
    fn edges(of: &str) -> u8 {
        of.chars().map(|c| 1 << "frbl".find(c).unwrap()).sum()
    }

    fn without(all: &str, mode: u8) -> u8 {
        let named = all.chars().zip("abc".chars());
        let on = named.filter(|(_, name)| !OFF[usize::from(mode)].contains(*name));
        edges(&on.map(|(edge, _)| edge).collect::<String>())
    }

    /// Inputs, outputs and the outputs for `on`, written down apart from the code under test.
    fn expected(kind: Kind, mode: u8, on: u8) -> (u8, u8, u8) {
        let has = |edge: &str| on & edges(edge) != 0;
        let (inputs, outputs, is_lit) = match kind {
            Kind::Or | Kind::Nor | Kind::And | Kind::Nand => {
                let inputs = without("rbl", mode);
                let lit = match kind {
                    Kind::Or => on & inputs != 0,
                    Kind::Nor => on & inputs == 0,
                    Kind::And => on & inputs == inputs,
                    _ => on & inputs != inputs,
                };
                (inputs, edges("f"), lit)
            }
            Kind::Not => (edges("b"), without("rfl", mode), !has("b")),
            Kind::Buffer => (edges("b"), without("rl", mode) | edges("f"), has("b")),
            Kind::Xor => (edges("rl"), edges("f"), has("r") != has("l")),
            Kind::Xnor => (edges("rl"), edges("f"), has("r") == has("l")),
            Kind::Multiplexer => {
                let lit = if has("b") { has("l") } else { has("r") };
                (edges("rbl"), edges("f"), lit)
            }
            Kind::Pulse | Kind::Repeater => (edges("b"), edges("f"), has("b")),
        };
        (inputs, outputs, if is_lit { outputs } else { 0 })
    }

    fn turned(mask: u8, turn: u8) -> u8 {
        (mask << turn | mask >> (4 - turn)) & 0xF
    }

    #[test]
    fn modes_go_round() {
        let round = |kind| {
            let mut gate = Gate {
                kind,
                turn: 0,
                mode: 0,
            };
            let mut modes = vec![0];
            loop {
                gate = gate.next_mode();
                if gate.mode == 0 {
                    return modes;
                }
                modes.push(gate.mode);
            }
        };
        for kind in [Kind::Or, Kind::Nor, Kind::Not, Kind::And, Kind::Nand] {
            assert_eq!(round(kind), [0, 1, 2, 4, 5, 6, 3]);
        }
        assert_eq!(round(Kind::Buffer), [0, 1, 2, 3]);
        assert_eq!(round(Kind::Repeater), [0, 1, 2, 3, 4, 5, 6, 7, 8]);
        for kind in [Kind::Xor, Kind::Xnor, Kind::Multiplexer, Kind::Pulse] {
            assert_eq!(round(kind), [0]);
        }
    }

    #[test]
    fn every_simple_gate_follows_its_table() {
        for kind in Kind::ALL.into_iter().filter(|kind| *kind != Kind::Pulse) {
            let modes = match kind {
                Kind::Or | Kind::Nor | Kind::Not | Kind::And | Kind::Nand => 7,
                Kind::Buffer => 4,
                Kind::Repeater => 9,
                _ => 1,
            };
            for mode in 0..modes {
                for turn in 0..4 {
                    for on in 0..16 {
                        let gate = Gate { kind, turn, mode };
                        let (inputs, outputs, lit) = expected(kind, mode, on);
                        let case = format!("{gate:?}, {on:04b}");
                        assert_eq!(gate.inputs(), turned(inputs, turn), "{case}");
                        assert_eq!(gate.outputs(), turned(outputs, turn), "{case}");
                        let mut circuits = Circuits::new();
                        let at = floor(0, 0, 0);
                        circuits.set_part(at, Some(Part::Gate(gate)), &Flat::default());
                        for r in (0..4).filter(|r| turned(on, turn) >> r & 1 == 1) {
                            circuits.set_input(Port { at, edge: Some(r) }, 1);
                        }
                        for now in 0..600 {
                            circuits.run(now);
                        }
                        assert_eq!(circuits.outputs(at), turned(lit, turn), "{case}");
                    }
                }
            }
        }
    }

    #[test]
    fn delays() {
        let buffer = |inputs: &[_]| trace(Kind::Buffer, 0, inputs);
        assert_eq!(
            buffer(&[(10, true), (20, false)]),
            [(12, true), (22, false)]
        );
        // Shorter than the delay.
        assert_eq!(buffer(&[(10, true), (11, false)]), []);
        // A repeater makes it longer instead.
        let repeater = trace(Kind::Repeater, 1, &[(10, true), (11, false)]);
        assert_eq!(repeater, [(14, true), (18, false)]);
        let pulse = trace(Kind::Pulse, 0, &[(10, true), (30, false), (40, true)]);
        assert_eq!(pulse, [(10, true), (12, false), (40, true), (42, false)]);
        for (mode, delay) in [2, 4, 6, 8, 16, 32, 64, 128, 256].into_iter().enumerate() {
            let found = trace(Kind::Repeater, mode as u8, &[(10, true)]);
            assert_eq!(found, [(10 + delay, true)]);
        }
    }

    #[test]
    fn sides_of_a_gate_on_the_floor() {
        use crate::geometry::edge;
        // Turned by nothing it looks south.
        assert_eq!(edge(Side::Down, 0), Side::South);
    }
}
