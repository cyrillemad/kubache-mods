//! One tick of all circuits.

use std::collections::BTreeSet;

use crate::gate::{Gate, Kind, Memory};
use crate::geometry::Place;
use crate::graph::{Circuits, Id, Part};
use crate::net::{SourceId, outside};

/// What the world has to be told.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Change {
    /// A watched wire has a new level, 0 to 15.
    Cell(Place, u8),
    /// A gate gives a signal to other edges than before.
    Gate(Place),
}

impl Circuits {
    /// Begins the tick `now`: the gates that are due switch, then all that follows from it and
    /// from new inputs.
    pub fn run(&mut self, now: u64) -> Vec<Change> {
        self.refresh();
        // They all read before any of them switches.
        let mut switched = Vec::new();
        for (due, at) in self.queue.take_due(now) {
            let Some(&id) = self.ids.get(&at) else {
                continue;
            };
            let Some(gate) = self.gate(id) else {
                continue;
            };
            let memory = self.nodes.get_mut(id).memory.as_mut().expect("a gate");
            if memory.due != Some(due) {
                continue;
            }
            memory.due = None;
            let is_lit = memory.is_lit;
            let to_lit = match gate.kind {
                // Both remember what made them wait.
                Kind::Pulse | Kind::Repeater => !is_lit,
                _ => gate.is_on(self.given(id)),
            };
            switched.push((id, to_lit));
            self.edited(id);
        }
        for (id, to_lit) in switched {
            self.light(id, to_lit);
            self.pokes.push(id);
        }
        self.settle(now)
    }

    /// Goes on with the tick `now` after the world has answered with new inputs.
    pub fn settle(&mut self, now: u64) -> Vec<Change> {
        loop {
            self.refresh();
            let changed = std::mem::take(&mut self.nets.changed);
            for net in changed {
                if let Some(net) = self.nets.nets.find(net) {
                    self.to_tell.extend(&net.watched);
                    self.pokes.extend(&net.gates);
                }
            }
            if self.pokes.is_empty() {
                break;
            }
            // Here too all read first: the order of gates must not matter.
            let mut pokes = std::mem::take(&mut self.pokes);
            pokes.sort_unstable();
            pokes.dedup();
            let read: Vec<_> = pokes
                .into_iter()
                .filter_map(|id| Some((id, self.gate(id)?, self.given(id))))
                .collect();
            for (id, gate, given) in read {
                let node = self.nodes.get_mut(id);
                let (at, memory) = (node.at, node.memory.as_mut().expect("a gate"));
                if std::mem::replace(&mut memory.seen, given) != given {
                    self.moved_gates.insert(at);
                }
                self.poke(id, gate, gate.is_on(given), now);
            }
        }
        self.tell()
    }

    /// The inputs of a gate may have changed.
    fn poke(&mut self, id: Id, gate: Gate, is_on: bool, now: u64) {
        let node = self.nodes.get_mut(id);
        let (at, memory) = (node.at, node.memory.as_mut().expect("a gate"));
        let was_on = memory.was_on;
        let starts = match gate.kind {
            Kind::Pulse => {
                memory.was_on = is_on;
                is_on && !was_on && !memory.is_lit
            }
            _ => is_on != memory.is_lit && memory.due.is_none(),
        };
        let due = now + gate.delay();
        if starts {
            memory.due = Some(due);
        }
        if starts || memory.was_on != was_on {
            self.edited(id);
        }
        if !starts {
            return;
        }
        self.queue.put(due, at);
        if gate.kind == Kind::Pulse {
            self.light(id, true);
        }
    }

    /// The edges of a gate that get a signal.
    fn given(&self, id: Id) -> u8 {
        let node = self.nodes.get(id);
        let world = node.memory.as_ref().map_or([0; 4], |memory| memory.given);
        let is_given = |r: usize| {
            world[r] > 0
                || node.links[r].is_some_and(|(other, back)| match self.nodes.get(other).part {
                    Part::Wire(_) => self.signal_of(other) > 0,
                    Part::Gate(_) => self.outputs_of(other) >> back & 1 == 1,
                })
        };
        (0..4).filter(|r| is_given(*r)).map(|r| 1 << r).sum()
    }

    /// Switches a gate on or off at once.
    fn light(&mut self, id: Id, is_lit: bool) {
        let node = self.nodes.get_mut(id);
        let (at, links) = (node.at, node.links);
        let memory = node.memory.as_mut().expect("a gate");
        if memory.is_lit == is_lit {
            return;
        }
        memory.is_lit = is_lit;
        let strength = if is_lit { u8::MAX } else { 0 };
        for (source, link) in memory.sources.into_iter().zip(links) {
            let Some(source) = source else {
                continue;
            };
            self.nets.set_strength(source, strength);
            let Some((other, _)) = link else {
                continue;
            };
            match self.nodes.get(other).net {
                Some(net) => self.nets.changed.push(net),
                None => self.pokes.push(other),
            }
        }
        self.lit.insert(at);
        self.moved_gates.insert(at);
    }

