//! Circuits without a world: what a Ponder scene shows is worked out by the rules of the game.

use std::collections::{BTreeMap, BTreeSet};

use circuit_rules::geometry::{Place, Pos, Side, Slot, edge};
use circuit_rules::graph::{Part, Surroundings};
use circuit_rules::wire::Wire;

use crate::glow::{colour, shade};
use crate::look::{sprite_of, sprites};
use crate::parts::{Parts, height};
use crate::place::{self, reach, slots};
use crate::plate::{Patch, lamps, patches};
use crate::shape::{Form, quads, vector};
use crate::state::{State, lend};
use crate::world::{self, World};

pub use crate::world::{Around, Beside};

const DIMENSION: &str = "kubache_circuits:bench";
const DIM: u16 = 0;
/// How far the glow stands out from the dark form under it, in pixels. In a screen depth is
/// coarser than in the world.
const LIFT: f32 = 0.25;

/// Wires and gates that lie apart from those of the world.
#[derive(Default)]
pub struct Bench {
    state: State,
    laid: BTreeSet<Pos>,
    now: u64,
}

/// A rectangle of a part.
#[derive(Clone, Debug, PartialEq)]
pub struct Facet {
    /// In blocks.
    pub corners: [[f32; 3]; 4],
    /// Shaded already.
    pub rgb: u32,
    /// `None`: a flat colour, the glow.
    pub sprite: Option<String>,
    pub uv: [[f32; 2]; 4],
}

/// The blocks around a bench as the rules ask for them.
struct Outside<'a>(&'a dyn Around);

impl Around for Outside<'_> {
    fn block(&self, pos: Pos) -> Option<Beside> {
        self.0.block(pos)
    }
    fn signal(&self, pos: Pos, side: Side) -> u8 {
        self.0.signal(pos, side)
    }
    fn direct_signal(&self, pos: Pos, side: Side) -> u8 {
        self.0.direct_signal(pos, side)
    }
}

impl Surroundings for Outside<'_> {
    /// Full blocks are all that a scene has beside an outer corner.
    fn is_open(&self, _: u16, pos: Pos) -> Option<bool> {
        let block = self.0.block(pos)?;
        Some(!matches!(block, Beside::Solid { .. }))
    }
}

impl World for Outside<'_> {
    fn around(&self, _: &str) -> Option<Box<dyn Around + '_>> {
        Some(Box::new(Outside(self.0)))
    }
    /// A scene looks at the signals after the tick.
    fn tell(&mut self, _: &str, _: &BTreeSet<Pos>, _: Pos) {}
}

impl Bench {
    pub fn new() -> Bench {
        let mut bench = Bench::default();
        bench.state.dimensions.number(DIMENSION);
        bench
    }

    /// These are the parts at `pos` from now on.
    pub fn lay(&mut self, pos: Pos, parts: &BTreeMap<Side, Part>, around: &dyn Around) {
        let mut held = Parts::default();
        for (side, part) in parts {
            // A scene that puts two in one place shows the first.
            let _ = held.put(Slot::Face(*side), *part);
        }
        place::agree(&mut self.state, DIM, pos, &held, &Outside(around));
        if held.is_empty() {
            self.laid.remove(&pos);
        } else {
            self.laid.insert(pos);
        }
    }

    /// A bench is small: all of it looks at what is around it each tick.
    pub fn tick(&mut self, around: &dyn Around) {
        self.now += 1;
        let state = &mut self.state;
        state.now = Some(self.now);
        state.ran.clear();
        let places = self.laid.iter().flat_map(|pos| {
            slots().map(|slot| Place {
                dim: DIM,
                pos: *pos,
                slot,
            })
        });
        let places: Vec<_> = places.collect();
        for at in &places {
            state.graph(DIM).recheck(*at, &Outside(around));
        }
        for at in places {
            world::join(state, around, at);
            state.heard.insert((DIM, at.pos));
        }
        lend(state, || world::tick(&mut Outside(around), DIMENSION));
        // What is for a client or for the next tick of a level.
        state.looks.clear();
        state.disturbed.clear();
        state.arrived.clear();
    }

    /// The signal that the parts at `pos` give beyond `side`, 0 to 15.
    pub fn answer(&mut self, pos: Pos, side: Side, direct: bool) -> u8 {
        lend(&mut self.state, || {
            world::answer(DIMENSION, pos, side, direct)
        })
    }

    /// The signal in a wire, 0 to 255.
    pub fn signal(&mut self, pos: Pos, face: Side) -> u8 {
        self.state.graph(DIM).signal(place(pos, face))
    }

