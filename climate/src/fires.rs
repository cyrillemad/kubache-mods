//! The fuel of blaze burners and furnaces in rooms: what they have, and what they burned while
//! nobody was there. Heaters tell of theirs themselves.

use std::collections::BTreeSet;

use climate_rules::away::Supply;
use climate_rules::rooms::Rooms;
use climate_rules::search::Pos;
use mod_api::{BlockEntityRef, Compound, LevelRef, ServerHost, Tag};

use crate::data::Tables;
use crate::ground::with_level;
use crate::heater;
use crate::links::{self, BurnerFuel};
use crate::saved::{get, put};

/// Ticks within which every source of the rooms is looked at.
const ROUND: i64 = 200;
/// The ticks that a furnace burns on.
const LIT: &str = "lit_time_remaining";

/// The sources of a level that are to be looked at.
#[derive(Default)]
pub(crate) struct Fires {
    /// Their blocks have changed.
    changed: BTreeSet<Pos>,
    /// Those left of this round.
    round: Vec<Pos>,
    a_tick: usize,
    next_round: i64,
}

impl Fires {
    pub fn changed(&mut self, p: Pos) {
        self.changed.insert(p);
    }

    /// Those to look at now. `all` has the sources of the rooms.
    fn due(&mut self, now: i64, all: impl FnOnce() -> Vec<Pos>) -> Vec<Pos> {
        if now >= self.next_round {
            self.round = all();
            self.a_tick = self.round.len().div_ceil(ROUND as usize);
            self.next_round = now + ROUND;
        }
        let left = self.round.len().saturating_sub(self.a_tick);
        let mut due = self.round.split_off(left);
        due.extend(std::mem::take(&mut self.changed));
        due
    }
}

/// Tells the rooms what some of their sources have to burn.
pub(crate) fn look(
    host: &dyn ServerHost,
    level: LevelRef,
    dimension: &str,
    tables: &Tables,
    now: i64,
    fires: &mut Fires,
    rooms: &mut Rooms,
) {
    for p in fires.due(now, || rooms.heated_by().collect()) {
        let Some(state) = level.block_state(host, p) else {
            continue;
        };
        if heater::is_heater(state.block()) {
            continue;
        }
        let heat = tables.cells.cell(state).heat;
        let fuel = match burner(dimension, p) {
            _ if heat <= 0.0 => None,
            Some(burner) => of_burner(heat, burner),
            None => lit(host, level, p).map(|(_, ticks)| f64::from(heat) * f64::from(ticks)),
        };
        let supply = |fuel| Supply {
            heat,
            fuel,
            limit: None,
        };
        rooms.supply(now, p, fuel.map(supply));
    }
}

fn burner(dimension: &str, p: Pos) -> Option<BurnerFuel> {
    (links::get()?.burner_fuel)(dimension, p)
}

/// Power times ticks of a burner that gives `heat` now. `None` if it burns for ever.
fn of_burner(heat: f32, burner: BurnerFuel) -> Option<f64> {
    if burner.endless {
        return None;
    }
    let normal = match burner.special {
        0 => heat,
        _ => heat / 2.0,
    };
    Some(f64::from(normal) * (2 * burner.special + burner.normal) as f64)
}

/// A furnace that burns, and for how many ticks it does.
fn lit(host: &dyn ServerHost, level: LevelRef, p: Pos) -> Option<(BlockEntityRef, i32)> {
    let entity = host.block_entity(level, p)?;
    match get(&entity.data(host)?, LIT) {
        Some(&Tag::Int(ticks)) if ticks > 0 => Some((entity, ticks)),
        _ => None,
    }
}

