//! Read the installed high-detail drawable, including on pre-existing installs.
//! Sample only the exterior so seats and engine internals don't fill the silhouette.
use super::*;
use rageconv::geometry::{meshlets, vertexblock};
type Tri = [Point; 3];

fn read_mesh(file: &[u8], aircraft: bool) -> Result<(Vec<Tri>, Vec<Point>)> {
    if file.len() < 16 || &file[..4] != b"RSC8" {
        return Err("Expected loose ZFT".into());
    }
    let (cpu, gpu) = file[16..]
        .split_at_checked((u(file, 8) & !15) as usize)
        .ok_or("Truncated ZFT")?;
    let ptr = |at: usize, len: usize| -> Result<usize> {
        let x = q(cpu.get(at..at + 8).ok_or("Missing pointer")?, 0);
        let n = x
            .checked_sub(0x50000000)
            .filter(|x| *x <= cpu.len() as u64)
            .ok_or("Invalid ZFT address")? as usize;
        cpu.get(n..n + len).ok_or("Truncated record")?;
        Ok(n)
    };
    let buffer = |at: usize| -> Result<&[u8]> {
        let b = ptr(at, 32)?;
        let n = q(cpu, b + 24)
            .checked_sub(0x60000000)
            .filter(|x| *x <= gpu.len() as u64)
            .ok_or("Bad GPU address")? as usize;
        Ok(gpu
            .get(n..n + 4 * u(cpu, b + 8) as usize)
            .ok_or("Truncated GPU buffer")?)
    };
    let drawable = ptr(24, 88)?;
    let lod = ptr(drawable + 80, 12)?;
    let models = ptr(lod, u16at(cpu, lod + 8) * 8)?;
    let mut tris = vec![];
    for i in 0..u16at(cpu, lod + 8) {
        let model = ptr(models + 8 * i, 20)?;
        let count = u16at(cpu, model + 16);
        let list = ptr(model + 8, count * 8)?;
        for j in 0..count {
            let g = ptr(list + j * 8, 72)?;
            let v = vertexblock::parse(buffer(g + 8)?, None)?.positions();
            let block = meshlets::parse(buffer(ptr(g + 64, 8)?)?)?;
            if tris.len() + block.tri_count as usize > 3_000_000 {
                return Err("Oversized arrival mesh".into());
            }
            if let Some(err) = meshlets::validate(&block, Some(v.len())).first() {
                return Err(err.clone().into());
            }
            for t in meshlets::triangles(&block)? {
                let tri = t.map(|i| v[i as usize]);
                if tri.iter().flatten().all(|x| x.abs() < 100.) {
                    tris.push(tri);
                }
            }
        }
    }
    let mut wheels = vec![];
    if !aircraft {
        let sk = ptr(drawable + 24, 110)?;
        let count = u16at(cpu, sk + 108);
        let table = ptr(sk + 40, 80 * count)?;
        let mut offsets = vec![[0.; 3]; count];
        for i in 0..count {
            let at = table + 80 * i;
            let parent = u16at(cpu, at + 70);
            let base = if parent < i { offsets[parent] } else { [0.; 3] };
            let p = [0, 1, 2].map(|k| base[k] + f32::from_bits(u(cpu, at + 16 + 4 * k)));
            offsets[i] = p;
            let name = ptr(at + 48, 9)?;
            if matches!(
                &cpu[name..name + 9],
                b"wheel_lf\0" | b"wheel_rf\0" | b"wheel_lr\0" | b"wheel_rr\0"
            ) && p.iter().all(|v| v.abs() < 10.)
            {
                wheels.push(p)
            }
        }
        if wheels.len() != 4 {
            wheels.clear()
        }
    }
    Ok((tris, wheels))
}

