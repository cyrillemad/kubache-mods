//! The mod's data files and settings, read into what the rules use.
//!
//! An error names the field it is about; fields that are not known are left alone.

use std::collections::{BTreeMap, HashMap};

use serde_json::Value;

use crate::ambient::{Constants, Profile, Realm};
use crate::calendar::{EventValues, Season, TICKS_PER_REAL_DAY, TICKS_PER_REAL_HOUR};
use crate::crops::Crop;
use crate::snow::SnowRules;

/// Loss through a face of a block that no material names.
pub const DEFAULT_LOSS: f32 = 0.6;

/// The settings file written where there is none.
pub const DEFAULT_SETTINGS: &str = r#"# Kubache Climate. Read when the server starts.
# The tables (biomes, heat sources, materials, events) are data: data/kubache_climate/ in a datapack.

# Length of a year in real days, with the server running at 20 ticks per second.
year_days = 30

# Microseconds the search for heated rooms may take in one tick, for the whole server.
search_micros = 500

# Biggest room in blocks. The heat of a bigger one is lost as if outdoors.
room_cap = 500000

# Season a new world starts in: "spring", "summer", "autumn" or "winter".
start_season = "spring"

# Whether plants grow by the temperature. If not, they grow as without this mod.
crop_growth = true

# Whether plants die after twenty minutes of deadly cold or heat. If not, they only stop growing.
crops_die = true

# Whether it snows, and snow melts, by the temperature. If not, weather is as without this mod.
snow_cover = true

# Whether water freezes in hard frost. Ice that froze melts in the warmth either way.
water_freezes = true
"#;

/// Which climate a biome has.
#[derive(Clone, Debug, PartialEq)]
pub struct Biomes {
    /// `None` takes the climate of the nearest other biome.
    pub named: HashMap<String, Option<Profile>>,
    /// Upper limits of the vanilla temperature, the first that is above it counts.
    pub by_temperature: Vec<(f32, Profile)>,
    pub otherwise: Profile,
    pub fallback: Profile,
}

impl Biomes {
    /// `None`: the biome takes the climate of its nearest neighbour that has one.
    pub fn profile(&self, id: &str, vanilla_temperature: f32) -> Option<Profile> {
        if let Some(named) = self.named.get(id) {
            return *named;
        }
        Some(self.by_temperature(vanilla_temperature))
    }

    /// The climate without a look at the neighbours, for a picture.
    pub fn own_profile(&self, id: &str, vanilla_temperature: f32) -> Profile {
        let profile = self.profile(id, vanilla_temperature);
        profile.unwrap_or_else(|| self.by_temperature(vanilla_temperature))
    }

    fn by_temperature(&self, vanilla_temperature: f32) -> Profile {
        let mut bands = self.by_temperature.iter();
        let band = bands.find(|(below, _)| vanilla_temperature < *below);
        band.map_or(self.otherwise, |(_, profile)| *profile)
    }

    /// For a biome without a climate of its own and no neighbour near enough.
    pub fn fallback(&self) -> Profile {
        self.fallback
    }

    /// Ids of the biomes with an entry of their own.
    pub fn named(&self) -> impl Iterator<Item = &str> {
        self.named.keys().map(String::as_str)
    }
}

/// Heat of the states of `block` that have all the properties in `state`.
#[derive(Clone, Debug, PartialEq)]
pub struct HeatRule {
    pub block: String,
    pub state: Vec<(String, String)>,
    pub heat: f32,
}

/// Heat lost through a face of the blocks in `tag`.
#[derive(Clone, Debug, PartialEq)]
pub struct LossRule {
    pub tag: String,
    pub loss: f32,
}

/// The loss of the first rule whose tag the block has.
pub fn material_loss(rules: &[LossRule], has_tag: impl Fn(&str) -> bool) -> f32 {
    rules
        .iter()
        .find(|rule| has_tag(&rule.tag))
        .map_or(DEFAULT_LOSS, |rule| rule.loss)
}

/// Dimensions with one temperature everywhere; all others have seasons.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Realms(BTreeMap<String, f32>);

impl Realms {
    pub fn realm(&self, dimension: &str) -> Realm {
        self.0
            .get(dimension)
            .map_or(Realm::Seasonal, |temperature| Realm::Constant(*temperature))
    }

