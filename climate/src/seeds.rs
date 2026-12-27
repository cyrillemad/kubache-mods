//! What the tooltip of a seed tells: how it grows here and, with Shift, what it needs.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use climate_rules::calendar::Season;
use climate_rules::crops::Crop;
use mod_api::{ClientHost, ItemTooltipEvent, Text, Wire};

use crate::commands::say;
use crate::thermometer::degrees;

/// From this speed on a plant grows well.
const WELL: f32 = 0.8;

// Tooltip colours are 0xAABBGGRR.
const GREEN: u32 = 0xFF55_FF55;
const YELLOW: u32 = 0xFF55_FFFF;
const RED: u32 = 0xFF55_55FF;
const GRAY: u32 = 0xFFAA_AAAA;

/// The needs of all seeds, as the server tells them.
#[derive(Clone, Debug, Default, PartialEq, Wire)]
pub struct Needs {
    pub rows: Vec<Need>,
}

/// What these seeds need, in °C.
#[derive(Clone, Debug, PartialEq, Wire)]
pub struct Need {
    pub seeds: Vec<String>,
    pub kill_low: Option<f32>,
    pub min: f32,
    pub best_low: f32,
    pub best_high: f32,
    pub max: f32,
    pub kill_high: Option<f32>,
}

impl Need {
    pub fn new(seeds: Vec<String>, crop: &Crop) -> Self {
        Need {
            seeds,
            kill_low: crop.kill_low,
            min: crop.min,
            best_low: crop.best_low,
            best_high: crop.best_high,
            max: crop.max,
            kill_high: crop.kill_high,
        }
    }

    fn crop(&self) -> Crop {
        Crop {
            kill_low: self.kill_low,
            min: self.min,
            best_low: self.best_low,
            best_high: self.best_high,
            max: self.max,
            kill_high: self.kill_high,
        }
    }
}

/// How warm it is for plants where the player is.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct Here {
    pub temp: f32,
    /// Outdoors in the middle of each season.
    pub by_season: [f32; 4],
}

#[derive(Default)]
struct Told {
    crops: HashMap<String, Crop>,
    here: Option<Here>,
}

/// What the server has told this client.
static TOLD: Mutex<Option<Told>> = Mutex::new(None);

fn told<R>(f: impl FnOnce(&mut Told) -> R) -> R {
    let mut told = TOLD.lock().unwrap_or_else(PoisonError::into_inner);
    f(told.get_or_insert_default())
}

pub(crate) fn hear_needs(needs: &Needs) {
    let crops = needs.rows.iter().flat_map(|need| {
        let crop = need.crop();
        need.seeds.iter().map(move |seed| (seed.clone(), crop))
    });
    let crops = crops.collect();
    told(|told| told.crops = crops);
}

pub(crate) fn hear_here(here: Here) {
    told(|told| told.here = Some(here));
}

/// The client has left the server.
pub(crate) fn forget() {
    told(|told| *told = Told::default());
}

pub(crate) fn item_tooltip(host: &dyn ClientHost, event: &mut ItemTooltipEvent<'_>) {
    let Some(item) = event.stack.item().id(host) else {
        return;
    };
    let known = told(|told| Some((*told.crops.get(item)?, told.here)));
    let Some((crop, here)) = known else {
        return;
    };
    for (line, color) in lines(&crop, here.as_ref(), host.modifiers().shift()) {
        // Only a text nested too deeply is refused.
        let _ = event.lines.push(line, color);
    }
}

fn lines(crop: &Crop, here: Option<&Here>, shift: bool) -> Vec<(Text, u32)> {
    let mut lines = Vec::new();
    if let Some(here) = here {
        let speed = crop.speed(here.temp);
        let (key, color) = match () {
            () if crop.is_deadly(here.temp) => ("seeds.dies", RED),
            () if speed >= WELL => ("seeds.well", GREEN),
            () if speed > 0.0 => ("seeds.slowly", YELLOW),
            () => ("seeds.not", GRAY),
        };
        lines.push((say(key, vec![]), color));
    }
    if !shift {
        return lines;
    }
    let mut tell = |key: &str, temperatures: &[f32]| {
        let temperatures = temperatures.iter().map(|t| degrees(*t)).collect();
        lines.push((say(key, temperatures), GRAY));
    };
    tell("seeds.best", &[crop.best_low, crop.best_high]);
    tell("seeds.limits", &[crop.min, crop.max]);
    match (crop.kill_low, crop.kill_high) {
        (Some(low), Some(high)) => tell("seeds.deadly", &[low, high]),
        (Some(low), None) => tell("seeds.deadly_cold", &[low]),
        (None, Some(high)) => tell("seeds.deadly_heat", &[high]),
        (None, None) => {}
    }
    if let Some(here) = here {
        lines.push((outdoors(crop, here), GRAY));
    }
    lines
}

