//! Kinds of wire.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wire {
    RedAlloy,
    /// By dye colour, 0..16.
    Insulated(u8),
}

/// Whether the two carry one signal where they meet.
pub fn joins(a: Wire, b: Wire) -> bool {
    match (a, b) {
        (Wire::Insulated(a), Wire::Insulated(b)) => a == b,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_join_only_their_own() {
        assert!(joins(Wire::RedAlloy, Wire::RedAlloy));
        assert!(joins(Wire::RedAlloy, Wire::Insulated(3)));
        assert!(joins(Wire::Insulated(3), Wire::RedAlloy));
        assert!(joins(Wire::Insulated(3), Wire::Insulated(3)));
        assert!(!joins(Wire::Insulated(3), Wire::Insulated(4)));
    }
}
