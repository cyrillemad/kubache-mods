//! Temperature outdoors and underground, °C: a formula of the journal and the place.

use std::f64::consts::TAU;

use crate::calendar::{Journal, Season};

const DAY_TICKS: i64 = 24_000;
const MIDNIGHT: i64 = 18_000;
const MIDWINTER_PHASE: f64 = 0.875;

/// A biome's climate: the yearly mean and the amplitudes of the year and of the day.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Profile {
    pub mean: f32,
    pub season: f32,
    pub day: f32,
}

impl Profile {
    /// `self` at `t` = 0, `other` at 1.
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let mix = |a: f32, b: f32| a * (1.0 - t) + b * t;
        Profile {
            mean: mix(self.mean, other.mean),
            season: mix(self.season, other.season),
            day: mix(self.day, other.day),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Constants {
    /// Temperature of the deep ground.
    pub underground: f32,
    /// Blocks below ground level at which the surface is no longer felt.
    pub depth_blocks: f32,
    /// Height above which it gets colder.
    pub altitude_from: f32,
    pub blocks_per_degree: f32,
}

impl Default for Constants {
    fn default() -> Self {
        Constants {
            underground: 8.0,
            depth_blocks: 24.0,
            altitude_from: 80.0,
            blocks_per_degree: 12.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Realm {
    Seasonal,
    /// A dimension with one temperature everywhere and always.
    Constant(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub realm: Realm,
    pub profile: Profile,
    pub y: f32,
    /// From `depth_factor`.
    pub depth_k: f32,
}

/// Share of the deep-ground temperature, 0..=1. Under the open sky it is always 0.
pub fn depth_factor(c: &Constants, blocks_below_ground: f32, open_sky: bool) -> f32 {
    if open_sky || blocks_below_ground <= 0.0 {
        return 0.0;
    }
    let x = (blocks_below_ground / c.depth_blocks).min(1.0);
    x * x * (3.0 - 2.0 * x)
}

/// What the weather everywhere depends on at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moment {
    /// Of the amplitudes of the year and of the day: 1 in midwinter and at midnight.
    year: f32,
    night: f32,
    /// Of the running events.
    offset: f32,
}

impl Moment {
    /// `day_time` is the world clock in ticks; `None` gives the mean over a day.
    pub fn new(j: &Journal, tick: i64, day_time: Option<i64>) -> Self {
        let night = day_time.map_or(0.0, |time| {
            let since_midnight = time.rem_euclid(DAY_TICKS) - MIDNIGHT;
            (TAU * since_midnight as f64 / DAY_TICKS as f64).cos() as f32
        });
        Moment {
            year: (TAU * (j.phase_at(tick) - MIDWINTER_PHASE)).cos() as f32,
            night,
            offset: j.temperature_offset_at(tick),
        }
    }

    /// The mean over a day in the middle of a season without events.
    pub fn of_season(season: Season) -> Self {
        let phase = (f64::from(season as u8) + 0.5) / 4.0;
        Moment {
            year: (TAU * (phase - MIDWINTER_PHASE)).cos() as f32,
            night: 0.0,
            offset: 0.0,
        }
    }

    /// The mean over a day, from `day_parts`.
    pub fn of_day([year, offset]: [f32; 2]) -> Self {
        Moment {
            year,
            night: 0.0,
            offset,
        }
    }

    /// The course of the year, 1 in midwinter and −1 in midsummer, and what the events add.
    pub fn day_parts(&self) -> [f32; 2] {
        [self.year, self.offset]
    }

    pub fn outdoor(&self, c: &Constants, place: &Place) -> f32 {
        if let Realm::Constant(temperature) = place.realm {
            return temperature;
        }
        let Profile { mean, season, day } = place.profile;
        let height = (place.y - c.altitude_from).max(0.0) / c.blocks_per_degree;
        let surface = mean - season * self.year - day * self.night - height + self.offset;
        (1.0 - place.depth_k) * surface + place.depth_k * c.underground
    }
}

/// See `Moment`.
pub fn outdoor(c: &Constants, j: &Journal, place: &Place, tick: i64, day_time: Option<i64>) -> f32 {
    Moment::new(j, tick, day_time).outdoor(c, place)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::{EventValues, Journal, Season, TICKS_PER_REAL_HOUR, YEAR_TICKS};

    const SNOWY: Profile = profile(-8.0, 10.0, 4.0);
    const COOL: Profile = profile(5.0, 13.0, 5.0);
    const TEMPERATE: Profile = profile(11.0, 14.0, 5.0);
    const JUNGLE: Profile = profile(26.0, 3.0, 4.0);
    const ARID: Profile = profile(28.0, 6.0, 10.0);
    const SUMMER: i64 = YEAR_TICKS * 3 / 8;
    const WINTER: i64 = YEAR_TICKS * 7 / 8;

    const fn profile(mean: f32, season: f32, day: f32) -> Profile {
        Profile { mean, season, day }
    }

    fn surface(profile: Profile) -> Place {
        Place {
            realm: Realm::Seasonal,
            profile,
            y: 64.0,
            depth_k: 0.0,
        }
    }

    fn journal() -> Journal {
        Journal::new(0, YEAR_TICKS, Season::Spring)
    }

    /// A journal with a -8 event at full strength at `WINTER`.
    fn cold_winter() -> Journal {
        let mut j = journal();
        let values = EventValues {
            temperature_offset: -8.0,
            precipitation: 1.0,
            wind: 1.0,
            year_speed: 1.0,
            fade_ticks: 6 * TICKS_PER_REAL_HOUR,
        };
        let start = WINTER - 36 * TICKS_PER_REAL_HOUR;
        j.start_event(start, "x:cold", "", values, 72 * TICKS_PER_REAL_HOUR);
        j
    }

    fn at(j: &Journal, place: Place, tick: i64, day_time: Option<i64>) -> f32 {
        outdoor(&Constants::default(), j, &place, tick, day_time)
    }

    #[track_caller]
    fn near(got: f32, want: f32) {
        assert!((got - want).abs() < 0.05, "{got}, want {want}");
    }

    #[test]
    fn a_season_is_as_its_middle_day() {
        let j = journal();
        for (i, season) in Season::ALL.into_iter().enumerate() {
            let middle = YEAR_TICKS * (2 * i as i64 + 1) / 8;
            let place = surface(TEMPERATE);
            let got = Moment::of_season(season).outdoor(&Constants::default(), &place);
            near(got, at(&j, place, middle, None));
        }
    }

    #[test]
    fn midwinter_matches_the_design_table() {
        let j = journal();
        for (profile, want) in [
            (SNOWY, -18.0),
            (COOL, -8.0),
            (TEMPERATE, -3.0),
            (JUNGLE, 23.0),
            (ARID, 22.0),
        ] {
            near(at(&j, surface(profile), WINTER, None), want);
        }
    }

    #[test]
    fn midsummer_matches_the_design_table() {
        let j = journal();
        for (profile, want) in [
            (SNOWY, 2.0),
            (COOL, 18.0),
            (TEMPERATE, 25.0),
            (JUNGLE, 29.0),
            (ARID, 34.0),
        ] {
            near(at(&j, surface(profile), SUMMER, None), want);
        }
    }

    #[test]
    fn the_year_is_a_cosine_between_midwinter_and_midsummer() {
        let j = journal();
        near(at(&j, surface(TEMPERATE), YEAR_TICKS / 8, None), 11.0);
        near(at(&j, surface(TEMPERATE), 0, None), 1.1);
    }

    #[test]
    fn midnight_is_coldest() {
        let (j, place) = (journal(), surface(TEMPERATE));
        near(at(&j, place, WINTER, Some(18_000)), -8.0);
        near(at(&j, place, WINTER, Some(6_000)), 2.0);
        near(at(&j, place, WINTER, Some(0)), -3.0);
    }

    #[test]
    fn only_the_place_in_the_day_matters() {
        let (j, place) = (journal(), surface(TEMPERATE));
        for days in [-1_000_000_000, -1, 1, 1_000_000_000] {
            near(at(&j, place, WINTER, Some(18_000 + days * 24_000)), -8.0);
        }
        near(at(&j, place, WINTER, Some(-6_000)), -8.0);
        assert!(at(&j, place, WINTER, Some(i64::MIN)).is_finite());
    }

    #[test]
    fn it_is_colder_up_high() {
        let j = journal();
        let mut place = surface(TEMPERATE);
        place.y = 200.0;
        near(at(&j, place, WINTER, None), -13.0);
        for y in [-60.0, 80.0] {
            place.y = y;
            near(at(&j, place, WINTER, None), -3.0);
        }
    }

    #[test]
    fn deep_ground_is_always_eight() {
        let j = journal();
        let mut place = surface(TEMPERATE);
        place.depth_k = 1.0;
        place.y = 200.0;
        for tick in [WINTER, SUMMER] {
            near(at(&j, place, tick, Some(18_000)), 8.0);
        }
        let c = Constants::default();
        assert_eq!(depth_factor(&c, -5.0, false), 0.0);
        assert_eq!(depth_factor(&c, 0.0, false), 0.0);
        assert_eq!(depth_factor(&c, 6.0, false), 0.15625);
        assert_eq!(depth_factor(&c, 12.0, false), 0.5);
        assert_eq!(depth_factor(&c, 24.0, false), 1.0);
        assert_eq!(depth_factor(&c, 300.0, false), 1.0);
        assert_eq!(depth_factor(&c, 30.0, true), 0.0);
    }

    #[test]
    fn a_cold_winter_chills_the_surface_only() {
        let j = cold_winter();
        near(at(&j, surface(TEMPERATE), WINTER, None), -11.0);
        near(at(&j, surface(JUNGLE), WINTER, None), 15.0);
        let mut place = surface(TEMPERATE);
        place.depth_k = 0.5;
        // Halfway between -11 at the surface and 8 in the deep.
        near(at(&j, place, WINTER, None), -1.5);
        place.depth_k = 1.0;
        near(at(&j, place, WINTER, None), 8.0);
    }

    #[test]
    fn the_nether_has_no_seasons() {
        let j = cold_winter();
        let place = Place {
            realm: Realm::Constant(45.0),
            profile: TEMPERATE,
            y: 200.0,
            depth_k: 1.0,
        };
        assert_eq!(at(&j, place, WINTER, Some(18_000)), 45.0);
    }

    #[test]
    fn profiles_blend() {
        assert_eq!(TEMPERATE.lerp(ARID, 0.0), TEMPERATE);
        assert_eq!(TEMPERATE.lerp(ARID, 1.0), ARID);
        assert_eq!(TEMPERATE.lerp(ARID, 0.5), profile(19.5, 10.0, 7.5));
    }
}
