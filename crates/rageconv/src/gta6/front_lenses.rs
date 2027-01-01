//! Glass in front of the headlights and the front signals, and in front of all lamps that `lamp_lenses` leaves out:
//! those in mirrors, doors and bumpers, and the ends of large covers.
//!
//! GTA V has one material for windows and lamp covers, and authors often leave the opacity in the vertex colour of a
//! cover at 0. GTA VI doesn't draw such glass. Its own cars have lamp glass there, always at full opacity and with a
//! clear picture. The picture of a window would tint the lamp.
use super::face_grid::FaceGrid;
use super::lamp_lenses::{clear_lens, dominant, lens_material, overlap, own_picture, rows3_f32, split_off, tris};
use super::lens_glass::{is_pane, is_plain, is_window, LensGlass};
use super::recovery;
use super::window_glass::WindowGlass;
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
/// The same for lamps away from the front, in any direction. Mirrors have 0.004, high brake lights up to 0.013.
const CLOSE_DEPTH: f32 = 0.02;
/// Corners of two pieces of one cover are this close (metres).
const JOINED: f32 = 0.0005;
/// Vertex colours of the covers on stock cars that don't light up with a lamp.
const COLOURS: [[u8; 4]; 3] = [[63, 255, 255, 255], [2, 0, 0, 0], [32, 128, 128, 0]];

type Piece = [[f32; 3]; 3];

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Look {
    /// A solid part of the lamp that only has the glass material.
    Solid,
    /// Lamp glass of this colour, for a solid picture of the unlit lamp right on the lamp. See `LensGlass`.
    SeeThrough([u8; 3]),
    /// Lamp glass with the picture of the car.
    Own,
    /// Lamp glass with the clear picture of the stock cars.
    Clear,
}

#[derive(Default)]
pub(super) struct FrontLenses<'a> {
    /// Space that each cover and the lamp behind it take up.
    covers: Vec<[[f32; 3]; 2]>,
    /// The same for the other lamps. `RearLenses` takes what it can of its covers first.
    others: Vec<[[f32; 3]; 2]>,
    textures: Option<&'a HashMap<String, Texture>>,
    glass: LensGlass<'a>,
    /// (source shader, look) -> lens shader
    variants: Vec<((i64, Look), i64)>,
}

impl<'a> FrontLenses<'a> {
    /// `rear` tells whether a piece of glass on a joint is a cover that already has its own rule.
    pub(super) fn new(
        d: &Drawable,
        bones: &[Bone],
        textures: Option<&'a HashMap<String, Texture>>,
        windows: &WindowGlass,
        namespace: Option<&'a str>,
        rear: impl Fn(&[Piece], usize) -> bool,
    ) -> Result<Self, String> {
        let mut result = Self::front(d, bones, textures)?;
        result.glass = LensGlass::new(textures, namespace);
        // Covers of any lamp, and the glass that may continue them.
        let (mut covers, mut loose) = (vec![], vec![]);
        for (bone, piece, normals) in glass_pieces(d, bones) {
            if is_pane(&bones[bone].name) || windows.is_window(&piece, &normals) || windows.faces_in(&piece, &normals) {
                continue;
            }
            if result.belongs_to_lamp(&piece) {
                covers.push(piece);
            } else if rear(&piece, bone) || windows.near_lamp(&piece, CLOSE_DEPTH) {
                result.others.push(bounds(piece.iter().flatten().copied()));
                covers.push(piece);
            } else {
                loose.push(piece);
            }
        }
        while let Some(cover) = covers.pop() {
            let space = bounds(cover.iter().flatten().copied());
            let (joined, rest): (Vec<_>, Vec<_>) = loose.into_iter().partition(|piece| continues(piece, &cover, space));
            result.others.extend(joined.iter().map(|piece| bounds(piece.iter().flatten().copied())));
            covers.extend(joined);
            loose = rest;
        }
        Ok(result)
    }

