//! The heaters of a level that are loaded, and when each has to be looked at.

use std::collections::{BTreeSet, HashMap};

use climate_rules::search::Pos;

use super::burn::HeaterData;

/// Ticks for which a heater waits to hear what it burned while its room was away.
const PATIENCE: i64 = 1200;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    /// It has just come: nobody knows yet whether it belongs to a room that was away.
    New,
    /// It does. Until then the room may tell what it burned.
    Waits(i64),
    /// Its tank says how much it holds.
    Settled,
}

struct Loaded {
    stage: Stage,
    /// The tick to look at it. An entry of `wakes` counts only if it is this one.
    wake: Option<i64>,
    /// Of the comparator.
    level: i32,
    /// Whether comparators know of it.
    is_told: bool,
}

/// What a source burned while its chunk was away, and when that was told.
#[derive(Clone, Copy)]
struct Spent {
    heat: f64,
    away: i64,
    at: i64,
}

#[derive(Default)]
pub(crate) struct Heaters {
    loaded: HashMap<Pos, Loaded>,
    /// Something about them has changed.
    changed: BTreeSet<Pos>,
    wakes: BTreeSet<(i64, Pos)>,
    spent: HashMap<Pos, Spent>,
}

impl Heaters {
    /// The block entity has come, with its chunk or by a player.
    pub fn loaded(&mut self, p: Pos) {
        let new = Loaded {
            stage: Stage::New,
            wake: None,
            level: 0,
            is_told: false,
        };
        self.loaded.insert(p, new);
        self.changed.insert(p);
    }

    pub fn chunk_unloaded(&mut self, chunk: [i32; 2]) {
        let is_there = |p: &Pos| [p[0] >> 4, p[2] >> 4] == chunk;
        self.loaded.retain(|p, _| !is_there(p));
        self.changed.retain(|p| !is_there(p));
        self.wakes.retain(|(_, p)| !is_there(p));
    }

    /// There is no heater any more.
    pub fn forget(&mut self, p: Pos) {
        self.loaded.remove(&p);
        self.spent.remove(&p);
    }

    /// Its fuel, its dial or the redstone around it may be another one.
    pub fn changed(&mut self, p: Pos) {
        if self.loaded.contains_key(&p) {
            self.changed.insert(p);
        }
    }

    /// The same for all of them.
    pub fn all_changed(&mut self) {
        self.changed.extend(self.loaded.keys());
    }

    /// Whether `burn` is right for it. If not, its tank must not be moved to another tick.
    pub fn is_settled(&self, p: Pos) -> bool {
        let loaded = self.loaded.get(&p);
        loaded.is_some_and(|loaded| loaded.stage == Stage::Settled)
    }

    /// The room of the heater at `p` has come back.
    pub fn spent(&mut self, now: i64, p: Pos, heat: f64, away: i64) {
        // Too late: it has worked that out itself.
        if self.is_settled(p) {
            return;
        }
        let at = now;
        self.spent.insert(p, Spent { heat, away, at });
        self.changed(p);
    }

    /// Those to look at now, and whether something about them has changed.
    pub fn due(&mut self, now: i64) -> Vec<(Pos, bool)> {
        let changed = std::mem::take(&mut self.changed);
        let mut due: Vec<_> = changed.iter().map(|p| (*p, true)).collect();
        while let Some(&(at, p)) = self.wakes.first()
            && at <= now
        {
            self.wakes.pop_first();
            let counts = self.loaded.get(&p).is_some_and(|l| l.wake == Some(at));
            if counts && !changed.contains(&p) {
                due.push((p, false));
            }
        }
        self.spent.retain(|_, spent| now - spent.at <= PATIENCE);
        due
    }

