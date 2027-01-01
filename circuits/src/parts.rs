//! What one wiring block holds: up to six wires and gates on its sides and one wire in the middle.

use circuit_rules::gate::{Gate, Kind};
use circuit_rules::geometry::{Side, Slot, edge};
use circuit_rules::graph::Part;
use circuit_rules::wire::Wire;
use mod_api::{Compound, Tag};

use crate::plate;

/// The colours in the order of `Wire::Insulated`.
pub const COLOURS: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

/// How many kinds of wire there are.
pub const WIRES: usize = 1 + COLOURS.len();
/// How many kinds of part there are.
pub const PARTS: usize = WIRES + Kind::ALL.len();

/// The wires in the order of their items.
pub fn wire(number: usize) -> Wire {
    match number {
        0 => Wire::RedAlloy,
        n => Wire::Insulated(n as u8 - 1),
    }
}

/// The parts in the order of their items: the wires, then the gates as they are when just made.
pub fn part(number: usize) -> Part {
    match number.checked_sub(WIRES) {
        None => Part::Wire(wire(number)),
        Some(n) => Part::Gate(Gate {
            kind: Kind::ALL[n],
            turn: 0,
            mode: 0,
        }),
    }
}

pub fn number(part: Part) -> usize {
    match part {
        Part::Wire(Wire::RedAlloy) => 0,
        Part::Wire(Wire::Insulated(colour)) => usize::from(colour) + 1,
        Part::Gate(gate) => {
            let before = Kind::ALL.into_iter().take_while(|kind| *kind != gate.kind);
            WIRES + before.count()
        }
    }
}

pub fn item_id(part: Part) -> String {
    match part {
        Part::Gate(gate) => format!("kubache_circuits:{}_gate", plate::name(gate.kind)),
        Part::Wire(Wire::RedAlloy) => "kubache_circuits:red_alloy_wire".to_owned(),
        Part::Wire(Wire::Insulated(colour)) => {
            let colour = COLOURS[usize::from(colour)];
            format!("kubache_circuits:{colour}_insulated_wire")
        }
    }
}

/// How far it stands out from its face, in blocks.
pub fn height(part: Part) -> f64 {
    match part {
        Part::Gate(_) | Part::Wire(Wire::RedAlloy) => 2.0 / 16.0,
        Part::Wire(Wire::Insulated(_)) => 3.0 / 16.0,
    }
}

/// The keys of the places in the data of the block entity.
const KEYS: [&str; 7] = ["down", "up", "north", "south", "west", "east", "center"];

fn index(slot: Slot) -> usize {
    match slot {
        Slot::Face(side) => side as usize,
        Slot::Center => 6,
    }
}

fn slot(index: usize) -> Slot {
    Side::ALL
        .get(index)
        .map_or(Slot::Center, |s| Slot::Face(*s))
}

/// A part and how it looks. Bit `r` stands for edge `r` of its face. A gate has no arms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Laid {
    pub part: Part,
    /// The edges that it reaches to.
    pub arms: u8,
    /// Those of them where it goes on round an outer corner.
    pub round: u8,
}

impl Laid {
    pub fn new(part: Part) -> Self {
        Laid {
            part,
            arms: 0,
            round: 0,
        }
    }

    fn read(data: &Tag) -> Option<Self> {
        let Tag::Compound(data) = data else {
            return None;
        };
        let bits = |key: &str| match data.get(&key.into()) {
            Some(Tag::Byte(bits)) => *bits as u8 & 0xF,
            _ => 0,
        };
        let Some(Tag::String(id)) = data.get(&"id".into()) else {
            return None;
        };
        let id = id.to_string_lossy();
        let mut part = (0..PARTS).map(part).find(|part| item_id(*part) == id)?;
        if let Part::Gate(gate) = &mut part {
            let number = |key: &str| match data.get(&key.into()) {
                Some(Tag::Byte(number)) => u8::try_from(*number).ok(),
                _ => Some(0),
            };
            (gate.turn, gate.mode) = (number("turn")?, number("mode")?);
            if gate.turn > 3 || gate.mode >= gate.modes() {
                return None;
            }
        }
        Some(Laid {
            part,
            arms: bits("arms"),
            round: bits("round"),
        })
    }

