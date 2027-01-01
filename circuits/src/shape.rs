//! The form of a wire: a few boxes on a face of its block.

use circuit_rules::geometry::{Side, edge};
use circuit_rules::graph::Part;
use circuit_rules::wire::Wire;

use crate::parts::height;

/// A rectangle, in sixteenths of a block from the lowest corner of the wire's block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad {
    pub corners: [[f32; 3]; 4],
    /// In pixels of the wire's texture.
    pub pixels: [[f32; 2]; 4],
    pub side: Side,
    /// The block it is in, if not the wire's own: round an outer corner.
    pub beyond: Option<Side>,
}

/// A wire, and the heights of the wires it meets in its own block, by edge.
#[derive(Clone, Copy, Debug)]
pub struct Form {
    pub face: Side,
    pub wire: Wire,
    pub arms: u8,
    pub round: u8,
    pub inside: [Option<f32>; 4],
}

/// Half the width of a wire, of the knob of a lone one, and of the part that glows.
fn halves(wire: Wire) -> (f32, f32, f32) {
    match wire {
        Wire::RedAlloy => (1.0, 3.0, 1.0),
        Wire::Insulated(_) => (2.0, 4.0, 1.0),
    }
}

pub fn vector(side: Side) -> [f32; 3] {
    side.step([0; 3]).map(|c| c as f32)
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Draws on a face of a block. `l` leads to edge `r`, `c` across it, `h` away from the face.
pub struct Pen {
    along: [f32; 3],
    across: [f32; 3],
    up: [f32; 3],
    base: [f32; 3],
    beyond: Option<Side>,
    pub quads: Vec<Quad>,
}

impl Pen {
    /// Draws on `face`, with `l` to edge `r`.
    pub fn new(face: Side, r: u8) -> Pen {
        let mut pen = Pen {
            along: [0.0; 3],
            across: [0.0; 3],
            up: [0.0; 3],
            base: [0.0; 3],
            beyond: None,
            quads: Vec::new(),
        };
        pen.turn(face, r);
        pen
    }

    fn turn(&mut self, face: Side, r: u8) {
        self.along = vector(edge(face, r));
        self.up = vector(face.opposite());
        self.across = cross(self.up, self.along);
        self.base = vector(face).map(|c| 8.0 + c * 8.0);
    }

    /// A rectangle with these corners (`[l, c, h]`) that looks to `out`, a direction in the same
    /// terms, with these pixels at its corners.
    pub fn quad(&mut self, corners: [[f32; 3]; 4], out: [f32; 3], pixels: [[f32; 2]; 4]) {
        let turned = |[l, c, h]: [f32; 3]| -> [f32; 3] {
            std::array::from_fn(|i| self.along[i] * l + self.across[i] * c + self.up[i] * h)
        };
        let out = turned(out);
        let mut corners = corners.map(|p| {
            let p = turned(p);
            std::array::from_fn(|i| p[i] + self.base[i])
        });
        let mut pixels = pixels;
        let edge =
            |n: usize| -> [f32; 3] { std::array::from_fn(|i| corners[n][i] - corners[0][i]) };
        // Seen from outside, the corners have to go round against the clock.
        if dot(cross(edge(1), edge(2)), out) < 0.0 {
            corners.reverse();
            pixels.reverse();
        }
        let side = Side::ALL
            .into_iter()
            .find(|side| dot(vector(*side), out) > 0.5);
        self.quads.push(Quad {
            corners,
            pixels,
            side: side.unwrap_or(Side::Up),
            beyond: self.beyond,
        });
    }

    /// The top of a box from `from` to `to`. `v`: the pixel row at `l` = 0.
    fn top(&mut self, [from, to]: [f32; 2], half: f32, h: f32, [u, v]: [f32; 2]) {
        let corners = [
            [from, -half, h],
            [from, half, h],
            [to, half, h],
            [to, -half, h],
        ];
        let pixels = corners.map(|[l, c, _]| [u + c, v + l.abs()]);
        self.quad(corners, [0.0, 0.0, 1.0], pixels);
    }

    /// Both long sides.
    fn sides(&mut self, [from, to]: [f32; 2], half: f32, h: f32, [u, v]: [f32; 2]) {
        for c in [-half, half] {
            let corners = [[from, c, 0.0], [from, c, h], [to, c, h], [to, c, 0.0]];
            let pixels = corners.map(|[l, _, at]| [u + h - at, v + l.abs()]);
            self.quad(corners, [0.0, c.signum(), 0.0], pixels);
        }
    }

    fn end(&mut self, l: f32, half: f32, h: f32, [u, v]: [f32; 2]) {
        let corners = [[l, -half, 0.0], [l, -half, h], [l, half, h], [l, half, 0.0]];
        let pixels = corners.map(|[_, c, at]| [u + h - at, v + half + c]);
        self.quad(corners, [1.0, 0.0, 0.0], pixels);
    }
}

/// The rectangles of a wire, or of the part of it that glows. The side to the face it lies on is
/// left out.
pub fn quads(form: &Form, is_glow: bool) -> Vec<Quad> {
    let Form { face, wire, .. } = *form;
    let (half, knob, core) = halves(wire);
    let h = (height(Part::Wire(wire)) * 16.0) as f32;
    // All of a bare wire glows, of a covered one what shows through the slit.
    let is_bare = wire == Wire::RedAlloy;
    let has_sides = !is_glow || is_bare;
    let lid = if is_glow { core } else { half };
    let mut pen = Pen::new(face, 0);
    let is_alone = form.arms == 0;
    let half = if is_alone { knob } else { half };
    let lid = match (is_alone, is_glow && !is_bare) {
        (true, false) => knob,
        _ => lid,
    };
    // The middle. Its pixels are in the middle of the knob's.
    let corners = [
        [-lid, -lid, h],
        [-lid, lid, h],
        [lid, lid, h],
        [lid, -lid, h],
    ];
    let pixels = corners.map(|[l, c, _]| [4.0 + c, 12.0 + l]);
    pen.quad(corners, [0.0, 0.0, 1.0], pixels);
    for r in (0..4).filter(|r| has_sides && form.arms >> r & 1 == 0) {
        pen.turn(face, r);
        pen.end(half, half, h, [8.0, 8.0]);
    }
    for r in (0..4).filter(|r| form.arms >> r & 1 == 1) {
        pen.turn(face, r);
        let to = edge(face, r);
        // Where two wires meet in a corner, one goes all the way and the other up to it.
        let reach = match form.inside[usize::from(r)] {
            Some(other) if face > to => 8.0 - other,
            _ => 8.0,
        };
        let u = half.min(2.0);
        // The slit begins where that of the crossing ends.
        let from = if is_glow { lid } else { half };
        pen.top([from, reach], lid, h, [u, 0.0]);
        if has_sides {
            pen.sides([half, reach], half, h, [4.0, 0.0]);
            pen.end(reach, half, h, [4.0, 0.0]);
        }
        // Round an outer corner one of the two fills the gap between them.
        if form.round >> r & 1 == 1 && face < to.opposite() {
            pen.beyond = Some(to);
            pen.top([8.0, 8.0 + h], lid, h, [u, -8.0]);
            if has_sides {
                pen.sides([8.0, 8.0 + h], half, h, [4.0, -8.0]);
            }
            pen.end(8.0 + h, lid, h, [4.0, 0.0]);
            pen.beyond = None;
        }
    }
    pen.quads
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(face: Side, wire: Wire, arms: u8, round: u8) -> Form {
        Form {
            face,
            wire,
            arms,
            round,
            inside: [None; 4],
        }
    }

    fn all() -> impl Iterator<Item = Form> {
        let wires = [Wire::RedAlloy, Wire::Insulated(5)];
        let faces = Side::ALL
            .into_iter()
            .flat_map(move |f| wires.map(|w| (f, w)));
        faces.flat_map(|(face, wire)| {
            (0..16).flat_map(move |arms| [0, arms].map(|round| form(face, wire, arms, round)))
        })
    }

    #[test]
    fn a_wire_stays_in_its_block_and_on_its_face() {
        for form in all() {
            for quad in quads(&form, false) {
                let [low, high] = [f32::min, f32::max].map(|pick| -> [f32; 3] {
                    std::array::from_fn(|i| {
                        let corners = quad.corners.map(|corner| corner[i]);
                        corners.into_iter().reduce(pick).unwrap()
                    })
                });
                let block = quad.beyond.map_or([0.0; 3], vector).map(|c| c * 16.0);
                for i in 0..3 {
                    assert!(low[i] >= block[i] && high[i] <= block[i] + 16.0, "{quad:?}");
                }
                // The section mesh takes no pixel outside the texture.
                for pixel in quad.pixels.as_flattened() {
                    assert!((0.0..=16.0).contains(pixel), "{form:?} {quad:?}");
                }
            }
        }
    }

    #[test]
    fn every_side_looks_outwards() {
        for form in all() {
            for quad in quads(&form, false).into_iter().chain(quads(&form, true)) {
                let edge = |n: usize| -> [f32; 3] {
                    std::array::from_fn(|i| quad.corners[n][i] - quad.corners[0][i])
                };
                let normal = cross(edge(1), edge(2));
                assert!(dot(normal, vector(quad.side)) > 0.0, "{quad:?}");
                assert_ne!(quad.side, form.face);
            }
        }
    }

    #[test]
    fn only_one_of_two_fills_an_outer_corner() {
        // Over the edge of a block: on the floor beside it, and on its east side.
        let over = form(Side::Down, Wire::RedAlloy, 15, 15);
        let beyond = quads(&over, false).into_iter().filter_map(|q| q.beyond);
        let over: std::collections::BTreeSet<_> = beyond.collect();
        for to in over {
            let other = form(to.opposite(), Wire::RedAlloy, 15, 15);
            let back = quads(&other, false).into_iter().filter_map(|q| q.beyond);
            assert!(back.into_iter().all(|side| side != Side::Up));
        }
    }

    #[test]
    fn only_the_slit_of_a_covered_wire_glows() {
        let glow = quads(&form(Side::Down, Wire::Insulated(0), 0b0101, 0), true);
        assert_eq!(glow.len(), 3);
        assert!(glow.iter().all(|quad| quad.side == Side::Up));
        // It has no gaps from one end of the block to the other.
        let area = |quad: &Quad| {
            let size = |i: usize| {
                let c = quad.corners.map(|corner| corner[i]);
                c.into_iter().fold(0.0, f32::max) - c.into_iter().fold(16.0, f32::min)
            };
            size(0) * size(2)
        };
        assert_eq!(glow.iter().map(area).sum::<f32>(), 2.0 * 16.0);
        assert!(glow.iter().all(|q| q.corners.iter().all(|c| c[1] == 3.0)));
    }
}
