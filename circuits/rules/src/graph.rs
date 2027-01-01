//! Which parts there are and which of them touch.

use std::collections::{BTreeSet, HashMap};

use crate::gate::{Gate, Memory};
use crate::geometry::{Place, Pos, Side, Slot, edge, edge_towards};
use crate::net::{Feed, Nets, Slab, SourceId};
use crate::queue::Queue;
use crate::saved::Records;
use crate::wire::{Wire, joins};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Wire(Wire),
    Gate(Gate),
}

impl Part {
    /// The edges something can touch.
    pub(crate) fn edges(self) -> u8 {
        match self {
            Part::Wire(_) => 0xF,
            Part::Gate(gate) => gate.inputs() | gate.outputs(),
        }
    }
}

/// What the graph asks about the world.
pub trait Surroundings {
    /// Whether a wire can go round a corner through this block: it is empty or holds only parts.
    /// `None`: it is not loaded.
    fn is_open(&self, dim: u16, pos: Pos) -> Option<bool>;
}

/// The number of a part in `Circuits::nodes`.
pub(crate) type Id = u32;

#[derive(Debug)]
pub(crate) struct Node {
    pub at: Place,
    pub part: Part,
    /// What a gate keeps; a wire has none.
    pub memory: Option<Box<Memory>>,
    /// The level last told of a wire the world looks at.
    pub watched: Option<u8>,
    /// What each edge touches, with the edge of the other part.
    pub links: [Option<(Id, u8)>; 4],
    /// What the world gives here.
    pub input: Option<SourceId>,
    pub net: Option<u32>,
    pub feed: Feed,
    /// The last walk that came by.
    pub walk: u32,
    /// The record it is saved in.
    pub record: Option<u32>,
}

#[derive(Debug, Default)]
pub struct Circuits {
    pub(crate) nodes: Slab<Node>,
    pub(crate) ids: HashMap<Place, Id>,
    /// The parts of each chunk.
    chunks: HashMap<[i32; 2], BTreeSet<Place>>,
    pub(crate) nets: Nets,
    pub(crate) queue: Queue,
    pub(crate) records: Records,
    /// Gates that have to look at their inputs.
    pub(crate) pokes: Vec<Id>,
    /// Watched wires that may have a new level.
    pub(crate) to_tell: Vec<Id>,
    /// Gates that have switched since the last report.
    pub(crate) lit: BTreeSet<Place>,
    /// Gates whose lights may have changed since they were last taken.
    pub(crate) moved_gates: BTreeSet<Place>,
    /// Parts that touch something else since the last report.
    pub(crate) relinked: BTreeSet<Place>,
}

impl Circuits {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn part(&self, at: Place) -> Option<&Part> {
        self.ids.get(&at).map(|id| &self.nodes.get(*id).part)
    }

    /// The places that touch `at`, in order.
    pub fn links(&self, at: Place) -> Vec<Place> {
        let Some(id) = self.ids.get(&at) else {
            return Vec::new();
        };
        let links = self.nodes.get(*id).links.iter().flatten();
        let mut links: Vec<_> = links.map(|(id, _)| self.nodes.get(*id).at).collect();
        links.sort_unstable();
        links
    }

    /// What each edge of the part at `at` touches.
    pub fn touched(&self, at: Place) -> [Option<Place>; 4] {
        let Some(id) = self.ids.get(&at) else {
            return [None; 4];
        };
        let links = self.nodes.get(*id).links;
        links.map(|link| link.map(|(other, _)| self.nodes.get(other).at))
    }

    /// The parts of this dimension that touch something else than at the last call, in order.
    pub fn take_relinked(&mut self, dim: u16) -> Vec<Place> {
        let (relinked, others) = std::mem::take(&mut self.relinked)
            .into_iter()
            .partition::<BTreeSet<_>, _>(|at| at.dim == dim);
        self.relinked = others;
        let is_there = |at: &Place| self.ids.contains_key(at);
        relinked.into_iter().filter(is_there).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// The parts in a chunk, `[x, z]`.
    pub fn places_in(&self, chunk: [i32; 2]) -> impl Iterator<Item = Place> + '_ {
        self.chunks.get(&chunk).into_iter().flatten().copied()
    }

