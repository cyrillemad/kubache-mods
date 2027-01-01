//! The plate of a gate: which of its pixels are raised and what lights them. `art/gates.py` draws
//! the textures and writes the map.

use std::sync::OnceLock;

use circuit_rules::gate::{Gate, Kind};

/// Rows of pixels; row 0 is the edge a gate gives its signal to, column 15 its right edge.
pub type Map = [[u8; 16]; 16];

/// The name of a gate in the files and in its item.
pub fn name(kind: Kind) -> &'static str {
    match kind {
        Kind::Or => "or",
        Kind::Nor => "nor",
        Kind::Not => "not",
        Kind::And => "and",
        Kind::Nand => "nand",
        Kind::Xor => "xor",
        Kind::Xnor => "xnor",
        Kind::Buffer => "buffer",
        Kind::Multiplexer => "multiplexer",
        Kind::Pulse => "pulse_former",
        Kind::Repeater => "repeater",
    }
}

fn modes(kind: Kind) -> u8 {
    Gate {
        kind,
        turn: 0,
        mode: 0,
    }
    .modes()
}

/// Every gate in every mode, in the order of the maps.
pub fn all() -> impl Iterator<Item = (Kind, u8)> {
    let kinds = Kind::ALL.into_iter();
    kinds.flat_map(|kind| (0..modes(kind)).map(move |mode| (kind, mode)))
}

/// The number of a gate in this mode among `all`.
pub fn index(kind: Kind, mode: u8) -> usize {
    let before = Kind::ALL.into_iter().take_while(|other| *other != kind);
    before.map(|kind| usize::from(modes(kind))).sum::<usize>() + usize::from(mode)
}

fn read_maps() -> Vec<Map> {
    let mut lines = include_str!("gates.txt").lines();
    let mut maps = Vec::new();
    for (kind, mode) in all() {
        let title = lines.next();
        debug_assert_eq!(title, Some(&*format!("{} {mode}", name(kind))));
        maps.push(std::array::from_fn(|_| {
            let row = lines.next().unwrap_or_default().as_bytes();
            row.try_into().unwrap_or([b'.'; 16])
        }));
    }
    maps
}

pub fn map(kind: Kind, mode: u8) -> &'static Map {
    static MAPS: OnceLock<Vec<Map>> = OnceLock::new();
    &MAPS.get_or_init(read_maps)[index(kind, mode)]
}

/// How far a pixel stands out from the face, in pixels.
pub fn height(pixel: u8) -> u8 {
    match pixel {
        b'#' | b's' | b'1' | b'2' => 3,
        b't' => 4,
        _ => 2,
    }
}

/// The bit of `lamps` that lights a pixel.
pub fn lamp(pixel: u8) -> Option<u8> {
    Some(match pixel {
        b'F' => 0,
        b'R' => 1,
        b'B' => 2,
        b'L' => 3,
        b'o' | b's' | b't' => OUTPUT,
        b'1' => LEFT_WAY,
        b'2' => LEFT_WAY + 1,
        _ => return None,
    })
}

const OUTPUT: u8 = 4;
const LEFT_WAY: u8 = 5;

/// What is lit on a gate that gets a signal at the edges `given` of its face. Bits 0 to 3: its
/// front, right, back and left; 4: its output; 5 and 6: the left and the right way of a
/// multiplexer.
pub fn lamps(gate: Gate, given: u8, is_lit: bool) -> u8 {
    let outputs = if is_lit { gate.outputs() } else { 0 };
    let on = given & gate.inputs() | outputs;
    let edges = (on >> gate.turn | on << (4 - gate.turn)) & 0xF;
    let way = match gate.kind {
        Kind::Multiplexer if edges & 1 << 2 != 0 => 1 << LEFT_WAY,
        Kind::Multiplexer => 1 << (LEFT_WAY + 1),
        _ => 0,
    };
    edges | u8::from(is_lit) << OUTPUT | way
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mode_has_its_map_and_texture() {
        assert_eq!(all().count(), 52);
        let folder = crate::parts::tests::folder();
        for (kind, mode) in all() {
            let name = name(kind);
            let known = map(kind, mode)
                .iter()
                .flatten()
                .all(|p| b".FRBLo#st12".contains(p));
            assert!(known, "{name} {mode}");
            let path = format!("assets/kubache_circuits/textures/block/gate/{name}_{mode}.png");
            let png = std::fs::read(folder.join(&path)).expect(&path);
            assert_eq!(png[16..24], [0, 0, 0, 16, 0, 0, 0, 16], "{path}");
        }
    }

    #[test]
    fn traces_reach_the_edges_that_work() {
        for (kind, mode) in all() {
            let (gate, map) = (
                Gate {
                    kind,
                    turn: 0,
                    mode,
                },
                map(kind, mode),
            );
            let works = gate.inputs() | gate.outputs();
            for (r, (x, y)) in [(7, 0), (15, 7), (7, 15), (0, 7)].into_iter().enumerate() {
                let is_trace = map[y][x] == b"FRBL"[r];
                assert_eq!(is_trace, works >> r & 1 == 1, "{kind:?} {mode} {r}");
            }
        }
    }

    #[test]
    fn a_turned_gate_lights_its_own_edges() {
        // Its back looks to edge 3 of the face.
        let gate = Gate {
            kind: Kind::Or,
            turn: 1,
            mode: 0,
        };
        assert_eq!(lamps(gate, 1 << 3, false), 1 << 2);
        assert_eq!(lamps(gate, 0, true), 1 << 4 | 1);
    }

    #[test]
    fn the_multiplexer_shows_its_choice() {
        let gate = Gate {
            kind: Kind::Multiplexer,
            turn: 0,
            mode: 0,
        };
        assert_eq!(lamps(gate, 0, false) >> 5, 0b10);
        assert_eq!(lamps(gate, 1 << 2, false) >> 5, 0b01);
    }

    #[test]
    fn a_switched_off_input_is_dark() {
        let gate = Gate {
            kind: Kind::Or,
            turn: 0,
            mode: 1,
        };
        assert_eq!(lamps(gate, 1 << 1, false), 0);
        assert_eq!(lamps(gate, 1 << 2, false), 1 << 2);
    }
}
