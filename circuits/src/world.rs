//! What ordinary redstone gives to the wires and gates and what they give to it.

use std::collections::{BTreeMap, BTreeSet};

use circuit_rules::geometry::{Place, Pos, Side, Slot, edge, edge_towards};
use circuit_rules::graph::{Circuits, Part};
use circuit_rules::net::{Port, outside};
use circuit_rules::run::Change;
use circuit_rules::wire::Wire;
use mod_api::{
    BlockKey, BlockPos, BlockSignalEvent, BlockState, Direction, HostBlockStates, Identifier,
    LevelRef, NeighbourUpdate, ServerHost, TagKey,
};

use crate::place::{is_wiring, slots};
use crate::state::{self, State};

/// The blocks that an insulated wire is drawn to, and full blocks that look at the signal
/// beside them. Data packs can add to it.
const JOINS: &str = "kubache_circuits:joins_wires";
const DUST: &str = "minecraft:redstone_wire";
/// How often the circuits and the world may answer each other in one tick.
const ROUNDS: u32 = 16;

/// A block beside a wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Beside {
    /// Air, a liquid or our own wiring: it neither gives a signal nor takes one.
    Nothing,
    Dust(u8),
    /// It passes on a strong signal given to it.
    Solid {
        joins: bool,
    },
    Other {
        joins: bool,
    },
}

impl Beside {
    fn joins(self) -> bool {
        match self {
            Beside::Nothing => false,
            Beside::Dust(_) => true,
            Beside::Solid { joins } | Beside::Other { joins } => joins,
        }
    }

    /// Whether it may do something when the signal beside it changes.
    fn listens(self) -> bool {
        match self {
            Beside::Nothing => false,
            Beside::Solid { joins } => joins,
            Beside::Dust(_) | Beside::Other { .. } => true,
        }
    }
}

/// The blocks around a wire. Signals are 0 to 15, and `side` leads from the one who asks to `pos`.
pub trait Around {
    /// `None`: it is not loaded.
    fn block(&self, pos: Pos) -> Option<Beside>;
    fn signal(&self, pos: Pos, side: Side) -> u8;
    fn direct_signal(&self, pos: Pos, side: Side) -> u8;
}

/// The strong signal that our own parts at a place give to the one who asks, 0 to 15. The world
/// does not know it while the circuits read it. `side` is as in `Around`.
pub type Own<'a> = &'a dyn Fn(Pos, Side) -> u8;

/// What the world gives to a wire, 0 to 255. `open`: its edges that touch no other part. `None`:
/// some of it is not loaded, so what it gave last stays.
pub fn read_input(
    around: &dyn Around,
    own: Own,
    pos: Pos,
    face: Side,
    wire: Wire,
    open: u8,
) -> Option<u8> {
    let is_bare = wire == Wire::RedAlloy;
    let edges = (0..4).filter(|r| open >> r & 1 == 1);
    let mut sides: Vec<_> = edges.map(|r| edge(face, r)).collect();
    if is_bare {
        sides.push(face);
    }
    let mut input = 0;
    for side in sides {
        let at = side.step(pos);
        let block = around.block(at)?;
        if !is_bare && !block.joins() {
            continue;
        }
        input = input.max(match block {
            Beside::Nothing => 0,
            // It switches a wire on, but not far.
            Beside::Dust(level) => level.saturating_sub(1),
            Beside::Solid { .. } => passed_on(around, own, at, false)? * 17,
            Beside::Other { .. } => around.signal(at, side) * 17,
        });
    }
    Some(input)
}

/// What the world gives to a gate beyond `side`, where it touches no other part, 0 to 255. `None`:
/// not all of it is loaded.
pub fn read_gate_input(around: &dyn Around, own: Own, pos: Pos, side: Side) -> Option<u8> {
    let at = side.step(pos);
    let level = match around.block(at)? {
        Beside::Nothing => 0,
        Beside::Dust(level) => level,
        // A gate answers later, so dust that it has lit itself cannot keep it on within a tick.
        // Some give one of their own: a target that was hit.
        Beside::Solid { .. } => passed_on(around, own, at, true)?.max(around.signal(at, side)),
        Beside::Other { .. } => around.signal(at, side),
    };
    Some(level * 17)
}

/// The strong signal a solid block gets. A wire must not hear the dust on it: our wires may have
/// lit that, and then the two would keep each other on.
fn passed_on(around: &dyn Around, own: Own, pos: Pos, hears_dust: bool) -> Option<u8> {
    let mut level = 0;
    for side in Side::ALL {
        let at = side.step(pos);
        level = level.max(match around.block(at)? {
            Beside::Nothing => own(at, side),
            Beside::Dust(_) if !hears_dust => 0,
            Beside::Dust(_) | Beside::Solid { .. } | Beside::Other { .. } => {
                around.direct_signal(at, side)
            }
        });
    }
    Some(level)
}

/// A wire as its block answers for it.
#[derive(Clone, Copy, Debug)]
pub struct Lit {
    pub face: Side,
    pub wire: Wire,
    pub signal: u8,
    /// The edges where it meets another part in the same block.
    pub inside: u8,
    /// The edges where it is joined to an ordinary block.
    pub joined: u8,
}

/// What a wire gives to the block beyond `side` of its own, 0 to 15.
pub fn answer_per_face(lit: &Lit, side: Side, direct: bool) -> u8 {
    let level = outside(lit.signal);
    let edge = circuit_rules::geometry::edge_towards(lit.face, side);
    let has = |edges: u8| edge.is_some_and(|r| edges >> r & 1 == 1);
    let is_given = match lit.wire {
        Wire::RedAlloy if side == lit.face => true,
        Wire::RedAlloy => !direct && !has(lit.inside),
        Wire::Insulated(_) => !direct && has(lit.joined),
    };
    if is_given { level } else { 0 }
}

/// What a gate that gives a signal to the edges `outputs` gives to the block beyond `side`, 0 to
/// 15, strong and weak alike.
pub fn answer_of_gate(face: Side, outputs: u8, side: Side) -> u8 {
    match edge_towards(face, side) {
        Some(r) if outputs >> r & 1 == 1 => 15,
        _ => 0,
    }
}

/// The edges where a gate gives its signal to a block. A part that it touches takes the signal
/// instead, and the block behind that hears nothing of the gate.
fn outputs_to_world(graph: &Circuits, at: Place) -> u8 {
    graph.outputs(at) & open_edges(graph, at)
}

