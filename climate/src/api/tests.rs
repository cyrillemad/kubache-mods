use std::cell::{Cell, RefCell};
use std::sync::Once;

use climate_rules::calendar::{EventValues, TICKS_PER_REAL_HOUR as H, YEAR_TICKS};

use mod_api::ServerHost;

use super::*;
use crate::state;
use crate::test_host::TestHost;

const COLD: &str = "kubache_climate:cold_winter";
/// The fade of the cold winter.
const FADE: i64 = 6 * H;

type React = Box<dyn Fn(&mut dyn ServerHost, &Change)>;

thread_local! {
    static TOLD: RefCell<Vec<Change>> = const { RefCell::new(Vec::new()) };
    static SEEN: RefCell<Vec<Season>> = const { RefCell::new(Vec::new()) };
    static REACT: RefCell<Option<React>> = const { RefCell::new(None) };
    static PANICS: Cell<bool> = const { Cell::new(false) };
}

/// Subscribers are of the whole process and tests run side by side: these three are there once and
/// do what the thread of a test says.
fn listen() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        subscribe(|_, _| assert!(!PANICS.get(), "a subscriber of the tests"));
        subscribe(|_, change| TOLD.with_borrow_mut(|told| told.push(change.clone())));
        subscribe(|host, change| {
            REACT.with_borrow(|react| {
                if let Some(react) = react {
                    react(host, change);
                }
            });
        });
    });
}

fn running() -> TestHost {
    listen();
    TOLD.take();
    REACT.set(None);
    TestHost::running()
}

/// What was told at the end of `n` ticks of the server.
fn told_after(host: &mut TestHost, n: u32) -> Vec<Change> {
    for _ in 0..n {
        host.now += 1;
        tick(host);
    }
    TOLD.take()
}

/// The same after `ticks` pass, with the server ticking only at the end.
fn told_at(host: &mut TestHost, ticks: i64) -> Vec<Change> {
    host.now += ticks;
    tick(host);
    TOLD.take()
}

fn started(id: &str) -> Change {
    Change::EventStarted(id.to_owned())
}

fn ended(id: &str) -> Change {
    Change::EventEnded(id.to_owned())
}

fn jumped_to(season: Season) -> [Change; 2] {
    [Change::Jumped, Change::Season(season)]
}

#[test]
fn a_subscriber_of_a_season_sees_it_and_may_change_things() {
    let mut host = running();
    host.add_chunk([0, 0], 64);
    REACT.set(Some(Box::new(|host, change| {
        if *change != Change::Season(Season::Winter) {
            return;
        }
        SEEN.with_borrow_mut(|seen| seen.extend(season().map(|(season, _)| season)));
        let level = host.level(state::OVERWORLD).unwrap();
        assert!(temperature(host, level, [1, 70, 1]).is_some());
        assert_eq!(start_event(host, COLD, None), Ok(()));
        assert_eq!(force_weather(host, Sky::Rain, Some(600)), Ok(()));
    })));
    assert_eq!(set_season(&mut host, Season::Winter), Ok(()));
    assert_eq!(TOLD.take(), [], "only at the end of the tick");
    assert_eq!(told_after(&mut host, 1), jumped_to(Season::Winter));
    assert_eq!(SEEN.take(), [Season::Winter]);
    assert_eq!(host.weather, [(0, 600, true, false)]);
    assert_eq!(told_after(&mut host, 1), [started(COLD)]);
    assert_eq!(told_after(&mut host, 100), []);
    state::close();
}

/// Each change from inside a delivery waits for the next tick, so there is no loop in one.
#[test]
fn a_subscriber_that_answers_its_own_change_does_it_once_a_tick() {
    let mut host = running();
    REACT.set(Some(Box::new(|host, change| {
        if let Change::YearSpeed(speed) = change {
            assert_eq!(set_year_speed(host, speed + 1.0), Ok(()));
        }
    })));
    set_year_speed(&mut host, 2.0).unwrap();
    for speed in [2.0, 3.0, 4.0] {
        assert_eq!(told_after(&mut host, 1), [Change::YearSpeed(speed)]);
    }
    REACT.set(None);
    state::close();
}

#[test]
fn a_subscriber_that_panics_after_a_change_leaves_the_state_usable() {
    let mut host = running();
    REACT.set(Some(Box::new(|host, change| {
        if *change == Change::YearSpeed(2.0) {
            set_year_speed(host, 3.0).unwrap();
            panic!("a subscriber of the tests, after a change");
        }
    })));
    set_year_speed(&mut host, 2.0).unwrap();
    assert_eq!(told_after(&mut host, 1), [Change::YearSpeed(2.0)]);
    assert_eq!(told_after(&mut host, 1), [Change::YearSpeed(3.0)]);
    assert_eq!(set_year_speed(&mut host, 1.0), Ok(()));
    assert_eq!(told_after(&mut host, 1), [Change::YearSpeed(1.0)]);
    state::close();
}

