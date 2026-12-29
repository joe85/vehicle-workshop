//! Version-locked prop layout from the two checksum-verified local resources.
//! Preserve material bindings, stream formats and four LODs. Each LOD draws
//! the new mesh in slot zero and degenerate triangles in the two unused slots.
use super::*;
use rageconv::geometry::{formats, meshlets};
use std::io::{Read, Seek, SeekFrom};

pub(super) struct Templates {
    dr: Vec<u8>,
    typ: Vec<u8>,
}
fn stock(f: &mut fs::File, mut pos: u64, len: usize, sha: &str) -> Result<Vec<u8>> {
    let mut data = Vec::with_capacity(len);
    while data.len() < len {
        f.seek(SeekFrom::Start(pos))?;
        let mut z = flate2::read::ZlibDecoder::new(&mut *f);
        let n = z
            .by_ref()
            .take((len - data.len() + 1) as u64)
            .read_to_end(&mut data)?;
        if n == 0 {
            break;
        }
        pos += z.total_in().next_multiple_of(16);
    }
    if data.len() != len || digest(&data) != sha {
        return Err("Expected 1.0.2.1 levels.rpf for arrival effects".into());
    }
    Ok(data)
}
fn xyz(buf: &mut [u8], at: usize, p: Point) {
    for (i, v) in p.into_iter().enumerate() {
        put(buf, at + 4 * i, v.to_bits());
    }
}
fn bbox(buf: &mut [u8], at: usize, lo: Point, hi: Point) {
    for (off, p) in [(at, lo), (at + 16, hi)] {
        xyz(buf, off, p);
        put(buf, off + 12, p[0].to_bits());
    }
}
impl Templates {
    pub fn load(path: &Path) -> Result<Self> {
        let mut f = fs::File::open(path)?;
        Ok(Self {
            dr: stock(
                &mut f,
                0x10083e8000 + 0x198010,
                0x17b10,
                "8889e8337ccc65ce6a00e4323aebbffafe09c01989eda6349f3153627502b7de",
            )?,
            typ: stock(
                &mut f,
                0x1009ad4000 + 0x1010,
                0xb0000,
                "526138731e9a0b957205a81d0009cf285dbbeaa093d238bb3b25009bb1e38cdb",
            )?,
        })
    }
    fn archetype(&self, name: &str, lo: Point, hi: Point, mid: Point) -> Vec<u8> {
        let mut t = self.typ.clone();
        // Select the single base archetype in the metadata pointer array.
        set(&mut t, 576672, 0x0000000205800004);
        put(&mut t, 612528, 0x00010001);
        let a = &mut t[423672..];
        for off in [8, 32] {
            set(a, off, h(name))
        }
        for off in [120, 136] {
            put(a, off, j(name))
        }
        for off in [160, 168] {
            set(a, off, h(&format!("vise-addon:{name}")))
        }
        xyz(a, 64, lo);
        xyz(a, 76, hi);
        xyz(a, 88, mid);
        put(a, 100, (distance(mid, hi) + 0.15).to_bits());
        put(a, 56, 80f32.to_bits());
        put(a, 112, 65f32.to_bits());
        loose(3, t, &[])
    }
    pub fn encode(&self, name: &str, m: &Mesh) -> Result<[Vec<u8>; 2]> {
        if m.pos.is_empty() || m.pos.len() > 65535 {
            return Err("Invalid effect surface".into());
        }
        let lo = [0, 1, 2].map(|k| m.pos.iter().map(|p| p[k]).fold(f32::INFINITY, f32::min));
        let hi = [0, 1, 2].map(|k| m.pos.iter().map(|p| p[k]).fold(f32::NEG_INFINITY, f32::max));
        let mid = [0, 1, 2].map(|k| (lo[k] + hi[k]) * 0.5);
        let (cpu, gfx) = self.dr.split_at(0x5da0);
        let mut sys = cpu.to_vec();
        xyz(&mut sys, 32, mid);
        xyz(&mut sys, 48, lo);
        xyz(&mut sys, 64, hi);
        put(&mut sys, 44, distance(mid, hi).to_bits());
        // Use the existing palette's diffuse/specular texture references.
        for off in [23032, 23048, 23128, 23144] {
            set(&mut sys, off, q(cpu, off + 576));
        }
        let mut empty = Mesh::default();
        for _ in 0..3 {
            empty.vert(mid, [0., 1., 0.], 0);
        }
        empty.tris.push([0, 1, 2]);
        let active = Streams::new(m, lo, hi)?;
        let hidden = Streams::new(&empty, mid, mid)?;
        let mut gpu = Vec::new();
        let mut append = |sys: &mut [u8], at: usize, data: &[u8]| {
            gpu.resize(gpu.len().next_multiple_of(256), 0);
            set(sys, at, 0x60000000 + gpu.len() as u64);
            gpu.extend(data);
        };
        for ptr in [15384, 15496] {
            let from = q(cpu, ptr) as usize - 0x60000000;
            append(&mut sys, ptr, &gfx[from..from + 256]);
        }
        for (lod, dist) in [150f32, 180., 210., 250.].into_iter().enumerate() {
            put(&mut sys, 112 + lod * 4, dist.to_bits());
            let ball = 14720 + 128 * lod;
            bbox(&mut sys, ball, lo, hi);
            for slot in 0..3 {
                let i = lod * 3 + slot;
                let at = 19120 + 160 * i;
                let vb = at + 80;
                let ib = 16128 + 96 * i;
                let desc = 21984 + 64 * i;
                let fmt = 6336 + 320 * i;
                let s = if slot == 0 { &active } else { &hidden };
                let (l, r) = if slot == 0 { (lo, hi) } else { (mid, mid) };
                bbox(&mut sys, ball + 32 * (1 + slot), l, r);
                let old = &gfx[q(cpu, vb + 24) as usize - 0x60000000..];
                let vertices = s.vertices(&mut sys[fmt..], old, slot, lod);
                let hash = vertices
                    .iter()
                    .chain(&s.indices)
                    .fold(0xcbf29ce484222325u64, |h, &x| {
                        (h ^ x as u64).wrapping_mul(0x100000001b3)
                    });
                set(&mut sys, at + 48, hash & !255);
                put(
                    &mut sys,
                    desc + 8,
                    (u(&s.indices, 0) & 0xffff) | (u(&s.indices, 4) << 16),
                );
                put(&mut sys, desc + 12, u(&s.indices, 8) << 8);
                for (off, data) in [(vb, &vertices), (ib, &s.indices)] {
                    put(&mut sys, off + 8, (data.len() / 4) as u32);
                    append(&mut sys, off + 24, data);
                }
            }
        }
        gpu.resize(gpu.len().next_multiple_of(65536), 0);
        Ok([loose(0xb1, sys, &gpu), self.archetype(name, lo, hi, mid)])
    }
}
struct Streams<'a> {
    mesh: &'a Mesh,
    quant: formats::Quant,
    positions: Vec<u8>,
    indices: Vec<u8>,
}
impl<'a> Streams<'a> {
    fn new(mesh: &'a Mesh, lo: Point, hi: Point) -> Result<Self> {
        let quant = formats::Quant {
            offset: [lo[2], lo[1], lo[0]],
            k: 0,
            extent: None,
            scale: [2, 1, 0].map(|k| {
                if hi[k] == lo[k] {
                    1e-9
                } else {
                    (hi[k] - lo[k]) / if k == 0 { 65535. } else { 16777215. }
                }
            }),
        };
        let positions = formats::pack_q(&formats::quantise(&mesh.pos, &quant));
        let clusters = meshlets::greedy_meshlets(&mesh.tris, 128, 128);
        let block = meshlets::build(&clusters, &mesh.pos, None, 0)?;
        if block.count() >= 2048 || block.tri_count > 65535 || block.list_len > 65535 {
            return Err("Effect exceeds prop limits".into());
        }
        Ok(Self {
            mesh,
            quant,
            positions,
            indices: meshlets::serialize(&block),
        })
    }
    fn vertices(&self, fmt: &mut [u8], old: &[u8], slot: usize, lod: usize) -> Vec<u8> {
        let mut out = old[..128].to_vec();
        let n = self.mesh.pos.len();
        let mut offsets = Vec::new();
        for s in [0, 4, 24, 25, 28, 29] {
            if (s == 25 || s == 29) && slot != 1 {
                continue;
            }
            let src = u(fmt, 4 * s);
            let dst = out.len() as u32;
            offsets.push((src, dst));
            put(fmt, 4 * s, dst);
            match s {
                0 => out.extend(&self.positions),
                4 => out.extend(pack(self.mesh.normals.iter().copied())),
                28 if slot == 0 && lod < 2 => {
                    for &uv in &self.mesh.uv {
                        out.extend(uv.into_iter().flat_map(f32::to_le_bytes))
                    }
                }
                28 if slot == 0 => {
                    // The two distant LODs use signed normalized UVs.
                    for &uv in &self.mesh.uv {
                        for v in uv {
                            out.extend(((v * (32767.0 / 4.0)).round() as i16).to_le_bytes());
                        }
                    }
                }
                _ => {
                    for _ in 0..n {
                        out.extend(&old[src as usize..src as usize + 4])
                    }
                }
            }
        }
        for i in (0..92).step_by(4) {
            let word = u(old, i);
            if let Some(&(_, off)) = offsets.iter().find(|(x, _)| *x == word >> 7) {
                put(&mut out, i, off << 7 | (word & 127))
            }
        }
        xyz(&mut out, 96, self.quant.offset);
        put(&mut out, 108, 0);
        xyz(&mut out, 112, self.quant.scale);
        let flags = u(fmt, 0x138) & 15;
        put(
            fmt,
            0x138,
            (n as u32) << 10 | (((out.len() - 128) / n / 4) as u32) << 4 | flags,
        );
        out
    }
}
