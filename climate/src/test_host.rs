//! A server for tests: levels of single blocks, their chunks, biomes and saved data.

use std::collections::{BTreeMap, HashMap};
use std::ops::ControlFlow;
use std::sync::Arc;
use std::time::Duration;

use mod_api::__private::game::Fields;
use mod_api::__private::parts_installation::{backend_mut_ref, backend_ref, block_key};
use mod_api::__private::{ChunkSnapshotBackend, block_state_from_ordinal, game};
use mod_api::prelude::ItemsHost;
use mod_api::testing::{FakeCommands, FakeHost, FakeLevel, FakeRegistries};
use mod_api::{
    AttachmentAccess, AttachmentError, AttachmentHost, AttachmentStore, Attachments, Backend,
    BackendMut, BackendMutRef, BackendRef, BiomeKey, BiomeProperties, BlockEntityError,
    BlockEntityRef, BlockKey, BlockState, ChunkRef, ChunkSnapshot, ClipHit, Commands, Compound,
    DimensionKey, EntityRef, Hand, Heightmap, Holder, Host, Identifier, ItemKey, ItemStack,
    ItemStackView, LevelReadError, LevelRef, LevelWriteError, LivingRef, PlayerRef, Players,
    ServerHost, Text, TextFormError, WorldEpoch,
};

use crate::data;

pub const NETHER: &str = "minecraft:the_nether";
pub const MIN_Y: i32 = -64;
pub const HEIGHT: i32 = 384;

/// The blocks of the test world, by slot; see `data::test_cells` for what the climate thinks of
/// them.
pub const AIR: Block = Block(0, 0);
pub const STONE: Block = Block(1, 0);
pub const GLASS: Block = Block(2, 0);
pub const BURNER: Block = Block(3, 0);
pub const BURNER_LIT: Block = Block(3, 1);
pub const BARS: Block = Block(4, 0);
pub const FURNACE: Block = Block(5, 0);
pub const FURNACE_LIT: Block = Block(5, 1);
pub const LEAVES: Block = Block(6, 0);
pub const DOOR: Block = Block(7, 0);
pub const DOOR_OPEN: Block = Block(7, 1);
pub const WATER: Block = Block(8, 0);
pub const ICE: Block = Block(9, 0);
pub const SNOW: Block = Block(10, 0);

/// The slot of a block and the ordinal of its state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block(pub u32, pub u16);

impl Block {
    pub fn state(self) -> BlockState {
        block_state_from_ordinal(block_key(self.0), self.1)
    }
}

pub type Blocks = BTreeMap<[i32; 3], Block>;

pub struct TestLevel {
    pub level: LevelRef,
    /// By chunk; a chunk that is not here is not loaded.
    pub chunks: HashMap<[i32; 2], Arc<Blocks>>,
    pub biome: fn(i32, i32) -> &'static str,
}

/// The keys of these items, which are all that the test knows. Once in a test.
pub fn item_keys<const N: usize>(ids: [&str; N]) -> [ItemKey; N] {
    let ids = ids.map(|id| Identifier::parse(id).unwrap());
    let mut registries = FakeRegistries::default();
    registries.resolve_items(ids.clone()).unwrap();
    ids.map(|id| FakeHost::new().item_key(&id).unwrap())
}

/// Someone online. Their entity id is their place in the list.
#[derive(Clone)]
pub struct TestPlayer {
    pub level: LevelRef,
    pub eyes: [f64; 3],
    /// The main one first.
    pub hands: [Option<ItemStack>; 2],
    /// The lines they were sent.
    pub action_bar: Vec<Text>,
}

/// The saved data of all levels. A `Holder` names no level, so it means the one in place.
#[derive(Default)]
pub struct SavedData {
    level: usize,
    maps: HashMap<(usize, Holder), Attachments>,
    /// Refuses everything.
    pub broken: bool,
}