/// The strong signal that the parts at `pos` give to the one who asks. A wire must not hear
/// another one: they would keep each other on.
fn own_strong(graph: &Circuits, dim: u16, hears_wires: bool, pos: Pos, side: Side) -> u8 {
    let out = side.opposite();
    let given = Side::ALL.into_iter().map(|face| {
        let slot = Slot::Face(face);
        let at = Place { dim, pos, slot };
        match graph.part(at) {
            Some(Part::Gate(_)) => answer_of_gate(face, outputs_to_world(graph, at), out),
            Some(Part::Wire(Wire::RedAlloy)) if hears_wires && face == out => {
                outside(graph.signal(at))
            }
            _ => 0,
        }
    });
    given.max().unwrap_or(0)
}

/// What the wiring at `pos` gives beyond `side`. 0 while the circuits read the world: a wire does
/// not hear itself.
pub fn answer(dimension: &str, pos: Pos, side: Side, direct: bool) -> u8 {
    let level = state::with(|state| {
        let dim = state.dimensions.number(dimension);
        let faces = Side::ALL.into_iter().filter_map(|face| {
            let at = Place {
                dim,
                pos,
                slot: Slot::Face(face),
            };
            let wire = match *state.graph(at.dim).part(at)? {
                Part::Wire(wire) => wire,
                Part::Gate(_) => {
                    let outputs = outputs_to_world(state.graph(at.dim), at);
                    return Some(answer_of_gate(face, outputs, side));
                }
            };
            let touched = state.graph(at.dim).touched(at);
            let inside = (0..4).filter(|r| touched[*r].is_some_and(|other| other.pos == pos));
            let lit = Lit {
                face,
                wire,
                signal: state.graph(at.dim).signal(at),
                inside: inside.map(|r| 1 << r).sum(),
                joined: state.joined.get(&at).copied().unwrap_or(0),
            };
            Some(answer_per_face(&lit, side, direct))
        });
        faces.max()
    });
    level.flatten().unwrap_or(0)
}

pub fn block_signal(event: &mut BlockSignalEvent) {
    let BlockPos { x, y, z } = event.pos;
    let side = Side::ALL.into_iter().find(|s| direction(*s) == event.face);
    if let Some(side) = side {
        let dimension = event.dimension.key().id();
        event.signal = i32::from(answer(dimension, [x, y, z], side, event.direct));
    }
}

pub fn direction(side: Side) -> Direction {
    match side {
        Side::Down => Direction::Down,
        Side::Up => Direction::Up,
        Side::North => Direction::North,
        Side::South => Direction::South,
        Side::West => Direction::West,
        Side::East => Direction::East,
    }
}

/// The world as a tick of the circuits needs it.
pub trait World {
    /// The blocks of this dimension. `None`: it is not open.
    fn around(&self, dimension: &str) -> Option<Box<dyn Around + '_>>;
    /// The signal beside these blocks is another one now.
    fn tell(&mut self, dimension: &str, blocks: &BTreeSet<Pos>, source: Pos);
}

/// The tick of the circuits in one dimension, in the tick of its level: the game tells the signals
/// of no other. What the world still has to say after the last round waits for the next tick.
pub fn tick(world: &mut dyn World, dimension: &str) {
    let Some(Some((dim, now))) = state::with(|state| {
        let dim = state.dimensions.number(dimension);
        state
            .now
            .filter(|_| state.ran.insert(dim))
            .map(|now| (dim, now))
    }) else {
        return;
    };
    listen(world, dim, dimension);
    let changes = state::with(|state| state.graph(dim).run(now));
    let mut changes = changes.unwrap_or_default();
    for _ in 0..ROUNDS {
        tell(world, dim, dimension, &changes);
        if !listen(world, dim, dimension) {
            return;
        }
        let next = state::with(|state| state.graph(dim).settle(now));
        changes = next.unwrap_or_default();
    }
    tell(world, dim, dimension, &changes);
    state::with(|state| {
        let is_late = state.heard.iter().any(|(d, _)| *d == dim);
        state.late += u64::from(is_late);
    });
}

/// Tells the signals of the wires and gates that came with their chunk: what is beside them may have been
/// saved before the last change.
pub fn greet(world: &mut dyn World, dimension: &str) {
    let arrived = state::with(|state| {
        let dim = state.dimensions.number(dimension);
        let mut told = Vec::new();
        for pos in state::take_in(&mut state.arrived, dim) {
            let places = slots().map(|slot| Place { dim, pos, slot });
            let graph = state.graph(dim);
            told.extend(places.filter_map(|at| match graph.part(at)? {
                Part::Gate(_) => Some(Change::Gate(at)),
                Part::Wire(_) if graph.is_watched(at) => {
                    Some(Change::Cell(at, outside(graph.signal(at))))
                }
                Part::Wire(_) => None,
            }));
        }
        (dim, told)
    });
    if let Some((dim, told)) = arrived {
        tell(world, dim, dimension, &told);
    }
}

/// Goes on with the circuits of the dimensions that the game did not tick: nobody is there. What
/// the world gives them stays as it was. A level takes no news until it ticks, see `greet`.
pub fn tick_idle() {
    state::with(|state| {
        let now = state.now.take()?;
        let ran = std::mem::take(&mut state.ran);
        let mut news = Vec::new();
        for (dim, graph) in state.graphs().filter(|(dim, _)| !ran.contains(dim)) {
            news.extend(graph.run(now).into_iter().map(|change| {
                let (Change::Cell(at, _) | Change::Gate(at)) = change;
                (dim, at.pos)
            }));
        }
        state.arrived.extend(news);
        Some(())
    });
}

/// Reads the world beside the wires and gates that heard something; whether there were any.
fn listen(world: &dyn World, dim: u16, dimension: &str) -> bool {
    let heard = state::with(|state| {
        let heard = state::take_in(&mut state.heard, dim);
        if let Some(around) = world.around(dimension) {
            for pos in &heard {
                listen_at(state, &*around, dim, *pos);
            }
        }
        !heard.is_empty()
    });
    heard.unwrap_or(false)
}

fn listen_at(state: &mut State, around: &dyn Around, dim: u16, pos: Pos) {
    for slot in slots() {
        let at = Place { dim, pos, slot };
        let (Some(part), Slot::Face(face)) = (state.graph(dim).part(at).copied(), slot) else {
            continue;
        };
        let open = open_edges(state.graph(at.dim), at);
        let graph = state.graph(dim);
        let hears_wires = matches!(part, Part::Gate(_));
        let own: Own = &|pos, side| own_strong(graph, dim, hears_wires, pos, side);
        let inputs = match part {
            Part::Wire(wire) => vec![(None, read_input(around, own, pos, face, wire, open))],
            Part::Gate(gate) => {
                let read = (0..4).map(|r| {
                    // What was there before another part came must not stay.
                    let is_open = (open & gate.inputs()) >> r & 1 == 1;
                    let side = edge(face, r);
                    let input = match is_open {
                        true => read_gate_input(around, own, pos, side),
                        false => Some(0),
                    };
                    (Some(r), input)
                });
                read.collect()
            }
        };
        for (edge, input) in inputs {
            if let Some(input) = input {
                graph.set_input(Port { at, edge }, input);
            }
        }
    }
}

