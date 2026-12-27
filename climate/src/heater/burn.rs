//! What a heater does with its fuel. Nothing here ticks: the tank is right for one tick, and
//! what it holds at any other follows from that.

use climate_rules::away::Supply;
use mod_api::{Compound, Tag};

use crate::saved::{get, put};

/// The tank, mB.
pub const CAPACITY: u32 = 8000;
/// Heat of one step of `power`.
pub const STEP: f32 = 800.0;
/// Power times ticks in a mB of diesel in the best casing: full power for 108 ticks.
pub const DIESEL: f64 = 8000.0 * 108.0;
/// What is left of less than this is a rounding error.
const NOTHING: f64 = 1e-6;
/// Of a comparator, and of redstone.
const LEVELS: i32 = 15;

const DIAL: &str = "dial";
const FLUID: &str = "fluid";
const MB: &str = "mb";
const SINCE: &str = "since";
const PER_MB: &str = "per_mb";
const SIGNAL: &str = "signal";
const LEVER: &str = "lever";
pub(super) const LIMIT: &str = "limit";

/// What a heater keeps in its block entity. The client gets it all.
#[derive(Clone, Debug, PartialEq)]
pub struct HeaterData {
    /// Per cent, 10 to 100.
    pub dial: i32,
    /// `None` when the tank is empty.
    pub fluid: Option<String>,
    pub mb: f64,
    /// The tick that `mb` is right for.
    pub since: i64,
    /// Power times ticks that a mB gives; 0 for what is no fuel any more.
    pub per_mb: f64,
    /// Redstone around it.
    pub signal: i32,
    /// The same without the sensors that hold it to a temperature.
    pub lever: i32,
    /// The temperature a sensor holds it to.
    pub limit: Option<f32>,
}

impl Default for HeaterData {
    fn default() -> Self {
        HeaterData {
            dial: 100,
            fluid: None,
            mb: 0.0,
            since: 0,
            per_mb: 0.0,
            signal: 0,
            lever: 0,
            limit: None,
        }
    }
}

impl HeaterData {
    /// What is missing is as in a new heater, what is out of bounds is moved into them.
    pub fn read(data: &Compound) -> Self {
        let new = HeaterData::default();
        let int = |key| match get(data, key) {
            Some(Tag::Int(value)) => Some(*value),
            _ => None,
        };
        let double = |key| match get(data, key) {
            Some(Tag::Double(bits)) => Some(f64::from_bits(*bits)).filter(|v| v.is_finite()),
            _ => None,
        };
        let mb = double(MB).unwrap_or(0.0).clamp(0.0, f64::from(CAPACITY));
        HeaterData {
            dial: int(DIAL).map_or(new.dial, on_the_dial),
            fluid: match get(data, FLUID) {
                Some(Tag::String(id)) if mb > 0.0 => Some(id.to_string_lossy()),
                _ => None,
            },
            mb,
            since: match get(data, SINCE) {
                Some(Tag::Long(tick)) => *tick,
                _ => 0,
            },
            per_mb: double(PER_MB).unwrap_or(0.0).max(0.0),
            signal: int(SIGNAL).unwrap_or(0).clamp(0, LEVELS),
            lever: int(LEVER).unwrap_or(0).clamp(0, LEVELS),
            limit: match get(data, LIMIT) {
                Some(Tag::Float(bits)) => Some(f32::from_bits(*bits)).filter(|t| t.is_finite()),
                _ => None,
            },
        }
    }

    /// Replaces the heater in `data`; anything else in there stays.
    pub fn write(&self, data: &mut Compound) {
        for key in [FLUID, LIMIT] {
            data.remove(&key.into());
        }
        put(data, DIAL, Tag::Int(self.dial));
        put(data, MB, Tag::Double(self.mb.to_bits()));
        put(data, SINCE, Tag::Long(self.since));
        put(data, PER_MB, Tag::Double(self.per_mb.to_bits()));
        put(data, SIGNAL, Tag::Int(self.signal));
        put(data, LEVER, Tag::Int(self.lever));
        if let Some(fluid) = &self.fluid {
            put(data, FLUID, Tag::String(fluid.as_str().into()));
        }
        if let Some(limit) = self.limit {
            put(data, LIMIT, Tag::Float(limit.to_bits()));
        }
    }

    /// Whether they differ in nothing but the fuel burned since.
    pub fn is_like(&self, other: &Self) -> bool {
        let burned = |data: &Self| HeaterData {
            mb: 0.0,
            since: 0,
            ..data.clone()
        };
        burned(self) == burned(other)
            && (self.power(), self.level()) == (other.power(), other.level())
    }

