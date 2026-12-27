//! What players see of a temperature sensor: a column for the temperature, a ring at the one that
//! is set, and that one as a number.

use std::cell::RefCell;

use mod_api::{
    BlockEntityDrawContext, BlockState, ClientHost, Compound, Direction, Identifier, LevelHost,
    ModelRef, StandaloneModelsEvent, Text,
};

use super::SensorData;
use crate::commands::{plain, say};
use crate::thermometer::degrees;

/// The temperatures that can be set.
pub const MIN: i32 = -20;
pub const MAX: i32 = 50;
/// The key of the title of its board.
pub const LABEL: &str = "kubache_climate.sensor.dial";

pub(super) const SIDES: [Direction; 6] = [
    Direction::Down,
    Direction::Up,
    Direction::North,
    Direction::South,
    Direction::West,
    Direction::East,
];

/// The model of the column, and of the ring.
const PARTS: [&str; 2] = [
    "kubache_climate:block/temperature_sensor/level",
    "kubache_climate:block/temperature_sensor/ring",
];
/// The bottom of the column and its height at the most, in pixels.
const BOTTOM: f32 = 5.8;
const HEIGHT: f32 = 7.4;
/// The middle of the number on a sensor that stands and looks north, in pixels.
const NUMBER: [f32; 3] = [8.0, 3.0, 2.6];
/// One on a wall is so much nearer to it.
const BACK: f32 = 3.0;
/// Blocks for a pixel of the font.
const FONT: f32 = 1.0 / 64.0;
const COLOR: u32 = 0xED_EDED;

/// The block state of a sensor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Look {
    /// Where the number is.
    front: Direction,
    on_wall: bool,
    pub is_on: bool,
}

impl Look {
    /// Of a block state as text.
    pub fn of(state: &str) -> Option<Look> {
        let property = |name: &str| {
            let mut properties = state.split(['[', ',', ']']);
            properties.find_map(|p| p.strip_prefix(name)?.strip_prefix('='))
        };
        Look::new(property("face")?, property("facing")?, property("powered")?)
    }

    fn new(face: &str, facing: &str, powered: &str) -> Option<Look> {
        let on_wall = face == "wall";
        // One that stands looks at who has put it there.
        let front = match (facing, on_wall) {
            ("north", true) | ("south", false) => Direction::North,
            ("east", true) | ("west", false) => Direction::East,
            ("south", true) | ("north", false) => Direction::South,
            ("west", true) | ("east", false) => Direction::West,
            _ => return None,
        };
        Some(Look {
            front,
            on_wall,
            is_on: powered == "true",
        })
    }

    /// The side the signal comes out of.
    pub fn outlet(&self) -> Direction {
        match (self.on_wall, self.front) {
            (true, _) => Direction::Down,
            (_, Direction::North) => Direction::South,
            (_, Direction::East) => Direction::West,
            (_, Direction::South) => Direction::North,
            (_, _) => Direction::East,
        }
    }

    /// Quarter turns to the right from north.
    fn turns(&self) -> u8 {
        match self.front {
            Direction::East => 1,
            Direction::South => 2,
            Direction::West => 3,
            _ => 0,
        }
    }

    /// The middle of the number, in pixels, before the block is turned.
    fn number(&self) -> [f32; 3] {
        let [x, y, z] = NUMBER;
        [x, y, if self.on_wall { z + BACK } else { z }]
    }
}

/// The same of a block state.
pub(super) fn of_state(level: &dyn LevelHost, state: BlockState) -> Option<Look> {
    let states = level.block_states();
    let property = |name| state.property(&states, name).ok().flatten();
    Look::new(property("face")?, property("facing")?, property("powered")?)
}

/// Where the dial is on a sensor in this state, 0 to 1 along each axis, and on which side.
pub fn dial_slot(state: &str) -> Option<([f64; 3], Direction)> {
    let look = Look::of(state)?;
    let north = look.number().map(|pixels| f64::from(pixels) / 16.0);
    let turn = |[x, y, z]: [f64; 3], _| [1.0 - z, y, x];
    Some(((0..look.turns()).fold(north, turn), look.front))
}

/// The temperature that is set on it.
pub fn dial(data: &Compound) -> i32 {
    SensorData::read(data).set
}

/// What goggles tell, the title first.
pub fn lines(data: &Compound) -> Vec<Text> {
    let SensorData { set, temp } = SensorData::read(data);
    let line = |key, t: i32| say(key, vec![degrees(t as f32)]);
    vec![
        say("sensor", Vec::new()),
        line("sensor.now", temp),
        line("sensor.set", set),
    ]
}

/// How high a temperature is between the lowest and the highest, 0 to 1.
fn share(temperature: i32) -> f32 {
    ((temperature - MIN) as f32 / (MAX - MIN) as f32).clamp(0.0, 1.0)
}

/// How far up the ring is, in pixels.
fn ring(set: i32) -> f32 {
    (HEIGHT * share(set) - 0.4).clamp(0.0, 6.7)
}