impl AttachmentHost for SavedData {
    fn validate_attachment(&self, _: &str, _: &str, _: bool) -> Result<(), AttachmentError> {
        Ok(())
    }

    fn attachments(
        &mut self,
        holder: Holder,
        _: AttachmentAccess,
    ) -> Result<&mut Attachments, AttachmentError> {
        if self.broken {
            return Err(AttachmentError::MissingHolder);
        }
        Ok(self.maps.entry((self.level, holder)).or_default())
    }
}

pub struct TestHost {
    pub levels: Vec<TestLevel>,
    /// The level in place.
    pub here: usize,
    pub now: i64,
    pub day_time: i64,
    pub commands: FakeCommands,
    pub players: Vec<TestPlayer>,
    /// The data of the block entities of the level in place.
    pub entities: HashMap<[i32; 3], Compound>,
    pub saved: SavedData,
    /// Every weather that was asked for: clear, weather, rain, thunder.
    pub weather: Vec<(i32, i32, bool, bool)>,
    pub refuses_weather: bool,
    pub thunders: bool,
    /// Chunks are there, but too far from players for the game to tick them.
    pub is_idle: bool,
    /// How many snapshots were taken.
    pub snapshots: std::cell::Cell<u32>,
    /// How many biomes were read.
    pub biomes: std::cell::Cell<u32>,
}

impl TestHost {
    /// The Overworld, in place, and the Nether.
    pub fn new() -> Self {
        data::use_test_cells(1.0);
        let level = |id| TestLevel {
            level: FakeLevel::new(id).level(),
            chunks: HashMap::new(),
            biome: |_, _| "minecraft:plains",
        };
        TestHost {
            levels: vec![level(crate::state::OVERWORLD), level(NETHER)],
            here: 0,
            now: 1000,
            day_time: 0,
            commands: FakeCommands::default(),
            players: Vec::new(),
            entities: HashMap::new(),
            saved: SavedData::default(),
            weather: Vec::new(),
            refuses_weather: false,
            thunders: false,
            is_idle: false,
            snapshots: std::cell::Cell::new(0),
            biomes: std::cell::Cell::new(0),
        }
    }

    /// A world with the climate running in this thread.
    pub fn running() -> Self {
        let mut host = Self::new();
        let level = host.level_ref();
        crate::state::open(&mut host, level);
        host
    }

    pub fn enter(&mut self, level: usize) {
        self.here = level;
        self.saved.level = level;
    }

    /// The hooks of one tick with the level in place, which has `time` for its work.
    pub fn work(&mut self, time: Duration) {
        crate::state::with(|climate| climate.turns.start(time));
        let level = self.level_ref();
        crate::heat::level_tick(self, level);
    }

    pub fn ticks(&mut self, n: u32) {
        for _ in 0..n {
            self.now += 1;
            self.work(Duration::from_secs(3600));
        }
    }

    pub fn level_ref(&self) -> LevelRef {
        self.levels[self.here].level
    }

    /// Loads a chunk of stone up to `ground` - 1 in the level in place.
    pub fn add_chunk(&mut self, chunk: [i32; 2], ground: i32) {
        let mut blocks = Blocks::new();
        for x in 0..16 {
            for z in 0..16 {
                for y in ground - 4..ground {
                    blocks.insert([chunk[0] * 16 + x, y, chunk[1] * 16 + z], STONE);
                }
            }
        }
        self.levels[self.here]
            .chunks
            .insert(chunk, Arc::new(blocks));
    }

    pub fn block(&self, p: [i32; 3]) -> Option<Block> {
        let chunk = self.levels[self.here].chunks.get(&[p[0] >> 4, p[2] >> 4])?;
        Some(chunk.get(&p).copied().unwrap_or(AIR))
    }

