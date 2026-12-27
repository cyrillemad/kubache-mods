//! What other mods of the game read and change of the climate.
//!
//! All of it is for the server thread: elsewhere there is no climate, and every call answers as if
//! no world were open. Every call may be made from hooks and from subscribers.
//!
//! Temperatures are in °C. Ticks are those of the Overworld's `game_time`, 72 000 to a real hour.

use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, PoisonError};

use climate_rules::ambient::Moment;
use climate_rules::calendar::Journal;
use climate_rules::rooms::Notice;
use mod_api::{LevelRef, ServerHost};

pub use climate_rules::calendar::Season;
/// A block position, x, y and z.
pub use climate_rules::search::Pos;

pub use crate::heat::{Reading, Where};
pub use crate::state::Sky;

use crate::{data, ground, heat, state, weather};

/// Something that has happened to the climate.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// Another season has come, by the calendar or by a change. The season that a world opens
    /// with is not told, nor is a jump within a season: that is `Jumped` alone.
    Season(Season),
    /// The time of year was set to another point. Told before `Season` if the season changed too.
    Jumped,
    /// An event with this id has started. Those that run when a world opens are not told.
    EventStarted(String),
    /// Nothing of the event with this id acts any more: its time is over, the fade after a stop
    /// included.
    EventEnded(String),
    /// The speed the year runs at is now this: the set speed times that of each running event.
    YearSpeed(f64),
    /// A room was found, also one that was saved with the world. Its id holds in its level
    /// (dimension id) while the world is open.
    RoomAppeared { level: String, id: u32 },
    /// The temperature of a room is 1 °C or more away from `from`, which is what was last told of
    /// it, or what it had when it appeared.
    RoomTemperature {
        level: String,
        id: u32,
        from: f32,
        to: f32,
    },
    /// A room is no more: it no longer encloses a volume or has become too big, was merged into
    /// another one, or is without heat and as cold as around it. A mere hole to the sky is an
    /// opening and leaves it a room. Not told when a level or the world closes.
    RoomGone { level: String, id: u32 },
}

/// Why a change was not made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApiError {
    /// No world is open in this thread, or its climate is off.
    WorldClosed,
    /// No datapack has an event with this id.
    UnknownEvent,
    AlreadyRunning,
    /// No such event runs, or no weather is held.
    NotRunning,
    /// A time that is not above 0, or a speed that is negative or not a number.
    BadValue,
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            ApiError::WorldClosed => "the climate is not open",
            ApiError::UnknownEvent => "there is no such event",
            ApiError::AlreadyRunning => "it is running already",
            ApiError::NotRunning => "it is not running",
            ApiError::BadValue => "the value is out of range",
        })
    }
}

impl std::error::Error for ApiError {}

/// A heated room.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoomInfo {
    /// Holds in its level while the world is open.
    pub id: u32,
    /// °C.
    pub temp: f32,
    /// Its volume in blocks.
    pub cells: u32,
    /// Faces towards the open sky.
    pub openings: u32,
    /// Heat lost to the outside for every °C of difference, the openings included.
    pub loss: f32,
    /// Power of its sources. The room ends up `heat / loss` °C above the outside, where `loss`
    /// counts as 0.3 at least; its sources warm it to 40 °C at most, unless it is hotter outside.
    pub heat: f32,
}

/// The season and the part of the year passed, 0..1 from the start of spring.
pub fn season() -> Option<(Season, f64)> {
    state::with(|climate| {
        let now = climate.now;
        (
            climate.journal.season_at(now),
            climate.journal.phase_at(now),
        )
    })
}

/// The multiplier of the running events on precipitation, 1 without any. Nothing acts on it yet.
pub fn precipitation() -> Option<f32> {
    state::with(|climate| climate.journal.precipitation_at(climate.now))
}

/// The multiplier of the running events on wind, 1 without any. Nothing acts on it yet.
pub fn wind() -> Option<f32> {
    state::with(|climate| climate.journal.wind_at(climate.now))
}

/// The temperature at a point now. `None` if its chunk is not loaded; none is loaded for this.
pub fn temperature(host: &dyn ServerHost, level: LevelRef, p: Pos) -> Option<Reading> {
    open().ok()?;
    heat::reading(host, level, p)
}

/// The temperature outdoors at a point, meant over a day, with the season and the events that the
/// journal has for `tick`. A tick before the climate of the world began counts as its first one;
/// a later one than now goes by what is running and set now. The place itself (biome, height,
/// depth) is as it is now. `None` if its chunk is not loaded.
pub fn outdoor_daily_mean(
    host: &dyn ServerHost,
    level: LevelRef,
    p: Pos,
    tick: i64,
) -> Option<f32> {
    open().ok()?;
    ground::with_land(host, level, |land| {
        let place = land.place_of(p)?;
        let moment = state::with(|climate| Moment::new(&climate.journal, tick, None))?;
        Some(moment.outdoor(&data::tables().constants, &place))
    })?
}