/// The edges where a part touches no other.
fn open_edges(graph: &Circuits, at: Place) -> u8 {
    let touched = graph.touched(at);
    (0..4)
        .filter(|r| touched[*r].is_none())
        .map(|r| 1 << r)
        .sum()
}

fn tell(world: &mut dyn World, dim: u16, dimension: &str, changes: &[Change]) {
    // Each block of ours that changed, and the blocks that it gives a strong signal to.
    let mut told: BTreeMap<Pos, BTreeSet<Pos>> = BTreeMap::new();
    state::with(|state| {
        for change in changes {
            let (Change::Cell(at, _) | Change::Gate(at)) = *change;
            let Slot::Face(face) = at.slot else {
                continue;
            };
            let strong: Vec<Pos> = match state.graph(dim).part(at) {
                Some(Part::Wire(Wire::RedAlloy)) => vec![face.step(at.pos)],
                Some(Part::Gate(_)) => {
                    let joined = state.joined.get(&at).copied().unwrap_or(0);
                    let open = (0..4).filter(|r| joined >> r & 1 == 1);
                    open.map(|r| edge(face, r).step(at.pos)).collect()
                }
                _ => vec![],
            };
            for block in &strong {
                wake_beside(state, dim, *block);
            }
            // A gate whose outputs all go to wires and gates is nobody's business.
            if strong.is_empty() && matches!(change, Change::Gate(_)) {
                continue;
            }
            let around = told.entry(at.pos).or_default();
            around.insert(at.pos);
            around.extend(strong);
        }
    });
    for (pos, around) in told {
        world.tell(dimension, &around, pos);
    }
}

/// Notes that the parts beside the block at `pos` may get another signal through it: the game
/// does not tell them of ours.
fn wake_beside(state: &mut State, dim: u16, pos: Pos) {
    let beside: Vec<_> = wirings_beside(state.graph(dim), dim, pos).collect();
    state.heard.extend(beside.into_iter().map(|pos| (dim, pos)));
}

/// The blocks with parts beside the one at `pos`.
pub fn wirings_beside(graph: &Circuits, dim: u16, pos: Pos) -> impl Iterator<Item = Pos> {
    let beside = Side::ALL.into_iter().map(move |side| side.step(pos));
    beside.filter(move |pos| {
        let mut places = slots().map(|slot| Place {
            dim,
            pos: *pos,
            slot,
        });
        places.any(|at| graph.part(at).is_some())
    })
}

/// Finds out what the part at `at` is joined to and whether the world looks at it. Returns
/// whether it has other joints than before.
pub fn join(state: &mut State, around: &dyn Around, at: Place) -> bool {
    let (Some(part), Slot::Face(face)) = (state.graph(at.dim).part(at).copied(), at.slot) else {
        return state.joined.remove(&at).is_some();
    };
    let old = state.joined.get(&at).copied();
    let open = open_edges(state.graph(at.dim), at);
    let wire = match part {
        Part::Wire(wire) => wire,
        // The edges where the world may hear it.
        Part::Gate(gate) => {
            let edges = (0..4).filter(|r| (open & gate.outputs()) >> r & 1 == 1);
            let heard = edges.filter(|r| match around.block(edge(face, *r).step(at.pos)) {
                Some(beside) => beside != Beside::Nothing,
                None => old.is_none_or(|old| old >> r & 1 == 1),
            });
            let joined = heard.map(|r| 1 << r).sum();
            return state.joined.insert(at, joined) != Some(joined);
        }
    };
    let old = old.unwrap_or(0);
    let mut joined = 0;
    for r in (0..4).filter(|r| open >> r & 1 == 1) {
        let is_joined = around.block(edge(face, r).step(at.pos)).map(Beside::joins);
        // Not loaded: as it was.
        joined |= if is_joined.unwrap_or(old >> r & 1 == 1) {
            1 << r
        } else {
            0
        };
    }
    // One that is not loaded may listen.
    let listens = |pos| around.block(pos).is_none_or(Beside::listens);
    let is_watched = match wire {
        Wire::Insulated(_) => joined != 0,
        Wire::RedAlloy => {
            let under = face.step(at.pos);
            // A gate hears it through the block.
            let has_gate = Side::ALL.into_iter().any(|side| {
                let pos = side.step(under);
                let graph = state.graph(at.dim);
                slots().any(|slot| {
                    let part = graph.part(Place { pos, slot, ..at });
                    matches!(part, Some(Part::Gate(_)))
                })
            });
            let beside = |from: Pos, but: Side| {
                let sides = Side::ALL.into_iter().filter(move |side| *side != but);
                sides.map(move |side| side.step(from))
            };
            has_gate
                || listens(under)
                || beside(at.pos, face).any(listens)
                || beside(under, face.opposite()).any(listens)
        }
    };
    state.graph(at.dim).watch(at, is_watched);
    state.joined.insert(at, joined);
    joined != old
}

/// One open level of the game.
pub struct Level<'a> {
    pub host: &'a dyn ServerHost,
    pub level: LevelRef,
    pub joins: Option<TagKey<BlockKey>>,
}

/// The tag of the blocks that wires join. `None` while the tags are not loaded.
pub fn joins(host: &dyn ServerHost) -> Option<TagKey<BlockKey>> {
    let id = Identifier::parse(JOINS).ok()?;
    Some(host.tags().key(&id)?.typed())
}

impl Level<'_> {
    fn look(&self, state: BlockState) -> Beside {
        let states = self.host.block_states();
        if is_wiring(state) || states.is_air(state) == Some(true) {
            return Beside::Nothing;
        }
        let block = state.block();
        let id = self.host.block_state_string(state).unwrap_or_default();
        let (name, properties) = id.split_once('[').unwrap_or((&id, ""));
        if name == DUST {
            let mut properties = properties.trim_end_matches(']').split(',');
            let level = properties.find_map(|p| p.strip_prefix("power=")?.parse().ok());
            return Beside::Dust(level.unwrap_or(0));
        }
        if name == "minecraft:water" || name == "minecraft:lava" {
            return Beside::Nothing;
        }
        let joins = self
            .joins
            .and_then(|tag| self.host.tags().block_in_tag(block, tag));
        let joins = joins == Some(true);
        if states.is_redstone_conductor(state) == Some(true) {
            Beside::Solid { joins }
        } else {
            Beside::Other { joins }
        }
    }
}

