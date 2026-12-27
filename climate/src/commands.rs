//! `/climate`.

use climate_rules::calendar::{EventRecord, Season, TICKS_PER_REAL_HOUR};
use climate_rules::search::Pos;
use mod_api::{
    Command, CommandArgumentValue, CommandInvocation, CommandSource, LevelRef,
    RegisterCommandsEvent, ServerHost, Text,
};

use crate::api::{self, ApiError};
use crate::growth::{self, PlantReport};
use crate::heat::{self, Warmth};
use crate::state::{Forced, Sky};
use crate::{cover, data, ground, state};

const TICKS_PER_MINUTE: i64 = TICKS_PER_REAL_HOUR / 60;

/// Lines for the one who asked, or why the command failed.
type Answer = Result<Vec<Text>, Text>;
type Run = fn(&mut dyn ServerHost, &CommandInvocation) -> Answer;

pub(crate) fn register(event: &mut RegisterCommandsEvent<'_>) {
    // The bool: the command changes the world, so other operators hear of it.
    let commands: [(Command, bool, Run); 13] = [
        (Command::new("climate"), false, here),
        (Command::new("climate room"), false, room),
        (Command::new("climate crop [pos:block_pos]"), false, crop),
        (Command::new("climate event list"), false, event_list),
        (
            Command::op("climate season set <season:word>", 2),
            true,
            set_season,
        ),
        (
            Command::op("climate year speed <speed:number>", 2),
            true,
            set_speed,
        ),
        (
            Command::op("climate event start <event:id> [hours:number]", 2),
            true,
            start_event,
        ),
        (
            Command::op("climate event stop <event:id>", 2),
            true,
            stop_event,
        ),
        (Command::new("climate weather"), false, weather_now),
        (
            Command::op("climate weather <kind:word> [minutes:number]", 2),
            true,
            force_weather,
        ),
        (
            Command::op("climate weather release", 2),
            true,
            release_weather,
        ),
        (Command::op("climate ground rescan", 2), true, rescan),
        // The mod itself runs this one, see `state::store`.
        (Command::op("climate save", 4), false, save),
    ];
    for (command, changes, run) in commands {
        let execute = move |host: &mut dyn ServerHost,
                            _: &CommandSource,
                            call: &CommandInvocation|
              -> Result<i32, Box<Text>> {
            for line in run(host, call)? {
                // Only a text nested too deeply is refused.
                let _ = host.commands().feedback(line, changes);
            }
            Ok(1)
        };
        event.commands.push(command.executes(execute));
    }
}

pub(crate) fn say(key: &str, arguments: Vec<Text>) -> Text {
    Text::translate(format!("kubache_climate.{key}"), arguments)
}

pub(crate) fn plain(value: impl ToString) -> Text {
    Text::literal(value.to_string())
}

/// The climate is off if it could not be opened with the world.
fn off() -> Text {
    say("off", vec![])
}

pub(crate) fn season_name(season: Season) -> Text {
    say(&format!("season.{}", season.name()), vec![])
}

/// The language files can name an event; else it has the name of its data file.
fn event_name(id: &str, name: &str) -> Text {
    let key = format!("climate_event.{}", id.replace([':', '/'], "."));
    Text::translate_with_fallback(key, name, vec![])
}

/// Real time at 20 ticks per second.
pub(crate) fn duration(ticks: i64) -> Text {
    let (hours, minutes) = hours_and_minutes(ticks);
    say("duration", vec![plain(hours), plain(minutes)])
}

/// Rounded up, so that the last minute is not 0.
fn hours_and_minutes(ticks: i64) -> (i64, i64) {
    let minute = TICKS_PER_MINUTE;
    let minutes = ticks.max(0) / minute + i64::from(ticks.max(0) % minute > 0);
    (minutes / 60, minutes % 60)
}

/// With one digit, and no "-0.0".
fn degrees(temperature: f32) -> Text {
    let tenths = (temperature * 10.0).round() as i32;
    plain(format!("{:.1}", tenths as f32 / 10.0))
}

fn block_position(call: &CommandInvocation) -> Pos {
    call.position.map(|c| c.floor() as i32)
}

/// The cell of the one who asks: above a slab or farmland, not in it.
fn standing(call: &CommandInvocation) -> Pos {
    let [x, y, z] = call.position;
    [x, y + 0.5, z].map(|c| c.floor() as i32)
}