#[test]
fn a_jump_is_told_also_within_a_season() {
    let mut host = running();
    set_season(&mut host, Season::Winter).unwrap();
    // Where the year already is: it has not moved since.
    set_season(&mut host, Season::Winter).unwrap();
    assert_eq!(told_after(&mut host, 1), jumped_to(Season::Winter));
    told_at(&mut host, 1000);
    set_season(&mut host, Season::Winter).unwrap();
    assert_eq!(told_after(&mut host, 1), [Change::Jumped]);
    state::close();
}

#[test]
fn the_calendar_brings_a_season_once() {
    let mut host = running();
    let quarter = YEAR_TICKS / 4;
    assert_eq!(told_at(&mut host, quarter - 3), []);
    assert_eq!(told_after(&mut host, 10), [Change::Season(Season::Summer)]);
    let (season, phase) = season().unwrap();
    assert_eq!(season, Season::Summer);
    assert!((phase - 0.25).abs() < 1e-5, "{phase}");
    state::close();
}

#[test]
fn an_event_starts_and_ends_once() {
    let mut host = running();
    assert_eq!(start_event(&mut host, COLD, Some(100)), Ok(()));
    assert_eq!(told_after(&mut host, 1), [started(COLD)]);
    assert_eq!(told_after(&mut host, 98), []);
    assert_eq!(told_after(&mut host, 100), [ended(COLD)]);

    // Stopped before it began to act.
    start_event(&mut host, COLD, None).unwrap();
    stop_event(&mut host, COLD).unwrap();
    assert_eq!(told_after(&mut host, 1), [started(COLD), ended(COLD)]);

    // Stopped at full strength, it ends with its fade.
    start_event(&mut host, COLD, None).unwrap();
    told_at(&mut host, 2 * FADE);
    assert_eq!(stop_event(&mut host, COLD), Ok(()));
    assert_eq!(told_at(&mut host, FADE - 1), []);
    assert_eq!(told_after(&mut host, 1), [ended(COLD)]);
    assert_eq!(told_after(&mut host, 100), []);
    state::close();
}

/// The end of one and the start of the next with the same id between two ticks of the server.
#[test]
fn an_event_that_ends_and_starts_again_is_told_twice() {
    let mut host = running();
    start_event(&mut host, COLD, Some(100)).unwrap();
    told_after(&mut host, 1);
    host.now += 500;
    start_event(&mut host, COLD, Some(100)).unwrap();
    assert_eq!(told_after(&mut host, 1), [ended(COLD), started(COLD)]);
    state::close();
}

#[test]
fn a_speed_of_the_year_is_told_when_it_changes() {
    let mut host = running();
    assert_eq!(set_year_speed(&mut host, 2.0), Ok(()));
    assert_eq!(set_year_speed(&mut host, 2.0), Ok(()));
    assert_eq!(told_after(&mut host, 1), [Change::YearSpeed(2.0)]);
    assert_eq!(set_year_speed(&mut host, 0.0), Ok(()));
    assert_eq!(told_after(&mut host, 1), [Change::YearSpeed(0.0)]);
    state::close();
}

#[test]
fn precipitation_and_wind_are_those_of_the_running_events() {
    let mut host = running();
    assert_eq!((precipitation(), wind()), (Some(1.0), Some(1.0)));
    start_event(&mut host, COLD, None).unwrap();
    // Past the fade-in, at full strength.
    told_at(&mut host, 2 * FADE);
    assert_eq!((precipitation(), wind()), (Some(1.5), Some(1.3)));
    // A second one: there is only one in the data files.
    state::change(&mut host, "start of an event", |climate, now| {
        let values = EventValues {
            temperature_offset: 0.0,
            precipitation: 2.0,
            wind: 0.5,
            year_speed: 1.0,
            fade_ticks: 0,
        };
        climate
            .journal
            .start_event(now, "a:storm", "Storm", values, H)
    });
    told_after(&mut host, 1);
    assert_eq!((precipitation(), wind()), (Some(3.0), Some(1.3 * 0.5)));
    state::close();
    assert_eq!((precipitation(), wind()), (None, None));
}

#[test]
fn every_change_of_season_in_one_tick_is_told_in_order() {
    let mut host = running();
    for season in [Season::Winter, Season::Summer, Season::Winter] {
        set_season(&mut host, season).unwrap();
    }
    let told = [Season::Winter, Season::Summer, Season::Winter].map(jumped_to);
    assert_eq!(told_after(&mut host, 1), told.concat());
    state::close();
}