    /// Changes a block of the level in place without telling the mod. Returns the old one.
    pub fn put(&mut self, p: [i32; 3], block: Block) -> Block {
        let old = self.block(p).expect("the chunk is loaded");
        let chunk = self.levels[self.here]
            .chunks
            .get_mut(&[p[0] >> 4, p[2] >> 4]);
        Arc::make_mut(chunk.unwrap()).insert(p, block);
        old
    }

    /// The same, and the mod hears of it.
    pub fn set(&mut self, p: [i32; 3], block: Block) {
        let old = self.put(p, block);
        let dimension = self.level_ref().dimension_id();
        crate::heat::block_changed(dimension, p, old.state(), block.state());
        crate::cover::block_changed(dimension, p, || block == ICE);
    }

    /// Loads a chunk of the level in place, flat if there is none, and tells the mod.
    pub fn load(&mut self, chunk: [i32; 2]) {
        if !self.levels[self.here].chunks.contains_key(&chunk) {
            self.add_chunk(chunk, 64);
        }
        let dimension = self.level_ref().dimension_id();
        crate::ground::chunk_loaded(self, dimension, chunk);
    }

    /// Takes a chunk of the level in place out of the world. Returns its blocks.
    pub fn unload(&mut self, chunk: [i32; 2]) -> Arc<Blocks> {
        let blocks = self.levels[self.here].chunks.remove(&chunk);
        crate::ground::chunk_unloaded(self.level_ref().dimension_id(), chunk);
        blocks.expect("the chunk is loaded")
    }

    /// The height above the highest block that is in the way of the rain. `None` if the chunk is
    /// not loaded.
    fn top(&self, x: i32, z: i32) -> Option<i32> {
        let is_open =
            |y: &i32| [AIR, SNOW, BURNER, BURNER_LIT].contains(&self.block([x, *y, z]).unwrap());
        self.block([x, 0, z])?;
        let top = (MIN_Y..MIN_Y + HEIGHT).rev().find(|y| !is_open(y));
        Some(top.map_or(MIN_Y, |y| y + 1))
    }

    fn find(&self, level: LevelRef) -> Option<&TestLevel> {
        self.levels.iter().find(|l| l.level == level)
    }

    fn player(&self, entity: EntityRef) -> Option<&TestPlayer> {
        self.players.get(entity.id() as usize)
    }

    fn chunk(&self, chunk: ChunkRef) -> Option<&Arc<Blocks>> {
        self.find(chunk.level())?.chunks.get(&chunk.pos())
    }
}

struct Snapshot {
    pos: [i32; 2],
    blocks: Arc<Blocks>,
}

impl ChunkSnapshotBackend for Snapshot {
    fn pos(&self) -> [i32; 2] {
        self.pos
    }
    fn min_y(&self) -> i32 {
        MIN_Y
    }
    fn height(&self) -> i32 {
        HEIGHT
    }
    fn section_count(&self) -> usize {
        HEIGHT as usize / 16
    }
    fn has_light(&self) -> bool {
        false
    }
    fn heightmap(&self, kind: Heightmap, x: u8, z: u8) -> Option<i32> {
        assert_eq!(
            kind,
            Heightmap::WorldSurface,
            "the test world knows no other"
        );
        let filled = |y: &i32| self.block_state(x, *y, z) != Some(AIR.state());
        let top = (MIN_Y..MIN_Y + HEIGHT).rev().find(filled);
        Some(top.map_or(MIN_Y, |y| y + 1))
    }
    fn block_state(&self, x: u8, y: i32, z: u8) -> Option<BlockState> {
        let p = [
            self.pos[0] * 16 + i32::from(x),
            y,
            self.pos[1] * 16 + i32::from(z),
        ];
        (MIN_Y..MIN_Y + HEIGHT)
            .contains(&y)
            .then(|| self.blocks.get(&p).copied().unwrap_or(AIR).state())
    }
    fn light(&self, _: u8, _: i32, _: u8) -> Option<(u8, u8)> {
        None
    }
    fn biome(&self, _: u8, _: i32, _: u8) -> Option<u32> {
        None
    }
    fn biome_key(&self, _: u32) -> Option<&BiomeKey> {
        None
    }
    fn section_y(&self, section: usize) -> i32 {
        (MIN_Y >> 4) + section as i32
    }
    fn section_is_empty(&self, _: usize) -> bool {
        false
    }
    fn section_uniform_block(&self, _: usize) -> Option<BlockState> {
        None
    }
    fn section_uniform_light(&self, _: usize) -> Option<(u8, u8)> {
        None
    }
    fn section_uniform_biome(&self, _: usize) -> Option<u32> {
        None
    }
    fn section_block_state(&self, section: usize, x: u8, y: u8, z: u8) -> Option<BlockState> {
        self.block_state(x, self.section_y(section) * 16 + i32::from(y), z)
    }
    fn section_light(&self, _: usize, _: u8, _: u8, _: u8) -> Option<(u8, u8)> {
        None
    }
    fn section_biome_quart(&self, _: usize, _: u8, _: u8, _: u8) -> Option<u32> {
        None
    }
}

