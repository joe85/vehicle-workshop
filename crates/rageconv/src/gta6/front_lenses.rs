//! Glass in front of the headlights and the front signals.
//!
//! GTA V has one material for windows and lamp covers, and authors often leave the opacity in the vertex colour of a
//! cover at 0. GTA VI doesn't draw such glass. Its own cars have lamp glass there, always at full opacity and with a
//! clear picture. The picture of a window would tint the lamp.
use super::lamp_lenses::{clear_lens, dominant, lens_material, overlap, own_picture, rows3_f32, split_off, tris};
use super::lens_glass::{is_plain, is_window, LensGlass};
use super::recovery;
use crate::convert::signals::area;
use crate::ir::{Bone, ConversionReport, Drawable, Geometry, Shader, Texture};
use crate::materials::registry::ShaderRegistry;
use crate::skeleton::derive::{emitter_faces, rigid_faces, worlds_any, Face};
use crate::value::NdArray;
use std::collections::HashMap;

const GLASS: &str = "vehicle_vehglass";
/// Share of a lamp that its cover hides at least, seen from the front.
const COVERED: f64 = 0.5;
/// How far a lamp may lie behind its cover (metres). Covers are long where they wrap around the corner of the car.
const DEPTH: f32 = 0.4;
/// Slack around a cover for the small parts behind it, and for the coarser shapes of the lower levels.
const MARGIN: f32 = 0.025;
/// Vertex colours of the covers on stock cars that don't light up with a lamp.
const COLOURS: [[u8; 4]; 3] = [[63, 255, 255, 255], [2, 0, 0, 0], [32, 128, 128, 0]];

type Piece = [[f32; 3]; 3];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    /// A solid part of the lamp that only has the glass material.
    Solid,
    /// Lamp glass with the picture of the car.
    Own,
    /// Lamp glass with the clear picture of the stock cars.
    Clear,
}

#[derive(Default)]
pub(super) struct FrontLenses<'a> {
    /// Space that each cover and the lamp behind it take up.
    covers: Vec<[[f32; 3]; 2]>,
    textures: Option<&'a HashMap<String, Texture>>,
    glass: LensGlass<'a>,
    /// (source shader, look) -> lens shader
    variants: Vec<((i64, Look), i64)>,
}

impl<'a> FrontLenses<'a> {
    pub(super) fn new(
        d: &Drawable,
        bones: &[Bone],
        textures: Option<&'a HashMap<String, Texture>>,
    ) -> Result<Self, String> {
        let glass = rigid_faces(d, bones, GLASS);
        let mut result = Self { textures, glass: LensGlass::new(textures, None), ..Default::default() };
        let Some(start) = front_start(bones, &glass)? else { return Ok(result) };
        let ahead = |f: &Face| f.iter().all(|p| p[1] > start);
        let mut lamps: Vec<Vec<Face>> = vec![];
        for (_, faces) in emitter_faces(d, bones) {
            // One joint can carry the lamps of both sides.
            let (left, right) = faces.into_iter().filter(ahead).partition(|f| f.iter().map(|p| p[0]).sum::<f64>() < 0.);
            lamps.extend([left, right].into_iter().filter(|side: &Vec<Face>| !side.is_empty()));
        }
        for (_, faces) in glass.iter().filter(|(bone, _)| !is_window(bone)) {
            let faces: Vec<Piece> = faces.iter().map(|f| f.map(|p| p.map(|x| x as f32))).collect();
            for piece in recovery::islands(&faces) {
                let piece: Vec<Face> = piece.iter().map(|f| f.map(|p| p.map(f64::from))).collect();
                if !piece.iter().all(ahead) {
                    continue;
                }
                let behind: Vec<_> = lamps.iter().filter(|l| overlap(l, piece.iter(), DEPTH) >= COVERED).flatten().collect();
                if !behind.is_empty() {
                    result.covers.push(bounds(piece.iter().chain(behind).flatten().map(|p| p.map(|x| x as f32))));
                }
            }
        }
        Ok(result)
    }

    fn belongs_to_lamp(&self, piece: &[Piece]) -> bool {
        let inside = |[lo, hi]: &[[f32; 3]; 2], p: &[f32; 3]| {
            (0..3).all(|k| (lo[k] - MARGIN..=hi[k] + MARGIN).contains(&p[k]))
        };
        self.covers.iter().any(|cover| piece.iter().flatten().all(|p| inside(cover, p)))
    }

