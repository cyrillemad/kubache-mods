//! The temperature sensor: gives redstone once its room is as warm as is set on it. A heater at
//! its outlet is held to that temperature even while nobody is there.

pub(crate) mod list;
pub mod look;

use std::sync::OnceLock;

use climate_rules::rooms::Past;
use climate_rules::search::Pos;
use mod_api::{
    AnalogOutputEvent, BlockEntityOnLoadEvent, BlockEntityPart, BlockEntityRef,
    BlockEntitySideScope, BlockEntitySubmitEvent, BlockEntityUpdateTagEvent, BlockKey, BlockPart,
    BlockSignalEvent, BlockState, BlockUpdateFlags, ClientHost, Compound, CreativeTabOutput,
    Direction, HasAnalogOutputEvent, HostSide, InteractionResult, IsSignalSourceEvent, ItemKey,
    LevelHost, LevelRandomHost, LevelRef, LevelSide, Registrar, ServerHost, StateForPlacementEvent,
    Tag, UseWithoutItemEvent,
};

use crate::ground::{level_of, with_level};
use crate::saved::{get, put};
use crate::{heat, state, thermometer};
use look::Look;

pub const ID: &str = "kubache_climate:temperature_sensor";
/// The creative tab with redstone, and the block it goes after.
const TAB: &str = "minecraft:redstone_blocks";
const AFTER: &str = "minecraft:daylight_detector";
/// Degrees below the set temperature at which it goes out, so that it does not flicker.
const SLACK: f32 = 1.0;

const SET: &str = "set";
const TEMP: &str = "temp";

struct Keys {
    block: BlockKey,
    item: ItemKey,
    after: ItemKey,
}

static KEYS: OnceLock<Keys> = OnceLock::new();

pub(crate) fn register(registrar: &mut dyn Registrar) {
    let block = registrar.block_key(ID);
    let kind = registrar.block_entity_type(ID).blocks(&[ID]).build();
    registrar.block_part(block, Sensor);
    if let Err(e) = registrar.block_entity_part(&kind, SensorEntity) {
        log::error!("Kubache Climate: the game refused the temperature sensor: {e:?}");
    }
    let (item, after) = (registrar.item_key(ID), registrar.item_key(AFTER));
    let _ = KEYS.set(Keys { block, item, after });
}

pub(crate) fn creative_tab(tab: &str, output: &mut dyn CreativeTabOutput) {
    if let Some(keys) = KEYS.get().filter(|_| tab == TAB) {
        thermometer::add_after(output, keys.item, keys.after);
    }
}

fn is_sensor(state: BlockState) -> bool {
    KEYS.get().is_some_and(|keys| state.block() == keys.block)
}

/// Takes note of a sensor that is gone.
pub(crate) fn block_changed(dimension: &str, p: Pos, old: BlockState, new: BlockState) {
    if is_sensor(old) && !is_sensor(new) {
        with_level(dimension, |level| level.sensors.forget(p));
    }
}

/// What a sensor keeps in its block entity, whole degrees. The client gets it all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SensorData {
    pub set: i32,
    /// How warm it was at the last look.
    pub temp: i32,
}

impl SensorData {
    pub fn read(data: &Compound) -> Self {
        let whole = |key, other| match get(data, key) {
            Some(&Tag::Int(degrees)) => degrees,
            _ => other,
        };
        SensorData {
            set: whole(SET, 20).clamp(look::MIN, look::MAX),
            temp: whole(TEMP, look::MIN),
        }
    }

    fn write(&self, data: &mut Compound) {
        put(data, SET, Tag::Int(self.set));
        put(data, TEMP, Tag::Int(self.temp));
    }
}

/// Whether it gives a signal, by whether it did.
fn is_warm(was: bool, temperature: f32, set: i32) -> bool {
    let set = set as f32;
    temperature >= if was { set - SLACK } else { set }
}

/// What a comparator reads: a step for every two degrees above zero.
fn comparator(temperature: f32) -> i32 {
    ((temperature / 2.0).round() as i32).clamp(0, 15)
}

fn neighbor(p: Pos, side: Direction) -> Pos {
    let step = match side {
        Direction::Down => [0, -1, 0],
        Direction::Up => [0, 1, 0],
        Direction::North => [0, 0, -1],
        Direction::South => [0, 0, 1],
        Direction::West => [-1, 0, 0],
        Direction::East => [1, 0, 0],
    };
    std::array::from_fn(|i| p[i] + step[i])
}

/// A sensor in the world.
struct At {
    entity: BlockEntityRef,
    look: Look,
    saved: Compound,
}