impl Host for TestHost {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(backend_ref(self))
    }
}

impl mod_api::prelude::EntitiesHost for TestHost {
    fn level(&self, dimension: &str) -> Option<LevelRef> {
        let mut levels = self.levels.iter().map(|l| l.level);
        levels.find(|level| level.dimension_id() == dimension)
    }
    fn entity(&self, _: u32) -> Option<EntityRef> {
        None
    }
}

impl mod_api::prelude::LivingHost for TestHost {
    fn living(&self, entity: EntityRef) -> Option<LivingRef> {
        self.player(entity).map(|_| LivingRef::new(entity))
    }
}

mod_api::impl_host_areas!(
    TestHost,
    except(block_entities, entities, living, mod_state)
);

impl mod_api::prelude::ModStateHost for TestHost {
    fn attachments(&mut self) -> &mut dyn AttachmentStore {
        &mut self.saved
    }
}

impl ServerHost for TestHost {
    fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
        Some(backend_mut_ref(self))
    }
}

impl mod_api::prelude::ServicesServerHost for TestHost {
    fn commands(&mut self) -> &mut dyn Commands {
        &mut self.commands
    }
    fn players(&self) -> &dyn Players {
        self
    }
}

impl Players for TestHost {
    fn server_players(&self) -> Vec<PlayerRef> {
        let ids = 0..self.players.len() as u32;
        ids.map(|id| {
            let entity = EntityRef::new(WorldEpoch::new(1), id);
            game::player_ref(entity, u128::from(id))
        })
        .collect()
    }
}

mod_api::impl_server_host_areas!(TestHost, except(services));

impl Backend for TestHost {}

impl mod_api::prelude::LevelTickingBackend for TestHost {
    fn level_entity_ticking(&self, _: LevelRef, _: [i32; 3]) -> Option<bool> {
        Some(!self.is_idle)
    }
    fn level_in_place(&self, level: LevelRef) -> bool {
        level == self.level_ref()
    }
}

impl mod_api::prelude::LevelTimeBackend for TestHost {
    fn level_game_time(&self, _: LevelRef) -> Option<i64> {
        Some(self.now)
    }
    fn level_day_time(&self, _: LevelRef) -> Option<i64> {
        Some(self.day_time)
    }
}

impl mod_api::prelude::LevelDimensionBackend for TestHost {
    fn dimension_key_id(&self, key: DimensionKey) -> Option<&str> {
        let level = self.levels.iter().find(|l| l.level.dimension() == key)?;
        Some(level.level.dimension_id())
    }
    fn level_sea_level(&self, _: LevelRef) -> Option<i32> {
        Some(63)
    }
}