/// The heated room with the cell `p` of the level with this dimension id. `None` also if the chunk
/// of `p` is not loaded.
pub fn room(level_id: &str, p: Pos) -> Option<RoomInfo> {
    let room = ground::with_level(level_id, |level| {
        let is_loaded = level.is_loaded([p[0] >> 4, p[2] >> 4]);
        is_loaded.then(|| level.heat.room_at(p)).flatten()
    })??;
    Some(RoomInfo {
        id: room.id,
        temp: room.temp,
        cells: room.cells,
        openings: room.openings,
        loss: room.loss,
        heat: room.heat,
    })
}

/// Asked before the host: with no climate there is nothing to ask it about.
fn open() -> Result<(), ApiError> {
    state::with(|_| ()).ok_or(ApiError::WorldClosed)
}

/// Jumps to the start of `season`.
pub fn set_season(host: &mut dyn ServerHost, season: Season) -> Result<(), ApiError> {
    open()?;
    state::change(host, "season", |climate, now| {
        let before = climate.journal.phase_at(now);
        climate.journal.set_season(now, season);
        if climate.journal.phase_at(now) != before {
            climate.watch.jumped();
        }
    })
    .ok_or(ApiError::WorldClosed)
}

/// Sets how fast the year runs: 1 is normal, 0 stops it. Running events still multiply it.
pub fn set_year_speed(host: &mut dyn ServerHost, speed: f64) -> Result<(), ApiError> {
    if !speed.is_finite() || speed < 0.0 {
        return Err(ApiError::BadValue);
    }
    open()?;
    state::change(host, "speed of the year", |climate, now| {
        climate.journal.set_speed(now, speed)
    })
    .ok_or(ApiError::WorldClosed)
}

/// Holds the weather for `ticks`, or until it is released. It takes the place of what was held.
pub fn force_weather(
    host: &mut dyn ServerHost,
    kind: Sky,
    ticks: Option<i64>,
) -> Result<(), ApiError> {
    if ticks.is_some_and(|ticks| ticks <= 0) {
        return Err(ApiError::BadValue);
    }
    open()?;
    let now = state::now(host).ok_or(ApiError::WorldClosed)?;
    let until = ticks.map(|ticks| now.saturating_add(ticks));
    match weather::force(host, kind, until) {
        true => Ok(()),
        false => Err(ApiError::WorldClosed),
    }
}

/// Lets the forced weather go: it clears up at once and the game's cycle goes on from there. The same
/// happens at the end of the `ticks`.
pub fn release_weather(host: &mut dyn ServerHost) -> Result<(), ApiError> {
    open()?;
    match weather::release(host) {
        true => Ok(()),
        false => Err(ApiError::NotRunning),
    }
}

/// Starts an event of the data files, by its full id, for `ticks` or for as long as its file says.
/// One that is still fading out after a stop counts as running.
pub fn start_event(
    host: &mut dyn ServerHost,
    id: &str,
    ticks: Option<i64>,
) -> Result<(), ApiError> {
    if ticks.is_some_and(|ticks| ticks <= 0) {
        return Err(ApiError::BadValue);
    }
    open()?;
    let tables = data::tables();
    let event = tables.events.get(id).ok_or(ApiError::UnknownEvent)?;
    let ticks = ticks.unwrap_or(event.duration);
    let started = state::change(host, "start of an event", |climate, now| {
        let journal = &mut climate.journal;
        journal.start_event(now, id, &event.name, event.values, ticks)
    })
    .ok_or(ApiError::WorldClosed)?;
    match started {
        true => Ok(()),
        false => Err(ApiError::AlreadyRunning),
    }
}

/// Stops a running event, which fades out as its file said when it started.
pub fn stop_event(host: &mut dyn ServerHost, id: &str) -> Result<(), ApiError> {
    open()?;
    let stopped = state::change(host, "stop of an event", |climate, now| {
        climate.journal.stop_event(now, id)
    })
    .ok_or(ApiError::WorldClosed)?;
    match stopped {
        true => Ok(()),
        false => Err(ApiError::NotRunning),
    }
}

type Subscriber = Arc<dyn Fn(&mut dyn ServerHost, &Change) + Send + Sync>;

static SUBSCRIBERS: Mutex<Vec<Subscriber>> = Mutex::new(Vec::new());

fn subscribers() -> std::sync::MutexGuard<'static, Vec<Subscriber>> {
    SUBSCRIBERS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Calls `f` with the server and every change, on the server thread at the end of the server tick
