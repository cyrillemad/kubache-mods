//! Kubache's circuits (id `kubache_circuits`), built into the game and always on: wires on any
//! side of a block and the signals in them. What they do is in the `circuit-rules` crate
//! (`mods/circuits/rules`); this crate binds it to the mod API. After Project: Red by MrTJP,
//! see LICENSES/ProjectRed-MIT.txt.

pub mod bench;
mod click;
mod debug;
mod glow;
mod look;
mod net;
pub mod parts;
mod place;
mod plate;
mod saved;
mod shape;
mod state;
mod world;

use std::sync::Arc;

use mod_api::{
    AddSectionGeometryEvent, BlockChangedEvent, BuildCreativeModeTabContentsEvent, ChunkLoadEvent,
    ChunkSentEvent, ChunkUnwatchEvent, ClientHost, ClientPlayerLoggingOutEvent, ClientReloadHost,
    ClientResourcesReloadedEvent, ClientSetupContext, ClientSetupEvent, ClientTickPostEvent, Flow,
    Hooks, HostSide, LevelHost, LevelLoadEvent, LevelTickPostEvent, PlayerLoggedOutEvent,
    PrepareRenderBuffersEvent, RegisterCommandsEvent, RegisterRenderPipelinesEvent,
    RegisterSpriteSourcesEvent, Registrar, RegistrationContext, RenderLevelStageEvent,
    RightClickBlockEvent, ServerAboutToStartEvent, ServerHost, ServerStoppedEvent,
    ServerStoppingEvent, ServerTickEvent, ServerTickPhase, WorldSaveStartEvent,
};

/// The mod.
#[derive(Default)]
pub struct Circuits;

#[mod_api::sunrise_mod]
impl Hooks for Circuits {
    fn register(&self, registrar: &mut dyn Registrar, _: &RegistrationContext) {
        place::register(registrar);
        saved::register(registrar);
        net::register(registrar);
    }

    fn server_about_to_start(&self, _: &mut dyn ServerHost, _: &mut ServerAboutToStartEvent) {
        state::open();
    }

    fn level_load(&self, host: &mut dyn ServerHost, event: &mut LevelLoadEvent<'_>) {
        if event.dimension == state::OVERWORLD {
            saved::load(host);
        }
    }

    fn world_save_start(&self, host: &mut dyn ServerHost, _: &mut WorldSaveStartEvent) {
        saved::store(host);
    }

    /// The world is saved after this.
    fn server_stopping(&self, host: &mut dyn ServerHost, _: &mut ServerStoppingEvent) {
        saved::store(host);
    }

    fn chunk_load(&self, host: &mut dyn ServerHost, event: &mut ChunkLoadEvent<'_>) {
        place::chunk_loaded(host, event.dimension, event.chunk);
    }

    fn server_stopped(&self, _: &mut dyn ServerHost, _: &mut ServerStoppedEvent) {
        state::close();
        net::close();
    }

    fn level_tick_post(&self, host: HostSide, event: &mut LevelTickPostEvent) {
        if let HostSide::Server(host) = host {
            place::level_tick(host, event.level);
            if event.level.in_place(host) {
                let dimension = event.level.dimension_id();
                world::greet(&mut world::Server(host), dimension);
                world::tick(&mut world::Server(host), dimension);
            }
        }
    }

    fn server_tick(&self, host: &mut dyn ServerHost, event: &mut ServerTickEvent<'_>) {
        match event.phase {
            ServerTickPhase::ServerTickStart { world_running } => {
                let overworld = host.level(state::OVERWORLD).filter(|_| world_running);
                let now = overworld.and_then(|level| level.game_time(host));
                state::with(|state| {
                    state.now = now.map(|now| now as u64);
                    state.ran.clear();
                });
            }
            ServerTickPhase::ServerTickEnd { .. } => {
                world::tick_idle();
                net::tick(host);
            }
            _ => {}
        }
    }

    fn block_changed(&self, _: &dyn LevelHost, event: &mut BlockChangedEvent) {
        place::block_changed(event);
    }

    fn right_click_block(&self, host: HostSide, event: &mut RightClickBlockEvent<'_>) -> Flow {
        click::right_click(host, event)
    }

    fn chunk_sent(&self, _: &mut dyn ServerHost, event: &mut ChunkSentEvent) {
        let level = event.chunk.level();
        net::chunk_sent(event.player.uuid(), level.dimension_id(), event.chunk.pos());
    }

    fn chunk_unwatch(&self, host: &mut dyn ServerHost, event: &mut ChunkUnwatchEvent) {
        let level = event.chunk.level();
        let (player, chunk) = (event.player.uuid(), event.chunk.pos());
        net::chunk_unwatched(host, player, level.dimension_id(), chunk);
    }

    fn player_logged_out(&self, _: &mut dyn ServerHost, event: &mut PlayerLoggedOutEvent<'_>) {
        net::logged_out(event.player);
    }

    fn register_sprite_sources(
        &self,
        _: &RegistrationContext,
        event: &mut RegisterSpriteSourcesEvent<'_>,
    ) {
        look::register_sprites(event);
    }

    fn add_section_geometry(
        &self,
        _: &RegistrationContext,
        event: &mut AddSectionGeometryEvent<'_>,
    ) {
        event.renderers.register(Arc::new(look::Wires::new()));
    }

    fn register_render_pipelines(
        &self,
        _: &RegistrationContext,
        event: &mut RegisterRenderPipelinesEvent<'_>,
    ) {
        glow::register(event);
    }

    fn client_resources_reloaded(
        &self,
        context: &dyn ClientReloadHost,
        _: &mut ClientResourcesReloadedEvent,
    ) {
        glow::load(context.render_assets());
    }

    fn client_setup(&self, context: &mut dyn ClientSetupContext, _: &mut ClientSetupEvent) {
        glow::load(context.render_assets());
    }

    fn client_player_logging_out(
        &self,
        _: &mut dyn ClientHost,
        _: &mut ClientPlayerLoggingOutEvent,
    ) {
        look::close();
    }

    fn client_tick_post(&self, host: &mut dyn ClientHost, _: &mut ClientTickPostEvent) {
        look::tick(host);
    }

    fn prepare_render_buffers(
        &self,
        host: &dyn ClientHost,
        event: &mut PrepareRenderBuffersEvent<'_>,
    ) {
        glow::prepare(host, event);
    }

    fn render_level_stage(&self, _: &dyn ClientHost, event: &mut RenderLevelStageEvent<'_>) {
        glow::render(event);
    }

    fn build_creative_mode_tab_contents(
        &self,
        _: HostSide,
        event: &mut BuildCreativeModeTabContentsEvent<'_>,
    ) {
        place::creative_tab(event.tab, event.output);
    }

    fn register_commands(&self, _: &mut dyn ServerHost, event: &mut RegisterCommandsEvent<'_>) {
        debug::register(event);
    }
}
