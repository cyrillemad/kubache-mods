//! How long the work of one level may go on in a tick.

use std::time::{Duration, Instant};

/// The kinds of steps, which take differently long.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Step {
    /// The temperature of a room.
    Room,
    /// A column with changed blocks, or the list of sources of a chunk.
    Change,
    /// The ground of a chunk.
    Ground,
    /// A section looked through for sources.
    Survey,
    /// The climate at the corner of a chunk.
    Corner,
    /// A piece of the search for rooms.
    Search,
    /// Where a plant stands.
    Plant,
    /// The snow of a column, or the data of a chunk about it.
    Cover,
}

/// Asked before every step. The first one is always free, so that a level gets on even without
/// time; any other must fit into the time left if it takes as long as the last of its kind.
pub(crate) struct Clock {
    pub end: Instant,
    has_begun: bool,
    running: Option<(Step, Instant)>,
    /// How long the last step of each kind took in this tick. A slow one counts no longer.
    took: [Duration; 8],
}

impl Clock {
    pub fn new(start: Instant, time: Duration) -> Self {
        Clock {
            end: start + time,
            has_begun: false,
            running: None,
            took: [Duration::ZERO; 8],
        }
    }

    pub fn go(&mut self, step: Step, until: Instant) -> bool {
        self.go_at(step, until, Instant::now())
    }

    /// `go` for steps that are done some time in any case: they never take the free step.
    pub fn spare(&mut self, step: Step, until: Instant) -> bool {
        self.fits_at(step, until, Instant::now())
    }

    fn go_at(&mut self, step: Step, until: Instant, now: Instant) -> bool {
        if self.has_begun {
            return self.fits_at(step, until, now);
        }
        self.stop(now);
        self.has_begun = true;
        self.running = Some((step, now));
        true
    }

    fn fits_at(&mut self, step: Step, until: Instant, now: Instant) -> bool {
        self.stop(now);
        let fits = now < until && now + self.took[step as usize] <= until;
        if fits {
            self.running = Some((step, now));
        }
        fits
    }

    fn stop(&mut self, now: Instant) {
        if let Some((step, since)) = self.running.take() {
            self.took[step as usize] = now.saturating_duration_since(since);
        }
    }

    /// The middle of the time that is left.
    pub fn half(&self) -> Instant {
        self.half_at(Instant::now())
    }

    fn half_at(&self, now: Instant) -> Instant {
        now + self.end.saturating_duration_since(now) / 2
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::turns::Turns;

    const LIMIT: Duration = us(500);

    const fn us(n: u64) -> Duration {
        Duration::from_micros(n)
    }

    /// Does steps of one kind until the clock says no; their number and when the last one ends.
    fn run(clock: &mut Clock, step: Step, cost: Duration, start: Instant) -> (u32, Instant) {
        let (mut now, mut steps) = (start, 0);
        while clock.go_at(step, clock.end, now) {
            now += cost;
            steps += 1;
            assert!(steps < 10_000);
        }
        (steps, now)
    }

    #[test]
    fn steps_stop_before_the_limit() {
        for cost in [1, 45, 170, 249, 251, 400] {
            let start = Instant::now();
            let mut clock = Clock::new(start, LIMIT);
            let (steps, end) = run(&mut clock, Step::Search, us(cost), start);
            assert!(end - start <= LIMIT, "{cost} us: {:?}", end - start);
            assert_eq!(u64::from(steps), 500 / cost);
        }
    }

    #[test]
    fn the_first_step_is_free() {
        for (time, cost) in [(us(0), us(45)), (LIMIT, us(3000))] {
            let start = Instant::now();
            let mut clock = Clock::new(start, time);
            assert_eq!(run(&mut clock, Step::Search, cost, start).0, 1);
        }
    }

    #[test]
    fn a_slow_step_holds_up_only_its_kind_and_only_this_tick() {
        let start = Instant::now();
        let mut clock = Clock::new(start, LIMIT);
        assert!(clock.go_at(Step::Survey, clock.end, start));
        let now = start + us(300);
        assert!(!clock.go_at(Step::Survey, clock.end, now));
        assert!(clock.go_at(Step::Search, clock.end, now));
        let mut next = Clock::new(now, LIMIT);
        let (steps, _) = run(&mut next, Step::Survey, us(50), now);
        assert_eq!(steps, 10);
    }

    #[test]
    fn spare_steps_leave_the_free_one_to_others() {
        let start = Instant::now();
        let mut clock = Clock::new(start, Duration::ZERO);
        assert!(!clock.fits_at(Step::Room, clock.end, start));
        assert!(clock.go_at(Step::Search, clock.end, start));
        assert!(!clock.go_at(Step::Search, clock.end, start));
    }

    #[test]
    fn a_share_is_half_of_what_is_left() {
        let start = Instant::now();
        let clock = Clock::new(start, LIMIT);
        assert_eq!(clock.half_at(start + us(100)) - start, us(300));
        let late = start + us(700);
        assert_eq!(clock.half_at(late), late);
    }

    #[test]
    fn levels_together_stay_within_the_limit_but_for_their_free_steps() {
        let mut turns = Turns::default();
        let cost = us(45);
        let mut steps = [0; 3];
        for _ in 0..30 {
            turns.start(LIMIT);
            let start = Instant::now();
            let mut now = start;
            for (i, level) in ["a", "b", "c"].into_iter().enumerate() {
                let mut clock = Clock::new(now, turns.time_for(level));
                let (done, end) = run(&mut clock, Step::Search, cost, now);
                assert!(done >= 1);
                steps[i] += done;
                turns.done(level, end - now, false);
                now = end;
            }
            assert!(now - start <= LIMIT + cost * 2, "{:?}", now - start);
        }
        // Ten ticks of its own for each, with at least 9 steps: the two free ones of the others
        // come off. And its free step in the other twenty.
        assert!(steps.iter().all(|n| *n >= 10 * 9 + 20 - 10), "{steps:?}");
    }

    #[test]
    fn real_steps_stop_at_a_real_limit() {
        let mut best = Duration::MAX;
        for _ in 0..20 {
            let start = Instant::now();
            let mut clock = Clock::new(start, LIMIT);
            let mut steps = 0;
            while clock.go(Step::Search, clock.end) {
                let begun = Instant::now();
                while begun.elapsed() < us(40) {}
                steps += 1;
            }
            assert!(steps >= 1);
            best = best.min(start.elapsed());
        }
        // The best of many: the machine may be busy.
        assert!(best <= LIMIT + us(20), "{best:?}");
    }
}
