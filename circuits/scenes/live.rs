//! What goes on in a scene by itself: the circuits, and what hears them.

use std::cell::RefCell;
use std::collections::BTreeMap;

use circuit_rules::geometry::{Pos, Side};
use circuits::bench::{Around, Bench, Beside};
use circuits::parts::{height, item_id};
use create_engine::ponder::geom::{self, Aabb, v3};
use create_engine::ponder::live::{Live, LiveFace};
use create_engine::ponder::world::{State, World};

use crate::wiring;

pub fn at(pos: Pos) -> geom::Pos {
    geom::at(pos[0], pos[1], pos[2])
}

/// What a block of a scene is to the circuits. A scene has no others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Air,
    /// A full block: parts lie on it, and a strong signal goes through.
    Plain,
    /// Gives 15 while it is on.
    Source,
    Wiring,
}

pub fn known(state: &State) -> Option<Role> {
    Some(match state.name.as_str() {
        "minecraft:air" => Role::Air,
        "minecraft:stone" | "minecraft:white_concrete" | "minecraft:snow_block" => Role::Plain,
        "minecraft:lever" => Role::Source,
        wiring::ID => Role::Wiring,
        _ => return None,
    })
}

/// The side a lever or a button hangs on.
fn support(state: &State) -> Side {
    let facing = match state.get("facing") {
        Some("south") => Side::South,
        Some("west") => Side::West,
        Some("east") => Side::East,
        _ => Side::North,
    };
    match state.get("face") {
        Some("floor") => Side::Down,
        Some("ceiling") => Side::Up,
        _ => facing.opposite(),
    }
}

/// The blocks of a scene as the circuits see them.
struct Yard<'a>(&'a World);

impl Yard<'_> {
    fn role(&self, pos: Pos) -> Role {
        self.0.state(at(pos)).and_then(known).unwrap_or(Role::Air)
    }

    fn is(&self, pos: Pos, key: &str, value: &str) -> bool {
        let state = self.0.state(at(pos));
        state.is_some_and(|state| state.get(key) == Some(value))
    }
}

impl Around for Yard<'_> {
    fn block(&self, pos: Pos) -> Option<Beside> {
        Some(match self.role(pos) {
            Role::Air | Role::Wiring => Beside::Nothing,
            Role::Plain => Beside::Solid { joins: false },
            Role::Source => Beside::Other { joins: true },
        })
    }

    fn signal(&self, pos: Pos, _: Side) -> u8 {
        match self.role(pos) {
            Role::Source if self.is(pos, "powered", "true") => 15,
            _ => 0,
        }
    }

    fn direct_signal(&self, pos: Pos, side: Side) -> u8 {
        let hangs = |state| support(state) == side.opposite();
        match self.role(pos) {
            Role::Source if self.0.state(at(pos)).is_some_and(hangs) => self.signal(pos, side),
            _ => 0,
        }
    }
}

/// The blocks of a scene begin at 0.
fn positions(world: &World) -> impl Iterator<Item = Pos> + use<> {
    let [x, y, z] = world.size();
    (0..y).flat_map(move |y| (0..z).flat_map(move |z| (0..x).map(move |x| [x, y, z])))
}

/// The living part of every scene of the mod.
#[derive(Default)]
pub struct Wired {
    /// It draws too, and then only reads.
    bench: RefCell<Bench>,
    /// The wiring as the bench has it.
    laid: BTreeMap<Pos, State>,
}

impl Wired {
    pub fn new() -> Self {
        Wired {
            bench: RefCell::new(Bench::new()),
            laid: BTreeMap::new(),
        }
    }

    /// Gives the bench the wiring that the storyboard has put or changed.
    fn lay(&mut self, world: &World) {
        let now = positions(world).filter_map(|pos| {
            let state = world.state(at(pos))?;
            (known(state) == Some(Role::Wiring)).then(|| (pos, state.clone()))
        });
        let now: BTreeMap<_, _> = now.collect();
        let bench = self.bench.get_mut();
        for pos in self.laid.keys().filter(|pos| !now.contains_key(*pos)) {
            bench.lay(*pos, &BTreeMap::new(), &Yard(world));
        }
        for (pos, state) in &now {
            if self.laid.get(pos) != Some(state) {
                bench.lay(*pos, &wiring::parts(state), &Yard(world));
            }
        }
        self.laid = now;
    }
}

impl Live for Wired {
    fn begin(&mut self, _: &mut World) {
        *self = Wired::new();
    }

    fn tick(&mut self, world: &mut World) {
        self.lay(world);
        self.bench.get_mut().tick(&Yard(world));
    }

    fn draws(&self, state: &State) -> bool {
        state.name == wiring::ID
    }

    fn faces(&self, _: &World, at: geom::Pos) -> Vec<LiveFace> {
        let facets = self.bench.borrow_mut().facets(at.array()).into_iter();
        let corner = at.corner();
        let faces = facets.map(|facet| LiveFace {
            corners: facet
                .corners
                .map(|[x, y, z]| corner + v3(x.into(), y.into(), z.into())),
            rgb: facet.rgb,
            sprite: facet.sprite,
            uv: facet.uv,
        });
        faces.collect()
    }

    fn boxes(&self, world: &World, at: geom::Pos) -> Vec<Aabb> {
        let parts = world.state(at).map(wiring::parts).unwrap_or_default();
        let boxes = parts.into_iter().map(|(side, part)| {
            let (mut low, mut high) = ([0.0; 3], [1.0; 3]);
            let (axis, h) = (side as usize / 2, height(part));
            // Sides go down, up, north, south, west, east.
            let axis = [1, 2, 0][axis];
            if side as usize % 2 == 0 {
                high[axis] = h;
            } else {
                low[axis] = 1.0 - h;
            }
            Aabb::new(v3(low[0], low[1], low[2]), v3(high[0], high[1], high[2]))
        });
        boxes.collect()
    }

    /// The first of them, a wire before a gate.
    fn item(&self, world: &World, at: geom::Pos) -> Option<String> {
        let parts = wiring::parts(world.state(at)?);
        let is_gate = |part: &&_| matches!(part, circuit_rules::graph::Part::Gate(_));
        parts
            .values()
            .min_by_key(is_gate)
            .map(|part| item_id(*part))
    }
}
