//! The circuits of the running world. They live on the server's thread.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};

use circuit_rules::geometry::{Place, Pos};
use circuit_rules::graph::{Circuits, Surroundings};
use mod_api::{HostBlockStates, LevelRef, ServerHost, StateCollision};

use crate::net::Told;
use crate::place;

pub const OVERWORLD: &str = "minecraft:overworld";

#[derive(Default)]
pub struct State {
    /// By the number of their dimension: each has its own, as its level ticks on its own.
    circuits: Vec<Circuits>,
    pub dimensions: Dimensions,
    /// Wiring blocks to look at: they or a block beside them have changed.
    pub disturbed: BTreeSet<(u16, Pos)>,
    /// Wiring blocks beside which the signal may have changed.
    pub heard: BTreeSet<(u16, Pos)>,
    /// Wiring blocks that came with their chunk: what is beside them may remember other signals.
    pub arrived: BTreeSet<(u16, Pos)>,
    /// The edges where wires are joined to ordinary blocks.
    pub joined: HashMap<Place, u8>,
    /// Ticks that ended before the world and the circuits had agreed.
    pub late: u64,
    /// Wires to be drawn in another way, or gone.
    pub looks: BTreeSet<Place>,
    pub told: Told,
    /// The time of this tick. `None`: the world stands still.
    pub now: Option<u64>,
    /// The dimensions whose circuits have had this tick.
    pub ran: BTreeSet<u16>,
}

impl State {
    pub fn graph(&mut self, dim: u16) -> &mut Circuits {
        let dim = usize::from(dim);
        if self.circuits.len() <= dim {
            self.circuits.resize_with(dim + 1, Circuits::default);
        }
        &mut self.circuits[dim]
    }

    /// Every dimension that has circuits.
    pub fn graphs(&mut self) -> impl Iterator<Item = (u16, &mut Circuits)> {
        (0..).zip(&mut self.circuits)
    }
}

/// Takes what `places` has in this dimension.
pub fn take_in(places: &mut BTreeSet<(u16, Pos)>, dim: u16) -> Vec<Pos> {
    let all = (dim, [i32::MIN; 3])..=(dim, [i32::MAX; 3]);
    let mine: Vec<_> = places.range(all).copied().collect();
    for at in &mine {
        places.remove(at);
    }
    mine.into_iter().map(|(_, pos)| pos).collect()
}

/// The dimensions by the number they have in a `Place`.
#[derive(Default)]
pub struct Dimensions(Vec<String>);

impl Dimensions {
    pub fn number(&mut self, id: &str) -> u16 {
        let known = self.0.iter().position(|known| known == id);
        let number = known.unwrap_or_else(|| {
            self.0.push(id.to_owned());
            self.0.len() - 1
        });
        number as u16
    }

    pub fn id(&self, number: u16) -> Option<&str> {
        self.0.get(usize::from(number)).map(String::as_str)
    }
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

pub fn open() {
    STATE.set(Some(State::default()));
}

pub fn close() {
    STATE.take();
}

/// `None` with no world open, and while the circuits are at work already: the game may ask the
/// mod something in the middle of an answer to it.
pub fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|state| Some(f(state.try_borrow_mut().ok()?.as_mut()?)))
}

/// Puts `mine` in the place of the circuits of the world while `f` runs, and then back, even if it
/// panics. Not for use in the middle of `with`.
pub fn lend<R>(mine: &mut State, f: impl FnOnce() -> R) -> R {
    struct Back<'a> {
        mine: &'a mut State,
        world: Option<State>,
    }
    impl Drop for Back<'_> {
        fn drop(&mut self) {
            if let Some(mine) = STATE.replace(self.world.take()) {
                *self.mine = mine;
            }
        }
    }
    let world = STATE.replace(Some(std::mem::take(mine)));
    let _back = Back { mine, world };
    f()
}

/// Notes that the wiring at `pos` has to be looked at.
pub fn disturb(dimension: &str, pos: Pos) {
    with(|state| {
        let dim = state.dimensions.number(dimension);
        state.disturbed.insert((dim, pos));
        state.heard.insert((dim, pos));
    });
}

/// One level as the graph sees it.
pub struct Around<'a> {
    pub host: &'a dyn ServerHost,
    pub level: LevelRef,
}

/// What was `found` in a block. The engine finds nothing both in a chunk that is not loaded, which
/// may hold anything, and above or below the world, where there is `nothing` for good.
pub fn or_beyond<T>(found: Option<T>, is_inside: Option<bool>, nothing: T) -> Option<T> {
    found.or_else(|| (is_inside == Some(false)).then_some(nothing))
}

impl Surroundings for Around<'_> {
    fn is_open(&self, _: u16, pos: Pos) -> Option<bool> {
        let state = self.level.block_state(self.host, pos);
        let Some(state) = state else {
            let is_inside = self.level.in_world_bounds(self.host, pos);
            return or_beyond(None, is_inside, true);
        };
        if place::is_wiring(state) {
            return Some(true);
        }
        let collision = self.host.block_states().collision(state)?;
        Some(match collision {
            StateCollision::Fixed(boxes) | StateCollision::Contextual(boxes) => boxes.is_empty(),
            _ => false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dimension_keeps_its_number() {
        let mut dimensions = Dimensions::default();
        assert_eq!(dimensions.number("a:one"), 0);
        assert_eq!(dimensions.number("a:two"), 1);
        assert_eq!(dimensions.number("a:one"), 0);
        assert_eq!(dimensions.id(1), Some("a:two"));
        assert_eq!(dimensions.id(2), None);
    }

    #[test]
    fn places_are_taken_from_one_dimension() {
        let mut places = BTreeSet::from([(0, [9; 3]), (1, [-5; 3]), (1, [5; 3]), (2, [0; 3])]);
        assert_eq!(take_in(&mut places, 1), [[-5; 3], [5; 3]]);
        assert_eq!(places, BTreeSet::from([(0, [9; 3]), (2, [0; 3])]));
    }

    #[test]
    fn a_question_in_the_middle_of_work_gets_no_answer() {
        open();
        assert_eq!(with(|_| with(|_| ()).is_none()), Some(true));
        close();
        assert!(with(|_| ()).is_none());
    }
}
