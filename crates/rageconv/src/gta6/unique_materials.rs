//! Give every geometry of a model its own material.
//!
//! No model of the 25 stock vehicle files uses a material twice. Converted cars with several geometries on one
//! material show holes in their bodywork in game although every triangle is in the file, and joining those geometries
//! brought the panels back. A joined geometry can hold 65,536 vertices at most, so dense cars still need several.
//! Those get a copy of the material each: the picture is the same and the stock rule holds for every mesh size.
use crate::ir::{Lod, Shader};
use std::collections::HashMap;

/// Copies materials until none is used twice within one model. Levels share the copies. Returns the copy count.
pub fn unshare(shaders: &mut Vec<Shader>, lods: &mut [Option<Lod>]) -> usize {
    let before = shaders.len();
    // (source material, number of earlier uses in the model) -> copy
    let mut copies: HashMap<(i64, usize), i64> = HashMap::new();
    for m in lods.iter_mut().flatten().flat_map(|l| &mut l.models) {
        let mut uses: HashMap<i64, usize> = HashMap::new();
        for g in &mut m.geometries {
            let source = g.shader_index;
            let earlier = uses.entry(source).or_default();
            if *earlier > 0 {
                g.shader_index = *copies.entry((source, *earlier)).or_insert_with(|| {
                    shaders.push(shaders[source as usize].clone());
                    shaders.len() as i64 - 1
                });
            }
            *earlier += 1;
        }
    }
    shaders.len() - before
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Geometry, Model};

    fn level(used: &[i64]) -> Option<Lod> {
        let geometries = used.iter().map(|&shader_index| Geometry { shader_index, ..Default::default() }).collect();
        Some(Lod { models: vec![Model { geometries, ..Default::default() }], ..Default::default() })
    }

    #[test]
    fn no_model_uses_a_material_twice_and_levels_share_the_copies() {
        let mut shaders = [3, 5].map(|draw_bucket| Shader { draw_bucket, ..Default::default() }).to_vec();
        let mut lods = [level(&[0, 1, 0, 0]), None, level(&[1, 0, 0])];
        assert_eq!(unshare(&mut shaders, &mut lods), 2);
        let used = |l: &Option<Lod>| -> Vec<i64> {
            l.as_ref().unwrap().models[0].geometries.iter().map(|g| g.shader_index).collect()
        };
        assert_eq!(used(&lods[0]), [0, 1, 2, 3]);
        assert_eq!(used(&lods[2]), [1, 0, 2]);
        assert_eq!(shaders.iter().map(|s| s.draw_bucket).collect::<Vec<_>>(), [3, 5, 3, 3]);
    }
}