fn running_event(event: &EventRecord, now: i64) -> Text {
    let name = event_name(&event.id, &event.name);
    let left = duration(event.end - now);
    say("event.running", vec![name, plain(&event.id), left])
}

fn forced_weather(forced: Forced, now: i64) -> Text {
    let kind = say(&format!("weather.{}", forced.kind.name()), vec![]);
    match forced.until {
        Some(until) => {
            let left = duration(until.saturating_sub(now));
            say("weather.forced", vec![kind, left])
        }
        None => say("weather.forced_until_release", vec![kind]),
    }
}

fn here(host: &mut dyn ServerHost, call: &CommandInvocation) -> Answer {
    let now = state::now(host).ok_or_else(off)?;
    let mut lines = state::with(|climate| {
        let (day, days) = climate.journal.day_of_season(now);
        let season = season_name(climate.journal.season_at(now));
        let mut lines = vec![say("now", vec![season, plain(day), plain(days)])];
        lines.extend(climate.weather.map(|forced| forced_weather(forced, now)));
        let events = climate.journal.active_events(now);
        lines.extend(events.map(|event| running_event(event, now)));
        lines
    })
    .ok_or_else(off)?;
    let level = call.dimension.id(host).and_then(|id| host.level(id));
    let Some(around) = level.and_then(|level| heat::around(host, level, standing(call))) else {
        lines.push(say("not_loaded", vec![]));
        return Ok(lines);
    };
    lines.push(say("outdoors", vec![degrees(around.outdoors)]));
    if let (Some(level), Some(id)) = (level, call.dimension.id(host)) {
        lines.extend(precipitation(host, level, id, standing(call)));
    }
    match around.warmth {
        Warmth::Room(room) => lines.push(say("in_room", vec![degrees(room.temp)])),
        Warmth::Boost(more) | Warmth::Unclosed(more) => {
            lines.push(say("by_source", vec![degrees(around.outdoors + more)]));
        }
        Warmth::None => {}
    }
    Ok(lines)
}

fn room(host: &mut dyn ServerHost, call: &CommandInvocation) -> Answer {
    state::with(|_| ()).ok_or_else(off)?;
    let level = call.dimension.id(host).and_then(|id| host.level(id));
    let not_loaded = || say("not_loaded", vec![]);
    let level = level.ok_or_else(not_loaded)?;
    let around = heat::around(host, level, standing(call)).ok_or_else(not_loaded)?;
    let room = match around.warmth {
        Warmth::Room(room) => room,
        Warmth::Unclosed(_) => return Err(say("room.unclosed", vec![])),
        Warmth::Boost(_) => return Err(say("room.open_sky", vec![])),
        Warmth::None => return Err(say("room.none", vec![])),
    };
    let outside = heat::outside_of(host, level, &room).ok_or_else(not_loaded)?;
    let power = [room.heat.round(), (room.loss * 10.0).round() / 10.0].map(plain);
    let temperature = [room.temp, room.equilibrium(outside), outside].map(degrees);
    Ok(vec![
        room_size(room.cells, room.openings),
        say("room.heat", power.into()),
        say("room.temperature", temperature.into()),
    ])
}

fn room_size(cells: u32, openings: u32) -> Text {
    match openings {
        0 => say("room.size", vec![plain(cells)]),
        _ => say("room.size_with_openings", vec![plain(cells)]),
    }
}

/// How far a player reaches with the eyes.
const SIGHT: f64 = 6.0;

fn crop(host: &mut dyn ServerHost, call: &CommandInvocation) -> Answer {
    state::with(|_| ()).ok_or_else(off)?;
    if !data::settings().values.crop_growth {
        return Err(say("crop.off", vec![]));
    }
    let level = call.dimension.id(host).and_then(|id| host.level(id));
    let level = level.ok_or_else(|| say("not_loaded", vec![]))?;
    let block = |p| growth::id_of(host, level.block_state(host, p)?);
    let p = match call.argument("pos") {
        Some(CommandArgumentValue::BlockPos(p)) => *p,
        _ => {
            let eyes = call.entity.and_then(|entity| entity.eye_position(host));
            let from = eyes.unwrap_or(call.position);
            let is_plant = |p| {
                let tables = data::tables();
                block(p).is_some_and(|id| tables.crops.crop(&id).is_some())
            };
            let seen = in_sight(from, call.rotation).find(|p| is_plant(*p));
            seen.unwrap_or_else(|| standing(call))
        }
    };
    let id = block(p).ok_or_else(|| say("not_loaded", vec![]))?;
    let report = growth::report(host, level, p, &id);
    Ok(crop_lines(
        &id,
        &report.ok_or_else(|| say("crop.none", vec![]))?,
    ))
}

