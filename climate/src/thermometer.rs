//! The thermometer: while it is held, a line above the hotbar with the season and the temperature.

use std::cell::Cell;
use std::sync::OnceLock;

use climate_rules::calendar::Season;
use mod_api::{
    CreativeTabEditError, CreativeTabOutput, CreativeTabPlacement, CreativeTabVisibility, Hand,
    ItemKey, ItemStack, LevelRef, PlayerRef, Registrar, ServerHost, Text,
};

use crate::commands::{plain, say, season_name};
use crate::heat::{self, Reading, Where};
use crate::heater::look;
use crate::state;

const ID: &str = "kubache_climate:thermometer";
/// The creative tab with the clock and the compasses.
const TOOLS: &str = "minecraft:tools_and_utilities";
/// Ticks from one line to the next.
const PERIOD: u32 = 20;
/// Blocks from which it reads a heater.
const REACH: f64 = 5.0;

#[derive(Clone, Copy)]
struct Keys {
    item: ItemKey,
    clock: ItemKey,
}

static KEYS: OnceLock<Keys> = OnceLock::new();

thread_local! {
    /// Counts the server ticks. The game time stands still in a frozen world.
    static TICK: Cell<u32> = const { Cell::new(0) };
}

pub(crate) fn register(registrar: &mut dyn Registrar) {
    KEYS.get_or_init(|| Keys {
        item: registrar.item_key(ID),
        clock: registrar.item_key("minecraft:clock"),
    });
}

/// Puts the item into the creative tab with the tools, and so into search.
pub(crate) fn creative_tab(tab: &str, output: &mut dyn CreativeTabOutput) {
    if let Some(keys) = KEYS.get() {
        add_to_tab(tab, output, *keys);
    }
}

fn add_to_tab(tab: &str, output: &mut dyn CreativeTabOutput, keys: Keys) {
    if tab == TOOLS {
        add_after(output, keys.item, keys.clock);
    }
}

/// Puts an item into a creative tab after another one, or at the end if that is not there.
pub(crate) fn add_after(output: &mut dyn CreativeTabOutput, item: ItemKey, after: ItemKey) {
    let (Some(stack), Some(anchor)) = (ItemStack::new(item, 1), ItemStack::new(after, 1)) else {
        return;
    };
    // One by one: another mod may have taken the other item out of either list.
    for list in [CreativeTabVisibility::Parent, CreativeTabVisibility::Search] {
        let after = CreativeTabPlacement::After(anchor.clone());
        let placed = output.insert(after, stack.clone(), list);
        if let Err(CreativeTabEditError::MissingAnchor(_)) = placed {
            // Any refusal is logged by the game.
            let _ = output.insert(CreativeTabPlacement::Last, stack.clone(), list);
        }
    }
}

/// The end of a server tick.
pub(crate) fn tick(host: &mut dyn ServerHost) {
    if let Some(keys) = KEYS.get() {
        show(host, keys.item);
    }
}

/// Sends their line to the players whose turn it is.
fn show(host: &mut dyn ServerHost, item: ItemKey) {
    let tick = TICK.get().wrapping_add(1) % PERIOD;
    TICK.set(tick);
    for player in host.players().server_players() {
        if player.entity().id() % PERIOD == tick
            && is_held(host, player, item)
            && let Some(line) = line_for(host, player)
        {
            // Only a text nested too deeply is refused.
            let _ = player.action_bar(host, line);
        }
    }
}

fn is_held(host: &dyn ServerHost, player: PlayerRef, item: ItemKey) -> bool {
    let Some(living) = host.living(player.entity()) else {
        return false;
    };
    [Hand::Main, Hand::Off]
        .into_iter()
        .any(|hand| living.with_hand_item(host, hand, |stack| stack.item() == item) == Some(true))
}

fn line_for(host: &dyn ServerHost, player: PlayerRef) -> Option<Text> {
    let now = state::now(host)?;
    let (season, (day, days)) = state::with(|climate| {
        let journal = &climate.journal;
        (journal.season_at(now), journal.day_of_season(now))
    })?;
    let level = player.entity().level(host)?;
    if let Some(line) = heater_line(host, level, player) {
        return Some(line);
    }
    let eyes = player.entity().eye_position(host)?;
    let reading = heat::reading(host, level, eyes.map(|c| c.floor() as i32))?;
    Some(line(reading, season, day, days))
}

/// Of the heater that the player looks at.
fn heater_line(host: &dyn ServerHost, level: LevelRef, player: PlayerRef) -> Option<Text> {
    let hit = player.entity().pick(host, REACH, false)?;
    look::line_at(host, level, hit.block)
}

fn line(reading: Reading, season: Season, day: u32, total: u32) -> Text {
    let date = say("now", vec![season_name(season), plain(day), plain(total)]);
    let mut arguments = vec![date, degrees(reading.temperature)];
    let key = match reading.place {
        Where::Room { cells, openings } => {
            arguments.push(plain(cells));
            match openings {
                0 => "thermometer.room",
                _ => "thermometer.room_with_openings",
            }
        }
        Where::Unclosed => "thermometer.unclosed",
        Where::Underground => "thermometer.underground",
        Where::Outdoors => "thermometer.outdoors",
    };
    say(key, arguments)
}

/// Whole degrees, with a true minus sign.
pub(crate) fn degrees(temperature: f32) -> Text {
    plain((temperature.round() as i32).to_string().replace('-', "−"))
}

#[cfg(test)]
pub(crate) mod tests;
