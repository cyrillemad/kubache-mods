//! Which gates are to switch, and when.

use std::collections::BTreeMap;

use crate::geometry::Place;

#[derive(Debug, Default)]
pub(crate) struct Queue(BTreeMap<u64, Vec<Place>>);

impl Queue {
    pub fn put(&mut self, due: u64, at: Place) {
        self.0.entry(due).or_default().push(at);
    }

    /// Everything that is due by `now`. A gate may have gone or have another time by then.
    pub fn take_due(&mut self, now: u64) -> Vec<(u64, Place)> {
        let mut due = Vec::new();
        while let Some(first) = self.0.first_entry().filter(|first| *first.key() <= now) {
            let (time, mut places) = first.remove_entry();
            places.sort_unstable();
            due.extend(places.into_iter().map(|at| (time, at)));
        }
        due
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use crate::gate::{Gate, Kind};
    use crate::geometry::{Place, Side};
    use crate::graph::{Circuits, Part};
    use crate::net::Port;
    use crate::run::Change;
    use crate::test_world::{Dice, Flat, RED, face, floor};

    fn gate(kind: Kind, turn: u8) -> Option<Part> {
        Some(Part::Gate(Gate {
            kind,
            turn,
            mode: 0,
        }))
    }

    /// Ticks at which what the gate at `at` gives has changed.
    fn flips(circuits: &mut Circuits, at: Place, ticks: std::ops::Range<u64>) -> Vec<u64> {
        let mut old = circuits.outputs(at);
        let mut flips = Vec::new();
        for now in ticks {
            circuits.run(now);
            if circuits.outputs(at) != old {
                old = circuits.outputs(at);
                flips.push(now);
            }
        }
        flips
    }

    /// A gate that looks south, and a wire from its front round to its back.
    fn ring(kind: Kind) -> Vec<(Place, Option<Part>)> {
        let wires = [(0, 1), (1, 1), (1, 0), (1, -1), (0, -1)];
        let wires = wires.map(|(x, z)| (floor(x, 0, z), RED));
        [(floor(0, 0, 0), gate(kind, 0))]
            .into_iter()
            .chain(wires)
            .collect()
    }

    #[test]
    fn a_not_fed_by_itself_flips_every_two_ticks() {
        let mut circuits = Circuits::new();
        // Only the front gives: the wire goes past the right and the left.
        let not = Part::Gate(Gate {
            kind: Kind::Not,
            turn: 0,
            mode: 5,
        });
        for (at, part) in ring(Kind::Not) {
            let part = if at == floor(0, 0, 0) {
                Some(not)
            } else {
                part
            };
            circuits.set_part(at, part, &Flat::default());
        }
        let found = flips(&mut circuits, floor(0, 0, 0), 0..21);
        assert_eq!(found, (1..=10).map(|n| n * 2).collect::<Vec<_>>());
    }

    /// Two buffers in a row: the one behind sees the first only in the next tick.
    fn chain() -> Vec<(Place, Option<Part>)> {
        vec![
            (floor(0, 0, 0), gate(Kind::Buffer, 0)),
            (floor(0, 0, 1), RED),
            (floor(0, 0, 2), gate(Kind::Buffer, 0)),
            (floor(0, 0, 3), gate(Kind::Repeater, 0)),
            (floor(0, 0, 4), RED),
            (floor(1, 0, 1), gate(Kind::Not, 3)),
        ]
    }

    #[test]
    fn gates_of_one_tick_do_not_see_each_other() {
        let mut circuits = Circuits::new();
        for (at, part) in chain() {
            circuits.set_part(at, part, &Flat::default());
        }
        circuits.run(0);
        circuits.set_input(
            Port {
                at: floor(0, 0, 0),
                edge: Some(2),
            },
            255,
        );
        let mut other = circuits_like(&chain(), 0);
        let first = flips(&mut circuits, floor(0, 0, 0), 10..20);
        let second = flips(&mut other, floor(0, 0, 2), 10..20);
        assert_eq!((first, second), (vec![12], vec![14]));
    }

    fn circuits_like(parts: &[(Place, Option<Part>)], now: u64) -> Circuits {
        let mut circuits = Circuits::new();
        for (at, part) in parts {
            circuits.set_part(*at, *part, &Flat::default());
        }
        circuits.run(now);
        circuits.set_input(
            Port {
                at: floor(0, 0, 0),
                edge: Some(2),
            },
            255,
        );
        circuits
    }

    #[test]
    fn the_order_of_parts_changes_nothing() {
        let mut dice = Dice(77);
        let all: Vec<_> = chain().into_iter().map(|(at, _)| at).collect();
        let mut expected = None;
        for _ in 0..50 {
            let mut parts = chain();
            for i in (1..parts.len()).rev() {
                parts.swap(i, dice.roll(i as u32 + 1) as usize);
            }
            let mut circuits = circuits_like(&parts, 0);
            let story: Vec<_> = (1..40)
                .map(|now| {
                    circuits.run(now);
                    all.iter()
                        .map(|at| (circuits.outputs(*at), circuits.signal(*at)))
                        .collect::<Vec<_>>()
                })
                .collect();
            assert_eq!(*expected.get_or_insert_with(|| story.clone()), story);
        }
    }

    #[test]
    fn a_late_run_catches_up() {
        let mut circuits = circuits_like(&chain(), 0);
        circuits.run(10);
        assert_eq!(circuits.outputs(floor(0, 0, 0)), 0);
        circuits.run(100);
        assert_ne!(circuits.outputs(floor(0, 0, 0)), 0);
    }

    #[test]
    fn a_gate_taken_away_is_not_waited_for() {
        let mut circuits = circuits_like(&chain(), 0);
        circuits.run(10);
        circuits.set_part(floor(0, 0, 0), None, &Flat::default());
        circuits.set_part(floor(0, 0, 0), RED, &Flat::default());
        for now in 11..20 {
            circuits.run(now);
        }
        assert_eq!(circuits.signal(floor(0, 0, 1)), 0);
    }

    #[test]
    fn a_new_mode_keeps_what_the_gate_remembers() {
        let mut circuits = circuits_like(&chain(), 0);
        for now in 1..10 {
            circuits.run(now);
        }
        let Some(Part::Gate(gate)) = circuits.part(floor(0, 0, 0)).copied() else {
            panic!("no gate");
        };
        // The right output is switched off, the front stays lit.
        circuits.set_part(
            floor(0, 0, 0),
            Some(Part::Gate(gate.next_mode())),
            &Flat::default(),
        );
        circuits.run(10);
        assert_eq!(circuits.outputs(floor(0, 0, 0)) & 1, 1);
        assert_eq!(circuits.signal(floor(0, 0, 1)), 255);
        circuits.run(12);
        assert_eq!(circuits.outputs(floor(0, 0, 0)), 0b1001);
    }

    #[test]
    fn a_changed_gate_is_told() {
        let mut circuits = circuits_like(&chain(), 0);
        let told: Vec<_> = (1..20).flat_map(|now| circuits.run(now)).collect();
        assert!(told.contains(&Change::Gate(floor(0, 0, 0))));
    }

    #[test]
    fn random_circuits_do_not_depend_on_the_order() {
        for seed in 1..=60 {
            let mut dice = Dice(seed * 15_485_863);
            let mut parts = BTreeMap::new();
            for _ in 0..60 {
                let part = if dice.roll(3) == 0 {
                    dice.gate()
                } else {
                    dice.wire()
                };
                parts.insert(dice.place(3), part);
            }
            let parts: Vec<_> = parts.into_iter().collect();
            let story = |parts: &[(Place, Part)], from: u64| {
                let mut dice = Dice(from);
                let mut circuits = Circuits::new();
                for (at, part) in parts {
                    circuits.set_part(*at, Some(*part), &Flat::default());
                    circuits.watch(*at, true);
                }
                let mut places: Vec<_> = parts.iter().map(|(at, _)| *at).collect();
                places.sort_unstable();
                let ticks = (0..60).map(|now| {
                    let at = places[dice.roll(places.len() as u32) as usize];
                    let edge = Some(dice.roll(4) as u8);
                    circuits.set_input(Port { at, edge }, (dice.roll(2) * 200) as u8);
                    let told = circuits.run(now);
                    let given: Vec<_> = places.iter().map(|at| circuits.outputs(*at)).collect();
                    let signals: Vec<_> = places.iter().map(|at| circuits.signal(*at)).collect();
                    (told, given, signals)
                });
                ticks.collect::<Vec<_>>()
            };
            let expected = story(&parts, seed);
            assert!(
                expected
                    .iter()
                    .any(|(_, given, _)| given.iter().any(|edges| *edges != 0))
            );
            let mut shuffled = parts.clone();
            for i in (1..shuffled.len()).rev() {
                shuffled.swap(i, dice.roll(i as u32 + 1) as usize);
            }
            assert_eq!(story(&shuffled, seed), expected, "seed {seed}");
        }
    }

    #[test]
    fn only_a_used_edge_is_linked() {
        let mut circuits = Circuits::new();
        circuits.set_part(floor(0, 0, 0), gate(Kind::Xor, 0), &Flat::default());
        // Its back, which it does not use, and its front.
        circuits.set_part(floor(0, 0, -1), RED, &Flat::default());
        circuits.set_part(floor(0, 0, 1), RED, &Flat::default());
        assert_eq!(circuits.links(floor(0, 0, 0)), [floor(0, 0, 1)]);
    }

    #[test]
    fn two_gates_do_not_meet_round_a_corner() {
        let beside = face([1, -1, 0], Side::West);
        let mut circuits = Circuits::new();
        circuits.set_part(floor(0, 0, 0), gate(Kind::Buffer, 0), &Flat::default());
        circuits.set_part(beside, gate(Kind::Buffer, 0), &Flat::default());
        assert_eq!(circuits.links(beside), []);
        circuits.set_part(beside, RED, &Flat::default());
        assert_eq!(circuits.links(beside), [floor(0, 0, 0)]);
    }

    #[test]
    fn a_source_that_is_gone_is_told_as_dark() {
        let mut circuits = circuits_like(
            &[
                (floor(0, 0, 0), gate(Kind::Buffer, 0)),
                (floor(0, 0, 1), RED),
            ],
            0,
        );
        for now in 1..5 {
            circuits.run(now);
        }
        let lit = circuits.take_strengths();
        assert!(!lit.is_empty() && lit.iter().all(|(_, strength)| *strength == 255));
        circuits.set_part(floor(0, 0, 0), None, &Flat::default());
        circuits.run(5);
        let dark: Vec<_> = lit.iter().map(|(source, _)| (*source, 0)).collect();
        assert_eq!(circuits.take_strengths(), dark);
    }
}