    /// Its tank at `now`, `None` while that is not known. `is_away`: it belongs to a room that is
    /// not all there or has not been found.
    pub fn settle(
        &mut self,
        now: i64,
        p: Pos,
        is_away: bool,
        data: &HeaterData,
    ) -> Option<HeaterData> {
        let loaded = self.loaded.get_mut(&p)?;
        if !loaded.is_told {
            loaded.level = data.level();
        }
        if loaded.stage != Stage::Settled
            && let Some(spent) = self.spent.remove(&p)
        {
            loaded.stage = Stage::Settled;
            return Some(data.come_back(now, spent.heat, spent.away));
        }
        let until = match loaded.stage {
            Stage::New if is_away => Some(now + PATIENCE),
            Stage::Waits(until) if is_away && now < until => Some(until),
            _ => None,
        };
        if let Some(until) = until {
            loaded.stage = Stage::Waits(until);
            self.wake(p, Some(until));
            return None;
        }
        loaded.stage = Stage::Settled;
        Some(data.burn(now))
    }

    /// Looks at it again at that tick.
    pub fn wake(&mut self, p: Pos, at: Option<i64>) {
        let Some(loaded) = self.loaded.get_mut(&p) else {
            return;
        };
        if loaded.wake == at {
            return;
        }
        if let Some(old) = loaded.wake.take() {
            self.wakes.remove(&(old, p));
        }
        loaded.wake = at;
        self.wakes.extend(at.map(|at| (at, p)));
    }

    /// What its comparator reads. Returns whether that is news.
    pub fn set_level(&mut self, p: Pos, level: i32) -> bool {
        let Some(loaded) = self.loaded.get_mut(&p) else {
            return false;
        };
        let is_told = std::mem::replace(&mut loaded.is_told, true);
        std::mem::replace(&mut loaded.level, level) != level || !is_told
    }

    pub fn level(&self, p: Pos) -> i32 {
        self.loaded.get(&p).map_or(0, |loaded| loaded.level)
    }
}

#[cfg(test)]
mod tests {
    use super::super::burn::{CAPACITY, DIESEL};
    use super::*;

    const P: Pos = [5, 70, -5];

    fn full() -> HeaterData {
        HeaterData {
            fluid: Some("a:diesel".to_owned()),
            mb: f64::from(CAPACITY),
            per_mb: DIESEL,
            ..Default::default()
        }
    }

    fn new() -> Heaters {
        let mut heaters = Heaters::default();
        heaters.loaded(P);
        heaters
    }

    #[test]
    fn one_that_comes_is_looked_at_once() {
        let mut heaters = new();
        assert_eq!(heaters.due(1), [(P, true)]);
        assert_eq!(heaters.due(2), []);
        heaters.changed(P);
        heaters.changed([0, 0, 0]);
        assert_eq!(heaters.due(3), [(P, true)]);
    }

    #[test]
    fn one_without_a_room_burned_all_the_time() {
        let mut heaters = new();
        assert!(!heaters.is_settled(P));
        let data = heaters.settle(108_000, P, false, &full()).unwrap();
        assert_eq!((data.mb, data.since), (7000.0, 108_000));
        assert!(heaters.is_settled(P));
    }

    #[test]
    fn one_of_a_room_that_was_away_waits_for_it() {
        let mut heaters = new();
        heaters.due(100_000);
        assert_eq!(heaters.settle(100_000, P, true, &full()), None);
        assert!(!heaters.is_settled(P));
        // It was there for 1080 ticks, and away for the rest at a tenth of the heat.
        heaters.spent(100_010, P, 98_930.0 * 800.0, 98_930);
        assert_eq!(heaters.due(100_010), [(P, true)]);
        let data = heaters.settle(100_010, P, false, &full()).unwrap();
        let expected = 8000.0 - 98_930.0 / 1080.0 - 10.0;
        assert!((data.mb - expected).abs() < 1e-6, "{}", data.mb);
        assert!(heaters.is_settled(P));
        // It is not looked at again for having waited.
        heaters.wake(P, None);
        assert_eq!(heaters.due(200_000), []);
    }

