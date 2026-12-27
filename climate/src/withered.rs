//! Withered crops: what is left of a plant that cold or heat has killed. The block knows its plant,
//! gives one seed of it, and lets a machine plant it again once it is warm enough.

use mod_api::{BlockPart, CanSurviveEvent, LevelHost, LevelSide, Registrar};

use crate::data;
use crate::growth::speed_now;
use crate::state;

pub(crate) const ID: &str = "kubache_climate:withered_crop";
/// For the plants of mods that this one does not know. Drops nothing.
const OTHER: &str = "other";
/// The values of the property `crop`, and the blocks they stand for. The first one is planted.
const CROPS: [(&str, &[&str]); 15] = [
    ("wheat", &["minecraft:wheat"]),
    ("barley", &["kubache_drinks:barley_crop"]),
    ("carrots", &["minecraft:carrots"]),
    ("potatoes", &["minecraft:potatoes"]),
    ("beetroots", &["minecraft:beetroots"]),
    ("cabbages", &["farmersdelight:cabbages"]),
    ("onions", &["farmersdelight:onions"]),
    ("tomatoes", &["farmersdelight:tomatoes"]),
    ("rice", &["farmersdelight:rice"]),
    (
        "melon_stem",
        &["minecraft:melon_stem", "minecraft:attached_melon_stem"],
    ),
    (
        "pumpkin_stem",
        &["minecraft:pumpkin_stem", "minecraft:attached_pumpkin_stem"],
    ),
    ("grape", &["kubache_drinks:grape_crop"]),
    ("hops", &["kubache_drinks:hops_crop"]),
    ("torchflower", &["minecraft:torchflower_crop"]),
    ("pitcher", &["minecraft:pitcher_crop"]),
];
/// These hang on another block, where withered crops cannot.
const HANGING: [&str; 2] = ["minecraft:cocoa", "farmersdelight:tomatoes_on_rope"];

/// What takes the place of a dead plant that was planted from `seed`: a block state, as in
/// commands, and an item that falls out at once.
pub(crate) fn remains(block: &str, seed: Option<&str>) -> (String, Option<String>) {
    let seed = seed.map(str::to_owned);
    if block.ends_with("_sapling") || block.ends_with("_propagule") {
        return ("minecraft:dead_bush".to_owned(), None);
    }
    if HANGING.contains(&block) {
        return ("minecraft:air".to_owned(), seed);
    }
    match CROPS.iter().find(|(_, blocks)| blocks.contains(&block)) {
        Some((name, _)) => (format!("{ID}[crop={name}]"), None),
        None => (format!("{ID}[crop={OTHER}]"), seed),
    }
}

/// What a machine that harvests and plants again does with a block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Remains {
    /// These are no withered crops.
    None,
    /// It is still too cold or too hot here.
    Leave,
    /// This block grows here now.
    Plant(&'static str),
}

/// `crop` is the property of that name. Must be asked on the server thread.
pub fn replant(dimension: &str, p: [i32; 3], block: &str, crop: &str) -> Remains {
    if block != ID {
        return Remains::None;
    }
    let Some((_, blocks)) = CROPS.iter().find(|(name, _)| *name == crop) else {
        return Remains::Leave;
    };
    let plant = blocks[0];
    let has_row = state::with(|climate| climate.tables.crops.crop(plant).is_some());
    if has_row != Some(true) || !data::settings().values.crop_growth {
        return Remains::Plant(plant);
    }
    match speed_now(dimension, p, plant) {
        Some(speed) if speed > 0.0 => Remains::Plant(plant),
        _ => Remains::Leave,
    }
}

pub(crate) fn register(registrar: &mut dyn Registrar) {
    let key = registrar.block_key(ID);
    registrar.block_part(key, Withered);
}

struct Withered;

#[mod_api::sunrise_part]
impl BlockPart for Withered {
    /// Where crops stand. Elsewhere it is as picky as the dead bush.
    fn can_survive(&self, side: LevelSide<'_>, event: &mut CanSurviveEvent) -> Option<bool> {
        let below = [event.pos.x, event.pos.y - 1, event.pos.z];
        let level: &dyn LevelHost = match side {
            LevelSide::Server(level) | LevelSide::Client(level) => level,
        };
        let text = level.state_string(level.block_state(below)?)?;
        carries_crops(&text).then_some(true)
    }
}

