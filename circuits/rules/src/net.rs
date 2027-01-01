//! Nets: wires that carry one signal.
//!
//! The strength of a signal belongs to its source. A wire keeps which sources reach it and how far
//! away they are, so a new strength is one number and no wire is touched:
//! `signal = max(strength - distance)`.

use std::collections::BTreeSet;

use crate::geometry::Place;
use crate::graph::{Circuits, Id, Part};

/// A wire with more sources than this keeps its signal instead of them.
pub const MOST_PAIRS: usize = 16;

/// Where something outside the graph gives a signal: to a wire, or to an edge of a gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Port {
    pub at: Place,
    pub edge: Option<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SourceId(pub u32);

/// What the world reads of a signal, 0 to 15.
pub fn outside(signal: u8) -> u8 {
    signal.div_ceil(17)
}

#[derive(Debug, Default)]
pub(crate) struct Net {
    cells: Vec<Id>,
    /// Its wires the world looks at.
    pub watched: Vec<Id>,
    /// The gates that listen to it.
    pub gates: Vec<Id>,
    /// Too many sources for pairs: each cell keeps its signal.
    is_dense: bool,
    /// A part or a link of it has changed since it was built.
    is_stale: bool,
}

/// What a wire knows of its signal.
#[derive(Debug)]
pub(crate) enum Feed {
    Pairs(Vec<(SourceId, u8)>),
    Ready(u8),
}

#[derive(Debug, Default)]
pub(crate) struct Nets {
    pub nets: Slab<Net>,
    strengths: Slab<u8>,
    /// Sources that may have a new strength, and the last one told, by number.
    moved: Vec<u32>,
    told: Vec<u8>,
    /// Cells whose net has to be built again.
    stale: Vec<Id>,
    /// Nets a source of which has changed.
    pub changed: Vec<u32>,
    visits: u64,
    /// Wires with other sources, or another ready signal, than when this was last taken.
    redrawn: Vec<Id>,
    /// Marks the cells of one walk.
    walk: u32,
}

/// Values by number; the numbers of those taken out are used again.
#[derive(Debug)]
pub(crate) struct Slab<T> {
    values: Vec<Option<T>>,
    free: Vec<u32>,
}

impl<T> Default for Slab<T> {
    fn default() -> Self {
        Slab {
            values: Vec::new(),
            free: Vec::new(),
        }
    }
}

impl<T> Slab<T> {
    pub fn put(&mut self, value: T) -> u32 {
        let id = self.free.pop().unwrap_or_else(|| {
            self.values.push(None);
            self.values.len() as u32 - 1
        });
        self.values[id as usize] = Some(value);
        id
    }

    /// One more than the highest number ever given.
    pub fn len(&self) -> u32 {
        self.values.len() as u32
    }

    pub fn take(&mut self, id: u32) -> Option<T> {
        let value = self.values.get_mut(id as usize)?.take()?;
        self.free.push(id);
        Some(value)
    }

    pub fn find(&self, id: u32) -> Option<&T> {
        self.values.get(id as usize)?.as_ref()
    }

    pub fn get(&self, id: u32) -> &T {
        self.find(id).expect("a live number")
    }

    pub fn get_mut(&mut self, id: u32) -> &mut T {
        self.values[id as usize].as_mut().expect("a live number")
    }
}

impl Nets {
    pub fn add_source(&mut self, strength: u8) -> SourceId {
        let source = self.strengths.put(strength);
        self.moved.push(source);
        SourceId(source)
    }

    pub fn remove_source(&mut self, source: SourceId) {
        self.strengths.take(source.0);
        self.moved.push(source.0);
    }

    /// Returns whether it is a new one.
    pub fn set_strength(&mut self, source: SourceId, strength: u8) -> bool {
        let old = std::mem::replace(self.strengths.get_mut(source.0), strength);
        if old != strength {
            self.moved.push(source.0);
        }
        old != strength
    }