impl mod_api::prelude::LevelWorldgenBackend for TestHost {
    fn level_biome_at(&self, level: LevelRef, [x, _, z]: [i32; 3]) -> Option<String> {
        let level = self.find(level)?;
        level.chunks.get(&[x >> 4, z >> 4])?;
        self.biomes.set(self.biomes.get() + 1);
        Some((level.biome)(x, z).to_owned())
    }
    fn level_biome_properties(&self, _: LevelRef, _: &str) -> Option<BiomeProperties> {
        Some(BiomeProperties {
            temperature: 0.8,
            downfall: 0.4,
            has_precipitation: true,
            frozen: false,
        })
    }
}

impl mod_api::prelude::LevelBlocksBackend for TestHost {
    fn level_block_state(&self, level: LevelRef, p: [i32; 3]) -> Option<BlockState> {
        let chunk = self.find(level)?.chunks.get(&[p[0] >> 4, p[2] >> 4])?;
        Some(chunk.get(&p).copied().unwrap_or(AIR).state())
    }
}

impl mod_api::prelude::LevelChunksBackend for TestHost {
    fn level_chunk_ref(&self, level: LevelRef, pos: [i32; 2]) -> Option<ChunkRef> {
        Some(game::chunk_ref(level, pos))
    }
    fn chunk_loaded(&self, chunk: ChunkRef) -> bool {
        self.chunk(chunk).is_some()
    }
    fn level_visit_surface_heights(
        &self,
        level: LevelRef,
        columns: &[(i32, i32)],
        heightmap: Heightmap,
        visit: &mut dyn FnMut((i32, i32), Option<i32>) -> ControlFlow<()>,
    ) -> Result<ControlFlow<()>, LevelReadError> {
        assert_eq!(heightmap, Heightmap::MotionBlocking);
        assert_eq!(level, self.level_ref());
        for &(x, z) in columns {
            if visit((x, z), self.top(x, z)).is_break() {
                return Ok(ControlFlow::Break(()));
            }
        }
        Ok(ControlFlow::Continue(()))
    }
    fn chunk_sections_with_block(&self, chunk: ChunkRef, block: BlockKey) -> Option<Vec<i32>> {
        let blocks = self.chunk(chunk)?.iter();
        let mut sections: Vec<i32> = blocks
            .filter(|(_, state)| state.state().block() == block)
            .map(|(p, _)| p[1] >> 4)
            .collect();
        sections.sort_unstable();
        sections.dedup();
        Some(sections)
    }
    fn chunk_snapshot(&self, chunk: ChunkRef) -> Option<ChunkSnapshot> {
        let blocks = Arc::clone(self.chunk(chunk)?);
        self.snapshots.set(self.snapshots.get() + 1);
        let pos = chunk.pos();
        Some(ChunkSnapshot::from_backend(Arc::new(Snapshot {
            pos,
            blocks,
        })))
    }
}

impl mod_api::prelude::EntityIdentityBackend for TestHost {
    fn entity_level(&self, entity: EntityRef) -> Option<LevelRef> {
        Some(self.player(entity)?.level)
    }
}

impl mod_api::prelude::EntitySightBackend for TestHost {
    fn entity_eye_position(&self, entity: EntityRef) -> Option<[f64; 3]> {
        Some(self.player(entity)?.eyes)
    }
    /// Nobody has a block in reach.
    fn entity_pick(&self, _: EntityRef, _: f64, _: bool) -> Option<ClipHit> {
        None
    }
}

impl mod_api::prelude::LivingBackend for TestHost {
    fn living_hand_item(
        &self,
        living: LivingRef,
        hand: Hand,
        read: &mut dyn for<'a> FnMut(ItemStackView<'a>),
    ) -> Option<()> {
        let [main, off] = &self.player(living.entity())?.hands;
        let stack = match hand {
            Hand::Main => main,
            Hand::Off => off,
        };
        read(ItemStackView::from_stack(stack.as_ref()?));
        Some(())
    }
}

impl mod_api::prelude::LivingClientBackend for TestHost {}

