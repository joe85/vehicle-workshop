//! Locations of runtime reference data (tracked JSON under rageconv/, plus refs/ and work/complete/).
//!
//! The Python converter resolves these relative to its package directory, i.e. the repository root. The Rust
//! binary uses `RAGECONV_ROOT` when set, otherwise the nearest ancestor of the current directory (then of the
//! executable) that contains `rageconv/materials/data`.
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

fn is_root(p: &Path) -> bool {
    p.join("rageconv/materials/data").is_dir()
}

pub fn root() -> &'static Path {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        if let Ok(r) = std::env::var("RAGECONV_ROOT") {
            return PathBuf::from(r);
        }
        let mut starts = vec![];
        if let Ok(c) = std::env::current_dir() {
            starts.push(c);
        }
        if let Ok(e) = std::env::current_exe() {
            starts.push(e);
        }
        for s in starts {
            for a in s.ancestors() {
                if is_root(a) {
                    return a.to_path_buf();
                }
            }
        }
        PathBuf::from(".")
    })
}

/// Path of a repository-relative data file, e.g. `data("rageconv/materials/data/names.json")`.
pub fn data(rel: &str) -> PathBuf {
    root().join(rel)
}