    /// Whether a gate gives its signal.
    pub fn is_lit(&mut self, pos: Pos, face: Side) -> bool {
        self.state.graph(DIM).is_lit(place(pos, face))
    }

    /// What is seen of the parts at `pos`.
    pub fn facets(&mut self, pos: Pos) -> Vec<Facet> {
        let mut all = Vec::new();
        for face in Side::ALL {
            let at = place(pos, face);
            let Some(part) = self.state.graph(DIM).part(at).copied() else {
                continue;
            };
            let sprite = sprites().nth(sprite_of(part));
            // A bare wire glows all over: its dark form would only show at the edges.
            let is_bare = part == Part::Wire(Wire::RedAlloy);
            let is_hidden = is_bare && self.signal(pos, face) > 0;
            let lift = if is_bare { 0.0 } else { LIFT };
            let form = match is_hidden {
                true => Vec::new(),
                false => self.patches(at, part, false),
            };
            for Patch { quad, .. } in form {
                let light = (shade(quad.side) * 255.0) as u32;
                all.push(Facet {
                    corners: quad.corners.map(|corner| corner.map(|c| c / 16.0)),
                    rgb: light << 16 | light << 8 | light,
                    sprite: sprite.clone(),
                    uv: quad.pixels.map(|pixel| pixel.map(|c| c / 16.0)),
                });
            }
            for Patch { quad, lamp } in self.patches(at, part, true) {
                let level = self.glow(at, part, lamp);
                if level == 0 {
                    continue;
                }
                let out = vector(quad.side);
                let corners = quad
                    .corners
                    .map(|corner| std::array::from_fn(|i| (corner[i] + out[i] * lift) / 16.0));
                all.push(Facet {
                    corners,
                    rgb: colour(level, shade(quad.side)),
                    sprite: None,
                    uv: [[0.0; 2]; 4],
                });
            }
        }
        all
    }

    /// The strength that a patch glows with. The same as in `glow.vsh`.
    fn glow(&mut self, at: Place, part: Part, lamp: Option<u8>) -> u8 {
        let graph = self.state.graph(DIM);
        let (Part::Gate(gate), Some(lamp)) = (part, lamp) else {
            return graph.signal(at);
        };
        let lit = lamps(gate, graph.inputs_on(at), graph.is_lit(at));
        match lit >> lamp & 1 {
            0 => 0,
            _ if lamp > 4 && !graph.is_lit(at) => 1,
            _ => 255,
        }
    }

    fn patches(&mut self, at: Place, part: Part, is_glow: bool) -> Vec<Patch> {
        let Slot::Face(face) = at.slot else {
            return Vec::new();
        };
        let wire = match part {
            Part::Gate(gate) => return patches(face, gate, is_glow),
            Part::Wire(wire) => wire,
        };
        let (arms, round) = reach(&mut self.state, at);
        let graph = self.state.graph(DIM);
        let inside = std::array::from_fn(|r| {
            let is_open = (arms & !round) >> r & 1 == 1;
            let other = graph.part(place(at.pos, edge(face, r as u8)));
            let other = other.filter(|_| is_open)?;
            Some((height(*other) * 16.0) as f32)
        });
        let form = Form {
            face,
            wire,
            arms,
            round,
            inside,
        };
        let quads = quads(&form, is_glow).into_iter();
        quads.map(|quad| Patch { quad, lamp: None }).collect()
    }
}

fn place(pos: Pos, face: Side) -> Place {
    Place {
        dim: DIM,
        pos,
        slot: Slot::Face(face),
    }
}

#[cfg(test)]
mod tests {
    use circuit_rules::gate::{Gate, Kind};

    use super::*;
    use crate::state;

    /// Blocks, and the signals of those that give one.
    #[derive(Default)]
    struct Yard(BTreeMap<Pos, Beside>, BTreeMap<Pos, u8>);

    impl Around for Yard {
        fn block(&self, pos: Pos) -> Option<Beside> {
            Some(self.0.get(&pos).copied().unwrap_or(Beside::Nothing))
        }
        fn signal(&self, pos: Pos, _: Side) -> u8 {
            self.1.get(&pos).copied().unwrap_or(0)
        }
        fn direct_signal(&self, _: Pos, _: Side) -> u8 {
            0
        }
    }

    const FLOOR: Side = Side::Down;
    const SOURCE: Pos = [0; 3];

    fn floor(part: Part) -> BTreeMap<Side, Part> {
        BTreeMap::from([(FLOOR, part)])
    }

