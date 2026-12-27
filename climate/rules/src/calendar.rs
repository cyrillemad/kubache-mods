//! The year, its journal and climate events. Time is the Overworld's `game_time`.
//!
//! Time before the first mark counts as the tick of that mark. Every query is allocation-free.

/// 20 ticks per second.
pub const TICKS_PER_REAL_HOUR: i64 = 72_000;
/// Thirty real days.
pub const YEAR_TICKS: i64 = 51_840_000;

pub const TICKS_PER_REAL_DAY: i64 = 24 * TICKS_PER_REAL_HOUR;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Season {
    Spring,
    Summer,
    Autumn,
    Winter,
}

impl Season {
    pub const ALL: [Season; 4] = [
        Season::Spring,
        Season::Summer,
        Season::Autumn,
        Season::Winter,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Season::Spring => "spring",
            Season::Summer => "summer",
            Season::Autumn => "autumn",
            Season::Winter => "winter",
        }
    }

    pub fn by_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|season| season.name() == name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EventValues {
    pub temperature_offset: f32,
    pub precipitation: f32,
    pub wind: f32,
    pub year_speed: f64,
    pub fade_ticks: i64,
}

/// An event keeps a copy of its numbers, so editing a datapack does not change the past.
#[derive(Clone, Debug, PartialEq)]
pub struct EventRecord {
    pub id: String,
    pub name: String,
    pub start: i64,
    pub end: i64,
    pub values: EventValues,
}

impl EventRecord {
    fn is_active(&self, tick: i64) -> bool {
        self.start <= tick && tick < self.end
    }

    /// How much of the event applies at an active `tick`, 0..=1.
    fn strength(&self, tick: i64) -> f32 {
        let fade = self.values.fade_ticks;
        if fade <= 0 {
            return 1.0;
        }
        let edge = (tick - self.start).min(self.end - tick);
        (edge as f64 / fade as f64).min(1.0) as f32
    }
}

/// From `tick` the year was at `phase` and ran at the manual `speed`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct YearMark {
    pub tick: i64,
    pub phase: f64,
    pub speed: f64,
    pub year_ticks: i64,
}

/// Marks are in tick order. Changes are made at the current tick, never in the past: one dated
/// before the last mark lands on that mark's tick.
#[derive(Clone, Debug, PartialEq)]
pub struct Journal {
    pub marks: Vec<YearMark>,
    pub events: Vec<EventRecord>,
}

impl Journal {
    pub fn new(now: i64, year_ticks: i64, start: Season) -> Self {
        Journal {
            marks: vec![YearMark {
                tick: now,
                phase: start_phase(start),
                speed: 1.0,
                year_ticks: year_ticks.max(1),
            }],
            events: Vec::new(),
        }
    }

    /// Part of the year passed, 0..1; 0 is the start of spring.
    pub fn phase_at(&self, tick: i64) -> f64 {
        let mark = self.mark_at(tick);
        let ran = self.year_speed_ticks(mark.tick, tick);
        let phase = (mark.phase + mark.speed * ran / mark.year_ticks as f64).rem_euclid(1.0);
        // NaN (huge speeds that overflow, a broken saved mark) and the 1.0 that `rem_euclid` gives
        // for a tiny negative saved phase both become 0.
        if phase < 1.0 { phase } else { 0.0 }
    }

    pub fn season_at(&self, tick: i64) -> Season {
        match (self.phase_at(tick) * 4.0) as u32 {
            0 => Season::Spring,
            1 => Season::Summer,
            2 => Season::Autumn,
            _ => Season::Winter,
        }
    }

    /// (day from 1, days in the season), in real days at speed 1.
    pub fn day_of_season(&self, tick: i64) -> (u32, u32) {
        let days = self.mark_at(tick).year_ticks as f64 / 4.0 / TICKS_PER_REAL_DAY as f64;
        let total = (days.ceil() as u32).max(1);
        // The margin keeps a day that starts exactly at `tick` from rounding down.
        let passed = (self.phase_at(tick) * 4.0).fract() * days + 1e-6;
        ((passed as u32).saturating_add(1).min(total), total)
    }

