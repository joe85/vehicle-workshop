//! Native gallery worker. Prefer the bundled Cycles engine.
mod cycles;
pub static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
use rageconv::{ir::*, preview_style as style, textures::decode::decode_rgba};
use std::{collections::HashMap, fs, path::{Path, PathBuf}};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Point = [f32; 3];
const W: usize = 1920;
const H: usize = W / 2;
fn dot(a: Point, b: Point) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
struct Material {
    color: Point,
    tex: Option<(usize, usize, Vec<u8>)>,
    glass: bool,
    mirror: bool,
    inner: bool,
    paint: bool,
    uses_livery_uv: bool,
    body_atlas: bool,
    trim_metal: Option<f32>,
    pearl: Option<style::PearlFinish>,
    gloss: f32,
    tire: bool,
    lit: bool,
}
impl Material {
    fn side_mirror() -> Self {
        Self { mirror: true, gloss: 1., ..Self::opaque_trim([225., 230., 234.]) }
    }

    fn opaque_trim(color: Point) -> Self {
        Self {
            color,
            tex: None,
            mirror: false,
            gloss: 0.35,
            glass: false,
            inner: false,
            paint: false,
            uses_livery_uv: false,
            body_atlas: false,
            trim_metal: None,
            pearl: None,
            tire: false,
            lit: false,
        }
    }
}
fn material(
    s: &Shader,
    assets: &HashMap<String, Texture>,
    paints: &(String, String),
    aircraft: bool,
    bike_livery_colour: Option<[u8; 3]>,
    paint_layer: Option<&str>,
) -> Material {
    material_with(s, assets, None, paints, aircraft, bike_livery_colour, paint_layer)
}

fn material_with(
    s: &Shader,
    assets: &HashMap<String, Texture>,
    extra_assets: Option<&HashMap<String, Texture>>,
    paints: &(String, String),
    aircraft: bool,
    bike_livery_colour: Option<[u8; 3]>,
    paint_layer: Option<&str>,
) -> Material {
    let lookup = |k: &str| extra_assets.and_then(|m| m.get(k)).or_else(|| assets.get(k));
    let key = s.name.as_deref().unwrap_or("");
    let sampler = |k: &str| {
        s.params
            .iter()
            .find(|p| p.name.as_deref() == Some(k))
            .and_then(|p| p.value.get("name")?.as_str())
            .unwrap_or("")
            .to_lowercase()
    };
    let mut name = s
        .params
        .iter()
        .filter_map(|p| {
            let key = p.name.as_deref()?;
            if !key.to_ascii_lowercase().contains("diffuse") {
                return None;
            }
            Some(p.value.get("name")?.as_str()?.to_lowercase())
        })
        .next()
        .unwrap_or_default();
    if key == "vehicle_licenseplate" {
        name = sampler("PlateBgSampler");
    }
    let selector = s
        .params
        .iter()
        .find(|p| p.name.as_deref() == Some("matDiffuseColor"))
        .and_then(|p| p.value.as_nd())
        .map(|a| a.as_f64_vec())
        .unwrap_or_default();
    let supplied = std::collections::HashSet::from([name.clone()])
        .into_iter()
        .filter(|s| lookup(s).is_some())
        .collect();
    use rageconv::materials::mapping::{mesh_texture, shared_window_glass};
    let shared_glass = shared_window_glass(key, mesh_texture(s, "DiffuseSampler"), |n| lookup(n).is_some())
        && lookup(&sampler("EmissiveTex")).is_none();
    let paint = !shared_glass && (key.contains("paint") || (key.ends_with("shuts")
        && !rageconv::materials::mapping::textured_shut(Some(&name), Some(&supplied), &selector)));
    let glass = shared_glass
        || rageconv::materials::mapping::flake_lens(s, assets)
        || (key.contains("glass") && !rageconv::materials::mapping::lantern_glass(&name, Some(&supplied)));
    let secondary = s.params.iter().any(|p| {
        p.name.as_deref() == Some("matDiffuseColor")
            && p.value
                .as_nd()
                .is_some_and(|a| a.as_f64_vec().starts_with(&[2., 2., 2.]))
    });
    let rgb =
        u32::from_str_radix(if secondary { &paints.1 } else { &paints.0 }, 16).unwrap_or(0x98232a);
    use rageconv::materials::mapping::{mesh_trim_finish, TrimFinish};
    let trim = mesh_trim_finish(s, lookup);
    if let Some(TrimFinish::Calibrated(swatch)) = trim {
        // Approximate the single-layer response in the studio. The packed
        // finish was already converted, so do not sample V gloss again.
        let mut m = Material::opaque_trim(swatch.diffuse.map(f32::from));
        m.gloss = 1. - f32::from(swatch.finish[1]) / 255.;
        m.trim_metal = Some(f32::from(swatch.finish[0]) / 255.);
        return m;
    }
    let chrome = trim == Some(TrimFinish::Chrome) || !paint
        && matches!(
            name.as_str(),
            "white" | "chrome" | "whitye" | "silver" | "alu_brushed03"
        );
    let decode = |name: &str| {
        let t = lookup(name)?;
        let (w, h) = (t.width as usize, t.height as usize);
        if w == 0 || h == 0 || w.max(h) > 8192 {
            return None;
        }
        let i = if w.max(h) > 2048 && t.mips.len() > 1 {
            1
        } else {
            0
        };
        let (w, h) = ((w >> i).max(1), (h >> i).max(1));
        Some((
            w,
            h,
            decode_rgba(t.mips.get(i)?, w, h, t.dxgi_format).ok()?.data,
        ))
    };
    // Some paint3 models put the full colour atlas in the second slot
    // without a _sign_ name. Keep supplied bases, masks and swatches intact.
    let overlay = if paint {
        let second = sampler("DiffuseSampler2");
        if rageconv::materials::mapping::sign_name(&second).is_some()
            || (!second.is_empty() && paint_layer.is_some())
        {
            if paint_layer == Some("") {
                None
            } else {
                let selected = paint_layer.or_else(|| {
                    bike_livery_colour.filter(|_| key == "vehicle_paint3" && !secondary)
                        .and_then(|rgb| rageconv::materials::mapping::bike_livery(&second, assets, rgb))
                });
                decode(selected.unwrap_or(&second))
            }
        } else if key == "vehicle_paint3"
            && sampler("DiffuseSampler") == "vehicle_generic_smallspecmap"
            && !assets.contains_key("vehicle_generic_smallspecmap")
        {
            decode(&second).filter(|(w, h, pixels)| {
                *w >= 64 && *h >= 64 && rageconv::materials::mapping::is_colour_atlas(pixels)
            })
        } else if key.starts_with("vehicle_paint") && !second.is_empty() {
            decode(&second).filter(|(_, _, pixels)| {
                rageconv::materials::mapping::unnumbered_artwork(s, &second, pixels)
            })
        } else {
            None
        }
    } else {
        None
    };
    let uses_livery_uv = overlay.is_some() && key.starts_with("vehicle_paint");
    let color = if trim == Some(TrimFinish::Textured) {
        rageconv::materials::mapping::TRIM_BLACK.map(f32::from)
    } else if glass {
        [38., 48., 58.]
    } else if paint || style::plain_primary_trim(s, |n| lookup(n).is_some()) {
        if paint && overlay.is_none() && paint_layer.is_none_or(str::is_empty) {
            name =
                rageconv::materials::mapping::primary_paint_skin(s, Some(assets), &|b, w, h, f| {
                    decode_rgba(b, w as usize, h as usize, f)
                        .map(|v| v.data)
                        .map_err(|_| "Unsupported format".into())
                })
                .unwrap_or_default()
        }
        [16, 8, 0].map(|a| ((rgb >> a) & 255u32) as f32)
    } else if chrome {
        [160., 162., 164.]
    } else if key == "vehicle_licenseplate" && selector.len() >= 3 {
        // Missing shared plate artwork: keep the authored base, without invented text.
        std::array::from_fn(|i| selector[i].clamp(0., 1.) as f32 * 255.)
    } else if key.contains("tire") {
        [29., 30., 33.]
    } else {
        [53., 55., 58.]
    };
    let tex = if glass || chrome {
        None
    } else {
        overlay.or_else(|| decode(&name))
    };
    Material {
        color,
        tex,
        glass,
        mirror: false,
        inner: glass && key.contains("inner"),
        paint,
        uses_livery_uv,
        body_atlas: false,
        trim_metal: None,
        pearl: None,
        gloss: if glass || chrome {
            1.
        } else if trim == Some(TrimFinish::Textured) {
            // The fallback renderer has a single gloss value per material.
            rageconv::materials::mapping::mesh_texture(s, "SpecSampler")
                .and_then(|name| decode(&name.to_lowercase()))
                .and_then(|(_, _, pixels)| pixels.get(1).copied())
                .map_or(0.12, |g| (g as f32 / 255.).min(0.99))
        } else if paint && aircraft {
            0.065
        } else if paint {
            0.78
        } else if key.contains("wheel") && !key.contains("tire") {
            0.48
        } else {
            0.12
        },
        tire: key.contains("tire"),
        lit: key.contains("emissive") || key.contains("lightsemissive"),
    }
}

