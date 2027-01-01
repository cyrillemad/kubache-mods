//! The wires a client knows of, and their form in the mesh of each chunk section. That mesh never
//! changes with a signal: see `glow`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};

use circuit_rules::geometry::{Pos, Side, Slot, edge};
use circuit_rules::graph::Part;
use circuit_rules::wire::Wire;
use mod_api::{
    ClientHost, Direction, Identifier, LightLayer, RegisterSpriteSourcesEvent, SectionGeometry,
    SectionGeometryContext, SectionQuad, SpriteSourceOutput,
};

use crate::net::{GONE, Look, Looks, Strengths};
use crate::parts::{WIRES, height, item_id, wire};
use crate::shape::{Form, Quad, quads};
use crate::world::direction;

/// The sections marked for a new mesh since the start, for `/circuits_debug info`.
pub static MARKED: AtomicU64 = AtomicU64::new(0);

/// A chunk section, in chunks.
pub type Section = [i32; 3];

#[derive(Default)]
pub struct Client {
    dimension: String,
    wires: HashMap<Section, BTreeMap<(Pos, Slot), Look>>,
    /// Where the strength of each source is in `strengths`.
    places: HashMap<u32, u32>,
    pub strengths: Vec<u32>,
    /// The first and the last of `strengths` that the graphics card does not have yet.
    pub moved: Option<(usize, usize)>,
    dirty: BTreeSet<Section>,
    /// Sections whose glow has to be built again.
    pub dull: BTreeSet<Section>,
}

static CLIENT: Mutex<Option<Client>> = Mutex::new(None);

/// A rectangle of a section's mesh.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Drawn {
    block: Pos,
    wire: u8,
    /// In blocks from the lowest corner of the section.
    corners: [[f32; 3]; 4],
    pixels: [[f32; 2]; 4],
    side: Side,
}

/// What the threads that build meshes read.
static DRAWN: RwLock<Option<HashMap<Section, Arc<Vec<Drawn>>>>> = RwLock::new(None);

fn lock() -> MutexGuard<'static, Option<Client>> {
    CLIENT.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn with<R>(f: impl FnOnce(&mut Client) -> R) -> R {
    f(lock().get_or_insert_default())
}

/// A later server may have more wires.
fn known_wire(number: u8) -> Option<Wire> {
    let number = usize::from(number);
    (number < WIRES).then(|| wire(number))
}

pub fn section(pos: Pos) -> Section {
    pos.map(|c| c >> 4)
}

pub fn hear_looks(looks: Looks) {
    with(|client| client.hear_looks(looks));
}

pub fn hear_strengths(strengths: &Strengths) {
    with(|client| client.hear_strengths(strengths));
}

/// The world is closed.
pub fn close() {
    with(|client| client.enter(String::new()));
}

impl Client {
    /// Forgets the wires of the dimension before.
    fn enter(&mut self, dimension: String) {
        let old = std::mem::replace(
            self,
            Client {
                dimension,
                ..Client::default()
            },
        );
        self.dull = old
            .wires
            .keys()
            .copied()
            .chain(old.dull)
            .chain(old.dirty)
            .collect();
        self.dirty = self.dull.clone();
    }

    fn hear_looks(&mut self, looks: Looks) {
        if looks.dimension != self.dimension {
            if looks.looks.is_empty() {
                return;
            }
            self.enter(looks.dimension);
        }
        if looks.is_whole {
            let [x, z] = looks.chunk;
            let here = self.wires.keys().filter(|s| s[0] == x && s[2] == z);
            for section in here.copied().collect::<Vec<_>>() {
                for (at, look) in self.wires.remove(&section).unwrap_or_default() {
                    self.touch(at, &look);
                }
            }
        }
        for look in looks.looks {
            let Some(at) = look.at(looks.chunk) else {
                continue;
            };
            self.touch(at, &look);
            let wires = self.wires.entry(section(at.0)).or_default();
            let old = if look.wire == GONE {
                wires.remove(&at)
            } else {
                wires.insert(at, look)
            };
            if let Some(old) = old {
                self.touch(at, &old);
            }
        }
    }

    /// Marks the sections where a wire is seen: round an outer corner it may reach into another.
    fn touch(&mut self, (pos, slot): (Pos, Slot), look: &Look) {
        self.dirty.insert(section(pos));
        if let Slot::Face(face) = slot {
            let round = (0..4).filter(|r| look.arms >> (r + 4) & 1 == 1);
            self.dirty
                .extend(round.map(|r| section(edge(face, r).step(pos))));
        }
    }

    fn hear_strengths(&mut self, strengths: &Strengths) {
        if strengths.dimension != self.dimension {
            self.enter(strengths.dimension.clone());
        }
        for source in &strengths.sources {
            let place = self.place(source.id) as usize;
            self.strengths[place] = source.value.into();
            self.mark(place);
        }
    }

    /// The graphics card does not have the strength at `place` yet.
    fn mark(&mut self, place: usize) {
        let (first, last) = self.moved.unwrap_or((place, place));
        self.moved = Some((first.min(place), last.max(place)));
    }