    /// `places` are the texture coordinates of the piece with the surface that has them.
    fn look(&mut self, picture: Option<&str>, places: &[([f32; 2], f32)]) -> Look {
        let Some(picture) = picture else { return Look::Clear };
        if self.glass.solid_colour(picture, places).is_some() {
            return Look::Solid;
        }
        let pane = self.textures.and_then(|t| t.get(&picture.to_lowercase())).is_some_and(is_plain);
        if pane { Look::Clear } else { Look::Own }
    }

    /// Splits the covers of front lamps off a glass geometry and gives them lamp glass.
    pub(super) fn bind(
        &mut self,
        g: Geometry,
        bones: &[Bone],
        shaders: &mut Vec<Shader>,
        registry: &ShaderRegistry,
        report: &mut ConversionReport,
    ) -> Result<Vec<Geometry>, String> {
        let sh = &shaders[g.shader_index as usize];
        let v = &g.vertices;
        let window_material = sh.name.as_deref() == Some("standard_vehicle_glass")
            && sh.extras.get("v_shader").and_then(|v| v.as_str()) == Some(GLASS);
        let skinned = v.blend_indices.is_some() && v.blend_weights.is_some();
        let Some(palette) = g.bone_palette.as_ref().filter(|_| window_material && skinned && !self.covers.is_empty()) else {
            return Ok(vec![g]);
        };
        let picture = own_picture(sh)?;
        let (joints, weights) = dominant(v);
        let (pos, faces) = (rows3_f32(&v.positions), tris(&g.indices));
        let uv = v.uvs.first().and_then(Option::as_ref).filter(|u| u.shape.get(1) == Some(&2)).map(NdArray::to_f32);
        let mut looks = vec![None; faces.len()];
        for (slot, &bone) in palette.iter().enumerate() {
            if bones.get(bone as usize).is_none_or(|b| is_window(&b.name)) {
                continue;
            }
            let on_joint = |f: &[usize; 3]| f.iter().all(|&i| joints[i] == slot && weights[i] == 255);
            let group: Vec<usize> = (0..faces.len()).filter(|&i| on_joint(&faces[i])).collect();
            let shape: Vec<Piece> = group.iter().map(|&i| faces[i].map(|j| pos[j])).collect();
            for island in recovery::island_indices(&shape) {
                let piece: Vec<Piece> = island.iter().map(|&i| shape[i]).collect();
                if !self.belongs_to_lamp(&piece) {
                    continue;
                }
                let middle = |uv: &[f32], f: &[usize; 3]| [0, 1].map(|k| f.iter().map(|&i| uv[2 * i + k]).sum::<f32>() / 3.);
                let places: Vec<_> = uv.iter()
                    .flat_map(|uv| island.iter().map(|&i| (middle(uv, &faces[group[i]]), area(shape[i]))))
                    .collect();
                let look = self.look(picture.as_deref(), &places);
                island.iter().for_each(|&i| looks[group[i]] = Some(look));
            }
        }
        let mut out = vec![];
        let mut rest = g;
        for look in [Look::Solid, Look::Own, Look::Clear] {
            let mask: Vec<bool> = looks.iter().map(|&l| l == Some(look)).collect();
            if !mask.contains(&true) {
                continue;
            }
            let mut left = vec![];
            let part = split_off(rest, &mask, &mut left);
            report.add("approximation", "materials", format!("{} triangles in front of front lamps: {}", part.indices.size() / 3, match look {
                Look::Solid => "solid part of the lamp",
                Look::Own => "lamp glass with its own picture",
                Look::Clear => "clear lamp glass",
            }));
            out.push(self.dress(part, look, shaders, registry)?);
            let Some(others) = left.pop() else { return Ok(out) };
            looks.retain(|&l| l != Some(look));
            rest = others;
        }
        out.push(rest);
        Ok(out)
    }

    fn dress(
        &mut self,
        mut g: Geometry,
        look: Look,
        shaders: &mut Vec<Shader>,
        registry: &ShaderRegistry,
    ) -> Result<Geometry, String> {
        if look == Look::Solid {
            show(&mut g);
            return Ok(g);
        }
        let key = (g.shader_index, look);
        g.shader_index = match self.variants.iter().find(|(k, _)| *k == key) {
            Some(&(_, lens)) => lens,
            None => {
                shaders.push(lens_material(&shaders[key.0 as usize], registry, look == Look::Own)?);
                let lens = shaders.len() as i64 - 1;
                self.variants.push((key, lens));
                lens
            }
        };
        if look == Look::Clear {
            clear_lens(&mut g);
        }
        let n = g.vertices.count();
        g.vertices.colors = COLOURS.iter().map(|c| Some(NdArray::from_u8(vec![n, 4], &c.repeat(n)))).collect();
        Ok(g)
    }
}

