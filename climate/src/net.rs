//! What the server tells its clients: for the tooltips of seeds, and for the look of the seasons. A client without this mod is told
//! nothing and can join all the same.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use mod_api::{Host, PayloadId, PlayerRef, Registrar, ServerHost, ToClient};

use crate::data;
use crate::growth::{self, CropTable};
use crate::seeds::{self, Here, Needs};
use crate::skies::{self, SkyNews};
use crate::state::{self, Climate};

const VERSION: &str = "1";
const CROPS: &str = "kubache_climate:crops";
const HERE: &str = "kubache_climate:here";
const SKY: &str = "kubache_climate:sky";
/// Ticks from one look at a player's place to the next.
const PERIOD: u32 = 100;

struct Channels {
    crops: ToClient<Needs>,
    here: ToClient<Here>,
    sky: ToClient<SkyNews>,
}

static CHANNELS: OnceLock<Channels> = OnceLock::new();

/// The datapacks were loaded, and nobody was told yet.
static IS_NEW: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// Counts the server ticks. The game time stands still in a frozen world.
    static TICK: Cell<u32> = const { Cell::new(0) };
    /// What each player was told last about their place, by uuid.
    static SENT: RefCell<HashMap<u128, Here>> = RefCell::default();
    /// What all players know of the sky.
    static SKY_SENT: RefCell<Option<SkyNews>> = const { RefCell::new(None) };
}

pub(crate) fn register(registrar: &mut dyn Registrar) {
    let mut payloads = registrar.payload_handlers();
    let mut view = payloads.registrar(VERSION).optional();
    let crops = view.play_to_client_typed::<Needs>(PayloadId(CROPS.into()), |needs, _| {
        seeds::hear_needs(&needs);
        Ok(())
    });
    let here = view.play_to_client_typed::<Here>(PayloadId(HERE.into()), |here, _| {
        seeds::hear_here(here);
        Ok(())
    });
    let sky = view.play_to_client_typed::<SkyNews>(PayloadId(SKY.into()), |news, _| {
        skies::hear(news);
        Ok(())
    });
    let _ = CHANNELS.set(Channels { crops, here, sky });
}

pub(crate) fn data_changed() {
    IS_NEW.store(true, Ordering::Relaxed);
}

pub(crate) fn logged_in(host: &mut dyn ServerHost, uuid: u128) {
    SENT.with_borrow_mut(|sent| sent.remove(&uuid));
    let players = host.players().server_players();
    let player = players.into_iter().find(|player| player.uuid() == uuid);
    if let (Some(player), Some(channels)) = (player, CHANNELS.get()) {
        // Refused by a client without the mod.
        let _ = channels.crops.send(host, player, &needs());
        if let Some(news) = state::with(Climate::sky_news) {
            let _ = channels.sky.send(host, player, &news);
        }
    }
}

pub(crate) fn logged_out(uuid: u128) {
    SENT.with_borrow_mut(|sent| sent.remove(&uuid));
}

/// The end of a server tick.
pub(crate) fn tick(host: &mut dyn ServerHost) {
    let Some(channels) = CHANNELS.get() else {
        return;
    };
    if IS_NEW.swap(false, Ordering::Relaxed) {
        let _ = channels.crops.send_to_all(host, &needs());
    }
    let tick = TICK.get().wrapping_add(1) % PERIOD;
    TICK.set(tick);
    if tick == 0
        && let Some(news) = sky_news()
    {
        let _ = channels.sky.send_to_all(host, &news);
    }
    for player in host.players().server_players() {
        if player.entity().id() % PERIOD == tick
            && let Some(here) = news(host, player)
            && channels.here.send(host, player, &here).is_ok()
        {
            SENT.with_borrow_mut(|sent| sent.insert(player.uuid(), here));
        }
    }
}

/// What is new about the sky.
fn sky_news() -> Option<SkyNews> {
    let news = state::with(Climate::sky_news)?;
    let before = SKY_SENT.replace(Some(news.clone()));
    (before.as_ref() != Some(&news)).then_some(news)
}

/// Nothing where the temperature does not matter to plants.
fn needs() -> Needs {
    if !data::settings().values.crop_growth {
        return Needs::default();
    }
    let dies = data::settings().values.crops_die;
    data::tables().crops.needs(dies)
}

/// What a player is to be told of their place. `None` if they know it or do not need it.
fn news(host: &dyn ServerHost, player: PlayerRef) -> Option<Here> {
    if !data::settings().values.crop_growth || !sees_seeds(host, player) {
        return None;
    }
    let level = player.entity().level(host)?;
    let eyes = player.entity().eye_position(host)?;
    let here = growth::here(host, level, eyes.map(|c| c.floor() as i32))?;
    unless_known(player.uuid(), here)
}

/// In tenths of a degree, if that is not what the player was told last.
fn unless_known(uuid: u128, here: Here) -> Option<Here> {
    let tenth = |t: f32| (t * 10.0).round() / 10.0;
    let here = Here {
        temp: tenth(here.temp),
        by_season: here.by_season.map(tenth),
    };
    let is_known = SENT.with_borrow(|sent| sent.get(&uuid) == Some(&here));
    (!is_known).then_some(here)
}

/// Whether there is a seed in the inventory, or a container open that may have some.
fn sees_seeds(host: &dyn ServerHost, player: PlayerRef) -> bool {
    let tables = data::tables();
    let has_seeds = player.with_inventory(host, |inventory| {
        inventory
            .iter()
            .any(|(_, stack)| is_seed(host, &tables.crops, stack.item()))
    });
    has_seeds == Some(true) || {
        let menu = player.container_menu(host);
        menu.and_then(|menu| menu.container_id(host))
            .is_some_and(|id| id != 0)
    }
}

fn is_seed(host: &dyn Host, crops: &CropTable, item: mod_api::ItemKey) -> bool {
    item.id(host).is_some_and(|item| crops.is_seed(item))
}

/// The world is closed.
pub(crate) fn reset() {
    SENT.with_borrow_mut(HashMap::clear);
    SKY_SENT.set(None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_host::TestHost;
    use climate_rules::almanac::DAY;
    use climate_rules::calendar::Season;

    #[test]
    fn the_same_news_is_sent_once() {
        reset();
        let mut host = TestHost::running();
        let mut pass = |ticks| {
            host.now += ticks;
            state::with(|climate| climate.look(host.now));
            sky_news()
        };
        pass(DAY).expect("nobody was told yet");
        assert_eq!(pass(100), None);
        assert_eq!(pass(DAY / 2), None);
        assert!(pass(DAY).is_some(), "the next day");
        let before = pass(100);
        assert_eq!(before, None);
        crate::api::set_season(&mut host, Season::Winter).unwrap();
        assert!(sky_news().is_some());
        reset();
        assert!(sky_news().is_some(), "another world");
    }

    #[test]
    fn the_same_place_is_told_once() {
        reset();
        let here = |temp| Here {
            temp,
            by_season: [11.0, 25.0, 11.0, -3.0],
        };
        let tell = |uuid, temp| {
            let news = unless_known(uuid, here(temp))?;
            SENT.with_borrow_mut(|sent| sent.insert(uuid, news));
            Some(news.temp)
        };
        assert_eq!(tell(1, 12.34), Some(12.3));
        assert_eq!(tell(1, 12.31), None);
        assert_eq!(tell(2, 12.31), Some(12.3));
        assert_eq!(tell(1, 12.36), Some(12.4));
        // Back with a client that knows nothing.
        logged_out(1);
        assert_eq!(tell(1, 12.4), Some(12.4));
    }
}
