//! The tables in force: the data files of the world's datapacks, the settings file and the table
//! of block states made from them.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Read as _;
use std::path::Path;
use std::sync::{Arc, LazyLock, PoisonError, RwLock};

use climate_rules::ambient::Constants;
use climate_rules::search::{Cell, Kind, OPENING_LOSS};
use climate_rules::snow::SnowRules;
use climate_rules::tables::{
    self, Biomes, CropRow, DEFAULT_LOSS, DEFAULT_SETTINGS, EventFile, FuelRow, HeatRule, LossRule,
    Realms, Settings, World,
};
use mod_api::__private::parts_installation::block_key_slot;
use mod_api::{
    BiomeKeyError, BlockKey, BlockState, FluidKey, Identifier, PackType, ReloadContext, TagMembers,
};

use crate::growth::CropTable;

const BIOMES: &str = include_str!("../data/kubache_climate/climate/biomes.json");
const HEAT_SOURCES: &str = include_str!("../data/kubache_climate/climate/heat_sources.json");
const MATERIALS: &str = include_str!("../data/kubache_climate/climate/materials.json");
const CROPS: &str = include_str!("../data/kubache_climate/climate/crops.json");
const FUELS: &str = include_str!("../data/kubache_climate/climate/heater_fuels.json");
const WORLD: &str = include_str!("../data/kubache_climate/climate/world.json");
const SNOW: &str = include_str!("../data/kubache_climate/climate/snow.json");
const COLD_WINTER: &str = include_str!("../data/kubache_climate/climate_event/cold_winter.json");

/// The tables of plants, one a mod.
const CROPS_FILE: &str = "crops";
const OWN_CROPS: &str = "kubache_climate:crops";
const FUELS_FILE: &str = "heater_fuels";
const OWN_FUELS: &str = "kubache_climate:heater_fuels";

const SETTINGS_FILE: &str = "kubache_climate.toml";

const DOORS: [&str; 2] = ["minecraft:doors", "minecraft:trapdoors"];
const LEAVES: &str = "minecraft:leaves";
const SEALING: &str = "kubache_climate:sealing";
const GROUND: &str = "kubache_climate:ground";
/// What the engine's MOTION_BLOCKING_NO_LEAVES heightmap counts. Most Create blocks are not in it.
const IN_HEIGHTMAP: &str = "minecraft:blocks_motion_in_heightmap_no_leaves";

/// Everything the climate reads from data, as of the last load of the datapacks.
pub struct Tables {
    pub biomes: Biomes,
    pub constants: Constants,
    pub realms: Realms,
    /// By id.
    pub events: BTreeMap<String, EventFile>,
    pub cells: Arc<CellTable>,
    pub(crate) crops: CropTable,
    /// The heat of a mB of these fluids to that of diesel.
    pub(crate) fuels: HashMap<FluidKey, f64>,
    pub snow: SnowRules,
}

impl Tables {
    fn new(files: Files, cells: CellTable, fuels: HashMap<FluidKey, f64>) -> Self {
        Tables {
            crops: CropTable::new(own_first(files.crops, OWN_CROPS)),
            fuels,
            biomes: files.biomes,
            snow: files.snow,
            constants: files.world.constants,
            realms: files.world.realms,
            events: files.events,
            cells: Arc::new(cells),
        }
    }
}

/// The rows of all mods. A mod or a datapack has the last word over this mod.
fn own_first<T>(rows: BTreeMap<String, Vec<T>>, own: &str) -> impl Iterator<Item = T> {
    let (own, others): (Vec<_>, Vec<_>) = rows.into_iter().partition(|(id, _)| id == own);
    own.into_iter().chain(others).flat_map(|(_, rows)| rows)
}

/// The heat of every fluid that the rows name; `members` has those of a row. The last row counts.
/// That the game has none of them is no mistake: the mod with that fuel may not be there.
fn fuel_table(
    rows: impl Iterator<Item = FuelRow>,
    members: impl Fn(&str) -> Vec<FluidKey>,
) -> HashMap<FluidKey, f64> {
    let heats = rows.map(|row| (members(&row.fluid), row.heat));
    let heats = heats.flat_map(|(fluids, heat)| fluids.into_iter().map(move |f| (f, heat)));
    heats.collect()
}

/// The fluid with this id, or those of the tag after a `#`.
fn fluids_of(cx: &dyn ReloadContext, name: &str) -> Vec<FluidKey> {
    let Some(tag) = name.strip_prefix('#') else {
        return cx.fluid_key(name).into_iter().collect();
    };
    let tag = Identifier::parse(tag).ok();
    match tag.and_then(|tag| cx.tags().key(&tag)) {
        Some(tag) => match cx.tags().fluids(tag.typed()) {
            TagMembers::Members(fluids) => fluids.into_iter().collect(),
            _ => Vec::new(),
        },
        None => Vec::new(),
    }
}

/// The data files as they were last read without an error.
static FILES: LazyLock<RwLock<Files>> = LazyLock::new(|| RwLock::new(Files::bundled()));

