//! The Ponder scenes of Kubache's circuits. Their signals are worked out by the rules of the game,
//! see `circuits::bench`; the scenes only build, click and tell.

mod live;
mod stage;
mod wires;
mod wiring;

use create_engine::ponder::live::Foreign;

/// The namespace of the texts.
const MOD: &str = "kubache_circuits";

/// Every scene, in the order in which an item shows them.
pub fn all() -> Vec<Foreign> {
    vec![wires::RED_ALLOY]
}