impl mod_api::prelude::BlockEntitiesHost for TestHost {
    fn block_entity(&self, level: LevelRef, p: [i32; 3]) -> Option<BlockEntityRef> {
        self.entities
            .get(&p)
            .map(|_| game::block_entity_ref(level, p, 0))
    }
    fn block_entity_identity(&self, level: LevelRef, p: [i32; 3]) -> Option<BlockEntityRef> {
        self.block_entity(level, p)
    }
}

impl mod_api::prelude::BlockEntitiesBackend for TestHost {
    fn block_entity_data(&self, entity: BlockEntityRef) -> Option<Compound> {
        self.entities.get(&entity.fields().position).cloned()
    }
}

impl mod_api::prelude::BlockEntitiesBackendMut for TestHost {
    fn block_entity_merge_data_quiet(
        &mut self,
        entity: BlockEntityRef,
        data: Compound,
    ) -> Result<bool, BlockEntityError> {
        let known = self.entities.entry(entity.fields().position);
        known.or_default().extend(data);
        Ok(true)
    }
    fn block_entity_replace_data_quiet(
        &mut self,
        entity: BlockEntityRef,
        data: Compound,
    ) -> Result<bool, BlockEntityError> {
        self.entities.insert(entity.fields().position, data);
        Ok(true)
    }
}

mod_api::impl_backend_areas!(
    TestHost,
    except(
        block_entities,
        entity_identity,
        entity_sight,
        level_blocks,
        level_chunks,
        level_dimension,
        level_ticking,
        level_time,
        level_weather,
        level_worldgen,
        living
    )
);

impl BackendMut for TestHost {}

impl mod_api::prelude::LevelWeatherBackendMut for TestHost {
    fn level_set_weather(
        &mut self,
        level: LevelRef,
        clear: i32,
        weather: i32,
        raining: bool,
        thundering: bool,
    ) -> bool {
        assert!(self.find(level).is_some());
        self.weather.push((clear, weather, raining, thundering));
        !self.refuses_weather
    }
}

impl mod_api::prelude::LevelWeatherBackend for TestHost {
    fn level_is_thundering(&self, _: LevelRef) -> Option<bool> {
        Some(self.thunders)
    }
}

impl mod_api::prelude::LevelBlockUpdatesBackendMut for TestHost {
    /// What the game does, without its rules for light and ground.
    fn level_settle_snow(
        &mut self,
        level: LevelRef,
        [x, _, z]: [i32; 3],
        is_snowy: bool,
    ) -> Result<bool, LevelWriteError> {
        assert_eq!(level, self.level_ref());
        let Some(y) = self.top(x, z) else {
            return Ok(false);
        };
        let (top, below) = ([x, y, z], [x, y - 1, z]);
        let (there, ground) = (self.block(top), self.block(below));
        if is_snowy {
            let may_lie = there == Some(AIR) && ground == Some(STONE);
            if may_lie {
                self.set(top, SNOW);
            }
            return Ok(may_lie);
        }
        if there == Some(SNOW) {
            self.set(top, AIR);
            return Ok(true);
        }
        let dimension = level.dimension_id();
        let melts = ground == Some(ICE) && crate::cover::may_melt(dimension, below);
        if melts {
            self.set(below, WATER);
            crate::cover::note_ice(dimension, below, false);
        }
        Ok(melts)
    }
}

impl mod_api::prelude::PlayerMessagesBackendMut for TestHost {
    fn player_action_bar(&mut self, player: PlayerRef, line: Text) -> Result<bool, TextFormError> {
        let player = self.players.get_mut(player.entity().id() as usize);
        Ok(player.map(|player| player.action_bar.push(line)).is_some())
    }
}

mod_api::impl_backend_mut_areas!(
    TestHost,
    except(
        block_entities,
        level_block_updates,
        level_weather,
        player_messages
    )
);