    /// Where the strength of this source is.
    fn place(&mut self, source: u32) -> u32 {
        if let Some(place) = self.places.get(&source) {
            return *place;
        }
        // The buffer may still have a number of the dimension before.
        let place = self.strengths.len();
        self.strengths.push(0);
        self.mark(place);
        self.places.insert(source, place as u32);
        place as u32
    }

    /// The sources of a wire as the shader reads them.
    pub fn pairs(&mut self, look: &Look) -> Vec<u32> {
        let sources = look.sources.iter();
        sources
            .map(|s| self.place(s.id) << 8 | u32::from(s.value))
            .collect()
    }

    fn form(&self, (pos, slot): (Pos, Slot), look: &Look) -> Option<Form> {
        let Slot::Face(face) = slot else {
            return None;
        };
        let wires = self.wires.get(&section(pos))?;
        let round = look.arms >> 4;
        let inside = std::array::from_fn(|r| {
            let is_open = (look.arms & !round) >> r & 1 == 1;
            let other = wires.get(&(pos, Slot::Face(edge(face, r as u8))));
            let other = other.filter(|_| is_open)?;
            Some((height(Part::Wire(known_wire(other.wire)?)) * 16.0) as f32)
        });
        Some(Form {
            face,
            wire: known_wire(look.wire)?,
            arms: look.arms & 15,
            round,
            inside,
        })
    }

    /// The rectangles of the wires seen in a section, each with its block and its look.
    pub fn quads(&self, of: Section, is_glow: bool) -> Vec<(Pos, &Look, Quad)> {
        let mut all = Vec::new();
        let beside = Side::ALL.map(|side| side.step(of));
        for (n, from) in [of].into_iter().chain(beside).enumerate() {
            for (at, look) in self.wires.get(&from).into_iter().flatten() {
                if n > 0 && look.arms >> 4 == 0 {
                    continue;
                }
                let Some(form) = self.form(*at, look) else {
                    continue;
                };
                let here = quads(&form, is_glow).into_iter().filter(|quad| {
                    let block = quad.beyond.map_or(at.0, |side| side.step(at.0));
                    section(block) == of
                });
                all.extend(here.map(|quad| (at.0, look, quad)));
            }
        }
        all
    }

    fn drawn(&self, of: Section) -> Vec<Drawn> {
        let quads = self.quads(of, false).into_iter();
        let drawn = quads.map(|(block, look, quad)| Drawn {
            block,
            wire: look.wire,
            corners: quad.corners.map(|corner| {
                std::array::from_fn(|i| (block[i] - of[i] * 16) as f32 + corner[i] / 16.0)
            }),
            pixels: quad.pixels,
            side: quad.side,
        });
        drawn.collect()
    }
}

/// Gives the sections where a wire has another form to the game to be meshed again.
pub fn tick(host: &mut dyn ClientHost) {
    let changed = with(|client| {
        let mut changed = Vec::new();
        for section in std::mem::take(&mut client.dirty) {
            client.dull.insert(section);
            let new = client.drawn(section);
            let mut drawn = DRAWN.write().unwrap_or_else(PoisonError::into_inner);
            let drawn = drawn.get_or_insert_default();
            if drawn.get(&section).map_or(&[][..], |old| &old[..]) != &new[..] {
                changed.push(section);
                if new.is_empty() {
                    drawn.remove(&section);
                } else {
                    drawn.insert(section, Arc::new(new));
                }
            }
        }
        changed
    });
    for section in changed {
        // One that is not loaded yet asks for its wires when it is.
        if host.set_section_dirty(section, false) {
            MARKED.fetch_add(1, Ordering::Relaxed);
        }
    }
}

fn sprites() -> impl Iterator<Item = String> {
    let ids = (0..WIRES).map(|n| item_id(Part::Wire(wire(n))));
    ids.map(|id| id.replacen(':', ":block/wire/", 1))
}

/// The block atlas has only the textures that a model names, and those of a mod's own source.
pub fn register_sprites(event: &mut RegisterSpriteSourcesEvent<'_>) {
    let Ok(id) = Identifier::parse("kubache_circuits:wires") else {
        return;
    };
    event.register(id, |_| {
        let sprites = sprites().filter_map(|sprite| Identifier::parse(&sprite).ok());
        let sprites = sprites.map(|sprite| SpriteSourceOutput::Texture {
            texture: sprite.clone(),
            sprite,
        });
        Ok(sprites.collect())
    });
}

/// Adds the wires to the meshes of the sections.
pub struct Wires {
    sprites: Vec<String>,
}

impl Wires {
    pub fn new() -> Self {
        Wires {
            sprites: sprites().collect(),
        }
    }
}

