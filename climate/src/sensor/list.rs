//! The temperature sensors of a level that are loaded, and whose turn it is.

use std::collections::{BTreeSet, HashMap};

use climate_rules::search::Pos;

/// Ticks between two looks at a sensor.
const EVERY: usize = 20;
/// Ticks for which one that has come waits until its room is found.
const PATIENCE: i64 = 1200;

struct Loaded {
    /// Until then it waits for its room.
    until: i64,
    /// Of the comparator; `None` until comparators know of it.
    output: Option<i32>,
}

#[derive(Default)]
pub(crate) struct Sensors {
    loaded: HashMap<Pos, Loaded>,
    turns: [BTreeSet<Pos>; EVERY],
    /// Not to wait for their turn.
    changed: BTreeSet<Pos>,
}

/// Neighbours have different turns.
fn turn(p: Pos) -> usize {
    (p[0] + 3 * p[1] + 7 * p[2]).rem_euclid(EVERY as i32) as usize
}

impl Sensors {
    pub fn loaded(&mut self, now: i64, p: Pos) {
        let new = Loaded {
            until: now + PATIENCE,
            output: None,
        };
        self.loaded.insert(p, new);
        self.turns[turn(p)].insert(p);
        self.changed.insert(p);
    }

    pub fn chunk_unloaded(&mut self, chunk: [i32; 2]) {
        let is_there = |p: &Pos| [p[0] >> 4, p[2] >> 4] == chunk;
        let gone: Vec<Pos> = self.loaded.keys().copied().filter(is_there).collect();
        gone.into_iter().for_each(|p| self.forget(p));
    }

    pub fn forget(&mut self, p: Pos) {
        self.loaded.remove(&p);
        self.turns[turn(p)].remove(&p);
        self.changed.remove(&p);
    }

    pub fn changed(&mut self, p: Pos) {
        if self.loaded.contains_key(&p) {
            self.changed.insert(p);
        }
    }

    /// Those to look at now.
    pub fn due(&mut self, now: i64) -> Vec<Pos> {
        let mut due = std::mem::take(&mut self.changed);
        due.extend(&self.turns[now.rem_euclid(EVERY as i64) as usize]);
        due.into_iter().collect()
    }

    /// Whether it still waits for its room to be found.
    pub fn is_patient(&self, now: i64, p: Pos) -> bool {
        self.loaded.get(&p).is_some_and(|loaded| now < loaded.until)
    }

    /// What its comparator reads. Returns whether that is news.
    pub fn set_output(&mut self, p: Pos, output: i32) -> bool {
        let loaded = self.loaded.get_mut(&p);
        loaded.is_some_and(|loaded| loaded.output.replace(output) != Some(output))
    }

    pub fn output(&self, p: Pos) -> i32 {
        let loaded = self.loaded.get(&p);
        loaded.and_then(|loaded| loaded.output).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: Pos = [5, 70, -5];

    #[test]
    fn each_has_one_turn_a_second() {
        let mut sensors = Sensors::default();
        let all: Vec<Pos> = (0..100).map(|x| [x, 70, 3]).collect();
        all.iter().for_each(|p| sensors.loaded(1000, *p));
        assert_eq!(sensors.due(1000).len(), 100, "each at once when it comes");
        let mut seen = Vec::new();
        for now in 1001..1021 {
            let due = sensors.due(now);
            assert_eq!(due.len(), 5);
            seen.extend(due);
        }
        seen.sort_unstable();
        assert_eq!(seen, all);
    }

    #[test]
    fn one_that_is_set_does_not_wait_for_its_turn() {
        let mut sensors = Sensors::default();
        sensors.loaded(0, P);
        sensors.due(0);
        let quiet = (1..20).find(|now| sensors.due(*now).is_empty()).unwrap();
        sensors.changed(P);
        assert_eq!(sensors.due(quiet), [P]);
        assert_eq!(sensors.due(quiet), [[0; 3]; 0]);
        sensors.changed([0, 0, 0]);
        assert_eq!(sensors.due(quiet), [[0; 3]; 0]);
    }

    #[test]
    fn nothing_is_left_of_one_that_goes() {
        let mut sensors = Sensors::default();
        sensors.loaded(0, P);
        sensors.loaded(0, [20, 70, 0]);
        sensors.chunk_unloaded([0, -1]);
        assert_eq!(sensors.due(0), [[20, 70, 0]]);
        sensors.forget([20, 70, 0]);
        assert!((0..20).all(|now| sensors.due(now).is_empty()));
        assert!(!sensors.set_output(P, 3));
    }

    #[test]
    fn comparators_hear_of_news_only() {
        let mut sensors = Sensors::default();
        sensors.loaded(0, P);
        assert!(sensors.set_output(P, 0), "the first is news");
        assert!(!sensors.set_output(P, 0));
        assert!(sensors.set_output(P, 7));
        assert_eq!(sensors.output(P), 7);
    }

    #[test]
    fn it_waits_for_its_room_a_minute() {
        let mut sensors = Sensors::default();
        sensors.loaded(100, P);
        assert!(sensors.is_patient(1299, P));
        assert!(!sensors.is_patient(1300, P));
    }
}
