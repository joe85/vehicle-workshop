//! Chassis attachments from tuning archives. Some models have no fixed
//! shell, while others put the front panels in separate body kit slots.
//! Preview and conversion use the same geometry and material checks.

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
    append_part(base, part)
}

fn append_part(base: &mut Fragment, part: &Fragment) -> Result<MergeStats, String> {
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

    if part_lod.models.iter().flat_map(|m| &m.geometries).any(|g| {
        g.indices.size() > 0
            && (g.shader_index as usize >= part.drawable.shaders.len()
                || (0..g.indices.size()).any(|i| {
                    g.indices.get_int(i) as usize
                        >= g.vertices.positions.shape.first().copied().unwrap_or(0)
                }))
    }) {
        return Err("invalid shell material or triangle index".into());
    }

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

    if part_points.iter().flatten().any(|x| !x.is_finite()) {
        return Err("non-finite attachment position".into());
    }
    let (base_lo, base_hi) =
        bounds(base_points.iter().copied()).ok_or("base fragment has no geometry")?;
    let (part_lo, part_hi) = bounds(part_points.iter().copied()).unwrap();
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
        for key in ["aabb_min", "aabb_max"] {
            target.extras.remove(key);
        }
        let lo = [0, 1, 2].map(|i| base_lo[i].min(part_lo[i]) as f32);
        let hi = [0, 1, 2].map(|i| base_hi[i].max(part_hi[i]) as f32);
        base.drawable.bbox_min = Some(NdArray::from_f32(vec![3], &lo));
        base.drawable.bbox_max = Some(NdArray::from_f32(vec![3], &hi));
        base.drawable.bounding_sphere = None;
    }
    Ok(stats)
}

fn positions_of(a: &NdArray) -> impl Iterator<Item = [f64; 3]> + '_ {
    let n = a.shape.first().copied().unwrap_or(0);
    (0..n).map(move |i| [a.get_f64(3 * i), a.get_f64(3 * i + 1), a.get_f64(3 * i + 2)])
}

