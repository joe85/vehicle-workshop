//! Pixel data that copies of a texture share until one of them is edited.
//!
//! The detail levels of a car use the same textures. They share the pixels, and what was measured or made from them.
use crate::ir::Texture;
use crate::pyobj::{FromValue, ToValue};
use crate::value::Value;
use std::any::Any;
use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex, OnceLock};

/// The payload of every mip level, largest first. Use it like a `Vec<Vec<u8>>`.
#[derive(Default)]
pub struct Mips(Arc<Shared>);

/// Width, height, format and the name of the operation.
type Key = (i64, i64, i64, String);
type Slot = Arc<OnceLock<Box<dyn Any + Send + Sync>>>;

#[derive(Default)]
struct Shared {
    levels: Vec<Vec<u8>>,
    /// Results of `Texture::cached`. An edit drops them.
    results: Mutex<HashMap<Key, Slot>>,
}

impl Clone for Shared {
    fn clone(&self) -> Self {
        Self { levels: self.levels.clone(), results: Default::default() }
    }
}

impl Clone for Mips {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl std::fmt::Debug for Mips {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.levels.fmt(f)
    }
}

impl Deref for Mips {
    type Target = Vec<Vec<u8>>;
    fn deref(&self) -> &Self::Target {
        &self.0.levels
    }
}

impl DerefMut for Mips {
    fn deref_mut(&mut self) -> &mut Self::Target {
        let own = Arc::make_mut(&mut self.0);
        own.results = Default::default();
        &mut own.levels
    }
}

impl From<Vec<Vec<u8>>> for Mips {
    fn from(levels: Vec<Vec<u8>>) -> Self {
        Self(Arc::new(Shared { levels, results: Default::default() }))
    }
}

impl PartialEq for Mips {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0.levels == other.0.levels
    }
}

impl<T> PartialEq<T> for Mips
where
    T: AsRef<[Vec<u8>]>,
{
    fn eq(&self, other: &T) -> bool {
        self.0.levels == other.as_ref()
    }
}

impl<'a> IntoIterator for &'a Mips {
    type Item = &'a Vec<u8>;
    type IntoIter = std::slice::Iter<'a, Vec<u8>>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a> IntoIterator for &'a mut Mips {
    type Item = &'a mut Vec<u8>;
    type IntoIter = std::slice::IterMut<'a, Vec<u8>>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl FromValue for Mips {
    fn from_value(v: &Value) -> Result<Self, String> {
        Vec::<Vec<u8>>::from_value(v).map(Self::from)
    }
}

impl ToValue for Mips {
    fn to_value(&self) -> Value {
        self.0.levels.to_value()
    }
}

impl Texture {
    /// The result of `make`, which must only depend on the pixels, the size, the format and `operation`.
    /// Unedited copies of this texture get the same result, and wait for it if another thread is working on it.
    pub(crate) fn cached<T>(&self, operation: impl Into<String>, make: impl FnOnce() -> T) -> T
    where
        T: Clone + Send + Sync + 'static,
    {
        let key = (self.width, self.height, self.dxgi_format, operation.into());
        // A panic cannot leave the map half edited.
        let slot = self.mips.0.results.lock().unwrap_or_else(|e| e.into_inner()).entry(key).or_default().clone();
        slot.get_or_init(|| Box::new(make())).downcast_ref::<T>().expect("An operation has one result type").clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texture() -> Texture {
        Texture { width: 1, height: 1, dxgi_format: 28, mips: vec![vec![1, 2, 3, 4]].into(), ..Default::default() }
    }

    #[test]
    fn copies_share_pixels_until_one_is_edited() {
        let original = texture();
        let mut copy = original.clone();
        assert_eq!(original.mips[0].as_ptr(), copy.mips[0].as_ptr());
        copy.mips[0][3] = 9;
        assert_eq!((original.mips[0][3], copy.mips[0][3]), (4, 9));
        assert!(original.mips != copy.mips);
    }

    #[test]
    fn a_result_is_made_once_for_all_copies_on_all_threads() {
        let original = texture();
        let runs = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                let copy = original.clone();
                let runs = &runs;
                scope.spawn(move || {
                    assert_eq!(copy.cached("sum", || {
                        runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        copy.mips[0].iter().map(|&x| u32::from(x)).sum::<u32>()
                    }), 10);
                });
            }
        });
        assert_eq!(runs.into_inner(), 1);
    }

    #[test]
    fn an_edit_or_another_format_gets_a_new_result() {
        let mut only = texture();
        let alpha = |t: &Texture| t.cached("alpha", || t.mips[0][3]);
        assert_eq!(alpha(&only), 4);
        // No other copy exists, so the edit happens in place.
        only.mips[0][3] = 9;
        assert_eq!(alpha(&only), 9);
        let copy = only.clone();
        only.mips[0][3] = 7;
        assert_eq!((alpha(&only), alpha(&copy)), (7, 9));
        only.dxgi_format = 29;
        assert_eq!(only.cached("alpha", || 0u8), 0);
    }
}