/// The blocks on the line that someone looks along, nearest first.
fn in_sight(from: [f64; 3], [yaw, pitch]: [f32; 2]) -> impl Iterator<Item = Pos> {
    const STEP: f64 = 0.05;
    let [yaw, pitch] = [yaw, pitch].map(|angle| f64::from(angle).to_radians());
    let along = [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ];
    let mut last = None;
    (0..=(SIGHT / STEP) as u32).filter_map(move |step| {
        let way = f64::from(step) * STEP;
        let p: Pos = std::array::from_fn(|i| (from[i] + along[i] * way).floor() as i32);
        (last.replace(p) != Some(p)).then_some(p)
    })
}

fn crop_lines(id: &str, report: &PlantReport) -> Vec<Text> {
    let name = Text::translate(format!("block.{}", id.replace([':', '/'], ".")), vec![]);
    let temperature = degrees(report.temperature);
    let speed = plain((report.speed * 100.0).round() as i32);
    let mut lines = vec![
        match report.is_in_room {
            true => say("crop.in_room", vec![name, temperature]),
            false => say("crop.outdoors", vec![name, temperature]),
        },
        say("crop.speed", vec![speed]),
    ];
    lines.extend(
        report
            .dies_in
            .map(|ticks| say("crop.dies", vec![duration(ticks)])),
    );
    lines
}

fn event_list(host: &mut dyn ServerHost, _: &CommandInvocation) -> Answer {
    let now = state::now(host).ok_or_else(off)?;
    let mut lines: Vec<Text> = state::with(|climate| {
        let events = climate.journal.active_events(now);
        events.map(|event| running_event(event, now)).collect()
    })
    .ok_or_else(off)?;
    if lines.is_empty() {
        lines.push(say("event.none_running", vec![]));
    }
    let forced = state::with(|climate| climate.weather).flatten();
    lines.extend(forced.map(|forced| forced_weather(forced, now)));
    let tables = data::tables();
    if tables.events.is_empty() {
        lines.push(say("event.none_available", vec![]));
    }
    for (id, event) in &tables.events {
        let name = event_name(id, &event.name);
        let lasts = duration(event.duration);
        lines.push(say("event.available", vec![name, plain(id), lasts]));
    }
    Ok(lines)
}

fn set_season(host: &mut dyn ServerHost, call: &CommandInvocation) -> Answer {
    let name = text_argument(call, "season");
    let season = Season::by_name(&name).ok_or_else(|| {
        let known = Season::ALL.map(Season::name).join(", ");
        say("season.unknown", vec![plain(&name), plain(known)])
    })?;
    api::set_season(host, season).map_err(|_| off())?;
    Ok(vec![say("season.set", vec![season_name(season)])])
}

fn set_speed(host: &mut dyn ServerHost, call: &CommandInvocation) -> Answer {
    let speed = number_argument(call, "speed").unwrap_or(f64::NAN);
    api::set_year_speed(host, speed).map_err(|e| match e {
        ApiError::BadValue => say("year.bad_speed", vec![plain(speed)]),
        _ => off(),
    })?;
    Ok(vec![say("year.speed", vec![plain(speed)])])
}

fn start_event(host: &mut dyn ServerHost, call: &CommandInvocation) -> Answer {
    let tables = data::tables();
    let id = full_event_id(&text_argument(call, "event"), |id| {
        tables.events.contains_key(id)
    });
    let unknown = || say("event.unknown", vec![plain(&id)]);
    let event = tables.events.get(&id).ok_or_else(unknown)?;
    let ticks = match number_argument(call, "hours") {
        Some(hours) => ticks_of(hours, TICKS_PER_REAL_HOUR)
            .ok_or_else(|| say("event.bad_hours", vec![plain(hours)]))?,
        None => event.duration,
    };
    let name = event_name(&id, &event.name);
    api::start_event(host, &id, Some(ticks)).map_err(|e| match e {
        ApiError::AlreadyRunning => say("event.already", vec![name.clone()]),
        _ => off(),
    })?;
    Ok(vec![say("event.started", vec![name, duration(ticks)])])
}

