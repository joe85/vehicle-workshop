//! Plain pictures that GTA V cars use without shipping them.

/// Name and colour. All of them are opaque.
pub const SOLID_TEXTURES: [(&str, [u8; 3]); 4] = [
    ("black", [0, 0, 0]),
    ("white", [255, 255, 255]),
    ("grey", [128, 128, 128]),
    ("gray", [128, 128, 128]),
];

/// Colour of the plain picture with this name.
pub(crate) fn solid_colour(name: &str) -> Option<[u8; 3]> {
    let known = |(n, _): &&(&str, [u8; 3])| n.eq_ignore_ascii_case(name);
    SOLID_TEXTURES.iter().find(known).map(|(_, rgb)| *rgb)
}
