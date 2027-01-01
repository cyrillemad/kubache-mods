//! The circuits of the running world. They live on the server's thread.

use std::cell::RefCell;
use std::collections::BTreeSet;

use circuit_rules::geometry::Pos;
use circuit_rules::graph::{Circuits, Surroundings};
use mod_api::{HostBlockStates, LevelRef, ServerHost, StateCollision};

use crate::place;

#[derive(Default)]
pub struct State {
    pub circuits: Circuits,
    pub dimensions: Dimensions,
    /// Wiring blocks to look at: they or a block beside them have changed.
    pub disturbed: BTreeSet<(u16, Pos)>,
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

/// Notes that the wiring at `pos` has to be looked at.
pub fn disturb(dimension: &str, pos: Pos) {
    with(|state| {
        let dim = state.dimensions.number(dimension);
        state.disturbed.insert((dim, pos));
    });
}

/// One level as the graph sees it.
pub struct Around<'a> {
    pub host: &'a dyn ServerHost,
    pub level: LevelRef,
}

impl Surroundings for Around<'_> {
    fn is_open(&self, _: u16, pos: Pos) -> Option<bool> {
        let state = self.level.block_state(self.host, pos)?;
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
    fn a_question_in_the_middle_of_work_gets_no_answer() {
        open();
        assert_eq!(with(|_| with(|_| ()).is_none()), Some(true));
        close();
        assert!(with(|_| ()).is_none());
    }
}
