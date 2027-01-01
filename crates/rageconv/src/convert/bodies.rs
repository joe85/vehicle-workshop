//! Body YFTs belong to one conversion. The level workers share the immutable
//! shader source, and every worker edits a fragment of its own.
use super::pipeline::{ConvertOptions, LevelSpec};
use crate::lod::{Lod, LodMap};
use crate::pyobj::ToValue;
use crate::{container::rsc7::Rsc7, ir::Fragment};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

#[derive(Clone)]
pub(super) struct Body {
    pub fragment: Fragment,
    pub rsc: Arc<Rsc7>,
}

impl Body {
    pub fn read(path: &Path) -> Result<Self, String> {
        let parsed = crate::gta5::read_yft(path)?;
        // Drop the reader's coverage claims and duplicate virtual/physical
        // buffers. Translation only needs the original bytes for shaders.
        Ok(Self {
            fragment: parsed.fragment,
            rsc: Arc::new(parsed.rsc),
        })
    }
}

type Source = OnceLock<Result<Body, String>>;

pub struct BodySources(BTreeMap<PathBuf, Source>);

// A separate YFT may be another export of the very same body. Compare the
// streams themselves, not just triangle counts, path names or the slot index.
fn same_body(a: &Fragment, ai: usize, b: &Fragment, bi: usize) -> bool {
    if std::ptr::eq(a, b) && ai == bi {
        return true;
    }
    let (x, y) = (&a.drawable, &b.drawable);
    let (Some(l), Some(r)) = (&x.lods[ai], &y.lods[bi]) else {
        return false;
    };
    if l.models.len() != r.models.len()
        || l.render_bucket_mask != r.render_bucket_mask
        || !l.models.iter().zip(&r.models).all(|(m, n)| {
            m.bone_index == n.bone_index
                && m.skinned == n.skinned
                && m.render_mask == n.render_mask
                && m.extras == n.extras
                && m.geometries.len() == n.geometries.len()
                && m.geometries
                    .iter()
                    .zip(&n.geometries)
                    .all(|(g, h)| g.same_source(h))
        })
    {
        return false;
    }
    if std::ptr::eq(a, b) {
        return true;
    }
    // Ignore exporter offsets in raw records, but keep different rigs, physical
    // attachments, glass, lights and material bindings independent.
    let bones = |d: &crate::ir::Drawable| d.skeleton.as_ref().map(|s| s.bones.len());
    bones(x) == bones(y)
        && x.skeleton
            .iter()
            .flat_map(|s| &s.bones)
            .zip(y.skeleton.iter().flat_map(|s| &s.bones))
            .all(|(u, v)| {
                u.name == v.name
                    && u.tag == v.tag
                    && u.parent == v.parent
                    && u.flags == v.flags
                    && u.translation == v.translation
                    && u.rotation == v.rotation
                    && u.scale == v.scale
                    && u.inverse_bind == v.inverse_bind
            })
        && a.children.len() == b.children.len()
        && a.children.iter().zip(&b.children).all(|(u, v)| {
            u.bone_tag == v.bone_tag
                && u.group_index == v.group_index
                && u.mass == v.mass
                && u.damaged_mass == v.damaged_mass
        })
        && a.groups.len() == b.groups.len()
        && a.groups.iter().zip(&b.groups).all(|(u, v)| {
            u.name == v.name
                && u.parent_index == v.parent_index
                && u.child_index == v.child_index
                && u.child_count == v.child_count
        })
        && a.lights == b.lights
        && a.glass_windows == b.glass_windows
        && a.vehicle_glass_windows == b.vehicle_glass_windows
        && x.embedded_textures == y.embedded_textures
        && x.shaders.to_value() == y.shaders.to_value()
}

impl BodySources {
    pub fn new(files: &[String]) -> Self {
        Self(
            files
                .iter()
                .map(|s| (PathBuf::from(s), Source::new()))
                .collect(),
        )
    }

    pub(super) fn get(&self, path: &Path) -> Result<&Body, String> {
        let slot = self
            .0
            .get(path)
            .ok_or_else(|| format!("Unknown body source {}", path.display()))?;
        slot.get_or_init(|| Body::read(path))
            .as_ref()
            .map_err(Clone::clone)
    }

