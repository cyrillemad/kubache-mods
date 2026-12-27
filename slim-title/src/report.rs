//! "Report a bug": the pause menu's bug icon (vanilla's link to Mojang's tracker) opens Kubache's
//! own form, and the report goes to our receiver.
//!
//! The form only takes the player's text: `ClientHost::send_bug_report` adds the rest (name,
//! build, server, system, the end of the log; see `docs/privacy/report-data.md`) and sends it to
//! the address the game was built with, on a worker; the status line reads
//! `ClientHost::bug_report_status` every frame. A build made without an address answers ticket 0,
//! and the form says sending is unavailable.
//!
//! The vanilla icon is only hidden: its own code (`ConfirmLinkScreen` to Mojang) stays in the game,
//! and `KUBACHE_DEV_MENU=1` keeps it, as for the title screen.

use std::sync::{Arc, Mutex};

use mod_api::client::widgets::{Button, SpriteIconButton, TextField, WidgetTooltip};
use mod_api::text::TextContent;
use mod_api::{
    BugReportStatus, ClientHost, DrawContext, ScreenChild, ScreenInitPostEvent, ScreenOpening,
    ScreenTarget, ScreenView, Text,
};

/// The mod's own screen: its id is the mod's.
const SCREEN: &str = "slim_title";
/// `ScreenView.id` of the pause menu.
const PAUSE: &str = "paused";
/// The vanilla icon's label (`PauseScreen.REPORT_BUGS`) and sprite.
const BUGS_KEY: &str = "menu.reportBugs";
const BUG_SPRITE: &str = "pause_menu/bug";
/// Longest text, in UTF-16 units as the field counts them: under the report's 16 KiB in UTF-8.
const MAX_TEXT: usize = 2000;

const WHITE: u32 = 0xFFFF_FFFF;
const GREY: u32 = 0xFFA0_A0A8;
const GOOD: u32 = 0xFF80_E080;
const BAD: u32 = 0xFFFF_8080;

/// Where the form stands.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Status {
    Idle,
    Sending,
    Sent(String),
    Failed(Failure),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Failure {
    Unavailable,
    Empty,
    /// Minutes to wait.
    RateLimited(u64),
    Unreachable,
    Other,
}

/// What the form has done: the ticket of the report it sent (0: none), or why it sent nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Sending {
    ticket: u64,
    refused: Option<Failure>,
}

/// The form's draft and what it sent; they outlive a resize of the screen.
#[derive(Default)]
pub struct ReportForm {
    draft: Arc<Mutex<String>>,
    sending: Arc<Mutex<Sending>>,
}

fn label_key(child: &ScreenChild) -> Option<&str> {
    match &child.message.as_ref()?.content {
        TextContent::Translatable { key, .. } => Some(key),
        _ => None,
    }
}

fn tr(key: &str, fallback: &str) -> Text {
    Text::translate_with_fallback(key, fallback, Vec::new())
}

/// The selected language's text for `key`, `%s` replaced by `arg`.
fn say(host: &dyn ClientHost, key: &str, fallback: &str, arg: &str) -> String {
    host.translate(key)
        .unwrap_or_else(|| fallback.to_owned())
        .replacen("%s", arg, 1)
}

/// The form's status from what it sent and the game's word on that report.
fn status_of(host: &dyn ClientHost, sending: Sending) -> Status {
    if let Some(failure) = sending.refused {
        return Status::Failed(failure);
    }
    if sending.ticket == 0 {
        return Status::Idle;
    }
    from_game(host.bug_report_status(sending.ticket))
}

fn from_game(status: BugReportStatus) -> Status {
    match status {
        BugReportStatus::Sending => Status::Sending,
        BugReportStatus::Sent(id) => Status::Sent(id),
        BugReportStatus::RateLimited(secs) => {
            Status::Failed(Failure::RateLimited(secs.min(86_400).div_ceil(60).max(1)))
        }
        BugReportStatus::Unreachable => Status::Failed(Failure::Unreachable),
        _ => Status::Failed(Failure::Other),
    }
}

fn read(sending: &Arc<Mutex<Sending>>) -> Sending {
    sending.lock().map(|s| *s).unwrap_or_default()
}

fn write(sending: &Arc<Mutex<Sending>>, value: Sending) {
    if let Ok(mut s) = sending.lock() {
        *s = value;
    }
}

