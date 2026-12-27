//! What players see of a heater: the number on its dial, and lines for goggles and the thermometer.

use climate_rules::search::Pos;
use mod_api::{BlockEntityDrawContext, Compound, Direction, LevelRef, ServerHost, Text};

use super::burn::{CAPACITY, HeaterData};
use super::{facing, find, now_in};
use crate::commands::{duration, plain, say};
use crate::thermometer::degrees;

/// The values of the dial, per cent.
pub const MIN: i32 = 10;
pub const MAX: i32 = 100;
pub const STEP: i32 = 10;
/// The key of the title of its board.
pub const LABEL: &str = "kubache_climate.heater.dial";

/// The middle of the dial and of its number on a heater that faces north, in pixels. Both are on
/// the west side.
const DIAL: [f64; 3] = [0.0, 8.0, 10.0];
const NUMBER: [f32; 3] = [0.0, 6.5, 10.0];
/// Blocks for a pixel of the font.
const FONT: f32 = 1.0 / 64.0;
const COLOR: u32 = 0xED_EDED;

/// Quarter turns to the right from north.
fn turns(state: &str) -> u8 {
    match facing(state) {
        Some("east") => 1,
        Some("south") => 2,
        Some("west") => 3,
        _ => 0,
    }
}

/// Where the dial is on a heater in this state, 0 to 1 along each axis, and on which side.
pub fn dial_slot(state: &str) -> Option<([f64; 3], Direction)> {
    let side = match facing(state)? {
        "north" => Direction::West,
        "east" => Direction::North,
        "south" => Direction::East,
        "west" => Direction::South,
        _ => return None,
    };
    let north = DIAL.map(|pixels| pixels / 16.0);
    let turn = |[x, y, z]: [f64; 3], _| [1.0 - z, y, x];
    Some(((0..turns(state)).fold(north, turn), side))
}

/// The number that is set on it.
pub fn dial(data: &Compound) -> i32 {
    HeaterData::read(data).dial
}

pub(super) fn draw(draw: &mut dyn BlockEntityDrawContext, state: &str, dial: i32) {
    let number = plain(dial);
    let middle = draw.text_width(&number) / 2.0;
    draw.push();
    draw.rotate_about([0.0, 1.0, 0.0], -90.0 * f32::from(turns(state)), [0.5; 3]);
    draw.translate(NUMBER.map(|pixels| pixels / 16.0));
    // To the west, the letters upright and a bit before the block.
    draw.rotate_about([0.0, 1.0, 0.0], 90.0, [0.0; 3]);
    draw.scale([-FONT; 3]);
    draw.translate([-middle, -3.5, 0.5]);
    let _ = draw.text(&number, [0.0, 0.0], COLOR, true, None);
    draw.pop();
}

/// What goggles tell, the title first.
pub fn lines(data: &Compound, now: i64) -> Vec<Text> {
    tell(&HeaterData::read(data).burn(now)).into()
}

/// Its tank is as of now.
fn tell(data: &HeaterData) -> [Text; 4] {
    let power = vec![plain(data.power() * 10), plain(data.dial)];
    let fuel = vec![plain(data.mb.ceil()), plain(CAPACITY)];
    let state = match (data.ticks_left(), data.limit) {
        _ if data.mb <= 0.0 => say("heater.empty", Vec::new()),
        _ if data.per_mb <= 0.0 => say("heater.no_fuel", Vec::new()),
        (_, Some(limit)) => say("heater.limit", vec![degrees(limit)]),
        (Some(ticks), None) => say("heater.lasts", vec![duration(ticks)]),
        (None, None) => say("heater.off", Vec::new()),
    };
    [
        say("heater", Vec::new()),
        say("heater.power", power),
        say("heater.fuel", fuel),
        state,
    ]
}

/// The power and what holds it back or for how long it lasts, in one line, which has to fit above
/// the hotbar. `None` if there is no heater.
pub(crate) fn line_at(host: &dyn ServerHost, level: LevelRef, p: Pos) -> Option<Text> {
    let at = find(host, level, p)?;
    let data = now_in(host, level.dimension().id(host)?, p, &at);
    Some(line(&data))
}

fn line(data: &HeaterData) -> Text {
    let [_, power, _, state] = tell(data);
    say("heater.line", vec![power, state])
}

#[cfg(test)]
mod tests {
    use super::super::burn::DIESEL;
    use super::*;
    use crate::thermometer::tests::{EN, RU, read};

    fn both(data: HeaterData, now: i64) -> [String; 2] {
        let mut saved = Compound::new();
        data.write(&mut saved);
        [RU, EN].map(|language| {
            let lines = lines(&saved, now);
            let lines: Vec<_> = lines.iter().map(|line| read(line, language)).collect();
            lines.join("|")
        })
    }

    fn half() -> HeaterData {
        HeaterData {
            dial: 50,
            fluid: Some("a:diesel".to_owned()),
            mb: 8000.0,
            per_mb: DIESEL,
            ..Default::default()
        }
    }

    #[test]
    fn the_dial_turns_with_the_block() {
        let at = |facing: &str| {
            dial_slot(&format!(
                "kubache_climate:brass_heater[facing={facing},power=0]"
            ))
        };
        assert_eq!(at("north"), Some(([0.0, 0.5, 0.625], Direction::West)));
        assert_eq!(at("east"), Some(([0.375, 0.5, 0.0], Direction::North)));
        assert_eq!(at("south"), Some(([1.0, 0.5, 0.375], Direction::East)));
        assert_eq!(at("west"), Some(([0.625, 0.5, 1.0], Direction::South)));
    }

    #[test]
    fn goggles_tell_power_fuel_and_time() {
        let [ru, en] = both(half(), 216_000);
        assert_eq!(
            ru,
            "Обогреватель|Мощность: 50% из 50%|Топливо: 7000 из 8000 мБ|Хватит на 21 ч 0 мин"
        );
        assert_eq!(
            en,
            "Heater|Power: 50% of 50%|Fuel: 7000 of 8000 mB|Lasts for 21 h 0 min"
        );
    }

    #[test]
    fn the_thermometer_tells_it_in_one_short_line() {
        let [ru, en] = [RU, EN].map(|language| read(&line(&half()), language));
        assert_eq!(ru, "Мощность: 50% из 50% · Хватит на 24 ч 0 мин");
        assert_eq!(en, "Power: 50% of 50% · Lasts for 24 h 0 min");
    }

    #[test]
    fn goggles_tell_why_it_is_cold() {
        let off = HeaterData {
            signal: 15,
            ..half()
        };
        let lines = "Обогреватель|Мощность: 0% из 50%|Топливо: 8000 из 8000 мБ|Выключен редстоуном";
        assert_eq!(both(off, 100)[0], lines);
        let water = HeaterData {
            per_mb: 0.0,
            ..half()
        };
        let lines =
            "Обогреватель|Мощность: 0% из 50%|Топливо: 8000 из 8000 мБ|Эта жидкость не горит";
        assert_eq!(both(water, 100)[0], lines);
        let empty = "Обогреватель|Мощность: 0% из 100%|Топливо: 0 из 8000 мБ|Бак пуст";
        assert_eq!(both(HeaterData::default(), 100)[0], empty);
        let held = HeaterData {
            signal: 15,
            limit: Some(-4.0),
            ..half()
        };
        let lines = "Обогреватель|Мощность: 0% из 50%|Топливо: 8000 из 8000 мБ|Датчик держит −4 °C";
        assert_eq!(both(held, 0)[0], lines);
    }
}