impl Around for Level<'_> {
    fn block(&self, pos: Pos) -> Option<Beside> {
        if let Some(state) = self.level.block_state(self.host, pos) {
            return Some(self.look(state));
        }
        let is_inside = self.level.in_world_bounds(self.host, pos);
        state::or_beyond(None, is_inside, Beside::Nothing)
    }

    fn signal(&self, pos: Pos, side: Side) -> u8 {
        let level = self.level.signal(self.host, pos, direction(side));
        level.unwrap_or(0).clamp(0, 15) as u8
    }

    fn direct_signal(&self, pos: Pos, side: Side) -> u8 {
        let level = self.level.direct_signal(self.host, pos, direction(side));
        level.unwrap_or(0).clamp(0, 15) as u8
    }
}

/// The server as a tick of the circuits needs it.
pub struct Server<'a>(pub &'a mut dyn ServerHost);

impl World for Server<'_> {
    fn around(&self, dimension: &str) -> Option<Box<dyn Around + '_>> {
        let host: &dyn ServerHost = &*self.0;
        let level = host.level(dimension)?;
        let joins = joins(host);
        Some(Box::new(Level { host, level, joins }))
    }

    fn tell(&mut self, dimension: &str, blocks: &BTreeSet<Pos>, source: Pos) {
        let host = &mut *self.0;
        let Some(level) = host.level(dimension) else {
            return;
        };
        // One that is not loaded tells its neighbours when it loads.
        let Some(state) = level.block_state(host, source).filter(|s| is_wiring(*s)) else {
            return;
        };
        for pos in blocks {
            notify(host, level, *pos, state);
        }
    }
}