    /// Jumps to the start of `season`.
    pub fn set_season(&mut self, now: i64, season: Season) {
        self.record(now, |mark| mark.phase = start_phase(season));
    }

    pub fn set_speed(&mut self, now: i64, speed: f64) {
        self.record(now, |mark| mark.speed = usable_speed(speed));
    }

    pub fn set_year_ticks(&mut self, now: i64, year_ticks: i64) {
        let year_ticks = year_ticks.max(1);
        if self.mark_at(self.not_before_last(now)).year_ticks != year_ticks {
            self.record(now, |mark| mark.year_ticks = year_ticks);
        }
    }

    /// `false` if an event with this id is already running.
    pub fn start_event(
        &mut self,
        now: i64,
        id: &str,
        name: &str,
        mut values: EventValues,
        duration: i64,
    ) -> bool {
        let now = self.not_before_last(now);
        if self.active_events(now).any(|event| event.id == id) {
            return false;
        }
        values.year_speed = usable_speed(values.year_speed);
        // A mark here keeps later phase queries from integrating the time before this event.
        if values.year_speed != 1.0 {
            self.record(now, |_| {});
        }
        self.events.push(EventRecord {
            id: id.to_owned(),
            name: name.to_owned(),
            start: now,
            end: now.saturating_add(duration.max(0)),
            values,
        });
        true
    }

    /// Fades the running event out from its present strength; `false` if none is running.
    pub fn stop_event(&mut self, now: i64, id: &str) -> bool {
        let Some(event) = self
            .events
            .iter_mut()
            .find(|event| event.id == id && event.is_active(now))
        else {
            return false;
        };
        // strength(now) * fade_ticks, in whole ticks so that a fade-out keeps its end exactly.
        let left = (now - event.start)
            .min(event.end - now)
            .min(event.values.fade_ticks)
            .max(0);
        event.end = now + left;
        true
    }

    pub fn active_events(&self, tick: i64) -> impl Iterator<Item = &EventRecord> {
        self.events
            .iter()
            .filter(move |event| event.is_active(tick))
    }

    /// Sum over the running events.
    pub fn temperature_offset_at(&self, tick: i64) -> f32 {
        self.active_events(tick)
            .map(|event| event.values.temperature_offset * event.strength(tick))
            .fold(0.0, |sum, offset| sum + offset)
    }

    /// Product over the running events.
    pub fn precipitation_at(&self, tick: i64) -> f32 {
        self.multiplier_at(tick, |values| values.precipitation)
    }

    /// Product over the running events.
    pub fn wind_at(&self, tick: i64) -> f32 {
        self.multiplier_at(tick, |values| values.wind)
    }

    fn multiplier_at(&self, tick: i64, of: impl Fn(&EventValues) -> f32) -> f32 {
        self.active_events(tick)
            .map(|event| 1.0 + (of(&event.values) - 1.0) * event.strength(tick))
            .product()
    }

    /// The last mark at or before `tick`, else the first one.
    fn mark_at(&self, tick: i64) -> YearMark {
        let after = self.marks.partition_point(|mark| mark.tick <= tick);
        let default = YearMark {
            tick: 0,
            phase: 0.0,
            speed: 1.0,
            year_ticks: YEAR_TICKS,
        };
        *self.marks.get(after.saturating_sub(1)).unwrap_or(&default)
    }

    /// Ticks from `from` to `to`, each weighted by the year speed of the events running then.
    fn year_speed_ticks(&self, from: i64, to: i64) -> f64 {
        let mut at = from;
        let mut sum = 0.0;
        while at < to {
            let mut next = to;
            let mut speed = 1.0;
            for event in self.events.iter().filter(|e| e.values.year_speed != 1.0) {
                if event.start > at {
                    next = next.min(event.start);
                } else if event.end > at {
                    next = next.min(event.end);
                    speed *= event.values.year_speed.max(0.0);
                }
            }
            sum += (next - at) as f64 * speed;
            at = next;
        }
        sum
    }