/// The ticks of a time counted in `unit` ticks; `None` if it is not above 0 or has no end.
fn ticks_of(time: f64, unit: i64) -> Option<i64> {
    let ticks = (time * unit as f64).round() as i64;
    (time.is_finite() && ticks > 0).then_some(ticks)
}

fn stop_event(host: &mut dyn ServerHost, call: &CommandInvocation) -> Answer {
    let typed = text_argument(call, "event");
    let now = state::now(host).ok_or_else(off)?;
    // Before the stop, which may end it at once.
    let (id, name) = state::with(|climate| {
        let events = || climate.journal.active_events(now);
        let id = full_event_id(&typed, |id| events().any(|event| event.id == id));
        // The name from the journal: the data file may be gone.
        let running = events().find(|event| event.id == id);
        let name = running.map(|event| event_name(&id, &event.name));
        (id, name)
    })
    .ok_or_else(off)?;
    api::stop_event(host, &id).map_err(|e| match e {
        ApiError::NotRunning => say("event.not_running", vec![plain(&id)]),
        _ => off(),
    })?;
    let name = name.ok_or_else(off)?;
    let left = state::with(|climate| {
        let mut events = climate.journal.active_events(now);
        events
            .find(|event| event.id == id)
            .map(|event| event.end - now)
    })
    .ok_or_else(off)?;
    Ok(vec![match left {
        None => say("event.ended", vec![name]),
        Some(left) => say("event.ending", vec![name, duration(left)]),
    }])
}

fn weather_now(host: &mut dyn ServerHost, _: &CommandInvocation) -> Answer {
    let now = state::now(host).ok_or_else(off)?;
    let forced = state::with(|climate| climate.weather).ok_or_else(off)?;
    Ok(vec![match forced {
        Some(forced) => forced_weather(forced, now),
        None => say("weather.not_forced", vec![]),
    }])
}

fn force_weather(host: &mut dyn ServerHost, call: &CommandInvocation) -> Answer {
    let name = text_argument(call, "kind");
    let kind = Sky::by_name(&name).ok_or_else(|| {
        let known = Sky::ALL.map(Sky::name).join(", ");
        say("weather.unknown", vec![plain(&name), plain(known)])
    })?;
    let ticks = match number_argument(call, "minutes") {
        Some(minutes) => {
            let bad = || say("weather.bad_minutes", vec![plain(minutes)]);
            Some(ticks_of(minutes, TICKS_PER_MINUTE).ok_or_else(bad)?)
        }
        None => None,
    };
    api::force_weather(host, kind, ticks).map_err(|_| off())?;
    let now = state::now(host).ok_or_else(off)?;
    let until = ticks.map(|ticks| now.saturating_add(ticks));
    Ok(vec![forced_weather(Forced { kind, until }, now)])
}

fn release_weather(host: &mut dyn ServerHost, _: &CommandInvocation) -> Answer {
    api::release_weather(host).map_err(|e| match e {
        ApiError::NotRunning => say("weather.not_forced", vec![]),
        _ => off(),
    })?;
    Ok(vec![say("weather.released", vec![])])
}

fn rescan(host: &mut dyn ServerHost, call: &CommandInvocation) -> Answer {
    let level = call.dimension.id(host).and_then(|id| host.level(id));
    let [x, _, z] = block_position(call);
    let chunk = [x >> 4, z >> 4];
    let measured = level.and_then(|level| ground::rescan(host, level, chunk));
    let (lowest, highest) = measured.ok_or_else(|| say("not_loaded", vec![]))?;
    let numbers = [chunk[0], chunk[1], lowest, highest];
    Ok(vec![say("ground.measured", numbers.map(plain).into())])
}

/// What falls here, and what becomes of water and snow. `None` where that is up to the game.
fn precipitation(host: &dyn ServerHost, level: LevelRef, id: &str, p: Pos) -> Option<Text> {
    let sky = cover::sky(id, p)?;
    let biome = level.biome_at(host, p)?;
    let falls = level.biome_properties(host, &biome)?.has_precipitation;
    let parts = [
        match (falls, sky.snows) {
            (false, _) => "none",
            (true, true) => "snow",
            (true, false) => "rain",
        },
        if sky.freezes {
            "water_freezes"
        } else {
            "water_stays"
        },
        if sky.thaws {
            "snow_melts"
        } else {
            "snow_stays"
        },
    ];
    let parts = parts.map(|part| say(&format!("sky.{part}"), vec![]));
    Some(say("sky", parts.into()))
}