impl SectionGeometry for Wires {
    fn add(&self, origin: [i32; 3], context: &mut dyn SectionGeometryContext) {
        let drawn = DRAWN.read().unwrap_or_else(PoisonError::into_inner);
        let Some(drawn) = drawn
            .as_ref()
            .and_then(|all| all.get(&section(origin)).cloned())
        else {
            return;
        };
        let mut lit: Option<(Pos, [u8; 2])> = None;
        for quad in drawn.iter() {
            let light = match lit {
                Some((block, light)) if block == quad.block => light,
                _ => [LightLayer::Sky, LightLayer::Block]
                    .map(|layer| context.level().brightness(layer, quad.block).clamp(0, 15) as u8),
            };
            lit = Some((quad.block, light));
            let side: Direction = direction(quad.side);
            let shade = (context.level().shade(side) * 255.0) as u32;
            let Some(sprite) = self.sprites.get(usize::from(quad.wire)) else {
                continue;
            };
            let is_added = context.add(
                sprite,
                SectionQuad {
                    positions: quad.corners,
                    uvs: quad.pixels.map(|pixel| pixel.map(|c| c / 16.0)),
                    color: 0xFF00_0000 | shade << 16 | shade << 8 | shade,
                    light,
                    translucent: false,
                },
            );
            if !is_added {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::Source;

    fn look(x: i32, arms: u8) -> Look {
        Look {
            y: 64,
            place: (x << 8) as u16,
            wire: 0,
            arms,
            sources: vec![Source { id: 77, value: 3 }],
        }
    }

    fn looks(dimension: &str, is_whole: bool, looks: Vec<Look>) -> Looks {
        Looks {
            dimension: dimension.to_owned(),
            chunk: [0, 0],
            is_whole,
            looks,
        }
    }

    const HERE: Section = [0, 4, 0];

    #[test]
    fn a_new_source_does_not_change_the_mesh() {
        let mut client = Client::default();
        client.hear_looks(looks("a:one", true, vec![look(3, 5)]));
        let before = client.drawn(HERE);
        assert!(!before.is_empty());
        let mut other = look(3, 5);
        other.sources[0].value = 9;
        client.hear_looks(looks("a:one", false, vec![other]));
        assert_eq!(client.drawn(HERE), before);
        assert_eq!(client.pairs(&look(3, 5)), [3]);
    }

    #[test]
    fn another_dimension_and_a_gone_chunk_leave_nothing() {
        let mut client = Client::default();
        client.hear_looks(looks("a:one", true, vec![look(3, 5)]));
        // Late news of a dimension the player has left.
        client.hear_looks(looks("a:two", true, Vec::new()));
        assert_eq!(client.wires[&HERE].len(), 1);
        client.hear_looks(looks("a:one", true, Vec::new()));
        assert!(client.drawn(HERE).is_empty());
        client.hear_looks(looks("a:one", true, vec![look(3, 5)]));
        client.dirty.clear();
        let strengths = Strengths {
            dimension: "a:two".to_owned(),
            sources: vec![Source { id: 1, value: 255 }],
        };
        client.hear_strengths(&strengths);
        assert!(client.wires.is_empty());
        assert!(client.dirty.contains(&HERE));
        assert_eq!(client.strengths, [255]);
    }

    #[test]
    fn a_corner_at_the_edge_of_a_section_is_drawn_in_the_next() {
        let mut client = Client::default();
        let east = circuit_rules::geometry::edge_towards(Side::Down, Side::East).unwrap();
        let arms = 1 << east | 1 << (east + 4);
        client.hear_looks(looks("a:one", true, vec![look(15, arms)]));
        let beside = [1, 4, 0];
        assert!(client.dirty.contains(&beside));
        let corner = client.drawn(beside);
        assert!(!corner.is_empty());
        for quad in corner.iter().chain(&client.drawn(HERE)) {
            let corners = quad.corners.as_flattened();
            assert!(corners.iter().all(|c| (0.0..=16.0).contains(c)), "{quad:?}");
        }
    }

    #[test]
    fn every_wire_has_its_textures() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let root = root.join("../../mods/circuits/assets/kubache_circuits/textures");
        for sprite in Wires::new().sprites {
            let (_, path) = sprite.split_once(':').unwrap();
            let name = path.rsplit('/').next().unwrap();
            assert!(root.join(format!("{path}.png")).exists(), "{path}");
            assert!(root.join(format!("item/{name}.png")).exists(), "{name}");
        }
    }

    #[test]
    fn a_source_without_a_strength_is_dark_on_the_graphics_card_too() {
        let mut client = Client::default();
        client.pairs(&look(3, 5));
        assert_eq!(client.moved, Some((0, 0)));
    }

    #[test]
    fn a_chunk_emptied_just_before_another_dimension_is_drawn_again() {
        let mut client = Client::default();
        client.hear_looks(looks("a:one", true, vec![look(3, 5)]));
        client.dirty.clear();
        // The player leaves: the chunk goes, and the next dimension comes in the same frame.
        client.hear_looks(looks("a:one", true, Vec::new()));
        client.enter("a:two".to_owned());
        assert!(client.dirty.contains(&HERE) && client.dull.contains(&HERE));
    }
}
