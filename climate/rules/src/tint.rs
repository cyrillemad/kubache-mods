//! The colours of the seasons.

use crate::ambient::Profile;

/// Shades in a year.
pub const SHADES: usize = 8;
/// Amplitudes of the year below which a climate has no seasons to see, and from which it has all.
const EVEN: f32 = 5.0;
const FULL: f32 = 13.0;

/// A colour and how much of it is mixed in, in percent.
type Mix = [u8; 4];

/// What a season does to the colours of a biome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tint {
    pub grass: Mix,
    pub foliage: Mix,
    pub water: Mix,
}

const fn tint(grass: Mix, foliage: Mix, water: Mix) -> Tint {
    Tint {
        grass,
        foliage,
        water,
    }
}

const NONE: Mix = [0; 4];
const SUMMER: Tint = tint(NONE, NONE, NONE);

/// From the start of spring.
const YEAR: [Tint; SHADES] = [
    tint([126, 200, 72, 10], [136, 210, 84, 10], NONE),
    tint([126, 200, 72, 15], [136, 210, 84, 15], NONE),
    SUMMER,
    SUMMER,
    tint([186, 146, 58, 20], [206, 132, 38, 35], NONE),
    tint([186, 146, 58, 20], [198, 96, 34, 45], NONE),
    tint([140, 126, 102, 30], [138, 120, 98, 30], [70, 92, 120, 15]),
    tint([140, 126, 102, 30], [138, 120, 98, 30], [70, 92, 120, 15]),
];

/// The eighth of the year, from the start of spring; `phase` is 0..1.
pub fn shade(phase: f64) -> u8 {
    ((phase.rem_euclid(1.0) * SHADES as f64) as u8).min(SHADES as u8 - 1)
}

/// How much of the seasons is seen in a climate, 0..=1: little where all of the year is alike.
pub fn strength(profile: &Profile) -> f32 {
    ((profile.season - EVEN) / (FULL - EVEN)).clamp(0.0, 1.0)
}

impl Tint {
    pub fn of(shade: u8) -> Self {
        YEAR[usize::from(shade) % SHADES]
    }
}

/// `base`, 0xRRGGBB, with a share of another colour.
pub fn mix(base: u32, [r, g, b, percent]: Mix, strength: f32) -> u32 {
    let share = f32::from(percent) / 100.0 * strength;
    let channel = |shift: u32, to: u8| {
        let from = (base >> shift & 0xFF) as f32;
        let mixed = from + (f32::from(to) - from) * share;
        (mixed.round() as u32) << shift
    };
    channel(16, r) | channel(8, g) | channel(0, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRASS: u32 = 0x91_BD59;
    const TROPICAL: Profile = profile(26.0, 3.0);
    const ARID: Profile = profile(28.0, 6.0);
    const TEMPERATE: Profile = profile(11.0, 14.0);

    const fn profile(mean: f32, season: f32) -> Profile {
        Profile {
            mean,
            season,
            day: 5.0,
        }
    }

    #[test]
    fn a_year_has_eight_shades() {
        let phases = [0.0, 0.124, 0.125, 0.3, 0.5, 0.74, 0.76, 0.999];
        assert_eq!(phases.map(shade), [0, 0, 1, 2, 4, 5, 6, 7]);
        assert_eq!(shade(1.0), 0);
        assert_eq!(shade(-0.01), 7);
    }

    #[test]
    fn summer_keeps_the_games_colours() {
        for shade in [2, 3] {
            let tint = Tint::of(shade);
            for to in [tint.grass, tint.foliage, tint.water] {
                assert_eq!(mix(GRASS, to, 1.0), GRASS);
            }
        }
    }

    #[test]
    fn a_share_of_a_colour_is_mixed_in() {
        assert_eq!(mix(0x00_80FF, [255, 0, 1, 0], 1.0), 0x00_80FF);
        assert_eq!(mix(0x00_80FF, [255, 0, 1, 50], 1.0), 0x80_4080);
        assert_eq!(mix(0x00_80FF, [255, 0, 1, 100], 1.0), 0xFF_0001);
        assert_eq!(mix(0x00_80FF, [255, 0, 1, 100], 0.0), 0x00_80FF);
    }

    #[test]
    fn the_tropics_hardly_change() {
        assert_eq!(strength(&TEMPERATE), 1.0);
        for profile in [TROPICAL, ARID] {
            for shade in 0..SHADES as u8 {
                let tint = Tint::of(shade);
                let share = strength(&profile);
                for to in [tint.grass, tint.foliage, tint.water] {
                    let after = mix(GRASS, to, share);
                    for shift in [0, 8, 16] {
                        let [a, b] = [GRASS, after].map(|c| (c >> shift & 0xFF) as i32);
                        assert!((a - b).abs() <= 8, "{shade}: {after:06x}");
                    }
                }
            }
        }
    }
}