    pub fn take_moved(&mut self) -> Vec<(SourceId, u8)> {
        let mut moved = std::mem::take(&mut self.moved);
        moved.sort_unstable();
        moved.dedup();
        moved.retain(|source| {
            let id = *source as usize;
            if self.told.len() <= id {
                self.told.resize(id + 1, 0);
            }
            let strength = self.strengths.find(*source).copied().unwrap_or(0);
            std::mem::replace(&mut self.told[id], strength) != strength
        });
        let named = |source: u32| (SourceId(source), self.told[source as usize]);
        moved.into_iter().map(named).collect()
    }
}

impl Circuits {
    /// What the world gives at `port`, 0 to 255.
    pub fn set_input(&mut self, port: Port, strength: u8) {
        let Some(&id) = self.ids.get(&port.at) else {
            return;
        };
        let node = self.nodes.get_mut(id);
        if let Some(memory) = &mut node.memory {
            let Some(r) = port.edge else {
                return;
            };
            let given = &mut memory.given[usize::from(r & 3)];
            if std::mem::replace(given, strength) != strength {
                self.pokes.push(id);
                self.edited(id);
            }
            return;
        }
        match node.input {
            Some(source) => {
                if self.nets.set_strength(source, strength) {
                    self.nets.changed.extend(node.net);
                    self.edited(id);
                }
            }
            // Kept once it is there, so that a lever builds no net again.
            None if strength > 0 => {
                node.input = Some(self.nets.add_source(strength));
                self.spoil(id);
            }
            None => {}
        }
    }

    pub fn strength(&self, source: SourceId) -> u8 {
        self.nets.strengths.find(source.0).copied().unwrap_or(0)
    }

    /// The sources that reach the wire at `at`, and how far they are. `None`: there are too many,
    /// take its `signal`.
    pub fn pairs(&self, at: Place) -> Option<&[(SourceId, u8)]> {
        match &self.nodes.get(*self.ids.get(&at)?).feed {
            Feed::Pairs(pairs) => Some(pairs),
            Feed::Ready(_) => None,
        }
    }

    /// The signal of the wire at `at`.
    pub fn signal(&self, at: Place) -> u8 {
        self.ids.get(&at).map_or(0, |id| self.signal_of(*id))
    }

    pub(crate) fn signal_of(&self, id: Id) -> u8 {
        let node = self.nodes.get(id);
        if node.memory.is_some() {
            return 0;
        }
        if node.net.is_none_or(|net| self.nets.nets.get(net).is_stale) {
            return self.signal_by_walking(id);
        }
        match &node.feed {
            Feed::Pairs(pairs) => {
                let signals = pairs
                    .iter()
                    .map(|(s, far)| self.strength(*s).saturating_sub(*far));
                signals.max().unwrap_or(0)
            }
            Feed::Ready(signal) => *signal,
        }
    }

    /// For a wire whose net is not built yet.
    fn signal_by_walking(&self, id: Id) -> u8 {
        let mut seen = std::collections::HashSet::from([id]);
        let (mut ring, mut best) = (vec![id], 0);
        for far in 0..u8::MAX {
            if ring.is_empty() || best >= u8::MAX - far {
                break;
            }
            let mut next = Vec::new();
            for id in ring {
                for source in self.sources_at(id) {
                    best = best.max(self.strength(source).saturating_sub(far));
                }
                next.extend(self.wires_beside(id).filter(|id| seen.insert(*id)));
            }
            ring = next;
        }
        best
    }

    fn wires_beside(&self, id: Id) -> impl Iterator<Item = Id> + use<> {
        let links = self.nodes.get(id).links.map(|link| {
            let (other, _) = link?;
            self.nodes.get(other).memory.is_none().then_some(other)
        });
        links.into_iter().flatten()
    }

    /// What gives a signal right to this wire: the world and the gates at its edges.
    fn sources_at(&self, id: Id) -> impl Iterator<Item = SourceId> + use<> {
        let node = self.nodes.get(id);
        let gates = node.links.map(|link| {
            let (other, back) = link?;
            self.nodes.get(other).memory.as_ref()?.sources[usize::from(back)]
        });
        gates.into_iter().chain([node.input]).flatten()
    }