static TABLES: LazyLock<RwLock<Arc<Tables>>> = LazyLock::new(|| RwLock::new(bundled_tables()));

static SETTINGS: LazyLock<RwLock<ServerSettings>> = LazyLock::new(Default::default);

/// The settings of a running server.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ServerSettings {
    pub values: Settings,
    /// Whether the settings file was read; if not, `values` are the defaults and say nothing of
    /// what the owner of the server wants.
    pub accepted: bool,
}

/// The tables in force. The cell table is empty until the first world loads its data.
pub fn tables() -> Arc<Tables> {
    #[cfg(test)]
    if let Some(tables) = TEST_TABLES.with_borrow(Clone::clone) {
        return tables;
    }
    get(&TABLES)
}

/// The settings of the running server.
pub fn settings() -> ServerSettings {
    #[cfg(test)]
    if TEST_TABLES.with_borrow(Option::is_some) {
        let mut small = ServerSettings::default();
        small.values.room_cap = TEST_CAP;
        TEST_CROPS.with(|crops| {
            (small.values.crop_growth, small.values.crops_die) = crops.get();
        });
        TEST_COVER.with(|cover| {
            (small.values.snow_cover, small.values.water_freezes) = cover.get();
        });
        return small;
    }
    get(&SETTINGS)
}

fn get<T: Clone>(lock: &RwLock<T>) -> T {
    lock.read().unwrap_or_else(PoisonError::into_inner).clone()
}

fn set<T>(lock: &RwLock<T>, value: T) {
    *lock.write().unwrap_or_else(PoisonError::into_inner) = value;
}

fn bundled_tables() -> Arc<Tables> {
    Arc::new(Tables::new(
        Files::bundled(),
        CellTable::default(),
        HashMap::new(),
    ))
}

/// The next world must not start with what is left of this one's datapacks.
pub(crate) fn reset() {
    set(&FILES, Files::bundled());
    set(&TABLES, bundled_tables());
}

#[cfg(test)]
thread_local! {
    static TEST_TABLES: std::cell::RefCell<Option<Arc<Tables>>> = const { std::cell::RefCell::new(None) };
    /// `crop_growth` and `crops_die`.
    pub(crate) static TEST_CROPS: std::cell::Cell<(bool, bool)> =
        const { std::cell::Cell::new((true, true)) };
    /// `snow_cover` and `water_freezes`.
    pub(crate) static TEST_COVER: std::cell::Cell<(bool, bool)> =
        const { std::cell::Cell::new((true, true)) };
}

/// The largest room of the tests with `test_host`.
#[cfg(test)]
pub(crate) const TEST_CAP: u32 = 1000;

/// Puts the blocks of `test_host` in force for the tests of this thread, with this loss of glass.
#[cfg(test)]
pub(crate) fn use_test_cells(glass: f32) {
    use_test_tables(CellTable::for_tests(glass, true));
}

#[cfg(test)]
pub(crate) fn use_test_tables(cells: CellTable) {
    let tables = Tables::new(Files::bundled(), cells, HashMap::new());
    TEST_TABLES.set(Some(Arc::new(tables)));
}

/// Reads the settings file in `config`.
pub(crate) fn load_settings(config: &Path) {
    let (settings, problem) = read_settings(config);
    if let Some(e) = problem {
        log::warn!(
            "Kubache Climate: config/{SETTINGS_FILE}: {e}; the defaults are used, \
             the year of an existing world keeps its length"
        );
    }
    set(&SETTINGS, settings);
}

