//! Circuits as bytes, a record for each.
//!
//! A record holds the parts, what they touch, what the world gives them and what the gates
//! remember. The links are kept because the chunk next to a part may not be loaded with it. The
//! distances are not: they are found again.

use std::sync::Arc;

use crate::gate::{Gate, Kind};
use crate::geometry::{Place, Side, Slot};
use crate::graph::{Circuits, Id, Part};
use crate::net::Slab;
use crate::wire::Wire;

const VERSION: u8 = 1;
/// No block is further than this; a record that says so is broken.
const FARTHEST: i64 = 1 << 26;

/// A record that could not be read, and why.
#[derive(Debug)]
pub struct Broken(pub String);

#[derive(Debug, Default)]
struct Record {
    cells: Vec<Id>,
    bytes: Option<Arc<[u8]>>,
    /// Its parts touch others now.
    is_stale: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Records {
    records: Slab<Record>,
    /// Parts to be put into a record again.
    loose: Vec<Id>,
    stale: Vec<u32>,
}

impl Circuits {
    /// A record for each circuit. One that has not changed gives the record it gave before.
    pub fn encode(&mut self) -> Vec<Arc<[u8]>> {
        self.gather();
        let mut all = Vec::new();
        for id in 0..self.records.records.len() {
            let Some(record) = self.records.records.find(id) else {
                continue;
            };
            let bytes = match &record.bytes {
                Some(bytes) => bytes.clone(),
                None => self.write(&record.cells).into(),
            };
            self.records.records.get_mut(id).bytes = Some(bytes.clone());
            all.push(bytes);
        }
        all
    }

    /// What is to be saved of `id` has changed.
    pub(crate) fn edited(&mut self, id: Id) {
        if let Some(record) = self.nodes.get(id).record {
            self.records.records.get_mut(record).bytes = None;
        }
    }

    /// `id` is new, or touches other parts than before.
    pub(crate) fn loosen(&mut self, id: Id, is_new: bool) {
        let record = self.nodes.get_mut(id).record.take();
        if let Some(record) = record {
            self.records.records.get_mut(record).is_stale = true;
            self.records.stale.push(record);
        }
        // One without a record waits for it already.
        if is_new || record.is_some() {
            self.records.loose.push(id);
        }
    }

    /// Finds again which parts belong together.
    fn gather(&mut self) {
        for seed in std::mem::take(&mut self.records.loose) {
            let Some(node) = self.nodes.find(seed) else {
                continue;
            };
            let is_good = |record| !self.records.records.get(record).is_stale;
            if node.record.is_some_and(is_good) {
                continue;
            }
            let record = self.records.records.put(Record::default());
            let mut cells = vec![seed];
            self.nodes.get_mut(seed).record = Some(record);
            let mut next = 0;
            while let Some(&cell) = cells.get(next) {
                next += 1;
                for (beside, _) in self.nodes.get(cell).links.into_iter().flatten() {
                    let of = &mut self.nodes.get_mut(beside).record;
                    if *of != Some(record) {
                        *of = Some(record);
                        cells.push(beside);
                    }
                }
            }
            cells.sort_unstable_by_key(|id| self.nodes.get(*id).at);
            self.records.records.get_mut(record).cells = cells;
        }
        let mut stale = std::mem::take(&mut self.records.stale);
        stale.sort_unstable();
        stale.dedup();
        for record in stale {
            self.records.records.take(record);
        }
    }

    fn write(&self, cells: &[Id]) -> Vec<u8> {
        let number = |id| {
            let at = |id: Id| self.nodes.get(id).at;
            let found = cells.binary_search_by_key(&at(id), |id| at(*id));
            found.expect("a link inside the circuit") as u64
        };
        let mut out = vec![VERSION];
        let dim = cells.first().map_or(0, |id| self.nodes.get(*id).at.dim);
        put(&mut out, dim.into());
        put(&mut out, cells.len() as u64);
        let mut last = [0; 3];
        for id in cells {
            let node = self.nodes.get(*id);
            for (now, last) in node.at.pos.iter().zip(&mut last) {
                let step = i64::from(*now) - i64::from(*last);
                put(&mut out, (step << 1 ^ step >> 63) as u64);
                *last = *now;
            }
            out.push(match node.at.slot {
                Slot::Face(side) => side as u8,
                Slot::Center => 6,
            });
            for link in node.links {
                let link = link.map_or(0, |(id, back)| (number(id) + 1) << 2 | u64::from(back));
                put(&mut out, link);
            }
            match (node.part, &node.memory) {
                (Part::Gate(gate), Some(memory)) => {
                    out.extend([32 + gate.kind as u8, gate.turn, gate.mode]);
                    out.extend(memory.given);
                    out.push(u8::from(memory.is_lit) | u8::from(memory.was_on) << 1);
                    put(&mut out, memory.due.map_or(0, |due| due + 1));
                }
                (part, _) => {
                    out.push(match part {
                        Part::Wire(Wire::Insulated(colour)) => 1 + colour,
                        _ => 0,
                    });
                    out.push(node.input.map_or(0, |source| self.strength(source)));
                }
            }
        }
        out
    }

