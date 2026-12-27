//! The title screen: "Play", Options and Quit in a panel at the left edge.
//!
//! Every other title button (Singleplayer, Multiplayer, Realms, Mods, the icon row) is only
//! hidden, never removed: the game's own code for them stays, and `KUBACHE_DEV_MENU=1` (any value
//! but empty or `0`) shows the whole vanilla column again, moved to the left edge as before.

use std::sync::Mutex;

use mod_api::text::TextContent;
use mod_api::{
    Button, ClientHost, DrawContext, ScreenChild, ScreenInitPostEvent, ScreenOpening, ScreenTarget,
    Text,
};

use crate::target::{self, Source};

/// Gap between the window's left edge and the buttons, in GUI pixels.
const MARGIN: f32 = 16.0;
/// Panel padding around the buttons.
const PAD: f32 = 8.0;
/// Vanilla buttons and icon buttons are 20 GUI pixels tall; text links are shorter.
const MIN_BUTTON_HEIGHT: f32 = 20.0;
/// A row of buttons and the gap under it (vanilla's title rows are 24 apart).
const ROW: f32 = 24.0;
/// "Play" is as wide as vanilla's Singleplayer.
const PLAY_WIDTH: f32 = 200.0;
/// The panel, its accent edge and the hint under it (ARGB).
const PANEL: u32 = 0xB010_1014;
const ACCENT: u32 = 0xFFE0_A040;
const HINT: u32 = 0xFFE0_E0E4;

/// The title buttons kept for players: Options... and Quit Game (`TitleScreen.init`).
const KEPT: [&str; 2] = ["menu.options", "menu.quit"];

/// The button panel and build label from the last title layout.
#[derive(Default)]
pub struct TitleState {
    drawn: Mutex<Option<Drawn>>,
}

struct Drawn {
    panel: [f32; 4],
    hint: String,
}

pub fn dev_menu() -> bool {
    std::env::var("KUBACHE_DEV_MENU").is_ok_and(|v| !v.is_empty() && v != "0")
}

/// The translation key of a vanilla button's label, if it has one.
fn key(child: &ScreenChild) -> Option<&str> {
    match &child.message.as_ref()?.content {
        TextContent::Translatable { key, .. } => Some(key),
        _ => None,
    }
}

impl TitleState {
    pub fn layout(&self, event: &mut ScreenInitPostEvent<'_>) {
        // Buttons only: the copyright line at the bottom is a (short) clickable text widget too.
        let buttons: Vec<ScreenChild> = event
            .widgets
            .children()
            .iter()
            .filter(|c| c.visible && c.rect[3] >= MIN_BUTTON_HEIGHT)
            .cloned()
            .collect();
        let Some(top) = buttons.iter().map(|c| c.rect[1]).reduce(f32::min) else {
            return;
        };
        let drawn = if dev_menu() {
            shift_left(event, &buttons)
        } else {
            players_menu(event, &buttons, top)
        };
        if let Ok(mut slot) = self.drawn.lock() {
            *slot = drawn;
        }
    }

    pub fn draw(&self, draw: &mut dyn DrawContext) {
        let Ok(slot) = self.drawn.lock() else {
            return;
        };
        let Some(drawn) = slot.as_ref() else {
            return;
        };
        let [x, y, w, h] = drawn.panel;
        draw.fill([x, y, w, h], PANEL);
        draw.fill([x + w - 2.0, y, 2.0, h], ACCENT);
        draw.text(&drawn.hint, [x + PAD, y + h + 4.0], HINT, true);
    }
}

/// The owner's first version, for developers: the whole vanilla column moved to the left edge.
fn shift_left(event: &mut ScreenInitPostEvent<'_>, buttons: &[ScreenChild]) -> Option<Drawn> {
    let left = buttons.iter().map(|c| c.rect[0]).reduce(f32::min)?;
    let shift = MARGIN - left;
    let (mut top, mut bottom, mut right) = (f32::MAX, f32::MIN, f32::MIN);
    for child in buttons {
        let [x, y, w, h] = child.rect;
        event.widgets.set_position(child.id, x + shift, y);
        top = top.min(y);
        bottom = bottom.max(y + h);
        right = right.max(x + shift + w);
    }
    Some(Drawn {
        panel: [
            MARGIN - PAD,
            top - PAD,
            right - MARGIN + 2.0 * PAD,
            bottom - top + 2.0 * PAD,
        ],
        hint: format!("{} · KUBACHE_DEV_MENU", crate::build_label()),
    })
}

/// The players' title: "Play" on top, the Options and Quit row under it, nothing else.
fn players_menu(
    event: &mut ScreenInitPostEvent<'_>,
    buttons: &[ScreenChild],
    top: f32,
) -> Option<Drawn> {
    let mut kept: Vec<&ScreenChild> = Vec::new();
    for child in buttons {
        if key(child).is_some_and(|k| KEPT.contains(&k)) {
            kept.push(child);
        } else {
            event.widgets.set_visible(child.id, false);
        }
    }
    let play = Button::new(
        [MARGIN, top, PLAY_WIDTH, MIN_BUTTON_HEIGHT],
        Text::translate_with_fallback("slim_title.menu.play", "Play", Vec::new()),
        |_, host| play(host),
    );
    event.widgets.add_button(play);
    // The kept row keeps its own spacing (Options left, Quit right); it moves under "Play".
    let mut right = MARGIN + PLAY_WIDTH;
    let mut bottom = top + MIN_BUTTON_HEIGHT;
    if let Some(row_left) = kept.iter().map(|c| c.rect[0]).reduce(f32::min) {
        let row_top = kept.iter().map(|c| c.rect[1]).fold(f32::MAX, f32::min);
        for child in &kept {
            let [x, y, w, h] = child.rect;
            let (nx, ny) = (MARGIN + x - row_left, top + ROW + y - row_top);
            event.widgets.set_position(child.id, nx, ny);
            right = right.max(nx + w);
            bottom = bottom.max(ny + h);
        }
    }
    let target = target::main_server();
    // A player sees no address: theirs is the launcher's local proxy. A developer sees where
    // "Play" goes without a launcher.
    let mut label = crate::build_label();
    if target.source != Source::Launcher {
        label.push_str(&format!("  -> {}", target.address));
    }
    Some(Drawn {
        panel: [
            MARGIN - PAD,
            top - PAD,
            right - MARGIN + 2.0 * PAD,
            bottom - top + 2.0 * PAD,
        ],
        hint: label,
    })
}

/// "Play": join the main server ([`target::main_server`]). The client starts the connection once
/// this press returns; a failure shows as for any join. A second press while it is under way is
/// refused by the host.
fn play(host: &mut dyn ClientHost) {
    let _ = host.connect_to_server(&target::main_server().address);
}

/// Players never see the server list: leaving a server (the pause menu's Disconnect, the
/// Disconnected screen's back button) goes to the title screen, where Play is.
pub fn redirect(new_screen: &str) -> Option<ScreenOpening> {
    (new_screen == "multiplayer" && !dev_menu())
        .then_some(ScreenOpening::Vanilla(ScreenTarget::Title))
}
