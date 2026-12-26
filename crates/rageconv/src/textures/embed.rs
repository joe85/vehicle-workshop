//! Port of `embed_textures` (and the helpers it needs) from rageconv/textures/embedded.py: an embedded texture
//! dictionary for a synthesized GTA VI fragment.
//!
//! Private copies of other areas' code (to be de-duplicated by the lead): textures/formats.py `info` (table),
//! textures/tiling.py (`tile_of`, `_level_elems`, `level_count`, `place`), validate/keys.py (`from_file(SHIPPED)`).
use crate::gta6::graph::Graph;
use crate::gta6::layout::{r, ArrType, Body, Node, NodeId, Part, Ref, Schema, FV};
use crate::gta6::schemas as S;
use crate::hashes::joaat;
use crate::ir;
use crate::value::{Dict, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

pub const BINDINGS: [&str; 2] = ["reference", "object"];
pub const KIND_DICT: &str = "TextureDictionary";
pub const KIND_OBJECT: &str = "TextureObject";
pub const GPU_ALIGN: usize = 0x1000;
pub const MAX_TAIL_4K: usize = 8;

// ------------------------------------------------------------------------------------------- formats (copy)
#[derive(Clone, Copy, Debug)]
pub struct FormatInfo {
    pub dxgi: i64,
    pub element_bytes: usize,
    pub block: usize,
    pub srgb: bool,
}

pub fn info(dxgi: i64) -> Result<FormatInfo, String> {
    let (eb, block, srgb) = match dxgi {
        2 => (16, 1, false),
        10 | 11 | 16 => (8, 1, false),
        24 | 26 | 28 | 34 | 35 | 41 | 87 => (4, 1, false),
        29 | 91 => (4, 1, true),
        49 | 54 | 56 | 85 | 86 => (2, 1, false),
        61 | 65 => (1, 1, false),
        71 | 80 | 81 => (8, 4, false),
        72 => (8, 4, true),
        74 | 77 | 83 | 84 | 95 | 96 | 98 => (16, 4, false),
        75 | 78 | 99 => (16, 4, true),
        _ => return Err(format!("DXGI format {dxgi} not in table")),
    };
    Ok(FormatInfo { dxgi, element_bytes: eb, block, srgb })
}

// ------------------------------------------------------------------------------------------- tiling (copy)

#[derive(Clone, Debug)]
pub struct Tile {
    pub width: usize,
    pub height: usize,
    pub element: usize,
    pub nslots: usize,
    ax: Vec<usize>,
    ay: Vec<usize>,
}

impl Tile {
    pub fn bytes(&self) -> usize {
        self.width * self.height * self.element
    }
    pub fn holds_in_tail(&self, ew: usize, eh: usize) -> bool {
        ew <= self.width / 2 && eh <= self.height
    }
    pub fn tiles_bytes(&self, ew: usize, eh: usize) -> usize {
        ew.div_ceil(self.width) * eh.div_ceil(self.height) * self.bytes()
    }
}

/// tiling.tile_of(element, large=False)
pub fn tile_of(element: usize) -> Tile {
    let key = if [1, 2, 4, 8].contains(&element) { element } else { 16 };
    let (pattern, nslots) = match key {
        1 => ("x0 x1 x2 x3 y0 y1 y2 y3 y4 x4 y5 x5", 7),
        2 => ("x0 x1 x2 y0 y1 y2 x3 y3 x4 y4 x5", 0),
        4 => ("x0 x1 y0 y1 y2 x2 y3 x3 y4 x4", 7),
        8 => ("x0 y0 y1 x1 x2 y2 x3 y3 x4", 7),
        _ => ("y0 y1 x0 x1 y2 x2 y3 x3", 6),
    };
    let toks: Vec<&str> = pattern.split_whitespace().collect();
    let nx = toks.iter().filter(|t| t.starts_with('x')).count();
    let ny = toks.len() - nx;
    let (w, h) = (1 << nx, 1 << ny);
    let mut ax = vec![0usize; w];
    let mut ay = vec![0usize; h];
    for (bit, tok) in toks.iter().enumerate() {
        let frm: usize = tok[1..].parse().unwrap();
        let arr = if tok.starts_with('x') { &mut ax } else { &mut ay };
        for (c, v) in arr.iter_mut().enumerate() {
            *v |= ((c >> frm) & 1) << bit;
        }
    }
    Tile { width: w, height: h, element, nslots, ax, ay }
}

fn level_elems(width: i64, height: i64, f: &FormatInfo, level: usize) -> (usize, usize) {
    let w = (width >> level).max(1) as usize;
    let h = (height >> level).max(1) as usize;
    (w.div_ceil(f.block), h.div_ceil(f.block))
}

pub fn level_count(width: i64, height: i64) -> usize {
    (64 - (width.max(height) as u64).leading_zeros()) as usize
}

/// tiling.place
pub fn place(mem: &mut [u8], at: usize, ew: usize, eh: usize, elements: &[u8], tile: &Tile) -> Result<(), String> {
    let e = tile.element;
    if elements.len() != ew * eh * e {
        return Err(format!("level has {} bytes, expected {}", elements.len(), ew * eh * e));
    }
    let across = ew.div_ceil(tile.width);
    for y in 0..eh {
        for x in 0..ew {
            let ti = (y / tile.height) * across + x / tile.width;
            let idx = tile.ax[x % tile.width] | tile.ay[y % tile.height];
            let o = at + ti * tile.bytes() + idx * e;
            if o + e > mem.len() {
                return Err("tiled level extends past memory".into());
            }
            let s = (y * ew + x) * e;
            mem[o..o + e].copy_from_slice(&elements[s..s + e]);
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug)]
pub struct Level {
    pub at: usize,
    pub ew: usize,
    pub eh: usize,
    pub tail: bool,
    pub length: usize,
}

/// Level placement of a 4 KiB standard-swizzle chain and its size; third value: needs an extended tail slot.
pub fn chain_levels(width: i64, height: i64, dxgi: i64, mips: usize) -> Result<(Vec<Level>, usize, bool), String> {
    let f = info(dxgi)?;
    let tile = tile_of(f.element_bytes);
    let dims: Vec<(usize, usize)> = (0..mips).map(|lv| level_elems(width, height, &f, lv)).collect();
    let mut first_tail = mips;
    if mips > 1 {
        for (i, &(ew, eh)) in dims.iter().enumerate() {
            if tile.holds_in_tail(ew, eh) && mips - i <= MAX_TAIL_4K {
                first_tail = i;
                break;
            }
        }
    }
    let mut levels = vec![Level { at: 0, ew: 0, eh: 0, tail: false, length: 0 }; mips];
    let mut extended = false;
    for i in first_tail..mips {
        let j = i - first_tail;
        let k = MAX_TAIL_4K - 1 - j;
        levels[i] = Level { at: if k > 6 { 16 << k } else { k << 8 }, ew: dims[i].0, eh: dims[i].1, tail: true,
                            length: tile.bytes() };
        extended |= j >= tile.nslots;
    }
    let mut pos = if first_tail < mips { tile.bytes() } else { 0 };
    for i in (0..first_tail).rev() {
        let ln = tile.tiles_bytes(dims[i].0, dims[i].1);
        levels[i] = Level { at: pos, ew: dims[i].0, eh: dims[i].1, tail: false, length: ln };
        pos += ln;
    }
    Ok((levels, pos, extended))
}

fn tname(t: &ir::Texture) -> String {
    t.name.clone().unwrap_or_else(|| "None".into())
}

/// Tiled GPU memory of a 2D single-slice texture.
pub fn tile_texture(tex: &ir::Texture) -> Result<Vec<u8>, String> {
    if !(tex.depth == 0 || tex.depth == 1) || !(tex.dimension == 1 || tex.dimension == 2) {
        return Err(format!("{}: only 2D single-slice textures can be embedded", tname(tex)));
    }
    let f = info(tex.dxgi_format)?;
    let n = if tex.mip_count != 0 { tex.mip_count as usize } else { tex.mips.len() };
    if tex.mips.len() != n || !(1 <= n && n <= level_count(tex.width, tex.height)) {
        return Err(format!("{}: {} mip payloads for mip count {}", tname(tex), tex.mips.len(), n));
    }
    for (lv, data) in tex.mips.iter().enumerate() {
        let (ew, eh) = level_elems(tex.width, tex.height, &f, lv);
        if data.len() != ew * eh * f.element_bytes {
            return Err(format!("{}: mip {} has {} bytes, {} expected", tname(tex), lv, data.len(),
                               ew * eh * f.element_bytes));
        }
    }
    let (levels, size, _) = chain_levels(tex.width, tex.height, tex.dxgi_format, n)?;
    let tile = tile_of(f.element_bytes);
    let mut mem = vec![0u8; size];
    for (lv, data) in levels.iter().zip(&tex.mips) {
        place(&mut mem, lv.at, lv.ew, lv.eh, data, &tile)?;
    }
    Ok(mem)
}

// ------------------------------------------------------------------------------------------- report
#[derive(Clone, Debug, Default)]
pub struct EmbeddedEntry {
    pub name: Option<String>,
    pub key64: u64,
    pub joaat: u32,
    pub dxgi: i64,
    pub width: i64,
    pub height: i64,
    pub mips: usize,
    pub linear_bytes: usize,
    pub tiled_bytes: usize,
    pub references: usize,
    pub extended_tail: bool,
}

impl EmbeddedEntry {
    pub fn as_dict(&self) -> Value {
        let mut d = Dict::new();
        d.set("name", self.name.clone().map(Value::Str).unwrap_or(Value::None));
        d.set("key64", Value::Str(format!("{:016X}", self.key64)));
        d.set("joaat", Value::Str(format!("{:08X}", self.joaat)));
        d.set("dxgi", Value::Int(self.dxgi as i128));
        d.set("size", Value::List(vec![Value::Int(self.width as i128), Value::Int(self.height as i128)]));
        d.set("mips", Value::Int(self.mips as i128));
        d.set("linear_bytes", Value::Int(self.linear_bytes as i128));
        d.set("tiled_bytes", Value::Int(self.tiled_bytes as i128));
        d.set("references", Value::Int(self.references as i128));
        d.set("extended_tail", Value::Bool(self.extended_tail));
        Value::Dict(d)
    }
}

#[derive(Clone, Debug, Default)]
pub struct EmbedReport {
    pub entries: Vec<EmbeddedEntry>,
    pub skipped: Vec<(String, String)>,
    pub joaat_fixed: usize,
    pub unresolved_refs: Vec<String>,
    pub cpu_bytes: usize,
    pub gpu_bytes: usize,
    pub binding: String,
    pub object_slots: usize,
    pub reference_slots: usize,
}

impl EmbedReport {
    /// EmbedReport.as_dict (goes into the conversion report JSON).
    pub fn as_dict(&self) -> Value {
        let mut d = Dict::new();
        d.set("embedded", Value::List(self.entries.iter().map(|e| e.as_dict()).collect()));
        d.set("skipped", Value::List(self.skipped.iter()
            .map(|(a, b)| Value::List(vec![Value::Str(a.clone()), Value::Str(b.clone())])).collect()));
        d.set("joaat_fixed", Value::Int(self.joaat_fixed as i128));
        d.set("unresolved_refs", Value::List(self.unresolved_refs.iter().map(|s| Value::Str(s.clone())).collect()));
        d.set("cpu_bytes", Value::Int(self.cpu_bytes as i128));
        d.set("gpu_bytes", Value::Int(self.gpu_bytes as i128));
        d.set("binding", Value::Str(self.binding.clone()));
        d.set("object_slots", Value::Int(self.object_slots as i128));
        d.set("reference_slots", Value::Int(self.reference_slots as i128));
        Value::Dict(d)
    }
}

// ------------------------------------------------------------------------------------------- graph helpers
fn shader_group(graph: &Graph) -> Result<NodeId, String> {
    let root = graph.node(graph.root);
    if root.kind == "WheelDrawable" {
        return Ok(root.get("shader_group").as_ref().ok_or("wheel without shader group")?.target);
    }
    let dr = match root.try_get("drawable") {
        Some(FV::Ref(r)) => r.target,
        _ => return Err("resource root has no drawable".into()),
    };
    match graph.node(dr).try_get("shader_group") {
        Some(FV::Ref(r)) => Ok(r.target),
        _ => Err("drawable has no shader group".into()),
    }
}

/// (TextureRef node, key node, joaat node) for every texture reference reachable from the root.
fn reference_nodes(graph: &Graph) -> Vec<(NodeId, Option<NodeId>, Option<NodeId>)> {
    let mut out = vec![];
    for n in graph.reachable() {
        let nd = graph.node(n);
        if nd.kind != S::TEXTURE_REF.name {
            continue;
        }
        let a = match nd.try_get("props") {
            Some(FV::Ref(r)) => Some(r.target),
            _ => None,
        };
        let b = a.and_then(|a| match graph.node(a).try_get("next") {
            Some(FV::Ref(r)) => Some(r.target),
            _ => None,
        });
        out.push((n, a, b));
    }
    out
}

fn payload(graph: &Graph, n: NodeId) -> u64 {
    graph.node(n).get("payload").int().unwrap() as u64
}

fn zero_struct(schema: &Schema, kw: Vec<(&str, FV)>) -> Node {
    let mut f: Vec<FV> = schema
        .fields
        .iter()
        .map(|(_, _, t)| match t {
            crate::gta6::layout::FType::Raw(n) => FV::Bytes(vec![0; *n]),
            t if t.is_ptr() => FV::Null,
            _ => FV::Int(0),
        })
        .collect();
    for (k, v) in kw {
        f[schema.idx(k).unwrap_or_else(|| panic!("{} has no field {k}", schema.name))] = v;
    }
    Node::new(&schema.name, Part::Cpu, Some(schema.clone()), Body::Struct(f), schema.align)
}

/// TextureObject node for `tex` plus the nodes it owns (name record a, b, GPU data), added to the graph arena.
fn texture_object_nodes(graph: &mut Graph, tex: &ir::Texture, key64: u64, jh: u32) -> Result<(NodeId, [NodeId; 3]), String> {
    let f = info(tex.dxgi_format)?;
    let data = tile_texture(tex)?;
    let n_el = data.len() / f.element_bytes;
    let gpu = graph.alloc(Node::new("TextureData", Part::Gpu, None, Body::Blob { data, ptrs: vec![] }, GPU_ALIGN));
    let b = graph.alloc(zero_struct(&S::PROP_NODE, vec![("next", FV::Int(6)), ("payload", FV::Int(jh as i128))]));
    let a = graph.alloc(zero_struct(&S::PROP_NODE, vec![
        ("next", FV::Ref(Ref { target: b, delta: 0, tag: 5 })),
        ("payload", FV::Int(key64 as i128)),
    ]));
    let mips = if tex.mip_count != 0 { tex.mip_count as usize } else { tex.mips.len() };
    let obj = graph.alloc(zero_struct(&S::TEXTURE_OBJECT, vec![
        ("element_count", FV::Int(n_el as i128)),
        ("element_bytes", FV::Int(f.element_bytes as i128)),
        ("unk_0e", FV::Int(8)),
        ("marker", FV::Int(0x980)),
        ("data", r(gpu)),
        ("name", r(a)),
        ("width", FV::Int(tex.width as i128)),
        ("height", FV::Int(tex.height as i128)),
        ("depth", FV::Int(1)),
        ("dimension", FV::Int(1)),
        ("dxgi", FV::Int(tex.dxgi_format as i128)),
        ("tile_mode", FV::Int(S::TEXTURE_TILE_4K_STANDARD)),
        ("mips", FV::Int(mips as i128)),
        ("flags", FV::Int(if f.srgb { 0x80 } else { 0 })),
        ("unk_44", FV::Int(0)),
        ("ref_count", FV::Int(1)),
        ("unk_4c", FV::Int(2)),
        ("view_dim", FV::Int(S::TEXTURE_OBJECT_VIEW_DIM as i128)),
    ]));
    graph.node_mut(obj).set("view", FV::Ref(Ref { target: obj, delta: 0x50, tag: 0 }));
    Ok((obj, [a, b, gpu]))
}

/// validate.keys.from_file(SHIPPED): native texture keys shipped with the code (+ the engine built-in).
pub fn native_keys() -> Result<HashSet<u64>, String> {
    let p = crate::paths::data("rageconv/validate/data/native_texture_keys.txt");
    let s = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    let mut out: HashSet<u64> = [0x5D7A3A87CC19967Du64].into_iter().collect();
    for line in s.lines() {
        let l = line.trim().split('#').next().unwrap_or("").trim();
        if !l.is_empty() {
            out.insert(u64::from_str_radix(l, 16).map_err(|e| format!("{l}: {e}"))?);
        }
    }
    Ok(out)
}

// ------------------------------------------------------------------------------------------- API
/// embedded.embed_textures(target, textures, only_referenced=True, report=..., binding=...)
pub fn embed_textures(graph: &mut Graph, textures: &[ir::Texture], only_referenced: bool,
                      mut report: Option<&mut ir::ConversionReport>, binding: &str) -> Result<EmbedReport, String> {
    if !BINDINGS.contains(&binding) {
        return Err(format!("binding must be one of ('reference', 'object'), not '{binding}'"));
    }
    let sg = shader_group(graph)?;
    if !matches!(graph.node(sg).get("texture_dict"), FV::Null) {
        return Err("shader group already embeds a texture dictionary".into());
    }
    let mut rep = EmbedReport { binding: binding.into(), ..Default::default() };
    let refs = reference_nodes(graph);
    let mut by_key: HashMap<u64, Vec<(NodeId, Option<NodeId>, Option<NodeId>)>> = HashMap::new();
    for &(rn, a, b) in &refs {
        if let Some(a) = a {
            by_key.entry(payload(graph, a)).or_default().push((rn, Some(a), b));
        }
    }
    // jh -> (texture index, users)
    let mut chosen: BTreeMap<u32, (usize, usize)> = BTreeMap::new();
    for (ti, t) in textures.iter().enumerate() {
        let Some(key64) = t.key64 else {
            rep.skipped.push((tname(t), "no 64-bit key".into()));
            continue;
        };
        let jh: Option<u32> = match (t.name_hash, &t.name) {
            (Some(h), _) => Some(h as u32),
            (None, Some(n)) if !n.is_empty() => Some(joaat(&n.to_lowercase())),
            _ => None,
        };
        let Some(jh) = jh else {
            rep.skipped.push((tname(t), "no name / name hash".into()));
            continue;
        };
        let users = by_key.get(&key64).cloned().unwrap_or_default();
        if only_referenced && users.is_empty() {
            rep.skipped.push((tname(t), "not referenced by any shader of this resource".into()));
            continue;
        }
        if let Some(&(prev, _)) = chosen.get(&jh) {
            rep.skipped.push((tname(t), format!("joaat {jh:08X} already embedded ({})", tname(&textures[prev]))));
            continue;
        }
        for &(_, _, b) in &users {
            let have = b.map(|b| (payload(graph, b) & 0xFFFF_FFFF) as u32);
            if have == Some(0) {
                graph.node_mut(b.unwrap()).set("payload", FV::Int(jh as i128));
                rep.joaat_fixed += 1;
            } else if have != Some(jh) {
                let hs = have.map(|h| format!("{h:08X}")).unwrap_or_else(|| "None".into());
                return Err(format!("{}: reference with key {:016X} names joaat {}, texture has {:08X}",
                                   tname(t), key64, hs, jh));
            }
        }
        chosen.insert(jh, (ti, users.len()));
    }
    if chosen.is_empty() {
        if let Some(rp) = report.as_deref_mut() {
            rp.add("info", "textures", "embedded textures: none referenced; no dictionary written");
        }
        return Ok(rep);
    }
    let order: Vec<u32> = chosen.keys().copied().collect();
    /// Leave files below the limit alone. Shrink larger ones with some room to spare.
    const GPU_LIMIT: usize = 256 * 1024 * 1024;
    const GPU_BUDGET: usize = 220 * 1024 * 1024;
    let existing_gpu: usize = graph
        .nodes
        .iter()
        .map(|&id| graph.node(id))
        .filter(|n| n.part == Part::Gpu)
        .map(|n| (n.size() + GPU_ALIGN - 1) & !(GPU_ALIGN - 1))
        .sum();
    let mut tiled_sizes: HashMap<u32, usize> = HashMap::new();
    let mut total_tex_gpu = 0usize;
    for &jh in &order {
        let t = &textures[chosen[&jh].0];
        let nm = if t.mip_count != 0 { t.mip_count as usize } else { t.mips.len() };
        let (_, sz, _) = chain_levels(t.width, t.height, t.dxgi_format, nm)?;
        let aligned = (sz + GPU_ALIGN - 1) & !(GPU_ALIGN - 1);
        tiled_sizes.insert(jh, aligned);
        total_tex_gpu += aligned;
    }
    let mut shrunk: HashMap<u32, ir::Texture> = HashMap::new();
    if existing_gpu + total_tex_gpu > GPU_LIMIT {
        let mut shrunk_count = 0usize;
        while existing_gpu + total_tex_gpu > GPU_BUDGET {
            let candidate = order
                .iter()
                .copied()
                .filter_map(|jh| {
                    let t = shrunk.get(&jh).unwrap_or(&textures[chosen[&jh].0]);
                    let is_plate = t
                        .name
                        .as_deref()
                        .is_some_and(|n| n.eq_ignore_ascii_case("rvc_plate"));
                    let can_shrink = !is_plate
                        && t.width > 256
                        && t.height > 256
                        && (t.mips.len() > 1 || matches!(t.dxgi_format, 87 | 28));
                    if !can_shrink {
                        return None;
                    }
                    let uncompressed = matches!(t.dxgi_format, 87 | 28);
                    Some((uncompressed, tiled_sizes[&jh], jh))
                })
                .max();
            let Some((_, old_sz, jh)) = candidate else { break };
            let t = shrunk
                .entry(jh)
                .or_insert_with(|| textures[chosen[&jh].0].clone());
            if t.mips.len() > 1 {
                t.mips.remove(0);
                t.width = (t.width / 2).max(1);
                t.height = (t.height / 2).max(1);
                t.mip_count = t.mips.len() as i64;
            } else {
                let w = t.width as usize;
                let h = t.height as usize;
                let nw = (w / 2).max(1);
                let nh = (h / 2).max(1);
                let src = &t.mips[0];
                let mut dst = vec![0u8; nw * nh * 4];
                for y in 0..nh {
                    for x in 0..nw {
                        for c in 0..4 {
                            let p = |px: usize, py: usize| -> u32 {
                                src.get((py * w + px) * 4 + c).copied().unwrap_or(0) as u32
                            };
                            let sum = p(x * 2, y * 2)
                                + p((x * 2 + 1).min(w - 1), y * 2)
                                + p(x * 2, (y * 2 + 1).min(h - 1))
                                + p((x * 2 + 1).min(w - 1), (y * 2 + 1).min(h - 1));
                            dst[(y * nw + x) * 4 + c] = (sum / 4) as u8;
                        }
                    }
                }
                t.mips = vec![dst];
                t.width = nw as i64;
                t.height = nh as i64;
                t.mip_count = 1;
            }
            let nm = t.mips.len();
            let (_, sz, _) = chain_levels(t.width, t.height, t.dxgi_format, nm)?;
            let new_sz = (sz + GPU_ALIGN - 1) & !(GPU_ALIGN - 1);
            total_tex_gpu = total_tex_gpu.saturating_sub(old_sz) + new_sz;
            tiled_sizes.insert(jh, new_sz);
            shrunk_count += 1;
        }
        if shrunk_count > 0 {
            if let Some(rp) = report.as_deref_mut() {
                rp.add(
                    "approximation",
                    "textures",
                    format!(
                        "Downscaled {} oversized embedded texture(s) ({shrunk_count} mip step(s)) to fit within the 256 MiB RAGE GPU resource limit",
                        shrunk.len()
                    ),
                );
            }
        }
    }
    let mut new_nodes: Vec<NodeId> = vec![];
    let mut objs = vec![];
    for jh in &order {
        let (ti, nref) = chosen[jh];
        let t = shrunk.get(jh).unwrap_or(&textures[ti]);
        let key64 = t.key64.unwrap();
        let (obj, owned) = texture_object_nodes(graph, t, key64, *jh)?;
        objs.push(obj);
        new_nodes.push(obj);
        new_nodes.extend_from_slice(&owned);
        let tiled = graph.node(owned[2]).size();
        let nm = if t.mip_count != 0 { t.mip_count as usize } else { t.mips.len() };
        rep.entries.push(EmbeddedEntry {
            name: t.name.clone(),
            key64,
            joaat: *jh,
            dxgi: t.dxgi_format,
            width: t.width,
            height: t.height,
            mips: nm,
            linear_bytes: t.mips.iter().map(|m| m.len()).sum(),
            tiled_bytes: tiled,
            references: nref,
            extended_tail: chain_levels(t.width, t.height, t.dxgi_format, nm)?.2,
        });
        rep.gpu_bytes += tiled;
    }
    let n = order.len();
    let mut hashes = Node::new("TexDictHashes", Part::Cpu, None, Body::Array {
        typ: ArrType::parse("u32"),
        items: order.iter().map(|&h| FV::Int(h as i128)).collect(),
    }, 16);
    if 4 * n < 16 {
        hashes.tail = vec![0; 16 - 4 * n];
    }
    let hashes = graph.alloc(hashes);
    let ptrs = graph.alloc(Node::new("TexDictTexturePtrs", Part::Cpu, None, Body::Array {
        typ: ArrType::Ptr,
        items: objs.iter().map(|&o| r(o)).collect(),
    }, 8));
    let d = graph.alloc(zero_struct(&S::TEXTURE_DICT, vec![
        ("unk_18", FV::Int(1)),
        ("hashes", r(hashes)),
        ("hash_count", FV::Int(n as i128)),
        ("hash_capacity", FV::Int(n as i128)),
        ("textures", r(ptrs)),
        ("texture_count", FV::Int(n as i128)),
        ("texture_capacity", FV::Int(n as i128)),
    ]));
    new_nodes.extend_from_slice(&[d, hashes, ptrs]);
    graph.node_mut(sg).set("texture_dict", r(d));
    graph.nodes.extend_from_slice(&new_nodes);
    rep.cpu_bytes = new_nodes.iter().filter(|&&x| graph.node(x).part == Part::Cpu).map(|&x| graph.node(x).size()).sum();
    let mut obj_by_ref: HashMap<NodeId, NodeId> = HashMap::new();
    if binding == "object" {
        let obj_of: HashMap<u32, NodeId> = order.iter().copied().zip(objs.iter().copied()).collect();
        for &(rn, a, b) in &refs {
            if let (Some(a), Some(b)) = (a, b) {
                let jh = (payload(graph, b) & 0xFFFF_FFFF) as u32;
                if let Some(&o) = obj_of.get(&jh) {
                    if textures[chosen[&jh].0].key64 == Some(payload(graph, a)) {
                        obj_by_ref.insert(rn, o);
                    }
                }
            }
        }
    }
    for n in graph.reachable() {
        if graph.node(n).kind != "TextureRefPtrs" {
            continue;
        }
        let items = match &graph.node(n).body {
            Body::Array { items, .. } => items.clone(),
            _ => continue,
        };
        let mut new_items = items.clone();
        for (i, it) in items.iter().enumerate() {
            let FV::Ref(rf) = it else { continue };
            if let Some(&o) = obj_by_ref.get(&rf.target) {
                new_items[i] = r(o);
                rep.object_slots += 1;
            } else if graph.node(rf.target).kind == S::TEXTURE_REF.name {
                rep.reference_slots += 1;
            }
        }
        if let Body::Array { items, .. } = &mut graph.node_mut(n).body {
            *items = new_items;
        }
    }
    let native = native_keys()?;
    let served: HashSet<u32> = chosen.keys().copied().collect();
    let mut unresolved = std::collections::BTreeSet::new();
    for &(_, a, b) in &refs {
        let (Some(a), Some(b)) = (a, b) else { continue };
        let k = payload(graph, a);
        let jh = (payload(graph, b) & 0xFFFF_FFFF) as u32;
        if jh != 0 && !served.contains(&jh) && k != 0 && !native.contains(&k) {
            unresolved.insert(format!("{k:016X}/{jh:08X}"));
        }
    }
    rep.unresolved_refs = unresolved.into_iter().collect();
    if let Some(rp) = report {
        for e in &rep.entries {
            rp.add("info", "textures", format!(
                "embedded {} ({}x{} DXGI {}, {} mips, key {:016X}, joaat {:08X}, {} reference(s), payload unchanged, \
                 {} tiled bytes)",
                e.name.clone().unwrap_or_else(|| "None".into()), e.width, e.height, e.dxgi, e.mips, e.key64, e.joaat,
                e.references, e.tiled_bytes));
            if e.extended_tail {
                rp.add("approximation", "textures", format!(
                    "embedded {}: its mip tail needs more slots than any native chain shows; laid out by the AMD \
                     address-library rule (OpenRAGE refuses it)", e.name.clone().unwrap_or_else(|| "None".into())));
            }
        }
        for (nm, why) in &rep.skipped {
            rp.add("info", "textures", format!("not embedded: {nm}: {why}"));
        }
        rp.add("info", "textures", "embedded texture dictionary: layout verified on native .ztd and by OpenRAGE; no \
                                    native vehicle embeds textures, runtime binding not tested");
        rp.add("approximation", "textures", format!(
            "embedded texture slot binding '{binding}': {} slot(s) point at embedded texture objects, {} keep texture \
             references (which form the engine binds is unknown: controlled runtime-test variable)",
            rep.object_slots, rep.reference_slots));
    }
    Ok(rep)
}