    /// What `id` touches or gives has changed.
    pub(crate) fn spoil(&mut self, id: Id) {
        self.loosen(id, false);
        let node = self.nodes.get(id);
        if node.memory.is_some() {
            self.pokes.push(id);
            return;
        }
        if let Some(net) = node.net {
            self.nets.nets.get_mut(net).is_stale = true;
        }
        self.nets.stale.push(id);
    }

    /// Lets go of what `id` has, before it is taken out of the graph.
    pub(crate) fn forget(&mut self, id: Id) {
        self.spoil(id);
        let node = self.nodes.get(id);
        let given = node.memory.as_ref().map_or([None; 4], |gate| gate.sources);
        for source in given.into_iter().chain([node.input]).flatten() {
            self.nets.remove_source(source);
        }
    }

    /// Builds the nets that need it. After this `nets.changed` has each net once.
    pub(crate) fn refresh(&mut self) {
        self.build_nets();
        self.nets.changed.sort_unstable();
        self.nets.changed.dedup();
        for i in 0..self.nets.changed.len() {
            let net = self.nets.changed[i];
            if self.nets.nets.find(net).is_some_and(|net| net.is_dense) {
                self.fill(net);
            }
        }
    }

    /// The wires whose `pairs` may have changed since the last call, or whose signal did where
    /// there are no pairs. One that is gone is not named.
    pub fn take_redrawn(&mut self) -> BTreeSet<Place> {
        let redrawn = std::mem::take(&mut self.nets.redrawn);
        let places = redrawn.into_iter();
        places
            .filter_map(|id| Some(self.nodes.find(id)?.at))
            .collect()
    }

    /// The wires visited since the last call.
    pub fn take_visits(&mut self) -> u64 {
        std::mem::take(&mut self.nets.visits)
    }

    fn build_nets(&mut self) {
        let mut old = Vec::new();
        for seed in std::mem::take(&mut self.nets.stale) {
            let Some(node) = self.nodes.find(seed) else {
                continue;
            };
            let is_built = |net| !self.nets.nets.get(net).is_stale;
            if node.memory.is_some() || node.net.is_some_and(is_built) {
                continue;
            }
            let net = self.nets.nets.put(Net::default());
            let mut cells = vec![seed];
            old.extend(self.nodes.get_mut(seed).net.replace(net));
            let mut next = 0;
            while let Some(&cell) = cells.get(next) {
                next += 1;
                for beside in self.wires_beside(cell) {
                    let of = &mut self.nodes.get_mut(beside).net;
                    if *of != Some(net) {
                        old.extend(of.replace(net));
                        cells.push(beside);
                    }
                }
            }
            self.nets.visits += cells.len() as u64;
            self.feed(net, cells);
        }
        old.sort_unstable();
        old.dedup();
        for net in old {
            self.nets.nets.take(net);
        }
    }

    /// Works out how the sources of a new net reach its cells.
    fn feed(&mut self, net: u32, cells: Vec<Id>) {
        let (mut inputs, mut watched, mut gates) = (Vec::new(), Vec::new(), Vec::new());
        for id in &cells {
            inputs.extend(self.sources_at(*id).map(|source| (source, *id)));
            let node = self.nodes.get(*id);
            watched.extend(node.watched.map(|_| *id));
            for (other, back) in node.links.iter().flatten() {
                if let Part::Gate(gate) = self.nodes.get(*other).part
                    && gate.inputs() >> back & 1 == 1
                {
                    gates.push(*other);
                }
            }
        }
        let is_dense = inputs.len() > MOST_PAIRS;
        for id in &cells {
            self.nodes.get_mut(*id).feed = Feed::Pairs(Vec::new());
        }
        *self.nets.nets.get_mut(net) = Net {
            cells,
            watched,
            gates,
            is_dense,
            is_stale: false,
        };
        self.nets.changed.push(net);
        // One with many sources is filled with the other changed nets.
        if !is_dense {
            let cells = &self.nets.nets.get(net).cells;
            self.nets.redrawn.extend(cells);
            for (source, id) in inputs {
                self.spread(source, id);
            }
        }
    }

