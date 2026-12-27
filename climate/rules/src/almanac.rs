//! The weather of the past day by day, kept so that many places can be asked about it.

use crate::ambient::Moment;
use crate::calendar::{Journal, YEAR_TICKS};
use crate::crops::Piece;
use crate::search::FxMap;

/// Ticks of a day of the game, the step of the weather.
pub const DAY: i64 = 24_000;
/// What was before this is taken to have been like it.
const REACH: i64 = 5 * YEAR_TICKS;
/// Days kept: a little more than `REACH`.
const MOST: usize = 11_000;

/// Forgets nothing by itself: `changed` must be called after a change of the journal.
#[derive(Default)]
pub struct Almanac {
    days: FxMap<i64, Moment>,
}

impl Almanac {
    pub fn new() -> Self {
        Self::default()
    }

    /// The journal has changed.
    pub fn changed(&mut self) {
        self.days.clear();
    }

    /// The temperature of a place from `from` to `to`, by days; `temp` gives it for a moment.
    pub fn pieces(
        &mut self,
        journal: &Journal,
        from: i64,
        to: i64,
        temp: impl Fn(&Moment) -> f32,
    ) -> Vec<Piece> {
        let mut at = from.max(to.saturating_sub(REACH));
        let mut breaks = breaks(journal, at, to);
        breaks.reverse();
        let mut pieces = Vec::with_capacity(((to - at) / DAY + 2) as usize);
        loop {
            let day = at.div_euclid(DAY);
            let end = (day + 1) * DAY;
            let next = breaks.pop_if(|&mut tick| tick < end).unwrap_or(end);
            let moment = if next == end && (at == day * DAY || !is_broken(journal, day)) {
                self.day(journal, day)
            } else {
                // Its own part of the day only: the rest belongs to another weather.
                Moment::new(journal, at + (next - at) / 2, None)
            };
            pieces.push(Piece {
                from: if pieces.is_empty() { from } else { at },
                temp: temp(&moment),
            });
            at = next;
            if at >= to {
                return pieces;
            }
        }
    }

    fn day(&mut self, journal: &Journal, day: i64) -> Moment {
        if self.days.len() >= MOST {
            self.days.clear();
        }
        let moment = || Moment::new(journal, day * DAY + DAY / 2, None);
        *self.days.entry(day).or_insert_with(moment)
    }
}

fn is_broken(journal: &Journal, day: i64) -> bool {
    !breaks(journal, day * DAY, (day + 1) * DAY).is_empty()
}

/// Where the weather may change at once between `from` and `to`, in order.
fn breaks(journal: &Journal, from: i64, to: i64) -> Vec<i64> {
    let marks = journal.marks.iter().map(|mark| mark.tick);
    let events = journal.events.iter().flat_map(|e| [e.start, e.end]);
    let mut breaks: Vec<_> = marks
        .chain(events)
        .filter(|&tick| from < tick && tick < to)
        .collect();
    breaks.sort_unstable();
    breaks.dedup();
    breaks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ambient::{Constants, Place, Profile, Realm};
    use crate::calendar::{EventValues, Season};

    const PLAINS: Place = Place {
        realm: Realm::Seasonal,
        profile: Profile {
            mean: 11.0,
            season: 14.0,
            day: 5.0,
        },
        y: 64.0,
        depth_k: 0.0,
    };

    fn journal() -> Journal {
        Journal::new(0, YEAR_TICKS, Season::Spring)
    }

    fn outdoors(moment: &Moment) -> f32 {
        moment.outdoor(&Constants::default(), &PLAINS)
    }

    fn at(pieces: &[Piece], tick: i64) -> f32 {
        pieces.iter().rfind(|p| p.from <= tick).unwrap().temp
    }

    #[test]
    fn every_day_is_as_warm_as_its_middle() {
        let j = journal();
        let pieces = Almanac::new().pieces(&j, 30_000, 100_000, outdoors);
        let starts: Vec<_> = pieces.iter().map(|p| p.from).collect();
        assert_eq!(starts, [30_000, 48_000, 72_000, 96_000]);
        for (piece, middle) in pieces.iter().zip([36_000, 60_000, 84_000, 108_000]) {
            assert_eq!(piece.temp, outdoors(&Moment::new(&j, middle, None)));
        }
    }

    #[test]
    fn a_jump_of_the_season_does_not_change_what_was_before() {
        let (mut j, mut almanac) = (journal(), Almanac::new());
        let before = almanac.pieces(&j, 0, 60_000, outdoors);
        // The start of winter is as cold as that of spring.
        j.set_season(50_000, Season::Summer);
        almanac.changed();
        let after = almanac.pieces(&j, 0, 60_000, outdoors);
        for tick in [0, 30_000, 49_999] {
            assert!((at(&after, tick) - at(&before, tick)).abs() < 0.05);
        }
        assert!(at(&after, 50_000) > at(&before, 50_000) + 15.0);
        assert_eq!(after.iter().filter(|p| p.from == 50_000).count(), 1);
    }

    #[test]
    fn an_event_without_a_fade_starts_and_ends_on_its_tick() {
        let mut j = journal();
        let values = EventValues {
            temperature_offset: -20.0,
            precipitation: 1.0,
            wind: 1.0,
            year_speed: 1.0,
            fade_ticks: 0,
        };
        j.start_event(1000, "x:cold", "", values, 500);
        let pieces = Almanac::new().pieces(&j, 0, 24_000, outdoors);
        let starts: Vec<_> = pieces.iter().map(|p| p.from).collect();
        assert_eq!(starts, [0, 1000, 1500]);
        assert!(pieces[1].temp < pieces[0].temp - 19.0);
        assert!((pieces[2].temp - pieces[0].temp).abs() < 0.05);
    }

    #[test]
    fn a_very_long_time_is_cut_at_the_far_end() {
        let to = 7 * YEAR_TICKS;
        let pieces = Almanac::new().pieces(&journal(), 5, to, outdoors);
        assert_eq!(pieces[0].from, 5);
        assert!(pieces[1].from > to - REACH && pieces[1].from <= to - REACH + DAY);
        assert!(pieces.len() as i64 <= REACH / DAY + 1);
    }

    #[test]
    fn no_time_is_one_piece() {
        let pieces = Almanac::new().pieces(&journal(), 500, 500, outdoors);
        assert_eq!(pieces.len(), 1);
        assert_eq!(pieces[0].from, 500);
    }
}