    fn tell(&mut self) -> Vec<Change> {
        let mut told = Vec::new();
        let mut cells = std::mem::take(&mut self.to_tell);
        cells.sort_unstable();
        cells.dedup();
        for id in cells {
            let level = outside(self.signal_of(id));
            let node = self.nodes.get_mut(id);
            if let Some(known) = &mut node.watched
                && *known != level
            {
                *known = level;
                told.push(Change::Cell(node.at, level));
            }
        }
        let gates = std::mem::take(&mut self.lit).into_iter();
        told.extend(
            gates
                .filter(|at| self.ids.contains_key(at))
                .map(Change::Gate),
        );
        told.sort_unstable();
        told
    }

    pub fn is_watched(&self, at: Place) -> bool {
        let id = self.ids.get(&at);
        id.is_some_and(|id| self.nodes.get(*id).watched.is_some())
    }

    /// Whether the world looks at the level of the wire at `at`: something that takes a signal is
    /// beside it. What it is told starts from 0.
    pub fn watch(&mut self, at: Place, is_watched: bool) {
        let Some(&id) = self.ids.get(&at) else {
            return;
        };
        let node = self.nodes.get_mut(id);
        if node.watched.is_some() == is_watched {
            return;
        }
        node.watched = is_watched.then_some(0);
        // A net that is not built yet finds its watched wires itself.
        if let Some(net) = node.net {
            let watched = &mut self.nets.nets.get_mut(net).watched;
            if is_watched {
                watched.push(id);
                self.nets.changed.push(net);
            } else {
                watched.retain(|other| *other != id);
            }
        }
    }

    /// The edges of its face the gate at `at` gives a signal to now.
    pub fn outputs(&self, at: Place) -> u8 {
        self.ids.get(&at).map_or(0, |id| self.outputs_of(*id))
    }

    /// The edges of its face where the gate at `at` got a signal when it last looked.
    pub fn inputs_on(&self, at: Place) -> u8 {
        self.memory(at).map_or(0, |memory| memory.seen)
    }

    pub fn is_lit(&self, at: Place) -> bool {
        self.memory(at).is_some_and(|memory| memory.is_lit)
    }

    fn memory(&self, at: Place) -> Option<&Memory> {
        self.nodes.get(*self.ids.get(&at)?).memory.as_deref()
    }

    /// The gates with other `inputs_on` or `is_lit` than at the last call. One that is gone is
    /// not named.
    pub fn take_moved_gates(&mut self) -> BTreeSet<Place> {
        let mut moved = std::mem::take(&mut self.moved_gates);
        moved.retain(|at| self.ids.contains_key(at));
        moved
    }

    fn outputs_of(&self, id: Id) -> u8 {
        let is_lit = |memory: &Memory| memory.is_lit;
        match self.gate(id) {
            Some(gate) if self.nodes.get(id).memory.as_deref().is_some_and(is_lit) => {
                gate.outputs()
            }
            _ => 0,
        }
    }

    fn gate(&self, id: Id) -> Option<Gate> {
        match self.nodes.find(id)?.part {
            Part::Gate(gate) => Some(gate),
            Part::Wire(_) => None,
        }
    }

