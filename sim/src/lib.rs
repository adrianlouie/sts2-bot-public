//! Rust simulator of Slay the Spire 2 combat, and later of whole runs.
//!
//! Sits offline in the data flow: extracted game data (`data/<version>/`) -> sim -> search and
//! self-play. Step 4.1 builds the combat core: [`rng`] (the game's generator, bit for bit),
//! [`card`], [`pile`] and [`combat`].

pub mod card;
pub mod combat;
pub mod creature;
pub mod effect;
pub mod enchantment;
pub mod live;
pub mod monster;
pub mod pile;
pub mod potion;
pub mod power;
pub mod relic;
pub mod replay;
pub mod rng;

/// Version of this simulator crate, taken from `Cargo.toml` at build time.
///
/// Results and checkpoints are tagged with it next to the game version, so a result can be
/// traced to the simulator that produced it.
pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_reports_its_version() {
        assert_eq!(crate_version(), "0.1.0");
    }
}