fn find(host: &dyn ServerHost, level: LevelRef, p: Pos) -> Option<At> {
    let state = level.block_state(host, p).filter(|s| is_sensor(*s))?;
    let look = Look::of(&host.block_state_string(state)?)?;
    let entity = host.block_entity(level, p)?;
    let saved = entity.data(host)?;
    Some(At {
        entity,
        look,
        saved,
    })
}

impl At {
    fn write(&self, host: &mut dyn ServerHost, data: SensorData) {
        let mut saved = self.saved.clone();
        data.write(&mut saved);
        if let Err(e) = self.entity.replace_data_quiet(host, saved) {
            log::error!("Kubache Climate: a temperature sensor was not saved: {e:?}");
        }
        let _ = self.entity.sync(host);
    }
}

/// The temperature that sensors hold the block at `p` to, the lowest of them, and the redstone it
/// gets from anything else, 0 without sensors. `None`: a block beside it is not loaded, so that
/// there may be one.
pub(crate) fn limit_at(
    host: &dyn ServerHost,
    level: LevelRef,
    p: Pos,
) -> Option<(Option<f32>, i32)> {
    let mut limit = None;
    let mut others = Vec::new();
    for side in look::SIDES {
        let q = neighbor(p, side);
        if !is_sensor(level.block_state(host, q)?) {
            others.push((q, side));
            continue;
        }
        if let Some(at) = find(host, level, q)
            && neighbor(q, at.look.outlet()) == p
        {
            let set = SensorData::read(&at.saved).set as f32;
            limit = Some(limit.map_or(set, |limit: f32| limit.min(set)));
        }
    }
    let signals = others.into_iter().filter(|_| limit.is_some());
    let signals = signals.filter_map(|(q, side)| level.signal(host, q, side));
    let lever = signals.max().unwrap_or(0);
    Some((limit, lever))
}

/// Sets the temperature.
pub fn set_dial(host: &mut dyn ServerHost, level: LevelRef, p: Pos, set: i32) {
    let Some(at) = find(host, level, p) else {
        return;
    };
    let old = SensorData::read(&at.saved);
    let set = set.clamp(look::MIN, look::MAX);
    at.write(host, SensorData { set, ..old });
    let Some(dimension) = level.dimension().id(host).map(str::to_owned) else {
        return;
    };
    with_level(&dimension, |level| {
        level.sensors.changed(p);
        level.heaters.changed(neighbor(p, at.look.outlet()));
    });
}

/// Looks at the sensors of the level in place whose turn it is.
pub(crate) fn level_tick(host: &mut dyn ServerHost, level: LevelRef) {
    if !level.in_place(host) {
        return;
    }
    let Some(dimension) = level.dimension().id(host).map(str::to_owned) else {
        return;
    };
    let Some(now) = state::now(host) else {
        return;
    };
    let due = with_level(&dimension, |level| level.sensors.due(now));
    for p in due.unwrap_or_default() {
        measure(host, level, &dimension, now, p);
    }
}

fn measure(host: &mut dyn ServerHost, level: LevelRef, dimension: &str, now: i64, p: Pos) {
    let Some(at) = find(host, level, p) else {
        return;
    };
    // Until its room is found again it would take the cold outside for the room's.
    let is_found = with_level(dimension, |level| {
        let past = level.heat.past(p);
        let is_known = past.is_some_and(|(past, _)| !matches!(past, Past::Away | Past::Unknown));
        is_known || !level.sensors.is_patient(now, p)
    });
    if is_found != Some(true) {
        return;
    }
    let Some(reading) = heat::reading(host, level, p) else {
        return;
    };
    let temperature = reading.temperature;
    let old = SensorData::read(&at.saved);
    let temp = temperature.round() as i32;
    if temp != old.temp || get(&at.saved, SET).is_none() {
        at.write(host, SensorData { temp, ..old });
    }
    let is_on = is_warm(at.look.is_on, temperature, old.set);
    if is_on != at.look.is_on {
        let flags = BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS;
        let on = if is_on { "true" } else { "false" };
        if let Err(e) = level.set_block_property(host, p, "powered", on, flags) {
            log::warn!("Kubache Climate: the sensor at {p:?} keeps its signal: {e:?}");
        }
    }
    let output = comparator(temperature);
    if with_level(dimension, |level| level.sensors.set_output(p, output)) == Some(true) {
        // Tells the comparators.
        let _ = at.entity.set_changed(host);
    }
}

struct Sensor;

