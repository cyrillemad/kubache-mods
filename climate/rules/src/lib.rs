//! Kubache's climate rules as plain Rust: no game types and no mod API, so they are tested without
//! the game (`cargo test --manifest-path mods/climate/rules/Cargo.toml`).
#![forbid(unsafe_code)]

pub mod almanac;
pub mod ambient;
pub mod away;
pub mod calendar;
pub mod crops;
pub mod rooms;
pub mod search;
pub mod snow;
pub mod tables;
pub mod tint;
#[cfg(test)]
mod test_world;