impl ReportForm {
    /// The pause menu: the bug icon opens the form instead of Mojang's tracker.
    pub fn pause_menu(&self, event: &mut ScreenInitPostEvent<'_>, dev_menu: bool) {
        if dev_menu || event.screen.id != PAUSE {
            return;
        }
        let Some(icon) = event
            .widgets
            .children()
            .iter()
            .find(|c| label_key(c) == Some(BUGS_KEY))
            .cloned()
        else {
            return;
        };
        event.widgets.set_visible(icon.id, false);
        let sending = self.sending.clone();
        let label = tr(BUGS_KEY, "Report Bugs");
        let button = SpriteIconButton::icon_only(icon.rect, BUG_SPRITE, move |host| {
            // A finished report (sent or not) gives way to a new one; a draft stays.
            if status_of(host, read(&sending)) != Status::Sending {
                write(&sending, Sending::default());
            }
            host.mod_screen_open_child(SCREEN);
        })
        .icon_size(15.0)
        .tooltip(WidgetTooltip::new(label));
        event.widgets.add_widget(Box::new(button));
    }

    /// The form, on the mod's own screen.
    pub fn layout(&self, event: &mut ScreenInitPostEvent<'_>) {
        if event.screen.mod_screen != Some(SCREEN) {
            return;
        }
        let [_, _, w, h] = event.screen.rect;
        let g = Geometry::of(w, h);
        let draft = self.draft.lock().map(|d| d.clone()).unwrap_or_default();
        let on_change = self.draft.clone();
        let field = event.widgets.add_text_field(
            TextField::new(g.field, MAX_TEXT)
                .value(draft)
                .hint(tr("slim_title.report.hint", "Describe the bug…"))
                .on_change(move |text, _host| {
                    if let Ok(mut d) = on_change.lock() {
                        *d = text.to_owned();
                    }
                }),
        );
        event.widgets.set_initial_focus(field);
        let (draft, sending) = (self.draft.clone(), self.sending.clone());
        event.widgets.add_button(Button::new(
            g.send,
            tr("slim_title.report.send", "Send"),
            move |_state, host| send(host, &draft, &sending),
        ));
        event.widgets.add_button(Button::new(
            g.close,
            tr("slim_title.report.close", "Close"),
            // Back to the pause menu it was opened from, as Escape does.
            |_state, host| host.mod_screen_close(SCREEN),
        ));
    }

    /// Darkens the world behind the form, as vanilla does behind an in-game screen, so the words
    /// read over a bright scene; the form's widgets draw over it.
    pub fn backdrop(draw: &mut dyn DrawContext, screen: &ScreenView<'_>) {
        if screen.mod_screen == Some(SCREEN) {
            let [x, y, w, h] = screen.rect;
            draw.fill_gradient([x, y, w, h], 0xC010_1010, 0xD010_1010);
        }
    }

    /// The form's words: title, prompt, what goes with the text, and the status.
    pub fn draw(&self, host: &dyn ClientHost, draw: &mut dyn DrawContext, screen: &ScreenView<'_>) {
        if screen.mod_screen != Some(SCREEN) {
            return;
        }
        let [_, _, w, h] = screen.rect;
        let g = Geometry::of(w, h);
        let cx = w / 2.0;
        let centered = |draw: &mut dyn DrawContext, text: &str, y: f32, color: u32| {
            let x = (cx - draw.text_width(text) / 2.0).floor();
            draw.text(text, [x, y], color, true);
        };
        let title = say(host, "slim_title.report.title", "Report a bug", "");
        centered(draw, &title, g.field[1] - 34.0, WHITE);
        let prompt = say(
            host,
            "slim_title.report.prompt",
            "What happened, and what were you doing just before?",
            "",
        );
        for (i, line) in wrap(draw, &prompt, g.field[2]).iter().enumerate().take(2) {
            centered(draw, line, g.field[1] - 22.0 + 10.0 * i as f32, GREY);
        }
        let attached = say(
            host,
            "slim_title.report.attached",
            "Sent with it: your nick, the server, the build, OS and graphics card, the end of the game log.",
            "",
        );
        let mut y = g.field[1] + g.field[3] + 6.0;
        for line in wrap(draw, &attached, g.field[2]).iter().take(3) {
            centered(draw, line, y, GREY);
            y += 10.0;
        }
        let status = status_of(host, read(&self.sending));
        if matches!(status, Status::Sent(_)) {
            // Sent: the next report starts from a blank draft.
            if let Ok(mut d) = self.draft.lock() {
                d.clear();
            }
        }
        let (text, color) = match status {
            Status::Idle => return,
            Status::Sending => (say(host, "slim_title.report.sending", "Sending…", ""), GREY),
            Status::Sent(id) => (
                say(
                    host,
                    "slim_title.report.sent",
                    "Sent. Report number: %s",
                    &id,
                ),
                GOOD,
            ),
            Status::Failed(f) => (failure_text(host, f), BAD),
        };
        let mut y = g.send[1] - 12.0;
        let lines = wrap(draw, &text, g.field[2]);
        y -= 10.0 * lines.len().saturating_sub(1).min(1) as f32;
        for line in lines.iter().take(2) {
            centered(draw, line, y, color);
            y += 10.0;
        }
    }
}

