//! The climate of the open world. All of it belongs to the server thread.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use climate_rules::almanac::Almanac;
use climate_rules::calendar::{EventRecord, EventValues, Journal, YearMark};
use mod_api::{Compound, Holder, LevelRef, ServerHost, Tag};

use crate::api::Watch;
use crate::data::{self, ServerSettings, Tables};
use crate::ground::LevelClimate;
use crate::growth::Courses;
use crate::heat;
use crate::saved::{Refused, Saved, get, put};
use crate::turns::Turns;

pub(crate) const OVERWORLD: &str = "minecraft:overworld";
/// Of the format below.
const VERSION: i32 = 1;
/// Server ticks between two tries to save.
const AGAIN: u32 = 20;
/// Holds a saved value of another format, for a version of the mod that can read it.
const UNREAD: &str = "unread";

/// The journal and the forced weather, saved with the Overworld.
pub(crate) static WORLD: Saved = Saved::new("kubache_climate:world");

pub struct Climate {
    pub journal: Journal,
    /// The days of the journal that somebody has asked about.
    pub(crate) almanac: Almanac,
    /// The same for plants. It goes with the almanac and the tables.
    pub(crate) courses: Courses,
    /// The game time at the last end of a server tick or change.
    pub(crate) now: i64,
    pub(crate) watch: Watch,
    /// By dimension id.
    pub levels: HashMap<String, LevelClimate>,
    pub weather: Option<Forced>,
    /// When the forced weather is set again. Not saved: after a start that is at once.
    pub(crate) weather_due: i64,
    /// The time for background work.
    pub(crate) turns: Turns,
    /// The tables in force, at hand for the hooks.
    pub(crate) tables: Arc<Tables>,
    unread: Option<Compound>,
    /// What changed since the game last took the data, for the log.
    unsaved: Vec<&'static str>,
    /// Server ticks until it is tried again.
    store_in: u32,
    /// Why the game does not take it, once that is logged.
    failure: Option<String>,
}

/// Weather that is held against the game's own cycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Forced {
    pub kind: Sky,
    /// The tick it ends at; `None` holds it until it is released.
    pub until: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sky {
    Clear,
    Rain,
    Thunder,
}

impl Sky {
    pub const ALL: [Sky; 3] = [Sky::Clear, Sky::Rain, Sky::Thunder];

    pub fn name(self) -> &'static str {
        match self {
            Sky::Clear => "clear",
            Sky::Rain => "rain",
            Sky::Thunder => "thunder",
        }
    }

    /// Whether it rains and thunders.
    pub(crate) fn flags(self) -> (bool, bool) {
        (self != Sky::Clear, self == Sky::Thunder)
    }

    pub fn by_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|sky| sky.name() == name)
    }
}

thread_local! {
    static STATE: RefCell<Option<Climate>> = const { RefCell::new(None) };
}

/// Runs `f` on the climate of the open world; `None` if no world is open.
///
/// `f` must not call the host: a call can run a hook of this mod, which would find the climate
/// already borrowed and panic. Copy out what the call needs and make it after `with`.
pub fn with<R>(f: impl FnOnce(&mut Climate) -> R) -> Option<R> {
    STATE.with_borrow_mut(|state| state.as_mut().map(f))
}

/// The game time everything in the journal is counted in.
pub fn now(host: &dyn ServerHost) -> Option<i64> {
    host.level(OVERWORLD)?.game_time(host)
}

/// Changes what is saved with the world, at the present tick, and saves it. `what` names the
/// change in the log if that fails.
pub(crate) fn change<R>(
    host: &mut dyn ServerHost,
    what: &'static str,
    f: impl FnOnce(&mut Climate, i64) -> R,
) -> Option<R> {
    let now = now(host)?;
    let result = with(|climate| {
        climate.mark_unsaved(what);
        // Before as well: what has ended since the last tick is told apart from what `f` starts.
        climate.look(now);
        let result = f(climate, now);
        climate.almanac.changed();
        climate.courses.clear();
        climate.look(now);
        result
    });
    store(host);
    result
}

