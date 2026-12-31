//! Preserve a painted panel's UV0 detail when the target has one diffuse slot.
use crate::geometry::npx::rows_f32;
use crate::ir::{Drawable, Texture};
use crate::textures::decode::decode_rgba;
use std::collections::HashMap;

type Uv = [f32; 2];

struct Map<'a> {
    w: usize,
    h: usize,
    pixels: &'a [u8],
}

impl Map<'_> {
    // Sample at texel centres with repeat addressing. Weight the decal by alpha
    // before filtering so hidden RGB cannot bleed into antialiased edges.
    fn sample(&self, [u, v]: Uv, decal: bool) -> [f32; 4] {
        let axis = |t: f32, n: usize| {
            let p = t.rem_euclid(1.) * n as f32 - 0.5;
            let i = (p.floor() as isize).rem_euclid(n as isize) as usize;
            let f = p - p.floor();
            [(i, 1. - f), ((i + 1) % n, f)]
        };
        let mut out = [0.; 4];
        for (y, dy) in axis(v, self.h) {
            for (x, dx) in axis(u, self.w) {
                let i = (y * self.w + x) * 4;
                let a = if decal {
                    self.pixels[i + 3] as f32 / 255.
                } else {
                    1.
                };
                let weight = dx * dy * a;
                for k in 0..3 {
                    out[k] += weight * self.pixels[i + k] as f32;
                }
                out[3] += weight;
            }
        }
        out
    }
}

/// Return a solid diffuse on UV0 for a distinct, patterned paint base. The
/// caller retains native paint modulation by passing white for runtime paint.
pub fn compose_panel(
    drawable: &Drawable,
    index: usize,
    assets: &HashMap<String, Texture>,
    overlay: (usize, usize, &[u8]),
    paint: [u8; 3],
) -> Option<(usize, usize, Vec<u8>)> {
    let shader = drawable.shaders.get(index)?;
    if !matches!(
        shader.name.as_deref(),
        Some("vehicle_paint3" | "vehicle_paint4")
    ) {
        return None;
    }
    let sampler = |key: &str| {
        shader
            .params
            .iter()
            .find(|p| p.name.as_deref() == Some(key))?
            .value
            .get("name")?
            .as_str()
    };
    let name = sampler("DiffuseSampler")?.to_ascii_lowercase();
    if super::mapping::generic_v_texture(&name)
        || sampler("DiffuseSampler2")?.eq_ignore_ascii_case(&name)
    {
        return None;
    }
    let (w, h, pixels) = overlay;
    if w == 0
        || h == 0
        || w.max(h) > 8192
        || pixels.len() != w * h * 4
        || pixels.chunks_exact(4).all(|p| p[3] == 255)
    {
        return None;
    }
    let tex = assets.get(&name)?;
    if tex.depth > 1 || tex.width.min(tex.height) < 1 || tex.width.max(tex.height) > 8192 {
        return None;
    }
    let (bw, bh) = (tex.width as usize, tex.height as usize);
    let data = decode_rgba(tex.mips.first()?, bw, bh, tex.dxgi_format)
        .ok()?
        .data;
    if data.len() != bw * bh * 4 || data.chunks_exact(4).all(|p| p[..3] == data[..3]) {
        return None;
    }
    let base = Map {
        w: bw,
        h: bh,
        pixels: &data,
    };
    let art = Map { w, h, pixels };
    let (width, height) = (bw.max(w), bh.max(h));
    let mut out = vec![255; width * height * 4];
    let mut write = |x: usize, y: usize, uv: Uv, st: Uv| {
        let i = (y * width + x) * 4;
        let rgb = if (bw, bh) == (width, height) {
            [data[i] as f32, data[i + 1] as f32, data[i + 2] as f32, 1.]
        } else {
            base.sample(uv, false)
        };
        let ink = art.sample(st, true);
        for k in 0..3 {
            out[i + k] = (ink[k] + (1. - ink[3]) * rgb[k] * (paint[k] as f32 / 255.)).round() as u8;
        }
    };
    let uv_at = |x: usize, y: usize| {
        [
            (x as f32 + 0.5) / width as f32,
            (y as f32 + 0.5) / height as f32,
        ]
    };
    // An aligned pass covers shared UVs, absent UV1 and island padding.
    for y in 0..height {
        for x in 0..width {
            let uv = uv_at(x, y);
            write(x, y, uv, uv);
        }
    }
    // Use the most detailed mesh carrying this material. Coarser triangles
    // would overwrite the same atlas with less precise UV interpolation.
    fn meshes(lod: &crate::ir::Lod, index: usize) -> impl Iterator<Item = &crate::ir::Geometry> {
        lod.models
            .iter()
            .flat_map(|m| &m.geometries)
            .filter(move |g| g.shader_index == index as i64)
    }
    if let Some(lod) = drawable
        .lods
        .iter()
        .flatten()
        .find(|l| meshes(l, index).next().is_some())
    {
        let mut budget = width * height * 32;
        for g in meshes(lod, index) {
            let Some(st) = crate::convert::geometry::livery_coords(&g.vertices) else {
                continue;
            };
            let Some(Some(uv)) = g.vertices.uvs.first() else {
                continue;
            };
            if uv.shape != [st.len(), 2] {
                continue;
            }
            let uv = rows_f32::<2>(uv);
            for i in (0..g.indices.size() / 3).map(|i| i * 3) {
                let ix = [0, 1, 2].map(|j| g.indices.get_int(i + j) as usize);
                if ix.iter().any(|&j| j >= st.len()) {
                    continue;
                }
                let a = ix.map(|j| uv[j]);
                let b = ix.map(|j| st[j]);
                if a == b || !a.iter().flatten().all(|v| v.is_finite()) {
                    continue;
                }
                project(a, b, width, height, &mut budget, |x, y, q| {
                    write(x, y, uv_at(x, y), q)
                })?;
            }
        }
    }
    Some((width, height, out))
}