fn failure_text(host: &dyn ClientHost, f: Failure) -> String {
    match f {
        Failure::Unavailable => say(
            host,
            "slim_title.report.unavailable",
            "Sending is unavailable in this build.",
            "",
        ),
        Failure::Empty => say(
            host,
            "slim_title.report.empty",
            "Write what happened first.",
            "",
        ),
        Failure::RateLimited(min) => say(
            host,
            "slim_title.report.rate_limited",
            "Too many reports. Try again in %s min.",
            &min.to_string(),
        ),
        Failure::Unreachable => say(
            host,
            "slim_title.report.unreachable",
            "The server is not answering. Try again later.",
            "",
        ),
        Failure::Other => say(
            host,
            "slim_title.report.failed",
            "Not sent. Try again later.",
            "",
        ),
    }
}

/// Where the form's parts go on a `w` x `h` GUI screen.
struct Geometry {
    field: [f32; 4],
    send: [f32; 4],
    close: [f32; 4],
}

impl Geometry {
    fn of(w: f32, h: f32) -> Self {
        let cx = (w / 2.0).floor();
        let fw = (w - 40.0).clamp(200.0, 360.0).floor();
        let top = (h / 2.0 - 40.0).floor();
        let buttons = top + 20.0 + 6.0 + 30.0 + 22.0;
        Geometry {
            field: [cx - (fw / 2.0).floor(), top, fw, 20.0],
            send: [cx - 102.0, buttons, 100.0, 20.0],
            close: [cx + 2.0, buttons, 100.0, 20.0],
        }
    }
}

/// `text` broken at spaces into lines no wider than `width`.
fn wrap(draw: &dyn DrawContext, text: &str, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let candidate = if line.is_empty() {
            word.to_owned()
        } else {
            format!("{line} {word}")
        };
        if !line.is_empty() && draw.text_width(&candidate) > width {
            lines.push(std::mem::replace(&mut line, word.to_owned()));
        } else {
            line = candidate;
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// The form opens only from the pause menu; leaving it (Close or Escape) goes back there, as a
/// vanilla sub-screen of the pause menu does. The engine keeps a parent only for options and mod
/// screens, so the closing form's way to the world is turned to the pause menu here.
pub fn back_to_pause(current: &ScreenView<'_>, new: &ScreenView<'_>) -> Option<ScreenOpening> {
    (current.mod_screen == Some(SCREEN) && new.id == "playing")
        .then_some(ScreenOpening::Vanilla(ScreenTarget::Pause))
}

/// "Send": hands the text to the game, which gathers the rest and sends it on a worker; the
/// status line reads how it went.
fn send(host: &mut dyn ClientHost, draft: &Arc<Mutex<String>>, sending: &Arc<Mutex<Sending>>) {
    let busy = matches!(
        status_of(host, read(sending)),
        Status::Sending | Status::Sent(_)
    );
    if busy {
        return;
    }
    let text = draft
        .lock()
        .map(|d| d.trim().to_owned())
        .unwrap_or_default();
    if text.is_empty() {
        return write(
            sending,
            Sending {
                ticket: 0,
                refused: Some(Failure::Empty),
            },
        );
    }
    let ticket = host.send_bug_report(&text);
    // Text that isn't blank gets no ticket only from a build made without a report address.
    let refused = (ticket == 0).then_some(Failure::Unavailable);
    write(sending, Sending { ticket, refused });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_game_s_word_on_a_report() {
        assert_eq!(from_game(BugReportStatus::Sending), Status::Sending);
        assert_eq!(
            from_game(BugReportStatus::Sent("20261215-0a1b".into())),
            Status::Sent("20261215-0a1b".into())
        );
        assert_eq!(
            from_game(BugReportStatus::RateLimited(61)),
            Status::Failed(Failure::RateLimited(2))
        );
        assert_eq!(
            from_game(BugReportStatus::RateLimited(1)),
            Status::Failed(Failure::RateLimited(1))
        );
        assert_eq!(
            from_game(BugReportStatus::RateLimited(u64::MAX)),
            Status::Failed(Failure::RateLimited(24 * 60))
        );
        assert_eq!(
            from_game(BugReportStatus::Unreachable),
            Status::Failed(Failure::Unreachable)
        );
        assert_eq!(
            from_game(BugReportStatus::Refused("too_large".into())),
            Status::Failed(Failure::Other)
        );
        assert_eq!(
            from_game(BugReportStatus::Unknown),
            Status::Failed(Failure::Other)
        );
    }
}
