//! Split reusable GTA V wheel meshes and transfer a native wheel rig.
use super::*;
use rageconv::{
    geometry::vertexblock as vb,
    gta6::synth::Gta6Synthesizer,
    ir::*,
    materials::shadergroup as sg,
    value::{Dict, NdArray, Value as V},
};
/// Index of the tyre in `Split::parts` and in the rim/tyre template pairs.
const TYRE: usize = 1;
/// Per-part `rvr-wheels.txt` key: link the native template's drawable instead of the generated one.
pub(super) const REFERENCE_DRAWABLE: &str = "use_reference_drawable";
struct Split {
    parts: [Vec<Geometry>; 2],
    radius: f32,
    outer: f32,
}
fn radial(g: &Geometry) -> Vec<f32> {
    g.vertices
        .positions
        .as_f64_vec()
        .chunks_exact(3)
        .map(|p| ((p[1] as f32).powi(2) + (p[2] as f32).powi(2)).sqrt())
        .collect()
}
fn split(l: &Lod) -> Result<Split> {
    let parts: Vec<_> = l
        .models
        .iter()
        .flat_map(|m| &m.geometries)
        .map(|g| {
            let r = radial(g);
            let max = r.iter().copied().fold(0., f32::max);
            (g, r, max)
        })
        .collect();
    let outer = parts.iter().map(|p| p.2).fold(0., f32::max);
    let radius = parts
        .iter()
        .map(|p| p.2)
        .filter(|&r| r <= 0.93 * outer)
        .fold(0., f32::max);
    if !(radius > 0.4 * outer && radius < 0.92 * outer) {
        return Err("No separate rim".into());
    }
    let mut out = Split {
        parts: Default::default(),
        radius,
        outer,
    };
    let mut hubs = [Vec::new(), Vec::new()];
    for (g, r, max) in parts {
        let tyre = max > 0.93 * outer;
        if tyre && r.iter().any(|&x| x < 0.4 * outer) {
            let cut = radius + 0.003 * outer;
            let mut mask = vec![];
            for tri in g.indices.as_f64_vec().chunks_exact(3) {
                let mut hits = 0;
                for &v in tri {
                    hits += (*r.get(v as usize).ok_or("Bad wheel triangle")? < cut) as usize
                }
                if hits != 0 && hits != 3 {
                    return Err("Fused wheel".into());
                }
                mask.push(hits == 3)
            }
            if !mask.contains(&true) || !mask.contains(&false) {
                return Err("Fused wheel".into());
            }
            for items in &mut hubs {
                items.push(rageconv::gta6::lamp_lenses::_subset(g, &mask));
                mask.iter_mut().for_each(|x| *x = !*x);
            }
        } else {
            out.parts[tyre as usize].push(g.clone())
        }
    }
    for (items, extra) in out.parts.iter_mut().zip(hubs) {
        items.extend(extra)
    }
    Ok(out)
}
fn parts(f: &Fragment) -> Result<Vec<Split>> {
    let bones = &f.drawable.skeleton.as_ref().ok_or("No wheel rig")?.bones;
    if !["wheel_lf", "wheel_rf", "wheel_lr", "wheel_rr"]
        .iter()
        .all(|k| bones.iter().any(|b| b.name.eq_ignore_ascii_case(k)))
    {
        return Err("Missing wheel pairs".into());
    }
    let mut found = None;
    for c in &f.children {
        let Some(draw) = &c.drawable else { continue };
        let Some(b) = bones.iter().find(|b| b.tag == c.bone_tag) else {
            continue;
        };
        let key = b.name.to_lowercase();
        if !key.starts_with("wheel_l") && !key.starts_with("wheel_r") {
            continue;
        }
        let lods: Vec<_> = draw
            .lods
            .iter()
            .flatten()
            .filter(|l| !l.models.is_empty())
            .collect();
        let Some(l) = lods.first() else { continue };
        if l.models.iter().flat_map(|m| &m.geometries).any(|g| {
            f.drawable
                .shaders
                .get(g.shader_index as usize)
                .and_then(|s| s.name.as_deref())
                .is_some_and(|s| s.starts_with("vehicle_tire"))
        }) {
            if found.is_some() || !key.starts_with("wheel_l") {
                return Err("No unique left wheel".into());
            }
            found = Some(lods.into_iter().map(split).collect::<Result<_>>()?);
        }
    }
    found.ok_or("No reusable wheel".into())
}
struct Reference {
    sk: Skeleton,
    sh: Shader,
    mesh: VertexData,
    formats: V,
}
fn reference(vi: &Path, stem: &str, k: usize) -> Result<Reference> {
    let bytes = fs::read(vi.join(format!("wheels/hash_{:016x}.zdr", h(&format!("{stem}_hi")))))?;
    let (cpu, gpu) = bytes.split_at([0x26e0, 0x26d0][k]);
    let ptr = |o| (q(cpu, o) - 0x50000000) as usize;
    let sk = ptr(24);
    let bones = ptr(sk + 40);
    if u16at(cpu, sk + 108) != 15 {
        return Err("Unexpected wheel rig".into());
    }
    let mut rig = Skeleton::default();
    rig.extras
        .set("signature1", V::Int(u(cpu, sk + 100) as i128));
    for i in 0..15 {
        let a = bones + 80 * i;
        let b = &cpu[ptr(a + 48)..];
        let name =
            String::from_utf8(b[..b.iter().position(|&x| x == 0).ok_or("Bone name")?].to_vec())?;
        let vec = |o: usize, n: usize| {
            NdArray::from_f32(
                vec![n],
                &(0..n)
                    .map(|i| f32::from_bits(u(cpu, a + o + i * 4)))
                    .collect::<Vec<_>>(),
            )
        };
        let start = ptr(sk + 48) + i * 64;
        let bind = NdArray::from_f32(
            vec![4, 4],
            &(0..16)
                .map(|idx| f32::from_bits(u(cpu, start + 4 * (idx % 4 * 4 + idx / 4))))
                .collect::<Vec<_>>(),
        );
        let mut extras = Dict::new();
        extras.set("inverse_lane15", V::Int(u(cpu, start + 60) as i128));
        let mut props = Dict::new();
        props.set("mirror", V::Int(u16at(cpu, a + 76) as i128));
        props.set("attach_hash", V::Int(u(cpu, a + 44) as i128));
        extras.set("gta6", V::Dict(props));
        rig.bones.push(Bone {
            name,
            extras,
            inverse_bind: Some(bind),
            rotation: vec(0, 4),
            translation: vec(16, 3),
            scale: vec(32, 3),
            flags: u(cpu, a + 64) as i64,
            parent: u16at(cpu, a + 70) as i16 as i64,
            tag: u16at(cpu, a + 74) as i64,
            ..Default::default()
        });
    }
    let group = sg::parse_shader_group(&sg::Space::new(cpu, gpu), q(cpu, 16), "gta6")?;
    let s = &group.shaders[0];
    let mut sh = Shader {
        name_hash: s.name_hash,
        // Every native wheel material sets the flag bit; without it the wheels are not drawn.
        draw_bucket: s.encoded_draw_bucket(),
        ..Default::default()
    };
    sh.extras
        .set("texture_count", V::Int(s.descriptor.n_textures as i128));
    sh.extras
        .set("cbuffer_count", V::Int(s.descriptor.n_buffers as i128));
    sh.extras.set(
        "descriptor_version",
        V::Int(u16at(&s.descriptor.raw, 6) as i128),
    );
    for p in &s.descriptor.params {
        let i = p.index();
        let mut param = ShaderParam {
            name_hash: p.hash as i64,
            kind: p.kind_name().to_string(),
            slot: Some(i as i64),
            ..Default::default()
        };
        param.extras.set("word", V::Int(p.w as i128));
        if p.kind() == 3 {
            let buf = &s.buffers[i][p.offset()..p.offset() + p.size()];
            param.value = V::List(
                words(buf)
                    .into_iter()
                    .map(|w| V::Float(f32::from_bits(w) as f64))
                    .collect(),
            )
        } else if p.kind() == 0 {
            if let Some(tex) = &s.textures[i] {
                param.value = texref(tex.key64, tex.name_hash.map(|v| v as i64))
            }
        } else {
            return Err("Unsupported wheel parameter".into());
        }
        sh.params.push(param)
    }
    let model = ptr(ptr(ptr(0x50)));
    let geo = ptr(ptr(model + 8));
    let vb = ptr(geo + 8);
    let start = (q(cpu, vb + 24) - 0x60000000) as usize;
    let dec = ptr(vb + 64);
    let block = vb::parse(
        &gpu[start..start + u(cpu, vb + 8) as usize * 4],
        Some(&cpu[dec..dec + 320]),
    )?;
    let mut fmt = Dict::new();
    for (slot, (f, _, _)) in &block.slots.0 {
        fmt.set(V::Int(*slot as i128), V::Int(*f as i128))
    }
    Ok(Reference {
        mesh: vb::to_vertexdata(&block)?,
        formats: V::Dict(fmt),
        sk: rig,
        sh,
    })
}
fn texref(key: Option<u64>, hash: Option<i64>) -> V {
    let mut r = Dict::new();
    if let Some(x) = key {
        r.set("key64", V::Int(x as i128))
    }
    if let Some(x) = hash {
        r.set("name_hash", V::Int(x as i128))
    }
    V::Dict(r)
}
fn vertices(g: &Geometry, r: f32, refs: &Reference) -> Result<VertexData> {
    let mut v = g.vertices.clone();
    let n = v.count();
    let uv = v
        .uvs
        .first()
        .and_then(Option::as_ref)
        .ok_or("Wheel UVs")?
        .clone();
    v.uvs = vec![Some(uv.clone()); 4];
    let p: Vec<_> = v
        .positions
        .as_f64_vec()
        .iter()
        .map(|&x| x as f32 / (2. * r))
        .collect();
    v.positions = NdArray::from_f32(vec![n, 3], &p);
    let normals = v.normals.as_ref().ok_or("Wheel normals")?;
    let tan = v.tangents.get_or_insert_with(|| {
        rageconv::convert::tangents::derive_tangents(&v.positions, normals, &uv, &g.indices).0
    });
    let mut extra = tan.to_f32();
    for row in extra.chunks_exact_mut(4) {
        row[3] = if row[3] < 0. { 3. } else { 0. }
    }
    v.extra_tangents.0 = vec![("slot11".into(), NdArray::from_f32(vec![n, 4], &extra))];
    v.extra_streams.0.clear();
    let mesh = &refs.mesh;
    let points = mesh.positions.to_f32();
    let nearest: Vec<_> = p
        .chunks_exact(3)
        .map(|x| {
            let mut best = f32::INFINITY;
            let mut index = 0;
            for (i, y) in points.chunks_exact(3).enumerate() {
                let norm = y[0] * y[0] + y[1] * y[1] + y[2] * y[2];
                let dist = norm - 2. * x[2].mul_add(y[2], x[1].mul_add(y[1], x[0] * y[0]));
                if dist < best {
                    index = i;
                    best = dist
                }
            }
            index
        })
        .collect();
    let gather = |item: &Option<NdArray>| {
        item.as_ref().map(|a| {
            let mut out = a.clone();
            out.data.clear();
            out.shape[0] = n;
            let stride = a.data.len() / a.len();
            for &i in &nearest {
                out.data
                    .extend_from_slice(&a.data[i * stride..(i + 1) * stride])
            }
            out
        })
    };
    v.blend_indices = gather(&mesh.blend_indices);
    v.blend_weights = gather(&mesh.blend_weights);
    v.colors = mesh.colors.iter().map(gather).collect();
    Ok(v)
}
fn shader(
    src: &Shader,
    reference: &Shader,
    textures: &BTreeMap<String, Texture>,
    used: &mut BTreeMap<String, Texture>,
) -> Result<Shader> {
    let mut sh = reference.clone();
    let mut diffuse = false;
    for p in &src.params {
        if p.kind != "texture" {
            continue;
        }
        let Some(name) = p
            .value
            .get("name")
            .and_then(V::as_str)
            .map(str::to_lowercase)
        else {
            continue;
        };
        let slots: &[i64] = match p.name.as_deref() {
            Some("DiffuseSampler") => {
                diffuse = matches!(
                    name.as_str(),
                    "vehicle_generic_tyrewallblack" | "vehicle_generic_smallspecmap"
                );
                &[0, 8]
            }
            Some("SpecSampler") => &[3, 18],
            Some("BumpSampler") => &[13, 23],
            Some("DirtSampler") => &[10],
            _ => continue,
        };
        let Some(t) = textures.get(&name) else {
            continue;
        };
        for target in &mut sh.params {
            if target.kind == "texture" && slots.contains(&target.slot.unwrap_or(-1)) {
                target.value = texref(t.key64, t.name_hash);
                used.entry(name.clone()).or_insert_with(|| t.clone());
                diffuse |= target.slot == Some(0);
            }
        }
    }
    if !diffuse {
        return Err("Missing custom wheel diffuse".into());
    }
    Ok(sh)
}
fn generate(
    vi: &Path,
    source: &Path,
    name: &str,
    paths: &[PathBuf],
) -> Result<(BTreeMap<String, Vec<u8>>, Value)> {
    let base = name.strip_suffix("_gta5").unwrap();
    let path = source.join(format!("{base}.yft"));
    let hi = source.join(format!("{base}_hi.yft"));
    let f = rageconv::gta5::read_yft(if hi.is_file() { &hi } else { &path })?.fragment;
    let high = parts(&f)?;
    let other = if hi.is_file() && path.is_file() {
        Some(rageconv::gta5::read_yft(path)?.fragment)
    } else {
        None
    };
    let low = other.as_ref().unwrap_or(&f);
    let lower = parts(low)?;
    let textures: BTreeMap<_, _> =
        rageconv::textures::embedded::prepare_textures(paths, Some(name), None)?
            .into_iter()
            .filter_map(|t| Some((t.name.as_ref()?.to_lowercase(), t)))
            .collect();
    let mut report = json!({"resources":{},"hashes":{}});
    let mut files = BTreeMap::new();
    let first = &high[0];
    let mut lo = f32::INFINITY;
    let mut hi = f32::NEG_INFINITY;
    for g in &first.parts[1] {
        for x in g.vertices.positions.as_f64_vec().into_iter().step_by(3) {
            lo = lo.min(x as f32);
            hi = hi.max(x as f32)
        }
    }
    let refs = if first.outer / (2. * first.radius) > 0.765 {
        ["rim_truck_003", "tyre_truck_001"]
    } else {
        ["rim_muscle_030", "tyre_track_002"]
    };
    for (k, template) in refs.into_iter().enumerate() {
        let reference = reference(vi, template, k)?;
        let stem = format!("{}_{name}", ["rim", "tyre"][k]);
        report["resources"][&stem]["reference"] = json!(template);
        // Most GTA V tyres only use the base game's shared sidewall textures, which the source
        // does not ship. The native tyre's textures do not fit GTA V tyre UVs, so draw the
        // native tyre itself; the fit still comes from the measured source wheel.
        if k == TYRE && !ships_diffuse(&f, &first.parts[TYRE], &textures) {
            report["resources"][&stem][REFERENCE_DRAWABLE] = json!(true);
        }
        if k == 0 {
            report["resources"][&stem]["measurements"] =
                json!([first.radius as f64, first.outer as f64, (hi - lo) as f64])
        }
        for (suffix, src, samples) in [
            ("_hi", &f, &high[..1]),
            ("_mid", low, &lower[..lower.len().min(2)]),
            ("", low, &lower[lower.len() - 1..]),
        ] {
            let mut d = Drawable {
                skeleton: Some(reference.sk.clone()),
                ..Default::default()
            };
            let mut used = BTreeMap::new();
            let mut ids = HashMap::new();
            for (idx, sample) in samples.iter().enumerate() {
                let mut model = Model {
                    skinned: true,
                    render_mask: 255,
                    ..Default::default()
                };
                let mut info = Dict::new();
                info.set("skin_flag", V::Int(0x25));
                info.set("unk_16", V::Int(1));
                model.extras.set("gta6", V::Dict(info));
                for g in &sample.parts[k] {
                    let id = g.shader_index;
                    if !ids.contains_key(&id) {
                        ids.insert(id, d.shaders.len() as i64);
                        d.shaders.push(shader(
                            src.drawable
                                .shaders
                                .get(id as usize)
                                .ok_or("Wheel shader index")?,
                            &reference.sh,
                            &textures,
                            &mut used,
                        )?)
                    }
                    let v = vertices(g, sample.radius, &reference)?;
                    use rageconv::geometry::encode::{encode_geometry, encode_in_pieces, EncodeOptions};
                    let fmt = vb::layout_from_value(&reference.formats)?;
                    let whole = Geometry {
                        vertices: v,
                        indices: g.indices.clone(),
                        shader_index: ids[&id],
                        ..Default::default()
                    };
                    let options = EncodeOptions {
                        layout: Some(&fmt),
                        palette_count: Some(15),
                        ..Default::default()
                    };
                    let mut encode = |g: &Geometry| encode_geometry(&g.vertices, &g.indices, &options);
                    for (piece, encoded) in encode_in_pieces(whole, &mut encode, |e| e)? {
                        model.geometries.push(Geometry { encoded: Some(Box::new(encoded)), ..piece });
                    }
                }
                let distance = if suffix == "_hi" {
                    15.
                } else if idx == 0 && samples.len() > 1 {
                    30.
                } else {
                    9998.
                };
                d.lods.push(Some(Lod {
                    models: vec![model],
                    distance,
                    ..Default::default()
                }))
            }
            let mut stats = ConversionReport::default();
            let mut synth = Gta6Synthesizer::new(&mut stats, false)
                .wheel(&d, &format!("{stem}{suffix}.#dr"))?;
            rageconv::textures::embed::embed_textures(
                &mut synth.graph,
                &used.into_values().collect::<Vec<_>>(),
                true,
                None,
                "object",
            )?;
            let out = synth.build("canonical")?;
            let group = sg::parse_shader_group(
                &sg::Space::new(&out.cpu, &out.gpu),
                q(&out.cpu, 16),
                "gta6",
            )?;
            if group.shaders.len() != d.shaders.len() {
                return Err("Wheel shader count changed".into());
            }
            let data = loose(0xb1, out.cpu, &out.gpu);
            let file = format!("{stem}{suffix}.zdr");
            report["hashes"][&file] = json!(digest(&data));
            files.insert(file, data);
        }
    }
    Ok((files, report))
}
pub fn write(vi: &Path, src: &Path, name: &str, paths: &[PathBuf], folder: &Path) -> Result<()> {
    let (files, manifest) = match generate(vi, src, name, paths) {
        Ok(pair) => pair,
        Err(e) => {
            println!("workshop:Keeping native wheels ({e})");
            return Ok(());
        }
    };
    for (f, b) in files {
        fs::write(folder.join("addon").join(f), b)?
    }
    fs::write(
        folder.join("rvr-wheels.txt"),
        serde_json::to_vec(&manifest)?,
    )?;
    Ok(())
}