/// Runs `/climate save` in a level that is not in place. The mod API has no call that puts it
/// there, a command does.
fn save_in(host: &mut dyn ServerHost, dimension: &str) {
    let command = format!("execute in {dimension} run climate save");
    host.commands().run_command(&command);
}

/// Saves the rooms of a level that is not in place; whether that was tried there.
pub(crate) fn save_rooms_in(host: &mut dyn ServerHost, dimension: &str) -> bool {
    let saves = heat::saves(dimension);
    save_in(host, dimension);
    let is_tried = heat::saves(dimension) != saves;
    if !is_tried {
        let failed = Refused::Failed(format!("saving in {dimension} did not work"));
        heat::ROOMS.log(&failed, "the rooms are not saved");
    }
    is_tried
}

/// Hands all that is kept with the levels to the game, just before it writes the world.
pub(crate) fn store_all(host: &mut dyn ServerHost) {
    store(host);
    for dimension in heat::unsaved() {
        let level = host.level(&dimension);
        match level.filter(|level| level.in_place(host)) {
            Some(level) => {
                heat::save(host, level, &dimension);
            }
            None => {
                save_rooms_in(host, &dimension);
            }
        }
    }
}

/// Hands unsaved changes to the game, which writes them with its next save of the world.
///
/// The game may be working on another level, and with no player in the Overworld it need not
/// come back to it before the server stops. So the change is not left to wait for that.
pub(crate) fn store(host: &mut dyn ServerHost) {
    if is_saved() {
        return;
    }
    with(|climate| climate.store_in = AGAIN);
    let level = host.level(OVERWORLD);
    if level.is_some_and(|level| level.in_place(host)) {
        write(host);
        return;
    }
    save_in(host, OVERWORLD);
    let failure = with(|climate| {
        // `write` told its own reason if it ran.
        let silent = !climate.unsaved.is_empty() && climate.failure.is_none();
        let failed = || Refused::Failed("saving in the Overworld did not work".to_owned());
        silent.then(|| climate.written(Err(failed()))).flatten()
    });
    log_failure(failure.flatten());
}

/// Hands unsaved changes to the game with the Overworld in place; whether nothing is left.
pub(crate) fn write(host: &mut dyn ServerHost) -> bool {
    if is_saved() {
        return true;
    }
    let Some(data) = with(|climate| climate.to_nbt()) else {
        return true;
    };
    let result = match host.level(OVERWORLD) {
        Some(level) => WORLD.write(host, level, Holder::Level, data),
        None => Err(Refused::OtherLevel),
    };
    log_failure(with(|climate| climate.written(result)).flatten());
    is_saved()
}

/// Tries again every `AGAIN` server ticks to save what the game has not taken yet.
pub(crate) fn tick(host: &mut dyn ServerHost) {
    let is_due = with(|climate| {
        climate.store_in = climate.store_in.saturating_sub(1);
        climate.store_in == 0
    });
    if is_due == Some(true) {
        store(host);
    }
}

fn is_saved() -> bool {
    with(|climate| climate.unsaved.is_empty()).unwrap_or(true)
}

fn log_failure(failure: Option<String>) {
    if let Some(failure) = failure {
        log::error!("Kubache Climate: {failure}; trying again every second");
    }
}

/// Opens the climate with the Overworld, before the first chunk loads.
pub(crate) fn open(host: &mut dyn ServerHost, level: LevelRef) {
    let Some(now) = level.game_time(host) else {
        log::error!("Kubache Climate: the world has no time, the climate stays off");
        return;
    };
    let saved = match WORLD.read(host, level, Holder::Level) {
        Ok(saved) => saved,
        // A new journal would overwrite the one that is there.
        Err(e) => {
            log::error!("Kubache Climate: the saved year is out of reach ({e:?}), it stays off");
            return;
        }
    };
    let climate = Climate::open(saved, now, &data::settings());
    log::info!(
        "Kubache Climate: {}, {} events running",
        climate.journal.season_at(now).name(),
        climate.journal.active_events(now).count(),
    );
    STATE.set(Some(climate));
    store(host);
}

