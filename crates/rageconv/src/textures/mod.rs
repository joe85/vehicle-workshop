//! Port of rageconv/textures/.
pub mod decode;
pub mod embed;
pub mod embedded;
pub mod formats;
pub(crate) mod glass_picture;
pub(crate) mod material_colour;
pub mod mips;
pub use material_colour::draw_plain_meshes;
pub(crate) mod shared_windows;
pub mod solid;
pub mod tiling;
pub mod translate;
