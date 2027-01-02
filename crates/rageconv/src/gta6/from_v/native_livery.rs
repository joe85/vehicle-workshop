//! Opt-in exterior paint receiving VI livery mod items. The donor's packed
//! body supplies the atlas layout, not its artwork, palette or mesh.
use crate::geometry::{formats, vertexblock};
use crate::ir::{Bone, Geometry};
use crate::value::NdArray;

#[derive(Clone, Copy, Debug)]
struct Line {
    scale: f32,
    bias: f32,
}

impl Line {
    // Reject packed islands that do not look like a planar projection.
    fn fit(samples: &[(f32, f32)]) -> Option<Self> {
        if samples.len() < 6 {
            return None;
        }
        let n = samples.len() as f32;
        let x = samples.iter().map(|p| p.0).sum::<f32>() / n;
        let y = samples.iter().map(|p| p.1).sum::<f32>() / n;
        let (mut xx, mut yy, mut xy) = (0., 0., 0.);
        for &(a, b) in samples {
            xx += (a - x).powi(2);
            yy += (b - y).powi(2);
            xy += (a - x) * (b - y);
        }
        let scale = xy / xx;
        // Require at least 90% of the UV variance to be explained by position.
        if !(xx > 0. && yy > 0. && xy * xy >= 0.90 * xx * yy && scale.is_finite()) {
            return None;
        }
        Some(Self {
            scale,
            bias: y - scale * x,
        })
    }

    fn at(self, x: f32) -> f32 {
        (self.bias + self.scale * x).clamp(0., 1.)
    }
}

#[derive(Clone, Copy, Debug)]
struct Projection(Line, Line);

#[derive(Clone, Copy, Debug)]
pub struct NativeLivery {
    authored: bool,
    left: Projection,
    right: Projection,
    top: Projection,
    roof_half_width: f32,
    roof_base: f32,
    front: Option<Projection>,
    rear: Option<Projection>,
}

impl NativeLivery {
    pub const SOURCE_RULE: &'static str = "native paint and selectable livery on source UVs";

    /// The new item has its own artwork in the source mesh's secondary UVs.
    /// Keep native panel IDs, but skip the donor artwork projection.
    pub fn source_artwork(mut self) -> Self {
        self.authored = true;
        self
    }

    pub(super) fn uses_source_artwork(&self) -> bool {
        self.authored
    }

    /// Workshop's reference ZFTs contain the decompressed system and graphics
    /// pages, without an RSC header. Use the self-describing vertex blocks.
    pub fn from_reference(data: &[u8]) -> Option<Self> {
        for offset in (0..data.len().saturating_sub(vertexblock::HEADER_SIZE)).step_by(16) {
            let bytes = &data[offset..];
            if !bytes.starts_with(&vertexblock::POS_WORD.to_le_bytes()) {
                continue;
            }
            let Ok(block) = vertexblock::parse(bytes, None) else {
                continue;
            };
            if let Some(layout) = Self::measure(&block) {
                return Some(layout);
            }
        }
        None
    }

    fn measure(block: &vertexblock::VertexBlock) -> Option<Self> {
        let (0x26, _, colours) = block.slots.get(12)? else {
            return None;
        };
        let (0x28, _, raw) = block.slots.get(14)? else {
            return None;
        };
        let coords = formats::uv28_decode(raw, block.count);
        let positions = block.positions();
        let project = |parts: &[u8], a: usize, b: usize| {
            let mut u = Vec::new();
            let mut v = Vec::new();
            for ((p, &[s, t]), c) in positions.iter().zip(&coords).zip(colours.chunks_exact(4)) {
                // Unmapped internal faces share panel IDs. On the Dominator
                // some of these collapse to one quantization step from zero.
                const STEP: f32 = 1.0 / 8192.0;
                let interior = |a: f32| a > STEP && a < 1.0 - STEP;
                if !parts.contains(&c[3]) || !interior(s) || !interior(t) {
                    continue;
                }
                u.push((p[a], s));
                v.push((p[b], t));
            }
            Some(Projection(Line::fit(&u)?, Line::fit(&v)?))
        };
        // COLOR1.a groups observed on the Dominator and Lowline. Use the
        // doors and adjoining wings together to keep stripes continuous.
        let left = project(&[24, 28, 71, 83], 1, 2)?;
        let right = project(&[32, 36, 77, 87], 1, 2)?;
        let top = project(&[0, 1, 6, 7, 51, 52], 1, 0)?;
        let mut roof_half_width = 0.0f32;
        let mut roof_base = f32::INFINITY;
        for (p, c) in positions.iter().zip(colours.chunks_exact(4)) {
            if matches!(c[3], 50..=52 | 57 | 67 | 69) {
                roof_half_width = roof_half_width.max(p[0].abs());
                roof_base = roof_base.min(p[2]);
            }
        }
        if !(roof_half_width > 0. && roof_base.is_finite()) {
            return None;
        }
        Some(Self {
            authored: false,
            left,
            right,
            top,
            roof_half_width,
            roof_base,
            front: project(&[12, 13], 0, 2),
            rear: project(&[18, 19], 0, 2),
        })
    }