// Rasterize UV0, interpolating UV1 with the same barycentric weights.
// Bound pathological tiling in imported files before iterating the box.
fn project(
    from: [Uv; 3],
    to: [Uv; 3],
    w: usize,
    h: usize,
    budget: &mut usize,
    mut put: impl FnMut(usize, usize, Uv),
) -> Option<()> {
    let [a, b, c] = from.map(|[x, y]| [x * w as f32 - 0.5, y * h as f32 - 0.5]);
    let sub = |p: Uv, q: Uv| [p[0] - q[0], p[1] - q[1]];
    let cross = |p: Uv, q: Uv| p[0] * q[1] - p[1] * q[0];
    let (ab, ac) = (sub(b, a), sub(c, a));
    let det = cross(ab, ac);
    if !det.is_finite() || det.abs() < f32::EPSILON {
        return Some(());
    }
    let range = |k: usize| {
        (a[k].min(b[k]).min(c[k]).ceil() as i32)..=(a[k].max(b[k]).max(c[k]).floor() as i32)
    };
    let (xs, ys) = (range(0), range(1));
    *budget = budget.checked_sub(xs.size_hint().0.checked_mul(ys.size_hint().0)?)?;
    for y in ys {
        for x in xs.clone() {
            let p = sub([x as f32, y as f32], a);
            let (u, v) = (cross(p, ac) / det, cross(ab, p) / det);
            if u >= 0. && v >= 0. && u + v <= 1. {
                let q =
                    std::array::from_fn(|k| to[0][k] * (1. - u - v) + to[1][k] * u + to[2][k] * v);
                put(
                    x.rem_euclid(w as i32) as usize,
                    y.rem_euclid(h as i32) as usize,
                    q,
                );
            }
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::npx::f32_array;
    use crate::ir::{Geometry, Lod, Model, Shader, ShaderParam, VertexData};
    use crate::value::{Dict, NdArray, Value};

    fn panel(base: &str) -> Shader {
        let sampler = |key: &str, name: &str| {
            let mut value = Dict::new();
            value.set("name", name);
            ShaderParam {
                name: Some(key.into()),
                value: Value::Dict(value),
                ..Default::default()
            }
        };
        Shader {
            name: Some("vehicle_paint3".into()),
            params: vec![
                sampler("DiffuseSampler", base),
                sampler("DiffuseSampler2", "car_sign_1"),
            ],
            ..Default::default()
        }
    }

    fn texture(colour: u8) -> Texture {
        let mut data = [colour, 40, 70, 0].repeat(16);
        data[4] = 200;
        Texture {
            width: 4,
            height: 4,
            dxgi_format: 28,
            mips: vec![data].into(),
            ..Default::default()
        }
    }

    #[test]
    fn one_decal_retains_distinct_high_resolution_panels_and_paint() {
        let d = Drawable {
            shaders: vec![
                panel("hood"),
                panel("door"),
                panel("vehicle_generic_smallspecmap"),
            ],
            ..Default::default()
        };
        let assets = HashMap::from([
            ("hood".into(), texture(30)),
            ("door".into(), texture(90)),
            ("vehicle_generic_smallspecmap".into(), texture(10)),
        ]);
        let mut art = [255, 0, 0, 0].repeat(4);
        art[3] = 255;
        let make = |i| compose_panel(&d, i, &assets, (2, 2, &art), [255, 255, 0]);
        let (w, h, hood) = make(0).unwrap();
        assert_eq!((w, h), (4, 4));
        let (_, _, door) = make(1).unwrap();
        // Transparent RGB at the edges must not leak into the painted base.
        assert_eq!(&hood[40..44], &[44, 38, 0, 255]);
        assert_eq!(&door[40..44], &[100, 38, 0, 255]);
        assert!(make(2).is_none());
        assert!(compose_panel(&d, 0, &assets, (1, 1, &[10, 20, 30, 255]), [255; 3]).is_none());
    }

    #[test]
    fn decal_is_projected_from_uv1_without_moving_the_base() {
        let uv0 = f32_array(&[[0., 0.], [1., 0.], [0., 1.]]);
        let uv1 = f32_array(&[[0.5, 0.], [1.5, 0.], [0.5, 1.]]);
        let g = Geometry {
            vertices: VertexData {
                positions: f32_array(&[[0.; 3]; 3]),
                uvs: vec![Some(uv0), Some(uv1)],
                ..Default::default()
            },
            indices: NdArray::from_u32(vec![1, 3], &[0, 1, 2]),
            ..Default::default()
        };
        let model = Model {
            geometries: vec![g],
            ..Default::default()
        };
        let d = Drawable {
            shaders: vec![panel("body")],
            lods: vec![Some(Lod {
                models: vec![model],
                ..Default::default()
            })],
            ..Default::default()
        };
        let assets = HashMap::from([("body".into(), texture(80))]);
        let mut art = [255, 0, 0, 0].repeat(16);
        art[8..12].copy_from_slice(&[34, 56, 78, 255]);
        let (_, _, out) = compose_panel(&d, 0, &assets, (4, 4, &art), [255; 3]).unwrap();
        assert_eq!(
            &out[..12],
            &[34, 56, 78, 255, 200, 40, 70, 255, 80, 40, 70, 255]
        );
    }
}
