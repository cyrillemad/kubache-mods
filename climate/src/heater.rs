//! Heaters: blocks that burn liquid fuel and warm the room they stand in. To the rooms one is a
//! source like any other, by the `power` of its block. No heater ticks: it is looked at when its
//! fuel, its dial or its redstone changes, and when its fuel comes to an end.

pub mod burn;
pub(crate) mod list;
pub mod look;
mod tank;

use std::sync::OnceLock;

use climate_rules::search::Pos;
use mod_api::{
    AnalogOutputEvent, BlockEntityOnLoadEvent, BlockEntityPart, BlockEntityRef,
    BlockEntitySideScope, BlockEntitySubmitEvent, BlockEntityUpdateTagEvent, BlockKey, BlockPart,
    BlockState, BlockUpdateFlags, ClientHost, Compound, CreativeTabOutput, Direction, FLUIDS,
    HasAnalogOutputEvent, Host, HostSide, InteractionResult, ItemKey, LevelHost, LevelRandomHost,
    LevelRef, LevelWriteHost, NeighborChangedEvent, Registrar, ServerHost, Tag, UseItemOnEvent,
    fluid_util,
};

use crate::data;
use crate::ground::{level_of, with_level};
use crate::saved::put;
use crate::{sensor, state, thermometer};
use burn::{DIESEL, HeaterData};

const ENTITY: &str = "kubache_climate:heater";
/// The casings and how much of the heat of the fuel they give.
const CASINGS: [(&str, f64); 3] = [(IDS[0], 0.75), (IDS[1], 0.88), (IDS[2], 1.0)];
pub const IDS: [&str; 3] = [
    "kubache_climate:andesite_heater",
    "kubache_climate:copper_heater",
    "kubache_climate:brass_heater",
];
/// The creative tab with the furnaces, and the block they go after.
const TAB: &str = "minecraft:functional_blocks";
const AFTER: &str = "minecraft:blast_furnace";

struct Keys {
    blocks: [BlockKey; 3],
    items: [ItemKey; 3],
    after: ItemKey,
}

static KEYS: OnceLock<Keys> = OnceLock::new();

pub(crate) fn register(registrar: &mut dyn Registrar) {
    let blocks = IDS.map(|id| registrar.block_key(id));
    let kind = registrar.block_entity_type(ENTITY).blocks(&IDS).build();
    for block in blocks {
        registrar.block_part(block, Heater);
    }
    if let Err(e) = registrar.block_entity_part(&kind, HeaterEntity) {
        log::error!("Kubache Climate: the game refused the heaters: {e:?}");
    }
    registrar.block_entity_capability(&FLUIDS, &kind, tank::offer);
    let items = IDS.map(|id| registrar.item_key(id));
    let after = registrar.item_key(AFTER);
    let _ = KEYS.set(Keys {
        blocks,
        items,
        after,
    });
}

pub(crate) fn creative_tab(tab: &str, output: &mut dyn CreativeTabOutput) {
    if let Some(keys) = KEYS.get().filter(|_| tab == TAB) {
        // Each goes right after the furnace.
        for item in keys.items {
            thermometer::add_after(output, item, keys.after);
        }
    }
}

/// How much of the heat of its fuel this block gives. `None` if it is no heater.
fn efficiency(block: BlockKey) -> Option<f64> {
    let casing = KEYS.get()?.blocks.iter().position(|b| *b == block)?;
    Some(CASINGS[casing].1)
}

pub(crate) fn is_heater(block: BlockKey) -> bool {
    efficiency(block).is_some()
}

/// The side it looks to, of a block state as text.
fn facing(state: &str) -> Option<&str> {
    let mut properties = state.split(['[', ',', ']']);
    properties.find_map(|property| property.strip_prefix("facing="))
}

/// Takes note of a heater that is gone.
pub(crate) fn block_changed(dimension: &str, p: Pos, old: BlockState, new: BlockState) {
    if efficiency(old.block()).is_some() && old.block() != new.block() {
        with_level(dimension, |level| level.heaters.changed(p));
    }
}

/// A heater in the world.
struct At {
    entity: BlockEntityRef,
    efficiency: f64,
    /// All that the block entity keeps.
    saved: Compound,
}

fn find(host: &dyn ServerHost, level: LevelRef, p: Pos) -> Option<At> {
    let efficiency = efficiency(level.block_state(host, p)?.block())?;
    let entity = host.block_entity(level, p)?;
    let saved = entity.data(host)?;
    Some(At {
        entity,
        efficiency,
        saved,
    })
}

impl At {
    fn write(&self, host: &mut dyn ServerHost, data: &HeaterData) {
        let mut saved = self.saved.clone();
        data.write(&mut saved);
        if let Err(e) = self.entity.replace_data_quiet(host, saved) {
            log::error!("Kubache Climate: a heater was not saved: {e:?}");
        }
    }

