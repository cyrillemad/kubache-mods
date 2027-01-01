//! The plate of a gate: which of its pixels are raised and what lights them. `art/gates.py` draws
//! the textures and writes the map.

use std::sync::OnceLock;

use circuit_rules::gate::{Gate, Kind};
use circuit_rules::geometry::Side;

use crate::shape::{Pen, Quad};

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

/// A rectangle of a plate, and the lamp that lights it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Patch {
    pub quad: Quad,
    pub lamp: Option<u8>,
}

/// A rectangle as `Pen` takes it.
struct Cut {
    corners: [[f32; 3]; 4],
    out: [f32; 3],
    pixels: [[f32; 2]; 4],
    lamp: Option<u8>,
}

/// The rectangles of a map, with like pixels in one. `is_glow`: only of those that a lamp lights.
fn cut(map: &Map, is_glow: bool) -> Vec<Cut> {
    // Where a pixel stands out, and its lamp if that matters.
    let look = |x: usize, y: usize| {
        let pixel = map[y][x];
        let lamp = lamp(pixel).filter(|_| is_glow);
        (!is_glow || lamp.is_some()).then(|| (height(pixel), lamp))
    };
    let mut cuts = Vec::new();
    let mut is_taken = [[false; 16]; 16];
    for (y, x) in (0..16).flat_map(|y| (0..16).map(move |x| (y, x))) {
        let Some((h, lamp)) = look(x, y).filter(|_| !is_taken[y][x]) else {
            continue;
        };
        let is_like = |x: usize, y: usize| look(x, y) == Some((h, lamp)) && !is_taken[y][x];
        let right = (x..16).find(|x| !is_like(*x, y)).unwrap_or(16);
        let low = (y..16).find(|y| !(x..right).all(|x| is_like(x, *y)));
        let low = low.unwrap_or(16);
        for row in &mut is_taken[y..low] {
            row[x..right].fill(true);
        }
        let pixels = [[x, y], [right, y], [right, low], [x, low]];
        let pixels = pixels.map(|pixel| pixel.map(|n| n as f32));
        cuts.push(Cut {
            corners: pixels.map(|[x, y]| [8.0 - y, 8.0 - x, h.into()]),
            out: [0.0, 0.0, 1.0],
            pixels,
            lamp,
        });
    }
    // The walls where a pixel stands over the one beside it.
    for (dx, dy) in [(0, -1), (0, 1), (-1, 0), (1, 0)] {
        let wall = |x: usize, y: usize| {
            let (h, lamp) = look(x, y)?;
            let beside = (x.checked_add_signed(dx), y.checked_add_signed(dy));
            let low = match beside {
                (Some(x @ 0..16), Some(y @ 0..16)) => height(map[y][x]),
                _ => 0,
            };
            (h > low).then_some((low, h, lamp))
        };
        // `n`: along the wall.
        let pixel = |line: usize, n: usize| if dx == 0 { (n, line) } else { (line, n) };
        for line in 0..16 {
            let mut n = 0;
            while n < 16 {
                let at = |n| {
                    let (x, y) = pixel(line, n);
                    wall(x, y)
                };
                let Some((low, h, lamp)) = at(n) else {
                    n += 1;
                    continue;
                };
                let end = (n..16).find(|n| at(*n) != Some((low, h, lamp)));
                let end = end.unwrap_or(16);
                let (near, far) = (line as f32, line as f32 + 1.0);
                let edge = if dx + dy < 0 { near } else { far };
                let points = [(n, low), (n, h), (end, h), (end, low)];
                let points = points.map(|(n, h)| (n as f32, h));
                let corners = points.map(|(n, h)| match dx {
                    0 => [8.0 - edge, 8.0 - n, h.into()],
                    _ => [8.0 - n, 8.0 - edge, h.into()],
                });
                // The height of the wall is the width of its one row of pixels.
                let pixels = points.map(|(n, at)| {
                    let across = if at == h { near } else { far };
                    if dx == 0 { [n, across] } else { [across, n] }
                });
                cuts.push(Cut {
                    corners,
                    out: [-dy as f32, -dx as f32, 0.0],
                    pixels,
                    lamp,
                });
                n = end;
            }
        }
    }
    cuts
}

/// The rectangles of a gate on a face. `is_glow`: only those that a lamp lights. The side to the
/// face is left out.
pub fn patches(face: Side, gate: Gate, is_glow: bool) -> Vec<Patch> {
    static CUTS: OnceLock<Vec<[Vec<Cut>; 2]>> = OnceLock::new();
    let cuts = CUTS.get_or_init(|| {
        let maps = all().map(|(kind, mode)| map(kind, mode));
        maps.map(|map| [cut(map, false), cut(map, true)]).collect()
    });
    let cuts = &cuts[index(gate.kind, gate.mode)][usize::from(is_glow)];
    let mut pen = Pen::new(face, gate.turn);
    for cut in cuts {
        pen.quad(cut.corners, cut.out, cut.pixels);
    }
    let quads = pen.quads.into_iter().zip(cuts);
    let patches = quads.map(|(quad, cut)| Patch {
        quad,
        lamp: cut.lamp,
    });
    patches.collect()
}

