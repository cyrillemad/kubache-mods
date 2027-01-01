//! What the server tells its clients of the wires: where they are, which sources each of them
//! hears and how far off, and, whenever it changes, how strong a source is. The brightness of a
//! wire is worked out on the graphics card of each client. A gate is its own source, and the
//! strength of that is its `plate::lamps`.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::OnceLock;

use circuit_rules::gate::Gate;
use circuit_rules::geometry::{Place, Pos, Slot};
use circuit_rules::graph::Part;
use circuit_rules::net::SourceId;
use mod_api::{PayloadId, Registrar, ServerHost, ToClient, Wire};

use crate::look;
use crate::parts::{PARTS, number, part};
use crate::place::{reach, slots};
use crate::plate;
use crate::state::{self, State};

const VERSION: &str = "2";
/// One packet has no more wires than this; the game refuses packets over a megabyte.
const MOST: usize = 4000;
/// Marks the number of a gate, or of a wire with too many sources to name: it is its own source.
const READY: u32 = 1 << 31;
/// The `wire` of a place that is empty now.
pub const GONE: u8 = u8::MAX;

/// A source and how far it is, or how strong.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
pub struct Source {
    pub id: u32,
    pub value: u8,
}

/// A wire or a gate as a client draws it.
#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct Look {
    pub y: i32,
    /// x and z in the chunk and the place in the block: `x << 8 | z << 4 | slot`.
    pub place: u16,
    /// By the number of `parts::part`, or `GONE`.
    pub wire: u8,
    /// Of a wire, the edges it reaches to, and in the upper half those where it goes round a
    /// corner. Of a gate `turn | mode << 2`.
    pub arms: u8,
    pub sources: Vec<Source>,
}

impl Look {
    fn gone(at: Place) -> Look {
        let [x, y, z] = at.pos;
        let slot = slots().position(|slot| slot == at.slot).unwrap_or(6);
        Look {
            y,
            place: ((x & 15) << 8 | (z & 15) << 4) as u16 | slot as u16,
            wire: GONE,
            arms: 0,
            sources: Vec::new(),
        }
    }

    pub fn at(&self, chunk: [i32; 2]) -> Option<(Pos, Slot)> {
        let place = i32::from(self.place);
        let pos = [
            chunk[0] * 16 + (place >> 8 & 15),
            self.y,
            chunk[1] * 16 + (place >> 4 & 15),
        ];
        Some((pos, slots().nth(place as usize & 15)?))
    }
}

/// The part that a look shows, and the edges where it goes round a corner. `None`: it is gone, or
/// this client does not know it: a later server may have more.
pub fn part_of(look: &Look) -> Option<(Part, u8)> {
    let number = usize::from(look.wire);
    match (number < PARTS).then(|| part(number))? {
        wire @ Part::Wire(_) => Some((wire, look.arms >> 4)),
        Part::Gate(gate) => {
            let (turn, mode) = (look.arms & 3, look.arms >> 2);
            let gate = Gate { turn, mode, ..gate };
            (mode < gate.modes()).then_some((Part::Gate(gate), 0))
        }
    }
}

/// Parts of one chunk. `is_whole`: it has no others.
#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct Looks {
    pub dimension: String,
    pub chunk: [i32; 2],
    pub is_whole: bool,
    pub looks: Vec<Look>,
}

#[derive(Clone, Debug, PartialEq, Eq, Wire)]
pub struct Strengths {
    pub dimension: String,
    pub sources: Vec<Source>,
}

struct Channels {
    looks: ToClient<Looks>,
    strengths: ToClient<Strengths>,
}

static CHANNELS: OnceLock<Channels> = OnceLock::new();