    fn has_fuel(&self) -> bool {
        self.mb > 0.0 && self.per_mb > 0.0
    }

    /// 0 to 10, the state of the block.
    pub fn power(&self) -> i32 {
        if self.has_fuel() {
            power_at(self.dial, self.signal)
        } else {
            0
        }
    }

    /// Of a comparator: 0 for an empty tank only.
    pub fn level(&self) -> i32 {
        ((self.mb - NOTHING) * f64::from(LEVELS) / f64::from(CAPACITY)).ceil() as i32
    }

    /// Heat of a tick.
    fn heat(&self) -> f64 {
        f64::from(self.power()) * f64::from(STEP)
    }

    /// The tank at `now`, if nothing but the fuel has changed since.
    pub fn burn(&self, now: i64) -> Self {
        let ticks = now.saturating_sub(self.since).max(0);
        self.without(self.heat() * ticks as f64, now)
    }

    /// The same if nobody was there for `away` of those ticks, in which it gave `heat`, power
    /// times ticks.
    pub fn come_back(&self, now: i64, heat: f64, away: i64) -> Self {
        let here = now.saturating_sub(self.since).saturating_sub(away).max(0);
        self.without(heat + self.heat() * here as f64, now)
    }

    fn without(&self, heat: f64, now: i64) -> Self {
        let mut data = self.clone();
        data.since = now;
        if self.per_mb > 0.0 {
            data.mb = self.mb - heat / self.per_mb;
            if data.mb < NOTHING {
                data.empty();
            }
        }
        data
    }

    fn empty(&mut self) {
        self.mb = 0.0;
        self.fluid = None;
    }

    /// Ticks until only `mb` are left. `None` while it does not burn.
    fn ticks_until(&self, mb: f64) -> Option<i64> {
        let heat = self.heat();
        let ticks = ((self.mb - mb) * self.per_mb / heat - NOTHING).ceil();
        (heat > 0.0).then_some((ticks as i64).max(1))
    }

    /// The tick when the level of the comparator falls next or the fuel ends.
    pub fn next_look(&self) -> Option<i64> {
        let below = f64::from(self.level() - 1) * f64::from(CAPACITY) / f64::from(LEVELS);
        Some(self.since.saturating_add(self.ticks_until(below)?))
    }

    pub fn ticks_left(&self) -> Option<i64> {
        self.ticks_until(0.0)
    }

    /// What it can give to the room from `since` on.
    pub fn supply(&self) -> Supply {
        // A sensor holds it back by redstone, and only while the room is warm.
        let signal = match self.limit {
            Some(_) => self.lever,
            None => self.signal,
        };
        let power = if self.has_fuel() {
            power_at(self.dial, signal)
        } else {
            0
        };
        Supply {
            heat: power as f32 * STEP,
            fuel: self.mb * self.per_mb,
            limit: self.limit,
        }
    }

    /// Puts fuel into the tank as it is at `since`. Returns how much went in.
    pub fn insert(&mut self, fluid: &str, per_mb: f64, mb: u32) -> u32 {
        let fits = self.fluid.as_deref().is_none_or(|own| own == fluid);
        if per_mb <= 0.0 || !fits {
            return 0;
        }
        let room = (f64::from(CAPACITY) - self.mb).max(0.0) as u32;
        let mb = mb.min(room);
        if mb > 0 {
            self.fluid = Some(fluid.to_owned());
            self.per_mb = per_mb;
            self.mb += f64::from(mb);
        }
        mb
    }

    /// Takes fuel out of it. Returns how much.
    pub fn extract(&mut self, fluid: &str, mb: u32) -> u32 {
        if self.fluid.as_deref() != Some(fluid) {
            return 0;
        }
        let mb = mb.min(self.mb as u32);
        self.mb -= f64::from(mb);
        // A drop that no pipe can take would keep other fuels out.
        if mb > 0 && self.mb < 1.0 {
            self.empty();
        }
        mb
    }
}

/// 0 to 10. Redstone turns it down, and only the strongest signal turns it off.
fn power_at(dial: i32, signal: i32) -> i32 {
    if signal >= LEVELS {
        return 0;
    }
    ((dial * (LEVELS - signal) + 75) / 150).max(1)
}

