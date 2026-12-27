//! What the game tells the climate of the blocks of other mods. It sets the functions before the
//! mods load; without them those blocks burn for nothing.

use std::sync::OnceLock;

/// What a blaze burner has left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BurnerFuel {
    /// Ticks of special fuel, which gives twice the heat.
    pub special: i64,
    /// Ticks of normal fuel after it.
    pub normal: i64,
    pub endless: bool,
}

#[derive(Clone, Copy)]
pub struct Links {
    /// `None` if there is no burner.
    pub burner_fuel: fn(dimension: &str, p: [i32; 3]) -> Option<BurnerFuel>,
    /// The burner burned for so many ticks while its chunk was not there.
    pub burn_burner: fn(dimension: &str, p: [i32; 3], ticks: i64),
}

static LINKS: OnceLock<Links> = OnceLock::new();

/// The first call counts.
pub fn install(links: Links) {
    let _ = LINKS.set(links);
}

pub(crate) fn get() -> Option<&'static Links> {
    LINKS.get()
}