fn rotor_key(t: &Tri, i: usize) -> Option<[i32; 4]> {
    let a = t[i];
    let r = distance(a, t[(i + 1) % 3]);
    (r > 0.8 && (distance(a, t[(i + 2) % 3]) - r).abs() < 0.001)
        .then(|| [a[0], a[1], a[2], r].map(|v| (v * 1000.).round() as i32))
}
fn omit_rotors(tris: &mut Vec<Tri>) {
    let keys = |t: &Tri| [0, 1, 2].map(|i| rotor_key(t, i)).into_iter().flatten();
    let mut spokes = HashMap::new();
    for key in tris.iter().flat_map(keys) {
        *spokes.entry(key).or_insert(0) += 1;
    }
    tris.retain(|t| !keys(t).any(|key| spokes[&key] >= 12));
}
fn area([a, b, c]: &Tri) -> f64 {
    let x = [0, 1, 2].map(|k| b[k] - a[k]);
    let y = [0, 1, 2].map(|k| c[k] - a[k]);
    let cross = [(0, 1), (1, 2), (2, 0)].map(|(i, j)| x[i] * y[j] - y[i] * x[j]);
    distance(cross, [0.; 3]) as f64
}
fn skin(tris: &[Tri], rng: &mut Rng) -> Result<Vec<Point>> {
    // Stratified area-weighted samples, taking the nearest point from
    // each direction on a 35 cells/metre orthographic depth grid.
    let total = tris.iter().map(area).sum::<f64>();
    if total <= 0. {
        return Err("No visible vehicle geometry".into());
    }
    let mut depth = HashMap::new();
    let mut next = rng.unit() as f64;
    let mut end = 0.;
    for t in tris {
        end += area(t) * 850_000. / total;
        let [a, b, c] = *t;
        while next < end {
            next += 1.;
            let (u, v) = (rng.unit(), rng.unit());
            let p = [0, 1, 2]
                .map(|k| a[k] + (b[k] - a[k]) * u.min(v) + (c[k] - a[k]) * (1. - u.max(v)));
            let cell = p.map(|x| (x * 35.).floor() as i32);
            for k in 0..3 {
                let entry = depth
                    .entry((k, cell[(k + 1) % 3], cell[(k + 2) % 3]))
                    .or_insert([p, p]);
                if p[k] < entry[0][k] {
                    entry[0] = p
                }
                if p[k] > entry[1][k] {
                    entry[1] = p
                }
            }
        }
    }
    // Stable ordering independent of hash seeds, then thin dense areas.
    let mut visible: Vec<_> = depth.into_iter().collect();
    visible.sort_unstable_by_key(|v| v.0);
    let mut points: Vec<_> = visible.into_iter().flat_map(|(_, p)| p).collect();
    for i in (1..points.len()).rev() {
        points.swap(i, (rng.unit() * (i + 1) as f32) as usize)
    }
    let mut seen = HashSet::new();
    points.retain(|p| seen.insert(p.map(|x| (x / 0.042).floor() as i32)));
    Ok(points)
}
pub(super) fn layers(data: &[u8], aircraft: bool) -> Result<[Mesh; 3]> {
    let (mut tris, wheels) = read_mesh(data, aircraft)?;
    if aircraft {
        omit_rotors(&mut tris)
    }
    let mut rng = Rng(721);
    let points = skin(&tris, &mut rng)?;
    if points.len() < 3 {
        return Err("Insufficient vehicle surface".into());
    }
    let mut meshes = [Mesh::default(), Mesh::default(), Mesh::default()];
    for (i, &p) in points
        .iter()
        .take(if aircraft { 10500 } else { 6000 })
        .enumerate()
    {
        let r = if aircraft {
            rng.range(0.012, 0.034)
        } else {
            rng.range(0.006, 0.017)
        };
        let c = rng.unit();
        meshes[i % 3].crystal(
            p,
            r,
            r * rng.range(1., 1.5),
            if c < 0.47 {
                0
            } else if c < 0.92 {
                1
            } else {
                2
            },
        );
    }
    for (i, m) in meshes.iter_mut().enumerate() {
        for &wheel in &wheels {
            m.wheel(wheel, i)
        }
    }
    Ok(meshes)
}
