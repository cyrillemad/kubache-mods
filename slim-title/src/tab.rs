//! The player list (Tab) at the left edge of the screen, in place of vanilla's centred one.
//!
//! What the client knows on its own: the listed players with each one's ping
//! (`ClientTabList`), its own ping, and the connected server (`ClientServer`; a single-player
//! world's name). What only the server knows (its name, TPS, MSPT, uptime, the player limit)
//! comes in the list's header and footer, which the server side of this mod sets
//! ([`crate::server_info`]); a server without it just shows no such lines.

use std::ops::ControlFlow;

use mod_api::text::TextStyle;
use mod_api::{ClientHost, DrawContext, Identifier, Text};

/// Where the panel starts, in GUI pixels from the top left.
const AT: [f32; 2] = [4.0, 4.0];
const PAD: f32 = 4.0;
/// One text line (the font is 9 pixels tall).
const LINE: f32 = 10.0;
const MIN_WIDTH: f32 = 140.0;
/// Space between a name and its ping.
const GAP: f32 = 12.0;
/// Vanilla's list (`PlayerTabOverlay`) draws at most 80 players.
const MAX_ROWS: usize = 80;

const PANEL: u32 = 0xB010_1014;
const ACCENT: u32 = 0xFFE0_A040;
const RULE: u32 = 0x40FF_FFFF;
const WHITE: u32 = 0xFFFF_FFFF;
const GRAY: u32 = 0xFFA0_A0A8;

struct Row {
    display: Text,
    latency: i32,
}

/// Ping colours as vanilla's bars read: good, fair, poor; unknown is gray.
fn ping_color(ms: i32) -> u32 {
    match ms {
        ..0 => GRAY,
        0..150 => 0xFF55_FF55,
        150..300 => 0xFFFF_FF55,
        _ => 0xFFFF_5555,
    }
}

fn ms(ms: i32) -> Text {
    let n = if ms < 0 {
        "?".to_owned()
    } else {
        ms.to_string()
    };
    Text::translate_with_fallback("slim_title.tab.ms", "%s ms", vec![Text::literal(n)])
}

fn gold_bold(text: impl Into<String>) -> Text {
    Text::literal(text).with_style(style("gold", true))
}

/// Whether the player holds the list key (`key.playerlist`, Tab by default).
fn list_key_down(host: &dyn ClientHost) -> bool {
    host.vanilla_key_mapping("key.playerlist")
        .ok()
        .and_then(|m| m.is_down(host).ok())
        .unwrap_or(false)
}

/// Draws the list while the list key is held; false when it drew nothing (vanilla's list then
/// runs as usual, which draws nothing either outside multiplayer).
pub fn draw(host: &dyn ClientHost, draw: &mut dyn DrawContext) -> bool {
    if !list_key_down(host) {
        return false;
    }
    let session = host.client_session();
    let Some(server) = session.client_server() else {
        return false;
    };
    let Ok(Some(list)) = session.client_tab_list() else {
        return false;
    };
    let mut rows = Vec::new();
    let mut listed = 0usize;
    let _ = list.visit_entries(&mut |entry| {
        listed += 1;
        if rows.len() < MAX_ROWS {
            let display = entry
                .copy_display()
                .unwrap_or_else(|_| Text::literal(entry.name()));
            rows.push(Row {
                display,
                latency: entry.latency(),
            });
        }
        ControlFlow::Continue(())
    });
    // Vanilla shows no list for a single-player world nobody else is in.
    if server.integrated_local && listed <= 1 {
        return false;
    }
    let header = list
        .copy_header()
        .ok()
        .flatten()
        .unwrap_or_else(|| gold_bold(server.name.unwrap_or("Kubache")));
    let footer = list.copy_footer().ok().flatten();
    let you = Text::translate_with_fallback(
        "slim_title.tab.you",
        "Online: %s · your ping: %s",
        vec![
            Text::literal(listed.to_string()),
            session
                .client_latency()
                .map_or_else(|| Text::literal("?"), |p| ms(p as i32)),
        ],
    );
    let Ok(font) = Identifier::parse("minecraft:default") else {
        return false;
    };

    // Measure.
    let [_, screen_h] = draw.size();
    let mut width = MIN_WIDTH;
    for line in [Some(&header), footer.as_ref(), Some(&you)]
        .into_iter()
        .flatten()
    {
        width = width.max(draw.text_width_styled(line) + 2.0 * PAD);
    }
    for row in &rows {
        width = width.max(
            draw.text_width_styled(&row.display)
                + GAP
                + draw.text_width_styled(&ms(row.latency))
                + 2.0 * PAD,
        );
    }
    let info_lines = if footer.is_some() { 3.0 } else { 2.0 };
    let top_part = PAD + info_lines * LINE + 3.0;
    // Rows that fit on the screen; the rest are counted in a last line.
    let room = ((screen_h - AT[1] - top_part - PAD - LINE) / LINE).max(0.0) as usize;
    let (shown, more) = if rows.len() > room {
        (room.saturating_sub(1), listed - room.saturating_sub(1))
    } else {
        (rows.len(), listed - rows.len())
    };
    let height = top_part + (shown + usize::from(more > 0)) as f32 * LINE + PAD;

    // Draw.
    let [x, y] = AT;
    draw.fill([x, y, width, height], PANEL);
    draw.fill([x, y, 2.0, height], ACCENT);
    let mut line_y = y + PAD;
    let text = |draw: &mut dyn DrawContext, t: &Text, at: [f32; 2], argb: u32| {
        let _ = draw.text_with_font(&font, t, at, argb, true);
    };
    text(draw, &header, [x + PAD + 2.0, line_y], WHITE);
    line_y += LINE;
    if let Some(footer) = &footer {
        text(draw, footer, [x + PAD + 2.0, line_y], WHITE);
        line_y += LINE;
    }
    text(draw, &you, [x + PAD + 2.0, line_y], GRAY);
    line_y += LINE + 1.0;
    draw.fill([x + PAD, line_y, width - 2.0 * PAD, 1.0], RULE);
    line_y += 2.0;
    for row in rows.iter().take(shown) {
        text(draw, &row.display, [x + PAD + 2.0, line_y], WHITE);
        let ping = ms(row.latency);
        let w = draw.text_width_styled(&ping);
        text(
            draw,
            &ping,
            [x + width - PAD - w, line_y],
            ping_color(row.latency),
        );
        line_y += LINE;
    }
    if more > 0 {
        let rest = Text::translate_with_fallback(
            "slim_title.tab.more",
            "and %s more",
            vec![Text::literal(more.to_string())],
        );
        text(draw, &rest, [x + PAD + 2.0, line_y], GRAY);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ping_colours() {
        assert_eq!(ping_color(-1), GRAY);
        assert_eq!(ping_color(30), 0xFF55_FF55);
        assert_eq!(ping_color(200), 0xFFFF_FF55);
        assert_eq!(ping_color(900), 0xFFFF_5555);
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
