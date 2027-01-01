//! Kubache's circuits (id `kubache_circuits`), built into the game and always on: wires on any
//! side of a block and the signals in them. What they do is in the `circuit-rules` crate
//! (`mods/circuits/rules`); this crate binds it to the mod API. After Project: Red by MrTJP,
//! see LICENSES/ProjectRed-MIT.txt.

mod debug;
pub mod parts;
mod place;
mod saved;
mod state;
mod world;

use mod_api::{
    BlockChangedEvent, BuildCreativeModeTabContentsEvent, ChunkLoadEvent, Hooks, HostSide,
    LevelHost, LevelLoadEvent, LevelTickPostEvent, RegisterCommandsEvent, Registrar,
    RegistrationContext, ServerAboutToStartEvent, ServerHost, ServerStoppedEvent,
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
            ServerTickPhase::ServerTickEnd { .. } => world::tick_idle(&mut world::Server(host)),
            _ => {}
        }
    }

    fn block_changed(&self, _: &dyn LevelHost, event: &mut BlockChangedEvent) {
        place::block_changed(event);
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