    pub fn fragment(&self, path: impl AsRef<Path>) -> Result<&Fragment, String> {
        Ok(&self.get(path.as_ref())?.fragment)
    }

    pub(super) fn multiple_sources(&self) -> bool {
        self.0.len() > 1
    }

    /// Plan physical files before rig preparation, fragment clones or level workers.
    pub(super) fn plan_workshop(
        &self,
        plan: &mut Vec<LevelSpec>,
        options: &ConvertOptions,
    ) -> Result<LodMap, String> {
        let [hi, mid, base] = plan.as_slice() else {
            return Err("Invalid body level plan".into());
        };
        let same = |a: &LevelSpec, b: &LevelSpec| -> Result<bool, String> {
            // A middle resource can contain two independently authored meshes.
            if b.lods.iter().any(|&i| i != b.lods[0])
                || options.mods.iter().any(|part| {
                    a.lods[0] != b.lods[0]
                        || super::mods::level_mod_path(&a.source, &part.yft_path)
                            != super::mods::level_mod_path(&b.source, &part.yft_path)
                })
            {
                return Ok(false);
            }
            Ok(same_body(
                self.fragment(&a.source)?,
                a.lods[0],
                self.fragment(&b.source)?,
                b.lods[0],
            ))
        };
        // The game needs a resource under the vehicle's unsuffixed name.
        // When it doubles as the high body, keep the high conversion job
        // (including lamp and wheel measurements) and drop the far job.
        let high = if same(hi, base)? { Lod::Base } else { Lod::Hi };
        // A reduced YFT with one slot can still produce a real two-mesh
        // transition. Keep that job when fill_near_slot can add finer geometry.
        let indices = |spec: &LevelSpec| -> Result<usize, String> {
            Ok(self.fragment(&spec.source)?.drawable.lods[spec.lods[0]]
                .iter()
                .flat_map(|l| &l.models)
                .flat_map(|m| &m.geometries)
                .map(|g| g.indices.size())
                .sum())
        };
        let middle =
            if super::pipeline::blend_middle(hi, mid, options) && indices(hi)? > indices(mid)? {
                Lod::Mid
            } else if mid.source == base.source && mid.lods.iter().all(|i| i == &base.lods[0]) {
                Lod::Base
            } else if same(hi, mid)? {
                high
            } else if same(base, mid)? {
                Lod::Base
            } else {
                Lod::Mid
            };
        if high == Lod::Base {
            plan.pop();
        }
        if middle != Lod::Mid {
            plan.remove(1);
        }
        Ok(LodMap::try_from([high, middle, Lod::Base])?)
    }

