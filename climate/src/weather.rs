//! Weather held against the game's own cycle. The game has one weather for the whole server, and
//! its cycle goes on in any level with a sky.

use mod_api::ServerHost;

use crate::state::{self, Forced, Sky};

/// Ticks between two times the weather is set again: sleeping and `/weather` change it behind our
/// back.
const AGAIN: i64 = 20;
/// The same after a refusal, which the game logs each time.
const REFUSED: i64 = 1200;
/// What the timers of the game get when there is no end.
const ENDLESS: i64 = 6000;

/// The timers and the flags of the game for this weather: clear, weather, rain, thunder. `None`
/// once it is over.
fn wanted(f: &Forced, now: i64) -> Option<(i32, i32, bool, bool)> {
    let left = f.until.map_or(ENDLESS, |until| until.saturating_sub(now));
    if left <= 0 {
        return None;
    }
    let left = i32::try_from(left).unwrap_or(i32::MAX);
    let (rain, thunder) = f.kind.flags();
    let (clear, weather) = if rain { (0, left) } else { (left, 0) };
    Some((clear, weather, rain, thunder))
}

/// Holds the weather until the tick `until`, or until it is released. `false` if the climate is off
/// or `until` has passed; then nothing changes.
///
/// Whatever else changes the weather is undone within a second. The exception: once another mod has
/// refused the weather (its `weather_change` hook), nothing is set for `REFUSED` ticks, a minute,
/// and what the weather does meanwhile stays.
pub fn force(host: &mut dyn ServerHost, kind: Sky, until: Option<i64>) -> bool {
    let forced = Forced { kind, until };
    if state::now(host).is_none_or(|now| wanted(&forced, now).is_none()) {
        return false;
    }
    let set = state::change(host, "weather", |climate, now| {
        climate.weather = Some(forced);
        climate.weather_due = now;
    });
    tick(host);
    set.is_some()
}

/// Lets the weather go: it clears up at once and the game's cycle goes on from there. `false` if
/// nothing is held.
pub fn release(host: &mut dyn ServerHost) -> bool {
    if held().is_none() {
        return false;
    }
    state::change(host, "weather", |climate, _| climate.weather = None);
    // Another mod's `weather_change` hook that panics in `set` can leave the old timers running:
    // nothing is held any more to set them again.
    // Without time on its timers the cycle picks new ones; with some left it would turn the
    // weather over when they run out.
    set(host, (0, 0, false, false));
    true
}

/// Sets the held weather again when it is time, which is every `AGAIN` ticks, or `REFUSED` ticks
/// after another mod refused it, and ends it.
pub fn tick(host: &mut dyn ServerHost) {
    let Some(forced) = held() else {
        return;
    };
    let Some(now) = state::now(host) else {
        return;
    };
    let Some(weather) = wanted(&forced, now) else {
        release(host);
        return;
    };
    if state::with(|climate| now < climate.weather_due) == Some(true) {
        return;
    }
    let pause = if set(host, weather) { AGAIN } else { REFUSED };
    state::with(|climate| climate.weather_due = now + pause);
}

fn held() -> Option<Forced> {
    state::with(|climate| climate.weather).flatten()
}

