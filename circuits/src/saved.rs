//! The circuits of all dimensions as the game saves them with the Overworld: they have to go on
//! while a chunk or a whole dimension is away.

use std::cell::RefCell;
use std::sync::{Arc, PoisonError, RwLock};

use circuit_rules::graph::Circuits;
use mod_api::{
    AttachmentCodec, AttachmentDescriptor, AttachmentKey, Compound, Holder, Registrar, ServerHost,
    Tag,
};

use crate::state::{self, OVERWORLD, State};

const ID: &str = "kubache_circuits:graph";
const VERSION: i32 = 1;

static KEY: RwLock<Option<AttachmentKey<Compound>>> = RwLock::new(None);

thread_local! {
    /// The records the game has. A circuit that has not changed gives the very same one.
    static WRITTEN: RefCell<Vec<Arc<[u8]>>> = const { RefCell::new(Vec::new()) };
}

pub fn register(registrar: &mut dyn Registrar) {
    let codec = AttachmentCodec {
        encode: |data: &Compound, _| Ok(Some(data.clone())),
        decode: |data, _| Ok(data.clone()),
    };
    let descriptor = AttachmentDescriptor::new(ID, Compound::new).serialize(codec);
    match registrar.register_attachment_type(descriptor) {
        Ok(key) => *KEY.write().unwrap_or_else(PoisonError::into_inner) = Some(key),
        Err(e) => log::error!("Kubache Circuits: {ID} cannot be saved: {e:?}"),
    }
}

