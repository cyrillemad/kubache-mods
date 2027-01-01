//! Wires and gates as a block of a scene. Each side that has a part is a property of its state, so
//! that a storyboard sets, changes and restores them as any other block:
//! `down=red_alloy_wire`, `east=or_gate.3.0` (the gate, its turn and its mode).

use std::collections::BTreeMap;

use circuit_rules::geometry::Side;
use circuit_rules::graph::Part;
use circuits::parts::{PARTS, item_id, part};
use create_engine::ponder::world::State;

pub const ID: &str = "kubache_circuits:wiring";
const NAMESPACE: &str = "kubache_circuits:";

fn key(side: Side) -> &'static str {
    match side {
        Side::Down => "down",
        Side::Up => "up",
        Side::North => "north",
        Side::South => "south",
        Side::West => "west",
        Side::East => "east",
    }
}

fn written(part: Part) -> String {
    let id = item_id(part);
    let name = id.trim_start_matches(NAMESPACE);
    match part {
        Part::Wire(_) => name.to_owned(),
        Part::Gate(gate) => format!("{name}.{}.{}", gate.turn, gate.mode),
    }
}

fn read(text: &str) -> Option<Part> {
    let mut words = text.split('.');
    let id = format!("{NAMESPACE}{}", words.next()?);
    let mut part = (0..PARTS).map(part).find(|part| item_id(*part) == id)?;
    if let Part::Gate(gate) = &mut part {
        gate.turn = words.next()?.parse().ok().filter(|turn| *turn < 4)?;
        gate.mode = words.next()?.parse().ok()?;
        if gate.mode >= gate.modes() {
            return None;
        }
    }
    Some(part)
}

/// The block with these parts.
pub fn block(parts: &[(Side, Part)]) -> State {
    let block = State::of(ID);
    parts
        .iter()
        .fold(block, |block, (side, part)| with(block, *side, Some(*part)))
}

/// The block with this part, or none, on a side.
pub fn with(mut block: State, side: Side, part: Option<Part>) -> State {
    block.props.remove(key(side));
    match part {
        Some(part) => block.with(key(side), written(part)),
        None => block,
    }
}

/// The parts of a block; none of another mod's.
pub fn parts(block: &State) -> BTreeMap<Side, Part> {
    let sides = Side::ALL.into_iter().filter(|_| block.name == ID);
    sides
        .filter_map(|side| Some((side, read(block.get(key(side))?)?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_is_read_back() {
        for n in 0..PARTS {
            let mut all = vec![part(n)];
            if let Part::Gate(gate) = part(n) {
                let turned =
                    (0..4).flat_map(|turn| (0..gate.modes()).map(move |mode| (turn, mode)));
                let turned = turned.map(|(turn, mode)| {
                    Part::Gate(circuit_rules::gate::Gate { turn, mode, ..gate })
                });
                all = turned.collect();
            }
            for part in all {
                let laid = BTreeMap::from([(Side::Down, part), (Side::East, part)]);
                let both: Vec<_> = laid.clone().into_iter().collect();
                assert_eq!(parts(&block(&both)), laid);
                let one = with(block(&both), Side::Down, None);
                assert_eq!(parts(&one), BTreeMap::from([(Side::East, part)]));
            }
        }
        assert!(parts(&State::of("minecraft:stone").with("down", "red_alloy_wire")).is_empty());
    }
}