    fn panel(&self, bone: &str, [x, y, z]: [f32; 3]) -> (u8, [f32; 2]) {
        let right = u8::from(x >= 0.);
        let top = |id| (id + right, [self.top.0.at(y), self.top.1.at(x)]);
        let end = |id, surface: Option<Projection>| {
            surface.map_or((63, [0., 0.]), |p| (id + right, [p.0.at(x), p.1.at(z)]))
        };
        match bone {
            "bonnet" | "bonnet_mesh" => top(0),
            "boot" | "boot_mesh" => top(6),
            "roof" => top(51),
            "bumper_f" => end(12, self.front),
            "bumper_r" => end(18, self.rear),
            "bodyshell" | "chassis" if x.abs() <= self.roof_half_width && z >= self.roof_base => {
                top(51)
            }
            _ => {
                let (id, p) = match bone {
                    "door_dside_f" => (24, self.left),
                    "door_dside_r" => (28, self.left),
                    "door_pside_f" => (32, self.right),
                    "door_pside_r" => (36, self.right),
                    _ if x < 0. => (24, self.left),
                    _ => (32, self.right),
                };
                (id, [p.0.at(y), p.1.at(z)])
            }
        }
    }

    pub(super) fn apply(&self, g: &mut Geometry, bones: &[Bone]) {
        let v = &mut g.vertices;
        let n = v.count();
        let mut uv = Vec::with_capacity(2 * n);
        let mut colours = Vec::with_capacity(4 * n);
        for (i, p) in v.positions.to_f32().chunks_exact(3).enumerate() {
            let bone = || {
                let ids = v.blend_indices.as_ref()?;
                let weights = v.blend_weights.as_ref()?;
                let k = *ids.shape.get(1)?;
                if k == 0 || weights.shape != ids.shape || ids.shape[0] != n {
                    return None;
                }
                let best = (0..k).max_by(|&a, &b| {
                    weights
                        .get_f64(i * k + a)
                        .total_cmp(&weights.get_f64(i * k + b))
                })?;
                let joint = ids.get_int(i * k + best) as usize;
                let index = match g.bone_palette.as_deref() {
                    Some(list) if !list.is_empty() => *list.get(joint)? as usize,
                    _ => joint,
                };
                Some(bones.get(index)?.name.as_str())
            };
            let (id, st) = self.panel(bone().unwrap_or("bodyshell"), [p[0], p[1], p[2]]);
            uv.extend(st);
            colours.extend([128, 128, 128, id]);
        }
        // The palette is live on COLOR0.a = 0. The usual spare-part default
        // COLOR1.a = 63 suppresses both painted graphics and decal items.
        v.colors = vec![
            Some(NdArray::from_u8(vec![n, 4], &vec![0; 4 * n])),
            Some(NdArray::from_u8(vec![n, 4], &colours)),
        ];
        v.uvs.resize(4, None);
        v.uvs[2] = if self.authored {
            v.uvs[1].clone()
        } else {
            Some(NdArray::from_f32(vec![n, 2], &uv))
        };
        v.uvs[3] = v.uvs[1].clone();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::VertexData;
    use std::path::PathBuf;

    #[test]
    fn reject_missing_and_incoherent_reference_data() {
        assert!(NativeLivery::from_reference(&[]).is_none());
        let mut short = [0; 192];
        short[..4].copy_from_slice(&vertexblock::POS_WORD.to_le_bytes());
        assert!(NativeLivery::from_reference(&short).is_none());
        assert!(Line::fit(&[(1., 0.2); 20]).is_none());
        let folded = [(0., 0.), (1., 0.5), (2., 1.), (2., 0.), (1., 0.5), (0., 1.)];
        assert!(Line::fit(&folded).is_none());
        let exact = [
            (0., 0.7),
            (1., 0.6),
            (2., 0.5),
            (3., 0.4),
            (4., 0.3),
            (5., 0.2),
        ];
        let line = Line::fit(&exact).unwrap();
        assert!((line.at(1.5) - 0.55).abs() < 0.0001);
        assert_eq!((line.at(-10.), line.at(10.)), (1., 0.));
    }

    #[test]
    fn panel_ids_follow_the_strongest_joint_and_keep_the_authored_uvs() {
        let axis = Line {
            scale: 0.25,
            bias: 0.5,
        };
        let surf = Projection(axis, axis);
        let layout = NativeLivery {
            authored: false,
            left: surf,
            right: surf,
            top: surf,
            front: None,
            rear: None,
            roof_base: 0.6,
            roof_half_width: 0.6,
        };
        let skin = NdArray::from_f32(vec![3, 2], &[0., 0., 1., 0., 1., 1.]);
        let mut g = Geometry {
            bone_palette: Some(vec![1, 0]),
            vertices: VertexData {
                positions: NdArray::from_f32(vec![3, 3], &[-1., 0., 0., 1., 1., 0., 0., 0., 1.]),
                blend_indices: Some(NdArray::from_u8(vec![3, 2], &[0, 1, 0, 1, 0, 1])),
                blend_weights: Some(NdArray::from_u8(vec![3, 2], &[0, 255, 255, 0, 255, 0])),
                uvs: vec![Some(skin.clone()), Some(skin.clone())],
                ..Default::default()
            },
            ..Default::default()
        };
        let bones = ["door_dside_r", "bonnet"].map(|s| Bone {
            name: s.into(),
            ..Default::default()
        });
        layout.apply(&mut g, &bones);
        let v = &g.vertices;
        assert_eq!(v.colors[0].as_ref().unwrap().to_u8(), vec![0; 12]);
        assert_eq!(
            v.colors[1]
                .as_ref()
                .unwrap()
                .to_u8()
                .chunks_exact(4)
                .map(|c| c[3])
                .collect::<Vec<_>>(),
            [28, 1, 1]
        );
        for i in [0, 1] {
            assert_eq!(v.uvs[i].as_ref().unwrap().to_f32(), skin.to_f32());
        }
        assert_eq!(
            v.uvs[2].as_ref().unwrap().to_f32(),
            [0.5, 0.5, 0.75, 0.75, 0.5, 0.5]
        );
        assert_eq!(layout.panel("bumper_f", [0.; 3]).0, 63);
        layout.source_artwork().apply(&mut g, &bones);
        assert_eq!(g.vertices.uvs[2].as_ref().unwrap().to_f32(), skin.to_f32());
    }

    #[test]
    #[ignore = "requires WORKSHOP_REFERENCE_DIR"]
    fn measure_reference_dominator_and_lowline() {
        let dir = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap()).join("native");
        for name in ["dominator", "lowline"] {
            let bytes = std::fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .find_map(|group| std::fs::read(group.path().join(format!("{name}.zft"))).ok())
                .unwrap_or_else(|| panic!("Missing {name} reference"));
            let layout = NativeLivery::from_reference(&bytes).unwrap_or_else(|| panic!("{name}"));
            let (left_id, left) = layout.panel("door_dside_f", [-0.9, 0., 0.3]);
            let (right_id, right) = layout.panel("door_pside_f", [0.9, 0., 0.3]);
            assert_eq!((left_id, right_id), (24, 32));
            assert!(left[1] > 0.75 && right[1] < 0.45);
            assert!((left[0] - right[0]).abs() < 0.02);
            assert!(layout.left.0.scale < 0. && layout.right.0.scale < 0.);
            assert!(layout.left.1.scale < 0. && layout.right.1.scale > 0.);
        }
    }
}