/// The seasons in which it grows outdoors.
fn outdoors(crop: &Crop, here: &Here) -> Text {
    let seasons = Season::ALL.into_iter().zip(here.by_season);
    let grows = seasons.filter(|(_, temp)| crop.speed(*temp) > 0.0);
    let names: Vec<Text> = grows
        .map(|(season, _)| say(&format!("seeds.{}", season.name()), vec![]))
        .collect();
    match names.len() {
        0 => say("seeds.outdoors_never", names),
        4 => say("seeds.outdoors_always", vec![]),
        n => say(&format!("seeds.outdoors_{n}"), names),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::thermometer::tests::{EN, RU, read};

    const WHEAT: Crop = Crop {
        kill_low: Some(-2.0),
        min: 4.0,
        best_low: 14.0,
        best_high: 24.0,
        max: 32.0,
        kill_high: Some(42.0),
    };

    /// A temperate place at this temperature.
    fn at(temp: f32) -> Here {
        Here {
            temp,
            by_season: [11.0, 25.0, 11.0, -3.0],
        }
    }

    fn told(crop: &Crop, here: Option<Here>, shift: bool, language: &str) -> Vec<String> {
        let lines = lines(crop, here.as_ref(), shift);
        lines.iter().map(|(line, _)| read(line, language)).collect()
    }

    #[test]
    fn one_line_says_how_it_grows_here() {
        let line = |temp| told(&WHEAT, Some(at(temp)), false, RU);
        assert_eq!(line(20.0), ["Здесь: растёт хорошо"]);
        // 0.8 and just below.
        assert_eq!(line(12.0), ["Здесь: растёт хорошо"]);
        assert_eq!(line(11.9), ["Здесь: растёт медленно"]);
        assert_eq!(line(4.0), ["Здесь: не растёт"]);
        assert_eq!(line(-2.0), ["Здесь: не растёт"]);
        assert_eq!(line(-2.1), ["Здесь: погибнет"]);
        assert_eq!(line(43.0), ["Здесь: погибнет"]);
        assert_eq!(told(&WHEAT, Some(at(20.0)), false, EN), ["Grows well here"]);
    }

    #[test]
    fn nothing_deadly_is_told_where_plants_do_not_die() {
        let hardy = Crop {
            kill_low: None,
            kill_high: None,
            ..WHEAT
        };
        assert_eq!(
            told(&hardy, Some(at(-30.0)), false, RU),
            ["Здесь: не растёт"]
        );
        assert_eq!(told(&hardy, None, true, RU).len(), 2);
    }

    #[test]
    fn shift_tells_what_it_needs() {
        let want = [
            "Здесь: растёт хорошо",
            "Лучше всего: от 14 до 24 °C",
            "Растёт: от 4 до 32 °C",
            "Гибнет: ниже −2 и выше 42 °C",
            "На улице растёт: весна, лето, осень",
        ];
        assert_eq!(told(&WHEAT, Some(at(20.0)), true, RU), want);
        let want = [
            "Grows well here",
            "Best: 14 to 24 °C",
            "Grows: 4 to 32 °C",
            "Dies: below −2 and above 42 °C",
            "Grows outdoors in: spring, summer, autumn",
        ];
        assert_eq!(told(&WHEAT, Some(at(20.0)), true, EN), want);
    }

    #[test]
    fn without_the_place_only_the_needs_are_told() {
        assert_eq!(told(&WHEAT, None, false, RU), [""; 0]);
        assert_eq!(told(&WHEAT, None, true, RU).len(), 3);
    }

    #[test]
    fn plants_that_know_one_deadly_side() {
        let tender = Crop {
            kill_high: None,
            ..WHEAT
        };
        let hardy = Crop {
            kill_low: None,
            ..WHEAT
        };
        assert_eq!(told(&tender, None, true, RU)[2], "Гибнет: ниже −2 °C");
        assert_eq!(told(&hardy, None, true, RU)[2], "Гибнет: выше 42 °C");
    }

    #[test]
    fn some_places_are_good_all_year_and_some_never() {
        let mut here = at(20.0);
        here.by_season = [20.0; 4];
        let last = |here| told(&WHEAT, Some(here), true, RU).pop().unwrap();
        assert_eq!(last(here), "На улице растёт круглый год");
        here.by_season = [-9.0; 4];
        assert_eq!(last(here), "На улице не растёт");
    }

    #[test]
    fn what_the_server_told_is_forgotten_with_it() {
        let need = Need::new(vec!["minecraft:wheat_seeds".into()], &WHEAT);
        hear_needs(&Needs { rows: vec![need] });
        hear_here(at(20.0));
        let known =
            || super::told(|told| (told.crops.get("minecraft:wheat_seeds").copied(), told.here));
        assert_eq!(known(), (Some(WHEAT), Some(at(20.0))));
        forget();
        assert_eq!(known(), (None, None));
    }
}