    /// Tells the wires around `from` how far `source` is.
    fn spread(&mut self, source: SourceId, from: Id) {
        self.nets.walk += 1;
        let walk = self.nets.walk;
        self.nodes.get_mut(from).walk = walk;
        let mut ring = vec![from];
        for far in 0..u8::MAX {
            let mut next = Vec::new();
            for id in ring {
                self.nets.visits += 1;
                if let Feed::Pairs(pairs) = &mut self.nodes.get_mut(id).feed {
                    pairs.push((source, far));
                }
                for beside in self.wires_beside(id) {
                    let node = self.nodes.get_mut(beside);
                    if node.walk != walk {
                        node.walk = walk;
                        next.push(beside);
                    }
                }
            }
            ring = next;
            if ring.is_empty() {
                break;
            }
        }
    }

    /// Works out the signals of a net with many sources, from the strongest down.
    fn fill(&mut self, net: u32) {
        let cells = std::mem::take(&mut self.nets.nets.get_mut(net).cells);
        self.nets.visits += cells.len() as u64;
        let mut by_signal: Vec<Vec<Id>> = vec![Vec::new(); 256];
        let mut before = Vec::with_capacity(cells.len());
        for id in &cells {
            let feed = &mut self.nodes.get_mut(*id).feed;
            before.push(match std::mem::replace(feed, Feed::Ready(0)) {
                Feed::Ready(signal) => Some(signal),
                Feed::Pairs(_) => None,
            });
            for source in self.sources_at(*id) {
                by_signal[usize::from(self.strength(source))].push(*id);
            }
        }
        for signal in (1..=u8::MAX).rev() {
            for id in std::mem::take(&mut by_signal[usize::from(signal)]) {
                let Feed::Ready(known) = &mut self.nodes.get_mut(id).feed else {
                    continue;
                };
                if *known < signal {
                    *known = signal;
                    by_signal[usize::from(signal) - 1].extend(self.wires_beside(id));
                }
            }
        }
        for (id, before) in cells.iter().zip(before) {
            let is_same =
                matches!(self.nodes.get(*id).feed, Feed::Ready(now) if Some(now) == before);
            if !is_same {
                self.nets.redrawn.push(*id);
            }
        }
        self.nets.nets.get_mut(net).cells = cells;
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, VecDeque};

    use super::*;
    use crate::geometry::Place;
    use crate::graph::Circuits;
    use crate::test_world::{Dice, Flat, RED, floor, line, port};

    #[test]
    fn outside_levels() {
        assert_eq!(
            [0, 1, 17, 18, 238, 239, 255].map(outside),
            [0, 1, 1, 2, 14, 15, 15]
        );
    }

    fn signals<const N: usize>(circuits: &Circuits, at: [i32; N]) -> [u8; N] {
        at.map(|x| circuits.signal(floor(x, 0, 0)))
    }

    #[test]
    fn strength_drops_by_one_a_step() {
        let mut circuits = line(300);
        circuits.set_input(port(0), 255);
        for _ in 0..2 {
            let found = signals(&circuits, [0, 1, 10, 254, 255, 299]);
            assert_eq!(found, [255, 254, 245, 1, 0, 0]);
            circuits.run(1);
        }
    }

    #[test]
    fn the_strongest_source_wins_by_distance() {
        let mut circuits = line(21);
        circuits.set_input(port(0), 100);
        circuits.set_input(port(20), 90);
        for _ in 0..2 {
            assert_eq!(signals(&circuits, [0, 5, 15, 20]), [100, 95, 85, 90]);
            circuits.run(1);
        }
    }

    #[test]
    fn a_wire_knows_its_sources_by_distance() {
        let mut circuits = line(21);
        circuits.set_input(port(0), 100);
        circuits.set_input(port(20), 90);
        circuits.run(1);
        let pairs = circuits.pairs(floor(5, 0, 0)).unwrap();
        let mut told: Vec<_> = pairs
            .iter()
            .map(|(s, d)| (circuits.strength(*s), *d))
            .collect();
        told.sort_unstable();
        assert_eq!(told, [(90, 15), (100, 5)]);
    }