#[test]
fn without_a_world_there_is_nothing_to_read_or_change() {
    listen();
    state::close();
    let mut host = TestHost::new();
    host.add_chunk([0, 0], 64);
    let level = host.level_ref();
    assert_eq!(season(), None);
    assert_eq!((precipitation(), wind()), (None, None));
    assert_eq!(temperature(&host, level, [1, 70, 1]), None);
    assert_eq!(outdoor_daily_mean(&host, level, [1, 70, 1], 0), None);
    assert_eq!(room(state::OVERWORLD, [1, 70, 1]), None);
    let closed = Err(ApiError::WorldClosed);
    assert_eq!(set_season(&mut host, Season::Winter), closed);
    assert_eq!(set_year_speed(&mut host, 1.0), closed);
    assert_eq!(force_weather(&mut host, Sky::Rain, None), closed);
    assert_eq!(release_weather(&mut host), closed);
    assert_eq!(start_event(&mut host, COLD, None), closed);
    assert_eq!(start_event(&mut host, "a:none", None), closed);
    assert_eq!(stop_event(&mut host, COLD), closed);
}

#[test]
fn values_out_of_range_are_refused() {
    let mut host = running();
    for speed in [-1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let refused = Err(ApiError::BadValue);
        assert_eq!(set_year_speed(&mut host, speed), refused, "{speed}");
    }
    for ticks in [0, -1, i64::MIN] {
        let refused = Err(ApiError::BadValue);
        let weather = force_weather(&mut host, Sky::Rain, Some(ticks));
        assert_eq!(weather, refused, "{ticks}");
        assert_eq!(
            start_event(&mut host, COLD, Some(ticks)),
            refused,
            "{ticks}"
        );
    }
    assert!(host.weather.is_empty());
    assert_eq!(told_after(&mut host, 1), []);
    state::close();
}

#[test]
fn events_and_weather_say_why_they_are_refused() {
    let mut host = running();
    let unknown = Err(ApiError::UnknownEvent);
    assert_eq!(start_event(&mut host, "a:none", None), unknown);
    // An id is taken as it is.
    assert_eq!(start_event(&mut host, "cold_winter", None), unknown);
    let not_running = Err(ApiError::NotRunning);
    assert_eq!(stop_event(&mut host, COLD), not_running);
    assert_eq!(release_weather(&mut host), not_running);
    assert_eq!(start_event(&mut host, COLD, None), Ok(()));
    let already = Err(ApiError::AlreadyRunning);
    assert_eq!(start_event(&mut host, COLD, None), already);
    assert_eq!(force_weather(&mut host, Sky::Thunder, Some(600)), Ok(()));
    assert_eq!(host.weather, [(0, 600, true, true)]);
    assert_eq!(release_weather(&mut host), Ok(()));
    state::close();
}

#[test]
fn nothing_is_told_of_a_world_that_opens_or_to_the_next_one() {
    let mut host = running();
    start_event(&mut host, COLD, None).unwrap();
    told_after(&mut host, 1);
    set_season(&mut host, Season::Winter).unwrap();
    state::close();
    assert_eq!(told_after(&mut host, 1), []);
    // The same save: winter, with the event running.
    let level = host.level_ref();
    state::open(&mut host, level);
    assert_eq!(told_after(&mut host, 2), []);
    assert_eq!(season().map(|(s, _)| s), Some(Season::Winter));
    state::close();
}

#[test]
fn a_subscriber_that_panics_takes_nothing_from_the_others() {
    let mut host = running();
    set_season(&mut host, Season::Winter).unwrap();
    set_year_speed(&mut host, 2.0).unwrap();
    PANICS.set(true);
    let told = told_after(&mut host, 1);
    PANICS.set(false);
    let season_told = jumped_to(Season::Winter);
    let speed_told = [Change::YearSpeed(2.0)];
    assert_eq!(told, [&season_told[..], &speed_told].concat());
    assert_eq!(season().map(|(s, _)| s), Some(Season::Winter));
    state::close();
}

#[test]
fn the_daily_mean_is_that_of_the_journal_at_the_tick() {
    let mut host = running();
    host.add_chunk([0, 0], 64);
    let level = host.level_ref();
    let p = [1, 70, 1];
    let mean = |host: &TestHost, tick| outdoor_daily_mean(host, level, p, tick).unwrap();
    let start = mean(&host, 1000);
    // Before the first mark counts as the first mark.
    assert_eq!(mean(&host, 0), start);
    assert_eq!(mean(&host, -5), start);
    let summer = mean(&host, 1000 + YEAR_TICKS / 4);
    let winter = mean(&host, 1000 + YEAR_TICKS * 3 / 4);
    assert!(summer > winter, "{summer} {winter}");
    // The clock of the day makes no difference.
    host.day_time = 18_000;
    assert_eq!(mean(&host, 1000), start);
    // What is changed now does not change the past.
    host.now = 5000;
    set_season(&mut host, Season::Summer).unwrap();
    assert_eq!(mean(&host, 1000), start);
    assert!(mean(&host, 5000) > start);
    assert_eq!(temperature(&host, level, [100, 70, 1]), None);
    assert_eq!(outdoor_daily_mean(&host, level, [100, 70, 1], 1000), None);
    assert!(temperature(&host, level, p).is_some());
    state::close();
}