    /// Where the parts are, in no order.
    pub fn places(&self) -> impl Iterator<Item = Place> + '_ {
        self.ids.keys().copied()
    }

    /// Puts a part at `at` in place of the one there, or takes that one away.
    pub fn set_part(&mut self, at: Place, part: Option<Part>, around: &dyn Surroundings) {
        if self.part(at) == part.as_ref() {
            return;
        }
        if let Some(chunk) = self.chunks.get_mut(&chunk(at)) {
            chunk.remove(&at);
            if chunk.is_empty() {
                self.chunks.remove(&self::chunk(at));
            }
        }
        let old = self.ids.remove(&at).and_then(|id| {
            for r in 0..4 {
                self.unlink(id, r);
            }
            self.forget(id);
            self.nodes.take(id)
        });
        if let Some(part) = part {
            let id = self.add(at, part, old);
            self.relink(id, around);
        }
        for other in bystanders(at) {
            self.recheck(other, around);
        }
    }

    /// Puts a part that touches nothing yet where there is none. `old` was there before it.
    pub(crate) fn add(&mut self, at: Place, part: Part, old: Option<Node>) -> Id {
        let memory = match part {
            Part::Wire(_) => None,
            Part::Gate(gate) => Some(Box::new(self.memory_for(gate, old))),
        };
        let id = self.nodes.put(Node {
            at,
            part,
            memory,
            watched: None,
            links: [None; 4],
            input: None,
            net: None,
            feed: Feed::Pairs(Vec::new()),
            walk: 0,
            record: None,
        });
        self.loosen(id, true);
        self.spoil(id);
        self.ids.insert(at, id);
        self.chunks.entry(chunk(at)).or_default().insert(at);
        id
    }

    /// A gate turned or set to another mode goes on from where it was.
    fn memory_for(&mut self, gate: Gate, old: Option<Node>) -> Memory {
        let mut memory = Memory::default();
        if let Some((Part::Gate(was), old)) = old.and_then(|old| Some((old.part, old.memory?))) {
            (memory.given, memory.seen) = (old.given, old.seen);
            if was.kind == gate.kind {
                (memory.is_lit, memory.was_on, memory.due) = (old.is_lit, old.was_on, old.due);
            }
        }
        let strength = if memory.is_lit { u8::MAX } else { 0 };
        for (r, source) in memory.sources.iter_mut().enumerate() {
            if gate.outputs() >> r & 1 == 1 {
                *source = Some(self.nets.add_source(strength));
            }
        }
        memory
    }

    /// Looks again at what `at` touches: a block beside it has changed.
    pub fn recheck(&mut self, at: Place, around: &dyn Surroundings) {
        if let Some(id) = self.ids.get(&at) {
            self.relink(*id, around);
        }
    }

    fn unlink(&mut self, id: Id, r: u8) {
        if let Some((other, back)) = self.nodes.get_mut(id).links[usize::from(r)].take() {
            self.nodes.get_mut(other).links[usize::from(back)] = None;
            self.link_changed(id, other);
        }
    }

    fn link_changed(&mut self, id: Id, other: Id) {
        for id in [id, other] {
            self.relinked.insert(self.nodes.get(id).at);
            self.spoil(id);
        }
    }

    fn relink(&mut self, id: Id, around: &dyn Surroundings) {
        for r in 0..4 {
            let old = self.nodes.get(id).links[usize::from(r)];
            let new = self.touches(id, r, old, around);
            if new == old {
                continue;
            }
            self.unlink(id, r);
            if let Some((other, back)) = new {
                self.unlink(other, back);
                self.nodes.get_mut(other).links[usize::from(back)] = Some((id, r));
                self.nodes.get_mut(id).links[usize::from(r)] = new;
                self.link_changed(id, other);
            }
        }
    }

    /// What edge `r` of `id` touches: a part on the wall in its block, else the next one on the
    /// same plane, else one round the corner. A part on a wall between two others parts them, so
    /// both of them see the same.
    fn touches(
        &self,
        id: Id,
        r: u8,
        old: Option<(Id, u8)>,
        around: &dyn Surroundings,
    ) -> Option<(Id, u8)> {
        let at = self.nodes.get(id).at;
        let Slot::Face(face) = at.slot else {
            return None;
        };
        let out = edge(face, r);
        let next = out.step(at.pos);
        let place = |pos, side| Place {
            pos,
            slot: Slot::Face(side),
            ..at
        };
        let found = |place: Place, back: Side| {
            let Slot::Face(side) = place.slot else {
                return None;
            };
            let other = *self.ids.get(&place)?;
            Some((other, edge_towards(side, back)?))
        };
        let inside = place(at.pos, out);
        let straight = place(next, face);
        let wall = place(next, out.opposite());
        let beyond = place(face.step(next), out.opposite());
        let is_taken = |place: Place| self.ids.contains_key(&place);
        let link = if is_taken(inside) {
            found(inside, face)
        } else if is_taken(wall) {
            None
        } else if is_taken(straight) {
            found(straight, out.opposite())
        } else if is_taken(place(beyond.pos, face.opposite())) {
            None
        } else {
            let link = found(beyond, face.opposite());
            let is_open = around.is_open(at.dim, next);
            link.filter(|_| is_open.unwrap_or(old == link))
        };
        link.filter(|(other, back)| {
            let (a, other) = (self.nodes.get(id).part, self.nodes.get(*other));
            let b = other.part;
            a.edges() >> r & 1 == 1
                && b.edges() >> back & 1 == 1
                && match (a, b) {
                    (Part::Wire(a), Part::Wire(b)) => joins(a, b),
                    // Only a wire goes round a corner.
                    (Part::Gate(_), Part::Gate(_)) => other.at.pos != beyond.pos,
                    _ => true,
                }
        })
    }
}