    #[test]
    fn a_lever_flip_touches_no_wire() {
        let mut circuits = line(1000);
        circuits.set_input(port(0), 255);
        circuits.run(0);
        assert!(circuits.take_visits() >= 1000);
        for now in 1..10 {
            circuits.set_input(port(0), if now % 2 == 0 { 255 } else { 0 });
            circuits.run(now);
            assert_eq!(
                circuits.signal(floor(3, 0, 0)),
                if now % 2 == 0 { 252 } else { 0 }
            );
        }
        assert_eq!(circuits.take_visits(), 0);
    }

    #[test]
    fn a_batch_of_wires_is_one_rebuild() {
        let mut circuits = line(2000);
        circuits.run(0);
        assert!(circuits.take_visits() < 5000);
    }

    #[test]
    fn many_sources_are_as_right_as_few() {
        let mut circuits = line(60);
        for x in 0..60 {
            circuits.set_input(port(x), 10 + (x * 37 % 100) as u8);
        }
        circuits.run(0);
        assert!(circuits.pairs(floor(5, 0, 0)).is_none());
        let strength = |x: i32| 10 + x * 37 % 100;
        for x in 0..60 {
            let best = (0..60).map(|s| strength(s) - (s - x).abs()).max().unwrap();
            assert_eq!(i32::from(circuits.signal(floor(x, 0, 0))), best);
        }
        circuits.set_input(port(30), 255);
        circuits.run(1);
        assert_eq!(circuits.signal(floor(0, 0, 0)), 225);
    }

    #[test]
    fn breaking_a_wire_cuts_the_signal() {
        let mut circuits = line(10);
        circuits.set_input(port(0), 255);
        circuits.run(0);
        circuits.set_part(floor(5, 0, 0), None, &Flat::default());
        for now in 1..3 {
            assert_eq!(signals(&circuits, [4, 5, 6]), [251, 0, 0]);
            circuits.run(now);
        }
        circuits.set_part(floor(5, 0, 0), RED, &Flat::default());
        circuits.run(3);
        assert_eq!(signals(&circuits, [4, 5, 6]), [251, 250, 249]);
    }

    /// The signal of every wire by walking from every input, with nothing kept.
    fn by_hand(circuits: &Circuits, inputs: &BTreeMap<Place, u8>, at: &[Place]) -> Vec<u8> {
        let mut best: BTreeMap<Place, u8> = BTreeMap::new();
        for (from, strength) in inputs {
            let mut seen = BTreeMap::from([(*from, 0u8)]);
            let mut queue = VecDeque::from([*from]);
            while let Some(here) = queue.pop_front() {
                let signal = strength.saturating_sub(seen[&here]);
                let known = best.entry(here).or_default();
                *known = signal.max(*known);
                for next in circuits.links(here) {
                    if signal > 1 && !seen.contains_key(&next) {
                        seen.insert(next, seen[&here] + 1);
                        queue.push_back(next);
                    }
                }
            }
        }
        at.iter()
            .map(|at| best.get(at).copied().unwrap_or(0))
            .collect()
    }

    #[test]
    fn random_edits_match_a_full_rebuild() {
        for seed in 1..=200 {
            let mut dice = Dice(seed * 104_729);
            let mut circuits = Circuits::new();
            let mut inputs = BTreeMap::new();
            let mut parts = Vec::new();
            for now in 0..100 {
                let at = dice.place(4);
                match dice.roll(5) {
                    0 => {
                        circuits.set_part(at, None, &Flat::default());
                        parts.retain(|other| *other != at);
                        inputs.remove(&at);
                    }
                    1 if !parts.is_empty() => {
                        let at = parts[dice.roll(parts.len() as u32) as usize];
                        // Weak ones, so that distance decides.
                        let strength = dice.roll(12) as u8;
                        circuits.set_input(Port { at, edge: None }, strength);
                        inputs.insert(at, strength);
                    }
                    _ if circuits.part(at).is_none() => {
                        circuits.set_part(at, Some(dice.wire()), &Flat::default());
                        parts.push(at);
                    }
                    _ => {}
                }
                if dice.roll(3) == 0 {
                    circuits.run(now);
                }
                let found: Vec<_> = parts.iter().map(|at| circuits.signal(*at)).collect();
                assert_eq!(
                    found,
                    by_hand(&circuits, &inputs, &parts),
                    "seed {seed}, edit {now}"
                );
            }
        }
    }
}