fn key() -> Option<AttachmentKey<Compound>> {
    KEY.read().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Takes the circuits of the world that is opening, before its first chunk loads.
pub fn load(host: &mut dyn ServerHost) {
    WRITTEN.take();
    let Some(key) = key() else {
        return;
    };
    let saved = match key.get_existing(host, Holder::Level, |data| data.cloned()) {
        Ok(Some(saved)) => saved,
        Ok(None) => return,
        Err(e) => {
            log::error!("Kubache Circuits: the saved circuits are out of reach: {e:?}");
            return;
        }
    };
    let broken = state::with(|state| from_nbt(state, &saved));
    for why in broken.into_iter().flatten() {
        // The blocks still have the wires, so only the signals in them are lost.
        log::error!("Kubache Circuits: saved circuits are built again from the blocks: {why}");
    }
}

/// Hands the circuits to the game, which writes them with its next save of the world. Returns
/// whether it has them.
pub fn store(host: &mut dyn ServerHost) -> bool {
    let Some(level) = host.level(OVERWORLD) else {
        return false;
    };
    if level.in_place(host) {
        return write(host);
    }
    // An attachment belongs to the level in place, and only a command puts another one there.
    let command = format!("execute in {OVERWORLD} run circuits_debug save");
    host.commands().run_command(&command);
    let is_saved = state::with(|state| is_written(&records(state)));
    if is_saved == Some(false) {
        log::error!("Kubache Circuits: the circuits are not saved: the Overworld is out of reach");
    }
    is_saved.unwrap_or(true)
}

fn write(host: &mut dyn ServerHost) -> bool {
    let Some(records) = state::with(records) else {
        return true;
    };
    if is_written(&records) {
        return true;
    }
    let (Some(data), Some(key)) = (state::with(to_nbt), key()) else {
        return false;
    };
    match key.set(host, Holder::Level, data) {
        Ok(_) => {
            WRITTEN.set(records);
            true
        }
        Err(e) => {
            log::error!("Kubache Circuits: the circuits are not saved: {e:?}");
            false
        }
    }
}

fn records(state: &mut State) -> Vec<Arc<[u8]>> {
    let graphs = state.graphs();
    graphs.flat_map(|(_, graph)| graph.encode()).collect()
}

fn is_written(records: &[Arc<[u8]>]) -> bool {
    WRITTEN.with_borrow(|written| {
        written.len() == records.len()
            && written.iter().zip(records).all(|(a, b)| Arc::ptr_eq(a, b))
    })
}

/// The bytes of all circuits that the game has.
pub fn size() -> usize {
    WRITTEN.with_borrow(|written| written.iter().map(|record| record.len()).sum())
}

fn to_nbt(state: &mut State) -> Compound {
    let mut dimensions = Vec::new();
    for (dim, graph) in state.graphs() {
        let records = graph.encode();
        let records = records.iter().map(|record| Tag::ByteArray(record.to_vec()));
        dimensions.push((dim, records.collect::<Vec<_>>()));
    }
    // The records name a dimension by its place in this list.
    let dimensions = dimensions.into_iter().map(|(dim, records)| {
        let id = state.dimensions.id(dim).unwrap_or_default();
        let mut data = Compound::new();
        data.insert("id".into(), Tag::String(id.into()));
        data.insert("circuits".into(), Tag::List(records));
        Tag::Compound(data)
    });
    let mut data = Compound::new();
    data.insert("version".into(), Tag::Int(VERSION));
    data.insert("dimensions".into(), Tag::List(dimensions.collect()));
    data
}

/// Returns what could not be read.
fn from_nbt(state: &mut State, data: &Compound) -> Vec<String> {
    let version = data.get(&"version".into());
    if version != Some(&Tag::Int(VERSION)) {
        return vec![format!("version {version:?} is not known")];
    }
    let Some(Tag::List(dimensions)) = data.get(&"dimensions".into()) else {
        return vec!["there are no dimensions".to_owned()];
    };
    let mut broken = Vec::new();
    for (n, dimension) in dimensions.iter().enumerate() {
        let Tag::Compound(dimension) = dimension else {
            return vec![format!("dimension {n} is no compound")];
        };
        let id = match dimension.get(&"id".into()) {
            Some(Tag::String(id)) => id.to_string().ok(),
            _ => None,
        };
        let Some(id) = id else {
            return vec![format!("dimension {n} has no name")];
        };
        let dim = state.dimensions.number(&id);
        if usize::from(dim) != n {
            broken.push(format!("{id} is not where its circuits say"));
            continue;
        }
        let Some(Tag::List(circuits)) = dimension.get(&"circuits".into()) else {
            broken.push(format!("{id} has no circuits"));
            continue;
        };
        let records = circuits.iter().filter_map(|record| match record {
            Tag::ByteArray(bytes) => Some(bytes.as_slice()),
            _ => None,
        });
        let (graph, lost) = Circuits::decode(&records.collect::<Vec<_>>());
        broken.extend(lost.into_iter().map(|lost| format!("{id}: {}", lost.0)));
        *state.graph(dim) = graph;
    }
    broken
}

#[cfg(test)]
mod tests {
    use circuit_rules::gate::{Gate, Kind};
    use circuit_rules::geometry::{Place, Pos, Side, Slot};
    use circuit_rules::graph::{Part, Surroundings};
    use circuit_rules::net::Port;
    use circuit_rules::wire::Wire;

    use super::*;

    struct Open;
    impl Surroundings for Open {
        fn is_open(&self, _: u16, _: Pos) -> Option<bool> {
            Some(true)
        }
    }

    fn at(dim: u16, x: i32) -> Place {
        Place {
            dim,
            pos: [x, 0, 0],
            slot: Slot::Face(Side::Down),
        }
    }

    /// Three lit wires in each of these dimensions.
    fn lit(dimensions: &[&str]) -> State {
        let mut state = State::default();
        for id in dimensions {
            let dim = state.dimensions.number(id);
            for x in 0..3 {
                let part = Some(Part::Wire(Wire::RedAlloy));
                state.graph(dim).set_part(at(dim, x), part, &Open);
            }
            let port = Port {
                at: at(dim, 0),
                edge: None,
            };
            state.graph(dim).set_input(port, 200);
            state.graph(dim).run(1);
        }
        state
    }

    #[test]
    fn an_unknown_dimension_is_kept_as_it_was() {
        let saved = to_nbt(&mut lit(&["minecraft:overworld", "gone:moon"]));
        let mut state = State::default();
        assert_eq!(from_nbt(&mut state, &saved), [""; 0]);
        // Another dimension comes after those that are saved.
        assert_eq!(state.dimensions.number("minecraft:the_nether"), 2);
        state.graph(1).run(2);
        assert_eq!(state.graph(1).signal(at(1, 2)), 198);
        let again = to_nbt(&mut state);
        let (Some(Tag::List(old)), Some(Tag::List(new))) = (
            saved.get(&"dimensions".into()),
            again.get(&"dimensions".into()),
        ) else {
            panic!("no dimensions");
        };
        assert_eq!(old[..], new[..2]);
    }

    #[test]
    fn one_broken_circuit_does_not_take_the_others() {
        let mut saved = to_nbt(&mut lit(&["a:one", "a:two"]));
        let Some(Tag::List(dimensions)) = saved.get_mut(&"dimensions".into()) else {
            panic!("no dimensions");
        };
        let Tag::Compound(one) = &mut dimensions[0] else {
            panic!("no dimension");
        };
        one.insert(
            "circuits".into(),
            Tag::List(vec![Tag::ByteArray(vec![9, 9])]),
        );
        let mut state = State::default();
        assert_eq!(from_nbt(&mut state, &saved).len(), 1);
        assert!(state.graph(0).is_empty());
        assert_eq!(state.graph(1).places().count(), 3);
    }

    #[test]
    fn a_later_version_is_not_guessed_at() {
        let mut saved = to_nbt(&mut lit(&["a:one"]));
        saved.insert("version".into(), Tag::Int(VERSION + 1));
        let mut state = State::default();
        assert_eq!(from_nbt(&mut state, &saved).len(), 1);
        assert!(state.graph(0).is_empty());
    }

    #[test]
    fn what_has_not_changed_is_not_written_again() {
        let mut state = lit(&["a:one"]);
        WRITTEN.set(records(&mut state));
        assert!(is_written(&records(&mut state)));
        let port = Port {
            at: at(0, 0),
            edge: None,
        };
        state.graph(0).set_input(port, 100);
        assert!(!is_written(&records(&mut state)));
    }

    #[test]
    fn a_gate_goes_on_after_a_restart() {
        let mut state = State::default();
        let dim = state.dimensions.number("a:one");
        // Its back is edge 2, and it waits for 64 ticks.
        let gate = Gate {
            kind: Kind::Repeater,
            turn: 0,
            mode: 6,
        };
        assert_eq!(gate.delay(), 64);
        let here = at(dim, 0);
        state
            .graph(dim)
            .set_part(here, Some(Part::Gate(gate)), &Open);
        let back = Port {
            at: here,
            edge: Some(2),
        };
        state.graph(dim).set_input(back, 255);
        for now in 0..=30 {
            state.graph(dim).run(now);
        }
        let saved = to_nbt(&mut state);
        let mut state = State::default();
        assert_eq!(from_nbt(&mut state, &saved), [""; 0]);
        let graph = state.graph(0);
        assert_eq!(graph.part(here), Some(&Part::Gate(gate)));
        for now in 31..=64 {
            assert!(!graph.is_lit(here), "{now}");
            graph.run(now);
        }
        assert!(graph.is_lit(here));
    }
}