    fn not_before_last(&self, now: i64) -> i64 {
        self.marks.last().map_or(now, |last| now.max(last.tick))
    }

    /// Writes a mark at `now` that continues the phase, after `change`.
    fn record(&mut self, now: i64, change: impl FnOnce(&mut YearMark)) {
        let now = self.not_before_last(now);
        let mut mark = YearMark {
            tick: now,
            phase: self.phase_at(now),
            ..self.mark_at(now)
        };
        change(&mut mark);
        match self.marks.last_mut() {
            Some(last) if last.tick == now => *last = mark,
            _ => self.marks.push(mark),
        }
    }
}

/// Speeds enter the journal finite and not negative, so what is saved is too.
fn usable_speed(speed: f64) -> f64 {
    if speed.is_finite() {
        speed.max(0.0)
    } else {
        0.0
    }
}

fn start_phase(season: Season) -> f64 {
    f64::from(season as u8) / 4.0
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: i64 = TICKS_PER_REAL_HOUR;

    fn cold() -> EventValues {
        EventValues {
            temperature_offset: -8.0,
            precipitation: 1.5,
            wind: 1.3,
            year_speed: 1.0,
            fade_ticks: 6 * H,
        }
    }

    #[test]
    fn a_year_is_thirty_real_days() {
        let j = Journal::new(1000, YEAR_TICKS, Season::Spring);
        assert_eq!(YEAR_TICKS, 30 * 24 * H);
        assert_eq!(j.season_at(1000), Season::Spring);
        assert_eq!(j.season_at(1000 + YEAR_TICKS / 4), Season::Summer);
        assert!((j.phase_at(1000 + YEAR_TICKS * 7 / 8) - 0.875).abs() < 1e-9);
        assert!(j.phase_at(1000 + YEAR_TICKS).abs() < 1e-9);
        assert_eq!(j.day_of_season(1000), (1, 8));
        assert_eq!(j.day_of_season(1000 + 7 * 24 * H), (8, 8));
    }

    #[test]
    fn the_last_day_ends_with_the_season() {
        // A season of 7.5 days, and one of 8.
        for year in [YEAR_TICKS, 32 * 24 * H] {
            let j = Journal::new(1000, year, Season::Spring);
            for quarter in 1..=8 {
                let end = 1000 + year / 4 * quarter;
                for before in [1, 2, 20] {
                    assert_eq!(
                        j.day_of_season(end - before),
                        (8, 8),
                        "{quarter} - {before}"
                    );
                }
                assert_eq!(j.day_of_season(end), (1, 8), "{quarter}");
                assert_ne!(j.season_at(end - 1), j.season_at(end));
            }
        }
    }

    #[test]
    fn days_go_by_faster_during_a_year_speed_event() {
        let mut j = Journal::new(0, YEAR_TICKS, Season::Spring);
        let fast = EventValues {
            year_speed: 3.0,
            ..cold()
        };
        j.start_event(0, "x:fast", "", fast, 48 * H);
        assert_eq!(j.day_of_season(8 * H - 20), (1, 8));
        assert_eq!(j.day_of_season(8 * H), (2, 8));
        assert_eq!(j.day_of_season(48 * H), (7, 8));
        // 144 of the 180 hours of spring are over; the rest goes by at the usual speed.
        let summer = (48 + 36) * H;
        assert_eq!(j.day_of_season(summer - 20), (8, 8));
        assert_eq!(j.season_at(summer - 20), Season::Spring);
        assert_eq!(j.day_of_season(summer), (1, 8));
        assert_eq!(j.season_at(summer), Season::Summer);
    }

    #[test]
    fn changes_do_not_rewrite_the_past() {
        let mut j = Journal::new(0, YEAR_TICKS, Season::Spring);
        let before = j.phase_at(50 * H);
        j.set_speed(100 * H, 2.0);
        j.set_season(200 * H, Season::Winter);
        assert_eq!(j.phase_at(50 * H), before);
        assert!((j.phase_at(150 * H) - (100.0 + 100.0) / 720.0).abs() < 1e-9);
        assert_eq!(j.season_at(200 * H), Season::Winter);
    }

    #[test]
    fn an_event_that_stops_the_year_gives_the_manual_speed_back() {
        let mut j = Journal::new(0, YEAR_TICKS, Season::Spring);
        j.set_speed(0, 2.0);
        let hold = EventValues {
            year_speed: 0.0,
            ..cold()
        };
        j.start_event(10 * H, "x:hold", "", hold, 5 * H);
        assert_eq!(j.phase_at(10 * H), j.phase_at(15 * H));
        assert!((j.phase_at(16 * H) - j.phase_at(15 * H) - 2.0 / 720.0).abs() < 1e-9);
    }

    #[test]
    fn events_fade_add_up_and_stop_smoothly() {
        let mut j = Journal::new(0, YEAR_TICKS, Season::Spring);
        assert!(j.start_event(0, "a:cold", "", cold(), 72 * H));
        assert!(!j.start_event(H, "a:cold", "", cold(), 72 * H));
        assert_eq!(j.temperature_offset_at(3 * H), -4.0);
        assert_eq!(j.temperature_offset_at(36 * H), -8.0);
        assert_eq!(j.precipitation_at(36 * H), 1.5);
        j.start_event(12 * H, "b:cold", "", cold(), 72 * H);
        assert_eq!(j.temperature_offset_at(36 * H), -16.0);
        assert!(j.stop_event(40 * H, "a:cold") && j.stop_event(40 * H, "b:cold"));
        assert_eq!(j.temperature_offset_at(36 * H), -16.0);
        assert_eq!(j.temperature_offset_at(40 * H), -16.0);
        assert_eq!(j.temperature_offset_at(43 * H), -8.0);
        assert_eq!(j.temperature_offset_at(46 * H), 0.0);
    }

    #[test]
    fn a_new_year_length_keeps_the_phase() {
        let mut j = Journal::new(0, YEAR_TICKS, Season::Spring);
        j.set_year_ticks(100 * H, YEAR_TICKS / 2);
        assert!((j.phase_at(100 * H) - 100.0 / 720.0).abs() < 1e-9);
        assert!((j.phase_at(136 * H) - (100.0 / 720.0 + 0.1)).abs() < 1e-9);
    }

    #[test]
    fn year_speed_holds_from_start_to_end_without_fading() {
        let mut j = Journal::new(0, YEAR_TICKS, Season::Spring);
        let fast = EventValues {
            year_speed: 3.0,
            ..cold()
        };
        j.start_event(10 * H, "x:fast", "", fast, 20 * H);
        let at = |hours: i64| j.phase_at(hours * H) * 720.0;
        assert!((at(10) - 10.0).abs() < 1e-9);
        assert!((at(11) - 13.0).abs() < 1e-9);
        assert!((at(30) - 70.0).abs() < 1e-9);
        assert!((at(31) - 71.0).abs() < 1e-9);
    }

    #[test]
    fn stopping_during_a_fade_keeps_the_past_and_does_not_jump() {
        let hold = EventValues {
            year_speed: 0.5,
            ..cold()
        };
        // In the fade-in, in the fade-out, and in an event too short to reach full strength.
        for (duration, stop) in [(72, 2), (72, 69), (8, 3), (8, 6)] {
            let mut j = Journal::new(0, YEAR_TICKS, Season::Spring);
            j.start_event(0, "x:a", "", hold, duration * H);
            let old = j.clone();
            assert!(j.stop_event(stop * H, "x:a"));
            for tick in (0..=stop * H).step_by(H as usize / 4) {
                assert_eq!(j.phase_at(tick), old.phase_at(tick));
                assert_eq!(
                    j.temperature_offset_at(tick),
                    old.temperature_offset_at(tick)
                );
                assert_eq!(j.precipitation_at(tick), old.precipitation_at(tick));
                assert_eq!(j.wind_at(tick), old.wind_at(tick));
            }
            let now = stop * H;
            let step = j.temperature_offset_at(now + 1) - j.temperature_offset_at(now);
            assert!(
                step.abs() < 1e-3,
                "{duration} h stopped at {stop} h: {step}"
            );
            assert!(j.phase_at(now + 1) - j.phase_at(now) < 1e-6);
            assert_eq!(j.temperature_offset_at(now + 6 * H), 0.0);
        }
    }

    #[test]
    fn the_day_stays_within_the_season_for_any_year_and_speed() {
        // Real days in a year, and the days a season then counts.
        let years = [
            (1e-9, 1),
            (0.5, 1),
            (4.0, 1),
            (7.0, 2),
            (28.0, 7),
            (30.0, 8),
            (365.0, 92),
            (1e12, u32::MAX),
        ];
        for (days, expected) in years {
            let year = ((days * TICKS_PER_REAL_DAY as f64) as i64).max(1);
            for speed in [0.0, 0.3, 1.0, 1000.0] {
                let mut j = Journal::new(0, year, Season::Spring);
                j.set_speed(0, speed);
                for part in 0..=400 {
                    let tick = (year as f64 / 400.0 * f64::from(part)) as i64;
                    let (day, total) = j.day_of_season(tick);
                    assert_eq!(total, expected, "{days} days");
                    assert!((1..=total).contains(&day), "{day} of {total}");
                }
            }
        }
    }

    #[test]
    fn stopping_at_the_start_or_twice_is_harmless() {
        let mut j = Journal::new(0, YEAR_TICKS, Season::Spring);
        assert!(!j.stop_event(0, "x:a"));
        j.start_event(H, "x:a", "", cold(), 72 * H);
        assert!(j.stop_event(H, "x:a"));
        assert_eq!(j.active_events(H).count(), 0);
        assert!(j.start_event(H, "x:a", "", cold(), 72 * H));
        assert!(j.stop_event(20 * H, "x:a"));
        assert!(j.stop_event(23 * H, "x:a"));
        assert_eq!(j.temperature_offset_at(23 * H), -4.0);
        assert!(!j.stop_event(26 * H, "x:a"));
    }

    #[test]
    fn a_change_during_a_year_speed_event_keeps_the_phase() {
        let mut j = Journal::new(0, YEAR_TICKS, Season::Spring);
        let fast = EventValues {
            year_speed: 3.0,
            ..cold()
        };
        j.start_event(0, "x:fast", "", fast, 20 * H);
        j.set_speed(5 * H, 2.0);
        assert!((j.phase_at(5 * H) - 15.0 / 720.0).abs() < 1e-9);
        assert!((j.phase_at(10 * H) - 45.0 / 720.0).abs() < 1e-9);
        j.set_year_ticks(10 * H, YEAR_TICKS / 2);
        assert!((j.phase_at(10 * H) - 45.0 / 720.0).abs() < 1e-9);
        assert!((j.phase_at(20 * H) - 165.0 / 720.0).abs() < 1e-9);
        assert!((j.phase_at(21 * H) - 169.0 / 720.0).abs() < 1e-9);
    }

    #[test]
    fn the_phase_stays_in_range_for_years() {
        let mut j = Journal::new(500, YEAR_TICKS, Season::Winter);
        j.set_speed(700, 0.3);
        for tick in [0, 499, 500, 701, 100 * YEAR_TICKS + 1, i64::MAX / 2] {
            let phase = j.phase_at(tick);
            assert!((0.0..1.0).contains(&phase), "{tick}: {phase}");
        }
        // Time before the first mark counts as the first mark.
        assert_eq!(j.phase_at(0), 0.75);
    }

    #[test]
    fn an_unchanged_year_length_is_not_recorded() {
        let mut j = Journal::new(0, YEAR_TICKS, Season::Spring);
        let old = j.clone();
        j.set_year_ticks(100 * H, YEAR_TICKS);
        assert_eq!(j, old);
    }

    #[test]
    fn overlapping_events_multiply() {
        let mut j = Journal::new(0, YEAR_TICKS, Season::Spring);
        j.start_event(0, "a:cold", "", cold(), 72 * H);
        assert!((j.wind_at(3 * H) - 1.15).abs() < 1e-6);
        j.start_event(12 * H, "b:cold", "", cold(), 72 * H);
        assert_eq!(j.precipitation_at(36 * H), 2.25);

        let mut j = Journal::new(0, YEAR_TICKS, Season::Spring);
        for (id, year_speed) in [("x:two", 2.0), ("x:three", 3.0)] {
            let values = EventValues {
                year_speed,
                ..cold()
            };
            j.start_event(0, id, "", values, 20 * H);
        }
        assert!((j.phase_at(10 * H) - 60.0 / 720.0).abs() < 1e-9);
    }

    #[test]
    fn a_stopped_year_speed_event_holds_until_its_new_end() {
        let mut j = Journal::new(0, YEAR_TICKS, Season::Spring);
        j.set_speed(0, 2.0);
        let fast = EventValues {
            year_speed: 3.0,
            ..cold()
        };
        j.start_event(0, "x:fast", "", fast, 72 * H);
        assert!(j.stop_event(20 * H, "x:fast"));
        let at = |hours: i64| j.phase_at(hours * H) * 720.0;
        assert!((at(26) - 26.0 * 6.0).abs() < 1e-9);
        assert!((at(27) - (26.0 * 6.0 + 2.0)).abs() < 1e-9);
    }

    #[test]
    fn an_event_without_a_fade_is_full_for_its_whole_term() {
        let mut j = Journal::new(0, YEAR_TICKS, Season::Spring);
        let sudden = EventValues {
            fade_ticks: 0,
            ..cold()
        };
        j.start_event(H, "x:a", "", sudden, H);
        assert_eq!(j.temperature_offset_at(H - 1), 0.0);
        assert_eq!(j.temperature_offset_at(H), -8.0);
        assert_eq!(j.temperature_offset_at(2 * H - 1), -8.0);
        assert_eq!(j.temperature_offset_at(2 * H), 0.0);
    }

    #[test]
    fn a_non_finite_speed_stops_the_year() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut j = Journal::new(0, YEAR_TICKS, Season::Summer);
            j.set_speed(0, bad);
            assert_eq!(j.marks[0].speed, 0.0, "{bad}");
            assert_eq!(j.phase_at(10 * H), 0.25, "{bad}");

            let mut j = Journal::new(0, YEAR_TICKS, Season::Summer);
            let values = EventValues {
                year_speed: bad,
                ..cold()
            };
            j.start_event(0, "x:a", "", values, 20 * H);
            assert_eq!(j.events[0].values.year_speed, 0.0, "{bad}");
            assert_eq!(j.phase_at(10 * H), 0.25, "{bad}");
        }
    }

    #[test]
    fn a_change_dated_before_the_last_mark_lands_on_it() {
        let mut j = Journal::new(0, YEAR_TICKS, Season::Spring);
        j.set_year_ticks(100 * H, YEAR_TICKS / 2);
        j.set_speed(50 * H, 2.0);
        // Differs from the last mark, though not from the mark in force at 60 h.
        j.set_year_ticks(60 * H, YEAR_TICKS);
        assert!(j.marks.is_sorted_by_key(|mark| mark.tick));
        assert_eq!(j.marks.len(), 2);
        let last = j.marks[1];
        assert_eq!(
            (last.tick, last.speed, last.year_ticks),
            (100 * H, 2.0, YEAR_TICKS)
        );
        assert!((last.phase - 100.0 / 720.0).abs() < 1e-9);
    }

    #[test]
    fn an_event_dated_before_the_last_mark_starts_with_its_mark() {
        let mut j = Journal::new(0, YEAR_TICKS, Season::Spring);
        j.set_speed(100 * H, 2.0);
        let fast = EventValues {
            year_speed: 3.0,
            ..cold()
        };
        assert!(j.start_event(50 * H, "x:fast", "", fast, 20 * H));
        assert_eq!((j.events[0].start, j.events[0].end), (100 * H, 120 * H));
        assert_eq!(j.marks.last().map(|mark| mark.tick), Some(100 * H));
        assert!(!j.start_event(60 * H, "x:fast", "", fast, 20 * H));
        assert!((j.phase_at(120 * H) - 220.0 / 720.0).abs() < 1e-9);
    }
}