/// It counts for all levels, whichever is in place. Players notice nothing if the weather is the
/// same: rain and thunder go on fading towards it from where they are.
fn set(host: &mut dyn ServerHost, (clear, weather, rain, thunder): (i32, i32, bool, bool)) -> bool {
    let level = host.level(state::OVERWORLD);
    level.is_some_and(|level| level.set_weather(host, clear, weather, rain, thunder))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_host::TestHost;

    const RAIN: Forced = Forced {
        kind: Sky::Rain,
        until: Some(1600),
    };

    #[test]
    fn the_timers_last_as_long_as_the_weather() {
        let of = |kind, until| wanted(&Forced { kind, until }, 1000);
        assert_eq!(of(Sky::Clear, Some(1600)), Some((600, 0, false, false)));
        assert_eq!(of(Sky::Rain, Some(1600)), Some((0, 600, true, false)));
        assert_eq!(of(Sky::Thunder, Some(1600)), Some((0, 600, true, true)));
        assert_eq!(of(Sky::Rain, Some(1000)), None);
        assert_eq!(of(Sky::Rain, Some(10)), None);
        assert_eq!(of(Sky::Clear, None), Some((6000, 0, false, false)));
        assert_eq!(of(Sky::Thunder, None), Some((0, 6000, true, true)));
        let for_ever = Some((0, i32::MAX, true, false));
        assert_eq!(of(Sky::Rain, Some(i64::MAX)), for_ever);
    }

    /// The ends of `n` ticks of the server.
    fn ticks(host: &mut TestHost, n: i64) {
        for _ in 0..n {
            host.now += 1;
            tick(host);
        }
    }

    #[test]
    fn a_held_weather_is_set_at_once_and_again_every_second() {
        let mut host = TestHost::running();
        ticks(&mut host, 100);
        assert!(host.weather.is_empty(), "nothing is held");
        host.now = 1000;
        assert!(force(&mut host, Sky::Rain, Some(1600)));
        assert_eq!(host.weather, [(0, 600, true, false)]);
        ticks(&mut host, 60);
        let again = [600, 580, 560, 540].map(|left| (0, left, true, false));
        assert_eq!(host.weather, again);
        // The time of the world stands still.
        for _ in 0..100 {
            tick(&mut host);
        }
        assert_eq!(host.weather, again);
        state::close();
    }

    const CLEARED: (i32, i32, bool, bool) = (0, 0, false, false);

    #[test]
    fn it_clears_up_once_at_the_end_and_on_release() {
        for kind in [Sky::Rain, Sky::Thunder] {
            let mut host = TestHost::running();
            host.now = 1000;
            force(&mut host, kind, Some(1050));
            ticks(&mut host, 49);
            let (rain, thunder) = kind.flags();
            assert_eq!(host.weather.last(), Some(&(0, 10, rain, thunder)));
            host.weather.clear();
            ticks(&mut host, 200);
            assert_eq!(host.weather, [CLEARED]);
            assert_eq!(held(), None);

            force(&mut host, kind, None);
            host.weather.clear();
            assert!(release(&mut host));
            assert!(!release(&mut host));
            ticks(&mut host, 200);
            assert_eq!(host.weather, [CLEARED]);
            state::close();
        }
    }

    #[test]
    fn an_end_that_passed_while_the_world_was_closed_clears_up_once() {
        let mut host = TestHost::running();
        host.now = 1000;
        force(&mut host, RAIN.kind, RAIN.until);
        state::close();
        host.now = 1700;
        host.weather.clear();
        let level = host.level_ref();
        state::open(&mut host, level);
        ticks(&mut host, 200);
        assert_eq!(host.weather, [CLEARED]);
        // What comes after that is not the climate's, nor is it after one more restart.
        state::close();
        state::open(&mut host, level);
        ticks(&mut host, 200);
        assert!(!release(&mut host));
        assert_eq!(host.weather, [CLEARED]);
        state::close();
    }

    #[test]
    fn a_release_is_done_once() {
        let mut host = TestHost::running();
        assert!(!release(&mut host));
        assert!(host.weather.is_empty());
        force(&mut host, Sky::Clear, None);
        host.weather.clear();
        assert!(release(&mut host));
        assert!(!release(&mut host));
        ticks(&mut host, 100);
        assert_eq!(host.weather, [CLEARED]);
        state::close();
    }

    #[test]
    fn a_refused_weather_is_not_tried_every_second() {
        let mut host = TestHost::running();
        host.refuses_weather = true;
        force(&mut host, Sky::Rain, None);
        ticks(&mut host, 1199);
        assert_eq!(host.weather.len(), 1);
        host.refuses_weather = false;
        ticks(&mut host, 1);
        assert_eq!(host.weather.len(), 2);
        ticks(&mut host, 20);
        assert_eq!(host.weather.len(), 3);
        state::close();
    }

    #[test]
    fn it_goes_on_after_a_restart_and_ends_at_its_time() {
        let mut host = TestHost::running();
        host.now = 1000;
        force(&mut host, RAIN.kind, RAIN.until);
        // `force` has saved it: this is a stop without a last save.
        state::close();
        host.weather.clear();
        host.now = 1400;
        let level = host.level_ref();
        state::open(&mut host, level);
        assert_eq!(state::with(|climate| climate.weather), Some(Some(RAIN)));
        ticks(&mut host, 1);
        assert_eq!(host.weather, [(0, 199, true, false)]);
        ticks(&mut host, 199);
        assert_eq!(host.weather.last(), Some(&CLEARED));
        // The end is saved too.
        state::close();
        state::open(&mut host, level);
        assert_eq!(state::with(|climate| climate.weather), Some(None));
        state::close();
    }

    #[test]
    fn it_is_set_and_sent_to_the_save_while_another_level_is_in_place() {
        let mut host = TestHost::running();
        host.enter(1);
        force(&mut host, Sky::Rain, None);
        assert_eq!(host.weather, [(0, 6000, true, false)]);
        let command = "execute in minecraft:overworld run climate save";
        assert_eq!(host.commands.ran, [command]);
        state::close();
    }

    #[test]
    fn a_time_that_has_passed_is_refused() {
        let mut host = TestHost::running();
        host.now = 1000;
        for until in [1000, 999, -5] {
            assert!(!force(&mut host, Sky::Rain, Some(until)));
        }
        assert!(host.weather.is_empty());
        assert_eq!(held(), None);
        // What is held stays.
        force(&mut host, Sky::Clear, None);
        host.weather.clear();
        assert!(!force(&mut host, Sky::Rain, Some(1000)));
        assert!(host.weather.is_empty());
        let clear = Forced {
            kind: Sky::Clear,
            until: None,
        };
        assert_eq!(held(), Some(clear));
        state::close();
    }

    #[test]
    fn without_a_climate_nothing_is_held() {
        let mut host = TestHost::new();
        assert!(!force(&mut host, Sky::Rain, None));
        assert!(!release(&mut host));
        tick(&mut host);
        assert!(host.weather.is_empty());
    }
}
