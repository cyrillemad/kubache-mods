//! What a click on a part does: the wrench of Create turns a gate and takes parts away, an empty
//! hand sets a gate to its next mode.

use circuit_rules::gate::{Gate, Kind};
use circuit_rules::geometry::{Pos, Slot};
use circuit_rules::graph::Part;
use mod_api::{
    Flow, Hand, Host, HostSide, Identifier, InteractionResult, ItemStack, LevelRef, PlayerRef,
    RightClickBlockEvent, ServerHost, SoundSource, Text,
};

use crate::place::{self, find};

const WRENCH: &str = "c:tools/wrench";

/// What a player has in the main hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Wrench,
    /// Nothing.
    Hand,
    Other,
}

/// What a click does; the part is as it will be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Turn(Part),
    Mode(Part),
    Take,
}

pub fn action(part: Part, tool: Tool, is_sneaking: bool) -> Option<Action> {
    let gate = match part {
        Part::Gate(gate) => Some(gate),
        Part::Wire(_) => None,
    };
    match tool {
        Tool::Wrench if is_sneaking => Some(Action::Take),
        Tool::Wrench => gate.map(|gate| {
            let turn = (gate.turn + 1) % 4;
            Action::Turn(Part::Gate(Gate { turn, ..gate }))
        }),
        // The delay of a repeater is asked for so often that it needs no sneaking.
        Tool::Hand => gate
            .filter(|gate| gate.modes() > 1 && (is_sneaking || gate.kind == Kind::Repeater))
            .map(|gate| Action::Mode(Part::Gate(gate.next_mode()))),
        Tool::Other => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    /// The click is not ours.
    Ignore,
    Do(Action),
    /// The other hand must neither do it again nor put its own block there.
    Refuse,
}

/// `may`: the player can build here.
pub fn decide(action: Option<Action>, hand: Hand, may: bool) -> Reply {
    match action.filter(|_| may) {
        None => Reply::Ignore,
        Some(action) if hand == Hand::Main => Reply::Do(action),
        Some(_) => Reply::Refuse,
    }
}

/// Which mode this is in the round that the clicks make, from 1.
fn place_in_round(gate: Gate) -> u8 {
    let mut other = Gate { mode: 0, ..gate };
    let mut place = 1;
    while other.mode != gate.mode && place < gate.modes() {
        other = other.next_mode();
        place += 1;
    }
    place
}

fn tool(host: &dyn Host, player: PlayerRef) -> Tool {
    let Some(living) = host.living(player.entity()) else {
        return Tool::Other;
    };
    let held = living.with_hand_item(host, Hand::Main, |stack| stack.item());
    let Some(item) = held else {
        return Tool::Hand;
    };
    let tags = host.tags();
    let wrench = Identifier::parse(WRENCH).ok().and_then(|id| tags.key(&id));
    match wrench.and_then(|tag| tags.is_in_tag(item, tag.typed())) {
        Some(true) => Tool::Wrench,
        _ => Tool::Other,
    }
}

/// The part that the player points at, and what the click does to it.
fn clicked(
    host: &dyn Host,
    level: LevelRef,
    player: PlayerRef,
    pos: Pos,
    point: [f64; 3],
) -> Option<(Slot, Action)> {
    let (_, parts) = find(host, level, pos)?;
    let slot = parts.hit(std::array::from_fn(|i| point[i] - f64::from(pos[i])))?;
    let is_sneaking = player.entity().is_shift_key_down(host) == Some(true);
    let action = action(parts.part(slot)?.part, tool(host, player), is_sneaking)?;
    Some((slot, action))
}

/// Before the game asks the block and the item: with something in the hand and sneaking it does
/// not ask the block at all.
pub fn right_click(host: HostSide<'_>, event: &mut RightClickBlockEvent<'_>) -> Flow {
    let click = event.click;
    let (pos, point) = (click.pos, click.hit.point);
    let answer = match host {
        HostSide::Client(host) => {
            let host: &dyn Host = &*host;
            let reply = host.player(click.player).and_then(|player| {
                let level = player.level(host)?;
                let (_, action) = clicked(host, level, player, pos, point)?;
                let may = player.may_build(host) == Some(true);
                Some(decide(Some(action), click.hand, may))
            });
            match reply {
                Some(Reply::Do(_)) => InteractionResult::Success,
                Some(Reply::Refuse) => InteractionResult::Fail,
                _ => return Flow::Continue,
            }
        }
        HostSide::Server(host) => {
            let reply = host.player(click.player).and_then(|player| {
                let level = player.level(&*host)?;
                let (slot, action) = clicked(&*host, level, player, pos, point)?;
                let may = player.is_spectator(&*host) == Some(false)
                    && player.may_build(&*host) == Some(true)
                    && player.may_interact_at(&*host, pos) == Some(true);
                Some((player, level, slot, decide(Some(action), click.hand, may)))
            });
            match reply {
                Some((player, level, slot, Reply::Do(action))) => {
                    act(host, player, level, pos, slot, action);
                    InteractionResult::SuccessServer
                }
                Some((.., Reply::Refuse)) => InteractionResult::Fail,
                _ => return Flow::Continue,
            }
        }
    };
    *event.cancellation_result = answer;
    Flow::Cancel
}

fn act(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    level: LevelRef,
    pos: Pos,
    slot: Slot,
    action: Action,
) {
    let (sound, volume, pitch) = match action {
        Action::Turn(part) => {
            if !place::replace(host, level, pos, slot, part) {
                return;
            }
            ("create:wrench_rotate", 0.25, 1.25)
        }
        Action::Mode(part) => {
            if !place::replace(host, level, pos, slot, part) {
                return;
            }
            if let Part::Gate(gate) = part {
                let _ = player.action_bar(host, mode_line(gate));
            }
            ("minecraft:block.comparator.click", 0.3, 0.5)
        }
        Action::Take => {
            let Some(part) = place::take(host, level, pos, slot, false) else {
                return;
            };
            if player.has_infinite_materials(host) != Some(true)
                && let Some(stack) = place::item(part)
            {
                give(host, player, level, pos, stack);
            }
            ("create:wrench_remove", 0.25, 0.75)
        }
    };
    let middle = pos.map(|c| f64::from(c) + 0.5);
    let source = SoundSource::Blocks;
    level.play_sound(host, sound, middle, source, volume, pitch, None);
}

/// What does not fit lies down at the player.
fn give(host: &mut dyn ServerHost, player: PlayerRef, level: LevelRef, pos: Pos, stack: ItemStack) {
    let rest = match player.give_stack(host, stack.clone()) {
        Ok(rest) => rest,
        Err(_) => Some(stack),
    };
    if let Some(rest) = rest
        && let Err(e) = level.pop_resource(host, pos, rest)
    {
        log::error!("Kubache Circuits: a part was lost at {pos:?}: {e:?}");
    }
}

fn mode_line(gate: Gate) -> Text {
    let number = |n: String| Text::literal(n);
    if gate.kind == Kind::Repeater {
        let ticks = number(gate.delay().to_string());
        return Text::translate("message.kubache_circuits.delay", vec![ticks]);
    }
    let place = number(place_in_round(gate).to_string());
    let all = number(gate.modes().to_string());
    Text::translate("message.kubache_circuits.mode", vec![place, all])
}

#[cfg(test)]
mod tests {
    use circuit_rules::geometry::{Place, Side};
    use circuit_rules::graph::Surroundings;
    use circuit_rules::net::Port;
    use circuit_rules::wire::Wire;

    use super::*;

    fn gate(kind: Kind, turn: u8, mode: u8) -> Part {
        Part::Gate(Gate { kind, turn, mode })
    }

    #[test]
    fn the_table_of_clicks() {
        for kind in Kind::ALL {
            let old = gate(kind, 3, 0);
            let next = Some(Action::Mode(gate(kind, 3, 1)));
            let (by_hand, sneaking) = match kind {
                Kind::Xor | Kind::Xnor | Kind::Multiplexer | Kind::Pulse => (None, None),
                Kind::Repeater => (next, next),
                _ => (None, next),
            };
            assert_eq!(action(old, Tool::Hand, false), by_hand, "{kind:?}");
            assert_eq!(action(old, Tool::Hand, true), sneaking, "{kind:?}");
            let turned = Some(Action::Turn(gate(kind, 0, 0)));
            assert_eq!(action(old, Tool::Wrench, false), turned);
            assert_eq!(action(old, Tool::Wrench, true), Some(Action::Take));
        }
        let wire = Part::Wire(Wire::RedAlloy);
        assert_eq!(action(wire, Tool::Wrench, true), Some(Action::Take));
        assert_eq!(action(wire, Tool::Wrench, false), None);
        for is_sneaking in [false, true] {
            assert_eq!(action(wire, Tool::Hand, is_sneaking), None);
            let other = action(gate(Kind::Repeater, 0, 0), Tool::Other, is_sneaking);
            assert_eq!(other, None);
        }
    }

    #[test]
    fn one_click_changes_a_gate_once() {
        let act = Some(Action::Take);
        assert_eq!(decide(act, Hand::Main, true), Reply::Do(Action::Take));
        assert_eq!(decide(act, Hand::Off, true), Reply::Refuse);
        for hand in [Hand::Main, Hand::Off] {
            assert_eq!(decide(act, hand, false), Reply::Ignore);
            assert_eq!(decide(None, hand, true), Reply::Ignore);
        }
    }

    #[test]
    fn a_mode_has_its_place_in_the_round() {
        let place = |mode| {
            let Part::Gate(gate) = gate(Kind::Or, 1, mode) else {
                unreachable!()
            };
            place_in_round(gate)
        };
        assert_eq!([0, 1, 2, 4, 5, 6, 3].map(place), [1, 2, 3, 4, 5, 6, 7]);
    }

    struct Open;
    impl Surroundings for Open {
        fn is_open(&self, _: u16, _: [i32; 3]) -> Option<bool> {
            Some(true)
        }
    }

    #[test]
    fn a_gate_keeps_its_signal_when_turned() {
        let mut part = gate(Kind::Buffer, 0, 0);
        let mut graph = circuit_rules::graph::Circuits::new();
        let at = Place {
            dim: 0,
            pos: [0; 3],
            slot: Slot::Face(Side::Down),
        };
        graph.set_part(at, Some(part), &Open);
        graph.set_input(Port { at, edge: Some(2) }, 255);
        graph.run(0);
        graph.run(2);
        for _ in 0..4 {
            assert!(graph.is_lit(at));
            let Some(Action::Turn(next)) = action(part, Tool::Wrench, false) else {
                panic!("the wrench turns a gate");
            };
            part = next;
            graph.set_part(at, Some(part), &Open);
        }
        assert_eq!(part, gate(Kind::Buffer, 0, 0));
    }
}