    /// A source and a line of red alloy to the east of it.
    fn line(length: i32) -> (Bench, Yard) {
        let mut yard = Yard::default();
        yard.0.insert(SOURCE, Beside::Other { joins: true });
        yard.1.insert(SOURCE, 15);
        let mut bench = Bench::new();
        for x in 0..=length {
            let stone = Beside::Solid { joins: false };
            yard.0.insert([x, -1, 0], stone);
        }
        for x in 1..=length {
            bench.lay([x, 0, 0], &floor(Part::Wire(Wire::RedAlloy)), &yard);
        }
        bench.tick(&yard);
        (bench, yard)
    }

    #[test]
    fn a_bench_gives_what_the_game_gives() {
        let (mut bench, mut yard) = line(17);
        assert_eq!(bench.signal([1, 0, 0], FLOOR), 255);
        assert_eq!(bench.signal([17, 0, 0], FLOOR), 239);
        assert_eq!(bench.answer([17, 0, 0], Side::East, false), 15);
        yard.1.clear();
        bench.tick(&yard);
        assert_eq!(bench.answer([17, 0, 0], Side::East, false), 0);
    }

    #[test]
    fn what_is_taken_away_gives_nothing() {
        let (mut bench, yard) = line(3);
        bench.lay([2, 0, 0], &BTreeMap::new(), &yard);
        bench.tick(&yard);
        assert_eq!(bench.signal([1, 0, 0], FLOOR), 255);
        assert_eq!(bench.signal([3, 0, 0], FLOOR), 0);
        assert!(bench.facets([2, 0, 0]).is_empty());
    }

    #[test]
    fn a_gate_answers_after_its_delay() {
        let mut yard = Yard::default();
        // The front of a gate that is not turned looks south.
        yard.0.insert([0, 0, -1], Beside::Other { joins: true });
        let gate = Gate {
            kind: Kind::Buffer,
            turn: 0,
            mode: 0,
        };
        let mut bench = Bench::new();
        bench.lay(SOURCE, &floor(Part::Gate(gate)), &yard);
        (0..5).for_each(|_| bench.tick(&yard));
        yard.1.insert([0, 0, -1], 15);
        let lit = [0; 4].map(|_| {
            bench.tick(&yard);
            bench.is_lit(SOURCE, FLOOR)
        });
        assert_eq!(lit, [false, false, true, true]);
        assert_eq!(bench.answer(SOURCE, Side::South, true), 15);
    }

    #[test]
    fn a_bench_leaves_the_circuits_of_the_world_alone() {
        state::open();
        let at = place(SOURCE, FLOOR);
        state::with(|state| {
            let wire = Some(Part::Wire(Wire::RedAlloy));
            state
                .graph(0)
                .set_part(at, wire, &Outside(&Yard::default()));
        });
        let stands = || state::with(|state| state.graph(0).part(at).is_some());
        let (mut bench, yard) = line(2);
        bench.lay([1, 0, 0], &BTreeMap::new(), &yard);
        bench.tick(&yard);
        assert_eq!(stands(), Some(true));
        let fall = std::panic::AssertUnwindSafe(|| {
            lend(&mut bench.state, || panic!("a mistake in a scene"));
        });
        assert!(std::panic::catch_unwind(fall).is_err());
        assert_eq!(stands(), Some(true));
        state::close();
        bench.tick(&yard);
        assert!(state::with(|_| ()).is_none(), "no world is open still");
    }

    #[test]
    fn a_dark_part_has_no_glow_and_a_lit_one_has() {
        let (mut bench, mut yard) = line(2);
        let is_glow = |facet: &Facet| facet.sprite.is_none();
        let white = floor(Part::Wire(Wire::Insulated(0)));
        bench.lay([0, 0, 1], &white, &yard);
        bench.tick(&yard);
        // A bare wire glows all over, and its dark form would show at the edges.
        assert!(bench.facets([1, 0, 0]).iter().all(is_glow));
        let covered = bench.facets([0, 0, 1]);
        assert!(covered.iter().any(is_glow) && !covered.iter().all(is_glow));
        yard.1.clear();
        bench.tick(&yard);
        for pos in [[1, 0, 0], [0, 0, 1]] {
            let dark = bench.facets(pos);
            assert!(!dark.is_empty() && !dark.iter().any(is_glow));
        }
        let sprite = bench.facets([1, 0, 0])[0].sprite.clone();
        let sprite = sprite.as_deref();
        assert_eq!(sprite, Some("kubache_circuits:block/wire/red_alloy_wire"));
    }
}