#[cfg(test)]
mod tests {
    use circuit_rules::geometry::edge;

    use super::*;
    use crate::shape::vector;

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

    fn middle(quad: &Quad) -> [f32; 3] {
        std::array::from_fn(|i| quad.corners.iter().map(|c| c[i]).sum::<f32>() / 4.0)
    }

    /// How far it reaches along each axis.
    fn size(quad: &Quad) -> [f32; 3] {
        std::array::from_fn(|i| {
            let along = quad.corners.map(|c| c[i]).into_iter();
            along.clone().fold(f32::MIN, f32::max) - along.fold(f32::MAX, f32::min)
        })
    }

    fn area(quad: &Quad) -> f32 {
        let sides = size(quad);
        sides.into_iter().filter(|side| *side > 0.0).product()
    }

    #[test]
    fn the_front_of_the_plate_faces_its_edge() {
        for face in Side::ALL {
            for turn in 0..4 {
                let gate = Gate {
                    kind: Kind::Or,
                    turn,
                    mode: 0,
                };
                for Patch { quad, lamp } in patches(face, gate, true) {
                    let Some(r @ 0..4) = lamp else { continue };
                    let out = vector(edge(face, (turn + r) % 4));
                    let middle = middle(&quad);
                    let far: f32 = (0..3).map(|i| (middle[i] - 8.0) * out[i]).sum();
                    assert!(far > 3.0, "{face:?} {turn} {r} {quad:?}");
                }
                for is_glow in [false, true] {
                    for Patch { quad, .. } in patches(face, gate, is_glow) {
                        let corners = quad.corners.as_flattened();
                        assert!(corners.iter().all(|c| (0.0..=16.0).contains(c)), "{quad:?}");
                        let pixels = quad.pixels.as_flattened();
                        assert!(pixels.iter().all(|c| (0.0..=16.0).contains(c)), "{quad:?}");
                        assert_ne!(quad.side, face);
                    }
                }
            }
        }
    }

    #[test]
    fn a_plate_covers_its_face_once() {
        for (kind, mode) in all() {
            let gate = Gate {
                kind,
                turn: 2,
                mode,
            };
            let tops = |is_glow| -> f32 {
                let patches = patches(Side::North, gate, is_glow).into_iter();
                let tops = patches.filter(|p| p.quad.side == Side::South);
                tops.map(|p| area(&p.quad)).sum()
            };
            assert_eq!(tops(false), 256.0);
            let glowing = map(kind, mode).iter().flatten();
            let glowing = glowing.filter(|pixel| lamp(**pixel).is_some()).count();
            assert_eq!(tops(true), glowing as f32);
        }
    }

    #[test]
    fn a_plate_shows_the_pixels_of_its_map() {
        for (kind, mode) in all() {
            let gate = Gate {
                kind,
                turn: 0,
                mode,
            };
            for Patch { quad, lamp: by } in patches(Side::Down, gate, true) {
                let of = |i: usize| quad.pixels.iter().map(|p| p[i]).sum::<f32>() / 4.0;
                let pixel = map(kind, mode)[of(1) as usize][of(0) as usize];
                assert_eq!(lamp(pixel), by, "{kind:?} {mode} {quad:?}");
            }
        }
    }

    #[test]
    fn a_plate_is_not_a_heap_of_pixels() {
        for (kind, mode) in all() {
            let gate = Gate {
                kind,
                turn: 0,
                mode,
            };
            let count = patches(Side::Down, gate, false).len();
            assert!(count <= 90, "{kind:?} {mode}: {count}");
        }
    }

    /// What `glow.vsh` makes of the strength of a gate.
    fn brightness(lamps: u8, lamp: u8) -> u8 {
        let is_on = lamps >> lamp & 1 == 1;
        match lamp {
            _ if !is_on => 0,
            LEFT_WAY.. if lamps >> OUTPUT & 1 == 0 => 1,
            _ => 255,
        }
    }

    #[test]
    fn lamps_in_the_shader_match_the_plate() {
        let gates =
            all().flat_map(|(kind, mode)| (0..4).map(move |turn| Gate { kind, turn, mode }));
        for gate in gates {
            for given in 0..16 {
                for is_lit in [false, true] {
                    let lamps = lamps(gate, given, is_lit);
                    for r in 0..4 {
                        let edge = 1 << ((gate.turn + r) % 4);
                        let gives = is_lit && gate.outputs() & edge != 0;
                        let hears = given & gate.inputs() & edge != 0;
                        let light = brightness(lamps, r);
                        assert_eq!(light, if gives || hears { 255 } else { 0 });
                    }
                    assert_eq!(brightness(lamps, OUTPUT), if is_lit { 255 } else { 0 });
                    let ways = [LEFT_WAY, LEFT_WAY + 1].map(|way| brightness(lamps, way));
                    let chosen = if is_lit { 255 } else { 1 };
                    let is_left = given >> ((gate.turn + 2) % 4) & 1 == 1;
                    assert_eq!(
                        ways,
                        match (gate.kind, is_left) {
                            (Kind::Multiplexer, true) => [chosen, 0],
                            (Kind::Multiplexer, false) => [0, chosen],
                            _ => [0, 0],
                        }
                    );
                }
            }
        }
    }
}