/// The nearest value that the dial has.
pub fn on_the_dial(value: i32) -> i32 {
    (value.clamp(10, 100) + 5) / 10 * 10
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIESEL_ID: &str = "createdieselgenerators:diesel";

    fn full(efficiency: f64, heat: f64) -> HeaterData {
        HeaterData {
            fluid: Some(DIESEL_ID.to_owned()),
            mb: f64::from(CAPACITY),
            since: 1000,
            per_mb: DIESEL * efficiency * heat,
            ..Default::default()
        }
    }

    #[test]
    fn a_full_tank_lasts_as_long_as_promised() {
        let lasts = |data: HeaterData| data.ticks_left().unwrap();
        assert_eq!(lasts(full(1.0, 1.0)), 864_000);
        assert_eq!(lasts(full(0.88, 1.0)), 760_320);
        assert_eq!(lasts(full(0.75, 1.0)), 648_000);
        assert_eq!(lasts(full(1.0, 0.8)), 691_200);
        let half = HeaterData {
            dial: 50,
            ..full(1.0, 1.0)
        };
        assert_eq!(lasts(half), 1_728_000);
    }

    #[test]
    fn the_last_drop_is_burned_and_then_the_tank_is_clean() {
        let start = full(1.0, 1.0);
        let before = start.burn(1000 + 863_999);
        assert!(before.mb > 0.0 && before.power() == 10);
        let after = start.burn(1000 + 864_000);
        assert_eq!((after.mb, after.fluid.clone()), (0.0, None));
        assert_eq!((after.power(), after.ticks_left()), (0, None));
        assert_eq!(start.burn(i64::MAX / 2).mb, 0.0);
    }

    #[test]
    fn many_small_burns_are_one_big_one() {
        let start = HeaterData {
            dial: 70,
            ..full(0.88, 0.85)
        };
        let mut steps = start.clone();
        for i in 1..=100_000 {
            steps = steps.burn(1000 + i * 3);
        }
        let once = start.burn(301_000);
        assert!((steps.mb - once.mb).abs() < 1e-6);
        assert_eq!(steps.since, once.since);
    }

    #[test]
    fn time_that_went_back_gives_no_fuel() {
        let back = full(1.0, 1.0).burn(500);
        assert_eq!((back.mb, back.since), (8000.0, 500));
    }

    #[test]
    fn redstone_and_the_dial_set_the_power() {
        let power = |dial, signal| {
            HeaterData {
                dial,
                signal,
                ..full(1.0, 1.0)
            }
            .power()
        };
        assert_eq!([power(100, 0), power(50, 0), power(10, 0)], [10, 5, 1]);
        // 10 × 8/15 = 5.33; 10 × 7/15 = 4.67.
        assert_eq!([power(100, 7), power(100, 8)], [5, 5]);
        assert_eq!([power(100, 14), power(10, 14)], [1, 1]);
        assert_eq!([power(100, 15), power(10, 15)], [0, 0]);
    }

    #[test]
    fn what_is_no_fuel_any_more_stays_in_the_tank() {
        let strange = HeaterData {
            per_mb: 0.0,
            ..full(1.0, 1.0)
        };
        assert_eq!(strange.power(), 0);
        let later = strange.burn(900_000);
        assert_eq!(later.mb, 8000.0);
        assert!(later.fluid.is_some());
        assert_eq!(later.next_look(), None);
    }

    #[test]
    fn fuel_goes_in_until_the_tank_is_full() {
        let mut tank = HeaterData::default();
        assert_eq!(tank.insert(DIESEL_ID, DIESEL, 5000), 5000);
        assert_eq!(tank.insert(DIESEL_ID, DIESEL, 5000), 3000);
        assert_eq!(tank.insert(DIESEL_ID, DIESEL, 1), 0);
        assert_eq!(tank.mb, 8000.0);
        // Half a mB of room is none.
        tank.mb = 7999.5;
        assert_eq!(tank.insert(DIESEL_ID, DIESEL, 5), 0);
    }

    #[test]
    fn no_other_fluid_goes_into_a_tank_with_fuel() {
        let mut tank = HeaterData::default();
        assert_eq!(tank.insert("minecraft:water", 0.0, 1000), 0);
        assert_eq!(tank, HeaterData::default());
        tank.insert(DIESEL_ID, DIESEL, 1000);
        assert_eq!(tank.insert("a:gasoline", DIESEL * 0.8, 1000), 0);
        assert_eq!((tank.mb, tank.per_mb), (1000.0, DIESEL));
        assert_eq!(tank.extract(DIESEL_ID, 1000), 1000);
        assert_eq!(tank.insert("a:gasoline", DIESEL * 0.8, 1000), 1000);
        assert_eq!(tank.fluid.as_deref(), Some("a:gasoline"));
    }

    #[test]
    fn fuel_can_be_taken_out_again() {
        let mut tank = full(1.0, 1.0);
        assert_eq!(tank.extract("minecraft:lava", 100), 0);
        assert_eq!(tank.extract(DIESEL_ID, 3000), 3000);
        tank.mb = 10.7;
        assert_eq!(tank.extract(DIESEL_ID, 3000), 10);
        // A drop that no pipe can take would keep other fuels out for ever.
        assert_eq!((tank.mb, tank.fluid.clone()), (0.0, None));
        let mut drop = HeaterData {
            mb: 0.5,
            ..full(1.0, 1.0)
        };
        assert_eq!(drop.extract(DIESEL_ID, 3000), 0);
        assert_eq!(drop.mb, 0.5);
    }

    #[test]
    fn a_comparator_reads_how_full_it_is() {
        let level = |mb| {
            HeaterData {
                mb,
                ..full(1.0, 1.0)
            }
            .level()
        };
        assert_eq!([level(0.0), level(0.1), level(533.0)], [0, 1, 1]);
        assert_eq!([level(4000.0), level(7999.9), level(8000.0)], [8, 15, 15]);
    }

    #[test]
    fn it_is_looked_at_when_the_level_changes_and_when_the_fuel_ends() {
        let mut data = full(0.75, 0.6);
        let mut levels = vec![data.level()];
        while let Some(at) = data.next_look() {
            assert_eq!(data.burn(at - 1).level(), data.level());
            data = data.burn(at);
            levels.push(data.level());
        }
        assert_eq!(levels, (0..=15).rev().collect::<Vec<_>>());
    }

    #[test]
    fn what_burned_while_nobody_was_there_is_taken_off() {
        let start = full(1.0, 1.0);
        // Away for 100 000 ticks at half the heat, then 1080 ticks here.
        let back = start.come_back(1000 + 101_080, 400_000_000.0, 100_000);
        let expected = 8000.0 - 400_000_000.0 / DIESEL - 10.0;
        assert!((back.mb - expected).abs() < 1e-6);
        assert_eq!(back.since, 102_080);
        assert_eq!(start.come_back(200_000, f64::MAX, 10).mb, 0.0);
    }

    #[test]
    fn the_rooms_hear_what_it_can_give() {
        let data = HeaterData {
            dial: 40,
            ..full(1.0, 1.0)
        };
        let supply = data.supply();
        assert_eq!((supply.heat, supply.limit), (3200.0, None));
        assert_eq!(supply.fuel, 8000.0 * DIESEL);
        // The sensor that holds it back does so by redstone.
        let held = HeaterData {
            signal: 15,
            limit: Some(20.0),
            ..data
        };
        assert_eq!(
            (held.supply().heat, held.supply().limit),
            (3200.0, Some(20.0))
        );
        // Somebody else's redstone turns it down, or off, in either case.
        for (lever, heat) in [(15, 0.0), (0, 3200.0), (8, 1600.0)] {
            let held = HeaterData {
                lever,
                ..held.clone()
            };
            assert_eq!(held.supply().heat, heat, "{lever}");
        }
        assert_eq!(HeaterData::default().supply().heat, 0.0);
    }

    #[test]
    fn burning_alone_is_no_reason_to_write() {
        let data = full(1.0, 1.0);
        assert!(data.is_like(&data.burn(1100)));
        assert!(!data.is_like(&data.burn(data.next_look().unwrap())));
        assert!(!data.is_like(&HeaterData {
            signal: 1,
            ..data.clone()
        }));
    }

    #[test]
    fn it_is_saved_whole() {
        let data = HeaterData {
            dial: 30,
            mb: 1234.567,
            signal: 3,
            lever: 2,
            limit: Some(-4.5),
            ..full(0.88, 0.5)
        };
        let mut saved = Compound::new();
        data.write(&mut saved);
        assert_eq!(HeaterData::read(&saved), data);
        // What is gone does not stay in the save.
        HeaterData::default().write(&mut saved);
        assert_eq!(HeaterData::read(&saved), HeaterData::default());
        assert_eq!(HeaterData::read(&Compound::new()), HeaterData::default());
    }

    #[test]
    fn a_broken_save_is_no_endless_fuel() {
        let read = |key: &str, tag| HeaterData::read(&Compound::from([(key.into(), tag)]));
        for wrong in [f64::NAN, f64::INFINITY, -5.0, 1e9] {
            let mb = read(MB, Tag::Double(wrong.to_bits())).mb;
            assert!((0.0..=8000.0).contains(&mb), "{wrong} is {mb}");
        }
        assert_eq!(read(DIAL, Tag::Int(5000)).dial, 100);
        assert_eq!(read(DIAL, Tag::Int(-5)).dial, 10);
        assert_eq!(read(DIAL, Tag::Int(47)).dial, 50);
    }
}