    /// Planning has inspected every file. Give the last consumer the original
    /// fragment. Earlier levels sharing that file need independent edits.
    pub(super) fn into_jobs(
        mut self,
        plan: Vec<LevelSpec>,
    ) -> Result<Vec<(LevelSpec, Body)>, String> {
        let mut jobs = Vec::with_capacity(plan.len());
        let mut remaining = plan.into_iter();
        while let Some(spec) = remaining.next() {
            let path = Path::new(&spec.source);
            let body = if remaining.as_slice().iter().any(|s| s.source == spec.source) {
                self.get(path)?.clone()
            } else {
                self.0
                    .remove(path)
                    .and_then(Source::into_inner)
                    .ok_or_else(|| format!("Unplanned body source {}", path.display()))??
            };
            jobs.push((spec, body));
        }
        Ok(jobs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::pipeline::plan_levels;
    use crate::ir::{Geometry, Model};

    fn fixture(name: &str, meshes: &[i64]) -> (String, Fragment) {
        let mut f = Fragment::default();
        f.drawable.lods = meshes
            .iter()
            .map(|&index| {
                let geometry = Geometry {
                    shader_index: index,
                    ..Default::default()
                };
                Some(crate::ir::Lod {
                    models: vec![Model {
                        geometries: vec![geometry],
                        ..Default::default()
                    }],
                    ..Default::default()
                })
            })
            .collect();
        (name.to_string(), f)
    }

    fn mapping(files: Vec<(String, Fragment)>) -> LodMap {
        let paths: Vec<_> = files.iter().map(|(p, _)| p.clone()).collect();
        let sources = BodySources::new(&paths);
        for (path, fragment) in files {
            let body = Body {
                fragment,
                rsc: Arc::default(),
            };
            assert!(sources.0[Path::new(&path)].set(Ok(body)).is_ok());
        }
        let mut plan = plan_levels(&paths, false, &mut |p| {
            Ok((0..sources.fragment(p)?.drawable.lods.len()).collect())
        })
        .unwrap();
        let map = sources.plan_workshop(&mut plan, &ConvertOptions::default()).unwrap();
        assert_eq!(plan[0].level, "_hi");
        let jobs = sources.into_jobs(plan).unwrap();
        assert_eq!(jobs.len(), map.physical().count());
        map
    }

    #[test]
    fn fallback_slots_schedule_only_distinct_body_jobs() {
        let hi = || fixture("test_hi.yft", &[0]);
        let base = |ids: &[i64]| fixture("test.yft", ids);
        assert_eq!(mapping(vec![hi()]).slots(), [""; 3]);
        assert_eq!(mapping(vec![base(&[0])]).slots(), [""; 3]);
        assert_eq!(mapping(vec![hi(), base(&[0])]).slots(), [""; 3]);
        assert_eq!(
            mapping(vec![hi(), fixture("test_mid.yft", &[1]), base(&[0])]).slots(),
            ["", "_mid", ""]
        );
        assert_eq!(
            mapping(vec![hi(), base(&[0, 1])]).slots(),
            ["_hi", "_hi", ""]
        );
        assert_eq!(mapping(vec![hi(), base(&[1])]).slots(), ["_hi", "", ""]);
        assert_eq!(mapping(vec![hi(), base(&[0, 1, 2])]), LodMap::DISTINCT);
        assert_eq!(
            mapping(vec![hi(), fixture("test_mid.yft", &[1]), base(&[2])]),
            LodMap::DISTINCT
        );
    }

    #[test]
    fn equal_counts_with_different_inputs_do_not_share_high() {
        for change in 0..4 {
            let (name, mut low) = fixture("test.yft", &[0]);
            match change {
                0 => low.drawable.shaders.push(Default::default()),
                1 => low.drawable.embedded_textures.push(Default::default()),
                2 => low.drawable.skeleton = Some(Default::default()),
                _ => low.drawable.lods[0].as_mut().unwrap().models[0].geometries[0]
                    .vertices
                    .positions
                    .data
                    .push(1),
            }
            let map = mapping(vec![fixture("test_hi.yft", &[0]), (name, low)]);
            assert_eq!(map.slots(), ["_hi", "", ""]);
        }
    }

    #[test]
    fn a_synthesized_high_to_reduced_transition_is_not_a_duplicate() {
        let (path, mut hi) = fixture("test_hi.yft", &[0]);
        hi.drawable.lods[0].as_mut().unwrap().models[0].geometries[0]
            .indices
            .shape = vec![6];
        assert_eq!(
            mapping(vec![(path, hi), fixture("test.yft", &[1])]),
            LodMap::DISTINCT
        );
    }

    #[test]
    fn levels_share_raw_pages_but_edit_independent_fragments() {
        let files = vec![String::from("test.yft")];
        let sources = BodySources::new(&files);
        let mut fragment = Fragment::default();
        fragment.name = Some("original".into());
        let original = fragment.name.as_ref().unwrap().as_ptr();
        let body = Body {
            fragment,
            rsc: Arc::default(),
        };
        assert!(sources.0[Path::new(&files[0])].set(Ok(body)).is_ok());
        let plan = plan_levels(&files, false, &mut |_| Ok(vec![0, 1, 2])).unwrap();
        let mut jobs = sources.into_jobs(plan).unwrap();
        assert_eq!(jobs.len(), 3);
        let (_, last) = jobs.pop().unwrap();
        assert_eq!(last.fragment.name.as_ref().unwrap().as_ptr(), original);
        assert_eq!(Arc::strong_count(&last.rsc), 3);
        jobs[0].1.fragment.name.as_mut().unwrap().clear();
        assert_eq!(jobs[1].1.fragment.name.as_deref(), Some("original"));
        assert_eq!(last.fragment.name.as_deref(), Some("original"));
    }
}
