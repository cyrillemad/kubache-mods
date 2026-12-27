//! The server's side of the player list: once a second it sends every player the list's header
//! (the server's name) and footer (TPS, MSPT, uptime, players online and the limit) in the
//! vanilla `ClientboundTabListPacket`. Only the server knows these numbers; a vanilla client
//! shows them in its own list too.
//!
//! The texts are translatable with an English fallback (`assets/slim_title/lang`), so each
//! client reads them in its own language.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use mod_api::text::TextStyle;
use mod_api::{ServerHost, ServerTickEvent, ServerTickPhase, Text};

/// Ticks between two updates: a second at the default rate.
const EVERY: u32 = 20;

#[derive(Default)]
pub struct ServerInfo {
    started: Mutex<Option<Instant>>,
    ticks: AtomicU32,
}

impl ServerInfo {
    pub fn started(&self) {
        if let Ok(mut s) = self.started.lock() {
            *s = Some(Instant::now());
        }
    }

    pub fn tick(&self, host: &mut dyn ServerHost, event: &mut ServerTickEvent<'_>) {
        if !matches!(event.phase, ServerTickPhase::ServerTickEnd { .. }) {
            return;
        }
        if self.ticks.fetch_add(1, Ordering::Relaxed) % EVERY != 0 {
            return;
        }
        let uptime = self
            .started
            .lock()
            .ok()
            .and_then(|s| *s)
            .map_or(0, |at| at.elapsed().as_secs());
        let players = host.players().server_players();
        let (rate, mspt) = host.tick_stats();
        let stats = Stats {
            tps: tps(rate, mspt),
            mspt,
            uptime_secs: uptime,
            online: players.len(),
            max: host.server_max_players(),
        };
        let header = header();
        let footer = stats.footer();
        for player in players {
            // False for a player who left meanwhile; a text error cannot happen for these texts.
            let _ = player.tab_list(host, &header, &footer);
        }
    }
}

/// The ticks a second the server keeps up: its rate, or 1000 / MSPT when that is lower
/// (`tick_stats`).
fn tps(rate: f32, mspt: f64) -> f64 {
    let rate = f64::from(rate);
    if mspt > 0.0 {
        rate.min(1000.0 / mspt)
    } else {
        rate
    }
}

struct Stats {
    tps: f64,
    mspt: f64,
    uptime_secs: u64,
    online: usize,
    max: Option<u32>,
}

fn colored(text: impl Into<String>, color: &str) -> Text {
    Text::literal(text).with_style(style(color, false))
}

fn header() -> Text {
    Text::literal(crate::build_label()).with_style(style("gold", true))
}

/// Green while a tick fits in its 50 ms, yellow when it is close, red when the server lags.
fn load_color(mspt: f64) -> &'static str {
    if mspt < 40.0 {
        "green"
    } else if mspt <= 50.0 {
        "yellow"
    } else {
        "red"
    }
}

impl Stats {
    fn footer(&self) -> Text {
        let color = load_color(self.mspt);
        let max = self.max.map_or_else(|| "?".to_owned(), |m| m.to_string());
        let (h, m) = (self.uptime_secs / 3600, self.uptime_secs / 60 % 60);
        let uptime = Text::translate_with_fallback(
            "slim_title.tab.uptime",
            "%sh %sm",
            vec![
                Text::literal(h.to_string()),
                Text::literal(format!("{m:02}")),
            ],
        );
        Text::translate_with_fallback(
            "slim_title.tab.stats",
            "TPS %s · MSPT %s · up %s · %s/%s players",
            vec![
                colored(format!("{:.1}", self.tps), color),
                colored(format!("{:.1}", self.mspt), color),
                uptime,
                Text::literal(self.online.to_string()),
                Text::literal(max),
            ],
        )
        .with_style(style("gray", false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_names_the_running_server_build() {
        let expected = option_env!("KUBACHE_BUILD_ID")
            .filter(|s| !s.is_empty())
            .unwrap_or("dev");
        assert_eq!(
            header().content,
            mod_api::text::TextContent::Literal(format!("Kubache {expected}"))
        );
    }

    #[test]
    fn tps_is_the_rate_unless_ticks_take_longer() {
        assert_eq!(tps(20.0, 4.0), 20.0);
        assert_eq!(tps(20.0, 100.0), 10.0);
        assert_eq!(tps(20.0, 0.0), 20.0);
    }

    #[test]
    fn load_colours() {
        assert_eq!(load_color(3.0), "green");
        assert_eq!(load_color(45.0), "yellow");
        assert_eq!(load_color(80.0), "red");
    }
}

/// A text style with `color` (a named colour) and, if `bold`, bold.
fn style(color: impl Into<String>, bold: bool) -> TextStyle {
    let mut style = TextStyle::default();
    style.color = Some(color.into());
    if bold {
        style.bold = Some(true);
    }
    style
}