fn bounds(mut points: impl Iterator<Item = [f64; 3]>) -> Option<Bounds> {
    let first = points.next()?;
    let (mut lo, mut hi) = (first, first);
    for p in points {
        for i in 0..3 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    Some((lo, hi))
}

// Some packs split a partial shell across several chassis mods. Check both
// sides independently, so ordinary bumper upgrades cannot replace intact
// panels. Project painted triangle area onto the side and end planes, in m².
// The centre panels provide the scale for a substantial patch of bodywork.
#[derive(Default)]
struct Coverage {
    doors: [f64; 2],
    fenders: [f64; 2],
    quarters: [f64; 2],
    bumper: [f64; 2],
}

type Bounds = ([f64; 3], [f64; 3]);

fn coverage(d: &Drawable, (lo, hi): Bounds) -> Option<Coverage> {
    use crate::gta6::lamp_lenses::tris;
    let span = [0, 1, 2].map(|i| hi[i] - lo[i]);
    if span.iter().any(|v| !v.is_finite() || *v <= 0.) {
        return None;
    }
    let mut out = Coverage::default();
    for g in first_lod(d)?.models.iter().flat_map(|m| &m.geometries) {
        if !d
            .shaders
            .get(g.shader_index as usize)?
            .name
            .as_deref()
            .is_some_and(|n| n.starts_with("vehicle_paint"))
        {
            continue;
        }
        let p: Vec<_> = positions_of(&g.vertices.positions).collect();
        for [i, j, k] in tris(&g.indices) {
            let (a, b, c) = (p.get(i)?, p.get(j)?, p.get(k)?);
            let [x, y, z] = [0, 1, 2].map(|q| (((a[q] + b[q] + c[q]) / 3.) - lo[q]) / span[q]);
            let side = usize::from(x > 0.5);
            let area = |u: usize, v: usize| {
                0.5 * ((b[u] - a[u]) * (c[v] - a[v]) - (b[v] - a[v]) * (c[u] - a[u])).abs()
            };
            if (x - 0.5).abs() > 0.375 && (0.44..0.64).contains(&z) {
                if (0.40..0.64).contains(&y) {
                    out.doors[side] += area(1, 2);
                }
                if (0.70..0.94).contains(&y) {
                    out.fenders[side] += area(1, 2);
                }
                if (0.06..0.31).contains(&y) {
                    out.quarters[side] += area(1, 2);
                }
            }
            if y > 0.94 && (0.02..0.24).contains(&z) {
                out.bumper[side] += area(0, 2);
            }
        }
    }
    Some(out)
}

const FENDERS: u8 = 1;
const BUMPER: u8 = 2;
const FRONT: u8 = FENDERS | BUMPER;

impl Coverage {
    // A complete bumper can remain on a body missing all four side panels.
    // A chassis kit can also be a roll cage or engine detail. Only restore
    // one automatically when it supplies substantial paint in all four gaps.
    fn missing_sides(&self) -> bool {
        (0..2).all(|i| {
            self.doors[i] > 0.05
                && self.fenders[i] < self.doors[i] * 0.05
                && self.quarters[i] < self.doors[i] * 0.10
        })
    }

    fn restores_sides(&self, part: &Self) -> bool {
        self.missing_sides() && (0..2).all(|i| {
            part.fenders[i] > self.doors[i] * 0.5
                && part.quarters[i] > self.doors[i] * 0.5
        })
    }

    fn missing_front(&self) -> bool {
        (0..2).all(|i| {
            self.doors[i] > 0.05
                && self.fenders[i] < self.doors[i] * 0.05
                && self.bumper[i] < self.doors[i] * 0.05
        })
    }

    fn fills(&self, part: &Self) -> u8 {
        let substantial = |area: [f64; 2]| (0..2).all(|i| area[i] > self.doors[i] * 0.1);
        (if substantial(part.fenders) {
            FENDERS
        } else {
            0
        }) | (if substantial(part.bumper) { BUMPER } else { 0 })
    }
}

#[path = "../../../../shared/body_kit.rs"]
mod body_kit;

fn declared_parts(folder: &Path, model: &str) -> std::collections::BTreeMap<String, String> {
    let read = |name: &str| std::fs::read(folder.join(name)).unwrap_or_default();
    body_kit::body_parts(model, &read("carvariations.meta"), &read("carcols.meta"))
}

// The supplied vent inserts are in rear bumper space. Only a translation
// is needed on this model. Refuse other rigs instead of misplacing the vents.
fn position_vents(base: &Drawable, part: &mut Drawable) -> Option<()> {
    let bone = base
        .skeleton
        .as_ref()?
        .bones
        .iter()
        .find(|b| b.name == "bumper_r")?;
    if bone.parent != 0
        || bone.rotation.size() != 4
        || bone.translation.size() != 3
        || !((bone.rotation.get_f64(3).abs() - 1.).abs() < 1e-6)
        || !(0..3).all(|i| {
            bone.rotation.get_f64(i).abs() < 1e-6 && bone.translation.get_f64(i).is_finite()
        })
    {
        return None;
    }
    for model in part
        .lods
        .iter_mut()
        .flatten()
        .flat_map(|lod| &mut lod.models)
    {
        for geometry in &mut model.geometries {
            let p = &mut geometry.vertices.positions;
            if p.shape.last() != Some(&3) {
                return None;
            }
            let moved: Vec<f32> = (0..p.size())
                .map(|i| (p.get_f64(i) + bone.translation.get_f64(i % 3)) as f32)
                .collect();
            *p = NdArray::from_f32(p.shape.clone(), &moved);
        }
    }
    Some(())
}

/// Both render paths use the same acceptance checks, even for the raw shader
/// records used only by conversion. Keep their indices in parsed shader order.
pub fn attach_shells(
    base: &mut Fragment,
    paths: &[PathBuf],
    source: &Path,
    report: &mut crate::ir::ConversionReport,
) -> Vec<crate::materials::shadergroup::ShaderRecord> {
    let mut records = vec![];
    if paths.is_empty() {
        return records;
    }
    let mut remaining = FRONT;
    let folder = source.parent().unwrap_or(Path::new("."));
    let stem = source.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let model = stem
        .strip_suffix("_hi")
        .or_else(|| stem.strip_suffix("_mid"))
        .unwrap_or(stem);
    let allowed = declared_parts(folder, model);
    let kit_dir = folder.join("bttf-kit");
    let kit = model.eq_ignore_ascii_case("dmc12")
        && paths
            .iter()
            .all(|path| path.parent() == Some(kit_dir.as_path()));
    let partial = if !kit && has_body_shell(base) {
        let Some(lod) = first_lod(&base.drawable) else {
            return records;
        };
        let Some(bb) = bounds(
            lod.models
                .iter()
                .flat_map(|m| &m.geometries)
                .flat_map(|g| positions_of(&g.vertices.positions)),
        ) else {
            return records;
        };
        let Some(original) = coverage(&base.drawable, bb)
            .filter(|c| c.missing_front() || c.missing_sides()) else {
            return records;
        };
        Some((bb, original))
    } else {
        None
    };
    for shell in paths {
        let file = shell.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        let chassis = allowed.get("VMT_CHASSIS") == Some(&file);
        if (partial.is_none() && chassis)
            || (partial.is_some() && !allowed.values().any(|name| name == &file))
        {
            continue;
        }
        let mut part = match crate::gta5::read_yft(shell) {
            Ok(part) => part,
            Err(e) => {
                report.add(
                    "unsupported",
                    "geometry",
                    format!("{}: {e}", shell.display()),
                );
                continue;
            }
        };
        if kit
            && shell
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("bttf_vents.yft"))
            && position_vents(&base.drawable, &mut part.fragment.drawable).is_none()
        {
            report.add(
                "unsupported",
                "geometry",
                format!(
                    "{}: incompatible rear bumper or vent geometry",
                    shell.display()
                ),
            );
            continue;
        }
        let fills = if let Some((bb, original)) = &partial {
            let Some(candidate) = coverage(&part.fragment.drawable, *bb) else {
                continue;
            };
            let fills = if original.restores_sides(&candidate) {
                FRONT
            } else if !chassis && original.missing_front() {
                original.fills(&candidate)
            } else {
                continue;
            };
            if fills == 0 || fills & remaining != fills {
                continue;
            }
            fills
        } else {
            FRONT
        };
        let group = match crate::materials::shadergroup::gta5_fragment_shader_group(
            &part.rsc.r#virtual,
            &part.rsc.physical,
        ) {
            Ok(group) if group.shaders.len() == part.fragment.drawable.shaders.len() => group,
            _ => {
                report.add(
                    "unsupported",
                    "geometry",
                    format!("{}: invalid attachment shader group", shell.display()),
                );
                continue;
            }
        };
        match append_part(base, &part.fragment) {
            Ok(s) if s.geometries > 0 => {
                report.add(
                    "approximation",
                    "geometry",
                    format!(
                        "attached {}: {} geometries, {} triangles ({} coincident skipped)",
                        shell.display(),
                        s.geometries,
                        s.triangles,
                        s.skipped
                    ),
                );
                records.extend(group.shaders);
                remaining &= !fills;
                if remaining == 0 && !kit {
                    break;
                }
            }
            Ok(_) => {}
            Err(e) => report.add(
                "unsupported",
                "geometry",
                format!("{}: {e}", shell.display()),
            ),
        }
    }
    records
}

