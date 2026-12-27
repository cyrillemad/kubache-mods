//! Slim Title: Kubache's own menus.
//!
//! - The title screen: one "Play" button that joins the main server, Options and Quit beside it,
//!   in a dark panel at the left edge. The other title buttons (Singleplayer, Multiplayer, Realms,
//!   Mods, the icon row) stay in the game: they are only hidden, and `KUBACHE_DEV_MENU=1` shows
//!   them again ([`title`]).
//! - The player list (Tab): drawn at the left edge with the server's name, its TPS, MSPT, uptime
//!   and player count, and each player's ping in milliseconds ([`tab`]).
//! - "Report a bug": the pause menu's bug icon opens Kubache's own form, and the report goes to
//!   our gate through the launcher instead of Mojang's tracker ([`report`]).
//! - The server side of that list: once a second the server puts its numbers in the list's
//!   header and footer, the vanilla `ClientboundTabListPacket`, so any client shows them
//!   ([`server_info`]).

mod report;
mod server_info;
mod tab;
mod target;
mod title;

/// Identify this binary even when the launcher has already moved to another build.
fn build_label() -> String {
    let id = option_env!("KUBACHE_BUILD_ID")
        .filter(|s| !s.is_empty())
        .unwrap_or("dev");
    format!("Kubache {id}")
}

use mod_api::{
    ClientHost, Flow, GuiLayerPreEvent, Hooks, ScreenInitPostEvent, ScreenOpening,
    ScreenOpeningEvent, ScreenRenderBackgroundEvent, ScreenRenderPostEvent, ServerHost,
    ServerStartedEvent, ServerTickEvent,
};

/// The mod: the title layout of the last title screen, and the server's clock.
#[derive(Default)]
pub struct SlimTitle {
    title: title::TitleState,
    report: report::ReportForm,
    server: server_info::ServerInfo,
}

#[mod_api::sunrise_mod]
impl Hooks for SlimTitle {
    fn screen_init_post(&self, _host: &dyn ClientHost, event: &mut ScreenInitPostEvent<'_>) {
        if event.screen.id == "title" {
            self.title.layout(event);
        }
        self.report.pause_menu(event, title::dev_menu());
        self.report.layout(event);
    }

    fn screen_render_post(&self, host: &dyn ClientHost, event: &mut ScreenRenderPostEvent<'_>) {
        self.report.draw(host, event.draw, event.screen);
    }

    fn screen_opening(
        &self,
        _host: &dyn ClientHost,
        event: &mut ScreenOpeningEvent<'_>,
    ) -> Option<ScreenOpening> {
        title::redirect(event.new.id).or_else(|| report::back_to_pause(event.current, event.new))
    }

    fn screen_render_background(
        &self,
        _host: &dyn ClientHost,
        event: &mut ScreenRenderBackgroundEvent<'_>,
    ) {
        if event.screen.id == "title" {
            self.title.draw(event.draw);
        }
        report::ReportForm::backdrop(event.draw, event.screen);
    }

    fn gui_layer_pre(&self, host: &dyn ClientHost, event: &mut GuiLayerPreEvent<'_>) -> Flow {
        if event.layer == "minecraft:tab_list" && tab::draw(host, event.draw) {
            // Ours is drawn: the vanilla list (centred at the top) is not.
            return Flow::Cancel;
        }
        Flow::Continue
    }

    fn server_started(&self, _host: &mut dyn ServerHost, _event: &mut ServerStartedEvent) {
        self.server.started();
    }

    fn server_tick(&self, host: &mut dyn ServerHost, event: &mut ServerTickEvent<'_>) {
        self.server.tick(host, event);
    }
}