thread_local! {
    static MODELS: RefCell<[Option<ModelRef>; 2]> = const { RefCell::new([None, None]) };
}

pub(crate) fn standalone_models(event: &mut StandaloneModelsEvent<'_>) {
    for part in PARTS {
        event.register_model(part.to_owned());
    }
}

pub(crate) fn models_baked(host: &dyn ClientHost) {
    let models = PARTS.map(|part| {
        let id = Identifier::parse(part).ok()?;
        host.render_assets().model(&id).ok()
    });
    MODELS.with_borrow_mut(|known| *known = models);
}

pub(super) fn draw(draw: &mut dyn BlockEntityDrawContext, look: Look, data: SensorData) {
    let [level, mark] = MODELS.with_borrow(|models| models.clone());
    draw.push();
    draw.rotate_about([0.0, 1.0, 0.0], -90.0 * f32::from(look.turns()), [0.5; 3]);
    draw.push();
    if look.on_wall {
        draw.translate([0.0, 0.0, BACK / 16.0]);
    }
    if let Some(mark) = mark {
        draw.push();
        draw.translate([0.0, ring(data.set) / 16.0, 0.0]);
        let _ = draw.model(mark, 0xFFFF_FFFF);
        draw.pop();
    }
    let height = share(data.temp);
    if let Some(level) = level.filter(|_| height > 0.0) {
        draw.translate([0.0, BOTTOM / 16.0, 0.0]);
        draw.scale([1.0, height, 1.0]);
        draw.translate([0.0, -BOTTOM / 16.0, 0.0]);
        let _ = draw.model(level, 0xFFFF_FFFF);
    }
    draw.pop();
    let number = plain(format!("{}°", data.set).replace('-', "−"));
    let middle = draw.text_width(&number) / 2.0;
    draw.translate(look.number().map(|pixels| pixels / 16.0));
    // To the north, the letters upright and a bit before the block.
    draw.scale([-FONT; 3]);
    draw.translate([-middle, -3.5, 0.5]);
    let _ = draw.text(&number, [0.0, 0.0], COLOR, true, None);
    draw.pop();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::thermometer::tests::{EN, RU, read};

    fn sensor(face: &str, facing: &str) -> String {
        format!("kubache_climate:temperature_sensor[face={face},facing={facing},powered=false]")
    }

    #[test]
    fn one_that_stands_looks_at_the_player_and_gives_to_the_back() {
        // The player looked north.
        let look = Look::of(&sensor("floor", "north")).unwrap();
        assert_eq!(
            (look.front, look.outlet()),
            (Direction::South, Direction::North)
        );
        let look = Look::of(&sensor("floor", "east")).unwrap();
        assert_eq!(
            (look.front, look.outlet()),
            (Direction::West, Direction::East)
        );
        assert!(!look.is_on);
        let on = sensor("floor", "east").replace("false", "true");
        assert!(Look::of(&on).unwrap().is_on);
    }

    #[test]
    fn one_on_a_wall_looks_away_from_it_and_gives_down() {
        let look = Look::of(&sensor("wall", "west")).unwrap();
        assert_eq!(
            (look.front, look.outlet()),
            (Direction::West, Direction::Down)
        );
        assert_eq!(Look::of("minecraft:stone"), None);
    }

    #[test]
    fn the_dial_is_on_the_front() {
        let near = |state: String, want: [f64; 3], side| {
            let (at, on) = dial_slot(&state).unwrap();
            let is_near = at
                .iter()
                .zip(want)
                .all(|(a, b)| (a * 16.0 - b).abs() < 1e-5);
            assert!(is_near && on == side, "{state}: {at:?} {on:?}");
        };
        near(sensor("wall", "north"), [8.0, 3.0, 5.6], Direction::North);
        near(sensor("wall", "east"), [10.4, 3.0, 8.0], Direction::East);
        near(sensor("floor", "north"), [8.0, 3.0, 13.4], Direction::South);
        near(sensor("floor", "east"), [2.6, 3.0, 8.0], Direction::West);
    }

    #[test]
    fn the_column_and_the_ring_stay_in_the_glass() {
        assert_eq!([-40, -20, 15, 50, 60].map(share), [0.0, 0.0, 0.5, 1.0, 1.0]);
        assert_eq!([-20, 50].map(ring), [0.0, 6.7]);
        assert!((ring(15) - 3.3).abs() < 1e-5);
    }

    #[test]
    fn goggles_tell_both_temperatures() {
        let mut saved = Compound::new();
        SensorData { set: 20, temp: -3 }.write(&mut saved);
        let told = [RU, EN].map(|language| {
            let lines = lines(&saved);
            let lines: Vec<_> = lines.iter().map(|line| read(line, language)).collect();
            lines.join("|")
        });
        assert_eq!(told[0], "Датчик температуры|Сейчас: −3 °C|Задано: 20 °C");
        assert_eq!(told[1], "Temperature Sensor|Now: −3 °C|Set to: 20 °C");
    }
}
