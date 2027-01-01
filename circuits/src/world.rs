//! What ordinary redstone gives to the wires and what they give to it.

use std::collections::{BTreeMap, BTreeSet};

use circuit_rules::geometry::{Place, Pos, Side, Slot, edge};
use circuit_rules::graph::Part;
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

/// What the world gives to a wire, 0 to 255. `open`: its edges that touch no other part. `None`:
/// some of it is not loaded, so what it gave last stays.
pub fn read_input(around: &dyn Around, pos: Pos, face: Side, wire: Wire, open: u8) -> Option<u8> {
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
            Beside::Solid { .. } => passed_on(around, at)? * 17,
            Beside::Other { .. } => around.signal(at, side) * 17,
        });
    }
    Some(input)
}

/// The strong signal a solid block gets, without the dust on it: our wires may have lit that, and
/// then the two would keep each other on.
fn passed_on(around: &dyn Around, pos: Pos) -> Option<u8> {
    let mut level = 0;
    for side in Side::ALL {
        let at = side.step(pos);
        level = level.max(match around.block(at)? {
            Beside::Nothing | Beside::Dust(_) => 0,
            Beside::Solid { .. } | Beside::Other { .. } => around.direct_signal(at, side),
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
            let Some(Part::Wire(wire)) = state.graph(at.dim).part(at).copied() else {
                return None;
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

/// Tells the signals of the wires that came with their chunk: what is beside them may have been
/// saved before the last change.
pub fn greet(world: &mut dyn World, dimension: &str) {
    let arrived = state::with(|state| {
        let dim = state.dimensions.number(dimension);
        let mut told = Vec::new();
        for pos in state::take_in(&mut state.arrived, dim) {
            let places = slots().map(|slot| Place { dim, pos, slot });
            let graph = state.graph(dim);
            let watched = places.filter(|at| graph.is_watched(*at));
            told.extend(watched.map(|at| Change::Cell(at, outside(graph.signal(at)))));
        }
        (dim, told)
    });
    if let Some((dim, told)) = arrived {
        tell(world, dim, dimension, &told);
    }
}

/// Goes on with the circuits of the dimensions that the game did not tick: nobody is there. What
/// the world gives them stays as it was.
pub fn tick_idle(world: &mut dyn World) {
    let idle = state::with(|state| {
        let now = state.now.take()?;
        let ran = std::mem::take(&mut state.ran);
        let idle = state.graphs().filter(|(dim, _)| !ran.contains(dim));
        let idle = idle.map(|(dim, graph)| (dim, graph.run(now)));
        let idle: Vec<_> = idle.filter(|(_, changes)| !changes.is_empty()).collect();
        let named = idle.into_iter().filter_map(|(dim, changes)| {
            Some((dim, state.dimensions.id(dim)?.to_owned(), changes))
        });
        Some(named.collect::<Vec<_>>())
    });
    for (dim, dimension, changes) in idle.flatten().into_iter().flatten() {
        tell(world, dim, &dimension, &changes);
    }
}

/// Reads the world beside the wires that heard something; whether there were any.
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
        let Some(Part::Wire(wire)) = state.graph(at.dim).part(at).copied() else {
            continue;
        };
        let Slot::Face(face) = slot else {
            continue;
        };
        let open = open_edges(state, at);
        if let Some(input) = read_input(around, pos, face, wire, open) {
            state
                .graph(at.dim)
                .set_input(Port { at, edge: None }, input);
        }
    }
}

fn open_edges(state: &mut State, at: Place) -> u8 {
    let touched = state.graph(at.dim).touched(at);
    (0..4)
        .filter(|r| touched[*r].is_none())
        .map(|r| 1 << r)
        .sum()
}

fn tell(world: &mut dyn World, dim: u16, dimension: &str, changes: &[Change]) {
    // Each block of wires that changed, and the blocks under those that give a strong signal.
    let mut told: BTreeMap<Pos, BTreeSet<Pos>> = BTreeMap::new();
    state::with(|state| {
        for change in changes {
            let Change::Cell(at, _) = change else {
                continue;
            };
            let around = told
                .entry(at.pos)
                .or_insert_with(|| BTreeSet::from([at.pos]));
            if let (Some(Part::Wire(Wire::RedAlloy)), Slot::Face(face)) =
                (state.graph(dim).part(*at), at.slot)
            {
                around.insert(face.step(at.pos));
            }
        }
    });
    for (pos, around) in told {
        world.tell(dimension, &around, pos);
    }
}

/// Finds out what the wire at `at` is joined to and whether the world looks at it. Returns
/// whether it has other joints than before.
pub fn join(state: &mut State, around: &dyn Around, at: Place) -> bool {
    let (Some(Part::Wire(wire)), Slot::Face(face)) =
        (state.graph(at.dim).part(at).copied(), at.slot)
    else {
        return state.joined.remove(&at).is_some();
    };
    let old = state.joined.get(&at).copied().unwrap_or(0);
    let open = open_edges(state, at);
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
            let beside = |from: Pos, but: Side| {
                let sides = Side::ALL.into_iter().filter(move |side| *side != but);
                sides.map(move |side| side.step(from))
            };
            listens(under)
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
                Some(Block::Stone) => Beside::Solid { joins: false },
                Some(Block::Lamp) => Beside::Solid { joins: true },
                Some(Block::Dust(level)) => Beside::Dust(*level),
                Some(Block::Lever(..)) => Beside::Other { joins: true },
            })
        }

        fn signal(&self, pos: Pos, _: Side) -> u8 {
            match self.0.get(&pos) {
                Some(Block::Dust(level) | Block::Lever(level, _)) => *level,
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
        read_input(&fake(blocks), WIRE, FLOOR, Wire::RedAlloy, ALL)
    }

    fn white(blocks: &[(Pos, Block)]) -> Option<u8> {
        read_input(&fake(blocks), WIRE, FLOOR, WHITE, ALL)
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
        let closed = read_input(&fake(&lever), WIRE, FLOOR, Wire::RedAlloy, open);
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
        tick_idle(&mut world);
        assert_eq!(world.0, [("idle".to_owned(), WIRE)]);
        // The world stands still.
        tick_idle(&mut world);
        tick(&mut world, "busy");
        assert_eq!(world.0.len(), 1);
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
            read_input(&Low(blocks), WIRE, FLOOR, Wire::RedAlloy, ALL),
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
}
