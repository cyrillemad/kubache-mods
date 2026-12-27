//! Joins the engine, Create and the climate, which do not know of each other.

use climate::cover;
use climate::growth::{self, Answer, Ask};
use climate::heater::{self, look};
use climate::links::{BurnerFuel, Links};
use climate::sensor;
use climate::skies;
use climate::withered::{self, Remains};
use create::{ForeignDial, Withered};
use sunrise_gameplay_common::placement::{Growth, GrowthAsk, IceNote, SkyAnswer, SkyAsk};

/// The climate decides how plants grow.
pub fn growth(ask: &GrowthAsk) -> Growth {
    let answer = growth::answer(Ask {
        dimension: ask.dimension,
        pos: ask.pos,
        block: ask.block,
        from: ask.from,
        now: ask.now,
        left: ask.left,
        harm: ask.harm,
        note: ask.note,
    });
    match answer {
        Answer::Still { left, harm, note, look } => Growth::Still { left, harm, note, look },
        Answer::Grown { at, harm, note } => Growth::Grown { at, harm, note },
        Answer::Wait { until } => Growth::Wait { until },
        Answer::Dead { state, drop } => Growth::Dead { state, drop },
    }
}

/// The climate decides whether it rains or snows, and whether water freezes.
pub fn sky(ask: &SkyAsk) -> Option<SkyAnswer> {
    let sky = match ask.is_client {
        true => skies::sky(ask.dimension, ask.biome, ask.temperature, ask.pos),
        false => cover::sky(ask.dimension, ask.pos),
    }?;
    Some(SkyAnswer {
        snows: sky.snows,
        freezes: sky.freezes,
        thaws: sky.thaws,
        layers: sky.layers,
    })
}

pub fn ice(dimension: &str, pos: [i32; 3], note: IceNote) {
    cover::note_ice(dimension, pos, note == IceNote::Froze);
}

/// Only ice that froze by the climate melts by it.
pub fn may_melt(dimension: &str, pos: [i32; 3]) -> bool {
    cover::may_melt(dimension, pos)
}

/// The climate knows what died of cold and heat, and when it is worth planting again.
pub fn withered(dimension: &str, pos: [i32; 3], block: &str, crop: &str) -> Withered {
    match withered::replant(dimension, pos, block, crop) {
        Remains::None => Withered::No,
        Remains::Leave => Withered::Leave,
        Remains::Plant(plant) => Withered::Replant(plant.to_owned()),
    }
}

/// Blaze burners in rooms burn their fuel while nobody is there.
pub fn climate_links() -> Links {
    Links {
        burner_fuel: |dimension, p| {
            let fuel = create::burner_fuel(dimension, p)?;
            Some(BurnerFuel { special: fuel.special, normal: fuel.normal, endless: fuel.endless })
        },
        burn_burner: create::burn_burner,
    }
}

/// Heaters and temperature sensors are set and read by goggles as Create's own machines are.
pub fn climate_dials() -> impl Iterator<Item = ForeignDial> {
    let sensor = ForeignDial {
        block: sensor::ID,
        slot: sensor::look::dial_slot,
        label: sensor::look::LABEL,
        min: sensor::look::MIN,
        max: sensor::look::MAX,
        step: 1,
        read: sensor::look::dial,
        write: sensor::set_dial,
        goggles: |data, _| sensor::look::lines(data),
    };
    let heaters = heater::IDS.into_iter().map(|block| ForeignDial {
        block,
        slot: look::dial_slot,
        label: look::LABEL,
        min: look::MIN,
        max: look::MAX,
        step: look::STEP,
        read: look::dial,
        write: |host, level, pos, value| {
            heater::set_dial(host, level, pos, value);
        },
        goggles: look::lines,
    });
    heaters.chain([sensor])
}