/// Farmland of any mod, and the water that rice grows in.
fn carries_crops(state: &str) -> bool {
    let block = state.split('[').next().unwrap_or(state);
    let is_source = !state.contains("level=") || state.contains("level=0");
    block.ends_with("farmland") || (block == "minecraft:water" && is_source)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::OVERWORLD;
    use crate::test_host::TestHost;
    use climate_rules::calendar::{Season, YEAR_TICKS};
    use serde_json::Value;

    const LOOT: &str = include_str!("../data/kubache_climate/loot_table/blocks/withered_crop.json");
    const BLOCK: &str = include_str!("../data/kubache_climate/sunrise/block/withered_crop.json");
    const TABLE: &str = include_str!("../data/kubache_climate/climate/crops.json");

    /// The item that withered crops of this kind give, by the loot table.
    fn loot(crop: &str) -> Vec<String> {
        let table: Value = serde_json::from_str(LOOT).unwrap();
        let pools = table["pools"].as_array().unwrap().iter();
        let pools = pools.filter(|pool| pool["condition"]["state"]["crop"] == crop);
        pools
            .map(|pool| {
                assert_eq!(pool["condition"]["blocks"], ID);
                assert_eq!(pool["rolls"], 1);
                assert_eq!(pool["entries"].as_array().unwrap().len(), 1);
                pool["entries"][0]["name"].as_str().unwrap().to_owned()
            })
            .collect()
    }

    #[test]
    fn every_plant_that_can_die_leaves_one_seed() {
        let (rows, errors) = climate_rules::tables::crops(TABLE);
        assert_eq!(errors, Vec::<String>::new());
        let mut seen = 0;
        for row in rows.iter().filter(|row| row.crop.kill_low.is_some()) {
            for (block, seed) in &row.plants {
                let seed = seed.clone().unwrap();
                let (state, drop) = remains(block, Some(&seed));
                if let Some(crop) = state.strip_prefix("kubache_climate:withered_crop[crop=") {
                    let crop = crop.strip_suffix(']').unwrap();
                    assert_ne!(crop, OTHER, "{block}");
                    assert_eq!((loot(crop), drop), (vec![seed], None), "{block}");
                    seen += 1;
                } else if HANGING.contains(&block.as_str()) {
                    assert_eq!((state.as_str(), drop), ("minecraft:air", Some(seed)));
                } else {
                    assert_eq!((state.as_str(), drop), ("minecraft:dead_bush", None));
                }
            }
        }
        assert_eq!(seen, 17);
    }

    #[test]
    fn a_plant_of_another_mod_drops_its_seed_at_once() {
        let (state, drop) = remains("a:corn", Some("a:corn_seeds"));
        assert_eq!(state, "kubache_climate:withered_crop[crop=other]");
        assert_eq!(drop.as_deref(), Some("a:corn_seeds"));
        assert_eq!(loot(OTHER), Vec::<String>::new());
    }

    #[test]
    fn the_block_has_a_state_for_every_crop() {
        let block: Value = serde_json::from_str(BLOCK).unwrap();
        let values = block["state_properties"]["crop"]["values"].as_array();
        let values: Vec<_> = values.unwrap().iter().filter_map(Value::as_str).collect();
        let names: Vec<_> = CROPS.iter().map(|(name, _)| *name).chain([OTHER]).collect();
        assert_eq!(values, names);
    }

    #[test]
    fn it_stands_where_crops_do() {
        for yes in [
            "minecraft:farmland[moisture=7]",
            "farmersdelight:rich_soil_farmland[moisture=0]",
            "minecraft:water[level=0]",
            "minecraft:water",
        ] {
            assert!(carries_crops(yes), "{yes}");
        }
        for no in [
            "minecraft:water[level=3]",
            "minecraft:air",
            "minecraft:stone",
        ] {
            assert!(!carries_crops(no), "{no}");
        }
    }

    #[test]
    fn a_machine_plants_again_when_the_plant_would_grow() {
        const P: [i32; 3] = [8, 64, 8];
        let ask = |crop| replant(OVERWORLD, P, ID, crop);
        let mut host = TestHost::running();
        crate::api::set_season(&mut host, Season::Winter).unwrap();
        host.now += YEAR_TICKS / 8;
        host.add_chunk([0, 0], 64);
        host.load([0, 0]);
        host.ticks(1);
        // The place is not known yet.
        assert_eq!(ask("wheat"), Remains::Leave);
        host.ticks(1);
        crate::api::tick(&mut host);
        assert_eq!(ask("wheat"), Remains::Leave);
        data::TEST_CROPS.set((false, true));
        assert_eq!(ask("wheat"), Remains::Plant("minecraft:wheat"));
        data::TEST_CROPS.set((true, true));
        crate::api::set_season(&mut host, Season::Summer).unwrap();
        assert_eq!(ask("wheat"), Remains::Plant("minecraft:wheat"));
        assert_eq!(ask("melon_stem"), Remains::Plant("minecraft:melon_stem"));
        assert_eq!(ask(OTHER), Remains::Leave);
        let other = replant(OVERWORLD, P, "minecraft:dead_bush", "");
        assert_eq!(other, Remains::None);
    }
}
