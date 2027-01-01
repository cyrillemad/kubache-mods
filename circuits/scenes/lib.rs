//! The Ponder scenes of Kubache's circuits. Their signals are worked out by the rules of the game,
//! see `circuits::bench`; the scenes only build, click and tell.

mod act;
mod gates;
mod live;
mod stage;
#[cfg(test)]
mod tests;
mod wires;
mod wiring;

use create_engine::ponder::live::Foreign;

/// The namespace of the texts.
const MOD: &str = "kubache_circuits";

/// The items of all wires.
const WIRES: [&str; 17] = [
    "kubache_circuits:red_alloy_wire",
    "kubache_circuits:white_insulated_wire",
    "kubache_circuits:orange_insulated_wire",
    "kubache_circuits:magenta_insulated_wire",
    "kubache_circuits:light_blue_insulated_wire",
    "kubache_circuits:yellow_insulated_wire",
    "kubache_circuits:lime_insulated_wire",
    "kubache_circuits:pink_insulated_wire",
    "kubache_circuits:gray_insulated_wire",
    "kubache_circuits:light_gray_insulated_wire",
    "kubache_circuits:cyan_insulated_wire",
    "kubache_circuits:purple_insulated_wire",
    "kubache_circuits:blue_insulated_wire",
    "kubache_circuits:brown_insulated_wire",
    "kubache_circuits:green_insulated_wire",
    "kubache_circuits:red_insulated_wire",
    "kubache_circuits:black_insulated_wire",
];

/// Those of the insulated ones.
const INSULATED: [&str; 16] = {
    let mut insulated = [""; 16];
    let mut n = 0;
    while n < insulated.len() {
        insulated[n] = WIRES[n + 1];
        n += 1;
    }
    insulated
};

/// Every scene, in the order in which an item shows them.
pub fn all() -> Vec<Foreign> {
    vec![
        wires::RED_ALLOY,
        wires::INSULATED_WIRES,
        wires::RANGE,
        wires::FACES,
        gates::BASICS,
        gates::AND_OR_XOR,
        gates::INVERTED,
        gates::ROUTING,
        gates::TIMING,
        gates::CREATE,
    ]
}