pub fn register(registrar: &mut dyn Registrar) {
    let mut payloads = registrar.payload_handlers();
    let mut view = payloads.registrar(VERSION).optional();
    let looks = PayloadId("kubache_circuits:looks".into());
    let looks = view.play_to_client_typed::<Looks>(looks, |looks, _| {
        look::hear_looks(looks);
        Ok(())
    });
    let strengths = PayloadId("kubache_circuits:strengths".into());
    let strengths = view.play_to_client_typed::<Strengths>(strengths, |strengths, _| {
        look::hear_strengths(&strengths);
        Ok(())
    });
    let _ = CHANNELS.set(Channels { looks, strengths });
}

/// What the clients were told of the wires.
#[derive(Default)]
pub struct Told {
    /// Only of chunks that somebody sees.
    looks: HashMap<Place, Look>,
    /// The parts that are their own source: its number and its strength.
    ready: HashMap<Place, (u32, u8)>,
    free: Vec<u32>,
}

/// A player, and what their client knows.
#[derive(Default)]
struct Viewer {
    /// The one they are in: the numbers of the sources are its own.
    dimension: String,
    chunks: HashSet<[i32; 2]>,
    /// Chunks that they see since the last tick.
    fresh: BTreeSet<[i32; 2]>,
    sources: HashSet<u32>,
}

thread_local! {
    static VIEWERS: RefCell<HashMap<u128, Viewer>> = RefCell::default();
}

#[derive(Debug, PartialEq, Eq)]
enum Message {
    Looks(Looks),
    Strengths(Strengths),
}

pub fn chunk_sent(player: u128, dimension: &str, chunk: [i32; 2]) {
    VIEWERS.with_borrow_mut(|viewers| {
        let viewer = viewers.entry(player).or_default();
        // A new dimension: the client has forgotten the last one.
        if viewer.dimension != dimension {
            *viewer = Viewer {
                dimension: dimension.to_owned(),
                ..Viewer::default()
            };
        }
        viewer.chunks.insert(chunk);
        viewer.fresh.insert(chunk);
    });
}

/// A client throws a chunk away by itself when it loads another dimension.
pub fn chunk_unwatched(host: &mut dyn ServerHost, player: u128, dimension: &str, chunk: [i32; 2]) {
    VIEWERS.with_borrow_mut(|viewers| {
        let viewer = viewers.get_mut(&player);
        if let Some(viewer) = viewer.filter(|viewer| viewer.dimension == dimension) {
            viewer.chunks.remove(&chunk);
            viewer.fresh.remove(&chunk);
        }
    });
    let has_wires = state::with(|state| {
        let dim = state.dimensions.number(dimension);
        state.graph(dim).places_in(chunk).next().is_some()
    });
    if has_wires == Some(true) {
        let looks = Looks {
            dimension: dimension.to_owned(),
            chunk,
            is_whole: true,
            looks: Vec::new(),
        };
        send(host, [(player, Message::Looks(looks))]);
    }
}

pub fn logged_out(player: u128) {
    VIEWERS.with_borrow_mut(|viewers| viewers.remove(&player));
}

pub fn close() {
    VIEWERS.take();
}

/// Tells the players what is new, at the end of a server tick.
pub fn tick(host: &mut dyn ServerHost) {
    let news = state::with(|state| VIEWERS.with_borrow_mut(|viewers| news(state, viewers)));
    send(host, news.into_iter().flatten());
}

fn send(host: &mut dyn ServerHost, news: impl IntoIterator<Item = (u128, Message)>) {
    let Some(channels) = CHANNELS.get() else {
        return;
    };
    let mut news = news.into_iter().peekable();
    if news.peek().is_none() {
        return;
    }
    let players = host.players().server_players();
    for (uuid, message) in news {
        let Some(player) = players.iter().find(|player| player.uuid() == uuid) else {
            continue;
        };
        // Refused by a client without the mod, which sees no wires and can play all the same.
        let _ = match message {
            Message::Looks(looks) => channels.looks.send(host, *player, &looks),
            Message::Strengths(strengths) => channels.strengths.send(host, *player, &strengths),
        };
    }
}