    #[test]
    fn a_room_that_never_comes_back_is_not_waited_for_for_ever() {
        let mut heaters = new();
        heaters.due(1000);
        assert_eq!(heaters.settle(1000, P, true, &full()), None);
        // Something else in between does not start the wait anew.
        assert_eq!(heaters.settle(1500, P, true, &full()), None);
        assert_eq!(heaters.due(2199), []);
        assert_eq!(heaters.due(2200), [(P, false)]);
        let data = heaters.settle(2200, P, true, &full()).unwrap();
        assert_eq!(data, full().burn(2200));
        // What it is told then has been burned already.
        heaters.spent(2300, P, 1e9, 1000);
        heaters.changed(P);
        assert_eq!(heaters.settle(2300, P, false, &data), Some(data.burn(2300)));
    }

    #[test]
    fn a_room_that_is_no_more_is_not_waited_for() {
        let mut heaters = new();
        assert_eq!(heaters.settle(1000, P, true, &full()), None);
        assert_eq!(
            heaters.settle(1100, P, false, &full()),
            Some(full().burn(1100))
        );
    }

    #[test]
    fn the_room_may_be_faster_than_the_heater() {
        let mut heaters = Heaters::default();
        heaters.spent(1000, P, 0.0, 1000);
        heaters.loaded(P);
        let data = heaters.settle(1001, P, false, &full()).unwrap();
        assert_eq!(data.mb, 8000.0 - 1.0 / 108.0);
        // But what was told long ago is of another time.
        heaters.chunk_unloaded([0, -1]);
        heaters.spent(2000, P, 0.0, 1000);
        heaters.due(3201);
        heaters.loaded(P);
        assert_eq!(
            heaters.settle(3201, P, false, &full()),
            Some(full().burn(3201))
        );
    }

    #[test]
    fn it_wakes_at_the_last_tick_it_was_told() {
        let mut heaters = new();
        heaters.due(0);
        heaters.wake(P, Some(50));
        heaters.wake(P, Some(80));
        assert_eq!(heaters.due(79), []);
        assert_eq!(heaters.due(80), [(P, false)]);
        heaters.wake(P, Some(100));
        heaters.wake(P, Some(100));
        heaters.changed(P);
        // Both reasons are one look.
        assert_eq!(heaters.due(100), [(P, true)]);
    }

    #[test]
    fn a_heater_that_burns_down_wakes_at_every_level() {
        let mut heaters = new();
        let (mut now, mut data, mut looks) = (0, full(), 0);
        loop {
            data = heaters.settle(now, P, false, &data).unwrap();
            heaters.wake(P, data.next_look());
            looks += 1;
            let Some(next) = data.next_look() else { break };
            heaters.due(now);
            assert_eq!(heaters.due(next - 1), []);
            assert_eq!(heaters.due(next), [(P, false)]);
            now = next;
        }
        assert_eq!((looks, now, data.mb), (16, 864_000, 0.0));
    }

    #[test]
    fn a_chunk_takes_its_heaters_with_it() {
        let mut heaters = new();
        heaters.loaded([16, 70, 0]);
        heaters.wake(P, Some(10));
        heaters.chunk_unloaded([0, -1]);
        assert_eq!(heaters.due(20), [([16, 70, 0], true)]);
        assert!(!heaters.is_settled(P));
        assert_eq!(heaters.settle(20, P, false, &full()), None);
    }

    #[test]
    fn a_comparator_hears_only_news() {
        let mut heaters = new();
        // One that was placed before the heater has read an empty tank.
        assert_eq!(heaters.level(P), 0);
        heaters.settle(1, P, false, &full());
        assert_eq!(heaters.level(P), 15);
        assert!(heaters.set_level(P, 15));
        assert!(!heaters.set_level(P, 15));
        assert_eq!(heaters.level([0; 3]), 0);
        // A pipe has taken fuel out, and the next look finds that.
        let half = HeaterData {
            mb: 4000.0,
            ..full()
        };
        let half = heaters.settle(1, P, false, &half).unwrap();
        assert_eq!(half.level(), 8);
        assert!(heaters.set_level(P, half.level()));
        assert_eq!(heaters.level(P), 8);
    }
}