#[test]
fn shared_window_diffuse_respects_local_pictures_and_special_passes() {
    use rageconv::value::{Dict, Value};
    let empty = HashMap::new();
    let local = HashMap::from([("vehicle_generic_glasswindows2".into(), Texture {
        width: 1, height: 1, dxgi_format: 28, mips: vec![vec![50, 60, 70, 80]].into(), ..Default::default()
    })]);
    let sample = |key: &str, slot: &str, assets: &HashMap<_, _>, extra: Option<&HashMap<_, _>>| {
        let mut fields = Dict::new();
        fields.set("name", "Vehicle_Generic_GlassWindows2");
        let shader = Shader {
            name: Some(key.into()),
            params: vec![ShaderParam {
                name: Some(slot.into()), value: Value::Dict(fields), ..Default::default()
            }],
            ..Default::default()
        };
        material_with(&shader, assets, extra, &("aa0000".into(), "000000".into()), false, None, None)
    };
    for slot in ["DiffuseSampler", "DiffuseTex"] {
        let badge = sample("vehicle_badges", slot, &empty, None);
        assert!(badge.glass && !badge.inner && badge.tex.is_none());
        let inner = sample("vehicle_vehglass_inner", slot, &empty, None);
        assert!(inner.glass && inner.inner);
        let light = sample("emissive", slot, &empty, None);
        assert!(light.lit && !light.glass);
        for (assets, extra) in [(&local, None), (&empty, Some(&local))] {
            let supplied = sample("vehicle_badges", slot, assets, extra);
            assert!(!supplied.glass && supplied.tex.is_some());
        }
    }
    assert!(!sample("vehicle_badges", "DiffuseSampler2", &empty, None).glass);
}

