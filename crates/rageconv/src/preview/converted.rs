//! Wheels read back from a converted package, for a preview of what was exported.
//! Sizes follow the documented game rule: x by twice the axle's width, y and z by the rim radius over half the box.
use super::*;
use crate::package::whole_wheel;
use rageconv::{
    geometry::{meshlets, vertexblock},
    value::NdArray,
};
use serde_json::Value;

struct Image {
    cpu: Vec<u8>,
    gpu: Vec<u8>,
}
impl Image {
    fn open(path: &Path) -> Result<Self> {
        let data = fs::read(path)?;
        if data.len() < 16 || &data[..4] != b"RSC8" {
            return Err("Not a converted wheel".into());
        }
        let word = |o: usize| u32::from_le_bytes(data[o..o + 4].try_into().unwrap()) as usize & !15;
        let (c, g) = (word(8), word(12));
        if 16 + c + g != data.len() {
            return Err("Damaged converted wheel".into());
        }
        Ok(Self {
            cpu: data[16..16 + c].to_vec(),
            gpu: data[16 + c..].to_vec(),
        })
    }
    fn at(&self, p: u64, n: usize) -> Result<&[u8]> {
        let block = match p >> 28 {
            5 => &self.cpu,
            6 => &self.gpu,
            _ => return Err("Bad pointer in converted wheel".into()),
        };
        let o = (p & 0xfff_ffff) as usize;
        Ok(block.get(o..o + n).ok_or("Bad pointer in converted wheel")?)
    }
    fn u16(&self, p: u64) -> Result<u16> {
        Ok(u16::from_le_bytes(self.at(p, 2)?.try_into()?))
    }
    fn u32(&self, p: u64) -> Result<u32> {
        Ok(u32::from_le_bytes(self.at(p, 4)?.try_into()?))
    }
    fn u64(&self, p: u64) -> Result<u64> {
        Ok(u64::from_le_bytes(self.at(p, 8)?.try_into()?))
    }
    /// The highest detail level and half the height of the part's box.
    fn geometries(&self) -> Result<(Vec<Geometry>, f64)> {
        let root = 0x5000_0000;
        let z = |o| Ok::<_, Box<dyn std::error::Error>>(f32::from_bits(self.u32(root + o)?) as f64);
        let half = (z(0x48)? - z(0x38)?) / 2.;
        let lod = self.u64(root + 0x50)?;
        let (models, count) = (self.u64(lod)?, self.u16(lod + 8)?);
        let mut out = vec![];
        for i in 0..u64::from(count) {
            let model = self.u64(models + 8 * i)?;
            let (list, n, ids) = (self.u64(model + 8)?, self.u16(model + 0x10)?, self.u64(model + 0x20)?);
            for j in 0..u64::from(n) {
                let g = self.u64(list + 8 * j)?;
                let vb = self.u64(g + 8)?;
                let data = self.at(self.u64(vb + 0x18)?, self.u32(vb + 8)? as usize * 4)?;
                let declaration = self.u64(vb + 0x40).ok().and_then(|p| self.at(p, 0x140).ok());
                let ib = self.u64(self.u64(g + 0x40)?)?;
                let block = meshlets::parse(self.at(self.u64(ib + 0x18)?, self.u32(ib + 8)? as usize * 4)?)?;
                let faces: Vec<f64> = meshlets::triangles(&block)?.into_iter().flatten().map(f64::from).collect();
                out.push(Geometry {
                    vertices: vertexblock::to_vertexdata(&vertexblock::parse(data, declaration)?)?,
                    indices: NdArray::from_f64(vec![faces.len()], &faces),
                    shader_index: i64::from(self.u16(ids + 2 * j)?),
                    ..Default::default()
                });
            }
        }
        Ok((out, half))
    }
}

/// Adds the exported wheels at each wheel bone. `mats` gains their finishes.
pub(super) fn wheels(
    package: &Path,
    f: &Fragment,
    assets: &HashMap<String, Texture>,
    bones: &[(String, Point)],
    mats: &mut Vec<Material>,
) -> Result<Option<Vec<Draw>>> {
    let manifest: Value = match fs::read(package.join("rvr-wheels.txt")) {
        Ok(b) => serde_json::from_slice(&b)?,
        Err(_) => return Ok(None),
    };
    let whole = &manifest["whole_wheel"];
    if whole.is_null() {
        return Ok(None);
    }
    let name = package_name(&manifest)?;
    let mut textures = assets.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    crate::package::assemblies::add_solids(&name, &mut textures);
    let shared = whole["shared"] == true;
    let mut out = vec![];
    for (axle, key, suffix) in [("f", "front", ""), ("r", "rear", "_rear")] {
        let (key, suffix) = if shared { ("front", "") } else { (key, suffix) };
        let size = |k: &str| whole[key]["registered"][k].as_f64().ok_or("Missing wheel size");
        let (width, rim) = (size("width")?, size("rim")?);
        let (mut geometries, half) =
            Image::open(&package.join(format!("addon/rim_{name}{suffix}_hi.zdr")))?.geometries()?;
        let first = mats.len();
        for id in whole[key]["shaders"].as_array().ok_or("Missing wheel materials")? {
            let shader = id[0].as_i64().ok_or("Bad wheel material")?;
            let finish = whole_wheel::preview_finish(&name, f, &textures, shader, id[1] == true)?;
            mats.push(Material {
                color: [255.; 3],
                tex: Some((finish.width, finish.height, finish.rgba())),
                glass: false,
                inner: false,
                paint: false,
                uses_livery_uv: false,
                body_atlas: false,
                pearl: None,
                gloss: if finish.metallic { 1. - finish.roughness } else { (0.6 - finish.roughness).max(0.) },
                tire: finish.rubber,
                lit: false,
            });
        }
        for g in &mut geometries {
            let p: Vec<f64> = g.vertices.positions.as_f64_vec().iter().enumerate()
                .map(|(i, x)| x * if i % 3 == 0 { 2. * width } else { rim / half }).collect();
            g.vertices.positions = NdArray::from_f64(vec![p.len() / 3, 3], &p);
            g.shader_index += first as i64;
            if g.shader_index as usize >= mats.len() {
                return Err("Converted wheel material is missing".into());
            }
        }
        for (bone, at) in bones.iter().filter(|(b, _)| b.get(7..8) == Some(axle)) {
            for g in &geometries {
                out.push(geometry(g, *at, bone.as_bytes().get(6) == Some(&b'r')));
            }
        }
    }
    Ok(Some(out))
}
fn package_name(manifest: &Value) -> Result<String> {
    let stems = manifest["resources"].as_object().ok_or("Missing wheel parts")?;
    let stem = stems.keys().filter_map(|k| k.strip_prefix("rim_")).min_by_key(|k| k.len());
    Ok(stem.ok_or("Missing rim")?.to_owned())
}