pub fn notify(host: &mut dyn ServerHost, level: LevelRef, pos: Pos, source: BlockState) {
    if let Err(e) = level.update_neighbors(host, pos, source, NeighbourUpdate::Neighbours) {
        log::error!("Kubache Circuits: the blocks beside {pos:?} heard nothing: {e:?}");
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;

    use circuit_rules::gate::{Gate, Kind};

    use super::*;

    const ALL: u8 = 0xF;
    const FLOOR: Side = Side::Down;
    const WIRE: Pos = [0; 3];
    const UNDER: Pos = [0, -1, 0];
    const EAST: Pos = [1, 0, 0];
    const WHITE: Wire = Wire::Insulated(0);

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Block {
        Stone,
        Lamp,
        Dust(u8),
        /// Its level, and the side that it hangs on.
        Lever(u8, Side),
        Wiring,
        /// A solid block that gives a signal itself, as a target that was hit.
        Target(u8),
    }

    #[derive(Clone, Default)]
    struct Fake(HashMap<Pos, Block>);

    fn fake(blocks: &[(Pos, Block)]) -> Fake {
        Fake(blocks.iter().copied().collect())
    }

    impl Around for Fake {
        fn block(&self, pos: Pos) -> Option<Beside> {
            Some(match self.0.get(&pos) {
                None | Some(Block::Wiring) => Beside::Nothing,
                Some(Block::Stone | Block::Target(_)) => Beside::Solid { joins: false },
                Some(Block::Lamp) => Beside::Solid { joins: true },
                Some(Block::Dust(level)) => Beside::Dust(*level),
                Some(Block::Lever(..)) => Beside::Other { joins: true },
            })
        }

        fn signal(&self, pos: Pos, _: Side) -> u8 {
            match self.0.get(&pos) {
                Some(Block::Dust(level) | Block::Lever(level, _) | Block::Target(level)) => *level,
                _ => 0,
            }
        }

        fn direct_signal(&self, pos: Pos, side: Side) -> u8 {
            match self.0.get(&pos) {
                Some(Block::Dust(level)) => *level,
                Some(Block::Lever(level, on)) if *on == side.opposite() => *level,
                // The test fails loudly if our own wires are asked.
                Some(Block::Wiring) => 15,
                _ => 0,
            }
        }
    }

    fn red(blocks: &[(Pos, Block)]) -> Option<u8> {
        read_input(&fake(blocks), &|_, _| 0, WIRE, FLOOR, Wire::RedAlloy, ALL)
    }

    fn white(blocks: &[(Pos, Block)]) -> Option<u8> {
        read_input(&fake(blocks), &|_, _| 0, WIRE, FLOOR, WHITE, ALL)
    }

    #[test]
    fn a_lever_gives_full_strength() {
        let lever = [(EAST, Block::Lever(15, Side::Down))];
        assert_eq!(red(&lever), Some(255));
        assert_eq!(white(&lever), Some(255));
        assert_eq!(red(&[(EAST, Block::Lever(7, Side::Down))]), Some(119));
        // Not from above, and not where another wire goes on.
        assert_eq!(red(&[([0, 1, 0], Block::Lever(15, Side::Up))]), Some(0));
        let east = circuit_rules::geometry::edge_towards(FLOOR, Side::East).unwrap();
        let open = ALL & !(1 << east);
        let closed = read_input(&fake(&lever), &|_, _| 0, WIRE, FLOOR, Wire::RedAlloy, open);
        assert_eq!(closed, Some(0));
    }

    #[test]
    fn dust_gives_its_level_less_one() {
        assert_eq!(red(&[(EAST, Block::Dust(15))]), Some(14));
        assert_eq!(white(&[(EAST, Block::Dust(15))]), Some(14));
        assert_eq!(red(&[(EAST, Block::Dust(1))]), Some(0));
        assert_eq!(red(&[(EAST, Block::Dust(0))]), Some(0));
    }

    #[test]
    fn a_solid_block_is_read_without_dust_and_our_wires() {
        let blocks = [
            (EAST, Block::Stone),
            ([1, 1, 0], Block::Dust(15)),
            ([2, 0, 0], Block::Wiring),
            ([1, 0, 1], Block::Lever(7, Side::North)),
        ];
        assert_eq!(red(&blocks), Some(119));
    }

    #[test]
    fn insulated_wire_ignores_what_it_is_not_joined_to() {
        let lever = ([2, 0, 0], Block::Lever(15, Side::West));
        assert_eq!(red(&[(EAST, Block::Stone), lever]), Some(255));
        assert_eq!(white(&[(EAST, Block::Stone), lever]), Some(0));
        assert_eq!(white(&[(EAST, Block::Lamp), lever]), Some(255));
        let below = [
            (UNDER, Block::Stone),
            ([0, -2, 0], Block::Lever(15, Side::Up)),
        ];
        assert_eq!(white(&below), Some(0));
    }

    #[test]
    fn red_alloy_reads_the_block_under_it() {
        assert_eq!(red(&[(UNDER, Block::Lever(15, Side::Up))]), Some(255));
        let below = [
            (UNDER, Block::Stone),
            ([0, -2, 0], Block::Lever(9, Side::Up)),
        ];
        assert_eq!(red(&below), Some(153));
    }

    #[test]
    fn answer_per_face_follows_the_wire() {
        let east = circuit_rules::geometry::edge_towards(FLOOR, Side::East).unwrap();
        let lit = |wire, joined, inside| Lit {
            face: FLOOR,
            wire,
            signal: 255,
            inside,
            joined,
        };
        let given = |lit: Lit, direct| Side::ALL.map(|side| answer_per_face(&lit, side, direct));
        let bare = lit(Wire::RedAlloy, 0, 0);
        assert_eq!(given(bare, false), [15; 6]);
        assert_eq!(given(bare, true), [15, 0, 0, 0, 0, 0]);
        // Another wire goes up the east wall: that one speaks for this side.
        let inside = lit(Wire::RedAlloy, 0, 1 << east);
        assert_eq!(given(inside, false), [15, 15, 15, 15, 15, 0]);
        let covered = lit(WHITE, 1 << east, 0);
        assert_eq!(given(covered, false), [0, 0, 0, 0, 0, 15]);
        assert_eq!(given(covered, true), [0; 6]);
        let faint = Lit { signal: 1, ..bare };
        assert_eq!(given(faint, false), [1; 6]);
    }

    /// Blocks that answer to the wires: dust that lies about and takes its level from the
    /// strongest signal around it, as the game does.
    struct Redstone {
        blocks: Rc<RefCell<Fake>>,
        told: u32,
    }

    impl Redstone {
        fn level_for(&self, pos: Pos) -> u8 {
            let blocks = self.blocks.borrow();
            let given = |at: Pos, side: Side, direct: bool| match blocks.0.get(&at) {
                Some(Block::Wiring) => answer("test", at, side.opposite(), direct),
                // Dust hears no dust but by its own rule.
                Some(Block::Dust(_)) | None => 0,
                Some(_) if direct => blocks.direct_signal(at, side),
                Some(_) => blocks.signal(at, side),
            };
            let around = |pos: Pos, direct| {
                let sides = Side::ALL.into_iter();
                sides.map(move |side| (side.step(pos), side, direct))
            };
            let mut level = 0;
            for (at, side, _) in around(pos, false) {
                level = level.max(given(at, side, false));
                if blocks.0.get(&at) == Some(&Block::Stone) {
                    let strong = around(at, true).map(|(at, side, _)| given(at, side, true));
                    level = level.max(strong.max().unwrap_or(0));
                }
                if let Some(Block::Dust(other)) = blocks.0.get(&at) {
                    level = level.max(other.saturating_sub(1));
                }
            }
            level
        }

        fn settle(&mut self) {
            loop {
                let dust: Vec<_> = {
                    let blocks = self.blocks.borrow();
                    let dust = blocks.0.iter();
                    let dust = dust.filter(|(_, b)| matches!(b, Block::Dust(_)));
                    dust.map(|(p, _)| *p).collect()
                };
                let mut is_still = true;
                for pos in dust {
                    let level = Block::Dust(self.level_for(pos));
                    let old = self.blocks.borrow_mut().0.insert(pos, level);
                    is_still &= old == Some(level);
                }
                if is_still {
                    break;
                }
            }
            state::with(|state| state.heard.insert((0, WIRE)));
        }
    }

    impl World for Redstone {
        fn around(&self, _: &str) -> Option<Box<dyn Around + '_>> {
            Some(Box::new(self.blocks.borrow().clone()))
        }

        fn tell(&mut self, _: &str, _: &BTreeSet<Pos>, _: Pos) {
            self.told += 1;
            self.settle();
        }
    }

    struct Open;
    impl circuit_rules::graph::Surroundings for Open {
        fn is_open(&self, _: u16, _: Pos) -> Option<bool> {
            Some(true)
        }
    }

    fn clock(now: u64) {
        state::with(|state| {
            state.now = Some(now);
            state.ran.clear();
        });
    }

    fn signal() -> u8 {
        let at = Place {
            dim: 0,
            pos: WIRE,
            slot: Slot::Face(FLOOR),
        };
        state::with(|state| state.graph(0).signal(at)).unwrap()
    }

    #[test]
    fn a_loop_through_dust_dies_out() {
        state::open();
        let lever = [-1, 0, 0];
        let blocks = fake(&[
            (WIRE, Block::Wiring),
            (UNDER, Block::Stone),
            (lever, Block::Lever(15, Side::Down)),
            // One beside the wire, one on the other side of the stone under it, and a stone
            // that the dust lights.
            (EAST, Block::Dust(0)),
            ([0, -1, 1], Block::Dust(0)),
            ([0, 0, 1], Block::Stone),
            ([0, 1, 1], Block::Dust(0)),
        ]);
        let blocks = Rc::new(RefCell::new(blocks));
        let mut world = Redstone {
            blocks: blocks.clone(),
            told: 0,
        };
        state::with(|state| {
            let dim = state.dimensions.number("test");
            let at = Place {
                dim,
                pos: WIRE,
                slot: Slot::Face(FLOOR),
            };
            let part = Some(Part::Wire(Wire::RedAlloy));
            state.graph(0).set_part(at, part, &Open);
            assert!(join(state, &*blocks.borrow(), at));
            state.heard.insert((dim, WIRE));
        });
        clock(1);
        tick(&mut world, "test");
        assert_eq!(signal(), 255);
        assert_eq!(blocks.borrow().0[&EAST], Block::Dust(15));
        blocks
            .borrow_mut()
            .0
            .insert(lever, Block::Lever(0, Side::Down));
        world.settle();
        world.told = 0;
        clock(2);
        tick(&mut world, "test");
        assert_eq!(signal(), 0);
        assert!(world.told <= ROUNDS);
        assert_eq!(state::with(|state| state.late), Some(0));
        assert_eq!(blocks.borrow().0[&EAST], Block::Dust(0));
        state::close();
    }

    #[test]
    fn only_wires_beside_something_are_watched() {
        state::open();
        let at = Place {
            dim: 0,
            pos: WIRE,
            slot: Slot::Face(FLOOR),
        };
        let east = circuit_rules::geometry::edge_towards(FLOOR, Side::East).unwrap();
        let changes = |blocks: &[(Pos, Block)], wire| {
            state::with(|state| {
                state.graph(0).set_part(at, Some(Part::Wire(wire)), &Open);
                let mut blocks = fake(blocks);
                blocks.0.insert(UNDER, Block::Stone);
                join(state, &blocks, at);
                state.graph(0).set_input(Port { at, edge: None }, 255);
                let changes = state.graph(0).run(1).len();
                let joined = state.joined[&at];
                state.graph(0).set_part(at, None, &Open);
                join(state, &blocks, at);
                assert!(state.joined.is_empty());
                (changes, joined)
            })
            .unwrap()
        };
        assert_eq!(changes(&[], Wire::RedAlloy), (0, 0));
        assert_eq!(changes(&[(EAST, Block::Stone)], Wire::RedAlloy), (0, 0));
        assert_eq!(
            changes(&[(EAST, Block::Lamp)], Wire::RedAlloy),
            (1, 1 << east)
        );
        // Beside the block under it, which it gives a strong signal to.
        assert_eq!(
            changes(&[([1, -1, 0], Block::Lamp)], Wire::RedAlloy),
            (1, 0)
        );
        assert_eq!(changes(&[([1, -1, 0], Block::Lamp)], WHITE), (0, 0));
        assert_eq!(changes(&[(EAST, Block::Lamp)], WHITE), (1, 1 << east));
        state::close();
    }

    /// A world that only counts what it is told.
    struct Deaf(Vec<(String, Pos)>);

    impl World for Deaf {
        fn around(&self, _: &str) -> Option<Box<dyn Around + '_>> {
            panic!("nobody may ask about a level that does not tick");
        }

        fn tell(&mut self, dimension: &str, _: &BTreeSet<Pos>, source: Pos) {
            self.0.push((dimension.to_owned(), source));
        }
    }

    #[test]
    fn a_dimension_without_players_goes_on() {
        state::open();
        state::with(|state| {
            for name in ["busy", "idle"] {
                let dim = state.dimensions.number(name);
                let at = Place {
                    dim,
                    pos: WIRE,
                    slot: Slot::Face(FLOOR),
                };
                state
                    .graph(dim)
                    .set_part(at, Some(Part::Wire(Wire::RedAlloy)), &Open);
                state.graph(dim).watch(at, true);
                state.graph(dim).set_input(Port { at, edge: None }, 255);
            }
        });
        clock(5);
        let mut world = Deaf(Vec::new());
        state::with(|state| state.ran.insert(0));
        tick_idle();
        // The world stands still.
        tick_idle();
        tick(&mut world, "busy");
        // Its level takes no news before it ticks.
        assert!(world.0.is_empty());
        greet(&mut world, "idle");
        assert_eq!(world.0, [("idle".to_owned(), WIRE)]);
        state::close();
    }

    /// A level whose lowest block is at y = -1.
    struct Low(Fake);
    impl Around for Low {
        fn block(&self, pos: Pos) -> Option<Beside> {
            let is_inside = pos[1] >= -1;
            let found = is_inside.then(|| self.0.block(pos)).flatten();
            state::or_beyond(found, Some(is_inside), Beside::Nothing)
        }

        fn signal(&self, pos: Pos, side: Side) -> u8 {
            self.0.signal(pos, side)
        }

        fn direct_signal(&self, pos: Pos, side: Side) -> u8 {
            self.0.direct_signal(pos, side)
        }
    }

    #[test]
    fn a_wire_on_the_lowest_layer_hears_a_lever() {
        let blocks = fake(&[(UNDER, Block::Stone), (EAST, Block::Lever(15, Side::Down))]);
        assert_eq!(
            read_input(&Low(blocks), &|_, _| 0, WIRE, FLOOR, Wire::RedAlloy, ALL),
            Some(255)
        );
    }

    #[test]
    fn a_lamp_that_loads_beside_a_loaded_wire_is_told() {
        state::open();
        let at = Place {
            dim: 0,
            pos: [15, 0, 0],
            slot: Slot::Face(FLOOR),
        };
        state::with(|state| {
            state.dimensions.number("busy");
            state
                .graph(0)
                .set_part(at, Some(Part::Wire(Wire::RedAlloy)), &Open);
            state.graph(0).watch(at, true);
            state.graph(0).run(1);
            // The chunk with the lamp comes.
            crate::place::arrive(state, 0, [1, 0], &[]);
            assert!(state.heard.contains(&(0, at.pos)));
        });
        let mut world = Deaf(Vec::new());
        greet(&mut world, "busy");
        assert_eq!(world.0.len(), 1);
        state::close();
    }

    /// Blocks that stay as they are.
    struct Still(Fake, Vec<BTreeSet<Pos>>);

    impl World for Still {
        fn around(&self, _: &str) -> Option<Box<dyn Around + '_>> {
            Some(Box::new(self.0.clone()))
        }

        fn tell(&mut self, _: &str, blocks: &BTreeSet<Pos>, _: Pos) {
            self.1.push(blocks.clone());
        }
    }

    fn floor(pos: Pos) -> Place {
        Place {
            dim: 0,
            pos,
            slot: Slot::Face(FLOOR),
        }
    }

    /// Puts parts on the floor among these blocks; a gate has its front at the side.
    fn circuit(blocks: &[(Pos, Block)], parts: &[(Pos, Part)]) -> Still {
        state::open();
        let mut blocks = fake(blocks);
        blocks
            .0
            .extend(parts.iter().map(|(p, _)| (*p, Block::Wiring)));
        state::with(|state| {
            state.dimensions.number("test");
            for (pos, part) in parts {
                state.graph(0).set_part(floor(*pos), Some(*part), &Open);
            }
            for (pos, _) in parts {
                join(state, &blocks, floor(*pos));
                state.heard.insert((0, *pos));
            }
        });
        Still(blocks, Vec::new())
    }

    fn gate(kind: Kind, front: Side) -> Part {
        let turn = circuit_rules::geometry::edge_towards(FLOOR, front).unwrap();
        Part::Gate(Gate {
            kind,
            turn,
            mode: 0,
        })
    }

    fn run(world: &mut Still, ticks: std::ops::Range<u64>) {
        for now in ticks {
            clock(now);
            tick(world, "test");
        }
    }

    fn is_lit(pos: Pos) -> bool {
        state::with(|state| state.graph(0).is_lit(floor(pos))).unwrap()
    }

    #[test]
    fn a_gate_reads_what_is_behind_its_edge() {
        let read = |blocks: &[(Pos, Block)], own: Own| {
            read_gate_input(&fake(blocks), own, WIRE, Side::East)
        };
        let dark: Own = &|_, _| 0;
        assert_eq!(read(&[], dark), Some(0));
        assert_eq!(read(&[(EAST, Block::Wiring)], dark), Some(0));
        assert_eq!(read(&[(EAST, Block::Dust(1))], dark), Some(17));
        assert_eq!(read(&[(EAST, Block::Lever(7, FLOOR))], dark), Some(119));
        let stone = (EAST, Block::Stone);
        assert_eq!(read(&[stone], dark), Some(0));
        assert_eq!(read(&[stone, ([1, 1, 0], Block::Dust(3))], dark), Some(51));
        let lever = ([2, 0, 0], Block::Lever(15, Side::West));
        assert_eq!(read(&[stone, lever], dark), Some(255));
        // Ours are asked of the circuits, never of the world.
        let wiring = ([2, 0, 0], Block::Wiring);
        let own: Own = &|pos, side| {
            if (pos, side) == ([2, 0, 0], Side::East) {
                15
            } else {
                0
            }
        };
        assert_eq!(read(&[stone, wiring], dark), Some(0));
        assert_eq!(read(&[stone, wiring], own), Some(255));
        let nowhere = read_gate_input(&Low(fake(&[])), dark, WIRE, FLOOR);
        assert_eq!(nowhere, Some(0));
    }

    #[test]
    fn a_gate_gives_only_through_its_outputs() {
        let front = edge(FLOOR, 0);
        for side in Side::ALL {
            let given = answer_of_gate(FLOOR, 0b0001, side);
            assert_eq!(given, if side == front { 15 } else { 0 }, "{side:?}");
        }
        assert_eq!(answer_of_gate(FLOOR, 0, front), 0);
    }

    #[test]
    fn gates_and_wires_hear_a_gate_through_stone() {
        let lever = ([-1, 0, 0], Block::Lever(15, FLOOR));
        let blocks = [lever, ([1, 0, 0], Block::Stone), ([3, 0, 0], Block::Stone)];
        let buffer = gate(Kind::Buffer, Side::East);
        let red = Part::Wire(Wire::RedAlloy);
        let parts = [([0; 3], buffer), ([2, 0, 0], buffer), ([4, 0, 0], red)];
        let mut world = circuit(&blocks, &parts);
        run(&mut world, 0..3);
        assert!(is_lit([0; 3]) && !is_lit([2, 0, 0]));
        run(&mut world, 3..5);
        assert!(is_lit([2, 0, 0]));
        let far = state::with(|state| state.graph(0).signal(floor([4, 0, 0])));
        assert_eq!(far, Some(255));
        assert_eq!(answer("test", [2, 0, 0], Side::East, true), 15);
        // And when it goes off.
        world.0.0.remove(&lever.0);
        state::with(|state| state.heard.insert((0, [0; 3])));
        run(&mut world, 5..10);
        assert!(!is_lit([2, 0, 0]));
        let far = state::with(|state| state.graph(0).signal(floor([4, 0, 0])));
        assert_eq!(far, Some(0));
        state::close();
    }

    #[test]
    fn a_gate_hears_a_wire_through_the_stone_under_it() {
        // The wire lies on the stone, the gate is beside the stone.
        let lever = ([-1, 1, 0], Block::Lever(15, FLOOR));
        let blocks = [lever, ([0; 3], Block::Stone)];
        let red = Part::Wire(Wire::RedAlloy);
        let buffer = gate(Kind::Buffer, Side::East);
        let mut world = circuit(&blocks, &[([0, 1, 0], red), ([1, 0, 0], buffer)]);
        run(&mut world, 0..3);
        assert!(is_lit([1, 0, 0]));
        state::close();
    }

    #[test]
    fn a_wire_in_place_of_a_lever_forgets_the_lever() {
        let lever = ([-1, 0, 0], Block::Lever(15, FLOOR));
        let mut world = circuit(&[lever], &[([0; 3], gate(Kind::Buffer, Side::East))]);
        run(&mut world, 0..3);
        assert!(is_lit([0; 3]));
        world.0.0.insert(lever.0, Block::Wiring);
        state::with(|state| {
            let wire = Some(Part::Wire(Wire::RedAlloy));
            state.graph(0).set_part(floor(lever.0), wire, &Open);
            state.heard.insert((0, [0; 3]));
        });
        run(&mut world, 3..6);
        assert!(!is_lit([0; 3]));
        state::close();
    }

    #[test]
    fn a_gate_in_a_sleeping_dimension_is_told_of_later() {
        let lever = ([-1, 0, 0], Block::Lever(15, FLOOR));
        let lamp = ([1, 0, 0], Block::Lamp);
        let mut world = circuit(&[lever, lamp], &[([0; 3], gate(Kind::Buffer, Side::East))]);
        run(&mut world, 0..1);
        assert!(world.1.is_empty());
        for now in 1..4 {
            clock(now);
            tick_idle();
        }
        assert!(is_lit([0; 3]) && world.1.is_empty());
        greet(&mut world, "test");
        // The blocks beside it, and those beside the lamp, which it gives a strong signal to.
        assert_eq!(world.1, [BTreeSet::from([[0; 3], lamp.0])]);
        greet(&mut world, "test");
        assert_eq!(world.1.len(), 1);
        state::close();
    }

    #[test]
    fn gates_among_wires_do_not_wake_the_world() {
        // Out of its front and round to its back.
        let red = Part::Wire(Wire::RedAlloy);
        let ring = [[1, 0, 0], [1, 0, 1], [0, 0, 1], [-1, 0, 1], [-1, 0, 0]];
        let mut parts: Vec<_> = ring.into_iter().map(|pos| (pos, red)).collect();
        let Part::Gate(not) = gate(Kind::Not, Side::East) else {
            unreachable!()
        };
        // Only its front gives.
        let not = Gate { mode: 5, ..not };
        assert_eq!(not.outputs(), 1 << not.turn);
        parts.push(([0; 3], Part::Gate(not)));
        let mut world = circuit(&[], &parts);
        let mut flips = 0;
        for now in 0..100 {
            let was_lit = is_lit([0; 3]);
            run(&mut world, now..now + 1);
            flips += i32::from(was_lit != is_lit([0; 3]));
        }
        assert_eq!(flips, 49);
        assert!(world.1.is_empty());
        state::close();
    }

    #[test]
    fn a_ring_through_stone_keeps_its_time() {
        let stones = [[0, 0, 0], [2, 0, 0], [2, 0, 2], [0, 0, 2]];
        let parts = [
            ([1, 0, 0], gate(Kind::Not, Side::East)),
            ([2, 0, 1], gate(Kind::Buffer, Side::South)),
            ([1, 0, 2], gate(Kind::Buffer, Side::West)),
            ([0, 0, 1], gate(Kind::Buffer, Side::North)),
        ];
        let mut world = circuit(&stones.map(|pos| (pos, Block::Stone)), &parts);
        let mut flips = Vec::new();
        for now in 0..60 {
            let was_lit = is_lit([1, 0, 0]);
            run(&mut world, now..now + 1);
            if was_lit != is_lit([1, 0, 0]) {
                flips.push(now);
            }
        }
        assert!(flips.len() > 5);
        assert!(
            flips.windows(2).all(|pair| pair[1] - pair[0] == 8),
            "{flips:?}"
        );
        assert_eq!(state::with(|state| state.late), Some(0));
        state::close();
    }

    impl circuit_rules::graph::Surroundings for Fake {
        fn is_open(&self, _: u16, pos: Pos) -> Option<bool> {
            Some(!matches!(
                self.0.get(&pos),
                Some(Block::Stone | Block::Lamp)
            ))
        }
    }

    #[test]
    fn a_gate_hears_a_solid_block_that_gives_a_signal() {
        let read =
            |blocks: &[(Pos, Block)]| read_gate_input(&fake(blocks), &|_, _| 0, WIRE, Side::East);
        assert_eq!(read(&[(EAST, Block::Target(9))]), Some(153));
        assert_eq!(read(&[(EAST, Block::Target(0))]), Some(0));
    }

    #[test]
    fn a_wire_up_the_wall_at_an_output_goes_dark_again() {
        for (wire, behind) in [
            (Wire::RedAlloy, Block::Stone),
            (Wire::RedAlloy, Block::Lamp),
            (WHITE, Block::Lamp),
        ] {
            let lever = ([-1, 0, 0], Block::Lever(15, FLOOR));
            let wall = |pos| Place {
                slot: Slot::Face(Side::East),
                ..floor(pos)
            };
            let mut world = circuit(
                &[lever, (EAST, behind), ([1, 1, 0], Block::Stone)],
                &[([0; 3], gate(Kind::Buffer, Side::East))],
            );
            world.0.0.insert([0, 1, 0], Block::Wiring);
            state::with(|state| {
                for pos in [[0; 3], [0, 1, 0]] {
                    let part = Some(Part::Wire(wire));
                    state.graph(0).set_part(wall(pos), part, &world.0);
                }
                for at in [floor([0; 3]), wall([0; 3]), wall([0, 1, 0])] {
                    join(state, &world.0, at);
                    state.heard.insert((0, at.pos));
                }
            });
            let signal = || state::with(|state| state.graph(0).signal(wall([0, 1, 0])));
            let mut now = 0;
            for _ in 0..2 {
                world.0.0.insert(lever.0, lever.1);
                state::with(|state| state.heard.insert((0, [0; 3])));
                run(&mut world, now..now + 10);
                assert_eq!(signal(), Some(254));
                // The wire speaks for that side, not the gate under it.
                assert_eq!(
                    answer("test", [0; 3], Side::East, true),
                    if wire == WHITE { 0 } else { 15 }
                );
                world.0.0.remove(&lever.0);
                state::with(|state| state.heard.insert((0, [0; 3])));
                run(&mut world, now + 10..now + 20);
                assert_eq!(signal(), Some(0), "{wire:?} {behind:?}");
                now += 20;
            }
            state::close();
        }
    }

    /// Small circuits at random on floors, walls and ceilings: when all is quiet, every part has
    /// heard all there is to hear.
    #[test]
    fn nothing_is_left_unheard() {
        let mut dice = 7u32;
        let mut roll = move |n: usize| {
            dice = dice.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (dice >> 16) as usize % n
        };
        let mut quiet = 0;
        for world_number in 0..3000 {
            state::open();
            let mut world = Still(Fake::default(), Vec::new());
            let mut parts: Vec<(Place, Part)> = Vec::new();
            let all = (0..27).map(|n| [n % 3, n / 3 % 3, n / 9]);
            for pos in all {
                match roll(6) {
                    0 | 1 => world.0.0.insert(pos, Block::Stone),
                    2 => world.0.0.insert(pos, Block::Lever(15, Side::ALL[roll(6)])),
                    3 => None,
                    _ => {
                        world.0.0.insert(pos, Block::Wiring);
                        let (face, turn) = (roll(6), roll(4) as u8);
                        let kind = [Kind::Buffer, Kind::Or, Kind::And, Kind::Not][roll(4)];
                        let gate = Gate {
                            kind,
                            turn,
                            mode: 0,
                        };
                        let at = |face: usize| Place {
                            slot: Slot::Face(Side::ALL[face]),
                            ..floor(pos)
                        };
                        let red = Part::Wire(Wire::RedAlloy);
                        parts.push((at(face), Part::Gate(gate)));
                        parts.push((at((face + 1 + roll(5)) % 6), red));
                        None
                    }
                };
            }
            let hear = |state: &mut State| {
                let heard = parts.iter().map(|(at, _)| (0, at.pos));
                state.heard.extend(heard);
            };
            state::with(|state| {
                state.dimensions.number("test");
                for (at, part) in &parts {
                    state.graph(0).set_part(*at, Some(*part), &world.0);
                }
                for (at, _) in &parts {
                    join(state, &world.0, *at);
                }
                hear(state);
            });
            let look = || {
                let look = state::with(|state| {
                    let graph = state.graph(0);
                    let of = |(at, _): &(Place, Part)| (graph.signal(*at), graph.is_lit(*at));
                    parts.iter().map(of).collect::<Vec<_>>()
                });
                look.unwrap()
            };
            run(&mut world, 0..30);
            // The levers go off.
            for block in world.0.0.values_mut() {
                if let Block::Lever(level, _) = block {
                    *level = 0;
                }
            }
            state::with(hear);
            run(&mut world, 30..60);
            let before = look();
            let mut is_quiet = true;
            for now in 60..70 {
                run(&mut world, now..now + 1);
                is_quiet &= look() == before;
            }
            if is_quiet {
                quiet += 1;
                state::with(hear);
                run(&mut world, 70..80);
                assert_eq!(look(), before, "{world_number}: {parts:?} {:?}", world.0.0);
            }
            state::close();
        }
        assert!(quiet > 1000, "{quiet}");
    }
}