    /// Power times ticks of a mB of this fluid; 0 if it is no fuel.
    fn per_mb(&self, host: &dyn Host, fluid: &str) -> f64 {
        let tables = data::tables();
        let heat = host.fluid_key(fluid).and_then(|key| tables.fuels.get(&key));
        heat.map_or(0.0, |heat| heat * self.efficiency * DIESEL)
    }
}

/// Changes what a heater holds, with its tank as of now. `None` if there is no heater.
fn edit<R>(
    host: &mut dyn ServerHost,
    level: LevelRef,
    p: Pos,
    f: impl FnOnce(&dyn ServerHost, &At, &mut HeaterData) -> R,
) -> Option<R> {
    let at = find(host, level, p)?;
    let dimension = level.dimension().id(host)?.to_owned();
    let old = now_in(host, &dimension, p, &at);
    let mut new = old.clone();
    let result = f(host, &at, &mut new);
    if new != old {
        at.write(host, &new);
        with_level(&dimension, |level| level.heaters.changed(p));
    }
    Some(result)
}

/// Its tank as of now, or as of the last look while it is not known what it burned since.
fn now_in(host: &dyn ServerHost, dimension: &str, p: Pos, at: &At) -> HeaterData {
    let data = HeaterData::read(&at.saved);
    let is_settled = with_level(dimension, |level| level.heaters.is_settled(p)) == Some(true);
    match state::now(host) {
        Some(now) if is_settled => data.burn(now),
        _ => data,
    }
}

/// Turns the dial, per cent. Whether there is a heater.
pub fn set_dial(host: &mut dyn ServerHost, level: LevelRef, p: Pos, value: i32) -> bool {
    let turned = edit(host, level, p, |_, _, data| {
        data.dial = burn::on_the_dial(value);
    });
    turned.is_some()
}

/// Looks at the heaters of the level in place that have something to do. After the rooms, so
/// that what those tell is there.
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
    let due = with_level(&dimension, |level| level.heaters.due(now));
    for (p, is_changed) in due.unwrap_or_default() {
        look(host, level, &dimension, now, p, is_changed);
    }
}

fn look(
    host: &mut dyn ServerHost,
    level: LevelRef,
    dimension: &str,
    now: i64,
    p: Pos,
    is_changed: bool,
) {
    let Some(at) = find(host, level, p) else {
        with_level(dimension, |level| {
            level.heaters.forget(p);
            level.heat.supply(now, p, None);
        });
        return;
    };
    let old = HeaterData::read(&at.saved);
    let settled = with_level(dimension, |level| {
        let is_away = level.heat.is_away_source(p);
        let was_settled = level.heaters.is_settled(p);
        let data = level.heaters.settle(now, p, is_away, &old)?;
        Some((data, was_settled))
    });
    let Some((mut data, was_settled)) = settled.flatten() else {
        return;
    };
    data.signal = level.best_neighbor_signal(host, p).unwrap_or(0);
    // Next to a chunk that is not loaded it keeps what it was told.
    if let Some((limit, lever)) = sensor::limit_at(host, level, p) {
        (data.limit, data.lever) = (limit, lever);
    }
    data.per_mb = match &data.fluid {
        Some(fluid) => at.per_mb(host, fluid),
        None => 0.0,
    };
    let is_news = with_level(dimension, |level| {
        level.heat.supply(now, p, Some(data.supply()));
        level.heaters.wake(p, data.next_look());
        level.heaters.set_level(p, data.level())
    });
    // The rest follows from what was written last.
    if !was_settled || !data.is_like(&old) {
        at.write(host, &data);
    }
    // Tells the comparators.
    if is_news == Some(true) {
        let _ = at.entity.set_changed(host);
    }
    if is_changed || !data.is_like(&old) {
        let _ = at.entity.sync(host);
    }
    let power = data.power().to_string();
    let flags = BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS;
    if let Err(e) = level.set_block_property(host, p, "power", &power, flags) {
        log::warn!("Kubache Climate: the heater at {p:?} keeps its look: {e:?}");
    }
}

struct Heater;

#[mod_api::sunrise_part]
impl BlockPart for Heater {
    /// A bucket fills the tank or takes fuel out of it, from any side.
    fn use_item_on(
        &self,
        host: HostSide<'_>,
        event: &mut UseItemOnEvent<'_>,
    ) -> Option<InteractionResult> {
        let HostSide::Server(host) = host else {
            return None;
        };
        let click = event.click;
        let player = host.player(click.player)?;
        let level = player.level(&*host)?;
        if player.is_spectator(&*host)?
            || !player.may_build(&*host)?
            || !player.may_interact_at(&*host, click.pos)?
        {
            return None;
        }
        let side = Some(Direction::Up);
        fluid_util::interact_with_fluid_handler(host, player, click.hand, level, click.pos, side)
            .then_some(InteractionResult::Success)
    }

