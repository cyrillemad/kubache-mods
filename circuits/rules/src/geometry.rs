//! Where parts are: a block, and a face of it or its middle.

pub type Pos = [i32; 3];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum Side {
    Down,
    Up,
    North,
    South,
    West,
    East,
}

use Side::{Down, East, North, South, Up, West};

impl Side {
    pub const ALL: [Side; 6] = [Down, Up, North, South, West, East];

    pub fn opposite(self) -> Side {
        Side::ALL[self as usize ^ 1]
    }

    /// The block next to `p` on this side.
    pub fn step(self, p: Pos) -> Pos {
        let [x, y, z] = p;
        match self {
            Down => [x, y - 1, z],
            Up => [x, y + 1, z],
            North => [x, y, z - 1],
            South => [x, y, z + 1],
            West => [x - 1, y, z],
            East => [x + 1, y, z],
        }
    }
}

/// The edges of each face in turn.
const EDGES: [[Side; 4]; 6] = [
    [South, West, North, East],
    [South, East, North, West],
    [Up, East, Down, West],
    [Up, West, Down, East],
    [Up, North, Down, South],
    [Up, South, Down, North],
];

/// The side that edge `r` (0..4) of a part on `face` looks to. `r` and `r + 2` are opposite.
pub fn edge(face: Side, r: u8) -> Side {
    EDGES[face as usize][usize::from(r & 3)]
}

/// The edge of `face` that looks to `side`, if it has one.
pub fn edge_towards(face: Side, side: Side) -> Option<u8> {
    (0..4).find(|r| edge(face, *r) == side)
}

/// The place of a part in its block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Slot {
    Face(Side),
    Center,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Place {
    /// The number the mod gave the dimension.
    pub dim: u16,
    pub pos: Pos,
    pub slot: Slot,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opposite_edges_face_away() {
        for face in Side::ALL {
            for r in 0..4 {
                assert_eq!(edge(face, r).opposite(), edge(face, (r + 2) % 4));
                assert!(edge(face, r) != face && edge(face, r) != face.opposite());
                assert_eq!(edge_towards(face, edge(face, r)), Some(r));
            }
            assert_eq!(edge_towards(face, face), None);
        }
    }

    /// Seen from the front, the edges of every face go round the same way.
    #[test]
    fn edges_turn_the_same_way_on_every_face() {
        for face in Side::ALL {
            let [a, b, out] = [edge(face, 0), edge(face, 1), face].map(|s| s.step([0; 3]));
            let cross = [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ];
            assert_eq!(cross, out, "{face:?}");
        }
    }
}