/// Closes the climate after the last save of the world.
pub(crate) fn close() {
    let Some(climate) = STATE.take() else {
        return;
    };
    if !climate.unsaved.is_empty() {
        let lost = climate.unsaved.join(", ");
        log::error!("Kubache Climate: the server stopped without saving these changes: {lost}");
    }
}

impl Climate {
    /// Takes the climate to `now` and notes for the subscribers what is new.
    pub(crate) fn look(&mut self, now: i64) {
        self.now = now;
        self.watch.look(&self.journal, now);
    }

    fn mark_unsaved(&mut self, what: &'static str) {
        if !self.unsaved.contains(&what) {
            self.unsaved.push(what);
        }
    }

    /// Notes whether the game took the data. Returns a failure that was not told yet.
    fn written(&mut self, result: Result<(), Refused>) -> Option<String> {
        let reason = match result {
            Ok(()) => {
                self.unsaved.clear();
                self.failure = None;
                return None;
            }
            Err(Refused::OtherLevel) => "the Overworld is not in place".to_owned(),
            Err(Refused::Failed(reason)) => reason,
        };
        let failure = format!("not saved: {}: {reason}", self.unsaved.join(", "));
        if self.failure.as_ref() == Some(&failure) {
            return None;
        }
        self.failure = Some(failure.clone());
        Some(failure)
    }

    fn open(saved: Option<Compound>, now: i64, settings: &ServerSettings) -> Self {
        let mut climate = Self::restore(saved, now, settings);
        climate.now = now;
        climate.watch = Watch::new(&climate.journal, now);
        climate
    }

    fn restore(saved: Option<Compound>, now: i64, settings: &ServerSettings) -> Self {
        let year_ticks = settings.values.year_ticks();
        let journal = || Journal::new(now, year_ticks, settings.values.start);
        let new = || Climate {
            journal: journal(),
            almanac: Almanac::new(),
            courses: Courses::default(),
            now,
            watch: Watch::new(&journal(), now),
            levels: HashMap::new(),
            weather: None,
            weather_due: 0,
            turns: Turns::default(),
            tables: data::tables(),
            unread: None,
            unsaved: vec!["new year"],
            store_in: 0,
            failure: None,
        };
        let Some(saved) = saved else {
            return new();
        };
        let Some(mut climate) = Self::from_nbt(&saved) else {
            log::error!(
                "Kubache Climate: the saved year is of another version or damaged. \
                 The year starts anew, the old data is kept as \"{UNREAD}\""
            );
            return Climate {
                unread: Some(saved),
                ..new()
            };
        };
        if settings.accepted {
            climate.journal.set_year_ticks(now, year_ticks);
        }
        if climate.to_nbt() != saved {
            climate.mark_unsaved("length of the year");
        }
        climate
    }

    fn to_nbt(&self) -> Compound {
        let double = |number: f64| Tag::Double(number.to_bits());
        let float = |number: f32| Tag::Float(number.to_bits());
        let mark = |mark: &YearMark| {
            Tag::compound([
                ("tick", Tag::Long(mark.tick)),
                ("phase", double(mark.phase)),
                ("speed", double(mark.speed)),
                ("year_ticks", Tag::Long(mark.year_ticks)),
            ])
        };
        let event = |event: &EventRecord| {
            Tag::compound([
                ("id", Tag::String(event.id.as_str().into())),
                ("name", Tag::String(event.name.as_str().into())),
                ("start", Tag::Long(event.start)),
                ("end", Tag::Long(event.end)),
                ("temperature", float(event.values.temperature_offset)),
                ("precipitation", float(event.values.precipitation)),
                ("wind", float(event.values.wind)),
                ("year_speed", double(event.values.year_speed)),
                ("fade_ticks", Tag::Long(event.values.fade_ticks)),
            ])
        };
        let Journal { marks, events } = &self.journal;
        let mut data = Compound::new();
        put(&mut data, "v", Tag::Int(VERSION));
        put(
            &mut data,
            "marks",
            Tag::List(marks.iter().map(mark).collect()),
        );
        put(
            &mut data,
            "events",
            Tag::List(events.iter().map(event).collect()),
        );
        if let Some(Forced { kind, until }) = self.weather {
            let mut weather = Compound::new();
            put(&mut weather, "kind", Tag::String(kind.name().into()));
            if let Some(until) = until {
                put(&mut weather, "until", Tag::Long(until));
            }
            put(&mut data, "weather", Tag::Compound(weather));
        }
        if let Some(unread) = &self.unread {
            put(&mut data, UNREAD, Tag::Compound(unread.clone()));
        }
        data
    }