/// Where the front of the car starts: ahead of the front wheels and of the windscreen. Vintage cars have their lamps
/// next to the wheels, buses have the wheels behind the driver.
fn front_start(bones: &[Bone], glass: &[(String, Vec<Face>)]) -> Result<Option<f64>, String> {
    let axle = match bones.iter().position(|b| b.name.eq_ignore_ascii_case("wheel_lf")) {
        Some(wheel) => Some(worlds_any(bones)?[wheel][1][3]),
        None => None,
    };
    let screen = glass.iter().filter(|(bone, _)| bone == "windscreen").flat_map(|(_, f)| f.iter().flatten()).map(|p| p[1]);
    Ok(screen.reduce(f64::max).into_iter().chain(axle).reduce(f64::min))
}

fn bounds(points: impl Iterator<Item = [f32; 3]>) -> [[f32; 3]; 2] {
    points.fold([[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]], |[lo, hi], p| {
        [[0, 1, 2].map(|k| lo[k].min(p[k])), [0, 1, 2].map(|k| hi[k].max(p[k]))]
    })
}

/// Gives vertices without opacity full opacity. Values in between are the author's choice.
fn show(g: &mut Geometry) {
    let Some(Some(colours)) = g.vertices.colors.first_mut() else { return };
    if colours.dtype == crate::value::DType::U8 && colours.shape.get(1) == Some(&4) {
        colours.data.chunks_exact_mut(4).filter(|c| c[3] == 0).for_each(|c| c[3] = 255);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Lod, Model, Skeleton, VertexData};
    use crate::value::Dict;

    const BONES: [&str; 5] = ["chassis", "windscreen", "headlight_l", "window_lf", "misc_a"];

    /// Rectangles that face the front of the car: bone, left, right, bottom, top, distance to the front, opacity.
    type Pane = (u8, [f32; 4], f32, u8);

    fn geometry(shader_index: i64, panes: &[Pane]) -> Geometry {
        let corners = |&(_, [x0, x1, z0, z1], y, _): &Pane| [[x0, y, z0], [x1, y, z0], [x1, y, z1], [x0, y, z1]];
        let n = 4 * panes.len();
        let each = |f: fn(&Pane) -> Vec<u8>| panes.iter().flat_map(|p| f(p).repeat(4)).collect::<Vec<u8>>();
        let positions: Vec<f32> = panes.iter().flat_map(corners).flatten().collect();
        let faces: Vec<u32> = (0..panes.len() as u32).flat_map(|i| [0, 1, 2, 0, 2, 3].map(|k| 4 * i + k)).collect();
        Geometry {
            shader_index,
            bone_palette: Some((0..BONES.len() as i64).collect()),
            indices: NdArray::from_u32(vec![2 * panes.len(), 3], &faces),
            vertices: VertexData {
                positions: NdArray::from_f32(vec![n, 3], &positions),
                uvs: vec![Some(NdArray::from_f32(vec![n, 2], &[0.5, 0.5].repeat(n)))],
                blend_indices: Some(NdArray::from_u8(vec![n, 1], &each(|p| vec![p.0]))),
                blend_weights: Some(NdArray::from_u8(vec![n, 1], &vec![255; n])),
                colors: vec![Some(NdArray::from_u8(vec![n, 4], &each(|p| vec![1, 2, 3, p.3])))],
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn bones() -> Vec<Bone> {
        BONES.iter().map(|b| Bone { name: b.to_string(), parent: -1, ..Default::default() }).collect()
    }

    fn picture(pixels: [[u8; 4]; 2]) -> Texture {
        Texture { width: 2, height: 1, dxgi_format: 28, mips: vec![pixels.concat()], ..Default::default() }
    }

    fn glass(registry: &ShaderRegistry, picture: Option<&str>) -> Result<Shader, String> {
        let mut mat = registry.instantiate("standard_vehicle_glass", Some(1))?;
        if let Some(name) = picture {
            let mut texture = Dict::new();
            texture.set("source_texture", name);
            let slot = mat.schema.param("DiffuseTex")?.slot.unwrap() as usize;
            mat.textures[slot] = Some(texture);
        }
        let mut extras = Dict::new();
        extras.set("v_shader", GLASS);
        Ok(Shader { name: mat.schema.name.clone(), material: Some(Box::new(mat)), draw_bucket: 1, extras, ..Default::default() })
    }

    const LAMP: Pane = (2, [-0.8, -0.6, 0.5, 0.6], 2., 255);
    const COVER: Pane = (4, [-0.9, -0.5, 0.4, 0.7], 2.2, 0);

    /// A car with a lamp, a windscreen and this glass, and what becomes of the glass.
    fn convert(panes: &[Pane], name: Option<&str>, pixels: [[u8; 4]; 2]) -> Result<(Vec<Geometry>, Vec<Shader>), String> {
        let registry = ShaderRegistry::load()?;
        let screen = (1, [-0.7, 0.7, 0.7, 1.2], 1., 0);
        let named = |n: &str| Shader { name: Some(n.into()), ..Default::default() };
        let all: Vec<Pane> = panes.iter().copied().chain([screen]).collect();
        let geometries = vec![geometry(0, &[LAMP]), geometry(1, &all)];
        let car = Drawable {
            shaders: vec![named("vehicle_lightsemissive"), named(GLASS)],
            skeleton: Some(Skeleton { bones: bones(), ..Default::default() }),
            lods: vec![Some(Lod { models: vec![Model { geometries, ..Default::default() }], ..Default::default() })],
            ..Default::default()
        };
        let textures = HashMap::from([("own".to_string(), picture(pixels))]);
        let mut lenses = FrontLenses::new(&car, &bones(), Some(&textures))?;
        let mut shaders = vec![named("lamp"), glass(&registry, name)?];
        let parts = lenses.bind(geometry(1, &all), &bones(), &mut shaders, &registry, &mut Default::default())?;
        Ok((parts, shaders))
    }

    fn name<'s>(part: &Geometry, shaders: &'s [Shader]) -> &'s str {
        shaders[part.shader_index as usize].name.as_deref().unwrap_or("")
    }

    #[test]
    fn covers_without_a_picture_of_their_own_become_clear_and_visible() -> Result<(), String> {
        let window = [[0, 0, 0, 156]; 2];
        for (own, pixels) in [(None, window), (Some("own"), window), (Some("own"), [[181, 182, 181, 127]; 2])] {
            let (parts, shaders) = convert(&[COVER], own, pixels)?;
            assert_eq!(parts.iter().map(|p| name(p, &shaders)).collect::<Vec<_>>(), ["standard_vehicle_alpha", "standard_vehicle_glass"]);
            assert!(own_picture(&shaders[parts[0].shader_index as usize])?.is_none());
            let colours: Vec<_> = parts[0].vertices.colors.iter().flatten().map(|c| c.data[..4].to_vec()).collect();
            assert_eq!(colours, COLOURS);
            // The windscreen stays as it is. It has its own rule.
            assert_eq!(parts[1].vertices.colors[0].as_ref().unwrap().data, [1, 2, 3, 0].repeat(4));
        }
        Ok(())
    }

    #[test]
    fn covers_keep_a_picture_that_shows_something() -> Result<(), String> {
        let (parts, shaders) = convert(&[COVER], Some("own"), [[90, 90, 90, 40], [200, 80, 0, 90]])?;
        assert_eq!(own_picture(&shaders[parts[0].shader_index as usize])?.as_deref(), Some("own"));
        assert!(parts[0].vertices.uvs[0].as_ref().unwrap().to_f32().iter().all(|&x| x == 0.5));
        Ok(())
    }

    #[test]
    fn solid_parts_of_the_lamp_only_become_visible() -> Result<(), String> {
        let frame = (4, [-0.85, -0.55, 0.42, 0.48], 2.1, 0);
        let tinted = (4, [-0.85, -0.55, 0.62, 0.68], 2.1, 128);
        let (parts, shaders) = convert(&[COVER, frame, tinted], Some("own"), [[50, 50, 50, 255]; 2])?;
        assert_eq!(name(&parts[0], &shaders), "standard_vehicle_glass");
        let alpha: Vec<u8> = parts[0].vertices.colors[0].as_ref().unwrap().data.chunks(4).map(|c| c[3]).collect();
        assert_eq!(alpha, [[255; 4], [255; 4], [128; 4]].concat());
        Ok(())
    }

    #[test]
    fn windows_and_glass_away_from_lamps_stay() -> Result<(), String> {
        let badge = (4, [-0.1, 0.1, 0.4, 0.6], 2.2, 0);
        let window = (3, [-0.9, -0.5, 0.4, 0.7], 2.2, 0);
        let dial = (4, [-0.9, -0.5, 0.4, 0.7], 0.8, 0);
        for pane in [badge, window, dial] {
            let (parts, shaders) = convert(&[pane], None, [[0; 4]; 2])?;
            assert_eq!(parts.len(), 1);
            assert_eq!(name(&parts[0], &shaders), "standard_vehicle_glass");
            assert_eq!(parts[0].vertices.colors[0].as_ref().unwrap().data, [1, 2, 3, 0].repeat(8));
        }
        Ok(())
    }
}