    /// Reads what `encode` gave. A record that cannot be read is left out.
    pub fn decode(records: &[&[u8]]) -> (Circuits, Vec<Broken>) {
        let mut circuits = Circuits::new();
        let mut broken = Vec::new();
        for (n, record) in records.iter().enumerate() {
            match read(record).and_then(|parts| circuits.take_in(parts)) {
                Ok(()) => {}
                Err(why) => broken.push(Broken(format!("circuit {n}: {why}"))),
            }
        }
        (circuits, broken)
    }

    fn take_in(&mut self, parts: Vec<Saved>) -> Result<(), String> {
        if let Some(part) = parts.iter().find(|part| self.ids.contains_key(&part.at)) {
            return Err(format!("{:?} is in another circuit", part.at));
        }
        let ids: Vec<_> = parts
            .iter()
            .map(|part| {
                let id = self.add(part.at, part.part, None);
                if let Some(due) = part.due {
                    self.queue.put(due, part.at);
                }
                let node = self.nodes.get_mut(id);
                if let Some(memory) = &mut node.memory {
                    memory.given = part.given;
                    memory.is_lit = part.is_lit;
                    memory.was_on = part.was_on;
                    memory.due = part.due;
                    if part.is_lit {
                        for source in memory.sources.into_iter().flatten() {
                            self.nets.set_strength(source, u8::MAX);
                        }
                    }
                } else if part.given[0] > 0 {
                    node.input = Some(self.nets.add_source(part.given[0]));
                }
                id
            })
            .collect();
        for (part, id) in parts.iter().zip(&ids) {
            let links = part
                .links
                .map(|link| link.map(|(other, back)| (ids[other], back)));
            self.nodes.get_mut(*id).links = links;
        }
        Ok(())
    }
}

/// A part as a record has it.
struct Saved {
    at: Place,
    part: Part,
    /// What each edge touches: the number of the part in the record, and its edge.
    links: [Option<(usize, u8)>; 4],
    /// What the world gives; a wire has the first only.
    given: [u8; 4],
    is_lit: bool,
    was_on: bool,
    due: Option<u64>,
}

fn read(record: &[u8]) -> Result<Vec<Saved>, String> {
    let mut left = record;
    let version = byte(&mut left)?;
    if version != VERSION {
        return Err(format!("its version is {version}, not {VERSION}"));
    }
    let dim = u16::try_from(number(&mut left)?).map_err(|_| "no such dimension")?;
    let count = number(&mut left)?;
    // A part takes more than one byte.
    if count > left.len() as u64 {
        return Err(format!("{count} parts cannot fit in it"));
    }
    let mut parts: Vec<Saved> = Vec::new();
    let mut pos = [0; 3];
    for _ in 0..count {
        let part = read_part(&mut left, dim, &mut pos)?;
        if parts.last().is_some_and(|last| last.at >= part.at) {
            return Err("its parts are not in order".into());
        }
        parts.push(part);
    }
    if !left.is_empty() {
        return Err(format!("{} bytes too many", left.len()));
    }
    for (n, part) in parts.iter().enumerate() {
        for (r, link) in part.links.iter().enumerate() {
            let Some((other, back)) = *link else {
                continue;
            };
            let other = parts.get(other).ok_or("a link leads nowhere")?;
            if other.links[usize::from(back)] != Some((n, r as u8)) {
                return Err("a link has one end".into());
            }
            if part.part.edges() >> r & 1 == 0 || part.at.slot == Slot::Center {
                return Err("a link at an edge that has none".into());
            }
        }
    }
    Ok(parts)
}

fn read_part(left: &mut &[u8], dim: u16, pos: &mut [i32; 3]) -> Result<Saved, String> {
    for axis in pos.iter_mut() {
        let step = number(left)?;
        let step = (step >> 1) as i64 ^ -((step & 1) as i64);
        let now = i64::from(*axis)
            .checked_add(step)
            .filter(|now| now.abs() <= FARTHEST);
        *axis = now.ok_or("a place out of the world")? as i32;
    }
    let slot = match byte(left)? {
        6 => Slot::Center,
        side => Slot::Face(*Side::ALL.get(usize::from(side)).ok_or("no such face")?),
    };
    let mut links = [None; 4];
    for link in &mut links {
        let code = number(left)?;
        if code > 0 {
            let other = (code >> 2).checked_sub(1).ok_or("a link leads nowhere")?;
            *link = Some((other as usize, (code & 3) as u8));
        }
    }
    let mut saved = Saved {
        at: Place {
            dim,
            pos: *pos,
            slot,
        },
        part: Part::Wire(Wire::RedAlloy),
        links,
        given: [0; 4],
        is_lit: false,
        was_on: false,
        due: None,
    };
    match byte(left)? {
        0 => saved.given[0] = byte(left)?,
        code @ 1..=16 => {
            saved.part = Part::Wire(Wire::Insulated(code - 1));
            saved.given[0] = byte(left)?;
        }
        code => {
            let kind = code
                .checked_sub(32)
                .and_then(|kind| Kind::ALL.get(usize::from(kind)));
            let gate = Gate {
                kind: *kind.ok_or("no such part")?,
                turn: byte(left)?,
                mode: byte(left)?,
            };
            if gate.turn > 3 || gate.mode >= gate.modes() {
                return Err(format!("no such gate: {gate:?}"));
            }
            saved.part = Part::Gate(gate);
            for given in &mut saved.given {
                *given = byte(left)?;
            }
            let bits = byte(left)?;
            (saved.is_lit, saved.was_on) = (bits & 1 == 1, bits & 2 == 2);
            saved.due = number(left)?.checked_sub(1);
        }
    }
    Ok(saved)
}

/// Seven bits a byte, the lowest first.
fn put(out: &mut Vec<u8>, mut number: u64) {
    while number > 0x7F {
        out.push(number as u8 | 0x80);
        number >>= 7;
    }
    out.push(number as u8);
}

fn number(left: &mut &[u8]) -> Result<u64, String> {
    let mut number = 0;
    for shift in (0..64).step_by(7) {
        let byte = byte(left)?;
        number |= u64::from(byte & 0x7F) << shift;
        if byte & 0x80 == 0 {
            return Ok(number);
        }
    }
    Err("a number too long".into())
}

fn byte(left: &mut &[u8]) -> Result<u8, String> {
    let (byte, rest) = left.split_first().ok_or("it ends too early")?;
    *left = rest;
    Ok(*byte)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::gate::{Gate, Kind};
    use crate::geometry::Place;
    use crate::graph::Part;
    use crate::net::Port;
    use crate::test_world::{Dice, Flat, RED, floor, line, port};

    fn reload(circuits: &mut Circuits) -> Circuits {
        let records = circuits.encode();
        let records: Vec<_> = records.iter().map(|record| &record[..]).collect();
        let (loaded, broken) = Circuits::decode(&records);
        assert!(broken.is_empty(), "{broken:?}");
        loaded
    }

    fn random_parts(dice: &mut Dice) -> Vec<(Place, Part)> {
        let mut parts = BTreeMap::new();
        for _ in 0..60 {
            let part = if dice.roll(3) == 0 {
                dice.gate()
            } else {
                dice.wire()
            };
            parts.insert(dice.place(3), part);
        }
        parts.into_iter().collect()
    }

    /// What every part does in 40 ticks, with a stop and a load before tick `stop`.
    fn story(parts: &[(Place, Part)], seed: u64, stop: Option<u64>) -> Vec<Vec<(u8, u8)>> {
        let mut dice = Dice(seed);
        let mut circuits = Circuits::new();
        for (at, part) in parts {
            circuits.set_part(*at, Some(*part), &Flat::default());
        }
        let ticks = (0..40).map(|now| {
            let (at, _) = parts[dice.roll(parts.len() as u32) as usize];
            let edge = Some(dice.roll(4) as u8);
            circuits.set_input(Port { at, edge }, (dice.roll(2) * 200) as u8);
            if stop == Some(now) {
                circuits = reload(&mut circuits);
            }
            circuits.run(now);
            let told = parts
                .iter()
                .map(|(at, _)| (circuits.outputs(*at), circuits.signal(*at)));
            told.collect()
        });
        ticks.collect()
    }

    #[test]
    fn a_loaded_circuit_goes_on_as_if_never_stopped() {
        for seed in 1..=8 {
            let mut dice = Dice(seed * 32_452_843);
            let parts = random_parts(&mut dice);
            let expected = story(&parts, seed, None);
            assert!(expected.iter().flatten().any(|(outputs, _)| *outputs != 0));
            for stop in 0..40 {
                assert_eq!(
                    story(&parts, seed, Some(stop)),
                    expected,
                    "seed {seed}, tick {stop}"
                );
            }
        }
    }

    #[test]
    fn links_are_loaded_without_asking_the_world() {
        let loaded = reload(&mut line(5));
        assert_eq!(
            loaded.links(floor(2, 0, 0)),
            [floor(1, 0, 0), floor(3, 0, 0)]
        );
        assert_eq!(loaded.part(floor(2, 0, 0)).copied(), RED);
    }

    /// Two rows of wires that do not touch.
    fn two_rows() -> Circuits {
        let mut circuits = line(10);
        for x in 0..10 {
            circuits.set_part(floor(x, 0, 5), RED, &Flat::default());
        }
        circuits
    }

    #[test]
    fn an_untouched_circuit_is_not_encoded_again() {
        let mut circuits = two_rows();
        circuits.run(0);
        let first = circuits.encode();
        assert_eq!(first.len(), 2);
        circuits.set_input(port(0), 255);
        circuits.run(1);
        circuits.set_part(floor(5, 0, 0), None, &Flat::default());
        circuits.run(2);
        let second = circuits.encode();
        assert_eq!(second.len(), 3);
        let same = |a: &&Arc<[u8]>| second.iter().any(|b| Arc::ptr_eq(a, b));
        assert_eq!(first.iter().filter(same).count(), 1);
        let third = circuits.encode();
        assert!(second.iter().zip(&third).all(|(a, b)| Arc::ptr_eq(a, b)));
    }

    #[test]
    fn a_circuit_that_is_gone_leaves_no_record() {
        let mut circuits = wires_apart(3);
        assert_eq!(circuits.encode().len(), 3);
        circuits.set_part(floor(5, 0, 0), None, &Flat::default());
        assert_eq!(circuits.encode().len(), 2);
    }

    fn wires_apart(count: i32) -> Circuits {
        crate::test_world::wires((0..count).map(|i| floor(i * 5, 0, 0)))
    }

    #[test]
    fn a_broken_record_loses_only_itself() {
        let records = wires_apart(3).encode();
        let mut records: Vec<_> = records.iter().map(|record| record.to_vec()).collect();
        records[1].pop();
        let records: Vec<_> = records.iter().map(Vec::as_slice).collect();
        let (mut loaded, broken) = Circuits::decode(&records);
        assert_eq!((loaded.encode().len(), broken.len()), (2, 1));
    }

    #[test]
    fn the_same_circuit_twice_is_loaded_once() {
        let records = wires_apart(1).encode();
        let (_, broken) = Circuits::decode(&[&records[0], &records[0]]);
        assert_eq!(broken.len(), 1);
    }

    #[test]
    fn a_later_version_is_not_guessed() {
        let mut record = wires_apart(1).encode()[0].to_vec();
        record[0] = 2;
        assert_eq!(Circuits::decode(&[&record]).1.len(), 1);
    }

    /// Neither noise nor a good record with a few wrong bytes may panic, then or when it runs.
    #[test]
    fn random_bytes_never_panic() {
        let mut dice = Dice(99);
        let good = {
            let mut circuits = Circuits::new();
            for (at, part) in random_parts(&mut dice) {
                circuits.set_part(at, Some(part), &Flat::default());
            }
            circuits.run(0);
            circuits
                .encode()
                .iter()
                .max_by_key(|record| record.len())
                .unwrap()
                .to_vec()
        };
        let mut loaded = 0;
        for i in 0..10_000 {
            let record = if i % 2 == 0 {
                let mut record: Vec<_> = (0..dice.roll(60)).map(|_| dice.roll(256) as u8).collect();
                if let Some(version) = record.first_mut() {
                    *version = 1;
                }
                record
            } else {
                let mut record = good.clone();
                for _ in 0..=dice.roll(2) {
                    let at = dice.roll(record.len() as u32) as usize;
                    record[at] = dice.roll(256) as u8;
                }
                record
            };
            let (mut circuits, broken) = Circuits::decode(&[&record]);
            loaded += usize::from(broken.is_empty());
            circuits.run(1);
            circuits.run(1000);
            circuits.encode();
        }
        assert!(loaded > 100, "only {loaded} were good enough to run");
    }

    #[test]
    fn every_mode_is_kept() {
        for kind in [Kind::Or, Kind::Buffer, Kind::Repeater, Kind::Xor] {
            let mut gate = Gate {
                kind,
                turn: 3,
                mode: 0,
            };
            for _ in 0..9 {
                let mut circuits = Circuits::new();
                circuits.set_part(floor(0, 0, 0), Some(Part::Gate(gate)), &Flat::default());
                let loaded = reload(&mut circuits);
                assert_eq!(loaded.part(floor(0, 0, 0)), Some(&Part::Gate(gate)));
                gate = gate.next_mode();
            }
        }
    }
}