/// Prefer explicit kit entries. Older replacement packs only provide file names.
pub fn find_shells(folder: &Path, model: &str) -> Vec<PathBuf> {
    if model.eq_ignore_ascii_case("dmc12") {
        if let Ok(parts) = std::fs::read_dir(folder.join("bttf-kit")) {
            let mut kit: Vec<_> = parts
                .flatten()
                .map(|entry| entry.path())
                .filter(|p| {
                    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("yft")) && p.is_file()
                })
                .collect();
            if !kit.is_empty() {
                kit.sort();
                return kit;
            }
        }
    }
    let declared = declared_parts(folder, model);
    let mut linked = vec![];
    let mut chassis = None;
    let prefix = format!("{}_", model.to_ascii_lowercase());
    let mut all = Vec::new();
    let mut roofs = Vec::new();
    let Ok(entries) = std::fs::read_dir(folder) else {
        return all;
    };
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        let path = entry.path();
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
        if ["_hi", "_mid", "_lo"].iter().any(|s| stem.ends_with(s)) || stem == model {
            continue;
        }
        let file = format!("{stem}.yft");
        if declared.get("VMT_CHASSIS") == Some(&file) {
            chassis = Some(path);
            continue;
        }
        if declared.values().any(|name| name == &file) {
            linked.push(path.clone());
        }
        if !stem.starts_with(&prefix) {
            continue;
        }
        if stem.ends_with("_roof") {
            roofs.push(path.clone());
        }
        all.push(path);
    }
    linked.sort_by_key(|p| {
        (
            !p.file_stem().unwrap().to_string_lossy().ends_with("_roof"),
            p.clone(),
        )
    });
    all.sort();
    roofs.sort();
    if linked.is_empty() {
        linked = if roofs.is_empty() { all } else { roofs };
    }
    linked.extend(chassis);
    linked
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
    fn time_machine_kit_is_opt_in_and_ordered() {
        let dir = tempfile::tempdir().unwrap();
        let kit = dir.path().join("bttf-kit");
        std::fs::create_dir(&kit).unwrap();
        for f in ["bttf_vents.yft", "bttf_coils.yft", "paint.ytd"] {
            std::fs::write(kit.join(f), b"").unwrap();
        }
        assert!(super::find_shells(dir.path(), "voyage").is_empty());
        assert_eq!(
            super::find_shells(dir.path(), "dmc12"),
            vec![kit.join("bttf_coils.yft"), kit.join("bttf_vents.yft")]
        );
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
    fn full_side_kit_requires_four_gaps_even_with_an_intact_bumper() {
        let mut base = Coverage {
            doors: [0.34; 2],
            bumper: [0.05; 2],
            fenders: [0.006; 2],
            quarters: [0.017; 2],
        };
        let mut part = Coverage {
            fenders: [0.53; 2],
            quarters: [0.31; 2],
            ..Default::default()
        };
        assert!(!base.missing_front());
        assert!(base.restores_sides(&part));
        part.quarters[0] = 0.;
        assert!(!base.restores_sides(&part));
        part.quarters[0] = 0.31;
        base.quarters[1] = 0.25;
        assert!(!base.restores_sides(&part));
        base.quarters[1] = 0.;
        base.fenders[0] = 0.3;
        assert!(!base.restores_sides(&part));
    }

    #[test]
    fn chassis_candidate_must_be_unique_and_match_the_kit() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        std::fs::write(folder.join("carvariations.meta"),
            "<Item><modelName>demo</modelName><kits><Item>kit</Item></kits></Item>").unwrap();
        let candidate = folder.join("demoparts.yft");
        std::fs::write(&candidate, b"").unwrap();
        let row = |name: &str| format!(
            "<Item><modelName>{name}</modelName><type>VMT_CHASSIS</type><bone>chassis</bone></Item>");
        let kit = |rows: String| std::fs::write(folder.join("carcols.meta"), format!(
            "<Item><kitName>kit</kitName><visibleMods>{rows}</visibleMods></Item>")).unwrap();
        kit(row("demoparts"));
        assert_eq!(find_shells(folder, "demo"), [candidate]);
        assert!(find_shells(folder, "other").is_empty());
        kit(row("demoparts") + &row("second"));
        assert!(find_shells(folder, "demo").is_empty());
    }

    #[test]
    fn partial_shell_needs_bilateral_gaps_and_complementary_panels() {
        let bb = ([-1., -2.5, 0.], [1., 2.5, 1.5]);
        let panel = |a: [f64; 3], b: [f64; 3], c: [f64; 3]| {
            let mut g = geom_at(&[a, b, c], &[0]);
            g.indices = NdArray::from_u32(vec![3], &[0, 1, 2]);
            g
        };
        let side = |x, y| panel([x, y, 0.65], [x, y + 0.8, 0.65], [x, y, 1.05]);
        let end = |x| panel([0., 2.4, 0.1], [x, 2.4, 0.1], [x, 2.4, 0.35]);
        let measure =
            |geoms| coverage(&fragment_with(&[bone("chassis", -1)], geoms).drawable, bb).unwrap();
        let doors = vec![side(-1., -0.3), side(1., -0.3)];
        let partial = measure(doors.clone());
        assert!(partial.missing_front());
        let fenders = measure(vec![side(-1., 1.2), side(1., 1.2)]);
        let bumper = measure(vec![end(-1.), end(1.)]);
        assert_eq!(partial.fills(&fenders), FENDERS);
        assert_eq!(partial.fills(&bumper), BUMPER);
        assert_eq!(partial.fills(&measure(vec![end(-1.)])), 0);
        assert_eq!(partial.fills(&partial), 0);
        for present in [side(1., 1.2), end(-1.)] {
            let mut meshes = doors.clone();
            meshes.push(present);
            assert!(!measure(meshes).missing_front());
        }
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
