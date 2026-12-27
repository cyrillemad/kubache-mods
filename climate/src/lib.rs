//! Kubache's climate (id `kubache_climate`), built into the game and always on. The rules are in
//! the `climate-rules` crate (`mods/climate/rules`); this crate binds them to the mod API.

pub mod api;
mod cells;
mod changes;
mod clock;
mod commands;
pub mod cover;
mod data;
mod fires;
mod ground;
pub mod growth;
mod heat;
pub mod heater;
pub mod links;
mod net;
mod probe;
mod saved;
pub mod seeds;
pub mod sensor;
pub mod skies;
mod state;
mod survey;
#[cfg(test)]
#[allow(dead_code)]
mod test_host;
mod thermometer;
mod turns;
mod weather;
pub mod withered;

use std::time::Duration;

use mod_api::{
    BiomeColorsEvent, BlockChangedEvent, BlockPos, BonemealEvent,
    BuildCreativeModeTabContentsEvent, ChunkLoadEvent, ChunkUnloadEvent, ClientHost,
    ClientPlayerLoggingOutEvent, ClientTickPostEvent, ComputeFogColorEvent, CropGrowPreEvent, Flow,
    Hooks, HostSide, ItemTooltipEvent, LevelHost, LevelLoadEvent, LevelRandomHost,
    LevelTickPostEvent, LevelUnloadEvent, ModelBakingCompletedEvent, PlayerLoggedInEvent,
    PlayerLoggedOutEvent, RegisterCommandsEvent, Registrar, RegistrationContext, ReloadContext,
    ServerAboutToStartEvent, ServerHost, ServerStoppedEvent, ServerStoppingEvent, ServerTickEvent,
    ServerTickPhase, StandaloneModelsEvent, TagsUpdateCause, TagsUpdatedEvent, TriState,
    WorldSaveStartEvent,
};

/// The mod.
#[derive(Default)]
pub struct Climate;

#[mod_api::sunrise_mod]
impl Hooks for Climate {
    fn register(&self, registrar: &mut dyn Registrar, _: &RegistrationContext) {
        state::WORLD.register(registrar);
        ground::CHUNK.register(registrar);
        heat::ROOMS.register(registrar);
        thermometer::register(registrar);
        withered::register(registrar);
        heater::register(registrar);
        sensor::register(registrar);
        net::register(registrar);
    }

    fn standalone_models(&self, _: &RegistrationContext, event: &mut StandaloneModelsEvent<'_>) {
        sensor::look::standalone_models(event);
    }

    fn model_baking_completed(&self, host: &mut dyn ClientHost, _: &mut ModelBakingCompletedEvent) {
        sensor::look::models_baked(host);
        skies::colours_lost();
    }

    fn server_about_to_start(&self, host: &mut dyn ServerHost, _: &mut ServerAboutToStartEvent) {
        data::load_settings(host.config_dir());
    }

    fn tags_updated(&self, cx: &dyn ReloadContext, event: &mut TagsUpdatedEvent) {
        if let TagsUpdateCause::ServerDataLoad { .. } = event.cause {
            data::load(cx);
            ground::data_changed();
            net::data_changed();
        }
    }

    /// Not `server_started`: the chunks around the spawn load before it.
    fn level_load(&self, host: &mut dyn ServerHost, event: &mut LevelLoadEvent<'_>) {
        if event.dimension == state::OVERWORLD
            && let Some(level) = host.level(event.dimension)
        {
            state::open(host, level);
        }
    }

    /// Too late to save: what changed since the last save is lost with a level that closes while the
    /// server goes on. No mod does that today.
    fn level_unload(&self, _: &mut dyn ServerHost, event: &mut LevelUnloadEvent<'_>) {
        state::with(|climate| climate.levels.remove(event.dimension));
    }

    fn world_save_start(&self, host: &mut dyn ServerHost, _: &mut WorldSaveStartEvent) {
        state::store_all(host);
    }

    /// The world is saved after this.
    fn server_stopping(&self, host: &mut dyn ServerHost, _: &mut ServerStoppingEvent) {
        state::store_all(host);
    }

    fn server_stopped(&self, _: &mut dyn ServerHost, _: &mut ServerStoppedEvent) {
        state::close();
        net::reset();
        data::reset();
    }

    fn chunk_load(&self, host: &mut dyn ServerHost, event: &mut ChunkLoadEvent<'_>) {
        ground::chunk_loaded(host, event.dimension, event.chunk);
    }