/// The strength of the part at `at` as its own source.
fn own_strength(state: &mut State, at: Place) -> u8 {
    let graph = state.graph(at.dim);
    match graph.part(at) {
        Some(Part::Gate(gate)) => plate::lamps(*gate, graph.inputs_on(at), graph.is_lit(at)),
        _ => graph.signal(at),
    }
}

/// How the part at `at` is drawn. Gives it a number if it is its own source.
fn look_at(state: &mut State, at: Place) -> Option<Look> {
    let part = *state.graph(at.dim).part(at)?;
    let arms = match part {
        Part::Gate(gate) => gate.turn | gate.mode << 2,
        Part::Wire(_) => {
            let (arms, round) = reach(state, at);
            arms | round << 4
        }
    };
    let pairs = match part {
        Part::Gate(_) => None,
        Part::Wire(_) => state.graph(at.dim).pairs(at),
    };
    let pairs = pairs.map(|pairs| {
        let pairs = pairs.iter();
        let pairs = pairs.map(|(SourceId(id), value)| Source {
            id: *id,
            value: *value,
        });
        pairs.collect()
    });
    let sources = match pairs {
        Some(pairs) => {
            forget_ready(&mut state.told, at);
            pairs
        }
        None => {
            let strength = own_strength(state, at);
            let told = &mut state.told;
            let next = told.ready.len() as u32;
            let (id, _) = told.ready.entry(at).or_insert_with(|| {
                let id = told.free.pop().unwrap_or(READY | next);
                (id, strength)
            });
            vec![Source { id: *id, value: 0 }]
        }
    };
    Some(Look {
        wire: number(part) as u8,
        arms,
        sources,
        ..Look::gone(at)
    })
}

fn forget_ready(told: &mut Told, at: Place) {
    if let Some((id, _)) = told.ready.remove(&at) {
        told.free.push(id);
    }
}

