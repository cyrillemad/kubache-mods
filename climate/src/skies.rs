//! What a client sees of the seasons: snow in place of rain, the colours of the plants, the fog.
//!
//! The server tells every client what the weather depends on, and the client works out the rest for
//! the biomes that it draws. It does not mix the climates at their borders as the server does, so
//! there the picture may be off by a few blocks.

use std::cell::Cell;
use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::sync::{Mutex, PoisonError};

use climate_rules::ambient::{Constants, Moment, Place, Profile, Realm};
use climate_rules::snow::Sky;
use climate_rules::tables::Biomes;
use climate_rules::tint::{self, Tint};
use mod_api::client::fog::FogType;
use mod_api::{
    BiomeColors, BiomeColorsEvent, ClientHost, ComputeFogColorEvent, LevelRef, LightLayer, Wire,
};

use crate::data;
use crate::state::Climate;

/// Ticks within which the clients take on a new shade, each at another moment. Also the least time
/// between two shades.
const SPREAD: u64 = 1200;
/// The fog of midwinter and how much of it there is.
const FROST: [f32; 3] = [0.80, 0.90, 1.0];
const MOST_FROST: f32 = 0.12;

/// What the weather depends on today.
#[derive(Clone, Debug, PartialEq, Wire)]
pub struct SkyNews {
    /// Whether snow falls by the climate.
    pub is_on: bool,
    /// See `Moment::day_parts`.
    pub moment: [f32; 2],
    /// See `tint::shade`.
    pub shade: u8,
    pub snow_below: f32,
    pub altitude_from: f32,
    pub blocks_per_degree: f32,
    /// Dimensions without seasons.
    pub constant: Vec<String>,
    pub named: Vec<Named>,
    pub bands: Vec<Band>,
    pub otherwise: [f32; 3],
}

/// A biome with a climate of its own.
#[derive(Clone, Debug, PartialEq, Wire)]
pub struct Named {
    pub biome: String,
    pub climate: [f32; 3],
}

/// The climate of the biomes below a temperature of the game.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
pub struct Band {
    pub below: f32,
    pub climate: [f32; 3],
}

fn parts(profile: &Profile) -> [f32; 3] {
    [profile.mean, profile.season, profile.day]
}

fn profile([mean, season, day]: [f32; 3]) -> Profile {
    Profile { mean, season, day }
}

impl Climate {
    /// What the clients are to know now.
    pub(crate) fn sky_news(&mut self) -> SkyNews {
        let today = Cell::new([0.0; 2]);
        let look = |moment: &Moment| {
            today.set(moment.day_parts());
            0.0
        };
        let now = self.now;
        self.almanac.pieces(&self.journal, now, now + 1, look);
        let biomes = &self.tables.biomes;
        let named = biomes.named.iter().filter_map(|(biome, profile)| {
            Some(Named {
                biome: biome.clone(),
                climate: parts(profile.as_ref()?),
            })
        });
        let mut named: Vec<_> = named.collect();
        named.sort_by(|a, b| a.biome.cmp(&b.biome));
        let bands = biomes.by_temperature.iter();
        let bands = bands.map(|(below, profile)| Band {
            below: *below,
            climate: parts(profile),
        });
        SkyNews {
            is_on: data::settings().values.snow_cover,
            moment: today.get(),
            shade: tint::shade(self.journal.phase_at(now)),
            snow_below: self.tables.snow.snow_below,
            altitude_from: self.tables.constants.altitude_from,
            blocks_per_degree: self.tables.constants.blocks_per_degree,
            constant: self.tables.realms.constant().map(str::to_owned).collect(),
            named,
            bands: bands.collect(),
            otherwise: parts(&biomes.otherwise),
        }
    }
}

/// The news as the client uses them.
struct Known {
    is_on: bool,
    moment: Moment,
    shade: u8,
    snow_below: f32,
    constants: Constants,
    constant: Vec<String>,
    biomes: Biomes,
    /// The biome that was asked about last, with its temperature: mostly it is the next one too.
    last: Option<(String, f32, Profile)>,
}

impl From<SkyNews> for Known {
    fn from(news: SkyNews) -> Self {
        let named = news.named.into_iter();
        let bands = news.bands.into_iter();
        let otherwise = profile(news.otherwise);
        Known {
            is_on: news.is_on,
            moment: Moment::of_day(news.moment),
            shade: news.shade,
            snow_below: news.snow_below,
            constants: Constants {
                altitude_from: news.altitude_from,
                blocks_per_degree: news.blocks_per_degree,
                ..Constants::default()
            },
            constant: news.constant,
            biomes: Biomes {
                named: named
                    .map(|named| (named.biome, Some(profile(named.climate))))
                    .collect::<HashMap<_, _>>(),
                by_temperature: bands.map(|b| (b.below, profile(b.climate))).collect(),
                otherwise,
                fallback: otherwise,
            },
            last: None,
        }
    }
}

impl Known {
    fn profile(&mut self, biome: &str, temperature: f32) -> Profile {
        if let Some((last, its, profile)) = &self.last
            && last == biome
            && *its == temperature
        {
            return *profile;
        }
        let profile = self.biomes.own_profile(biome, temperature);
        self.last = Some((biome.to_owned(), temperature, profile));
        profile
    }

    fn has_seasons(&self, dimension: &str) -> bool {
        !self.constant.iter().any(|constant| constant == dimension)
    }

