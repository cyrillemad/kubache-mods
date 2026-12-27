//! When it snows, freezes and thaws, by the mean temperature of a day.

use crate::almanac::DAY;
use crate::crops::Piece;

/// Ticks of one kind of weather after which the snow is as this weather leaves it.
pub const SETTLED: i64 = 3 * DAY;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnowRules {
    /// It snows instead of raining below this, in °C.
    pub snow_below: f32,
    /// Snow and ice melt above this; between the two what lies stays.
    pub melt_above: f32,
    pub ice_below: f32,
    /// Layers after heavy snow.
    pub drift_layers: u8,
    /// Snow is heavy from this precipitation of the running events, and in a thunderstorm.
    pub heavy_from: f32,
}

impl Default for SnowRules {
    fn default() -> Self {
        SnowRules {
            snow_below: 1.0,
            melt_above: 2.0,
            ice_below: -6.0,
            drift_layers: 4,
            heavy_from: 1.4,
        }
    }
}

/// What the weather does in one place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sky {
    /// What falls is snow.
    pub snows: bool,
    pub freezes: bool,
    pub thaws: bool,
    /// How high the snow may grow.
    pub layers: u8,
}

/// What a place looks like that nobody saw for a while.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cover {
    /// As it was.
    Keep,
    /// Without snow and ice.
    Bare,
    /// With a layer of snow.
    Layer,
}

impl SnowRules {
    /// `temp` is the mean of the day.
    pub fn sky(&self, temp: f32, thunder: bool, precipitation: f32) -> Sky {
        let is_heavy = thunder || precipitation >= self.heavy_from;
        Sky {
            snows: temp < self.snow_below,
            freezes: temp < self.ice_below,
            thaws: temp > self.melt_above,
            layers: if is_heavy { self.drift_layers } else { 1 },
        }
    }

    /// `pieces` are in order and go on to `end`.
    pub fn after(&self, pieces: &[Piece], end: i64) -> Cover {
        let start = end - SETTLED;
        if pieces.first().is_none_or(|first| first.from > start) {
            return Cover::Keep;
        }
        // The last one that began before `start` was still going on then.
        let first = pieces.iter().rposition(|piece| piece.from <= start);
        let last = &pieces[first.unwrap_or(0)..];
        if last.iter().all(|piece| piece.temp < self.snow_below) {
            Cover::Layer
        } else if last.iter().all(|piece| piece.temp > self.melt_above) {
            Cover::Bare
        } else {
            Cover::Keep
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(from: i64, temp: f32) -> Piece {
        Piece { from, temp }
    }

    #[test]
    fn the_temperature_decides_between_rain_and_snow() {
        let r = SnowRules::default();
        let cold = Sky {
            snows: true,
            freezes: false,
            thaws: false,
            layers: 1,
        };
        assert_eq!(r.sky(0.9, false, 1.0), cold);
        assert!(!r.sky(1.0, false, 1.0).snows);
    }

    #[test]
    fn snow_lies_between_the_two_points() {
        let r = SnowRules::default();
        assert!(!r.sky(1.5, false, 1.0).thaws);
        assert!(!r.sky(2.0, false, 1.0).thaws);
        assert!(r.sky(2.1, false, 1.0).thaws);
    }

    #[test]
    fn water_freezes_in_a_hard_frost_only() {
        let r = SnowRules::default();
        assert!(r.sky(-6.1, false, 1.0).freezes);
        assert!(!r.sky(-6.0, false, 1.0).freezes);
    }

    #[test]
    fn heavy_snow_makes_drifts() {
        let r = SnowRules::default();
        assert_eq!(r.sky(-3.0, true, 1.0).layers, 4);
        assert_eq!(r.sky(-3.0, false, 1.4).layers, 4);
        assert_eq!(r.sky(-3.0, false, 1.3).layers, 1);
    }

    #[test]
    fn the_last_three_days_decide_what_lies_after_an_absence() {
        let r = SnowRules::default();
        assert_eq!(r.after(&[piece(0, -3.0)], SETTLED), Cover::Layer);
        assert_eq!(r.after(&[piece(0, -3.0)], SETTLED - 1), Cover::Keep);
        let spring = [piece(0, -3.0), piece(100, 5.0)];
        assert_eq!(r.after(&spring, 100 + SETTLED), Cover::Bare);
        assert_eq!(r.after(&spring, 99 + SETTLED), Cover::Keep);
        let autumn = [piece(0, 5.0), piece(100, 1.5)];
        assert_eq!(r.after(&autumn, 100 + SETTLED), Cover::Keep);
        assert_eq!(r.after(&[], SETTLED), Cover::Keep);
    }
}