    fn write(self) -> Tag {
        let mut data = Compound::new();
        data.insert("id".into(), Tag::String(item_id(self.part).as_str().into()));
        let (first, second) = match self.part {
            Part::Wire(_) => (("arms", self.arms), ("round", self.round)),
            Part::Gate(gate) => (("turn", gate.turn), ("mode", gate.mode)),
        };
        for (key, number) in [first, second] {
            data.insert(key.into(), Tag::Byte(number as i8));
        }
        Tag::Compound(data)
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Held {
    Laid(Laid),
    /// Of a later version of the mod: it stays as it is.
    Unknown(Tag),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Parts {
    held: [Option<Held>; 7],
}

/// There is a part already, or a gate on the side beside is in the way of this one.
#[derive(Debug, PartialEq, Eq)]
pub struct Taken;

impl Parts {
    pub fn read(data: &Compound) -> Self {
        let held = KEYS.map(|key| {
            let data = data.get(&key.into())?;
            Some(Laid::read(data).map_or_else(|| Held::Unknown(data.clone()), Held::Laid))
        });
        Parts { held }
    }

    /// The same data with these parts. What else is there stays.
    pub fn write(&self, data: &mut Compound) {
        for (key, held) in KEYS.iter().zip(&self.held) {
            match held {
                Some(Held::Laid(laid)) => data.insert((*key).into(), laid.write()),
                Some(Held::Unknown(tag)) => data.insert((*key).into(), tag.clone()),
                None => data.remove(&(*key).into()),
            };
        }
    }

    pub fn is_empty(&self) -> bool {
        self.held.iter().all(Option::is_none)
    }

    pub fn part(&self, at: Slot) -> Option<Laid> {
        match self.held[index(at)] {
            Some(Held::Laid(laid)) => Some(laid),
            _ => None,
        }
    }

    pub fn all(&self) -> impl Iterator<Item = (Slot, Laid)> + '_ {
        let slots = (0..KEYS.len()).map(slot);
        slots.filter_map(|slot| Some((slot, self.part(slot)?)))
    }

    pub fn put(&mut self, at: Slot, part: Part) -> Result<(), Taken> {
        let is_gate = |part: Option<Laid>| part.is_some_and(|p| matches!(p.part, Part::Gate(_)));
        if let (Part::Gate(_), Slot::Face(face)) = (part, at)
            && (0..4).any(|r| is_gate(self.part(Slot::Face(edge(face, r)))))
        {
            return Err(Taken);
        }
        let held = &mut self.held[index(at)];
        if held.is_some() {
            return Err(Taken);
        }
        *held = Some(Held::Laid(Laid::new(part)));
        Ok(())
    }

    /// Takes a part out. One that this version does not know stays.
    pub fn take(&mut self, at: Slot) -> Option<Laid> {
        let laid = self.part(at)?;
        self.held[index(at)] = None;
        Some(laid)
    }

    /// Turns a gate or sets it to another mode; `false` if there is no gate of this kind.
    pub fn replace(&mut self, at: Slot, part: Part) -> bool {
        let Some(Held::Laid(laid)) = &mut self.held[index(at)] else {
            return false;
        };
        let is_same = match (laid.part, part) {
            (Part::Gate(old), Part::Gate(new)) => old.kind == new.kind,
            _ => false,
        };
        if is_same {
            laid.part = part;
        }
        is_same
    }

    /// Changes how the part at `at` looks; whether it did.
    pub fn shape(&mut self, at: Slot, arms: u8, round: u8) -> bool {
        let Some(Held::Laid(laid)) = &mut self.held[index(at)] else {
            return false;
        };
        let new = Laid {
            arms,
            round,
            ..*laid
        };
        std::mem::replace(laid, new) != new
    }

    /// The boxes that the player sees and points at.
    pub fn outline(&self) -> Vec<[f64; 6]> {
        self.all().flat_map(|(at, laid)| boxes(at, laid)).collect()
    }

    /// The boxes that stop who walks there.
    pub fn collision(&self) -> Vec<[f64; 6]> {
        let gates = self
            .all()
            .filter(|(_, laid)| matches!(laid.part, Part::Gate(_)));
        gates.flat_map(|(at, laid)| boxes(at, laid)).collect()
    }

    /// The part that has this point, from the corner of the block.
    pub fn hit(&self, point: [f64; 3]) -> Option<Slot> {
        let holds =
            |b: &[f64; 6]| (0..3).all(|i| point[i] >= b[i] - 1e-4 && point[i] <= b[i + 3] + 1e-4);
        let mut parts = self.all();
        parts.find_map(|(at, laid)| boxes(at, laid).iter().any(holds).then_some(at))
    }
}

/// The axis that a side looks along, and whether towards more.
pub fn axis(side: Side) -> (usize, bool) {
    let axis = [1, 2, 0][side as usize / 2];
    (axis, side as usize % 2 == 1)
}

const NEAR: f64 = 4.0 / 16.0;
const FAR: f64 = 12.0 / 16.0;

/// The plate of a gate, or a bar along each way that a wire goes, both through the middle.
fn boxes(at: Slot, laid: Laid) -> Vec<[f64; 6]> {
    let Slot::Face(face) = at else {
        return vec![[NEAR, NEAR, NEAR, FAR, FAR, FAR]];
    };
    let (normal, is_far) = axis(face);
    let height = height(laid.part);
    let mut middle = match laid.part {
        Part::Wire(_) => [NEAR, NEAR, NEAR, FAR, FAR, FAR],
        Part::Gate(_) => [0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    };
    (middle[normal], middle[normal + 3]) = if is_far {
        (1.0 - height, 1.0)
    } else {
        (0.0, height)
    };
    let mut bars = vec![];
    for r in 0..2 {
        let mut bar = middle;
        for r in [r, r + 2] {
            if laid.arms >> r & 1 == 1 {
                let (axis, is_far) = axis(edge(face, r));
                if is_far {
                    bar[axis + 3] = 1.0;
                } else {
                    bar[axis] = 0.0;
                }
            }
        }
        if bar != middle {
            bars.push(bar);
        }
    }
    if bars.is_empty() {
        bars.push(middle);
    }
    bars
}

#[cfg(test)]
pub mod tests {
    use std::path::{Path, PathBuf};

    use serde_json::Value;

    use super::*;

    const FLOOR: Slot = Slot::Face(Side::Down);
    const ROOF: Slot = Slot::Face(Side::Up);

    fn full() -> Parts {
        let mut parts = Parts::default();
        for (i, side) in Side::ALL.into_iter().enumerate() {
            parts.put(Slot::Face(side), part(i * 3)).unwrap();
        }
        parts
    }

    #[test]
    fn parts_survive_their_data() {
        let mut parts = full();
        parts.shape(ROOF, 0b1010, 0b0010);
        let mut data = Compound::new();
        parts.write(&mut data);
        assert_eq!(Parts::read(&data), parts);
        // A place that is empty now leaves nothing behind.
        parts.take(ROOF).unwrap();
        parts.write(&mut data);
        assert_eq!(Parts::read(&data), parts);
    }

    #[test]
    fn every_part_has_its_own_number_and_item() {
        let ids: std::collections::BTreeSet<_> = (0..PARTS).map(|n| item_id(part(n))).collect();
        assert_eq!(ids.len(), PARTS);
        for n in 0..PARTS {
            assert_eq!(number(part(n)), n);
        }
    }

    #[test]
    fn unknown_part_data_is_skipped_not_lost() {
        let mut strange = Compound::new();
        strange.insert("id".into(), Tag::String("kubache_circuits:clock".into()));
        let mut data = Compound::new();
        data.insert("down".into(), Tag::Compound(strange));
        data.insert("up".into(), Tag::Byte(7));
        let old = data.clone();
        let mut parts = Parts::read(&data);
        assert_eq!(parts.part(FLOOR), None);
        assert!(parts.outline().is_empty());
        // Nothing goes in its place, nothing takes it out, and the block is not empty.
        assert_eq!(parts.put(FLOOR, Part::Wire(Wire::RedAlloy)), Err(Taken));
        assert_eq!(parts.take(FLOOR), None);
        assert!(!parts.is_empty());
        parts.write(&mut data);
        assert_eq!(data, old);
    }

    #[test]
    fn two_changes_at_one_place_give_one_item() {
        let mut parts = Parts::default();
        assert_eq!(parts.put(FLOOR, Part::Wire(Wire::RedAlloy)), Ok(()));
        assert_eq!(parts.put(FLOOR, Part::Wire(Wire::Insulated(3))), Err(Taken));
        assert_eq!(
            parts.take(FLOOR),
            Some(Laid::new(Part::Wire(Wire::RedAlloy)))
        );
        assert_eq!(parts.take(FLOOR), None);
        assert!(parts.is_empty());
    }

    #[test]
    fn a_ray_hits_the_part_it_looks_at() {
        let parts = full();
        for side in Side::ALL {
            // The middle of the top of the wire on this side.
            let (axis, is_far) = axis(side);
            let height = height(parts.part(Slot::Face(side)).unwrap().part);
            let mut point = [0.5; 3];
            point[axis] = if is_far { 1.0 - height } else { height };
            assert_eq!(parts.hit(point), Some(Slot::Face(side)), "{side:?}");
        }
        assert_eq!(parts.hit([0.5; 3]), None);
    }

    #[test]
    fn a_wire_is_as_long_as_its_links() {
        let mut parts = Parts::default();
        parts.put(FLOOR, Part::Wire(Wire::RedAlloy)).unwrap();
        let top = 2.0 / 16.0;
        assert_eq!(parts.outline(), [[0.25, 0.0, 0.25, 0.75, top, 0.75]]);
        let east = circuit_rules::geometry::edge_towards(Side::Down, Side::East).unwrap();
        assert!(parts.shape(FLOOR, 1 << east, 0));
        assert!(!parts.shape(FLOOR, 1 << east, 0));
        assert_eq!(parts.outline(), [[0.25, 0.0, 0.25, 1.0, top, 0.75]]);
        assert_eq!(parts.hit([0.95, top, 0.5]), Some(FLOOR));
        assert_eq!(parts.hit([0.05, top, 0.5]), None);
        parts.shape(FLOOR, 0xF, 0);
        let bars = parts.outline();
        assert!(bars.contains(&[0.0, 0.0, 0.25, 1.0, top, 0.75]));
        assert!(bars.contains(&[0.25, 0.0, 0.0, 0.75, top, 1.0]));
        assert_eq!(bars.len(), 2);
    }

    #[test]
    fn gates_survive_their_data() {
        let gate = Part::Gate(Gate {
            kind: Kind::Repeater,
            turn: 3,
            mode: 8,
        });
        let mut parts = Parts::default();
        parts.put(FLOOR, gate).unwrap();
        let mut data = Compound::new();
        parts.write(&mut data);
        assert_eq!(Parts::read(&data).part(FLOOR).unwrap().part, gate);
    }

    #[test]
    fn a_gate_of_a_later_version_stays_as_it_was() {
        for (turn, mode) in [(0, 9), (4, 0), (-1, 0)] {
            let mut gate = Compound::new();
            let id = Tag::String("kubache_circuits:repeater_gate".into());
            gate.insert("id".into(), id);
            gate.insert("turn".into(), Tag::Byte(turn));
            gate.insert("mode".into(), Tag::Byte(mode));
            let mut data = Compound::new();
            data.insert("down".into(), Tag::Compound(gate));
            let old = data.clone();
            let parts = Parts::read(&data);
            assert_eq!(parts.part(FLOOR), None);
            parts.write(&mut data);
            assert_eq!(data, old);
        }
    }

    #[test]
    fn two_gates_do_not_share_an_edge() {
        let gate = part(WIRES);
        let mut parts = Parts::default();
        parts.put(FLOOR, gate).unwrap();
        assert_eq!(parts.put(Slot::Face(Side::North), gate), Err(Taken));
        assert_eq!(parts.put(Slot::Face(Side::North), part(0)), Ok(()));
        assert_eq!(parts.put(ROOF, gate), Ok(()));
    }

    #[test]
    fn only_gates_stop_a_player() {
        let mut parts = Parts::default();
        parts.put(ROOF, part(0)).unwrap();
        assert!(parts.collision().is_empty());
        parts.put(FLOOR, part(WIRES)).unwrap();
        let plate = [0.0, 0.0, 0.0, 1.0, 2.0 / 16.0, 1.0];
        assert_eq!(parts.collision(), [plate]);
        assert!(parts.outline().contains(&plate));
    }

    #[test]
    fn replace_keeps_to_its_own_kind() {
        let gate = |kind, turn| {
            Part::Gate(Gate {
                kind,
                turn,
                mode: 0,
            })
        };
        let mut parts = Parts::default();
        assert!(!parts.replace(FLOOR, gate(Kind::Or, 1)));
        parts.put(FLOOR, gate(Kind::Or, 0)).unwrap();
        assert!(!parts.replace(FLOOR, gate(Kind::Nor, 1)));
        assert!(parts.replace(FLOOR, gate(Kind::Or, 1)));
        assert_eq!(parts.part(FLOOR).unwrap().part, gate(Kind::Or, 1));
    }

    pub fn folder() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/circuits")
    }

    fn json(path: &str) -> Value {
        let text = std::fs::read_to_string(folder().join(path));
        serde_json::from_str(&text.unwrap_or_else(|e| panic!("{path}: {e}"))).unwrap()
    }

    fn names() -> impl Iterator<Item = String> {
        (0..PARTS).map(|n| item_id(part(n)).split_once(':').unwrap().1.to_owned())
    }

    #[test]
    fn every_item_has_a_name_in_both_languages() {
        for language in ["en_us", "ru_ru"] {
            let lang = json(&format!("assets/kubache_circuits/lang/{language}.json"));
            for name in names() {
                let text = lang[format!("item.kubache_circuits.{name}")].as_str();
                assert!(text.is_some_and(|t| !t.is_empty()), "{language} {name}");
            }
            assert!(lang["block.kubache_circuits.wiring"].is_string());
        }
    }

    #[test]
    fn every_item_has_a_model() {
        for name in names() {
            json(&format!("data/kubache_circuits/sunrise/item/{name}.json"));
            let item = json(&format!("assets/kubache_circuits/items/{name}.json"));
            let model = item["model"]["model"].as_str().unwrap();
            let model = model.strip_prefix("kubache_circuits:").unwrap();
            json(&format!("assets/kubache_circuits/models/{model}.json"));
        }
    }
}