/// The settings and what is wrong with the file. Writes one with the defaults if there is none.
fn read_settings(config: &Path) -> (ServerSettings, Option<String>) {
    let path = config.join(SETTINGS_FILE);
    let read = match std::fs::read_to_string(&path) {
        Ok(text) => tables::settings(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => std::fs::create_dir_all(config)
            .and_then(|()| std::fs::write(&path, DEFAULT_SETTINGS))
            .map(|()| Settings::default())
            .map_err(|e| format!("cannot be written: {e}")),
        Err(e) => Err(format!("cannot be read: {e}")),
    };
    let accepted = read.is_ok();
    let problem = read.as_ref().err().cloned();
    let values = read.unwrap_or_default();
    (ServerSettings { values, accepted }, problem)
}

/// The id of a data file and its text, or why it cannot be read.
type File = (String, Result<Vec<u8>, String>);

#[derive(Clone, Debug, PartialEq)]
struct Files {
    biomes: Biomes,
    heat_sources: Vec<HeatRule>,
    materials: Vec<LossRule>,
    world: World,
    events: BTreeMap<String, EventFile>,
    /// By the id of the file.
    crops: BTreeMap<String, Vec<CropRow>>,
    fuels: BTreeMap<String, Vec<FuelRow>>,
    snow: SnowRules,
}

impl Files {
    /// The mod's own files, compiled in.
    fn bundled() -> Self {
        const TESTED: &str = "the tests read the bundled files";
        let cold_winter = tables::event(COLD_WINTER).expect(TESTED);
        Files {
            biomes: tables::biomes(BIOMES).expect(TESTED),
            heat_sources: tables::heat_sources(HEAT_SOURCES).expect(TESTED),
            materials: tables::materials(MATERIALS).expect(TESTED),
            world: tables::world(WORLD).expect(TESTED),
            events: BTreeMap::from([("kubache_climate:cold_winter".to_owned(), cold_winter)]),
            crops: BTreeMap::from([(OWN_CROPS.to_owned(), tables::crops(CROPS).0)]),
            fuels: BTreeMap::from([(OWN_FUELS.to_owned(), tables::heater_fuels(FUELS).0)]),
            snow: tables::snow(SNOW).expect(TESTED),
        }
    }

    /// Takes the tables that read well, by id. Returns what is wrong with the others.
    fn read_tables(&mut self, files: &[File]) -> Vec<String> {
        fn read<T>(
            files: &[File],
            id: &str,
            parse: fn(&str) -> Result<T, String>,
            table: &mut T,
        ) -> Option<String> {
            let file = files.iter().find(|(file, _)| file == id);
            let read = match file {
                Some((_, bytes)) => parse_file(bytes, parse),
                None => Err("there is no such file".to_owned()),
            };
            match read {
                Ok(new) => {
                    *table = new;
                    None
                }
                Err(e) => Some(format!("{id}: {e}")),
            }
        }
        [
            read(
                files,
                "kubache_climate:biomes",
                tables::biomes,
                &mut self.biomes,
            ),
            read(
                files,
                "kubache_climate:heat_sources",
                tables::heat_sources,
                &mut self.heat_sources,
            ),
            read(
                files,
                "kubache_climate:materials",
                tables::materials,
                &mut self.materials,
            ),
            read(
                files,
                "kubache_climate:world",
                tables::world,
                &mut self.world,
            ),
            read(files, "kubache_climate:snow", tables::snow, &mut self.snow),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// Takes the events of all mods. One that does not read keeps its previous numbers, if any.
    fn read_events(&mut self, files: &[File]) -> Vec<String> {
        let mut previous = std::mem::take(&mut self.events);
        let mut problems = Vec::new();
        for (id, bytes) in files {
            let event = parse_file(bytes, tables::event).or_else(|e| {
                problems.push(format!("{id}: {e}"));
                previous.remove(id).ok_or(())
            });
            if let Ok(event) = event {
                self.events.insert(id.clone(), event);
            }
        }
        problems
    }
}

impl Files {
    fn read_crops(&mut self, files: &[File]) -> Vec<String> {
        read_rows(files, CROPS_FILE, tables::crops, &mut self.crops)
    }

    fn read_fuels(&mut self, files: &[File]) -> Vec<String> {
        read_rows(files, FUELS_FILE, tables::heater_fuels, &mut self.fuels)
    }
}

/// Takes the rows of the files with this name of all mods. A row that does not read is left out; a
/// file of which nothing reads keeps its previous rows, if any.
fn read_rows<T>(
    files: &[File],
    name: &str,
    parse: fn(&str) -> (Vec<T>, Vec<String>),
    table: &mut BTreeMap<String, Vec<T>>,
) -> Vec<String> {
    let mut previous = std::mem::take(table);
    let mut problems = Vec::new();
    let is_it = |id: &str| id.split_once(':').is_some_and(|(_, file)| file == name);
    for (id, bytes) in files.iter().filter(|(id, _)| is_it(id)) {
        let text = bytes.as_ref().map_err(String::clone);
        let text = text.and_then(|bytes| std::str::from_utf8(bytes).map_err(|e| e.to_string()));
        let (mut rows, errors) = match text {
            Ok(text) => parse(text),
            Err(e) => (Vec::new(), vec![e]),
        };
        if rows.is_empty() && !errors.is_empty() {
            rows = previous.remove(id).unwrap_or_default();
        }
        problems.extend(errors.into_iter().map(|e| format!("{id}: {e}")));
        table.insert(id.clone(), rows);
    }
    problems
}

fn parse_file<T>(
    bytes: &Result<Vec<u8>, String>,
    parse: fn(&str) -> Result<T, String>,
) -> Result<T, String> {
    parse(std::str::from_utf8(bytes.as_ref()?).map_err(|e| e.to_string())?)
}

/// The JSON files of one folder of all datapacks, by id.
fn read_folder(cx: &dyn ReloadContext, folder: &str) -> Vec<File> {
    let read = |file: &Identifier| {
        let mut bytes = Vec::new();
        cx.open_resource(PackType::ServerData, file)
            .map_err(|e| e.to_string())?
            .ok_or("there is no such file")?
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        Ok(bytes)
    };
    cx.list_resources(PackType::ServerData, folder, ".json")
        .iter()
        .filter_map(|file| {
            let name = file.path().strip_prefix(folder)?.strip_prefix('/')?;
            let id = format!("{}:{}", file.namespace(), name.strip_suffix(".json")?);
            Some((id, read(file)))
        })
        .collect()
}

/// Reads the datapacks and puts them in force. A reload listener would be too late: `/reload` runs
/// those after `tags_updated`, and the cells need the tags and the files together.
pub(crate) fn load(cx: &dyn ReloadContext) {
    let mut files = get(&FILES);
    let tables = read_folder(cx, "climate");
    for problem in files.read_tables(&tables) {
        log::warn!("Kubache Climate: climate {problem}; the previous data stays in force");
    }
    for problem in files.read_crops(&tables) {
        log::warn!("Kubache Climate: climate {problem}; these plants are left out");
    }
    for problem in files.read_fuels(&tables) {
        log::warn!("Kubache Climate: climate {problem}; these fuels are left out");
    }
    for problem in files.read_events(&read_folder(cx, "climate_event")) {
        log::warn!("Kubache Climate: climate_event {problem}; the previous data stays in force");
    }
    set(&FILES, files.clone());
    let mut unknown = Vec::new();
    let Some(cells) = CellTable::build(cx, &files, &mut unknown) else {
        log::error!("Kubache Climate: the game has no block tags yet, the previous data stays");
        return;
    };
    let biomes = files.biomes.named();
    unknown.extend(
        biomes
            .filter(|id| cx.biome(id).is_err_and(|e| names_no_biome(&e)))
            .map(str::to_owned),
    );
    if !unknown.is_empty() {
        unknown.sort();
        log::warn!(
            "Kubache Climate: not in this game, skipped: {}",
            unknown.join(", ")
        );
    }
    let count = |of: fn(&Entry) -> bool| cells.states.iter().filter(|entry| of(entry)).count();
    let rows = own_first(files.fuels.clone(), OWN_FUELS);
    let fuels = fuel_table(rows, |name| fluids_of(cx, name));
    log::info!(
        "Kubache Climate: {} block states ({} walls, {} doors, {} with heat, {} ground), \
         {} biome rows, {} events, {} plants, {} fluids for heaters",
        cells.states.len(),
        count(|entry| entry.cell.kind == Kind::Wall),
        count(|entry| entry.cell.kind == Kind::Door),
        count(|entry| entry.cell.heat > 0.0),
        count(|entry| entry.ground),
        files.biomes.named().count(),
        files.events.len(),
        files
            .crops
            .values()
            .flatten()
            .map(|row| row.plants.len())
            .sum::<usize>(),
        fuels.len(),
    );
    set(&TABLES, Arc::new(Tables::new(files, cells, fuels)));
}

/// Whether the id itself is wrong, not the moment it was looked up.
fn names_no_biome(error: &BiomeKeyError) -> bool {
    matches!(
        error,
        BiomeKeyError::UnknownBiome | BiomeKeyError::InvalidIdentifier
    )
}

/// What the climate knows of every block state, by position in an array.
#[derive(Debug, Default, PartialEq)]
pub struct CellTable {
    /// Where the states of a block start, by the block's slot.
    starts: Vec<u32>,
    states: Vec<Entry>,
    /// The blocks that give heat in one of their states.
    sources: Vec<BlockKey>,
    /// Stands for the ids of `sources`, the same after a restart.
    sources_id: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Entry {
    cell: Cell,
    ground: bool,
    covers_sky: bool,
    /// Whether the block gives heat in one of its states.
    source: bool,
}

const NO_BLOCK: u32 = u32::MAX;

impl CellTable {
    /// Whether no data was loaded yet, so nothing is known of any state.
    pub fn is_empty(&self) -> bool {
        self.states.is_empty()
    }

    /// The cell of `state`, never `Sky` or `Unloaded`: those depend on the place.
    pub fn cell(&self, state: BlockState) -> Cell {
        self.entry(state).map_or(OPEN, |entry| entry.cell)
    }

    /// Whether `state` is natural terrain.
    pub fn is_ground(&self, state: BlockState) -> bool {
        self.entry(state).is_some_and(|entry| entry.ground)
    }

    /// Whether there is no open sky below `state`: walls, doors and what the engine's heightmap
    /// tag holds cover it, leaves and open fires do not. The engine's own heightmap differs.
    pub fn covers_sky(&self, state: BlockState) -> bool {
        self.entry(state).is_some_and(|entry| entry.covers_sky)
    }

    /// Whether the block of `state` gives heat, though perhaps not in this state.
    pub fn is_source(&self, state: BlockState) -> bool {
        self.entry(state).is_some_and(|entry| entry.source)
    }

    /// The blocks that `is_source` holds for.
    pub fn sources(&self) -> &[BlockKey] {
        &self.sources
    }

    /// Differs when `is_source` holds for other blocks. For the save.
    pub fn sources_id(&self) -> i32 {
        self.sources_id
    }

    /// Whether the two states are the same to the rooms.
    pub fn alike(&self, a: BlockState, b: BlockState) -> bool {
        self.cell(a) == self.cell(b) && self.covers_sky(a) == self.covers_sky(b)
    }

    fn entry(&self, state: BlockState) -> Option<&Entry> {
        let start = *self.starts.get(block_key_slot(state.block()) as usize)?;
        self.states
            .get(start as usize + usize::from(state.ordinal()))
    }

    /// Adds a block with its states in the order of their ordinals.
    fn add(&mut self, block: BlockKey, states: impl IntoIterator<Item = Entry>) {
        let slot = block_key_slot(block) as usize;
        if self.starts.len() <= slot {
            self.starts.resize(slot + 1, NO_BLOCK);
        }
        let start = self.states.len();
        self.starts[slot] = start as u32;
        self.states.extend(states);
        if self.states[start..].iter().any(|entry| entry.source) {
            self.sources.push(block);
        }
    }

    /// The blocks of `test_host`. Furnaces may give no heat.
    #[cfg(test)]
    pub(crate) fn for_tests(glass: f32, furnaces: bool) -> Self {
        use mod_api::__private::parts_installation::block_key;
        let entry = |kind, loss, heat, ground, covers_sky| Entry {
            cell: Cell { kind, loss, heat },
            ground,
            covers_sky,
            source: false,
        };
        let open = |heat, covers_sky| entry(Kind::Open, 0.0, heat, false, covers_sky);
        let blocks = [
            vec![open(0.0, false)],
            vec![entry(Kind::Wall, 0.6, 0.0, true, true)],
            vec![entry(Kind::Wall, glass, 0.0, false, true)],
            vec![open(0.0, false), open(8000.0, false)],
            vec![open(0.0, true)],
            [0.0, if furnaces { 1500.0 } else { 0.0 }]
                .map(|heat| entry(Kind::Wall, 0.6, heat, false, true))
                .into(),
            vec![open(0.0, false)],
            [0.3, OPENING_LOSS]
                .map(|loss| entry(Kind::Door, loss, 0.0, false, true))
                .into(),
            vec![open(0.0, false)],
            vec![entry(Kind::Wall, 0.6, 0.0, false, true)],
            vec![open(0.0, false)],
        ];
        let mut table = CellTable::default();
        for (slot, mut states) in (0..).zip(blocks) {
            let source = states.iter().any(|entry| entry.cell.heat > 0.0);
            states.iter_mut().for_each(|entry| entry.source = source);
            table.add(block_key(slot), states);
        }
        table.sources_id = if furnaces { 2 } else { 1 };
        table
    }

    /// `None` without tags. Ids and tags that the game does not have go to `unknown`.
    fn build(cx: &dyn ReloadContext, files: &Files, unknown: &mut Vec<String>) -> Option<Self> {
        let mut tags = HashMap::new();
        let named = files.materials.iter().map(|rule| rule.tag.as_str());
        let fixed = [DOORS[0], DOORS[1], LEAVES, SEALING, GROUND, IN_HEIGHTMAP];
        for tag in named.chain(fixed) {
            if tags.contains_key(tag) {
                continue;
            }
            let id = Identifier::parse(tag).ok();
            let members = match id.and_then(|id| cx.tags().key(&id)) {
                Some(key) => cx.tags().blocks(key.typed()),
                None => TagMembers::Missing,
            };
            let members: HashSet<BlockKey> = match members {
                TagMembers::Members(blocks) => blocks.into_iter().collect(),
                TagMembers::Missing => {
                    unknown.push(format!("#{tag}"));
                    HashSet::new()
                }
                _ => return None,
            };
            tags.insert(tag, members);
        }

        let states = cx.block_states();
        let heat = heat_by_state(cx, &files.heat_sources, unknown);
        let mut table = CellTable::default();
        for block in cx.block_keys() {
            let Some(range) = states.states_of(block) else {
                continue;
            };
            let has = |tag: &str| tags.get(tag).is_some_and(|blocks| blocks.contains(&block));
            let of_block = BlockFacts::of(&files.materials, has);
            let (ground, in_heightmap) = (has(GROUND), has(IN_HEIGHTMAP));
            let cell = |state: BlockState| {
                let facts = Facts {
                    full: states.collision_is_full_block(state) == Some(true),
                    fluid: state
                        .fluid_state(&states)
                        .is_some_and(|fluid| !fluid.is_empty()),
                    open: state.property(&states, "open") == Ok(Some("true")),
                    heat: heat.get(&state).copied().unwrap_or(0.0),
                };
                classify(&of_block, &facts)
            };
            let cells: Vec<Cell> = range.iter().map(cell).collect();
            let heated = range.iter().any(|state| heat.contains_key(&state));
            let covers = sky_cover(&of_block, in_heightmap, heated, &cells);
            let entry = |(cell, covers_sky)| Entry {
                cell,
                ground,
                covers_sky,
                source: heated,
            };
            table.add(block, cells.into_iter().zip(covers).map(entry));
        }
        let ids = files.heat_sources.iter().map(|rule| rule.block.as_str());
        let is_source = |id: &&str| {
            cx.block_key(id)
                .is_some_and(|block| table.sources.contains(&block))
        };
        table.sources_id = id_of(ids.filter(is_source).collect());
        Some(table)
    }
}

/// A number for a set of names that stays the same between versions of Rust (FNV-1a).
fn id_of(names: BTreeSet<&str>) -> i32 {
    let bytes = names.into_iter().flat_map(|name| name.bytes().chain([0]));
    bytes.fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    }) as i32
}

/// The heat of every state that a rule fits; the first rule counts.
fn heat_by_state(
    cx: &dyn ReloadContext,
    rules: &[HeatRule],
    unknown: &mut Vec<String>,
) -> HashMap<BlockState, f32> {
    let states = cx.block_states();
    let mut heat = HashMap::new();
    for rule in rules {
        let range = cx
            .block_key(&rule.block)
            .and_then(|block| states.states_of(block));
        let fits = |state: &BlockState| {
            let has = |(name, value): &(String, String)| {
                state.property(&states, name) == Ok(Some(value.as_str()))
            };
            rule.state.iter().all(has)
        };
        let mut found = false;
        for state in range.iter().flat_map(|range| range.iter()).filter(fits) {
            found = true;
            heat.entry(state).or_insert(rule.heat);
        }
        if !found {
            let state: Vec<_> = rule.state.iter().map(|(k, v)| format!("{k}={v}")).collect();
            unknown.push(format!("{}[{}]", rule.block, state.join(",")));
        }
    }
    heat
}

const OPEN: Cell = Cell {
    kind: Kind::Open,
    loss: 0.0,
    heat: 0.0,
};

/// What matters of a block, the same for all its states.
struct BlockFacts {
    door: bool,
    leaves: bool,
    sealing: bool,
    /// Of its material.
    loss: f32,
}

impl BlockFacts {
    fn of(materials: &[LossRule], has_tag: impl Fn(&str) -> bool) -> Self {
        BlockFacts {
            door: DOORS.iter().any(|tag| has_tag(tag)),
            leaves: has_tag(LEAVES),
            sealing: has_tag(SEALING),
            loss: tables::material_loss(materials, has_tag),
        }
    }
}

/// What matters of one state.
#[derive(Clone, Copy)]
struct Facts {
    /// Its collision is the whole block.
    full: bool,
    /// It is a fluid or holds one.
    fluid: bool,
    /// It has `open=true`.
    open: bool,
    heat: f32,
}

fn classify(block: &BlockFacts, state: &Facts) -> Cell {
    let (kind, loss) = if block.door {
        let loss = if state.open { OPENING_LOSS } else { block.loss };
        (Kind::Door, loss)
    } else if block.leaves {
        (Kind::Open, 0.0)
    } else if state.full || block.sealing {
        (Kind::Wall, block.loss)
    } else if state.fluid {
        (Kind::Wall, DEFAULT_LOSS)
    } else {
        (Kind::Open, 0.0)
    };
    Cell {
        kind,
        loss,
        heat: state.heat,
    }
}

/// Which of the states of a block, with these cells, cover the sky below them. `heated`: one of
/// them has a heat entry.
fn sky_cover(block: &BlockFacts, in_heightmap: bool, heated: bool, cells: &[Cell]) -> Vec<bool> {
    // Covered by itself, a campfire in a field would be a room of one cell.
    let fire = heated && cells.iter().any(|cell| cell.kind == Kind::Open);
    let covers = |cell: &Cell| {
        !block.leaves && !fire && (in_heightmap || matches!(cell.kind, Kind::Wall | Kind::Door))
    };
    cells.iter().map(covers).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::__private::{block_state_from_ordinal, parts_installation::block_key};

    fn state(block: u32, ordinal: u16) -> BlockState {
        block_state_from_ordinal(block_key(block), ordinal)
    }

    fn cell(kind: Kind, loss: f32) -> Cell {
        Cell {
            kind,
            loss,
            heat: 0.0,
        }
    }

    const FULL: Facts = Facts {
        full: true,
        fluid: false,
        open: false,
        heat: 0.0,
    };
    const PASSABLE: Facts = Facts {
        full: false,
        ..FULL
    };

    /// The cell of a state of a block with `tags`, by the materials of the mod.
    fn of(tags: &[&str], facts: Facts) -> Cell {
        let files = Files::bundled();
        classify(
            &BlockFacts::of(&files.materials, |tag| tags.contains(&tag)),
            &facts,
        )
    }

    #[test]
    fn full_blocks_are_walls_of_their_material() {
        let wall = |tags: &[&str]| of(tags, FULL);
        assert_eq!(wall(&[]), cell(Kind::Wall, 0.6));
        assert_eq!(wall(&["c:glass_blocks"]), cell(Kind::Wall, 1.0));
        assert_eq!(wall(&["minecraft:planks"]), cell(Kind::Wall, 0.3));
        assert_eq!(
            wall(&["minecraft:substrate_overworld"]),
            cell(Kind::Wall, 0.3)
        );
        assert_eq!(wall(&["minecraft:wool"]), cell(Kind::Wall, 0.1));
    }

    #[test]
    fn what_is_not_full_is_open_unless_it_seals() {
        assert_eq!(of(&["minecraft:fences"], PASSABLE), cell(Kind::Open, 0.0));
        let slab = [SEALING, "minecraft:wooden_slabs"];
        assert_eq!(of(&slab, PASSABLE), cell(Kind::Wall, 0.3));
        let pane = [SEALING, "c:glass_panes"];
        assert_eq!(of(&pane, PASSABLE), cell(Kind::Wall, 1.0));
    }

    #[test]
    fn leaves_are_open_though_they_are_full() {
        let wet = Facts {
            fluid: true,
            ..FULL
        };
        assert_eq!(of(&["minecraft:leaves"], FULL), cell(Kind::Open, 0.0));
        assert_eq!(of(&["minecraft:leaves"], wet), cell(Kind::Open, 0.0));
    }

    #[test]
    fn water_is_a_wall_and_so_is_what_stands_in_it() {
        let wet = Facts {
            fluid: true,
            ..PASSABLE
        };
        assert_eq!(of(&[], wet), cell(Kind::Wall, 0.6));
        assert_eq!(of(&["minecraft:wooden_fences"], wet), cell(Kind::Wall, 0.6));
        assert_eq!(
            of(&[SEALING, "minecraft:wooden_slabs"], wet),
            cell(Kind::Wall, 0.3)
        );
    }

    #[test]
    fn an_open_door_loses_as_much_as_a_hole() {
        let open = Facts {
            open: true,
            ..PASSABLE
        };
        for kind in ["minecraft:doors", "minecraft:trapdoors"] {
            let oak = [kind, "minecraft:wooden_doors"];
            assert_eq!(of(&oak, PASSABLE), cell(Kind::Door, 0.3));
            assert_eq!(of(&oak, open), cell(Kind::Door, 8.0));
            assert_eq!(of(&[kind], PASSABLE), cell(Kind::Door, 0.6));
        }
        // An open fence gate is no door.
        assert_eq!(of(&["minecraft:fence_gates"], open), cell(Kind::Open, 0.0));
    }

    #[test]
    fn heat_does_not_depend_on_the_kind() {
        let lit = |full| Facts {
            full,
            heat: 1500.0,
            ..FULL
        };
        let heated = |kind, loss| Cell {
            kind,
            loss,
            heat: 1500.0,
        };
        assert_eq!(of(&[], lit(true)), heated(Kind::Wall, 0.6));
        assert_eq!(of(&[], lit(false)), heated(Kind::Open, 0.0));
    }

    /// Whether each state of a block with `tags` covers the sky; the bool is its heat entry.
    fn covers(tags: &[&str], states: &[(Facts, bool)]) -> Vec<bool> {
        let has = |tag: &str| tags.contains(&tag);
        let block = BlockFacts::of(&Files::bundled().materials, has);
        let cells: Vec<Cell> = states.iter().map(|(f, _)| classify(&block, f)).collect();
        let heated = states.iter().any(|(_, heated)| *heated);
        sky_cover(&block, has(IN_HEIGHTMAP), heated, &cells)
    }

    #[test]
    fn walls_doors_and_the_heightmap_tag_cover_the_sky() {
        let open = Facts {
            open: true,
            ..PASSABLE
        };
        let doors = [(PASSABLE, false), (open, false)];
        // A Create casing, a pane, a door, iron bars.
        assert_eq!(covers(&[], &[(FULL, false)]), [true]);
        assert_eq!(covers(&[SEALING], &[(PASSABLE, false)]), [true]);
        assert_eq!(covers(&["minecraft:doors"], &doors), [true, true]);
        assert_eq!(covers(&[IN_HEIGHTMAP], &[(PASSABLE, false)]), [true]);
        assert_eq!(covers(&[], &[(PASSABLE, false)]), [false]);
    }

    #[test]
    fn leaves_never_cover_the_sky() {
        let wet = Facts {
            fluid: true,
            ..FULL
        };
        let states = [(FULL, false), (wet, false)];
        assert_eq!(covers(&[LEAVES], &states), [false, false]);
        assert_eq!(covers(&[LEAVES, IN_HEIGHTMAP], &states), [false, false]);
    }

    #[test]
    fn a_fire_stands_under_the_open_sky_and_a_furnace_does_not() {
        let wet = Facts {
            fluid: true,
            ..PASSABLE
        };
        // Lit, unlit and drowned: only the lit state has a heat entry.
        let campfire = [(PASSABLE, true), (PASSABLE, false), (wet, false)];
        assert_eq!(covers(&[IN_HEIGHTMAP], &campfire), [false; 3]);
        let furnace = [(FULL, true), (FULL, false)];
        assert_eq!(covers(&[IN_HEIGHTMAP], &furnace), [true, true]);
    }

    #[test]
    fn the_table_finds_each_state_by_its_block_and_ordinal() {
        let entry = |loss, ground| Entry {
            source: false,
            cell: cell(Kind::Wall, loss),
            ground,
            covers_sky: !ground,
        };
        let mut table = CellTable::default();
        table.add(block_key(7), vec![entry(1.0, false), entry(2.0, true)]);
        table.add(block_key(2), vec![entry(3.0, true)]);
        assert_eq!(table.cell(state(7, 0)).loss, 1.0);
        assert_eq!(table.cell(state(7, 1)).loss, 2.0);
        assert_eq!(table.cell(state(2, 0)).loss, 3.0);
        assert!(table.is_ground(state(7, 1)) && !table.is_ground(state(7, 0)));
        assert!(table.covers_sky(state(7, 0)) && !table.covers_sky(state(7, 1)));
        for unknown in [state(5, 0), state(900, 3)] {
            assert_eq!(table.cell(unknown), cell(Kind::Open, 0.0));
            assert!(!table.is_ground(unknown) && !table.covers_sky(unknown));
        }

        let mut same = CellTable::default();
        same.add(block_key(7), vec![entry(1.0, false), entry(2.0, true)]);
        assert_ne!(same, table);
        same.add(block_key(2), vec![entry(3.0, true)]);
        assert_eq!(same, table);
    }

    fn file(id: &str, text: &str) -> File {
        (id.to_owned(), Ok(text.as_bytes().to_vec()))
    }

    #[test]
    fn a_bad_table_leaves_the_previous_one() {
        let mut files = Files::bundled();
        files.world.constants.underground = 3.0;
        let before = files.clone();
        let warmer = WORLD.replace("\"underground\": 8", "\"underground\": 9");
        let colder = HEAT_SOURCES.replace("16000", "-16000");
        let problems = files.read_tables(&[
            file("kubache_climate:biomes", "{"),
            file("kubache_climate:heat_sources", &colder),
            ("kubache_climate:materials".to_owned(), Ok(vec![0xff])),
            file("kubache_climate:world", &warmer),
            file("kubache_climate:snow", &SNOW.replace("2", "0")),
            file("other:world", "{}"),
        ]);
        assert_eq!(problems.len(), 4, "{problems:?}");
        assert!(problems[0].contains("kubache_climate:biomes"));
        assert!(problems[1].contains("kubache_climate:heat_sources"));
        assert!(problems[1].contains("sources[3].heat"));
        assert!(problems[2].contains("kubache_climate:materials"));
        assert!(problems[3].contains("kubache_climate:snow: melt_above"));
        assert_eq!(files.world.constants.underground, 9.0);
        files.world = before.world.clone();
        assert_eq!(files, before);

        assert_eq!(files.read_tables(&[]).len(), 5);
        assert_eq!(files, before);
    }

    #[test]
    fn events_come_and_go_with_their_files() {
        let mut files = Files::bundled();
        let cold = files.events["kubache_climate:cold_winter"].clone();
        let short = COLD_WINTER.replace("72", "7");
        let read = [file("a:short", &short), file("b:bad", "{}")];
        let problems = files.read_events(&read);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("b:bad"), "{problems:?}");
        assert_eq!(files.events.keys().collect::<Vec<_>>(), ["a:short"]);

        let locked = ("a:locked".to_owned(), Err("locked".to_owned()));
        let read = [file("a:short", "{}"), locked, file("a:cold", COLD_WINTER)];
        let problems = files.read_events(&read);
        assert_eq!(problems.len(), 2);
        assert_eq!(problems[1], "a:locked: locked");
        assert_eq!(files.events["a:short"].duration, cold.duration * 7 / 72);
        assert_eq!(files.events["a:cold"], cold);
    }

    #[test]
    fn a_malformed_biome_id_is_reported_like_an_unknown_one() {
        assert!(names_no_biome(&BiomeKeyError::UnknownBiome));
        assert!(names_no_biome(&BiomeKeyError::InvalidIdentifier));
        assert!(!names_no_biome(&BiomeKeyError::Unavailable));
    }

    #[test]
    fn a_new_server_gets_a_settings_file() {
        let dir = std::env::temp_dir().join(format!("climate-settings-{}", std::process::id()));
        let config = dir.join("config");
        let path = config.join(SETTINGS_FILE);
        let read = |text: &str| {
            std::fs::write(&path, text).unwrap();
            read_settings(&config)
        };
        let (new, problem) = read_settings(&config);
        assert_eq!((new.values, new.accepted), (Settings::default(), true));
        assert_eq!(problem, None);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), DEFAULT_SETTINGS);

        let (changed, _) = read("room_cap = 1000");
        assert_eq!((changed.values.room_cap, changed.accepted), (1000, true));

        let (refused, problem) = read("room_cap = 0");
        assert_eq!(
            (refused.values, refused.accepted),
            (Settings::default(), false)
        );
        assert!(problem.unwrap().contains("room_cap"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "room_cap = 0");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