    fn neighbor_changed(&self, _: &mut dyn LevelWriteHost, event: &mut NeighborChangedEvent) {
        let p = [event.pos.x, event.pos.y, event.pos.z];
        with_level(event.dimension.key().id(), |level| level.heaters.changed(p));
    }

    fn has_analog_output(&self, _: &dyn LevelHost, event: &mut HasAnalogOutputEvent) {
        event.output = true;
    }

    /// How full the tank is.
    fn analog_output(&self, _: &mut dyn LevelRandomHost, event: &mut AnalogOutputEvent) {
        let p = [event.pos.x, event.pos.y, event.pos.z];
        let level = with_level(event.dimension.key().id(), |level| level.heaters.level(p));
        event.output = level.unwrap_or(0);
    }
}

struct HeaterEntity;

#[mod_api::sunrise_part]
impl BlockPart for HeaterEntity {}

#[mod_api::sunrise_part]
impl BlockEntityPart for HeaterEntity {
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
        if let Some(dimension) = level.dimension().id(&*host) {
            state::with(|climate| level_of(climate, dimension).heaters.loaded(p));
        }
    }

    fn block_entity_update_tag(
        &self,
        event: &mut BlockEntityUpdateTagEvent<'_>,
    ) -> Option<Compound> {
        Some(for_clients(event.entity.nbt()))
    }

    fn block_entity_submit(&self, host: &dyn ClientHost, event: &mut BlockEntitySubmitEvent<'_>) {
        let state = host.block_state_string(event.state).unwrap_or_default();
        let dial = HeaterData::read(event.entity.nbt()).dial;
        look::draw(&mut *event.draw, &state, dial);
    }
}

/// The client merges it into what it has, so nothing may be left out.
fn for_clients(saved: &Compound) -> Compound {
    let data = HeaterData::read(saved);
    let mut told = Compound::new();
    data.write(&mut told);
    if data.limit.is_none() {
        put(&mut told, burn::LIMIT, Tag::Float(f32::NAN.to_bits()));
    }
    told
}

#[cfg(test)]
mod tests {
    use super::*;
    use climate_rules::tables;
    use serde_json::Value;

    const HEAT: &str = include_str!("../data/kubache_climate/climate/heat_sources.json");
    /// The block, its loot table and its recipe, in the order of `CASINGS`.
    const FILES: [[&str; 3]; 3] = [
        [
            include_str!("../data/kubache_climate/sunrise/block/andesite_heater.json"),
            include_str!("../data/kubache_climate/loot_table/blocks/andesite_heater.json"),
            include_str!("../data/kubache_climate/recipe/andesite_heater.json"),
        ],
        [
            include_str!("../data/kubache_climate/sunrise/block/copper_heater.json"),
            include_str!("../data/kubache_climate/loot_table/blocks/copper_heater.json"),
            include_str!("../data/kubache_climate/recipe/copper_heater.json"),
        ],
        [
            include_str!("../data/kubache_climate/sunrise/block/brass_heater.json"),
            include_str!("../data/kubache_climate/loot_table/blocks/brass_heater.json"),
            include_str!("../data/kubache_climate/recipe/brass_heater.json"),
        ],
    ];

    #[test]
    fn every_power_of_every_casing_warms_as_much_as_it_burns() {
        let rules = tables::heat_sources(HEAT).unwrap();
        for ((id, _), files) in CASINGS.iter().zip(FILES) {
            let [block, loot, recipe] = files.map(|f| serde_json::from_str::<Value>(f).unwrap());
            let powers = block["state_properties"]["power"]["values"].as_array();
            assert_eq!(powers.unwrap().len(), 11);
            for power in powers.unwrap().iter().map(|p| p.as_str().unwrap()) {
                let rule = rules.iter().find(|rule| {
                    rule.block == *id && rule.state == [("power".to_owned(), power.to_owned())]
                });
                let heat = rule.map_or(0.0, |rule| rule.heat);
                assert_eq!(
                    heat,
                    power.parse::<f32>().unwrap() * burn::STEP,
                    "{id} {power}"
                );
            }
            assert_eq!(loot["pools"][0]["entries"][0]["name"], *id);
            assert_eq!(recipe["result"]["id"], *id);
        }
    }

    #[test]
    fn a_client_forgets_what_is_gone() {
        let mut client = Compound::new();
        let mut tell = |data: &HeaterData| {
            let mut saved = Compound::new();
            data.write(&mut saved);
            client.extend(for_clients(&saved));
            HeaterData::read(&client)
        };
        let full = HeaterData {
            fluid: Some("a:diesel".to_owned()),
            mb: 10.0,
            per_mb: DIESEL,
            limit: Some(20.0),
            ..Default::default()
        };
        assert_eq!(tell(&full), full);
        assert_eq!(tell(&HeaterData::default()), HeaterData::default());
    }
}