/// Whether any geometry's diffuse texture is one the source ships (`textures`, keyed lowercase).
fn ships_diffuse(
    f: &Fragment,
    geometries: &[Geometry],
    textures: &BTreeMap<String, Texture>,
) -> bool {
    geometries.iter().any(|g| {
        usize::try_from(g.shader_index)
            .ok()
            .and_then(|i| f.drawable.shaders.get(i))
            .is_some_and(|sh| {
                sh.params.iter().any(|p| {
                    p.kind == "texture"
                        && p.name.as_deref() == Some("DiffuseSampler")
                        && p.value
                            .get("name")
                            .and_then(V::as_str)
                            .is_some_and(|n| textures.contains_key(&n.to_lowercase()))
                })
            })
    })
}

#[test]
fn shared_tyre_textures_are_not_shipped_diffuse() {
    let tyre = |diffuse: &str| {
        let mut value = Dict::new();
        value.set("name", V::Str(diffuse.into()));
        let param = ShaderParam {
            name: Some("DiffuseSampler".into()),
            kind: "texture".into(),
            value: V::Dict(value),
            ..Default::default()
        };
        let mut f = Fragment::default();
        f.drawable.shaders.push(Shader {
            params: vec![param],
            ..Default::default()
        });
        f
    };
    let geometries = [Geometry::default()];
    let shipped: BTreeMap<_, _> = [("tyre_wall".to_string(), Texture::default())].into();
    assert!(!ships_diffuse(
        &tyre("vehicle_generic_tyrewallblack"),
        &geometries,
        &shipped
    ));
    assert!(ships_diffuse(&tyre("Tyre_Wall"), &geometries, &shipped));
    let unbound = [Geometry {
        shader_index: -1,
        ..Default::default()
    }];
    assert!(!ships_diffuse(&tyre("tyre_wall"), &unbound, &shipped));
}
