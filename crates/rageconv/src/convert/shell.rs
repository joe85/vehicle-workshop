//! Optional body-shell attachments (`<model>_mods.rpf/<model>_roof.yft`).
//!
//! Some mods keep the fixed body shell in a separate YFT while the base model holds only movable
//! panels. These helpers find the attachment, detect a shell-less base, and merge the part into the
//! base drawable bound rigidly to the chassis.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::ir::{Drawable, Fragment, Geometry, Lod};
use crate::skeleton::derive::GeomView;
use crate::value::NdArray;

/// True when the first non-empty LOD already binds ≥1% of its vertices to `chassis`/`bodyshell`.
pub fn has_body_shell(fragment: &Fragment) -> bool {
    let drawable = &fragment.drawable;
    let Some(skeleton) = &drawable.skeleton else {
        return false;
    };
    let Some(lod) = first_lod(drawable) else {
        return false;
    };
    let (mut shell, mut total) = (0usize, 0usize);
    for geometry in lod.models.iter().flat_map(|m| &m.geometries) {
        total += geometry
            .vertices
            .positions
            .shape
            .first()
            .copied()
            .unwrap_or(0);
        let Some(view) = GeomView::new(geometry) else {
            continue;
        };
        for v in 0..view.count() {
            let bone = view.dominant_bone(v) as usize;
            if skeleton
                .bones
                .get(bone)
                .is_some_and(|b| is_shell_bone(&b.name))
            {
                shell += 1;
            }
        }
    }
    total > 0 && shell * 100 >= total
}

fn first_lod(drawable: &Drawable) -> Option<&Lod> {
    drawable
        .lods
        .iter()
        .flatten()
        .find(|l| l.models.iter().any(|m| !m.geometries.is_empty()))
}

fn is_shell_bone(name: &str) -> bool {
    name.eq_ignore_ascii_case("chassis") || name.eq_ignore_ascii_case("bodyshell")
}

/// What `merge_shell` appended to the base drawable.
#[derive(Default, Debug, PartialEq)]
pub struct MergeStats {
    pub geometries: usize,
    pub triangles: usize,
    pub skipped: usize,
}

/// Append a shell-less base's body part, rigidly bound to `chassis` (else `bodyshell`).
pub fn merge_shell(base: &mut Fragment, part: &Fragment) -> Result<MergeStats, String> {
    if has_body_shell(base) {
        return Ok(MergeStats::default());
    }
    let Some(part_lod) = first_lod(&part.drawable) else {
        return Ok(MergeStats::default());
    };
    let chassis = {
        let skeleton = base
            .drawable
            .skeleton
            .as_ref()
            .ok_or("base fragment has no skeleton")?;
        let bone = |name: &str| {
            skeleton
                .bones
                .iter()
                .position(|b| b.name.eq_ignore_ascii_case(name))
        };
        bone("chassis")
            .or_else(|| bone("bodyshell"))
            .ok_or("base skeleton has no chassis or bodyshell bone")? as i64
    };

    let mut base_points = Vec::new();
    for lod in base.drawable.lods.iter().flatten() {
        for model in &lod.models {
            for g in &model.geometries {
                base_points.extend(positions_of(&g.vertices.positions));
            }
        }
    }
    let part_geoms: Vec<&Geometry> = part_lod.models.iter().flat_map(|m| &m.geometries).collect();
    let mut part_points = Vec::new();
    for g in &part_geoms {
        part_points.extend(positions_of(&g.vertices.positions));
    }
    if part_points.is_empty() {
        return Ok(MergeStats::default());
    }

    let (base_lo, base_hi) = bounds(&base_points).ok_or("base fragment has no geometry")?;
    let (part_lo, part_hi) = bounds(&part_points).unwrap();
    // Inclusive AABB overlap; 1 mm tolerance covers float rounding only.
    const BOUNDS_EPS: f64 = 1e-3;
    if !(0..3)
        .all(|i| part_lo[i] <= base_hi[i] + BOUNDS_EPS && base_lo[i] <= part_hi[i] + BOUNDS_EPS)
    {
        return Err(format!(
            "attachment bounds {part_lo:?}..{part_hi:?} do not overlap the base body {base_lo:?}..{base_hi:?}"
        ));
    }

    let quantize = |p: &[f64; 3]| [0, 1, 2].map(|i| (p[i] * 1000.0).round() as i64);
    let base_set: HashSet<[i64; 3]> = base_points.iter().map(quantize).collect();

    let mut stats = MergeStats::default();
    let mut merged: Vec<Geometry> = Vec::new();
    for g in part_geoms {
        if g.indices.size() == 0 {
            continue;
        }
        let points: Vec<[f64; 3]> = positions_of(&g.vertices.positions).collect();
        if points.is_empty() {
            continue;
        }
        let coincident = points
            .iter()
            .filter(|p| base_set.contains(&quantize(p)))
            .count();
        if coincident * 100 >= points.len() * 80 {
            stats.skipped += 1;
            continue;
        }
        let n = points.len();
        let k = g
            .vertices
            .blend_indices
            .as_ref()
            .and_then(|a| a.shape.get(1).copied())
            .filter(|k| *k > 0)
            .unwrap_or(4);
        let mut geom = g.clone();
        geom.encoded = None; // palette/weights change, so a pre-encoded block is stale
        geom.bone_palette = Some(vec![chassis]);
        let zeros = vec![0u8; n * k];
        geom.vertices.blend_indices = Some(NdArray::from_u8(vec![n, k], &zeros));
        let mut weights = vec![0u8; n * k];
        for w in weights.chunks_mut(k) {
            if let Some(first) = w.first_mut() {
                *first = 255;
            }
        }
        geom.vertices.blend_weights = Some(NdArray::from_u8(vec![n, k], &weights));
        stats.triangles += g.indices.size() / 3;
        stats.geometries += 1;
        merged.push(geom);
    }

    if !merged.is_empty() {
        let offset = base.drawable.shaders.len() as i64;
        base.drawable
            .shaders
            .extend(part.drawable.shaders.iter().cloned());
        base.drawable
            .embedded_textures
            .extend(part.drawable.embedded_textures.iter().cloned());
        for geom in &mut merged {
            geom.shader_index += offset;
        }
        let target = base
            .drawable
            .lods
            .iter_mut()
            .flatten()
            .find(|l| l.models.iter().any(|m| !m.geometries.is_empty()))
            .and_then(|l| l.models.first_mut())
            .ok_or("base fragment has no geometry LOD")?;
        target.geometries.extend(merged);
    }
    Ok(stats)
}