    /// `None` for another version and for data that is not whole.
    fn from_nbt(data: &Compound) -> Option<Self> {
        if get(data, "v") != Some(&Tag::Int(VERSION)) {
            return None;
        }
        let marks: Vec<_> = list(data, "marks")?
            .iter()
            .map(|mark| {
                Some(YearMark {
                    tick: long(mark, "tick")?,
                    phase: double(mark, "phase")?,
                    speed: double(mark, "speed")?,
                    year_ticks: long(mark, "year_ticks")?.max(1),
                })
            })
            .collect::<Option<_>>()?;
        let events = list(data, "events")?
            .iter()
            .map(|event| {
                Some(EventRecord {
                    id: text(event, "id")?,
                    name: text(event, "name")?,
                    start: long(event, "start")?,
                    end: long(event, "end")?,
                    values: EventValues {
                        temperature_offset: float(event, "temperature")?,
                        precipitation: float(event, "precipitation")?,
                        wind: float(event, "wind")?,
                        year_speed: double(event, "year_speed")?,
                        fade_ticks: long(event, "fade_ticks")?,
                    },
                })
            })
            .collect::<Option<_>>()?;
        if marks.is_empty() {
            return None;
        }
        let weather = match get(data, "weather") {
            None => None,
            Some(weather) => Some(Forced {
                kind: Sky::by_name(&text(weather, "kind")?)?,
                until: match weather.get("until") {
                    None => None,
                    Some(_) => Some(long(weather, "until")?),
                },
            }),
        };
        let unread = match get(data, UNREAD) {
            Some(Tag::Compound(unread)) => Some(unread.clone()),
            _ => None,
        };
        let journal = Journal { marks, events };
        // `open` sets both for the present.
        let now = 0;
        Some(Climate {
            watch: Watch::new(&journal, now),
            journal,
            almanac: Almanac::new(),
            courses: Courses::default(),
            now,
            levels: HashMap::new(),
            weather,
            weather_due: 0,
            turns: Turns::default(),
            tables: data::tables(),
            unread,
            unsaved: Vec::new(),
            store_in: 0,
            failure: None,
        })
    }
}

pub(crate) fn list<'a>(data: &'a Compound, key: &str) -> Option<&'a [Tag]> {
    match get(data, key)? {
        Tag::List(list) => Some(list),
        _ => None,
    }
}

pub(crate) fn long(data: &Tag, key: &str) -> Option<i64> {
    match data.get(key)? {
        Tag::Long(number) => Some(*number),
        _ => None,
    }
}

/// `None` for infinity and NaN too: a damaged temperature would spread and be saved again.
pub(crate) fn float(data: &Tag, key: &str) -> Option<f32> {
    match data.get(key)? {
        Tag::Float(bits) => Some(f32::from_bits(*bits)).filter(|number| number.is_finite()),
        _ => None,
    }
}

pub(crate) fn double(data: &Tag, key: &str) -> Option<f64> {
    match data.get(key)? {
        Tag::Double(bits) => Some(f64::from_bits(*bits)).filter(|number| number.is_finite()),
        _ => None,
    }
}

