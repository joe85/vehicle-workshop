//! Port of rageconv/materials/names.py: hash-name recovery is offline research tooling (it builds
//! data/names.json via database.py) and never runs during conversion. Only the vectorised joaat helper is
//! kept, for completeness; the conversion reads data/names.json through `database::load_names`.
use crate::hashes::joaat;

/// Python `joaat_many(names)` (identical to `joaat` per name).
pub fn joaat_many(names: &[&str]) -> Vec<u32> {
    names.iter().map(|n| joaat(n)).collect()
}