    /// Dimensions without seasons.
    pub fn constant(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct World {
    pub constants: Constants,
    pub realms: Realms,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EventFile {
    pub name: String,
    pub values: EventValues,
    /// In ticks.
    pub duration: i64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Length of the year in real days.
    pub year_days: f64,
    /// Time for the room search per tick.
    pub search_micros: u64,
    /// Cells of the biggest room.
    pub room_cap: u32,
    /// Season of a new world.
    pub start: Season,
    /// Whether plants grow by the temperature.
    pub crop_growth: bool,
    /// Whether cold and heat kill them.
    pub crops_die: bool,
    /// Whether snow falls and melts by the temperature.
    pub snow_cover: bool,
    pub water_freezes: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            year_days: 30.0,
            search_micros: 500,
            room_cap: 500_000,
            start: Season::Spring,
            crop_growth: true,
            crops_die: true,
            snow_cover: true,
            water_freezes: true,
        }
    }
}

impl Settings {
    /// Length of the year in ticks.
    pub fn year_ticks(&self) -> i64 {
        ((self.year_days * TICKS_PER_REAL_DAY as f64).round() as i64).max(1)
    }
}

pub fn biomes(json: &str) -> Result<Biomes, String> {
    let root = parse(json)?;
    let root = Field::root(&root);
    let mut profiles = HashMap::new();
    for (name, field) in root.get("profiles").entries()? {
        let profile = Profile {
            mean: field.get("mean").float()?,
            season: field.get("season").float()?,
            day: field.get("day").float()?,
        };
        profiles.insert(name, profile);
    }
    let profile = |field: Field| {
        let name = field.text()?;
        profiles
            .get(name)
            .copied()
            .ok_or_else(|| field.error(&format!("there is no profile {name:?}")))
    };
    let mut named = HashMap::new();
    for (id, field) in root.get("biomes").entries()? {
        named.insert(id.to_owned(), Some(profile(field)?));
    }
    for field in root.get("inherit").items()? {
        named.insert(field.text()?.to_owned(), None);
    }
    let mut by_temperature = Vec::new();
    for field in root.get("by_temperature").items()? {
        by_temperature.push((field.get("below").float()?, profile(field.get("profile"))?));
    }
    Ok(Biomes {
        named,
        by_temperature,
        otherwise: profile(root.get("otherwise"))?,
        fallback: profile(root.get("inherit_fallback"))?,
    })
}

pub fn heat_sources(json: &str) -> Result<Vec<HeatRule>, String> {
    let root = parse(json)?;
    let mut rules = Vec::new();
    for field in Field::root(&root).get("sources").items()? {
        let mut state = Vec::new();
        let properties = field.get("state");
        if properties.value.is_some() {
            for (name, value) in properties.entries()? {
                state.push((name.to_owned(), value.text()?.to_owned()));
            }
        }
        rules.push(HeatRule {
            block: field.get("block").text()?.to_owned(),
            state,
            heat: field.get("heat").amount()?,
        });
    }
    Ok(rules)
}

pub fn materials(json: &str) -> Result<Vec<LossRule>, String> {
    let root = parse(json)?;
    let mut rules = Vec::new();
    for field in Field::root(&root).get("materials").items()? {
        rules.push(LossRule {
            tag: field.get("tag").text()?.to_owned(),
            loss: field.get("loss").amount()?,
        });
    }
    Ok(rules)
}

pub fn world(json: &str) -> Result<World, String> {
    let root = parse(json)?;
    let root = Field::root(&root);
    let mut realms = BTreeMap::new();
    for (id, field) in root.get("constant_dimensions").entries()? {
        if !is_id(id) {
            return Err(field.error(&format!("{id:?} is not an id like \"minecraft:the_end\"")));
        }
        realms.insert(id.to_owned(), field.float()?);
    }
    Ok(World {
        constants: Constants {
            underground: root.get("underground").float()?,
            depth_blocks: root.get("depth_blocks").positive()?,
            altitude_from: root.get("altitude_from").float()?,
            blocks_per_degree: root.get("blocks_per_degree").positive()?,
        },
        realms: Realms(realms),
    })
}

pub fn snow(json: &str) -> Result<SnowRules, String> {
    let root = parse(json)?;
    let root = Field::root(&root);
    let layers = root.get("drift_layers");
    let rules = SnowRules {
        snow_below: root.get("snow_below").float()?,
        melt_above: root.get("melt_above").float()?,
        ice_below: root.get("ice_below").float()?,
        drift_layers: match layers.count()? {
            // A block of snow has eight.
            count @ 1..=8 => count as u8,
            _ => return Err(layers.error("must be 1 to 8")),
        },
        heavy_from: root.get("heavy_from").amount()?,
    };
    if rules.melt_above < rules.snow_below {
        return Err(root.get("melt_above").error("must not be under snow_below"));
    }
    if rules.ice_below > rules.snow_below {
        return Err(root.get("ice_below").error("must not be above snow_below"));
    }
    Ok(rules)
}

pub fn event(json: &str) -> Result<EventFile, String> {
    let root = parse(json)?;
    let root = Field::root(&root);
    let duration = root.get("duration_hours");
    let duration_ticks = duration.hours()?;
    if duration_ticks == 0 {
        return Err(duration.error("must be above 0"));
    }
    Ok(EventFile {
        name: root.get("name").text()?.to_owned(),
        values: EventValues {
            temperature_offset: root.get("temperature_offset").float()?,
            precipitation: root.get("precipitation").amount()?,
            wind: root.get("wind").amount()?,
            year_speed: root.get("year_speed").not_negative()?,
            fade_ticks: root.get("fade_hours").hours()?,
        },
        duration: duration_ticks,
    })
}

/// A fluid that heaters burn.
#[derive(Clone, Debug, PartialEq)]
pub struct FuelRow {
    /// Its id, or a tag after a `#`.
    pub fluid: String,
    /// Of the same amount of diesel.
    pub heat: f64,
}

/// The good rows, and what is wrong with the others.
pub fn heater_fuels(json: &str) -> (Vec<FuelRow>, Vec<String>) {
    rows(json, "fuels", |field| {
        let (fluid, heat) = (field.get("fluid"), field.get("heat"));
        let name = fluid.text()?;
        if !is_id(name.strip_prefix('#').unwrap_or(name)) {
            let e = format!("{name:?} is not an id like \"#c:diesel\"");
            return Err(fluid.error(&e));
        }
        heat.positive()?;
        Ok(FuelRow {
            fluid: name.to_owned(),
            heat: heat.number()?,
        })
    })
}

/// The rows of a list that read well, and what is wrong with the others.
fn rows<T>(json: &str, list: &str, read: fn(&Field) -> Result<T, String>) -> (Vec<T>, Vec<String>) {
    let root = match parse(json) {
        Ok(root) => root,
        Err(e) => return (Vec::new(), vec![e]),
    };
    let fields = match Field::root(&root).get(list).items() {
        Ok(fields) => fields,
        Err(e) => return (Vec::new(), vec![e]),
    };
    let (mut rows, mut errors) = (Vec::new(), Vec::new());
    for field in fields {
        match read(&field) {
            Ok(row) => rows.push(row),
            Err(e) => errors.push(e),
        }
    }
    (rows, errors)
}

/// Plants with the same needs.
#[derive(Clone, Debug, PartialEq)]
pub struct CropRow {
    /// Blocks, each with the item it is planted from.
    pub plants: Vec<(String, Option<String>)>,
    pub crop: Crop,
    /// Grows by the random ticks of the game, not by a clock of its own.
    pub is_random: bool,
}

/// The good rows, and what is wrong with the others.
pub fn crops(json: &str) -> (Vec<CropRow>, Vec<String>) {
    rows(json, "crops", crop_row)
}

fn crop_row(field: &Field) -> Result<CropRow, String> {
    let mut plants = Vec::new();
    for (block, seed) in field.get("plants").entries()? {
        let seed_id = match seed.value {
            Some(Value::Null) => None,
            _ => Some(seed.text()?),
        };
        for id in seed_id.into_iter().chain([block]) {
            if !is_id(id) {
                return Err(seed.error(&format!("{id:?} is not an id like \"minecraft:wheat\"")));
            }
        }
        plants.push((block.to_owned(), seed_id.map(str::to_owned)));
    }
    let optional = |key| {
        let limit = field.get(key).present();
        limit.map(|limit| limit.float()).transpose()
    };
    let best = field.get("best");
    let ends = best.items()?;
    let [low, high] = ends.as_slice() else {
        return Err(best.expected("a list of two numbers"));
    };
    let crop = Crop {
        kill_low: optional("kill_low")?,
        min: field.get("min").float()?,
        best_low: low.float()?,
        best_high: high.float()?,
        max: field.get("max").float()?,
        kill_high: optional("kill_high")?,
    };
    let is_ordered = crop.kill_low.is_none_or(|low| low < crop.min)
        && crop.min < crop.best_low
        && crop.best_low <= crop.best_high
        && crop.best_high < crop.max
        && crop.kill_high.is_none_or(|high| crop.max < high);
    if !is_ordered {
        return Err(field.error("must be kill_low < min < best <= best < max < kill_high"));
    }
    let random = field.get("random");
    let is_random = match random.value {
        None => false,
        Some(value) => value
            .as_bool()
            .ok_or_else(|| random.expected("true or false"))?,
    };
    Ok(CropRow {
        plants,
        crop,
        is_random,
    })
}

/// A setting that is left out has its default.
pub fn settings(toml: &str) -> Result<Settings, String> {
    let table: toml::Table = toml.parse().map_err(|e: toml::de::Error| e.to_string())?;
    // JSON cannot hold these, so they are refused before the conversion.
    for name in ["year_days", "search_micros", "room_cap"] {
        if let Some(value) = table.get(name)
            && value.as_float().is_some_and(|number| !number.is_finite())
        {
            return Err(format!("{name}: {value} is not a usable number"));
        }
    }
    let root = serde_json::to_value(table).map_err(|e| e.to_string())?;
    let root = Field::root(&root);
    let mut settings = Settings::default();
    if let Some(field) = root.get("year_days").present() {
        settings.year_days = field.number()?;
        if settings.year_days <= 0.0 {
            return Err(field.error("must be above 0"));
        }
    }
    if let Some(field) = root.get("search_micros").present() {
        settings.search_micros = field.count()?;
    }
    if let Some(field) = root.get("room_cap").present() {
        settings.room_cap = field
            .count()?
            .try_into()
            .map_err(|_| field.error("is too big"))?;
    }
    if let Some(field) = root.get("start_season").present() {
        let name = field.text()?;
        settings.start = Season::by_name(name)
            .ok_or_else(|| field.error(&format!("there is no season {name:?}")))?;
    }
    for (name, value) in [
        ("crop_growth", &mut settings.crop_growth),
        ("crops_die", &mut settings.crops_die),
        ("snow_cover", &mut settings.snow_cover),
        ("water_freezes", &mut settings.water_freezes),
    ] {
        if let Some(field) = root.get(name).present() {
            *value = field.flag()?;
        }
    }
    Ok(settings)
}

/// Whether `text` is a `namespace:path` as the game writes it.
fn is_id(text: &str) -> bool {
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "_.-".contains(c);
    text.split_once(':').is_some_and(|(namespace, path)| {
        !namespace.is_empty()
            && !path.is_empty()
            && namespace.chars().all(plain)
            && path.chars().all(|c| plain(c) || c == '/')
    })
}

fn parse(json: &str) -> Result<Value, String> {
    serde_json::from_str(json).map_err(|e| e.to_string())
}

/// A value of a file with its path, for the errors.
struct Field<'a> {
    path: String,
    value: Option<&'a Value>,
}