    fn front(d: &Drawable, bones: &[Bone], textures: Option<&'a HashMap<String, Texture>>) -> Result<Self, String> {
        let glass = rigid_faces(d, bones, GLASS);
        let mut result = Self { textures, ..Default::default() };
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
                let grid = FaceGrid::new(&piece);
                let behind: Vec<_> = lamps.iter()
                    .filter(|lamp| overlap(lamp, |p| grid.near(&piece, p, 0.), DEPTH) >= COVERED)
                    .flatten()
                    .collect();
                if !behind.is_empty() {
                    result.covers.push(bounds(piece.iter().chain(behind).flatten().map(|p| p.map(|x| x as f32))));
                }
            }
        }
        Ok(result)
    }

    fn belongs_to_lamp(&self, piece: &[Piece]) -> bool {
        inside_any(&self.covers, piece)
    }

    /// The look of glass that is no cover of a front lamp, if it covers another one. It looks like the covers of
    /// `RearLenses` next to it. Other solid pictures stay, `WindowGlass` has their rule.
    fn other_look(
        &mut self,
        windows: &WindowGlass,
        (piece, normals): (&[Piece], &[Piece]),
        picture: Option<&str>,
        places: &[([f32; 2], f32)],
    ) -> Option<Look> {
        let cover = inside_any(&self.others, piece)
            && !windows.is_window(piece, normals)
            && !windows.faces_in(piece, normals)
            && !picture.is_some_and(|p| self.glass.is_switched_off(p));
        match picture {
            _ if !cover => None,
            None => Some(Look::Clear),
            Some(picture) => match self.glass.solid_colour(picture, places) {
                Some(colour) => windows.hides_lamp(piece).then_some(Look::SeeThrough(colour)),
                None => Some(Look::Own),
            },
        }
    }

    /// `places` are the texture coordinates of the piece with the surface that has them.
    fn look(
        &mut self,
        windows: &WindowGlass,
        piece: &[Piece],
        picture: Option<&str>,
        places: &[([f32; 2], f32)],
    ) -> Look {
        let Some(picture) = picture else { return Look::Clear };
        if let Some(colour) = self.glass.solid_colour(picture, places) {
            return if windows.hides_lamp(piece) { Look::SeeThrough(colour) } else { Look::Solid };
        }
        let pane = self.textures.and_then(|t| t.get(&picture.to_lowercase())).is_some_and(is_plain);
        if pane { Look::Clear } else { Look::Own }
    }

    /// Splits the covers of front lamps off a glass geometry and gives them lamp glass.
    pub(super) fn bind(
        &mut self,
        g: Geometry,
        bones: &[Bone],
        windows: &WindowGlass,
        shaders: &mut Vec<Shader>,
        registry: &ShaderRegistry,
        report: &mut ConversionReport,
    ) -> Result<Vec<Geometry>, String> {
        let sh = &shaders[g.shader_index as usize];
        let v = &g.vertices;
        let window_material = sh.name.as_deref() == Some("standard_vehicle_glass")
            && sh.extras.get("v_shader").and_then(|v| v.as_str()) == Some(GLASS);
        let skinned = v.blend_indices.is_some() && v.blend_weights.is_some();
        let Some(palette) = g
            .bone_palette
            .as_ref()
            .filter(|_| window_material && skinned && !(self.covers.is_empty() && self.others.is_empty()))
        else {
            return Ok(vec![g]);
        };
        let picture = own_picture(sh)?;
        let (joints, weights) = dominant(v);
        let (pos, faces) = (rows3_f32(&v.positions), tris(&g.indices));
        let normals = normals(&g);
        let uv = v.uvs.first().and_then(Option::as_ref).filter(|u| u.shape.get(1) == Some(&2)).map(NdArray::to_f32);
        let mut looks = vec![None; faces.len()];
        for (slot, &bone) in palette.iter().enumerate() {
            let Some(joint) = bones.get(bone as usize).map(|b| b.name.as_str()).filter(|name| !is_pane(name)) else {
                continue;
            };
            let on_joint = |f: &[usize; 3]| f.iter().all(|&i| joints[i] == slot && weights[i] == 255);
            let group: Vec<usize> = (0..faces.len()).filter(|&i| on_joint(&faces[i])).collect();
            let shape: Vec<Piece> = group.iter().map(|&i| faces[i].map(|j| pos[j])).collect();
            for island in recovery::island_indices(&shape) {
                let piece: Vec<Piece> = island.iter().map(|&i| shape[i]).collect();
                let middle = |uv: &[f32], f: &[usize; 3]| [0, 1].map(|k| f.iter().map(|&i| uv[2 * i + k]).sum::<f32>() / 3.);
                let places: Vec<_> = uv.iter()
                    .flat_map(|uv| island.iter().map(|&i| (middle(uv, &faces[group[i]]), area(shape[i]))))
                    .collect();
                let look = if !is_window(joint) && self.belongs_to_lamp(&piece) {
                    Some(self.look(windows, &piece, picture.as_deref(), &places))
                } else {
                    let normals: Vec<Piece> = island.iter().map(|&i| faces[group[i]].map(|j| normals[j])).collect();
                    self.other_look(windows, (&piece, &normals), picture.as_deref(), &places)
                };
                island.iter().for_each(|&i| looks[group[i]] = look);
            }
        }
        let mut out = vec![];
        let mut rest = g;
        let mut kinds: Vec<Look> = looks.iter().flatten().copied().collect();
        kinds.sort_unstable();
        kinds.dedup();
        for look in kinds {
            let mask: Vec<bool> = looks.iter().map(|&l| l == Some(look)).collect();
            let mut left = vec![];
            let part = split_off(rest, &mask, &mut left);
            report.add("approximation", "materials", format!("{} triangles in front of lamps: {}", part.indices.size() / 3, match look {
                Look::Solid => "solid part of the lamp",
                Look::SeeThrough(_) => "see-through glass instead of a solid picture on the lamp",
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

    /// The see-through glass made for the covers.
    pub(super) fn into_textures(self) -> Vec<Texture> {
        self.glass.into_textures()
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
                let mut lens = lens_material(&shaders[key.0 as usize], registry, look != Look::Clear)?;
                if let Look::SeeThrough(colour) = look {
                    self.glass.apply(lens.material.as_deref_mut().ok_or("missing lens material")?, colour)?;
                }
                shaders.push(lens);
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

/// The connected pieces of glass with their joints and normals, from the highest level.
fn glass_pieces(d: &Drawable, bones: &[Bone]) -> Vec<(usize, Vec<Piece>, Vec<Piece>)> {
    let mut out = vec![];
    let models = d.lods.iter().flatten().next().map_or(&[][..], |lod| &lod.models);
    for g in models.iter().flat_map(|m| &m.geometries) {
        let shader = d.shaders.get(g.shader_index as usize).and_then(|s| s.name.as_deref());
        let v = &g.vertices;
        if shader != Some(GLASS) || v.blend_indices.is_none() || v.blend_weights.is_none() {
            continue;
        }
        let Some(palette) = &g.bone_palette else { continue };
        let (joints, _) = dominant(v);
        let (pos, normals, faces) = (rows3_f32(&v.positions), normals(g), tris(&g.indices));
        for (slot, &bone) in palette.iter().enumerate().filter(|(_, b)| bones.get(**b as usize).is_some()) {
            let group: Vec<_> = faces.iter().filter(|f| f.iter().all(|&i| joints[i] == slot)).collect();
            let shape: Vec<Piece> = group.iter().map(|f| f.map(|i| pos[i])).collect();
            for island in recovery::island_indices(&shape) {
                let piece = island.iter().map(|&i| shape[i]).collect();
                out.push((bone as usize, piece, island.iter().map(|&i| group[i].map(|j| normals[j])).collect()));
            }
        }
    }
    out
}

/// One normal per vertex. Glass without normals counts as facing up.
pub(super) fn normals(g: &Geometry) -> Vec<[f32; 3]> {
    let width = |n: &&NdArray| n.shape.get(1).is_some_and(|&w| w >= 3);
    match g.vertices.normals.as_ref().filter(width) {
        Some(n) => n.to_f32().chunks_exact(n.shape[1]).map(|n| [n[0], n[1], n[2]]).collect(),
        None => vec![[0., 0., 1.]; g.vertices.count()],
    }
}

/// Whether two corners of a piece of glass are corners of a cover with these bounds. One is a chance.
fn continues(piece: &[Piece], cover: &[Piece], [lo, hi]: [[f32; 3]; 2]) -> bool {
    let mut shared: Vec<[f32; 3]> = vec![];
    for p in piece.iter().flatten().filter(|p| (0..3).all(|k| (lo[k] - JOINED..=hi[k] + JOINED).contains(&p[k]))) {
        let same = |q: &[f32; 3]| (0..3).all(|k| (p[k] - q[k]).abs() <= JOINED);
        if !shared.iter().any(same) && cover.iter().flatten().any(same) {
            shared.push(*p);
        }
    }
    shared.len() > 1
}

fn inside_any(spaces: &[[[f32; 3]; 2]], piece: &[Piece]) -> bool {
    let inside =
        |[lo, hi]: &[[f32; 3]; 2], p: &[f32; 3]| (0..3).all(|k| (lo[k] - MARGIN..=hi[k] + MARGIN).contains(&p[k]));
    spaces.iter().any(|space| piece.iter().flatten().all(|p| inside(space, p)))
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

    #[test]
    fn grid_matches_full_scan_at_edges_and_across_cells() {
        let triangle = |x: f64, y: f64, z: f64| [[x, y, z], [x + 1., y, z], [x, y, z + 1.]];
        let mut glass: Vec<_> = (0..63).map(|i| {
            let y = if i % 3 == 0 { 0.5 } else { -0.25 };
            triangle((i % 8) as f64, y, (i / 8) as f64)
        }).collect();
        // A single triangle spans the whole grid. Its depth is exactly at the limit.
        glass.push([[0., 0.4, 0.], [8., 0.4, 0.], [8., 0.4, 8.]]);
        let grid = FaceGrid::new(&glass);
        assert!(grid.near(&glass, [4., 0., 4.], 0.).count() < glass.len());
        assert!(grid.near(&glass, [4., 0., 9.], 0.).next().is_none());
        for x in -1..=9 {
            for z in -1..=9 {
                // Place the centre sample on integral coordinates, including the outer edges.
                let lamp = [triangle(x as f64 - 1. / 3., 0., z as f64 - 1. / 3.)];
                let full = overlap(&lamp, |_| glass.iter(), DEPTH);
                assert_eq!(overlap(&lamp, |p| grid.near(&glass, p, 0.), DEPTH), full, "at {x}, {z}");
            }
        }
    }

    #[test]
    fn glass_seen_edge_on_has_no_coverage() {
        let lamp = [[[0., 0., 0.], [1., 0., 0.], [0., 0., 1.]]];
        let edge = [[0., 0., 0.], [0., 0.1, 0.], [0., 0., 1.]];
        for glass in [&[][..], &[edge, edge][..]] {
            let grid = FaceGrid::new(glass);
            assert_eq!(overlap(&lamp, |p| grid.near(glass, p, 0.), DEPTH), 0.);
        }
    }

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
        Texture { width: 2, height: 1, dxgi_format: 28, mips: vec![pixels.concat()].into(), ..Default::default() }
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

    fn convert(panes: &[Pane], name: Option<&str>, pixels: [[u8; 4]; 2]) -> Result<(Vec<Geometry>, Vec<Shader>), String> {
        convert_with(&[LAMP], panes, name, pixels)
    }

    /// A car with these lamps, a windscreen and this glass, and what becomes of the glass.
    fn convert_with(
        lamps: &[Pane],
        panes: &[Pane],
        name: Option<&str>,
        pixels: [[u8; 4]; 2],
    ) -> Result<(Vec<Geometry>, Vec<Shader>), String> {
        let registry = ShaderRegistry::load()?;
        let screen = (1, [-0.7, 0.7, 0.7, 1.2], 1., 0);
        let named = |n: &str| Shader { name: Some(n.into()), ..Default::default() };
        let all: Vec<Pane> = panes.iter().copied().chain([screen]).collect();
        let geometries = vec![geometry(0, lamps), geometry(1, &all)];
        let car = Drawable {
            shaders: vec![named("vehicle_lightsemissive"), named(GLASS)],
            skeleton: Some(Skeleton { bones: bones(), ..Default::default() }),
            lods: vec![Some(Lod { models: vec![Model { geometries, ..Default::default() }], ..Default::default() })],
            ..Default::default()
        };
        let textures = HashMap::from([("own".to_string(), picture(pixels))]);
        let windows = WindowGlass::new(&car, &bones())?;
        let mut lenses = FrontLenses::new(&car, &bones(), Some(&textures), &windows, Some("car"), |_, _| false)?;
        let mut shaders = vec![named("lamp"), glass(&registry, name)?];
        let parts =
            lenses.bind(geometry(1, &all), &bones(), &windows, &mut shaders, &registry, &mut Default::default())?;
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

    /// A lamp away from the front, like the ones in mirrors, and glass close to it.
    const SIGNAL: Pane = (2, [-1., -0.9, 0.5, 0.55], 0.5, 255);
    const CLOSE: Pane = (4, [-1., -0.9, 0.5, 0.55], 0.51, 0);

    #[test]
    fn glass_close_to_other_lamps_becomes_lamp_glass() -> Result<(), String> {
        let window = [[0, 0, 0, 156]; 2];
        // The second piece only touches the first one, on another joint.
        let tip = (0, [-1.4, -1., 0.5, 0.55], 0.51, 0);
        let (parts, shaders) = convert_with(&[SIGNAL], &[CLOSE, tip], Some("own"), window)?;
        assert_eq!(
            parts.iter().map(|p| name(p, &shaders)).collect::<Vec<_>>(),
            ["standard_vehicle_alpha", "standard_vehicle_glass"]
        );
        assert_eq!(parts[0].indices.size() / 3, 4);
        assert_eq!(own_picture(&shaders[parts[0].shader_index as usize])?.as_deref(), Some("own"));
        assert_eq!(parts[0].vertices.colors[0].as_ref().unwrap().data[..4], COLOURS[0]);
        // Glass on its own there stays, and so does glass a few centimetres away.
        let far = (4, [-1., -0.9, 0.5, 0.55], 0.55, 0);
        for pane in [tip, far] {
            assert_eq!(convert_with(&[SIGNAL], &[pane], Some("own"), window)?.0.len(), 1);
        }
        Ok(())
    }

    #[test]
    fn a_solid_picture_on_a_lamp_becomes_see_through() -> Result<(), String> {
        let solid = [[140, 20, 10, 255]; 2];
        let on = |pane: Pane, y: f32| (4, pane.1, y, 0);
        for (lamp, y) in [(LAMP, 2.002), (SIGNAL, 0.502)] {
            let (parts, shaders) = convert_with(&[lamp], &[COVER, on(lamp, y)], Some("own"), solid)?;
            let lens = parts.iter().find(|p| name(p, &shaders) == "standard_vehicle_alpha").ok_or("no lens")?;
            assert_eq!(lens.indices.size() / 3, 2);
            assert_eq!(own_picture(&shaders[lens.shader_index as usize])?.as_deref(), Some("rvc_lens_8c140a"));
        }
        // A frame on a small part of the lamp is part of its look.
        let frame = (4, [-0.8, -0.6, 0.5, 0.52], 2.002, 0);
        let (parts, shaders) = convert(&[frame], Some("own"), solid)?;
        assert!(parts.iter().all(|p| name(p, &shaders) == "standard_vehicle_glass"));
        Ok(())
    }

    #[test]
    fn parts_that_are_switched_off_or_solid_stay_window_glass() -> Result<(), String> {
        for pixels in [[[255, 255, 255, 3]; 2], [[140, 0, 0, 255]; 2]] {
            let (parts, shaders) = convert_with(&[SIGNAL], &[CLOSE], Some("own"), pixels)?;
            assert_eq!(parts.iter().map(|p| name(p, &shaders)).collect::<Vec<_>>(), ["standard_vehicle_glass"]);
        }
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