fn text(data: &Tag, key: &str) -> Option<String> {
    match data.get(key)? {
        Tag::String(text) => text.to_string().ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_host::TestHost;
    use climate_rules::calendar::{Season, TICKS_PER_REAL_HOUR as H, YEAR_TICKS};
    use climate_rules::tables::Settings;
    use mod_api::testing::{FakeHost, FakeLevel};

    fn settings(year_days: f64, start: Season, accepted: bool) -> ServerSettings {
        ServerSettings {
            values: Settings {
                year_days,
                start,
                ..Settings::default()
            },
            accepted,
        }
    }

    const GONE: EventValues = EventValues {
        temperature_offset: -5.5,
        precipitation: 1.25,
        wind: 0.75,
        year_speed: 0.5,
        fade_ticks: 2 * H,
    };

    fn old_world() -> Climate {
        let mut climate = Climate::open(None, 100, &settings(30.0, Season::Autumn, true));
        climate.journal.set_season(10 * H, Season::Winter);
        let journal = &mut climate.journal;
        assert!(journal.start_event(20 * H, "pack:gone", "Gone", GONE, 72 * H));
        climate
    }

    #[test]
    fn the_world_is_the_same_after_a_restart() {
        let before = old_world();
        assert!(before.journal.marks.len() >= 2);
        // The event is in no datapack: only the numbers in the journal are left of it.
        assert!(!data::tables().events.contains_key("pack:gone"));
        let settings = settings(30.0, Season::Spring, true);
        let after = Climate::open(Some(before.to_nbt()), 50 * H, &settings);
        assert_eq!(after.journal, before.journal);
        assert!(after.unsaved.is_empty());
        assert_eq!(after.journal.season_at(50 * H), Season::Winter);
        assert_eq!(after.journal.active_events(50 * H).count(), 1);
        assert_eq!(after.journal.temperature_offset_at(50 * H), -5.5);
        assert_eq!(after.journal.temperature_offset_at(21 * H), -2.75);
        assert_eq!(after.journal.precipitation_at(50 * H), 1.25);
    }

    #[test]
    fn a_new_world_starts_as_the_settings_say() {
        let new = Climate::open(None, 100, &settings(3.0, Season::Autumn, true));
        assert_eq!(new.journal.season_at(100), Season::Autumn);
        assert_eq!(new.journal.marks[0].year_ticks, YEAR_TICKS / 10);
        assert!(!new.unsaved.is_empty());
    }

    #[test]
    fn only_an_accepted_file_changes_the_length_of_the_year() {
        let saved = old_world().to_nbt();
        let open = |accepted| {
            let settings = settings(3.0, Season::Spring, accepted);
            Climate::open(Some(saved.clone()), 50 * H, &settings)
        };
        let last = |climate: &Climate| *climate.journal.marks.last().unwrap();
        let refused = open(false);
        assert_eq!(last(&refused).year_ticks, YEAR_TICKS);
        assert!(refused.unsaved.is_empty());
        let changed = open(true);
        assert_eq!(last(&changed).year_ticks, YEAR_TICKS / 10);
        assert_eq!(changed.journal.season_at(50 * H), Season::Winter);
        assert!(!changed.unsaved.is_empty());
    }

    #[test]
    fn forced_weather_is_saved() {
        for until in [None, Some(5 * H)] {
            let mut climate = old_world();
            let weather = Some(Forced {
                kind: Sky::Thunder,
                until,
            });
            climate.weather = weather;
            let read = Climate::from_nbt(&climate.to_nbt()).unwrap();
            assert_eq!(read.weather, weather);
        }
    }

    #[test]
    fn data_that_cannot_be_read_is_kept() {
        let settings = settings(30.0, Season::Spring, true);
        let mut newer = old_world().to_nbt();
        put(&mut newer, "v", Tag::Int(VERSION + 1));
        let mut damaged = old_world().to_nbt();
        put(&mut damaged, "marks", Tag::List(Vec::new()));
        for unreadable in [newer, damaged, Compound::new()] {
            let climate = Climate::open(Some(unreadable.clone()), 50 * H, &settings);
            assert_eq!(climate.journal.marks[0].tick, 50 * H);
            assert_eq!(climate.journal.season_at(50 * H), Season::Spring);
            assert!(!climate.unsaved.is_empty());
            // And still there after one more restart.
            let again = Climate::open(Some(climate.to_nbt()), 60 * H, &settings);
            assert_eq!(again.journal, climate.journal);
            let saved = again.to_nbt();
            assert_eq!(get(&saved, UNREAD), Some(&Tag::Compound(unreadable)));
        }
    }

    #[test]
    fn a_number_that_is_not_finite_is_damage() {
        let damages: [fn(&mut Climate, f64); 6] = [
            |c, bad| c.journal.marks[0].phase = bad,
            |c, bad| c.journal.marks[0].speed = bad,
            |c, bad| c.journal.events[0].values.temperature_offset = bad as f32,
            |c, bad| c.journal.events[0].values.precipitation = bad as f32,
            |c, bad| c.journal.events[0].values.wind = bad as f32,
            |c, bad| c.journal.events[0].values.year_speed = bad,
        ];
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for (i, damage) in damages.iter().enumerate() {
                let mut climate = old_world();
                damage(&mut climate, bad);
                let read = Climate::from_nbt(&climate.to_nbt());
                assert!(read.is_none(), "{bad} in number {i}");
            }
        }
    }

    /// The world with one change that the game does not have yet.
    fn unsaved_world() -> Climate {
        let mut climate = old_world();
        climate.unsaved = vec!["season"];
        climate
    }

    #[test]
    fn a_refused_change_stays_unsaved_and_is_told_once() {
        let mut climate = unsaved_world();
        let refused = |why: &str| Err(Refused::Failed(why.to_owned()));
        assert!(climate.written(refused("full")).is_some());
        assert_eq!(climate.written(refused("full")), None);
        assert!(climate.written(refused("locked")).is_some());
        assert!(climate.written(Err(Refused::OtherLevel)).is_some());
        assert_eq!(climate.unsaved, ["season"]);

        assert_eq!(climate.written(Ok(())), None);
        assert!(climate.unsaved.is_empty());
        // The next failure is a new one.
        assert!(climate.written(refused("full")).is_some());
    }

    #[test]
    fn a_change_away_from_the_overworld_is_sent_there_at_once() {
        let mut host = FakeHost::new();
        host.level = FakeLevel::new("minecraft:the_nether");
        STATE.set(Some(unsaved_world()));
        store(&mut host);
        let command = "execute in minecraft:overworld run climate save";
        assert_eq!(host.commands.ran, [command]);
        // The fake ran nothing, so the change waits for the next try.
        store(&mut host);
        assert_eq!(host.commands.ran.len(), 2);
        assert_eq!(with(|climate| climate.unsaved.clone()).unwrap(), ["season"]);

        with(|climate| climate.unsaved.clear());
        store(&mut host);
        assert_eq!(host.commands.ran.len(), 2);
        close();
    }

    #[test]
    fn a_change_that_is_not_saved_is_tried_again_every_second() {
        let mut host = TestHost::running();
        host.enter(1);
        let mark = |climate: &mut Climate, _| climate.weather = None;
        change(&mut host, "season", mark);
        assert_eq!(host.commands.ran.len(), 1);
        // The time of the world may stand still meanwhile.
        for _ in 0..100 {
            tick(&mut host);
        }
        assert_eq!(host.commands.ran.len(), 6);
        // A new change and a save of the world do not wait.
        change(&mut host, "weather", mark);
        assert_eq!(host.commands.ran.len(), 7);
        store_all(&mut host);
        assert_eq!(host.commands.ran.len(), 8);
        host.enter(0);
        for _ in 0..20 {
            tick(&mut host);
        }
        assert!(is_saved());
        assert_eq!(host.commands.ran.len(), 8);
        close();
    }

    #[test]
    fn in_the_overworld_no_command_is_needed() {
        let mut host = FakeHost::new();
        STATE.set(Some(unsaved_world()));
        store(&mut host);
        assert!(host.commands.ran.is_empty());
        assert!(is_saved());
        close();
    }
}