/// Saves what is kept with the level that the command runs in.
fn save(host: &mut dyn ServerHost, call: &CommandInvocation) -> Answer {
    let dimension = call.dimension.id(host).map(str::to_owned);
    let dimension = dimension.unwrap_or_default();
    let year = dimension != state::OVERWORLD || state::write(host);
    let level = host.level(&dimension);
    let rooms = level.is_some_and(|level| heat::save(host, level, &dimension));
    if year && rooms {
        Ok(vec![say("saved", vec![])])
    } else {
        Err(say("not_saved", vec![]))
    }
}

/// An id typed without a namespace arrives with the game's own. If that one is not `known`, the
/// event of this mod with the same name is meant.
fn full_event_id(id: &str, known: impl Fn(&str) -> bool) -> String {
    if !known(id)
        && let Some(path) = id.strip_prefix("minecraft:")
    {
        let own = format!("kubache_climate:{path}");
        if known(&own) {
            return own;
        }
    }
    id.to_owned()
}

fn text_argument(call: &CommandInvocation, name: &str) -> String {
    match call.argument(name) {
        Some(CommandArgumentValue::String(text)) => text.clone(),
        Some(CommandArgumentValue::Id(id)) => id.to_string(),
        _ => String::new(),
    }
}

fn number_argument(call: &CommandInvocation, name: &str) -> Option<f64> {
    match call.argument(name) {
        Some(CommandArgumentValue::Number(number)) => Some(*number),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_host::{NETHER, TestHost};
    use climate_rules::calendar::YEAR_TICKS;
    use std::collections::BTreeMap;

    #[test]
    fn the_climate_command_tells_of_snow() {
        let mut host = TestHost::running();
        host.add_chunk([0, 0], 64);
        host.load([0, 0]);
        let level = host.level_ref();
        let mut told = |season, id: &str| {
            api::set_season(&mut host, season).unwrap();
            host.now += YEAR_TICKS / 8;
            host.ticks(40);
            precipitation(&host, level, id, [8, 64, 8])
        };
        let line = |parts: [&str; 3]| {
            let parts = parts.map(|part| say(&format!("sky.{part}"), vec![]));
            Some(say("sky", parts.into()))
        };
        let winter = told(Season::Winter, state::OVERWORLD);
        assert_eq!(winter, line(["snow", "water_stays", "snow_stays"]));
        let summer = told(Season::Summer, state::OVERWORLD);
        assert_eq!(summer, line(["rain", "water_stays", "snow_melts"]));
        assert_eq!(told(Season::Winter, NETHER), None);
        data::TEST_COVER.set((false, true));
        assert_eq!(told(Season::Winter, state::OVERWORLD), None, "switched off");
        data::TEST_COVER.set((true, true));
    }

    #[test]
    fn times_are_rounded_up_to_minutes() {
        assert_eq!(hours_and_minutes(72 * TICKS_PER_REAL_HOUR), (72, 0));
        assert_eq!(hours_and_minutes(TICKS_PER_REAL_HOUR - 1), (1, 0));
        assert_eq!(hours_and_minutes(1), (0, 1));
        assert_eq!(hours_and_minutes(-5), (0, 0));
    }

    #[test]
    fn a_time_must_be_above_zero_and_end() {
        let hour = TICKS_PER_REAL_HOUR;
        assert_eq!(ticks_of(0.5, hour), Some(hour / 2));
        assert_eq!(ticks_of(10.0, TICKS_PER_MINUTE), Some(12_000));
        for bad in [0.0, -1.0, 1e-9, f64::NAN, f64::INFINITY, -f64::INFINITY] {
            assert_eq!(ticks_of(bad, hour), None, "{bad}");
            assert_eq!(ticks_of(bad, TICKS_PER_MINUTE), None, "{bad}");
        }
    }

    #[test]
    fn a_forced_weather_tells_its_kind_and_the_time_left() {
        let kind = || say("weather.rain", vec![]);
        let forced = |until| Forced {
            kind: Sky::Rain,
            until,
        };
        let left = say("duration", vec![plain(1), plain(30)]);
        assert_eq!(
            forced_weather(forced(Some(108_100)), 100),
            say("weather.forced", vec![kind(), left])
        );
        assert_eq!(
            forced_weather(forced(None), 100),
            say("weather.forced_until_release", vec![kind()])
        );
    }

    #[test]
    fn a_room_with_openings_says_so_without_their_number() {
        let whole = say("room.size", vec![plain(366)]);
        assert_eq!(room_size(366, 0), whole);
        let open = say("room.size_with_openings", vec![plain(366)]);
        assert_eq!(room_size(366, 1), open);
        assert_eq!(room_size(366, 20), open);
    }

    #[test]
    fn a_crop_is_told_with_its_temperature_speed_and_danger() {
        let wheat = || Text::translate("block.minecraft.wheat", vec![]);
        let mut report = PlantReport {
            is_in_room: true,
            temperature: 8.04,
            speed: 0.404,
            dies_in: None,
        };
        assert_eq!(
            crop_lines("minecraft:wheat", &report),
            [
                say("crop.in_room", vec![wheat(), plain("8.0")]),
                say("crop.speed", vec![plain(40)]),
            ]
        );
        report = PlantReport {
            is_in_room: false,
            temperature: -3.0,
            speed: 0.0,
            dies_in: Some(18_000),
        };
        assert_eq!(
            crop_lines("minecraft:wheat", &report),
            [
                say("crop.outdoors", vec![wheat(), plain("-3.0")]),
                say("crop.speed", vec![plain(0)]),
                say(
                    "crop.dies",
                    vec![say("duration", vec![plain(0), plain(15)])]
                ),
            ]
        );
    }

    #[test]
    fn the_blocks_in_sight_are_those_along_the_look() {
        let at = |yaw, pitch| in_sight([0.5, 65.6, 0.5], [yaw, pitch]).collect::<Vec<_>>();
        // South, and straight down.
        assert_eq!(at(0.0, 0.0)[..3], [[0, 65, 0], [0, 65, 1], [0, 65, 2]]);
        assert_eq!(at(0.0, 0.0).len(), 7);
        assert_eq!(at(90.0, 0.0)[1], [-1, 65, 0]);
        assert_eq!(at(0.0, 90.0)[..3], [[0, 65, 0], [0, 64, 0], [0, 63, 0]]);
    }

    #[test]
    fn degrees_have_one_digit_and_no_negative_zero() {
        assert_eq!(degrees(-3.14159), plain("-3.1"));
        assert_eq!(degrees(-0.04), plain("0.0"));
        assert_eq!(degrees(23.0), plain("23.0"));
    }

    #[test]
    fn an_event_of_this_mod_needs_no_namespace() {
        let known = ["kubache_climate:cold_winter", "minecraft:frost", "a:frost"];
        let find = |id: &str| full_event_id(id, |id| known.contains(&id));
        assert_eq!(find("minecraft:cold_winter"), "kubache_climate:cold_winter");
        assert_eq!(find("minecraft:frost"), "minecraft:frost");
        assert_eq!(find("a:frost"), "a:frost");
        // The answer names what was asked for.
        assert_eq!(find("minecraft:heat"), "minecraft:heat");
        assert_eq!(find("b:cold_winter"), "b:cold_winter");
    }

    /// The number of `%s` in every text of a language file, by key.
    fn texts(json: &str) -> BTreeMap<String, usize> {
        let texts: BTreeMap<String, String> = serde_json::from_str(json).unwrap();
        let count = |text: String| text.matches("%s").count();
        texts
            .into_iter()
            .map(|(key, text)| (key, count(text)))
            .collect()
    }

    #[test]
    fn both_languages_have_every_text() {
        let english = texts(include_str!("../assets/kubache_climate/lang/en_us.json"));
        let russian = texts(include_str!("../assets/kubache_climate/lang/ru_ru.json"));
        assert_eq!(english, russian);
        let source = include_str!("commands.rs");
        let used = source.split("say(\"").skip(1);
        let mut found = 0;
        for key in used.filter_map(|rest| rest.split('"').next()) {
            if key.is_empty() || key.contains('\\') {
                continue;
            }
            found += 1;
            let key = format!("kubache_climate.{key}");
            assert!(english.contains_key(&key), "{key}");
        }
        assert!(found > 10);
        for season in Season::ALL {
            let key = format!("kubache_climate.season.{}", season.name());
            assert!(english.contains_key(&key), "{key}");
        }
        for sky in Sky::ALL {
            let key = format!("kubache_climate.weather.{}", sky.name());
            assert!(english.contains_key(&key), "{key}");
        }
    }
}