/// The room of the source at `p` is back, and its chunk was away for so many ticks.
pub(crate) fn spent(
    host: &mut dyn ServerHost,
    level: LevelRef,
    dimension: &str,
    p: Pos,
    away: i64,
) {
    if let Some(links) = links::get().filter(|_| burner(dimension, p).is_some()) {
        (links.burn_burner)(dimension, p, away);
    } else if let Some((entity, ticks)) = lit(host, level, p) {
        // The last tick is the game's: it puts the furnace out or takes the next fuel.
        let left = (i64::from(ticks) - away).max(1);
        let mut data = Compound::new();
        put(&mut data, LIT, Tag::Int(left as i32));
        if let Err(e) = entity.merge_data_quiet(host, data) {
            log::warn!("Kubache Climate: the furnace at {p:?} keeps its fuel: {e:?}");
        }
    }
    with_level(dimension, |level| level.fires.changed(p));
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use super::*;
    use crate::heat::tests::{FIRE, INSIDE, greenhouse, restart};
    use crate::links::Links;
    use crate::test_host::{BURNER_LIT, FURNACE_LIT, GLASS, TestHost};

    thread_local! {
        static BURNERS: RefCell<HashMap<Pos, BurnerFuel>> = RefCell::default();
        static BURNED: RefCell<Vec<(String, Pos, i64)>> = RefCell::default();
    }

    fn put_burner(p: Pos, normal: i64) {
        links::install(Links {
            burner_fuel: |_, p| BURNERS.with_borrow(|burners| burners.get(&p).copied()),
            burn_burner: |dimension, p, ticks| {
                BURNED.with_borrow_mut(|b| b.push((dimension.to_owned(), p, ticks)));
                BURNERS.with_borrow_mut(|b| b.insert(p, BurnerFuel::default()));
            },
        });
        let fuel = BurnerFuel {
            normal,
            ..Default::default()
        };
        BURNERS.with_borrow_mut(|b| b.insert(p, fuel));
    }

    /// Takes the chunk away and brings it back.
    fn away(host: &mut TestHost, ticks: u32) {
        let blocks = host.unload([0, 0]);
        host.ticks(ticks);
        host.levels[0].chunks.insert([0, 0], blocks);
        host.load([0, 0]);
        // The room is found again within a few ticks.
        host.ticks(20);
    }

    fn temperature(host: &TestHost) -> f32 {
        let reading = crate::heat::reading(host, host.level_ref(), INSIDE);
        reading.expect("the chunk is loaded").temperature
    }

    #[test]
    fn every_source_has_its_turn_in_a_round() {
        let all: Vec<Pos> = (0..1000).map(|x| [x, 64, 0]).collect();
        let mut fires = Fires::default();
        let mut seen = Vec::new();
        for now in 1000..1200 {
            let due = fires.due(now, || all.clone());
            assert!(due.len() <= 5, "{} at once", due.len());
            seen.extend(due);
        }
        seen.sort_unstable();
        assert_eq!(seen, all);
        // One that changed does not wait for its turn, and is not looked at for ever.
        fires.changed([7, 7, 7]);
        assert_eq!(fires.due(1200, Vec::new), [[7, 7, 7]]);
        assert_eq!(fires.due(1201, Vec::new), [[0; 3]; 0]);
    }

    #[test]
    fn special_fuel_gives_twice_the_heat() {
        let fuel = |special, normal, endless| BurnerFuel {
            special,
            normal,
            endless,
        };
        let seething = of_burner(16_000.0, fuel(100, 5000, false));
        assert_eq!(seething, Some(8000.0 * 5200.0));
        let kindled = of_burner(8000.0, fuel(0, 1600, false));
        assert_eq!(kindled, Some(8000.0 * 1600.0));
        assert_eq!(of_burner(8000.0, fuel(0, 0, true)), None);
    }

    #[test]
    fn a_burner_burns_down_while_nobody_is_there() {
        put_burner(FIRE, 2000);
        let mut host = greenhouse(BURNER_LIT);
        host.ticks(600);
        let before = temperature(&host);
        // It has not burned in this test until now.
        away(&mut host, 1000);
        assert!(temperature(&host) > before - 1.0);
        put_burner(FIRE, 2000);
        BURNED.take();
        host.ticks(210);
        let before = temperature(&host);
        away(&mut host, 5000);
        assert_eq!(
            BURNED.take(),
            [(crate::state::OVERWORLD.to_owned(), FIRE, 5000)]
        );
        let after = temperature(&host);
        assert!(after < before - 5.0, "it cooled from {before} to {after}");
        // Nothing is charged twice.
        host.ticks(300);
        restart(&mut host);
        host.ticks(300);
        // The tick in which the chunk loads counts as away.
        let burned: i64 = BURNED.take().iter().map(|b| b.2).sum();
        assert!(burned <= 1, "{burned} ticks more");
    }

    #[test]
    fn a_burner_without_a_room_is_left_alone() {
        put_burner([1, 64, 1], 2000);
        let mut host = greenhouse(BURNER_LIT);
        host.set([1, 64, 1], BURNER_LIT);
        host.ticks(600);
        away(&mut host, 5000);
        let burned = BURNED.take();
        assert!(burned.iter().all(|b| b.1 != [1, 64, 1]), "{burned:?}");
    }

    #[test]
    fn a_furnace_burns_down_but_keeps_what_is_in_it() {
        const FURNACE: Pos = [2, 64, 5];
        let mut host = greenhouse(GLASS);
        host.set(FURNACE, FURNACE_LIT);
        let mut data = Compound::new();
        put(&mut data, LIT, Tag::Int(2000));
        put(&mut data, "Items", Tag::Int(5));
        host.entities.insert(FURNACE, data.clone());
        host.ticks(600);
        away(&mut host, 500);
        put(&mut data, LIT, Tag::Int(1500));
        assert_eq!(host.entities[&FURNACE], data);
        away(&mut host, 5000);
        // The game puts it out itself in the next tick.
        put(&mut data, LIT, Tag::Int(1));
        assert_eq!(host.entities[&FURNACE], data);
    }
}