    fn sky(&mut self, dimension: &str, biome: &str, temperature: f32, y: i32) -> Option<Sky> {
        if !self.is_on || !self.has_seasons(dimension) {
            return None;
        }
        let place = Place {
            realm: Realm::Seasonal,
            profile: self.profile(biome, temperature),
            y: y as f32,
            depth_k: 0.0,
        };
        // What freezes and thaws is up to the server.
        Some(Sky {
            snows: self.moment.outdoor(&self.constants, &place) < self.snow_below,
            freezes: false,
            thaws: false,
            layers: 1,
        })
    }
}

/// When the colours of the world are changed, which draws all of it anew.
struct Painter {
    /// The shade in the colours now, `None` in it for those of the game. `None` if they were made
    /// anew by the game.
    painted: Option<Option<u8>>,
    tick: u64,
    /// When the next shade comes.
    due: Option<u64>,
    /// The tick of the last repaint.
    last: u64,
    delay: u64,
}

impl Painter {
    fn new(delay: u64) -> Self {
        Painter {
            painted: None,
            tick: 0,
            due: None,
            last: 0,
            delay,
        }
    }

    /// Whether to paint now. Only from one shade to the next there is time.
    fn tick(&mut self, wanted: Option<u8>) -> bool {
        self.tick += 1;
        if self.painted == Some(wanted) {
            self.due = None;
            return false;
        }
        if let (Some(Some(_)), Some(_)) = (self.painted, wanted) {
            let due = (self.tick + self.delay).max(self.last + SPREAD);
            let due = *self.due.get_or_insert(due);
            if self.tick < due {
                return false;
            }
        }
        self.painted = Some(wanted);
        self.last = self.tick;
        self.due = None;
        true
    }
}

struct Told {
    known: Option<Known>,
    painter: Painter,
}

/// What the server has told this client.
static TOLD: Mutex<Option<Told>> = Mutex::new(None);

fn told<R>(f: impl FnOnce(&mut Told) -> R) -> R {
    let mut told = TOLD.lock().unwrap_or_else(PoisonError::into_inner);
    f(told.get_or_insert_with(|| Told {
        known: None,
        painter: Painter::new(RandomState::new().hash_one(0) % SPREAD),
    }))
}

pub(crate) fn hear(news: SkyNews) {
    told(|told| told.known = Some(news.into()));
}

/// The client has left the server.
pub(crate) fn forget() {
    told(|told| {
        told.known = None;
        told.painter.painted = None;
    });
}

/// The game has read its colours again.
pub(crate) fn colours_lost() {
    told(|told| told.painter.painted = None);
}

/// Whether the client draws snow or rain. `temperature` is the game's for the biome. `None` leaves
/// it to the game.
pub fn sky(dimension: &str, biome: &str, temperature: f32, pos: [i32; 3]) -> Option<Sky> {
    told(|told| {
        let known = told.known.as_mut()?;
        known.sky(dimension, biome, temperature, pos[1])
    })
}

pub(crate) fn tick(host: &mut dyn ClientHost) {
    if level_of(host).is_none() {
        return;
    }
    let is_on = host.graphics_options().season_colors;
    let is_due = told(|told| {
        let shade = told.known.as_ref().map(|known| known.shade);
        told.painter.tick(shade.filter(|_| is_on))
    });
    if is_due {
        host.refresh_biome_colors();
    }
}

fn level_of(host: &dyn ClientHost) -> Option<LevelRef> {
    host.local_player()?.entity().level(host)
}

pub(crate) fn biome_colors(host: &dyn ClientHost, event: &mut BiomeColorsEvent<'_>) {
    let properties = level_of(host).and_then(|level| level.biome_properties(host, event.biome));
    let Some(properties) = properties else {
        return;
    };
    told(|told| {
        if let (Some(known), Some(Some(shade))) = (&mut told.known, told.painter.painted) {
            let profile = known.profile(event.biome, properties.temperature);
            paint(event.colors, shade, &profile);
        }
    });
}

fn paint(colors: &mut BiomeColors, shade: u8, profile: &Profile) {
    let (tint, strength) = (Tint::of(shade), tint::strength(profile));
    colors.grass = tint::mix(colors.grass, tint.grass, strength);
    colors.foliage = tint::mix(colors.foliage, tint.foliage, strength);
    colors.water = tint::mix(colors.water, tint.water, strength);
}

/// In winter the air is paler and colder.
pub(crate) fn fog(host: &dyn ClientHost, event: &mut ComputeFogColorEvent<'_>) {
    if event.fog_type != FogType::Atmospheric || !host.graphics_options().season_colors {
        return;
    }
    let winter = told(|told| Some(told.known.as_ref()?.moment.day_parts()[0]));
    let Some(winter) = winter.filter(|winter| *winter > 0.0) else {
        return;
    };
    let frost = || {
        let p = event.camera.map(|c| c.floor() as i32);
        let level = level_of(host)?;
        let light = level.brightness(host, LightLayer::Sky, p)?;
        let dimension = level.dimension().id(host)?;
        let biome = level.client_biome(host, p)?;
        let temperature = level.biome_properties(host, &biome)?.temperature;
        let strength = told(|told| {
            let known = told.known.as_mut()?;
            let has_seasons = known.has_seasons(dimension);
            has_seasons.then(|| tint::strength(&known.profile(&biome, temperature)))
        })?;
        Some(winter * strength * light as f32 / 15.0)
    };
    if let Some(share) = frost() {
        *event.rgb = frosted(*event.rgb, share * MOST_FROST);
    }
}

/// As bright as before: the nights stay dark.
fn frosted(rgb: [f32; 3], share: f32) -> [f32; 3] {
    let bright = rgb.into_iter().fold(0.0, f32::max);
    std::array::from_fn(|i| rgb[i] + (FROST[i] * bright - rgb[i]) * share)
}

#[cfg(test)]
mod tests;