impl<'a> Field<'a> {
    fn root(value: &'a Value) -> Self {
        Field {
            path: String::new(),
            value: Some(value),
        }
    }

    fn get(&self, key: &str) -> Self {
        let dot = if self.path.is_empty() { "" } else { "." };
        Field {
            path: format!("{}{dot}{key}", self.path),
            value: self.value.and_then(|value| value.get(key)),
        }
    }

    fn present(self) -> Option<Self> {
        self.value.is_some().then_some(self)
    }

    fn error(&self, what: &str) -> String {
        format!("{}: {what}", self.path)
    }

    fn expected(&self, what: &str) -> String {
        match self.value {
            Some(value) => self.error(&format!("{value} is not {what}")),
            None => self.error("is missing"),
        }
    }

    fn entries(&self) -> Result<Vec<(&'a str, Self)>, String> {
        let map = self.value.and_then(Value::as_object);
        let map = map.ok_or_else(|| self.expected("an object"))?;
        Ok(map
            .keys()
            .map(|key| (key.as_str(), self.get(key)))
            .collect())
    }

    fn items(&self) -> Result<Vec<Self>, String> {
        let list = self.value.and_then(Value::as_array);
        let list = list.ok_or_else(|| self.expected("a list"))?;
        let item = |(i, value)| Field {
            path: format!("{}[{i}]", self.path),
            value: Some(value),
        };
        Ok(list.iter().enumerate().map(item).collect())
    }