#[test]
fn plain_mesh_trim_uses_primary_colour_only_for_the_shared_placeholder() {
    use rageconv::value::{Dict, NdArray, Value};
    let sample = |name: &str, channel: f32, assets: &HashMap<String, Texture>| {
        let mut fields = Dict::new();
        fields.set("name", name);
        let shader = Shader {
            name: Some("vehicle_mesh".into()),
            params: vec![
                ShaderParam {
                    name: Some("matDiffuseColor".into()),
                    value: Value::Nd(NdArray::from_f32(vec![4], &[2., channel, channel, 0.])),
                    ..Default::default()
                },
                ShaderParam {
                    name: Some("DiffuseSampler".into()), value: Value::Dict(fields),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        material(&shader, assets, &("a51e23".into(), "c2c4c6".into()), false, None, None).color
    };
    let map = "vehicle_generic_smallspecmap";
    let red = [165., 30., 35.];
    let mut assets = HashMap::new();
    assert_eq!(sample(map, 1., &assets), red);
    assert_ne!(sample(map, 2., &assets), red);
    assert_ne!(sample(map, 5., &assets), red);
    assert_ne!(sample("fabric", 1., &assets), red);
    assets.insert(map.into(), Texture::default());
    assert_ne!(sample(map, 1., &assets), red);
}

#[test]
fn kit_artwork_uses_the_empty_paint4_layer_only_when_selected() {
    use rageconv::convert::mods::{kit_layer, KIT_TEXTURE};
    use rageconv::value::{Dict, Value};
    let mut fields = Dict::new();
    fields.set("name", "blank");
    let mut shader = Shader {
        name: Some("vehicle_paint4".into()),
        params: vec![ShaderParam {
            name: Some("DiffuseSampler2".into()),
            value: Value::Dict(fields),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut d = Drawable::default();
    let tex = Texture {
        width: 4, height: 4, dxgi_format: 28,
        mips: vec![[0, 200, 230, 255].repeat(16)].into(),
        ..Default::default()
    };
    let assets = HashMap::from([(KIT_TEXTURE.to_string(), tex)]);
    let paints = ("731488".into(), "000000".into());
    let preview = |d: &Drawable, s: &Shader| material(s, &assets, &paints, false, None, kit_layer(d, s));
    assert!(!preview(&d, &shader).uses_livery_uv);
    d.extras.set("kit_livery", KIT_TEXTURE);
    assert!(preview(&d, &shader).uses_livery_uv);
    shader.name = Some("vehicle_paint1".into());
    assert!(!preview(&d, &shader).uses_livery_uv);
    shader.name = Some("vehicle_paint3".into());
    assert!(!preview(&d, &shader).uses_livery_uv);
    let mut sign = Dict::new();
    sign.set("name", "lib_sign_1");
    shader.params[0].value = Value::Dict(sign);
    assert!(preview(&d, &shader).uses_livery_uv);
    assert!(!preview(&Drawable::default(), &shader).uses_livery_uv);
}

#[test]
fn paint3_uses_secondary_uvs_only_when_the_overlay_is_selected() {
    use rageconv::value::{Dict, Value};
    let sampler = |param: &str, name: &str| {
        let mut fields = Dict::new();
        fields.set("name", name);
        ShaderParam {
            name: Some(param.into()),
            value: Value::Dict(fields),
            ..Default::default()
        }
    };
    let base = "vehicle_generic_smallspecmap";
    let check = |second: &str, pixels: [u8; 8], supplied_base: bool| {
        let shader = Shader {
            name: Some("vehicle_paint3".into()),
            params: vec![sampler("DiffuseSampler", base), sampler("DiffuseSampler2", second)],
            ..Default::default()
        };
        let tex = Texture {
            width: 64,
            height: 64,
            dxgi_format: 28,
            mips: vec![pixels.repeat(64 * 64 / 2)].into(),
            ..Default::default()
        };
        let mut assets = HashMap::from([(second.to_lowercase(), tex)]);
        if supplied_base {
            assets.insert(base.into(), Texture::default());
        }
        let m = material(&shader, &assets, &("b6111b".into(), "000000".into()), false, None, None);
        assert_eq!(m.uses_livery_uv, m.tex.is_some());
        m.uses_livery_uv
    };
    let atlas = [255, 160, 180, 255, 255, 255, 255, 255];
    let decal = [255, 160, 180, 255, 255, 255, 255, 0];
    assert!(check("Body", atlas, false));
    assert!(!check("Body", atlas, true));
    assert!(!check("Body", decal, false));
    assert!(check("Body_sign_1", decal, false));
    assert!(!check("Body", [0, 0, 0, 255, 255, 255, 255, 255], false));
    assert!(!check("Body", [222, 80, 80, 255, 222, 80, 80, 255], false));
}

#[derive(Clone, Copy)]
struct Vertex {
    dirt_uv: [f32; 2],
    tangent: [f32; 4],
    light: [u8; 5],
    visibility: f32,
    p: Point,
    n: Point,
    uv: [f32; 2],
}
struct Draw {
    verts: Vec<Vertex>,
    faces: Vec<[usize; 3]>,
    mat: usize,
}

// Some models author both sides of a painted panel in the same material.
// Cycles can shadow one copy with the other. Match opposite winding across
// batches only when all three positions and paint UVs coincide exactly.
fn collapse_paint_backings(body: &mut [Draw], shaders: &[Shader]) {
    let painted = |d: &Draw| shaders[d.mat].name.as_deref()
        .is_some_and(|s| s.starts_with("vehicle_paint"));
    let mut seen = HashMap::new();
    let mut keep = Vec::new();
    for d in body.iter().filter(|d| painted(d)) {
        for &face in &d.faces {
            let bits = |v: f32| if v == 0. { 0 } else { v.to_bits() };
            let [a, b, c] = face.map(|i| {
                let v = &d.verts[i];
                (v.p.map(bits), v.uv.map(bits))
            });
            let key = |a, b, c| (d.mat, [a, b, c].min([b, c, a]).min([c, a, b]));
            // Some reversed copies still carry the front's vertex normals.
            // Prefer the winding that agrees with those normals, then the
            // outward-facing copy when both sides have valid normals.
            let [p, q, r] = face.map(|i| d.verts[i].p);
            let [x, y, z] = [0, 1, 2].map(|k| q[k] - p[k]);
            let [u, v, w] = [0, 1, 2].map(|k| r[k] - p[k]);
            let normal = [y * w - z * v, z * u - x * w, x * v - y * u];
            let aligned = face.map(|i| dot(normal, d.verts[i].n)).iter().sum::<f32>() > 0.;
            let score = (aligned, dot(normal, p));
            let index = keep.len();
            keep.push(true);
            if let Some((other, prev)) = seen.remove(&key(a, c, b)) {
                keep[if score > prev { other } else { index }] = false;
            } else {
                seen.insert(key(a, b, c), (index, score));
            }
        }
    }
    let mut flags = keep.into_iter();
    for d in body.iter_mut().filter(|d| painted(d)) {
        d.faces.retain(|_| flags.next().unwrap());
    }
}

// Both preview engines draw both sides. Avoid fighting between an exterior
// and its coincident, reverse-wound interior lining. The game keeps both.
fn preview_panels(body: &mut Vec<Draw>, shaders: &[Shader], assets: &HashMap<String, Texture>) {
    use rageconv::materials::mapping::{mesh_texture, uniform_pixel};
    let name = |d: &Draw| shaders[d.mat].name.as_deref().unwrap_or("");
    // Separate material batches can have unrelated vertex numbers. Compare
    // exact positions, preserving winding but ignoring the starting corner.
    let key = |verts: &[Vertex], face: [usize; 3]| {
        let [a, b, c] = face.map(|i| verts[i].p.map(|v| if v == 0. { 0 } else { v.to_bits() }));
        [a, b, c].min([b, c, a]).min([c, a, b])
    };
    let mut strip_reverse = |outside: fn(&str) -> bool, inside: &dyn Fn(&Draw) -> bool, same_texture: bool| {
        if !body.iter().any(inside) {
            return;
        }
        let texture = |d: &Draw| if same_texture {
            mesh_texture(&shaders[d.mat], "DiffuseSampler").filter(|n| !n.is_empty())
        } else { None };
        let mut exterior = std::collections::HashSet::new();
        for d in body.iter().filter(|d| outside(name(d))) {
            let tex = texture(d);
            if same_texture && tex.is_none() { continue; }
            exterior.extend(d.faces.iter().map(|&face| (tex, key(&d.verts, face))));
        }
        if !exterior.is_empty() {
            for d in body.iter_mut().filter(|d| inside(d)) {
                let tex = texture(d);
                d.faces.retain(|&[a, b, c]| !exterior.contains(&(tex, key(&d.verts, [a, c, b]))));
            }
        }
    };
    strip_reverse(
        |s| s.starts_with("vehicle_paint"),
        &|d| name(d) == "vehicle_shuts" || style::plain_panel_backing(&shaders[d.mat], assets),
        false,
    );
    strip_reverse(
        |s| matches!(s, "default" | "vehicle_lightsemissive"),
        &|d| matches!(name(d), "vehicle_interior" | "vehicle_interior2"),
        false,
    );
    // Some windshields use a translucent, solid badge on the inner face.
    // Only pair it with actual glass sharing the very same diffuse sampler.
    strip_reverse(
        |s| s == "vehicle_vehglass",
        &|d| name(d) == "vehicle_vehglass_inner" || name(d) == "vehicle_badges"
            && mesh_texture(&shaders[d.mat], "DiffuseSampler")
                .and_then(|n| assets.get(&n.to_lowercase())).and_then(uniform_pixel)
                .is_some_and(|p| (1..255).contains(&p[3])),
        true,
    );
    collapse_paint_backings(body, shaders);
    body.retain(|d| !d.faces.is_empty());
}

#[test]
fn preview_removes_only_exact_reverse_linings_on_paint_and_windows() {
    use rageconv::value::{Dict, NdArray, Value};
    let shader = |kind: &str, texture: &str, slot: f32| {
        let mut sampler = Dict::new();
        sampler.set("name", texture);
        Shader {
            name: Some(kind.into()),
            params: vec![
                ShaderParam { name: Some("DiffuseSampler".into()), value: Value::Dict(sampler), ..Default::default() },
                ShaderParam { name: Some("matDiffuseColor".into()),
                    value: Value::Nd(NdArray::from_f32(vec![3], &[2., slot, slot])), ..Default::default() },
            ],
            ..Default::default()
        }
    };
    let shaders = [
        shader("vehicle_paint1", "paint", 1.),
        shader("vehicle_mesh", "flat", 5.),
        shader("vehicle_mesh", "pattern", 5.),
        shader("vehicle_mesh", "flat", 2.),
        shader("vehicle_vehglass", "tint", 5.),
        shader("vehicle_vehglass_inner", "tint", 5.),
        shader("vehicle_vehglass_inner", "other", 5.),
        shader("vehicle_badges", "tint", 5.),
        shader("vehicle_badges", "other", 5.),
    ];
    let tex = |a: u8, b: u8, alpha| Texture {
        width: 2, height: 1, dxgi_format: 28,
        mips: vec![vec![a, a, a, alpha, b, b, b, alpha]].into(), ..Default::default()
    };
    let assets = HashMap::from([
        ("flat".into(), tex(8, 8, 255)), ("pattern".into(), tex(8, 192, 255)),
        ("tint".into(), tex(0, 0, 82)), ("other".into(), tex(0, 0, 82)),
    ]);
    let draw = |mat: usize| {
        let z = if mat < 4 { 0. } else { 1. };
        let verts = [[0.,0.,z], [1.,0.,z], [0.,1.,z], [0.,1.,z+0.0001]].map(|p| Vertex {
            p, n: [0.,0.,1.], uv: [0.;2], dirt_uv: [0.;2], tangent: [0.;4], light: [0;5], visibility: 1.,
        }).to_vec();
        let faces = if matches!(mat, 0 | 4) { vec![[0,1,2]] } else { vec![[1,0,2], [0,1,2], [1,0,3]] };
        Draw { mat, verts, faces }
    };
    let mut body: Vec<_> = (0..shaders.len()).map(draw).collect();
    preview_panels(&mut body, &shaders, &assets);
    for i in [1, 5, 7] {
        assert_eq!(body[i].faces, [[0,1,2], [1,0,3]]);
    }
    for i in [0, 2, 3, 4, 6, 8] {
        assert_eq!(body[i].faces, draw(i).faces);
    }
}

#[test]
fn only_reverse_copies_are_removed_from_panel_backings() {
    let shaders = ["vehicle_paint3", "vehicle_shuts", "vehicle_decal", "default", "vehicle_interior2"].map(|name| Shader {
        name: Some(name.into()),
        ..Shader::default()
    });
    let vertex = |p| Vertex {
        p,
        n: [0.; 3],
        uv: [0.; 2],
        dirt_uv: [0.; 2],
        tangent: [0.; 4],
        light: [0; 5],
        visibility: 1.,
    };
    let [a, b, c, d] = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]].map(vertex);
    let mut body = vec![
        Draw {
            mat: 1,
            verts: vec![b, a, c, d],
            faces: vec![[0, 1, 2], [0, 1, 3], [1, 0, 2]],
        },
        Draw {
            mat: 0,
            verts: vec![a, b, c],
            faces: vec![[0, 1, 2]],
        },
        Draw {
            mat: 2,
            verts: vec![a, b, c],
            faces: vec![[0, 2, 1]],
        },
        Draw {
            mat: 3,
            verts: vec![a, b, d],
            faces: vec![[0, 1, 2]],
        },
        Draw {
            mat: 4,
            verts: vec![b, d, a, c],
            faces: vec![[1, 0, 2], [0, 1, 2], [0, 2, 3]],
        },
    ];
    preview_panels(&mut body, &shaders, &HashMap::new());
    assert_eq!(body[0].faces, [[0, 1, 3], [1, 0, 2]]);
    assert_eq!(body[1].faces, [[0, 1, 2]]);
    assert_eq!(body[2].faces, [[0, 2, 1]]);
    assert_eq!(body[4].faces, [[0, 1, 2], [0, 2, 3]]);
}
#[test]
fn paint_backings_require_matching_material_position_and_uv() {
    let shaders = ["vehicle_paint3", "vehicle_paint3", "vehicle_decal"].map(|name| Shader {
        name: Some(name.into()), ..Shader::default()
    });
    let panel = |mat, reverse, z, u| Draw {
        mat,
        verts: [[0., 0., z], [1., 0., z], [0., 1., z]].map(|p| Vertex {
            p, n: [0., 0., if reverse { -1. } else { 1. }],
            uv: [u, 0.], dirt_uv: [0.; 2], tangent: [0.; 4], light: [0; 5], visibility: 1.,
        }).to_vec(),
        faces: vec![if reverse { [1, 0, 2] } else { [0, 1, 2] }],
    };
    let mut body = vec![
        panel(0, true, 1., 0.), panel(0, false, 1., 0.),
        panel(0, true, 1., 0.25), panel(0, true, 1.001, 0.),
        panel(1, true, 1., 0.), panel(2, true, 1., 0.), panel(2, false, 1., 0.),
    ];
    preview_panels(&mut body, &shaders, &HashMap::new());
    assert_eq!(body.len(), 6);
    assert_eq!(body[0].verts[0].n[2], 1.);

    // A reverse copy with identical normals must lose even on an inset panel.
    let mut flipped = panel(0, true, -1., 0.);
    for v in &mut flipped.verts { v.n = [0., 0., 1.]; }
    let mut body = vec![flipped, panel(0, false, -1., 0.)];
    preview_panels(&mut body, &shaders, &HashMap::new());
    assert_eq!(body.len(), 1);
    assert_eq!(body[0].faces, [[0, 1, 2]]);
}

fn preview_level(d: &Drawable) -> Option<usize> {
    d.lods.iter().position(|l| l.as_ref().is_some_and(|l| !l.models.is_empty()))
}
fn meshes(d: &Drawable) -> impl Iterator<Item = &Geometry> {
    preview_level(d).and_then(|level| d.lods[level].as_ref())
        .into_iter()
        .flat_map(|l| &l.models)
        .flat_map(|m| &m.geometries)
}
fn geometry(g: &Geometry, offset: Point, mirror: bool) -> Draw {
    let v = &g.vertices;
    let p = v.positions.as_f64_vec();
    let n = v
        .normals
        .as_ref()
        .map(|a| a.as_f64_vec())
        .unwrap_or_default();
    let uv = v
        .uvs
        .first()
        .and_then(Option::as_ref)
        .map(|a| a.as_f64_vec())
        .unwrap_or_default();
    let dirt = v
        .uvs
        .get(1)
        .and_then(Option::as_ref)
        .map(|a| a.as_f64_vec())
        .unwrap_or_default();
    let tangent = v
        .tangents
        .as_ref()
        .map(|a| a.as_f64_vec())
        .unwrap_or_default();
    let scale = if mirror { [-1., -1., 1.] } else { [1.; 3] };
    let verts = p
        .chunks_exact(3)
        .enumerate()
        .map(|(i, row)| Vertex {
            light: [255; 5],
            visibility: 1.,
            p: std::array::from_fn(|k| offset[k] + scale[k] * row[k] as f32),
            n: std::array::from_fn(|k| scale[k] * n.get(3 * i + k).copied().unwrap_or(0.) as f32),
            uv: std::array::from_fn(|k| uv.get(2 * i + k).copied().unwrap_or(0.) as f32),
            dirt_uv: std::array::from_fn(|k| {
                dirt.get(2 * i + k)
                    .or_else(|| uv.get(2 * i + k))
                    .copied()
                    .unwrap_or_default() as f32
            }),
            tangent: std::array::from_fn(|k| {
                tangent.get(4 * i + k).copied().unwrap_or_default() as f32
                    * scale.get(k).copied().unwrap_or(1.)
            }),
        })
        .collect();
    let faces = g
        .indices
        .as_f64_vec()
        .chunks_exact(3)
        .map(|f| [f[0] as usize, f[1] as usize, f[2] as usize])
        .filter(|f| f.iter().all(|&i| i < v.count()))
        .collect();
    Draw {
        verts,
        faces,
        mat: g.shader_index as usize,
    }
}
// The bay spacing and equipment scale with the vehicle's projected metres.
fn hangar(x: f32, y: f32, scale: f32, shade: f32) -> [u8; 3] {
    let wall = H as f32 * 0.53;
    let metre = (scale * 0.64).clamp(14., 135.);
    let bay = (metre * 7.).clamp(210., 740.);
    let u = (x + bay * 0.5).rem_euclid(bay) - bay * 0.5;
    let beam = bay * 0.024;
    let amber = [245, 178, 76];
    let steel = [56, 67, 78];
    if y < wall {
        let dx = (x + W as f32 * 0.39).abs() / metre;
        let z = (wall - y) / metre;
        if dx < 0.64 && z < 1.15 {
            if z < 0.16 {
                if (dx - 0.45).abs() < 0.08 {
                    return steel;
                }
            } else if z > 1.05 {
                return steel;
            } else if dx < 0.54 && z % 0.166 < 0.036 {
                return [89, 54, 49];
            } else {
                return [190, 57, 39];
            }
        }
        if (y - 174.).abs() < 9. || u.abs() > bay * 0.5 - beam {
            if y > wall - metre * 1.45 {
                return amber;
            }
            return steel;
        }
        if y < 165. {
            if (y - 82.).abs() < 3. || u.rem_euclid(bay * 0.25) < 5. {
                return steel;
            }
            let light = 221. + 18. * (y / 165.) + 16. * (1. - (u / bay * 2.).powi(2));
            return [light as u8, (light + 6.) as u8, 255];
        }
        if (y - 228.).abs() < 4. && u.abs() < bay * 0.31 {
            return [255, 249, 223];
        }
        let glow = 75. * (-((y - 229.) / 92.).powi(2) - (u / (bay * 0.43)).powi(4)).exp();
        let foot = 36. * (-(wall - y) / 27.).exp();
        let v = 105. + glow - 38. * (u / bay * 2.).powi(6) - foot;
        return [v as u8, (v + 9.) as u8, (v + 17.) as u8];
    }
    let depth = (y - wall) / (H as f32 - wall);
    let perspective = 1. + depth * 1.7;
    let across = x / perspective;
    let line = (across.abs() - W as f32 * 0.25).abs();
    if (line < 3.5 || (line - 8.).abs() < 0.9 || (y - wall - 35.).abs() < 2.) && shade > 0.85 {
        return amber;
    }
    let grid = (across.rem_euclid(bay * 0.66) < 1.6) || (depth / perspective * 7.).fract() < 0.009;
    let pool = 24. * (-((u / bay) * 2.65).powi(2) - ((depth - 0.32) / 0.36).powi(2)).exp();
    let v = (149. + 47. * depth + pool - 42. * (-depth * 24.).exp() - if grid { 19. } else { 0. })
        * shade;
    [v as u8, (v + 4.) as u8, (v + 9.) as u8]
}
fn bay(x: f32, y: f32, shade: f32) -> [u8; 3] {
    let h = H as f32 * 0.43;
    let depth = (y - h) / (H as f32 - h);
    if depth < 0. {
        let ridge = (0.6 + 0.4 * (x * 0.007).sin())
            * (32. + 6. * (x * 0.028).cos() + 3. * (x * 0.063).sin());
        if h - y < ridge {
            return [122, 159, 168];
        }
        return [(212. + depth * 116.) as u8, (234. + depth * 57.) as u8, 250];
    }
    let phase = (depth + 0.11).ln() * 110.;
    let wave = (phase + 1.8 * (x * 0.026 + phase * 0.13).cos()).sin()
        + 0.6 * (phase * 2.3 + 2.7 * (x * 0.05 + phase * 0.07).sin()).sin()
        + 0.34 * (x * 0.13 + phase * 3.6).cos();
    let spark = (wave - 1.42).max(0.) * 230.;
    let v = wave * 16. + spark + depth * 26.;
    [
        (shade * (34. + v)) as u8,
        (shade * (109. + v)) as u8,
        (shade * (142. + v)) as u8,
    ]
}
mod studio;
fn save(path: &Path, img: &[u8], scale: usize) -> Result<()> {
    let mut png = png::Encoder::new(
        fs::File::create(path)?,
        (W / scale) as u32,
        (H / scale) as u32,
    );
    png.set_color(png::ColorType::Rgb);
    png.set_compression(png::Compression::Fast);
    let mut out = png.write_header()?;
    if scale == 1 {
        out.write_image_data(img)?
    } else {
        let mut card = vec![];
        for y in (0..H).step_by(scale) {
            for x in (0..W).step_by(scale) {
                for k in 0..3 {
                    let mut sum = 0;
                    for dy in 0..scale {
                        for dx in 0..scale {
                            sum += img[((y + dy) * W + x + dx) * 3 + k] as usize
                        }
                    }
                    card.push((sum / (scale * scale)) as u8)
                }
            }
        }
        out.write_image_data(&card)?
    }
    out.finish()?;
    Ok(())
}
// Only Workshop requests a live stream. A length-prefixed "view\n" + PNG
// travels over stdout, without exposing temporary paths or publishing partial galleries.
fn send_preview(view: &str, png: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let size = (view.len() + 1 + png.len()) as u32;
    out.write_all(&size.to_le_bytes())?;
    writeln!(out, "{view}")?;
    out.write_all(png)?;
    out.flush()
}

fn save_view(dir: &Path, view: &str, rgb: &[u8]) -> Result<()> {
    let frame = dir.join(format!("{view}.png"));
    save(&frame, rgb, 1)?;
    if std::env::var_os("RAGECONV_PREVIEW_STREAM").is_some() {
        // A closed viewer must not invalidate the saved previews.
        if let Ok(bytes) = fs::read(&frame) {
            let _ = send_preview(view, &bytes);
        }
    }
    save(&dir.join(format!("{view}-card.png")), rgb, 3)
}

fn preview_fragment(source: &Path, folder: &Path, model: &str) -> Result<Fragment> {
    let mut fragment = rageconv::gta5::read_yft(source)?.fragment;
    for level in rageconv::convert::strays::remove_stray_triangles(&mut fragment.drawable) {
        eprintln!("LOD {level}: removed isolated triangle far outside the vehicle");
    }
    // Match conversion before either renderer computes wheel contact or framing.
    if rageconv::convert::extras::restore_paired_lights(&mut fragment).is_some() {
        eprintln!("Separated coincident rear lights into left and right emitters");
    }
    for part in rageconv::convert::extras::repair_mirrored_attachments(&mut fragment) {
        eprintln!("Restored mirrored attachment: {part}");
    }
    for extra in rageconv::convert::extras::resolve_painted_extras(&mut fragment, source) {
        eprintln!("Omitted duplicate finish on coincident extra: {extra}");
    }
    for extra in rageconv::convert::extras::omit_grounded_extras(&mut fragment, source)? {
        eprintln!("Omitted script extra below both tires: {extra}");
    }
    let mut report = ConversionReport::default();
    let saved_mods = crate::package::mods::load_selection(&folder.join(crate::package::mods::FILE))?;
    let mod_atts = crate::package::mods::resolve(folder, model, &saved_mods)?;
    if !mod_atts.is_empty() {
        rageconv::convert::mods::apply_mods(&mut fragment, &source.to_string_lossy(), &mod_atts, None, &mut report)?;
    }
    rageconv::convert::mods::hide_bones(&mut fragment, &crate::package::mods::resolve_hidden_extras(&saved_mods));
    let shells = rageconv::convert::shell::find_shells(folder, model);
    let shells = crate::package::mods::remaining_shells(folder, model, &saved_mods, shells)?;
    rageconv::convert::shell::attach_shells(&mut fragment, &shells, source, &mut report);
    let drawable = &mut fragment.drawable;
    for g in drawable.lods.iter_mut().flatten().flat_map(|l| &mut l.models)
        .flat_map(|m| &mut m.geometries)
    {
        rageconv::convert::geometry::repair_surface(g, &mut report, "preview");
    }
    Ok(fragment)
}

#[test]
#[ignore = "Set FXSHRIKE_YFT to the imported fxshrike_hi.yft beside vehicles.meta"]
fn preview_filters_grounded_bike_extras_before_rendering() {
    let path = std::path::PathBuf::from(std::env::var_os("FXSHRIKE_YFT").unwrap());
    let mut expected = rageconv::gta5::read_yft(&path).unwrap().fragment;
    let triangles = |f: &Fragment| {
        meshes(&f.drawable)
            .map(|g| g.indices.as_f64_vec().len() / 3)
            .sum::<usize>()
    };
    let original = triangles(&expected);
    let hidden = rageconv::convert::extras::omit_grounded_extras(&mut expected, &path).unwrap();
    assert_eq!(hidden, ["extra_7"]);
    assert!(triangles(&expected) < original);
    let folder = path.parent().unwrap_or(&path);
    let model = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    assert_eq!(
        triangles(&preview_fragment(&path, folder, model.trim_end_matches("_hi")).unwrap()),
        triangles(&expected)
    );
}

pub fn run(folder: &Path) -> Result<()> {
    let model = folder
        .file_name()
        .and_then(|x| x.to_str())
        .ok_or("No model name")?;
    let hi = folder.join(format!("{model}_hi.yft"));
    let source = if hi.is_file() {
        hi
    } else {
        folder.join(format!("{model}.yft"))
    };
    let saved = crate::package::plate::load(&folder.join(crate::package::plate::FILE))?;
    let mut f = preview_fragment(&source, folder, model)?;
    let d = &mut f.drawable;
    let bones = &d.skeleton.as_ref().ok_or("Missing skeleton")?.bones;
    let names: Vec<_> = bones.iter().map(|b| b.name.to_lowercase()).collect();
    let kind = if style::aircraft(folder, model, &names) {
        "aircraft"
    } else if style::motorcycle(folder, model, &names) {
        "bike"
    } else if style::watercraft(folder, model, &names) {
        "boat"
    } else {
        "car"
    };
    let mut assets = HashMap::new();
    for t in &d.embedded_textures {
        if let Some(name) = &t.name {
            assets.insert(name.to_lowercase(), t.clone());
        }
    }
    let mut paths = fs::read_dir(folder)?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    paths.sort_by_key(|p| {
        (
            p.file_stem().is_some_and(|s| s.eq_ignore_ascii_case(model)),
            p.clone(),
        )
    });
    for p in paths {
        if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ytd")) {
            for tex in rageconv::gta5::read_ytd(p)?.textures.into_iter().flatten() {
                if let Some(n) = &tex.name {
                    assets.insert(n.to_lowercase(), tex);
                }
            }
        }
    }
    rageconv::textures::embedded::insert_shared_assets(&mut assets);
    for tex in rageconv::textures::draw_plain_meshes(&mut d.shaders, model, |key| assets.get(key)) {
        if let Some(name) = &tex.name {
            assets.insert(name.clone(), tex);
        }
    }
    let layers = rageconv::materials::mapping::paint_layers(d, &assets);
    let removed = rageconv::convert::extras::resolve_paint_overlap(d, &layers);
    if removed > 0 { eprintln!("Omitted {removed} duplicate faces under painted panels"); }
    if kind == "bike" {
        let badges = rageconv::convert::extras::restore_fairing_badges(d, &assets, &layers);
        if badges > 0 { eprintln!("Restored {badges} fairing badges from decal_logo"); }
    }
    let artwork = saved.as_ref().map(|p|p.texture(model)).transpose()?;
    if artwork.is_some() {
        if let Some(slot) = preview_level(d) {
            rageconv::convert::plates::select(d, &[slot])?;
        }
    }
    let bones = &d.skeleton.as_ref().unwrap().bones;
    let saved_mods = crate::package::mods::load_selection(&folder.join(crate::package::mods::FILE))?;
    let selected_livery = crate::package::mods::resolve_livery(folder, &saved_mods)?;
    let choice = rageconv::paint_choice::PaintChoice::load(folder)?;
    let (factory, local) = style::resolve_paint(folder, model, choice, d, &assets, selected_livery.as_deref())?;
    let paints = factory.pair(folder, model, &names);
    let dashboard = factory.dashboard.or_else(|| style::dashboard_paint(folder, model));
    let secondary = factory.secondary.map(|p| p.rgb);
    let pearl = factory.pearl;
    let bike_livery_colour = factory.primary.filter(|_| kind == "bike").map(|p| p.rgb);
    let level = preview_level(d).ok_or("No preview geometry")?;
    let mut mats: Vec<_> = d
        .shaders
        .iter()
        .enumerate()
        .map(|(i, s)| {
            if let Some(tx) = artwork.as_ref().filter(|_|rageconv::convert::plates::source(s).is_some()) {
                return Material {
                    color: [255.;3], tex: Some((tx.width as usize, tx.height as usize, tx.mips[0].clone())),
                    glass:false, mirror:false, inner:false, paint:false, uses_livery_uv:false, body_atlas:false, trim_metal:None,
                    pearl:None, gloss:0.12, tire:false, lit:false,
                };
            }
            let layer = local.bindings.get(&i).or_else(|| layers.get(&i)).map(String::as_str);
            let mut m = material(s, &assets, &paints, kind == "aircraft", bike_livery_colour, layer);
            let paint = factory.panel(s, |n| assets.contains_key(n));
            if paint.is_some_and(|p| p.native_chrome(s, layer.is_some()))
            {
                let mut chrome = Material::opaque_trim([255.; 3]);
                chrome.trim_metal = Some(1.);
                chrome.gloss = 1.;
                return chrome;
            }
            let tint = style::mesh_tint(s, secondary, dashboard);
            let panel = m.tex.as_ref().filter(|_| m.uses_livery_uv).and_then(|(w,h,rgba)| {
                rageconv::materials::livery::compose_panel(d, i, &assets, (*w,*h,rgba),
                    tint.unwrap_or_else(|| m.color.map(|c| c as u8)))
            });
            if let Some(panel) = panel {
                m.tex = Some(panel);
                m.uses_livery_uv = false;
            } else if let Some(tint) = tint {
                if let Some((_, _, data)) = &mut m.tex {
                    style::tint_secondary(data, tint);
                } else if style::secondary_mesh(s) && s.params.iter().any(|p| {
                    p.name.as_deref() == Some("DiffuseSampler")
                        && p.value.get("name").and_then(|v| v.as_str())
                            .is_some_and(|n| n.eq_ignore_ascii_case("vehicle_generic_smallspecmap"))
                }) {
                    m.color = tint.map(f32::from);
                }
            }
            if !assets.contains_key("vehicle_generic_smallspecmap") && m.tex.is_some() {
                if let Some(power) = style::wheel_reflection(s, &d.shaders) {
                    m.gloss = power.min(0.99);
                }
            }
            if (m.tex.is_none() || local.liveries.contains_key(&i)) && !local.matte.contains(&i) && m.trim_metal.is_none() {
                m.pearl = style::pearl_finish(s, pearl);
            }
            if let Some(paint) = paint.filter(|_| m.trim_metal.is_none() && m.pearl.is_none()
                && !m.glass && !m.lit && !m.uses_livery_uv) {
                let [metal, rough] = paint.finish.response();
                m.trim_metal = Some(f32::from(metal) / 255.);
                m.gloss = 1. - f32::from(rough) / 255.;
                if m.paint && m.tex.is_none() && layer.is_none() {
                    if let Some(base) = style::panel_pattern(s, &assets) {
                        let t = &assets[&base];
                        let (w,h) = (t.width as usize, t.height as usize);
                        if let Ok(mut image) = decode_rgba(&t.mips[0], w, h, t.dxgi_format) {
                            style::tint_secondary(&mut image.data, paint.rgb);
                            for p in image.data.chunks_exact_mut(4) { p[3] = 255; }
                            m.tex = Some((w,h,image.data));
                        }
                    }
                }
            }
            if local.matte.contains(&i) {
                matte_trim(s, &assets, &mut m);
            }
            if rageconv::materials::mapping::emissive_body_atlas(d, i, &assets) {
                m.body_atlas = true;
                m.lit = false;
                m.gloss = 0.82;
            }
            m
        })
        .collect();
    // The source swatch can also cover wheel hardware and the cabin mirror.
    // Keep its original slot intact for the remaining draws and wheel instances.
    let mut mirror_slot = None;
    for model in &mut d.lods[level].as_mut().unwrap().models {
        let mut extra = Vec::new();
        let mut faces = Vec::new();
        for g in &mut model.geometries {
            let i = g.shader_index as usize;
            if local.matte.contains(&i) || local.bindings.contains_key(&i) || layers.contains_key(&i)
                || d.shaders.get(i).is_some_and(|s| style::mesh_tint(s, secondary, dashboard).is_some())
                || !d.shaders.get(i).is_some_and(|s| rageconv::materials::mirror_glass::candidate(s, &assets))
            {
                continue;
            }
            if let Some((rest, mut pair)) = rageconv::materials::mirror_glass::split_pair(g) {
                faces.extend(pair.vertices.positions.to_f32());
                pair.shader_index = *mirror_slot.get_or_insert_with(|| {
                    d.shaders.push(Shader { name: Some("vehicle_mesh".into()), ..Default::default() });
                    mats.push(Material::side_mirror());
                    (mats.len() - 1) as i64
                });
                if let Some(rest) = rest {
                    *g = rest;
                    extra.push(pair);
                } else {
                    *g = pair;
                }
            }
        }
        if !faces.is_empty() {
            for g in &mut model.geometries {
                let i = g.shader_index as usize;
                if !mats.get(i).is_some_and(|m| m.glass) {
                    continue;
                }
                if let Some(rgb) = rageconv::materials::mirror_glass::housing_color(g, &d.shaders[i], &assets, &faces) {
                    // Use a separate opaque draw so other glass sharing this slot
                    // retains its opacity and the casing cannot emit lamp light.
                    g.shader_index = mats.len() as i64;
                    d.shaders.push(Shader::default());
                    mats.push(Material::opaque_trim(rgb.map(f32::from)));
                }
            }
        }
        model.geometries.extend(extra);
    }
    for g in d.lods.iter_mut().flatten().flat_map(|l| &mut l.models)
        .flat_map(|m| &mut m.geometries)
    {
        if mats.get(g.shader_index as usize).is_some_and(|m| m.uses_livery_uv) {
            rageconv::convert::geometry::use_livery_uv(&mut g.vertices);
        }
    }
    let mut draws: Vec<_> = meshes(d)
        .filter(|g| {
            d.shaders
                .get(g.shader_index as usize)
                .is_some_and(|s| !s.name.as_deref().unwrap_or("").contains("rotor"))
        })
        .map(|g| geometry(g, [0.; 3], false))
        .collect();
    preview_panels(&mut draws, &d.shaders, &assets);
    let worlds = rageconv::skeleton::derive::worlds_any(bones)?;
    let mut wheels = vec![];
    for ch in &f.children {
        let Some(draw) = &ch.drawable else { continue };
        if meshes(draw).any(|g| {
            d.shaders
                .get(g.shader_index as usize)
                .and_then(|s| s.name.as_ref())
                .is_some_and(|s| s.contains("tire"))
        }) {
            if let Some(i) = bones.iter().position(|b| b.tag == ch.bone_tag) {
                wheels.push((&names[i], draw))
            }
        }
    }
    for (n, w) in names.iter().zip(worlds) {
        if !(n.starts_with("wheel_l") || n.starts_with("wheel_r")) || n.len() < 8 {
            continue;
        }
        if let Some((key, draw)) = wheels.iter().min_by_key(|(key, _)| {
            if *key == n {
                0
            } else if key.get(7..) == n.get(7..) {
                1
            } else {
                2
            }
        }) {
            for g in meshes(draw) {
                draws.push(geometry(
                    g,
                    [w[0][3] as f32, w[1][3] as f32, w[2][3] as f32],
                    n.as_bytes().get(6) != key.as_bytes().get(6),
                ))
            }
        }
    }
    draws.retain(|d| d.mat < mats.len() && !d.faces.is_empty());
    if draws.is_empty() {
        return Err("No preview geometry".into());
    }
    studio::ground(&mut draws, &mats, kind);
    draws.sort_by_key(|d| mats[d.mat].glass);
    let tmp = tempfile::tempdir_in(folder)?;
    if kind != "car" {
        let mut low = [f32::INFINITY; 3];
        let mut high = [f32::NEG_INFINITY; 3];
        for v in draws.iter().flat_map(|d| &d.verts) {
            for i in 0..3 {
                low[i] = low[i].min(v.p[i]);
                high[i] = high[i].max(v.p[i])
            }
        }
        let metres: [f32; 3] = std::array::from_fn(|i| high[i] - low[i]);
        fs::write(
            tmp.path().join("dimensions.json"),
            serde_json::to_vec(&serde_json::json!({"kind":kind,"metres":metres}))?,
        )?;
    }
    let views = [
        ("quarter", -39.),
        ("side", -90.),
        ("rear", -141.),
        ("front", 0.),
    ];
    let engine = std::env::current_exe()?
        .with_file_name("cycles")
        .join("cycles.exe");
    if engine.is_file() && std::env::var("RAGECONV_RENDERER").as_deref() != Ok("rust") {
        cycles::gallery(
            &engine,
            tmp.path(),
            &mut draws,
            &mats,
            &d.shaders,
            &assets,
            style::preview_dirt(folder, model) as f32,
            kind,
            &views,
        )?;
    } else {
        let floor = studio::Floor::new(&draws, &mats);
        studio::bake_visibility(&mut draws, &mats);
        // Share geometry and textures across views. Leave CPU headroom for Workshop.
        let workers = (std::thread::available_parallelism().map_or(1, usize::from) / 2).clamp(1, 4);
        let render = |angle| studio::render(&draws, &mats, angle, kind, &floor);
        for batch in views.chunks(workers) {
            std::thread::scope(|scope| -> Result<()> {
                let (tx, rx) = std::sync::mpsc::channel();
                let jobs: Vec<_> = batch.iter().map(|&(view, angle)| {
                    let tx = tx.clone();
                    scope.spawn(move || { let _ = tx.send((view, render(angle))); })
                }).collect();
                drop(tx);
                for (view, img) in rx {
                    save_view(tmp.path(), view, &img)?;
                }
                for job in jobs {
                    job.join().map_err(|_| "Gallery render failed")?;
                }
                Ok(())
            })?;
        }
    }
    if CANCEL.load(std::sync::atomic::Ordering::Relaxed) {
        return Err("Preview cancelled".into());
    }
    if saved != crate::package::plate::load(&folder.join(crate::package::plate::FILE))? {
        return Err("Plate changed during render".into());
    }
    let gallery = folder.join("preview");
    fs::create_dir_all(&gallery)?;
    for f in fs::read_dir(tmp.path())? {
        let f = f?;
        fs::rename(f.path(), gallery.join(f.file_name()))?
    }
    fs::copy(gallery.join("quarter-card.png"), folder.join("preview.png"))?;
    Ok(())
}

fn save_rgb(path: &Path, img: &[u8], w: u32, h: u32) -> Result<()> {
    let mut png = png::Encoder::new(fs::File::create(path)?, w, h);
    png.set_color(png::ColorType::Rgb);
    png.set_compression(png::Compression::Fast);
    png.write_header()?.write_image_data(img)?;
    Ok(())
}

fn part_meshes(d: &Drawable) -> impl Iterator<Item = &Geometry> {
    let lod = d
        .lods
        .get(1)
        .and_then(|l| l.as_ref())
        .filter(|l| !l.models.is_empty())
        .or_else(|| d.lods.iter().flatten().find(|l| !l.models.is_empty()));
    lod.into_iter()
        .flat_map(|l| &l.models)
        .flat_map(|m| &m.geometries)
        .filter(|g| g.vertices.count() > 0 && g.indices.size() >= 3)
}

fn extra_draws(d: &Drawable, bone_name: &str) -> Vec<Draw> {
    let Some(bones) = d.skeleton.as_ref().map(|s| s.bones.as_slice()) else {
        return vec![];
    };
    let mut keep = std::collections::BTreeSet::new();
    for (i, b) in bones.iter().enumerate() {
        if b.name.eq_ignore_ascii_case(bone_name) {
            keep.insert(i as i64);
        }
    }
    if keep.is_empty() {
        return vec![];
    }
    loop {
        let mut added = false;
        for (i, b) in bones.iter().enumerate() {
            let idx = i as i64;
            if !keep.contains(&idx) && b.parent >= 0 && keep.contains(&b.parent) {
                keep.insert(idx);
                added = true;
            }
        }
        if !added {
            break;
        }
    }
    let Some(lod) = d.lods.iter().flatten().find(|l| !l.models.is_empty()) else {
        return vec![];
    };
    let mut out = Vec::new();
    for m in &lod.models {
        for g in &m.geometries {
            if g.vertices.count() == 0 || g.indices.size() < 3 {
                continue;
            }
            if !m.skinned {
                if keep.contains(&m.bone_index) {
                    out.push(geometry(g, [0.; 3], false));
                }
                continue;
            }
            let (Some(bi), Some(bw), Some(pal)) = (
                g.vertices.blend_indices.as_ref(),
                g.vertices.blend_weights.as_ref(),
                g.bone_palette.as_ref(),
            ) else {
                if keep.contains(&m.bone_index) {
                    out.push(geometry(g, [0.; 3], false));
                }
                continue;
            };
            let n = g.vertices.count();
            let k = bw.shape[1];
            let ki = bi.shape[1];
            let mut draw = geometry(g, [0.; 3], false);
            draw.faces.retain(|&[a, b, c]| {
                [a, b, c].into_iter().any(|vi| {
                    if vi >= n {
                        return false;
                    }
                    let mut best_slot = 0usize;
                    let mut best_w = -1i128;
                    for s in 0..k {
                        let w = bw.get_int(vi * k + s);
                        if w > best_w {
                            best_w = w;
                            best_slot = s;
                        }
                    }
                    if best_w <= 0 {
                        return false;
                    }
                    let p_idx = bi.get_int(vi * ki + best_slot) as usize;
                    pal.get(p_idx).is_some_and(|&bone_idx| keep.contains(&bone_idx))
                })
            });
            if !draw.faces.is_empty() {
                out.push(draw);
            }
        }
    }
    out
}

/// The converter keeps the authored colour of trim that is matte by choice, instead of its calibrated reflection.
fn matte_trim(s: &Shader, assets: &HashMap<String, Texture>, m: &mut Material) {
    use rageconv::materials::mapping::{mesh_texture, uniform_pixel};
    m.gloss = 0.;
    if m.trim_metal.take().is_some() {
        m.tex = mesh_texture(s, "DiffuseSampler")
            .and_then(|n| uniform_pixel(assets.get(&n.to_lowercase())?))
            .map(|pixel| (1, 1, pixel.to_vec()));
    }
}

/// Wheels borrow plain textures that ship with GTA V and are not in the pack, and draw chrome as a dark swatch that only
/// the game's reflections brighten.
fn wheel_finish(s: &Shader, assets: &HashMap<String, Texture>, mut m: Material) -> Material {
    const SWATCH: i64 = 128;
    // The chrome rule shared with the conversion already decided this one.
    if m.trim_metal.is_some() {
        return m;
    }
    let name = s
        .params
        .iter()
        .filter(|p| p.name.as_deref().is_some_and(|n| n.to_ascii_lowercase().contains("diffuse")))
        .find_map(|p| Some(p.value.get("name")?.as_str()?.to_lowercase()))
        .unwrap_or_default();
    let plain = assets.get(&name).is_none_or(|t| (t.width.max(t.height) as i64) <= SWATCH);
    let missing = !assets.contains_key(&name);
    if plain && (["chrome", "crome", "mirror"].iter().any(|w| name.contains(w)))
        || missing && name == "vehicle_generic_smallspecmap"
    {
        m.color = [160., 162., 164.];
        m.tex = None;
        m.gloss = 1.;
        m.tire = false;
    } else if missing && name.contains("black") {
        m.color = [24., 25., 27.];
    }
    m
}
/// The linear colour of a repainted part, and how much brighter than its texture it is. Without that it is plain.
type WheelPaint = Option<(Point, Option<f32>)>;
/// Draws mod shop wheels, each from its file to its picture. A wheel that cannot be read is skipped.
/// `paint` gives the parts of a wheel their chosen colours, and `tint` puts one on a texel.
pub fn render_wheels(
    wheels: &[(PathBuf, PathBuf)],
    paint: impl Fn(usize, &[Shader], &[Texture]) -> Result<Vec<WheelPaint>> + Sync,
    tint: fn([u8; 3], Point, f32) -> [u8; 3],
) -> Result<()> {
    const SIZE: [usize; 2] = [512, 384];
    // The wheels face -X. A small turn shows how deep the rim is.
    const ANGLE: f32 = -62.;
    let threads = std::thread::available_parallelism().map_or(1, usize::from).clamp(1, 8);
    let paints = ("b4b7bc".to_string(), "b4b7bc".to_string());
    let draw = |i: usize, from: &Path, to: &Path| -> Result<()> {
        let d = rageconv::gta5::read_ydr(from)?;
        let assets = d
            .embedded_textures
            .iter()
            .filter_map(|t| Some((t.name.as_ref()?.to_lowercase(), t.clone())))
            .collect();
        let mut mats: Vec<_> = d.shaders.iter().map(|s| wheel_finish(s, &assets, material(s, &assets, &paints, false, None, None))).collect();
        for (m, part) in mats.iter_mut().zip(paint(i, &d.shaders, &d.embedded_textures)?) {
            let Some((colour, gain)) = part else { continue };
            (m.paint, m.glass, m.tire) = (false, false, false);
            m.gloss = m.gloss.max(0.48);
            m.color = tint([255; 3], colour, 1.).map(f32::from);
            match (gain, &mut m.tex) {
                (Some(gain), Some((_, _, texels))) => {
                    for p in texels.chunks_exact_mut(4) {
                        let rgb = tint([p[0], p[1], p[2]], colour, gain);
                        p[..3].copy_from_slice(&rgb);
                    }
                }
                _ => m.tex = None,
            }
        }        let mut draws: Vec<_> = meshes(&d).map(|g| geometry(g, [0.; 3], false)).collect();
        draws.retain(|d| d.mat < mats.len() && !d.faces.is_empty());
        if draws.is_empty() {
            return Err("Nothing to draw".into());
        }
        draws.sort_by_key(|d| mats[d.mat].glass);
        let floor = studio::Floor::new(&draws, &mats);
        let [w, h] = SIZE;
        let img = studio::render_part(&draws, &mats, ANGLE, w, h, &floor);
        let tmp = to.with_extension("png.tmp");
        save_rgb(&tmp, &img, w as u32, h as u32)?;
        fs::rename(tmp, to)?;
        Ok(())
    };
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some((from, to)) = wheels.get(i) else { return };
                    if CANCEL.load(std::sync::atomic::Ordering::Relaxed) {
                        return;
                    }
                    match draw(i, from, to) {
                        Ok(()) => println!("workshop:Picture {}", to.display()),
                        Err(e) => println!("workshop:No picture for {}: {e}", from.display()),
                    }
                }
            });
        }
    });
    Ok(())
}
pub fn render_mods(folder: &Path) -> Result<()> {
    let model = folder
        .file_name()
        .and_then(|x| x.to_str())
        .ok_or("No model name")?;
    let entries = crate::package::mods::preview_entries(folder)?;
    if entries.is_empty() {
        return Ok(());
    }
    let out_dir = folder.join("preview").join("mods");
    fs::create_dir_all(&out_dir)?;
    let pending: Vec<_> = entries
        .into_iter()
        .filter(|e| !out_dir.join(format!("{}.png", e.thumb_name)).is_file())
        .collect();
    if pending.is_empty() {
        return Ok(());
    }

    let mut assets = HashMap::new();
    let mut paths = fs::read_dir(folder)?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    paths.sort_by_key(|p| {
        (
            p.file_stem().is_some_and(|s| s.eq_ignore_ascii_case(model)),
            p.clone(),
        )
    });
    for p in paths {
        if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ytd")) {
            for tex in rageconv::gta5::read_ytd(p)?.textures.into_iter().flatten() {
                if let Some(n) = &tex.name {
                    assets.insert(n.to_lowercase(), tex);
                }
            }
        }
    }
    rageconv::textures::embedded::insert_shared_assets(&mut assets);
    let choice = rageconv::paint_choice::PaintChoice::load(folder)?;
    let (paint, _) = style::resolve_paint(folder, model, choice, &Drawable::default(), &assets, None)?;
    let paints = paint.pair(folder, model, &[]);
    let base_extra: Option<(Drawable, Vec<Material>)> = if pending.iter().any(|e| e.extra_bone.is_some()) {
        let hi = folder.join(format!("{model}_hi.yft"));
        let src = if hi.is_file() { hi } else { folder.join(format!("{model}.yft")) };
        if src.is_file() {
            let mut d = rageconv::gta5::read_yft(&src)?.fragment.drawable;
            let mut embedded = HashMap::new();
            for t in &d.embedded_textures {
                if let Some(n) = &t.name {
                    embedded.insert(n.to_lowercase(), t.clone());
                }
            }
            let mats = d
                .shaders
                .iter()
                .map(|s| material_with(s, &assets, Some(&embedded), &paints, false, None, None))
                .collect();
            d.embedded_textures.clear();
            Some((d, mats))
        } else {
            None
        }
    } else {
        None
    };
    let default_threads = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .clamp(1, 4);
    let workers = std::env::var("RAGECONV_RENDER_THREADS")
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .filter(|&n| n >= 1)
        .unwrap_or(default_threads)
        .clamp(1, 16);

    for batch in pending.chunks(workers) {
        if CANCEL.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("Preview cancelled".into());
        }
        std::thread::scope(|scope| -> Result<()> {
            let jobs: Vec<_> = batch
                .iter()
                .map(|entry| {
                    let assets = &assets;
                    let paints = &paints;
                    let base_extra = &base_extra;
                    let out_dir = &out_dir;
                    scope.spawn(move || -> std::result::Result<(), String> {
                        if CANCEL.load(std::sync::atomic::Ordering::Relaxed) {
                            return Ok(());
                        }
                        if let Some(extra_name) = &entry.extra_bone {
                            let Some((base_d, base_mats)) = base_extra else {
                                return Ok(());
                            };
                            let mut draws = extra_draws(base_d, extra_name);
                            draws.retain(|d| d.mat < base_mats.len() && !d.faces.is_empty());
                            if draws.is_empty() || CANCEL.load(std::sync::atomic::Ordering::Relaxed) {
                                return Ok(());
                            }
                            draws.sort_by_key(|d| base_mats[d.mat].glass);
                            let floor = studio::Floor::new(&draws, base_mats);
                            let img = studio::render_part(&draws, base_mats, entry.angle, 640, 320, &floor);
                            if CANCEL.load(std::sync::atomic::Ordering::Relaxed) {
                                return Ok(());
                            }
                            let tmp_path = out_dir.join(format!("{}.tmp.png", entry.thumb_name));
                            let final_path = out_dir.join(format!("{}.png", entry.thumb_name));
                            save_rgb(&tmp_path, &img, 640, 320).map_err(|e| e.to_string())?;
                            fs::rename(tmp_path, final_path).map_err(|e| e.to_string())?;
                            return Ok(());
                        }
                        let kit = if entry.kit_livery {
                            rageconv::convert::mods::kit_artwork(&entry.model_paths[0])?
                        } else {
                            None
                        };
                        if let Some(tex) = kit.as_ref().or_else(|| {
                            assets.get(&entry.livery_texture.as_ref()?.to_ascii_lowercase())
                        }) {
                            let Some(m0) = tex.mips.first() else {
                                return Ok(());
                            };
                            let Ok(dec) = rageconv::textures::decode::decode_rgba(
                                m0,
                                tex.width as usize,
                                tex.height as usize,
                                tex.dxgi_format,
                            ) else {
                                return Ok(());
                            };
                            let (tw, th) = (tex.width.max(1) as usize, tex.height.max(1) as usize);
                            let (w, h) = (640usize, 320usize);
                            let mut img = vec![0u8; w * h * 3];
                            for px in img.chunks_exact_mut(3) {
                                px[0] = 28;
                                px[1] = 31;
                                px[2] = 36;
                            }
                            let scale = ((w - 32) as f32 / tw as f32).min((h - 32) as f32 / th as f32);
                            let dw = ((tw as f32 * scale).round() as usize).clamp(1, w);
                            let dh = ((th as f32 * scale).round() as usize).clamp(1, h);
                            let ox = (w - dw) / 2;
                            let oy = (h - dh) / 2;
                            for dy in 0..dh {
                                let sy = (dy * th / dh).min(th - 1);
                                for dx in 0..dw {
                                    let sx = (dx * tw / dw).min(tw - 1);
                                    let si = (sy * tw + sx) * 4;
                                    let a = dec.data[si + 3] as u16;
                                    // Composite over a light-silver paint swatch so transparent decals stand out.
                                    let bg = 210u16;
                                    let di = ((oy + dy) * w + (ox + dx)) * 3;
                                    img[di] = ((bg * (255 - a) + dec.data[si] as u16 * a) / 255) as u8;
                                    img[di + 1] = ((bg * (255 - a) + dec.data[si + 1] as u16 * a) / 255) as u8;
                                    img[di + 2] = ((bg * (255 - a) + dec.data[si + 2] as u16 * a) / 255) as u8;
                                }
                            }
                            let tmp_path = out_dir.join(format!("{}.tmp.png", entry.thumb_name));
                            let final_path = out_dir.join(format!("{}.png", entry.thumb_name));
                            save_rgb(&tmp_path, &img, w as u32, h as u32).map_err(|e| e.to_string())?;
                            fs::rename(tmp_path, final_path).map_err(|e| e.to_string())?;
                            return Ok(());
                        }
                        let mut part_assets = HashMap::new();
                        let mut mats = Vec::new();
                        let mut draws = Vec::new();
                        for path in &entry.model_paths {
                            if CANCEL.load(std::sync::atomic::Ordering::Relaxed) {
                                return Ok(());
                            }
                            let frag = rageconv::gta5::read_yft(path)
                                .map_err(|e| format!("{}: {e:?}", path.display()))?
                                .fragment;
                            for t in &frag.drawable.embedded_textures {
                                if let Some(n) = &t.name {
                                    part_assets.insert(n.to_lowercase(), t.clone());
                                }
                            }
                            let shader_offset = mats.len();
                            for s in &frag.drawable.shaders {
                                mats.push(material_with(s, assets, Some(&part_assets), paints, false, None, None));
                            }
                            for g in part_meshes(&frag.drawable) {
                                let mut draw = geometry(g, [0.; 3], false);
                                draw.mat += shader_offset;
                                draws.push(draw);
                            }
                        }
                        draws.retain(|d| d.mat < mats.len() && !d.faces.is_empty());
                        if draws.is_empty() || CANCEL.load(std::sync::atomic::Ordering::Relaxed) {
                            return Ok(());
                        }
                        draws.sort_by_key(|d| mats[d.mat].glass);
                        let floor = studio::Floor::new(&draws, &mats);
                        let img = studio::render_part(&draws, &mats, entry.angle, 640, 320, &floor);
                        if CANCEL.load(std::sync::atomic::Ordering::Relaxed) {
                            return Ok(());
                        }
                        let tmp_path = out_dir.join(format!("{}.tmp.png", entry.thumb_name));
                        let final_path = out_dir.join(format!("{}.png", entry.thumb_name));
                        save_rgb(&tmp_path, &img, 640, 320).map_err(|e| e.to_string())?;
                        fs::rename(tmp_path, final_path).map_err(|e| e.to_string())?;
                        Ok(())
                    })
                })
                .collect();
            for job in jobs {
                match job.join() {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => eprintln!("Mod thumbnail skipped: {e}"),
                    Err(_) => eprintln!("Mod thumbnail worker panicked"),
                }
            }
            Ok(())
        })?;
    }
    Ok(())
}
