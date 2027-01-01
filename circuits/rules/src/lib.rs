//! Kubache's circuits as plain Rust: no game types and no mod API, so they are tested without the
//! game (`cargo test --manifest-path mods/circuits/rules/Cargo.toml`).
//!
//! A circuit is a graph. Wires are cells of a net, and the strength of a signal belongs to the
//! net's sources: a wire knows only how far each of them is.
#![forbid(unsafe_code)]

pub mod gate;
pub mod geometry;
pub mod graph;
pub mod net;
mod queue;
pub mod run;
pub mod saved;
#[cfg(test)]
mod test_world;
pub mod wire;