fn news(state: &mut State, viewers: &mut HashMap<u128, Viewer>) -> Vec<(u128, Message)> {
    let mut all = Vec::new();
    let dims: Vec<u16> = state.graphs().map(|(dim, _)| dim).collect();
    for dim in dims {
        let Some(dimension) = state.dimensions.id(dim).map(str::to_owned) else {
            continue;
        };
        let seen: HashSet<[i32; 2]> = viewers
            .values()
            .filter(|viewer| viewer.dimension == dimension)
            .flat_map(|viewer| viewer.chunks.iter().copied())
            .collect();
        let mut places = state.graph(dim).take_redrawn();
        places.extend(state.graph(dim).take_moved_gates());
        let asked = std::mem::take(&mut state.looks);
        let (mine, others) = asked.into_iter().partition(|at| at.dim == dim);
        state.looks = others;
        places.extend::<BTreeSet<Place>>(mine);
        let strengths = state.graph(dim).take_strengths();
        let mut strengths: BTreeMap<u32, u8> =
            strengths.into_iter().map(|(id, s)| (id.0, s)).collect();
        // What differs from what the clients know.
        let mut changed: BTreeMap<[i32; 2], Vec<Look>> = BTreeMap::new();
        for at in places {
            let chunk = [at.pos[0] >> 4, at.pos[2] >> 4];
            if !seen.contains(&chunk) {
                state.told.looks.remove(&at);
                forget_ready(&mut state.told, at);
                continue;
            }
            let look = look_at(state, at);
            let strength = own_strength(state, at);
            if let Some((id, known)) = state.told.ready.get_mut(&at) {
                *known = strength;
                strengths.insert(*id, strength);
            }
            let known = match &look {
                Some(look) => state.told.looks.insert(at, look.clone()),
                None => {
                    forget_ready(&mut state.told, at);
                    state.told.looks.remove(&at)
                }
            };
            if known != look {
                let look = look.unwrap_or_else(|| Look::gone(at));
                changed.entry(chunk).or_default().push(look);
            }
        }
        let here = viewers.iter_mut();
        for (player, viewer) in here.filter(|(_, viewer)| viewer.dimension == dimension) {
            let mut looks: Vec<(bool, [i32; 2], Vec<Look>)> = Vec::new();
            for chunk in std::mem::take(&mut viewer.fresh) {
                let places: Vec<_> = state.graph(dim).places_in(chunk).collect();
                let whole: Vec<_> = places
                    .into_iter()
                    .filter_map(|at| look_at(state, at))
                    .collect();
                if !whole.is_empty() {
                    looks.push((true, chunk, whole));
                }
            }
            for (chunk, changed) in &changed {
                let is_seen = viewer.chunks.contains(chunk);
                if is_seen && !looks.iter().any(|(_, fresh, _)| fresh == chunk) {
                    looks.push((false, *chunk, changed.clone()));
                }
            }
            // The strengths that this client does not know: of a source it hears of for the first
            // time, and of any in a chunk that it did not see, whose number may be another's now.
            let mut new = BTreeSet::new();
            for (is_whole, _, looks) in &looks {
                for source in looks.iter().flat_map(|look| &look.sources) {
                    if viewer.sources.insert(source.id) || *is_whole {
                        new.insert(source.id);
                    }
                }
            }
            let ready: HashMap<u32, u8> = match new.last() {
                Some(id) if id & READY != 0 => state.told.ready.values().copied().collect(),
                _ => HashMap::new(),
            };
            let graph = state.graph(dim);
            let strength = |id: u32| match ready.get(&id) {
                Some(strength) => *strength,
                None => graph.strength(SourceId(id)),
            };
            let mut mine: BTreeMap<u32, u8> =
                new.into_iter().map(|id| (id, strength(id))).collect();
            let known = strengths
                .iter()
                .filter(|(id, _)| viewer.sources.contains(id));
            mine.extend(known.map(|(id, strength)| (*id, *strength)));
            if !mine.is_empty() {
                let sources = mine.into_iter().map(|(id, value)| Source { id, value });
                let strengths = Strengths {
                    dimension: dimension.clone(),
                    sources: sources.collect(),
                };
                all.push((*player, Message::Strengths(strengths)));
            }
            for (is_whole, chunk, looks) in looks {
                for (n, looks) in looks.chunks(MOST).enumerate() {
                    let looks = Looks {
                        dimension: dimension.clone(),
                        chunk,
                        is_whole: is_whole && n == 0,
                        looks: looks.to_vec(),
                    };
                    all.push((*player, Message::Looks(looks)));
                }
            }
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use circuit_rules::gate::Gate;
    use circuit_rules::geometry::Side;
    use circuit_rules::graph::Surroundings;
    use circuit_rules::net::Port;
    use circuit_rules::wire::Wire as Kind;
    use mod_api::wire::{Reader, Writer};

    use super::*;

    struct Open;
    impl Surroundings for Open {
        fn is_open(&self, _: u16, _: Pos) -> Option<bool> {
            Some(true)
        }
    }

    const PLAYER: u128 = 7;

    fn at(x: i32, z: i32) -> Place {
        Place {
            dim: 0,
            pos: [x, 64, z],
            slot: Slot::Face(Side::Down),
        }
    }

    fn lay(state: &mut State, at: Place, wire: Option<Kind>) {
        state.graph(0).set_part(at, wire.map(Part::Wire), &Open);
        state.looks.insert(at);
    }

    fn input(state: &mut State, at: Place, strength: u8) {
        state.graph(0).set_input(Port { at, edge: None }, strength);
    }

    fn line(n: i32) -> State {
        let mut state = State::default();
        state.dimensions.number("a:one");
        for x in 0..n {
            lay(&mut state, at(x, 0), Some(Kind::RedAlloy));
        }
        state
    }

    /// Sees `chunks` chunks along x from 0.
    fn viewer(chunks: i32) -> HashMap<u128, Viewer> {
        let chunks: Vec<_> = (0..chunks).map(|x| [x, 0]).collect();
        let viewer = Viewer {
            dimension: "a:one".to_owned(),
            chunks: chunks.iter().copied().collect(),
            fresh: chunks.into_iter().collect(),
            sources: HashSet::new(),
        };
        HashMap::from([(PLAYER, viewer)])
    }

    /// What a client knows after these messages, and the signals the shader works out of it.
    #[derive(Default)]
    struct Client {
        looks: HashMap<(Pos, Slot), Look>,
        strengths: HashMap<u32, u8>,
    }

    impl Client {
        fn hear(&mut self, news: &[(u128, Message)]) {
            for (_, message) in news {
                match message {
                    Message::Strengths(news) => {
                        let sources = news.sources.iter().map(|s| (s.id, s.value));
                        self.strengths.extend(sources);
                    }
                    Message::Looks(news) => {
                        for look in &news.looks {
                            let at = look.at(news.chunk).unwrap();
                            if look.wire == GONE {
                                self.looks.remove(&at);
                            } else {
                                self.looks.insert(at, look.clone());
                            }
                        }
                    }
                }
            }
        }

        fn signal(&self, at: Place) -> u8 {
            let look = &self.looks[&(at.pos, at.slot)];
            let signals = look.sources.iter();
            let signals = signals.map(|s| self.strengths[&s.id].saturating_sub(s.value));
            signals.max().unwrap_or(0)
        }
    }

    /// Wires at random, a few or a lot of inputs, everything changing: a client that only hears
    /// what is new has the same signals as the core.
    #[test]
    fn glow_formula_matches_the_core() {
        let mut dice = 12345u32;
        let mut roll = |n: u32| {
            dice = dice.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (dice >> 16) % n
        };
        for world in 0..20 {
            let mut state = line(0);
            let mut viewers = viewer(2);
            let mut client = Client::default();
            let inputs = if world % 2 == 0 { 3 } else { 60 };
            for now in 0..50 {
                for _ in 0..8 {
                    let at = at(roll(24) as i32, roll(5) as i32);
                    lay(&mut state, at, (roll(5) > 0).then_some(Kind::RedAlloy));
                }
                for _ in 0..inputs / 3 {
                    let at = at(roll(24) as i32, roll(5) as i32);
                    input(&mut state, at, roll(256) as u8);
                }
                state.graph(0).run(now);
                client.hear(&news(&mut state, &mut viewers));
                let places: Vec<_> = state.graph(0).places().collect();
                assert_eq!(client.looks.len(), places.len());
                for at in places {
                    assert_eq!(client.signal(at), state.graph(0).signal(at), "{at:?}");
                }
            }
        }
    }

    #[test]
    fn over_sixteen_sources_send_the_ready_signal() {
        let mut state = line(20);
        for x in 0..20 {
            input(&mut state, at(x, 0), 100 + x as u8);
        }
        state.graph(0).run(1);
        let mut client = Client::default();
        let mut viewers = viewer(2);
        client.hear(&news(&mut state, &mut viewers));
        assert!(client.looks.values().all(|look| look.sources.len() == 1));
        assert_eq!(client.signal(at(5, 0)), state.graph(0).signal(at(5, 0)));
        // One more change sends numbers, and no wire again.
        input(&mut state, at(0, 0), 255);
        state.graph(0).run(2);
        let news = news(&mut state, &mut viewers);
        assert!(matches!(news[..], [(PLAYER, Message::Strengths(_))]));
        client.hear(&news);
        assert_eq!(client.signal(at(5, 0)), 250);
    }

    #[test]
    fn a_flip_sends_one_source() {
        let mut state = line(1000);
        input(&mut state, at(0, 0), 255);
        state.graph(0).run(1);
        let mut viewers = viewer(63);
        news(&mut state, &mut viewers);
        input(&mut state, at(0, 0), 0);
        state.graph(0).run(2);
        let news = news(&mut state, &mut viewers);
        let [(PLAYER, Message::Strengths(strengths))] = &news[..] else {
            panic!("{news:?}");
        };
        assert_eq!(strengths.sources.len(), 1);
        assert_eq!(strengths.sources[0].value, 0);
    }

    fn bytes(value: &impl mod_api::wire::Wire) -> Vec<u8> {
        let mut out = Writer::new();
        value.put(&mut out);
        out.into_bytes()
    }

    #[test]
    fn packets_survive_their_bytes() {
        let mut state = line(3);
        input(&mut state, at(0, 0), 9);
        state.graph(0).run(1);
        for (_, message) in news(&mut state, &mut viewer(1)) {
            match message {
                Message::Looks(looks) => {
                    let bytes = bytes(&looks);
                    assert_eq!(Reader::decode::<Looks>(&bytes).unwrap(), looks);
                }
                Message::Strengths(strengths) => {
                    let bytes = bytes(&strengths);
                    assert_eq!(Reader::decode::<Strengths>(&bytes).unwrap(), strengths);
                }
            }
        }
        let place = Place {
            dim: 0,
            pos: [-1, -60, -16],
            slot: Slot::Face(Side::East),
        };
        assert_eq!(
            Look::gone(place).at([-1, -1]),
            Some((place.pos, place.slot))
        );
    }

    #[test]
    fn a_player_out_of_sight_is_told_nothing() {
        let mut state = line(3);
        // Sees the chunk beside the wires.
        let mut viewers = viewer(2);
        let viewer = viewers.get_mut(&PLAYER).unwrap();
        viewer.chunks.retain(|chunk| chunk[0] == 1);
        viewer.fresh.retain(|chunk| chunk[0] == 1);
        input(&mut state, at(0, 0), 255);
        state.graph(0).run(1);
        assert_eq!(news(&mut state, &mut viewers), []);
        input(&mut state, at(0, 0), 100);
        state.graph(0).run(2);
        assert_eq!(news(&mut state, &mut viewers), []);
        // They come near.
        let viewer = viewers.get_mut(&PLAYER).unwrap();
        viewer.chunks.insert([0, 0]);
        viewer.fresh.insert([0, 0]);
        let mut client = Client::default();
        client.hear(&news(&mut state, &mut viewers));
        assert_eq!(client.signal(at(2, 0)), 98);
    }

    #[test]
    fn another_dimension_is_not_told_of() {
        let mut state = line(3);
        input(&mut state, at(0, 0), 255);
        state.graph(0).run(1);
        let mut viewers = viewer(1);
        news(&mut state, &mut viewers);
        let dim = state.dimensions.number("a:two");
        let there = Place { dim, ..at(0, 0) };
        state
            .graph(dim)
            .set_part(there, Some(Part::Wire(Kind::RedAlloy)), &Open);
        state.graph(dim).set_input(
            Port {
                at: there,
                edge: None,
            },
            200,
        );
        state.graph(dim).run(2);
        let news = news(&mut state, &mut viewers);
        assert_eq!(news, [], "told a player who is not there");
    }

    #[test]
    fn a_new_dimension_brings_its_strengths() {
        let mut state = line(3);
        input(&mut state, at(0, 0), 255);
        state.graph(0).run(1);
        let dim = state.dimensions.number("a:two");
        let there = Place { dim, ..at(0, 0) };
        state
            .graph(dim)
            .set_part(there, Some(Part::Wire(Kind::RedAlloy)), &Open);
        state.graph(dim).set_input(
            Port {
                at: there,
                edge: None,
            },
            200,
        );
        state.graph(dim).run(1);
        chunk_sent(PLAYER, "a:one", [0, 0]);
        VIEWERS.with_borrow_mut(|v| news(&mut state, v));
        // As chunk_unwatched does, then the first chunk of the next level.
        VIEWERS.with_borrow_mut(|v| {
            let v = v.get_mut(&PLAYER).unwrap();
            let key = [0, 0];
            v.chunks.remove(&key);
            v.fresh.remove(&key);
        });
        chunk_sent(PLAYER, "a:two", [0, 0]);
        let news = VIEWERS.with_borrow_mut(|v| news(&mut state, v));
        assert!(
            news.iter().any(|(_, m)| matches!(m, Message::Strengths(_))),
            "{news:?}"
        );
    }

    #[test]
    fn a_wire_that_changed_out_of_sight_is_right_on_return() {
        let mut state = line(20);
        for x in 0..20 {
            input(&mut state, at(x, 0), 100);
        }
        state.graph(0).run(1);
        let mut client = Client::default();
        let mut viewers = viewer(2);
        client.hear(&news(&mut state, &mut viewers));
        let chunks = std::mem::take(&mut viewers.get_mut(&PLAYER).unwrap().chunks);
        for x in 0..20 {
            input(&mut state, at(x, 0), 0);
        }
        state.graph(0).run(2);
        client.hear(&news(&mut state, &mut viewers));
        let v = viewers.get_mut(&PLAYER).unwrap();
        v.fresh = chunks.iter().cloned().collect();
        v.chunks = chunks;
        client.hear(&news(&mut state, &mut viewers));
        assert_eq!(client.signal(at(5, 0)), state.graph(0).signal(at(5, 0)));
    }

    #[test]
    fn a_flip_of_a_gate_sends_one_strength() {
        let mut state = line(0);
        let gate = Gate {
            kind: circuit_rules::gate::Kind::Buffer,
            turn: 1,
            mode: 0,
        };
        let here = at(3, 0);
        state.graph(0).set_part(here, Some(Part::Gate(gate)), &Open);
        state.looks.insert(here);
        let mut viewers = viewer(1);
        let mut client = Client::default();
        client.hear(&news(&mut state, &mut viewers));
        let look = client.looks[&(here.pos, here.slot)].clone();
        assert_eq!(part_of(&look), Some((Part::Gate(gate), 0)));
        // Its back is the edge 3 of the face.
        let back = Port {
            at: here,
            edge: Some(3),
        };
        for strength in [255, 0] {
            state.graph(0).set_input(back, strength);
            let start = u64::from(strength == 0) * 10;
            for now in [start, start + 2] {
                state.graph(0).run(now);
                let news = news(&mut state, &mut viewers);
                let [(PLAYER, Message::Strengths(told))] = &news[..] else {
                    panic!("{now}: {news:?}");
                };
                assert_eq!(told.sources.len(), 1);
                let Some(Part::Gate(gate)) = state.graph(0).part(here).copied() else {
                    unreachable!()
                };
                let (given, is_lit) = (state.graph(0).inputs_on(here), state.graph(0).is_lit(here));
                assert_eq!(
                    told.sources[0].value,
                    crate::plate::lamps(gate, given, is_lit)
                );
                assert_eq!(given != 0, strength != 0);
            }
            assert_eq!(state.graph(0).is_lit(here), strength != 0);
        }
        // One that changes out of sight is right when it is seen again.
        let chunks = std::mem::take(&mut viewers.get_mut(&PLAYER).unwrap().chunks);
        state.graph(0).set_input(back, 255);
        for now in [20, 22] {
            state.graph(0).run(now);
            assert_eq!(news(&mut state, &mut viewers), []);
        }
        let viewer = viewers.get_mut(&PLAYER).unwrap();
        viewer.fresh = chunks.iter().copied().collect();
        viewer.chunks = chunks;
        client.hear(&news(&mut state, &mut viewers));
        assert_eq!(client.signal(here) & 1 << 4, 1 << 4);
    }

    #[test]
    fn a_gate_that_this_client_does_not_know_is_not_drawn() {
        let look = |wire, arms| Look {
            wire,
            arms,
            ..Look::gone(at(0, 0))
        };
        assert_eq!(part_of(&look(GONE, 0)), None);
        assert_eq!(part_of(&look(crate::parts::PARTS as u8, 0)), None);
        let or = number(crate::parts::part(crate::parts::WIRES)) as u8;
        assert!(part_of(&look(or, 3 | 6 << 2)).is_some());
        assert_eq!(part_of(&look(or, 7 << 2)), None);
    }
}