    fn text(&self) -> Result<&'a str, String> {
        let text = self.value.and_then(Value::as_str);
        text.ok_or_else(|| self.expected("a text"))
    }

    fn flag(&self) -> Result<bool, String> {
        let flag = self.value.and_then(Value::as_bool);
        flag.ok_or_else(|| self.expected("true or false"))
    }

    fn number(&self) -> Result<f64, String> {
        let number = self.value.and_then(Value::as_f64);
        number.ok_or_else(|| self.expected("a number"))
    }

    fn float(&self) -> Result<f32, String> {
        let number = self.number()? as f32;
        if number.is_finite() {
            Ok(number)
        } else {
            Err(self.error("is too big"))
        }
    }

    fn not_negative(&self) -> Result<f64, String> {
        let number = self.number()?;
        if number >= 0.0 {
            Ok(number)
        } else {
            Err(self.error("must not be negative"))
        }
    }

    /// Not negative.
    fn amount(&self) -> Result<f32, String> {
        self.not_negative()?;
        self.float()
    }

    fn positive(&self) -> Result<f32, String> {
        let number = self.float()?;
        if number > 0.0 {
            Ok(number)
        } else {
            Err(self.error("must be above 0"))
        }
    }

    /// A whole number above 0.
    fn count(&self) -> Result<u64, String> {
        let number = self.value.and_then(Value::as_u64);
        number
            .filter(|n| *n > 0)
            .ok_or_else(|| self.expected("a whole number above 0"))
    }

    /// Real hours, 0 or more, as ticks.
    fn hours(&self) -> Result<i64, String> {
        let ticks = self.not_negative()? * TICKS_PER_REAL_HOUR as f64;
        Ok(ticks.round() as i64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::{TICKS_PER_REAL_HOUR, YEAR_TICKS};

    const BIOMES: &str = include_str!("../../data/kubache_climate/climate/biomes.json");
    const HEAT: &str = include_str!("../../data/kubache_climate/climate/heat_sources.json");
    const MATERIALS: &str = include_str!("../../data/kubache_climate/climate/materials.json");
    const CROPS: &str = include_str!("../../data/kubache_climate/climate/crops.json");
    const FUELS: &str = include_str!("../../data/kubache_climate/climate/heater_fuels.json");
    const WORLD: &str = include_str!("../../data/kubache_climate/climate/world.json");
    const SNOW: &str = include_str!("../../data/kubache_climate/climate/snow.json");
    const COLD_WINTER: &str =
        include_str!("../../data/kubache_climate/climate_event/cold_winter.json");

    const SNOWY: [f32; 3] = [-8.0, 10.0, 4.0];
    const COOL: [f32; 3] = [5.0, 13.0, 5.0];
    const TEMPERATE: [f32; 3] = [11.0, 14.0, 5.0];
    const TROPICAL: [f32; 3] = [26.0, 3.0, 4.0];
    const ARID: [f32; 3] = [28.0, 6.0, 10.0];

    fn profile([mean, season, day]: [f32; 3]) -> Profile {
        Profile { mean, season, day }
    }

    /// `text` with its only `from` replaced.
    #[track_caller]
    fn edited(text: &str, from: &str, to: &str) -> String {
        assert_eq!(text.matches(from).count(), 1, "{from}");
        text.replace(from, to)
    }

    #[track_caller]
    fn refused<T>(result: Result<T, String>, field: &str) {
        let error = result.err().expect(field);
        assert!(error.contains(field), "{error:?} does not name {field}");
    }

    #[test]
    fn named_biomes_have_their_profile() {
        let biomes = biomes(BIOMES).unwrap();
        for (id, vanilla, want) in [
            ("jungle", 0.95, TROPICAL),
            ("sparse_jungle", 0.95, TROPICAL),
            ("bamboo_jungle", 0.95, TROPICAL),
            ("savanna", 2.0, ARID),
            ("savanna_plateau", 2.0, ARID),
            ("windswept_savanna", 2.0, ARID),
            ("desert", 2.0, ARID),
            ("badlands", 2.0, ARID),
            ("eroded_badlands", 2.0, ARID),
            ("wooded_badlands", 2.0, ARID),
            ("stony_peaks", 1.0, COOL),
            ("deep_frozen_ocean", 0.5, SNOWY),
            ("mangrove_swamp", 0.8, TEMPERATE),
        ] {
            let got = biomes.profile(&format!("minecraft:{id}"), vanilla);
            assert_eq!(got, Some(profile(want)), "{id}");
        }
    }

    #[test]
    fn rivers_and_beaches_have_no_climate_of_their_own() {
        let biomes = biomes(BIOMES).unwrap();
        for (id, vanilla) in [
            ("river", 0.5),
            ("frozen_river", 0.0),
            ("beach", 0.8),
            ("snowy_beach", 0.05),
        ] {
            assert_eq!(biomes.profile(&format!("minecraft:{id}"), vanilla), None);
        }
        assert_eq!(biomes.fallback(), profile(TEMPERATE));
    }

    #[test]
    fn other_biomes_go_by_their_vanilla_temperature() {
        let biomes = biomes(BIOMES).unwrap();
        for (vanilla, want) in [
            (0.1, SNOWY),
            (0.15, COOL),
            (0.3, COOL),
            (0.5, TEMPERATE),
            (0.9, TEMPERATE),
            (1.5, ARID),
            (2.0, ARID),
        ] {
            let got = biomes.profile("other:biome", vanilla);
            assert_eq!(got, Some(profile(want)), "{vanilla}");
        }
    }

    #[test]
    fn heat_comes_from_burning_fuel_only() {
        let rules = heat_sources(HEAT).unwrap();
        // The heaters of this mod are checked beside their blocks.
        let is_other = |rule: &&HeatRule| !rule.block.starts_with("kubache_climate:");
        let mut got: Vec<_> = rules
            .iter()
            .filter(is_other)
            .map(|rule| {
                let state: Vec<_> = rule.state.iter().map(|(k, v)| format!("{k}={v}")).collect();
                (format!("{}[{}]", rule.block, state.join(",")), rule.heat)
            })
            .collect();
        got.sort_by(|a, b| a.0.cmp(&b.0));
        let want = [
            ("create:blaze_burner[blaze=fading]", 8000.0),
            ("create:blaze_burner[blaze=kindled]", 8000.0),
            ("create:blaze_burner[blaze=seething]", 16000.0),
            ("create:blaze_burner[blaze=smouldering]", 0.0),
            ("minecraft:blast_furnace[lit=true]", 1500.0),
            ("minecraft:campfire[lit=true]", 50.0),
            ("minecraft:furnace[lit=true]", 1500.0),
            ("minecraft:smoker[lit=true]", 1500.0),
        ];
        assert_eq!(got, want.map(|(state, heat)| (state.to_owned(), heat)));
    }

    #[test]
    fn the_first_fitting_material_counts() {
        let rules = materials(MATERIALS).unwrap();
        let of = |tags: &[&str]| material_loss(&rules, |tag| tags.contains(&tag));
        assert_eq!(of(&[]), 0.6);
        assert_eq!(of(&["c:glass_blocks"]), 1.0);
        assert_eq!(of(&["minecraft:planks"]), 0.3);
        assert_eq!(of(&["minecraft:wool"]), 0.1);
        let rules = [("a", 2.0), ("b", 3.0)].map(|(tag, loss)| LossRule {
            tag: tag.to_owned(),
            loss,
        });
        assert_eq!(material_loss(&rules, |_| true), 2.0);
        assert_eq!(material_loss(&rules, |tag| tag == "b"), 3.0);
    }

    #[test]
    fn the_world_table_has_the_numbers_of_the_design() {
        let world = world(WORLD).unwrap();
        assert_eq!(
            world.constants,
            Constants {
                underground: 8.0,
                depth_blocks: 24.0,
                altitude_from: 80.0,
                blocks_per_degree: 12.0,
            }
        );
        let realm = |id: &str| world.realms.realm(id);
        assert_eq!(realm("minecraft:the_nether"), Realm::Constant(45.0));
        assert_eq!(realm("minecraft:the_end"), Realm::Constant(-10.0));
        assert_eq!(realm("minecraft:overworld"), Realm::Seasonal);
    }

    #[test]
    fn a_cold_winter_lasts_three_days() {
        let event = event(COLD_WINTER).unwrap();
        assert_eq!(event.name, "Холодная зима");
        assert_eq!(event.duration, 72 * TICKS_PER_REAL_HOUR);
        assert_eq!(
            event.values,
            EventValues {
                temperature_offset: -8.0,
                precipitation: 1.5,
                wind: 1.3,
                year_speed: 1.0,
                fade_ticks: 6 * TICKS_PER_REAL_HOUR,
            }
        );
    }

    #[test]
    fn plants_can_be_left_to_grow_and_to_live() {
        let read = settings("crop_growth = false\ncrops_die = false").unwrap();
        assert!(!read.crop_growth && !read.crops_die);
        refused(settings("crops_die = 1"), "crops_die");
    }

    #[test]
    fn snow_and_ice_can_be_left_to_the_game() {
        let read = settings("snow_cover = false\nwater_freezes = false").unwrap();
        assert!(!read.snow_cover && !read.water_freezes);
        refused(settings("snow_cover = 0"), "snow_cover");
    }

    #[test]
    fn the_settings_file_written_for_a_new_server_has_the_defaults() {
        let want = Settings {
            year_days: 30.0,
            search_micros: 500,
            room_cap: 500_000,
            start: Season::Spring,
            crop_growth: true,
            crops_die: true,
            snow_cover: true,
            water_freezes: true,
        };
        assert_eq!(Settings::default(), want);
        assert_eq!(settings(DEFAULT_SETTINGS), Ok(want));
        assert_eq!(settings(""), Ok(want));
        let changed = "year_days = 7\nstart_season = \"winter\"\nnot_known = [1]";
        assert_eq!(
            settings(changed),
            Ok(Settings {
                year_days: 7.0,
                start: Season::Winter,
                ..want
            })
        );
    }

    #[test]
    fn bad_settings_name_the_field() {
        for bad in ["0", "-1", "nan", "inf", "\"x\""] {
            refused(settings(&format!("year_days = {bad}")), "year_days");
        }
        for bad in ["0", "-5", "1.5", "5000000000"] {
            refused(settings(&format!("room_cap = {bad}")), "room_cap");
        }
        refused(settings("search_micros = 0"), "search_micros");
        refused(settings("start_season = \"monsoon\""), "start_season");
        refused(settings("start_season = 1"), "start_season");
        assert!(settings("year_days = ").is_err());
    }

    #[test]
    fn a_number_that_is_none_is_refused_as_it_was_written() {
        for bad in ["nan", "inf", "-inf"] {
            for name in ["year_days", "search_micros", "room_cap"] {
                let error = settings(&format!("{name} = {bad}")).unwrap_err();
                assert_eq!(error, format!("{name}: {bad} is not a usable number"));
            }
        }
        assert!(settings("not_known = nan").is_ok());
    }

    #[test]
    fn a_year_in_days_is_so_many_ticks() {
        let year = |year_days| Settings {
            year_days,
            ..Settings::default()
        };
        assert_eq!(year(30.0).year_ticks(), YEAR_TICKS);
        assert_eq!(year(0.5).year_ticks(), YEAR_TICKS / 60);
        assert_eq!(year(1e-9).year_ticks(), 1);
    }

    #[test]
    fn the_snow_file_has_the_numbers_of_the_rules() {
        assert_eq!(snow(SNOW), Ok(SnowRules::default()));
    }

    #[test]
    fn a_melting_point_under_the_snow_point_is_refused() {
        let below = edited(SNOW, "\"melt_above\": 2", "\"melt_above\": 0.5");
        refused(snow(&below), "melt_above");
        let same = edited(SNOW, "\"melt_above\": 2", "\"melt_above\": 1");
        assert!(snow(&same).is_ok());
    }

    #[test]
    fn bad_snow_names_the_field() {
        for (from, to, field) in [
            ("\"snow_below\": 1", "\"snow_below\": NaN", "expected value"),
            ("\"snow_below\": 1", "\"snow_below\": 1e300", "snow_below"),
            ("\"ice_below\": -6", "\"ice_below\": 3", "ice_below"),
            ("\"drift_layers\": 4", "\"drift_layers\": 0", "drift_layers"),
            ("\"drift_layers\": 4", "\"drift_layers\": 9", "drift_layers"),
            ("\"heavy_from\"", "\"heavy\"", "heavy_from"),
        ] {
            refused(snow(&edited(SNOW, from, to)), field);
        }
    }

    #[test]
    fn bad_worlds_name_the_field() {
        for bad in ["0", "-12", "\"x\"", "null", "1e300"] {
            let text = edited(
                WORLD,
                "\"blocks_per_degree\": 12",
                &format!("\"blocks_per_degree\": {bad}"),
            );
            refused(world(&text), "blocks_per_degree");
            let text = edited(
                WORLD,
                "\"depth_blocks\": 24",
                &format!("\"depth_blocks\": {bad}"),
            );
            refused(world(&text), "depth_blocks");
        }
        refused(
            world(&edited(WORLD, "\"underground\"", "\"under\"")),
            "underground",
        );
        refused(
            world(&edited(WORLD, "45", "\"hot\"")),
            "constant_dimensions.minecraft:the_nether",
        );
        for bad in [
            "the_nether",
            "minecraft:The_Nether",
            "a:b:c",
            ":x",
            "x:",
            "a/b:c",
            "",
        ] {
            let text = edited(WORLD, "minecraft:the_nether", bad);
            refused(world(&text), "constant_dimensions");
            refused(world(&text), &format!("{bad:?}"));
        }
        assert!(world(&edited(WORLD, "minecraft:the_nether", "a-b.c:d/e_1")).is_ok());
        assert!(world("{").is_err());
        refused(world("[]"), "constant_dimensions");
    }

    #[test]
    fn bad_events_name_the_field() {
        for (from, to, field) in [
            ("-8.0", "\"cold\"", "temperature_offset"),
            ("-8.0", "-1e300", "temperature_offset"),
            ("1.5", "-1.5", "precipitation"),
            ("1.3", "-0.1", "wind"),
            ("\"year_speed\": 1.0", "\"year_speed\": -1", "year_speed"),
            ("72", "0", "duration_hours"),
            ("72", "-72", "duration_hours"),
            ("72", "1e-9", "duration_hours"),
            ("\"fade_hours\": 6", "\"fade_hours\": -6", "fade_hours"),
            ("\"fade_hours\"", "\"fade\"", "fade_hours"),
            ("\"name\"", "\"title\"", "name"),
        ] {
            refused(event(&edited(COLD_WINTER, from, to)), field);
        }
        let extra = edited(COLD_WINTER, "\"wind\"", "\"color\": \"blue\", \"wind\"");
        assert_eq!(event(&extra), event(COLD_WINTER));
        let sudden = edited(COLD_WINTER, "\"fade_hours\": 6", "\"fade_hours\": 0");
        assert_eq!(event(&sudden).unwrap().values.fade_ticks, 0);
    }

    #[test]
    fn bad_rules_name_the_entry() {
        refused(heat_sources("{}"), "sources");
        let heat = |entry: &str| heat_sources(&format!("{{\"sources\": [{entry}]}}"));
        assert!(heat("{\"block\": \"a:b\", \"heat\": 5}").is_ok());
        refused(
            heat("{\"block\": \"a:b\", \"heat\": -5}"),
            "sources[0].heat",
        );
        refused(heat("{\"heat\": 5}"), "sources[0].block");
        let numeric = "{\"block\": \"a:b\", \"state\": {\"lit\": 1}, \"heat\": 5}";
        refused(heat(numeric), "sources[0].state.lit");

        let loss = |entry: &str| materials(&format!("{{\"materials\": [{entry}]}}"));
        refused(
            loss("{\"tag\": \"a:b\", \"loss\": -0.1}"),
            "materials[0].loss",
        );
        refused(loss("{\"tag\": \"a:b\"}"), "materials[0].loss");
        refused(loss("{\"loss\": 1}"), "materials[0].tag");
    }

    #[test]
    fn bad_biomes_name_the_field() {
        for (from, to, field) in [
            ("\"mean\": -8", "\"mean\": \"x\"", "profiles.snowy.mean"),
            ("\"mean\": -8", "\"mean\": 1e300", "profiles.snowy.mean"),
            (
                "\"minecraft:stony_peaks\": \"cool\"",
                "\"minecraft:stony_peaks\": \"chilly\"",
                "biomes.minecraft:stony_peaks",
            ),
            (
                "\"otherwise\": \"arid\"",
                "\"otherwise\": \"dry\"",
                "otherwise",
            ),
            (
                "\"below\": 0.15",
                "\"under\": 0.15",
                "by_temperature[0].below",
            ),
            ("\"inherit\":", "\"heirs\":", "inherit"),
        ] {
            refused(biomes(&edited(BIOMES, from, to)), field);
        }
    }

    /// The row of the bundled table with this block.
    #[track_caller]
    fn row(block: &str) -> CropRow {
        let (rows, errors) = crops(CROPS);
        assert_eq!(errors, Vec::<String>::new());
        let mut found = rows
            .into_iter()
            .filter(|row| row.plants.iter().any(|(id, _)| id == block));
        let row = found.next().unwrap_or_else(|| panic!("{block}"));
        assert_eq!(found.next(), None, "{block} is there twice");
        row
    }

    #[test]
    fn the_bundled_table_keeps_the_promises_of_the_design() {
        let speed = |block: &str, t: f32| row(block).crop.speed(t);
        let dies = |block: &str, t: f32| row(block).crop.is_deadly(t);
        let [wheat, carrots, tomatoes] = [
            "minecraft:wheat",
            "minecraft:carrots",
            "farmersdelight:tomatoes",
        ];
        // Winter on the plains, and in the jungle.
        assert!(dies(wheat, -3.0) && dies(carrots, -3.0) && dies(tomatoes, -3.0));
        assert!(speed("minecraft:spruce_sapling", -3.0) > 0.0);
        for block in [wheat, carrots, tomatoes, "minecraft:cocoa"] {
            assert!(speed(block, 23.0) > 0.5, "{block}");
        }
        assert!(speed(carrots, 23.0) < 1.0);
        // Summer in the desert.
        assert!(dies(carrots, 34.0));
        assert!(!dies(wheat, 34.0) && speed(wheat, 34.0) == 0.0);
        // The Nether and the End.
        assert!(dies(wheat, 45.0) && dies(carrots, 45.0));
        assert!(!dies(tomatoes, 45.0) && speed(tomatoes, 45.0) == 0.0);
        assert_eq!(speed("minecraft:nether_wart", 45.0), 1.0);
        assert!(speed("minecraft:weeping_vines", 45.0) == 1.0);
        assert!(dies(wheat, -10.0));
        assert!(speed("minecraft:nether_wart", -10.0) == 0.0);
        assert!(!dies("minecraft:nether_wart", -10.0));
        // Deep under the ground.
        assert!((speed(wheat, 8.0) - 0.4).abs() < 1e-6);
        assert_eq!(speed(tomatoes, 8.0), 0.0);
    }

    #[test]
    fn plants_without_a_clock_never_die() {
        let (rows, _) = crops(CROPS);
        for row in rows {
            let is_hardy = row.crop.kill_low.is_none() && row.crop.kill_high.is_none();
            let is_wart = row.plants[0].0 == "minecraft:nether_wart";
            assert_eq!(is_hardy, row.is_random || is_wart, "{:?}", row.plants);
        }
    }

    #[test]
    fn heaters_burn_the_fuels_of_the_table() {
        let (rows, errors) = heater_fuels(FUELS);
        assert_eq!(errors, Vec::<String>::new());
        let rows: Vec<_> = rows.iter().map(|r| (r.fluid.as_str(), r.heat)).collect();
        let expected = [
            ("#c:diesel", 1.0),
            ("#c:biodiesel", 0.85),
            ("#c:gasoline", 0.8),
            ("#c:ethanol", 0.6),
            ("#c:plantoil", 0.5),
        ];
        assert_eq!(rows, expected);
    }

    #[test]
    fn a_bad_fuel_leaves_the_others() {
        let row = |fluid: &str, heat: &str| format!(r#"{{ "fluid": "{fluid}", "heat": {heat} }}"#);
        let rows = [
            row("a:b", "2"),
            row("no id", "1"),
            row("#a:b", "0"),
            row("#a:b", "\"1\""),
            row("#a:c", "0.5"),
        ];
        let (rows, errors) = heater_fuels(&format!(r#"{{ "fuels": [{}] }}"#, rows.join(",")));
        let rows: Vec<_> = rows.iter().map(|r| (r.fluid.as_str(), r.heat)).collect();
        assert_eq!(rows, [("a:b", 2.0), ("#a:c", 0.5)]);
        assert_eq!(errors.len(), 3);
        assert!(errors[0].starts_with("fuels[1].fluid: "), "{}", errors[0]);
        assert_eq!(heater_fuels("{").1.len(), 1);
        assert_eq!(heater_fuels("{}").1, ["fuels: is missing"]);
    }

    #[test]
    fn a_crop_knows_its_seed() {
        let seeds = |block: &str| {
            let row = row(block);
            let mut plants = row.plants.into_iter();
            plants.find(|(id, _)| id == block).unwrap().1
        };
        assert_eq!(seeds("minecraft:wheat").unwrap(), "minecraft:wheat_seeds");
        assert_eq!(
            seeds("minecraft:attached_melon_stem").unwrap(),
            "minecraft:melon_seeds"
        );
        assert_eq!(seeds("farmersdelight:rice").unwrap(), "farmersdelight:rice");
    }

    #[test]
    fn a_bad_crop_leaves_the_others() {
        const GOOD: &str = r#"{"plants":{"a:b":null},"min":1,"best":[2,2],"max":3}"#;
        for (bad, why) in [
            (
                r#"{"plants":{"a:b":null},"min":1,"best":[2,3],"max":3}"#,
                "crops[1]",
            ),
            (
                r#"{"plants":{"a:b":null},"kill_low":1,"min":1,"best":[2,2],"max":3}"#,
                "crops[1]",
            ),
            (
                r#"{"plants":{"a:b":null},"min":1,"best":[2,2],"max":3,"kill_high":3}"#,
                "crops[1]",
            ),
            (
                r#"{"plants":{"a:b":null},"min":1,"best":[2],"max":3}"#,
                "crops[1].best",
            ),
            (
                r#"{"plants":{"a b":null},"min":1,"best":[2,2],"max":3}"#,
                "a b",
            ),
            (
                r#"{"plants":{"a:b":"no seed"},"min":1,"best":[2,2],"max":3}"#,
                "no seed",
            ),
            (
                r#"{"plants":{"a:b":null},"best":[2,2],"max":3}"#,
                "crops[1].min",
            ),
            (
                r#"{"plants":{"a:b":null},"min":1,"best":[2,2],"max":3,"random":7}"#,
                "random",
            ),
            ("7", "crops[1]"),
        ] {
            let (rows, errors) = crops(&format!(r#"{{"crops":[{GOOD},{bad},{GOOD}]}}"#));
            assert_eq!(rows.len(), 2, "{bad}");
            assert_eq!(errors.len(), 1, "{bad}");
            assert!(
                errors[0].contains(why),
                "{:?} does not name {why}",
                errors[0]
            );
        }
        for bad in ["{", "{}", r#"{"crops":7}"#] {
            let (rows, errors) = crops(bad);
            assert_eq!((rows.len(), errors.len()), (0, 1), "{bad}");
        }
    }
}
