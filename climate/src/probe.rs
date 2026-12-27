//! What the climate costs, for measurements. Off unless `KUBACHE_CREATE_PROBE` is set, the switch
//! of Create's probe; the lines are of the same form and go to the server's log:
//!
//! - `t climate.search_us`: the time of all levels in a tick, which `search_micros` limits;
//! - `t climate.thermometer_us`: the lines for those who hold a thermometer;
//! - `n climate.search_cells`: cells that searches took in;
//! - `n climate.rooms`, `n climate.sources`: rooms, and the heat sources known to them;
//! - `n climate.queue`: searches, changed columns and chunks that wait for their turn;
//! - `peak ...`: the 99th percentile of the ticks for the time, else the largest value.

use std::cell::RefCell;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::state;

/// Server ticks per report, as in Create's.
const TICKS: usize = 200;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Load {
    pub rooms: usize,
    pub sources: usize,
    pub queue: usize,
}

/// The times of a part of the work.
#[derive(Default)]
struct Times {
    /// Of the running tick.
    now: Duration,
    calls: u32,
    /// One of every tick since the last report.
    ticks: Vec<Duration>,
}

#[derive(Default)]
struct Probe {
    search: Times,
    thermometer: Times,
    /// Since the last report.
    cells: u64,
    loads: Vec<Load>,
}

thread_local! {
    /// The levels tick on the server thread.
    static PROBE: RefCell<Probe> = RefCell::default();
}

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let is_on = |v: String| !v.is_empty() && v != "0" && !v.eq_ignore_ascii_case("off");
        std::env::var("KUBACHE_CREATE_PROBE").is_ok_and(is_on)
    })
}

/// The work of one level in this tick.
pub(crate) fn level(time: Duration, cells: u32) {
    PROBE.with_borrow_mut(|probe| probe.level(time, cells));
}

/// Does the work of the thermometers.
pub(crate) fn thermometer(work: impl FnOnce()) {
    if !on() {
        return work();
    }
    let start = Instant::now();
    work();
    PROBE.with_borrow_mut(|probe| probe.thermometer.add(start.elapsed()));
}

/// The end of a server tick.
pub(crate) fn tick() {
    if !on() {
        return;
    }
    let mut load = Load::default();
    state::with(|climate| {
        for level in climate.levels.values() {
            let more = level.load();
            load.rooms += more.rooms;
            load.sources += more.sources;
            load.queue += more.queue;
        }
    });
    for line in PROBE.with_borrow_mut(|probe| probe.tick(load)) {
        log::info!("[probe] {line}");
    }
}

impl Times {
    fn add(&mut self, time: Duration) {
        self.now += time;
        self.calls += 1;
    }

    fn end_tick(&mut self) {
        self.ticks.push(std::mem::take(&mut self.now));
    }

    fn lines(mut self, name: &str) -> [String; 2] {
        self.ticks.sort_unstable();
        let us = |time: Duration| time.as_secs_f64() * 1e6;
        let mean = us(self.ticks.iter().sum()) / TICKS as f64;
        let calls = f64::from(self.calls) / TICKS as f64;
        let most = us(self.ticks[TICKS - 1]);
        let p99 = us(self.ticks[TICKS * 99 / 100 - 1]);
        [
            format!("t climate.{name} {mean:.1} us/tick {calls:.2} calls/tick max {most:.1} us"),
            format!("peak climate.{name} {p99:.0}"),
        ]
    }
}

impl Probe {
    fn level(&mut self, time: Duration, cells: u32) {
        self.search.add(time);
        self.cells += u64::from(cells);
    }

    /// The lines of a report if it is time for one.
    fn tick(&mut self, load: Load) -> Vec<String> {
        self.search.end_tick();
        self.thermometer.end_tick();
        self.loads.push(load);
        if self.loads.len() < TICKS {
            return Vec::new();
        }
        let probe = std::mem::take(self);
        let per_tick = |sum: f64| sum / TICKS as f64;
        let mut lines = vec![format!("report over {TICKS} server ticks")];
        lines.extend(probe.search.lines("search_us"));
        lines.extend(probe.thermometer.lines("thermometer_us"));
        let cells = per_tick(probe.cells as f64);
        lines.push(format!("n climate.search_cells {cells:.2}/tick"));
        let loads = probe.loads;
        let values: [(&str, fn(&Load) -> usize); 3] = [
            ("rooms", |load| load.rooms),
            ("sources", |load| load.sources),
            ("queue", |load| load.queue),
        ];
        for (name, value) in values {
            let sum: usize = loads.iter().map(value).sum();
            lines.push(format!("n climate.{name} {:.2}/tick", per_tick(sum as f64)));
            let most = loads.iter().map(value).max().unwrap_or(0);
            lines.push(format!("peak climate.{name} {most}"));
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_sums_up_its_ticks() {
        let mut probe = Probe::default();
        for round in 0..2 {
            for tick in 1..=200_u64 {
                probe.level(Duration::from_micros(tick), 60);
                probe.level(Duration::from_micros(tick), 4);
                probe.thermometer.add(Duration::from_micros(10));
                let queue = if tick == 7 { 100 } else { 0 };
                let (rooms, sources) = (3, 5);
                let lines = probe.tick(Load {
                    rooms,
                    sources,
                    queue,
                });
                if tick < 200 {
                    assert_eq!(lines, [""; 0], "{round}, {tick}");
                    continue;
                }
                let expected = [
                    "report over 200 server ticks",
                    "t climate.search_us 201.0 us/tick 2.00 calls/tick max 400.0 us",
                    "peak climate.search_us 396",
                    "t climate.thermometer_us 10.0 us/tick 1.00 calls/tick max 10.0 us",
                    "peak climate.thermometer_us 10",
                    "n climate.search_cells 64.00/tick",
                    "n climate.rooms 3.00/tick",
                    "peak climate.rooms 3",
                    "n climate.sources 5.00/tick",
                    "peak climate.sources 5",
                    "n climate.queue 0.50/tick",
                    "peak climate.queue 100",
                ];
                assert_eq!(lines, expected);
            }
        }
    }
}