    fn chunk_unload(&self, _: &mut dyn ServerHost, event: &mut ChunkUnloadEvent<'_>) {
        ground::chunk_unloaded(event.dimension, event.chunk);
    }

    fn server_tick(&self, host: &mut dyn ServerHost, event: &mut ServerTickEvent<'_>) {
        match event.phase {
            ServerTickPhase::ServerTickStart { .. } => {
                let time = Duration::from_micros(data::settings().values.search_micros);
                state::with(|climate| climate.turns.start(time));
            }
            ServerTickPhase::ServerTickEnd { .. } => {
                weather::tick(host);
                state::tick(host);
                probe::thermometer(|| thermometer::tick(host));
                net::tick(host);
                // Last: what the subscribers are told is in place.
                api::tick(host);
                probe::tick();
            }
            _ => {}
        }
    }

    fn level_tick_post(&self, host: HostSide, event: &mut LevelTickPostEvent) {
        if let HostSide::Server(host) = host {
            heat::level_tick(host, event.level);
            heater::level_tick(host, event.level);
            sensor::level_tick(host, event.level);
        }
    }

    fn block_changed(&self, host: &dyn LevelHost, event: &mut BlockChangedEvent) {
        let BlockPos { x, y, z } = event.pos;
        let dimension = event.dimension.key().id();
        heat::block_changed(dimension, [x, y, z], event.old, event.new);
        heater::block_changed(dimension, [x, y, z], event.old, event.new);
        sensor::block_changed(dimension, [x, y, z], event.old, event.new);
        let is_ice = || host.state_block(event.new) == Some("minecraft:ice");
        cover::block_changed(dimension, [x, y, z], is_ice);
    }

    /// Refused, it costs nothing: whoever used it keeps the item.
    fn bonemeal(&self, host: HostSide, event: &mut BonemealEvent<'_>) -> Flow {
        let BlockPos { x, y, z } = event.pos;
        if let HostSide::Server(host) = host
            && let Some(block) = growth::id_of(host, event.state)
            && growth::stops_bone_meal(event.dimension.key().id(), [x, y, z], &block)
        {
            return Flow::Cancel;
        }
        Flow::Continue
    }

    fn crop_grow_pre(&self, host: &mut dyn LevelRandomHost, event: &mut CropGrowPreEvent<'_>) {
        // Another mod has decided.
        if *event.result != TriState::Default {
            return;
        }
        let BlockPos { x, y, z } = event.pos;
        let dimension = event.dimension.key().id();
        let Some(roll) = host.with_random(|random| random.next_float()) else {
            return;
        };
        if let Some(block) = host.state_block(event.state)
            && growth::misses_its_chance(dimension, [x, y, z], block, roll)
        {
            *event.result = TriState::False;
        }
    }

    fn build_creative_mode_tab_contents(
        &self,
        _: HostSide,
        event: &mut BuildCreativeModeTabContentsEvent<'_>,
    ) {
        thermometer::creative_tab(event.tab, event.output);
        heater::creative_tab(event.tab, event.output);
        sensor::creative_tab(event.tab, event.output);
    }

    fn player_logged_in(&self, host: &mut dyn ServerHost, event: &mut PlayerLoggedInEvent<'_>) {
        net::logged_in(host, event.player);
    }

    fn player_logged_out(&self, _: &mut dyn ServerHost, event: &mut PlayerLoggedOutEvent<'_>) {
        net::logged_out(event.player);
    }

    fn client_player_logging_out(
        &self,
        _: &mut dyn ClientHost,
        _: &mut ClientPlayerLoggingOutEvent,
    ) {
        seeds::forget();
        skies::forget();
    }

    fn client_tick_post(&self, host: &mut dyn ClientHost, _: &mut ClientTickPostEvent) {
        skies::tick(host);
    }

    fn biome_colors(&self, host: &dyn ClientHost, event: &mut BiomeColorsEvent<'_>) {
        skies::biome_colors(host, event);
    }

    fn compute_fog_color(&self, host: &dyn ClientHost, event: &mut ComputeFogColorEvent<'_>) {
        skies::fog(host, event);
    }

    fn item_tooltip(&self, host: &dyn ClientHost, event: &mut ItemTooltipEvent<'_>) {
        seeds::item_tooltip(host, event);
    }

    fn register_commands(&self, _: &mut dyn ServerHost, event: &mut RegisterCommandsEvent<'_>) {
        commands::register(event);
    }
}