/// it happened in; what `f` changes itself is told in the next tick. It stays for as long as the
/// process runs, through every world. It runs within the tick, so it should be quick.
///
/// What is not told yet when the world closes is dropped, so a mod must read the state anew when
/// a world opens. A getter may already show a later change than the one being told.
///
/// A panic is caught and logged, and the others are still called. But one that unwinds out of a
/// command run with `execute in <level> run …` can leave that level in place for those after it:
/// core does not put the former one back.
///
/// The level in place is the first one the server ticked, which is the Overworld as long as that
/// one ticks: ask `LevelRef::in_place` before what needs a certain level. Reads and the calls of
/// this module work for any level.
pub fn subscribe(f: impl Fn(&mut dyn ServerHost, &Change) + Send + Sync + 'static) {
    subscribers().push(Arc::new(f));
}

/// What the subscribers know of the open world, and what they are yet to be told.
pub(crate) struct Watch {
    season: Season,
    speed: f64,
    /// The running events by id and start, in the order of the journal.
    events: Vec<(String, i64)>,
    told: Vec<Change>,
}

impl Watch {
    /// Knows the world as it is at `now`, with nothing to tell.
    pub fn new(journal: &Journal, now: i64) -> Self {
        Watch {
            season: journal.season_at(now),
            speed: speed_at(journal, now),
            events: running(journal, now).map(owned).collect(),
            told: Vec::new(),
        }
    }

    /// Notes what has become of the journal by `now`.
    pub fn look(&mut self, journal: &Journal, now: i64) {
        if !running(journal, now).eq(self.events.iter().map(|(id, start)| (&**id, *start))) {
            let events: Vec<_> = running(journal, now).map(owned).collect();
            let gone = self.events.iter().filter(|event| !events.contains(event));
            let gone = gone.map(|(id, _)| Change::EventEnded(id.clone()));
            self.told.extend(gone);
            let came = events.iter().filter(|event| !self.events.contains(event));
            let came = came.map(|(id, _)| Change::EventStarted(id.clone()));
            self.told.extend(came);
            self.events = events;
        }
        let speed = speed_at(journal, now);
        if speed != self.speed {
            self.speed = speed;
            self.told.push(Change::YearSpeed(speed));
        }
        let season = journal.season_at(now);
        if season != self.season {
            self.season = season;
            self.told.push(Change::Season(season));
        }
    }

    /// The time of year was set; `look` tells a new season after this.
    pub fn jumped(&mut self) {
        self.told.push(Change::Jumped);
    }

    pub fn rooms(&mut self, level: &str, notices: Vec<Notice>) {
        let level = || level.to_owned();
        self.told
            .extend(notices.into_iter().filter_map(|notice| match notice {
                Notice::Appeared(id) => Some(Change::RoomAppeared { level: level(), id }),
                Notice::Changed { id, from, to } => Some(Change::RoomTemperature {
                    level: level(),
                    id,
                    from,
                    to,
                }),
                Notice::Gone(id) => Some(Change::RoomGone { level: level(), id }),
                // For the one who feeds the source.
                Notice::Spent { .. } => None,
            }));
    }
}

fn running(journal: &Journal, now: i64) -> impl Iterator<Item = (&str, i64)> {
    let events = journal.active_events(now);
    events.map(|event| (event.id.as_str(), event.start))
}

fn owned((id, start): (&str, i64)) -> (String, i64) {
    (id.to_owned(), start)
}

/// Changes are made at the present tick only, so the last mark holds the set speed.
fn speed_at(journal: &Journal, now: i64) -> f64 {
    let set = journal.marks.last().map_or(1.0, |mark| mark.speed);
    let events = journal.active_events(now);
    events.fold(set, |speed, event| speed * event.values.year_speed)
}

/// Tells the subscribers what has happened. The end of the server tick.
pub(crate) fn tick(host: &mut dyn ServerHost) {
    let Some(now) = state::now(host) else {
        return;
    };
    // Taken out first: the subscribers find the climate free, and what they change waits.
    let told = state::with(|climate| {
        climate.look(now);
        std::mem::take(&mut climate.watch.told)
    });
    let told = told.unwrap_or_default();
    if told.is_empty() {
        return;
    }
    // A copy, so that one of them may subscribe.
    let subscribers = subscribers().clone();
    for change in &told {
        for subscriber in &subscribers {
            if catch_unwind(AssertUnwindSafe(|| subscriber(&mut *host, change))).is_err() {
                log::error!("Kubache Climate: a subscriber panicked at {change:?}");
            }
        }
    }
}

#[cfg(test)]
mod tests;