/// The places whose links a part at `at` can part or let through.
fn bystanders(at: Place) -> Vec<Place> {
    let Slot::Face(face) = at.slot else {
        return Vec::new();
    };
    let place = |pos, side| Place {
        pos,
        slot: Slot::Face(side),
        ..at
    };
    let sides = (0..4).map(|r| edge(face, r));
    let around = sides.flat_map(|side| {
        [
            place(at.pos, side),
            place(side.step(at.pos), face),
            place(face.step(at.pos), side),
            place(face.step(side.step(at.pos)), face.opposite()),
        ]
    });
    around.collect()
}

fn chunk(at: Place) -> [i32; 2] {
    [at.pos[0] >> 4, at.pos[2] >> 4]
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::test_world::{Dice, Flat, RED, face, floor, wires};

    const ABOVE: Place = Place {
        dim: 0,
        pos: [0, 1, 0],
        slot: Slot::Face(Side::Down),
    };
    /// The east side of the block under `ABOVE`.
    const BESIDE: Place = Place {
        dim: 0,
        pos: [1, 0, 0],
        slot: Slot::Face(Side::West),
    };

    #[test]
    fn a_wire_joins_the_next_one_on_the_floor() {
        let circuits = wires([
            floor(0, 0, 0),
            floor(1, 0, 0),
            floor(2, 0, 0),
            floor(5, 0, 0),
        ]);
        assert_eq!(
            circuits.links(floor(1, 0, 0)),
            [floor(0, 0, 0), floor(2, 0, 0)]
        );
        assert_eq!(circuits.links(floor(5, 0, 0)), []);
    }

    #[test]
    fn each_part_whose_links_changed_is_told_once() {
        let mut circuits = wires([floor(0, 0, 0), floor(2, 0, 0), floor(3, 0, 0)]);
        circuits.take_relinked(0);
        circuits.set_part(floor(1, 0, 0), RED, &Flat::default());
        let changed = [floor(0, 0, 0), floor(1, 0, 0), floor(2, 0, 0)];
        assert_eq!(circuits.take_relinked(1), []);
        assert_eq!(circuits.take_relinked(0), changed);
        assert_eq!(circuits.take_relinked(0), []);
        // One that is gone is not told: nobody can show it any more.
        circuits.set_part(floor(1, 0, 0), None, &Flat::default());
        assert_eq!(circuits.take_relinked(0), [floor(0, 0, 0), floor(2, 0, 0)]);
    }

    #[test]
    fn each_edge_tells_what_it_touches() {
        let circuits = wires([floor(0, 0, 0), floor(1, 0, 0)]);
        let east = usize::from(edge_towards(Side::Down, Side::East).unwrap());
        let mut touched = [None; 4];
        touched[east] = Some(floor(1, 0, 0));
        assert_eq!(circuits.touched(floor(0, 0, 0)), touched);
        assert_eq!(circuits.touched(floor(7, 0, 0)), [None; 4]);
    }

    #[test]
    fn a_wire_goes_up_a_wall_inside_its_block() {
        let (down, west) = (floor(0, 0, 0), face([0; 3], Side::West));
        let circuits = wires([down, west, face([0; 3], Side::Up)]);
        assert_eq!(circuits.links(down), [west]);
        assert_eq!(circuits.links(west), [down, face([0; 3], Side::Up)]);
    }

    #[test]
    fn a_wire_goes_round_an_outer_corner() {
        let circuits = wires([ABOVE, BESIDE]);
        assert_eq!(circuits.links(ABOVE), [BESIDE]);
        assert_eq!(circuits.links(BESIDE), [ABOVE]);
    }

    #[test]
    fn every_corner_of_every_face_is_symmetric() {
        for side in Side::ALL {
            for r in 0..4 {
                let out = edge(side, r);
                let other = face(side.step(out.step([0; 3])), out.opposite());
                let circuits = wires([face([0; 3], side), other]);
                assert_eq!(circuits.links(face([0; 3], side)), [other]);
                assert_eq!(circuits.links(other), [face([0; 3], side)]);
            }
        }
    }

    #[test]
    fn a_block_in_the_way_closes_the_corner() {
        let mut world = Flat::default();
        world.0.insert([1, 1, 0], Some(false));
        let mut circuits = Circuits::new();
        circuits.set_part(ABOVE, RED, &world);
        circuits.set_part(BESIDE, RED, &world);
        assert_eq!(circuits.links(ABOVE), []);
        world.0.clear();
        circuits.recheck(ABOVE, &world);
        assert_eq!(circuits.links(BESIDE), [ABOVE]);
    }

    #[test]
    fn a_wire_part_on_that_edge_closes_the_corner() {
        for side in [Side::Down, Side::West] {
            let mut circuits = wires([ABOVE, BESIDE]);
            let in_the_way = face([1, 1, 0], side);
            let other = Some(Part::Wire(Wire::Insulated(1)));
            circuits.set_part(
                ABOVE,
                Some(Part::Wire(Wire::Insulated(2))),
                &Flat::default(),
            );
            assert_eq!(circuits.links(ABOVE), [BESIDE]);
            circuits.set_part(in_the_way, other, &Flat::default());
            assert!(!circuits.links(ABOVE).contains(&BESIDE), "{side:?}");
            circuits.set_part(in_the_way, None, &Flat::default());
            assert_eq!(circuits.links(ABOVE), [BESIDE]);
        }
    }

    #[test]
    fn an_unloaded_corner_keeps_the_link_it_had() {
        let mut world = Flat::default();
        world.0.insert([1, 1, 0], None);
        let mut circuits = wires([ABOVE, BESIDE]);
        circuits.recheck(ABOVE, &world);
        assert_eq!(circuits.links(ABOVE), [BESIDE]);
        // One that was never seen open is not guessed.
        let mut circuits = Circuits::new();
        circuits.set_part(ABOVE, RED, &world);
        circuits.set_part(BESIDE, RED, &world);
        assert_eq!(circuits.links(ABOVE), []);
    }

    #[test]
    fn removing_a_part_removes_both_ends_of_its_links() {
        let mut circuits = wires([floor(0, 0, 0), floor(1, 0, 0), floor(2, 0, 0)]);
        circuits.set_part(floor(1, 0, 0), None, &Flat::default());
        assert_eq!(circuits.part(floor(1, 0, 0)), None);
        assert_eq!(circuits.links(floor(0, 0, 0)), []);
        assert_eq!(circuits.links(floor(2, 0, 0)), []);
    }

    #[test]
    fn dimensions_do_not_touch() {
        let other = Place {
            dim: 1,
            ..floor(1, 0, 0)
        };
        assert_eq!(wires([floor(0, 0, 0), other]).links(other), []);
    }

    /// Whatever the order of building and breaking, the links are those of the parts that are left.
    #[test]
    fn links_do_not_depend_on_the_order() {
        for seed in 1..=100 {
            let mut dice = Dice(seed * 7919);
            let mut circuits = Circuits::new();
            let mut parts = BTreeMap::new();
            for _ in 0..150 {
                let at = dice.place(3);
                let part = (dice.roll(3) > 0).then(|| dice.wire());
                circuits.set_part(at, part, &Flat::default());
                match part {
                    Some(part) => parts.insert(at, part),
                    None => parts.remove(&at),
                };
            }
            let mut fresh = Circuits::new();
            for (at, part) in &parts {
                fresh.set_part(*at, Some(*part), &Flat::default());
            }
            for at in parts.keys() {
                assert_eq!(circuits.links(*at), fresh.links(*at), "seed {seed}, {at:?}");
            }
        }
    }

    #[test]
    fn a_chunk_knows_its_parts() {
        let mut circuits = Circuits::new();
        let flat = Flat::default();
        let at = |x, z| Place {
            dim: 0,
            pos: [x, 0, z],
            slot: Slot::Face(Side::Down),
        };
        for place in [at(-1, 0), at(0, 15), at(15, 0), at(16, 0)] {
            circuits.set_part(place, RED, &flat);
        }
        let parts = |circuits: &Circuits, chunk| circuits.places_in(chunk).collect::<Vec<_>>();
        assert_eq!(parts(&circuits, [0, 0]), [at(0, 15), at(15, 0)]);
        assert_eq!(parts(&circuits, [-1, 0]), [at(-1, 0)]);
        circuits.set_part(at(-1, 0), None, &flat);
        assert_eq!(parts(&circuits, [-1, 0]), []);
    }
}