    /// The sources whose strength is not what it was at the last call. One never named here is 0.
    pub fn take_strengths(&mut self) -> Vec<(SourceId, u8)> {
        self.nets.take_moved()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::{Slot, edge};
    use crate::net::Port;
    use crate::test_world::{Flat, RED, floor, line, port};

    #[test]
    fn only_watched_cells_report_and_only_a_new_level() {
        let mut circuits = line(40);
        circuits.watch(floor(39, 0, 0), true);
        circuits.set_input(port(0), 255);
        // 255 - 39 = 216, which the world reads as 13.
        assert_eq!(circuits.run(1), [Change::Cell(floor(39, 0, 0), 13)]);
        circuits.set_input(port(0), 254);
        assert_eq!(circuits.run(2), []);
        circuits.set_input(port(0), 0);
        assert_eq!(circuits.settle(2), [Change::Cell(floor(39, 0, 0), 0)]);
    }

    #[test]
    fn a_cell_watched_late_tells_its_level() {
        let mut circuits = line(3);
        circuits.set_input(port(0), 255);
        circuits.run(1);
        circuits.watch(floor(1, 0, 0), true);
        assert_eq!(circuits.run(2), [Change::Cell(floor(1, 0, 0), 15)]);
        circuits.watch(floor(1, 0, 0), false);
        circuits.set_input(port(0), 0);
        assert_eq!(circuits.run(3), []);
    }

    #[test]
    fn a_cut_wire_tells_its_watchers() {
        let mut circuits = line(5);
        circuits.watch(floor(4, 0, 0), true);
        circuits.set_input(port(0), 255);
        circuits.run(1);
        circuits.set_part(floor(2, 0, 0), None, &crate::test_world::Flat::default());
        assert_eq!(circuits.run(2), [Change::Cell(floor(4, 0, 0), 0)]);
    }

    #[test]
    fn a_quiet_circuit_of_ten_thousand_cells_costs_nothing() {
        let mut circuits = line(10_000);
        circuits.watch(floor(200, 0, 0), true);
        circuits.set_input(port(0), 255);
        circuits.run(0);
        circuits.take_visits();
        for now in 1..=200 {
            assert!(circuits.run(now).is_empty());
        }
        assert_eq!(circuits.take_visits(), 0);
    }

    #[test]
    fn strengths_are_told_once() {
        let mut circuits = line(3);
        circuits.set_input(port(0), 255);
        circuits.run(0);
        let told = circuits.take_strengths();
        assert_eq!(told.iter().map(|(_, s)| *s).collect::<Vec<_>>(), [255]);
        circuits.set_input(port(0), 0);
        circuits.set_input(port(0), 255);
        circuits.run(1);
        assert_eq!(circuits.take_strengths(), []);
        circuits.set_input(port(0), 17);
        circuits.run(2);
        assert_eq!(circuits.take_strengths(), [(told[0].0, 17)]);
    }

    /// A buffer on the floor; what it reads is behind it, at edge 2.
    fn buffer() -> (Circuits, Place, Port) {
        let at = floor(0, 0, 0);
        let gate = Gate {
            kind: Kind::Buffer,
            turn: 0,
            mode: 0,
        };
        let mut circuits = Circuits::new();
        circuits.set_part(at, Some(Part::Gate(gate)), &Flat::default());
        circuits.run(0);
        circuits.take_moved_gates();
        (circuits, at, Port { at, edge: Some(2) })
    }

    #[test]
    fn an_input_is_seen_at_once_and_the_output_after_the_delay() {
        let (mut circuits, at, back) = buffer();
        circuits.set_input(back, 255);
        circuits.run(1);
        assert_eq!(
            (circuits.inputs_on(at), circuits.is_lit(at)),
            (0b100, false)
        );
        assert_eq!(circuits.take_moved_gates(), BTreeSet::from([at]));
        assert_eq!(circuits.take_moved_gates(), BTreeSet::new());
        circuits.run(2);
        assert_eq!(circuits.take_moved_gates(), BTreeSet::new());
        circuits.run(3);
        assert!(circuits.is_lit(at));
        assert_eq!(circuits.take_moved_gates(), BTreeSet::from([at]));
    }

    #[test]
    fn a_wire_taken_away_darkens_the_input() {
        let (mut circuits, at, _) = buffer();
        let Slot::Face(face) = at.slot else {
            unreachable!()
        };
        let wire = Place {
            pos: edge(face, 2).step(at.pos),
            ..at
        };
        circuits.set_part(wire, RED, &Flat::default());
        let source = Port {
            at: wire,
            edge: None,
        };
        circuits.set_input(source, 255);
        circuits.run(1);
        assert_eq!(circuits.inputs_on(at), 0b100);
        circuits.take_moved_gates();
        circuits.set_part(wire, None, &Flat::default());
        circuits.settle(1);
        assert_eq!(circuits.inputs_on(at), 0);
        assert_eq!(circuits.take_moved_gates(), BTreeSet::from([at]));
    }

    #[test]
    fn a_loaded_gate_knows_its_inputs() {
        let (mut circuits, at, back) = buffer();
        circuits.set_input(back, 255);
        circuits.run(1);
        let records = circuits.encode();
        let records: Vec<&[u8]> = records.iter().map(|record| &record[..]).collect();
        let (mut loaded, broken) = Circuits::decode(&records);
        assert!(broken.is_empty());
        loaded.run(2);
        assert_eq!(loaded.inputs_on(at), 0b100);
        assert_eq!(loaded.take_moved_gates(), BTreeSet::from([at]));
    }

    #[test]
    fn a_quiet_gate_is_not_named() {
        let (mut circuits, _, back) = buffer();
        circuits.set_input(back, 255);
        for now in 1..4 {
            circuits.run(now);
        }
        circuits.take_moved_gates();
        for now in 4..204 {
            circuits.run(now);
            assert!(circuits.take_moved_gates().is_empty());
        }
    }
}