fn positions_of(a: &NdArray) -> impl Iterator<Item = [f64; 3]> + '_ {
    let n = a.shape.first().copied().unwrap_or(0);
    (0..n).map(move |i| [a.get_f64(3 * i), a.get_f64(3 * i + 1), a.get_f64(3 * i + 2)])
}

fn bounds(points: &[[f64; 3]]) -> Option<([f64; 3], [f64; 3])> {
    let first = *points.first()?;
    let (mut lo, mut hi) = (first, first);
    for p in points {
        for i in 0..3 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    Some((lo, hi))
}

/// `<model>_*.yft` attachments next to the base; the painted roof wins when present.
pub fn find_shells(folder: &Path, model: &str) -> Vec<PathBuf> {
    // shortcut: VMT types are not parsed from carcols.meta; the painted-roof part is preferred by name, upgrade when other shell types appear.
    let prefix = format!("{}_", model.to_ascii_lowercase());
    let mut all = Vec::new();
    let mut roofs = Vec::new();
    let Ok(entries) = std::fs::read_dir(folder) else {
        return all;
    };
    for path in entries.flatten().map(|e| e.path()) {
        if path.extension().and_then(|x| x.to_str()) != Some("yft") {
            continue;
        }
        let Some(stem) = path
            .file_stem()
            .and_then(|x| x.to_str())
            .map(str::to_ascii_lowercase)
        else {
            continue;
        };
        if !stem.starts_with(&prefix) || ["_hi", "_mid", "_lo"].iter().any(|s| stem.ends_with(s)) {
            continue;
        }
        if stem.ends_with("_roof") {
            roofs.push(path.clone());
        }
        all.push(path);
    }
    all.sort();
    roofs.sort();
    if roofs.is_empty() {
        all
    } else {
        roofs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{
        Bone, Drawable, Fragment, Geometry, Lod, Model, Shader, Skeleton, Texture, VertexData,
    };
    use crate::value::NdArray;

    fn bone(name: &str, parent: i64) -> Bone {
        Bone {
            name: name.into(),
            parent,
            ..Default::default()
        }
    }

    fn geom_at(positions: &[[f64; 3]], palette: &[i64]) -> Geometry {
        let n = positions.len();
        let mut weights = vec![0u8; n * 4];
        for w in weights.chunks_mut(4) {
            w[0] = 255;
        }
        Geometry {
            vertices: VertexData {
                positions: NdArray::from_f64(
                    vec![n, 3],
                    &positions.iter().flatten().copied().collect::<Vec<_>>(),
                ),
                blend_indices: Some(NdArray::from_u8(vec![n, 4], &vec![0u8; n * 4])),
                blend_weights: Some(NdArray::from_u8(vec![n, 4], &weights)),
                ..Default::default()
            },
            indices: NdArray::from_u32(vec![3], &[0, 0, 0]),
            shader_index: 0,
            bone_palette: Some(palette.to_vec()),
            ..Default::default()
        }
    }

    fn fragment_with(bones: &[Bone], geoms: Vec<Geometry>) -> Fragment {
        Fragment {
            drawable: Drawable {
                shaders: vec![Shader {
                    name: Some("vehicle_paint1".into()),
                    ..Default::default()
                }],
                lods: vec![Some(Lod {
                    models: vec![Model {
                        geometries: geoms,
                        ..Default::default()
                    }],
                    ..Default::default()
                })],
                skeleton: Some(Skeleton {
                    bones: bones.to_vec(),
                    ..Default::default()
                }),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn part_with_positions(positions: &[[f64; 3]]) -> Fragment {
        fragment_with(&[bone("Chas", -1)], vec![geom_at(positions, &[0])])
    }

    fn with_shaders(mut f: Fragment, names: &[&str]) -> Fragment {
        f.drawable.shaders = names
            .iter()
            .map(|name| Shader {
                name: Some((*name).into()),
                ..Default::default()
            })
            .collect();
        f
    }

    fn last_geometry(f: &Fragment) -> &Geometry {
        f.drawable.lods.iter().flatten().next().unwrap().models[0]
            .geometries
            .last()
            .unwrap()
    }

    #[test]
    fn find_shells_prefers_roof_and_skips_levels() {
        let dir = tempfile::tempdir().unwrap();
        for f in [
            "voyage.yft",
            "voyage_hi.yft",
            "voyage_mid.yft",
            "voyage_rollcage.yft",
            "voyage_roof.yft",
        ] {
            std::fs::write(dir.path().join(f), b"").unwrap();
        }
        assert_eq!(
            super::find_shells(dir.path(), "voyage"),
            vec![dir.path().join("voyage_roof.yft")]
        );
    }

    #[test]
    fn find_shells_falls_back_to_other_parts() {
        let dir = tempfile::tempdir().unwrap();
        for f in [
            "voyage.yft",
            "voyage_hi.yft",
            "voyage_mid.yft",
            "voyage_rollcage.yft",
        ] {
            std::fs::write(dir.path().join(f), b"").unwrap();
        }
        assert_eq!(
            super::find_shells(dir.path(), "voyage"),
            vec![dir.path().join("voyage_rollcage.yft")]
        );
    }

    #[test]
    fn chassis_bound_geometry_counts_as_a_shell() {
        let base = fragment_with(&[bone("chassis", -1)], vec![geom_at(&[[0., 0., 0.]], &[0])]);
        assert!(super::has_body_shell(&base));
        let part = fragment_with(&[bone("Chas", -1)], vec![geom_at(&[[0.5, 1.5, 0.2]], &[0])]);
        assert!(!super::has_body_shell(&part));
    }

    #[test]
    fn one_percent_shell_ratio_is_the_threshold() {
        let bones = [bone("chassis", -1), bone("door_dside_f", 0)];
        let at_one_percent = fragment_with(
            &bones,
            vec![
                geom_at(&[[0., 0., 0.]], &[0]),
                geom_at(&vec![[1., 0., 0.]; 99], &[1]),
            ],
        );
        assert!(super::has_body_shell(&at_one_percent));
        let below_one_percent = fragment_with(
            &bones,
            vec![
                geom_at(&[[0., 0., 0.]], &[0]),
                geom_at(&vec![[1., 0., 0.]; 100], &[1]),
            ],
        );
        assert!(!super::has_body_shell(&below_one_percent));
    }

    #[test]
    fn merged_geometry_keeps_attributes_and_appends_textures() {
        let mut base = fragment_with(
            &[bone("chassis", -1), bone("door_dside_f", 0)],
            vec![geom_at(&[[-2., -2., -2.], [2., 2., 2.]], &[1])],
        );
        base.drawable.embedded_textures.push(Texture {
            name: Some("base_tex".into()),
            ..Default::default()
        });

        let mut geom = geom_at(&[[0.5, 1.5, 0.2]], &[0]);
        geom.vertices.normals = Some(NdArray::from_f32(vec![1, 3], &[0.1, 0.2, 0.3]));
        geom.vertices.uvs = vec![Some(NdArray::from_f32(vec![1, 2], &[0.25, 0.75]))];
        geom.vertices.colors = vec![Some(NdArray::from_u8(vec![1, 4], &[10, 20, 30, 255]))];
        let mut part = fragment_with(&[bone("Chas", -1)], vec![geom]);
        part.drawable.embedded_textures.push(Texture {
            name: Some("shell_tex".into()),
            ..Default::default()
        });

        let stats = super::merge_shell(&mut base, &part).unwrap();
        assert_eq!(
            stats,
            MergeStats {
                geometries: 1,
                triangles: 1,
                skipped: 0
            }
        );

        let merged = last_geometry(&base);
        assert_eq!(
            merged.vertices.normals.as_ref().unwrap().to_f32(),
            [0.1f32, 0.2, 0.3]
        );
        assert_eq!(
            merged.vertices.uvs[0].as_ref().unwrap().to_f32(),
            [0.25f32, 0.75]
        );
        assert_eq!(merged.vertices.colors[0].as_ref().unwrap().get_int(2), 30);
        assert_eq!(merged.vertices.colors[0].as_ref().unwrap().get_int(3), 255);

        assert_eq!(base.drawable.embedded_textures.len(), 2);
        assert_eq!(
            base.drawable.embedded_textures[0].name.as_deref(),
            Some("base_tex")
        );
        assert_eq!(
            base.drawable.embedded_textures[1].name.as_deref(),
            Some("shell_tex")
        );
        // Re-merging a now-shelled base must not append the texture again.
        assert_eq!(
            super::merge_shell(&mut base, &part).unwrap(),
            MergeStats::default()
        );
        assert_eq!(base.drawable.embedded_textures.len(), 2);

        let models = &base.drawable.lods[0].as_ref().unwrap().models[0];
        assert_eq!(models.geometries.len(), 2);
        assert_eq!(
            models.geometries[0].vertices.positions.as_f64_vec(),
            [-2., -2., -2., 2., 2., 2.]
        );
        assert_eq!(models.geometries[0].bone_palette.as_deref(), Some(&[1][..]));
    }

    #[test]
    fn part_without_geometry_is_a_noop() {
        let mut base = fragment_with(
            &[bone("chassis", -1), bone("door_dside_f", 0)],
            vec![geom_at(&[[0., 0., 0.]], &[1])],
        );
        base.drawable.embedded_textures.push(Texture {
            name: Some("base_tex".into()),
            ..Default::default()
        });

        let mut no_lod =
            fragment_with(&[bone("Chas", -1)], vec![geom_at(&[[0.5, 1.5, 0.2]], &[0])]);
        no_lod.drawable.lods = vec![None];
        assert_eq!(
            super::merge_shell(&mut base, &no_lod).unwrap(),
            MergeStats::default()
        );

        let no_positions = fragment_with(&[bone("Chas", -1)], vec![Geometry::default()]);
        assert_eq!(
            super::merge_shell(&mut base, &no_positions).unwrap(),
            MergeStats::default()
        );

        let models = &base.drawable.lods[0].as_ref().unwrap().models[0];
        assert_eq!(models.geometries.len(), 1);
        assert_eq!(base.drawable.shaders.len(), 1);
        assert_eq!(base.drawable.embedded_textures.len(), 1);
        assert_eq!(
            last_geometry(&base).vertices.positions.as_f64_vec(),
            [0., 0., 0.]
        );
    }

    #[test]
    fn bodyshell_bone_is_a_shell_and_a_merge_target() {
        let mut shelled = fragment_with(
            &[bone("Bodyshell", -1)],
            vec![geom_at(&[[0., 0., 0.]], &[0])],
        );
        assert!(super::has_body_shell(&shelled));
        let part = fragment_with(&[bone("Chas", -1)], vec![geom_at(&[[0.5, 1.5, 0.2]], &[0])]);
        assert_eq!(
            super::merge_shell(&mut shelled, &part).unwrap(),
            MergeStats::default()
        );
        assert_eq!(
            shelled.drawable.lods[0].as_ref().unwrap().models[0]
                .geometries
                .len(),
            1
        );

        // A shell-less base with only a bodyshell bone still accepts the merge, bound to it.
        let mut base = fragment_with(
            &[bone("bodyshell", -1), bone("door_dside_f", 0)],
            vec![geom_at(&[[-2., -2., -2.], [2., 2., 2.]], &[1])],
        );
        let stats = super::merge_shell(&mut base, &part).unwrap();
        assert_eq!(stats.geometries, 1);
        assert_eq!(last_geometry(&base).bone_palette.as_deref(), Some(&[0][..]));
    }

    #[test]
    fn merges_shell_onto_chassis() {
        // Base has only a door-bound part, so it is shell-less; its panels span the car body.
        let mut base = fragment_with(
            &[bone("chassis", -1), bone("door_dside_f", 0)],
            vec![geom_at(
                &[[-2., -2., -2.], [2., 2., 2.], [-2., 2., -2.], [2., -2., 2.]],
                &[1],
            )],
        );
        let part = fragment_with(&[bone("Chas", -1)], vec![geom_at(&[[0.5, 1.5, 0.2]], &[0])]);
        let stats = super::merge_shell(&mut base, &part).unwrap();
        assert_eq!(
            stats,
            MergeStats {
                geometries: 1,
                triangles: 1,
                skipped: 0
            }
        );
        let merged = last_geometry(&base);
        assert_eq!(merged.bone_palette.as_deref(), Some(&[0][..]));
        assert_eq!(
            merged.vertices.blend_weights.as_ref().unwrap().get_int(0),
            255
        );
        assert_eq!(merged.vertices.positions.as_f64_vec(), [0.5, 1.5, 0.2]);
        assert_eq!(
            base.drawable.shaders[merged.shader_index as usize]
                .name
                .as_deref(),
            Some("vehicle_paint1")
        );
        assert_eq!(base.drawable.skeleton.as_ref().unwrap().bones.len(), 2);
    }

    #[test]
    fn merged_shader_index_points_at_the_part_shader() {
        // Base has only a door-bound part, so it is shell-less; its panels span the car body.
        let mut base = with_shaders(
            fragment_with(
                &[bone("chassis", -1), bone("door_dside_f", 0)],
                vec![geom_at(&[[-2., -2., -2.], [2., 2., 2.]], &[1])],
            ),
            &["base_a", "base_b"],
        );
        let mut geom = geom_at(&[[0.5, 1.5, 0.2]], &[0]);
        geom.shader_index = 1;
        let part = with_shaders(
            fragment_with(&[bone("Chas", -1)], vec![geom]),
            &["part_a", "part_b"],
        );

        let base_shaders = base.drawable.shaders.len();
        super::merge_shell(&mut base, &part).unwrap();
        let merged = last_geometry(&base);
        assert_eq!(base.drawable.shaders.len(), base_shaders + 2);
        assert_eq!(merged.shader_index, base_shaders as i64 + 1);
        assert_eq!(
            base.drawable.shaders[merged.shader_index as usize]
                .name
                .as_deref(),
            Some("part_b")
        );
    }

    #[test]
    fn complete_base_ignores_attachments() {
        let mut base = fragment_with(&[bone("chassis", -1)], vec![geom_at(&[[0., 0., 0.]], &[0])]);
        let part = fragment_with(&[bone("Chas", -1)], vec![geom_at(&[[0.5, 1.5, 0.2]], &[0])]);
        let before = base.drawable.lods[0].as_ref().unwrap().models[0]
            .geometries
            .len();
        assert_eq!(
            super::merge_shell(&mut base, &part).unwrap(),
            MergeStats::default()
        );
        assert_eq!(
            base.drawable.lods[0].as_ref().unwrap().models[0]
                .geometries
                .len(),
            before
        );
    }

    #[test]
    fn coincident_shell_geometry_is_skipped() {
        // Base has only a door-bound part; the part duplicates the base positions.
        let base_positions = [[0.0, 0.0, 0.0]];
        let mut base = fragment_with(
            &[bone("chassis", -1), bone("door_dside_f", 0)],
            vec![geom_at(&[[0., 0., 0.]], &[1])],
        );
        let stats = super::merge_shell(&mut base, &part_with_positions(&base_positions)).unwrap();
        assert_eq!((stats.geometries, stats.skipped), (0, 1));
    }

    #[test]
    fn rejects_attachment_outside_base_bounds() {
        let mut base = fragment_with(
            &[bone("chassis", -1), bone("door_dside_f", 0)],
            vec![geom_at(&[[0., 0., 0.]], &[1])],
        );
        let part = part_with_positions(&[[50.0, 50.0, 50.0]]);
        assert!(super::merge_shell(&mut base, &part).is_err());
    }
}
