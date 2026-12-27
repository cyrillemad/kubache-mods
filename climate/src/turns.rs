//! How the levels share the time that the climate has in a tick.
//!
//! The game ticks the levels one after the other, always in the same order. With a common pool
//! the first one could use it up every time. So a level that did not get through its work has a
//! tick of its own now and then: the ones before it do only one step each.

use std::collections::BTreeSet;
use std::time::Duration;

#[derive(Default)]
pub(crate) struct Turns {
    left: Duration,
    /// Whose tick it is, until that level has had its time.
    turn: Option<String>,
    /// Who had the last tick of its own.
    last: String,
    /// Levels that had more to do than time.
    hungry: BTreeSet<String>,
}

impl Turns {
    pub fn start(&mut self, time: Duration) {
        self.left = time;
        let later = self.hungry.iter().find(|level| **level > self.last);
        self.turn = later.or(self.hungry.first()).cloned();
        if let Some(turn) = &self.turn {
            // It says so again if it needs more. A level that does not tick any more never will.
            self.hungry.remove(turn);
            self.last.clone_from(turn);
        }
    }

    /// What the level may use; with nothing left it still does one step.
    pub fn time_for(&mut self, level: &str) -> Duration {
        match &self.turn {
            Some(turn) if turn != level => Duration::ZERO,
            _ => {
                self.turn = None;
                self.left
            }
        }
    }

    pub fn done(&mut self, level: &str, used: Duration, finished: bool) {
        self.left = self.left.saturating_sub(used);
        if finished {
            self.hungry.remove(level);
        } else if !self.hungry.contains(level) {
            self.hungry.insert(level.to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TICK: Duration = Duration::from_micros(500);

    /// One tick in which every level uses all it gets; who got time.
    fn tick(turns: &mut Turns, levels: &[&'static str]) -> Vec<&'static str> {
        turns.start(TICK);
        let mut served = Vec::new();
        for level in levels {
            let time = turns.time_for(level);
            if time > Duration::ZERO {
                served.push(*level);
            }
            turns.done(level, time, false);
        }
        served
    }

    #[test]
    fn busy_levels_take_turns() {
        let mut turns = Turns::default();
        let levels = ["overworld", "nether", "end"];
        assert_eq!(tick(&mut turns, &levels), ["overworld"]);
        let served: Vec<_> = (0..6).flat_map(|_| tick(&mut turns, &levels)).collect();
        assert_eq!(served[..3], served[3..]);
        let mut all = served[..3].to_vec();
        all.sort();
        assert_eq!(all, ["end", "nether", "overworld"]);
    }

    #[test]
    fn idle_levels_leave_the_time_to_the_others() {
        let mut turns = Turns::default();
        for _ in 0..3 {
            turns.start(TICK);
            assert_eq!(turns.time_for("overworld"), TICK);
            turns.done("overworld", Duration::ZERO, true);
            assert_eq!(turns.time_for("nether"), TICK);
            turns.done("nether", TICK, false);
            assert_eq!(turns.time_for("end"), Duration::ZERO);
            turns.done("end", Duration::ZERO, true);
            // The next tick is the Nether's own.
            turns.start(TICK);
            assert_eq!(turns.time_for("overworld"), Duration::ZERO);
            turns.done("overworld", Duration::ZERO, true);
            assert_eq!(turns.time_for("nether"), TICK);
            turns.done("nether", Duration::ZERO, true);
            assert_eq!(turns.time_for("end"), TICK);
            turns.done("end", Duration::ZERO, true);
        }
    }

    #[test]
    fn a_level_that_stopped_ticking_costs_the_others_one_tick() {
        let mut turns = Turns::default();
        tick(&mut turns, &["nether"]);
        assert_eq!(tick(&mut turns, &["overworld"]), Vec::<&str>::new());
        assert_eq!(tick(&mut turns, &["overworld"]), ["overworld"]);
        assert_eq!(tick(&mut turns, &["overworld"]), ["overworld"]);
    }
}