#[mod_api::sunrise_part]
impl BlockPart for Sensor {
    /// It is no lever, though it hangs like one.
    fn use_without_item(
        &self,
        _: HostSide<'_>,
        _: &mut UseWithoutItemEvent<'_>,
    ) -> Option<InteractionResult> {
        Some(InteractionResult::Pass)
    }

    /// Not on a ceiling.
    fn state_for_placement(
        &self,
        _: LevelSide<'_>,
        event: &mut StateForPlacementEvent<'_>,
    ) -> Option<Option<BlockState>> {
        (event.context.face == Direction::Down).then_some(None)
    }

    /// Only out of its outlet, and not through blocks.
    fn block_signal(&self, level: &dyn LevelHost, event: &mut BlockSignalEvent) {
        let look = look::of_state(level, event.state);
        let gives = look.is_some_and(|look| look.is_on && look.outlet() == event.face);
        event.signal = if gives && !event.direct { 15 } else { 0 };
    }

    fn is_signal_source(&self, _: &dyn LevelHost, event: &mut IsSignalSourceEvent) {
        event.source = true;
    }

    fn has_analog_output(&self, _: &dyn LevelHost, event: &mut HasAnalogOutputEvent) {
        event.output = true;
    }

    /// How warm it is.
    fn analog_output(&self, _: &mut dyn LevelRandomHost, event: &mut AnalogOutputEvent) {
        let p = [event.pos.x, event.pos.y, event.pos.z];
        let output = with_level(event.dimension.key().id(), |level| level.sensors.output(p));
        event.output = output.unwrap_or(0);
    }
}

struct SensorEntity;

#[mod_api::sunrise_part]
impl BlockPart for SensorEntity {}

#[mod_api::sunrise_part]
impl BlockEntityPart for SensorEntity {
    fn block_entity_on_load(&self, event: &mut BlockEntityOnLoadEvent<'_>) {
        let BlockEntitySideScope::Server(scope) = &mut event.subject else {
            return;
        };
        let Some(entity) = scope.with_view(|view| view.handle()) else {
            return;
        };
        let host = scope.host();
        let (Some(level), Some(p)) = (entity.level(&*host), entity.position(&*host)) else {
            return;
        };
        let now = state::now(&*host).unwrap_or(0);
        if let Some(dimension) = level.dimension().id(&*host) {
            state::with(|climate| level_of(climate, dimension).sensors.loaded(now, p));
        }
    }

    fn block_entity_update_tag(
        &self,
        event: &mut BlockEntityUpdateTagEvent<'_>,
    ) -> Option<Compound> {
        let mut tag = Compound::new();
        SensorData::read(event.entity.nbt()).write(&mut tag);
        Some(tag)
    }

    fn block_entity_submit(&self, host: &dyn ClientHost, event: &mut BlockEntitySubmitEvent<'_>) {
        let state = host.block_state_string(event.state).unwrap_or_default();
        if let Some(look) = Look::of(&state) {
            let data = SensorData::read(event.entity.nbt());
            look::draw(&mut *event.draw, look, data);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn it_gives_a_signal_from_the_set_temperature_on() {
        assert!(!is_warm(false, 19.9, 20));
        assert!(is_warm(false, 20.0, 20));
        // Once on, it bears a degree less.
        assert!(is_warm(true, 19.0, 20));
        assert!(!is_warm(true, 18.9, 20));
        assert!(!is_warm(false, 19.0, 20));
    }

    #[test]
    fn a_comparator_reads_two_degrees_a_step() {
        let levels = [-30.0, -0.5, 0.0, 1.0, 20.0, 29.0, 30.0, 45.0].map(comparator);
        assert_eq!(levels, [0, 0, 0, 1, 10, 15, 15, 15]);
    }

    #[test]
    fn a_new_one_is_set_to_twenty() {
        let mut data = Compound::new();
        assert_eq!(SensorData::read(&data).set, 20);
        let new = SensorData { set: -5, temp: 12 };
        new.write(&mut data);
        assert_eq!(SensorData::read(&data), new);
        put(&mut data, SET, Tag::Int(900));
        assert_eq!(SensorData::read(&data).set, 50);
    }

    #[test]
    fn its_files_name_it() {
        let read = |json| serde_json::from_str::<Value>(json).unwrap();
        let loot = read(include_str!(
            "../data/kubache_climate/loot_table/blocks/temperature_sensor.json"
        ));
        assert_eq!(loot["pools"][0]["entries"][0]["name"], ID);
        let recipe = read(include_str!(
            "../data/kubache_climate/recipe/temperature_sensor.json"
        ));
        assert_eq!(recipe["result"]["id"], ID);
    }
}
