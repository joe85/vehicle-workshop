//! A vehicle archetype carries a second set of light positions, independent
//! of the drawable skeleton. Both copies of the registry need the same data.
use super::*;
type Point = [f32; 3];
pub(super) type Positions = BTreeMap<String, Point>;

const ROAD: &[&str] = &[
    "headlight_l",
    "headlight_r",
    "headlight_hi_l",
    "headlight_hi_r",
    "indicator_lf",
    "indicator_rf",
    "indicator_lr",
    "indicator_rr",
    "taillight_l",
    "taillight_r",
    "taillight_m",
    "brakelight_l",
    "brakelight_r",
    "brakelight_m",
    "reversinglight_l",
    "reversinglight_r",
];

fn valid(p: &Point) -> bool {
    p.iter().all(|v| v.is_finite() && v.abs() < 1000.) && p.iter().any(|x| x.abs() > 0.001)
}

// The two inner lamps are sometimes exported as extras. Keep the source
// names as well as the positions so the emitter meshes follow the same roles.
fn inner_pair(src: &Positions) -> Option<[&'static str; 2]> {
    let [mut left, mut right] = ["extralight_1", "extralight_2"];
    if src.get(left)?[0] > src.get(right)?[0] {
        std::mem::swap(&mut left, &mut right);
    }
    let adjacent = |p: Point, h: Point| {
        valid(&p)
            && p[0] * h[0] > 0.
            && p[0].abs() < h[0].abs()
            && (p[0] - h[0]).abs() < 0.28
            && (p[1] - h[1]).abs() < 0.15
            && (p[2] - h[2]).abs() < 0.08
    };
    ((src[left][0] + src[right][0]).abs() < 0.05
        && adjacent(src[left], *src.get("headlight_l")?)
        && adjacent(src[right], *src.get("headlight_r")?))
    .then_some([left, right])
}

pub(super) fn high_beams(
    src: &Positions,
    has: impl Fn(&str) -> bool,
) -> Option<rageconv::skeleton::derive::HighBeams> {
    let sides = ["l", "r"];
    if !sides.iter().all(|s| has(&format!("headlight_hi_{s}"))) {
        return None;
    }
    let extras = inner_pair(src);
    let mut beams = rageconv::skeleton::derive::HighBeams::default();
    for (i, side) in sides.iter().enumerate() {
        let hi = format!("headlight_hi_{side}");
        let low = src
            .get(&format!("headlight_{side}"))
            .or_else(|| src.get(&format!("headlight_{side}f")))?;
        if !valid(low) || low[0] * [-1., 1.][i] <= 0. {
            return None;
        }
        beams.glass[i] = has(&format!("{hi}_glass"));
        beams.points[i] = if let Some(p) = src.get(&hi).filter(|p| valid(p)) {
            *p
        } else if let Some(pair) = extras {
            beams.emitters[i] = Some(pair[i]);
            src[pair[i]]
        } else {
            *low
        };
    }
    Some(beams)
}

pub(super) fn resolve(mut src: Positions) -> Positions {
    src.retain(|_, p| valid(p));
    for side in ["l", "r"] {
        for (canonical, alias) in [
            ("brakelight", "breaklight"),
            ("reversinglight", "reversingslight"),
        ] {
            if let Some(p) = src.remove(&format!("{alias}_{side}")) {
                src.entry(format!("{canonical}_{side}")).or_insert(p);
            }
        }
    }
    src.retain(|name, _| {
        name == "interiorlight"
            || name.starts_with("platelight")
            || name.starts_with("marker_")
            || name.starts_with("foglight_")
            || name.starts_with("indicator_")
            || name.starts_with("headlight_")
            || name.starts_with("taillight_")
            || name.starts_with("brakelight_")
            || name.starts_with("reversinglight_")
    });
    src
}

// An absent entry is an older package. Re-register it unchanged until rebuilt.
pub(super) fn from_manifest(ini: &str) -> Result<Positions> {
    let Some(value) = ini
        .lines()
        .filter_map(|s| s.split_once('='))
        .find_map(|(k, v)| (k.trim() == "lamp_positions").then_some(v.trim()))
    else {
        return Ok(Positions::new());
    };
    let lamps: Positions = serde_json::from_str(value)?;
    if resolve(lamps.clone()) != lamps {
        return Err("Invalid vehicle lamp positions".into());
    }
    Ok(lamps)
}

// Existing slots only. A shared high/low beam or combined rear cluster
// should stay at its own side of the car if it has no separate joint.
fn targets(lamps: &Positions) -> HashMap<u32, Point> {
    let mut points: HashMap<_, _> = lamps.iter().map(|(name, p)| (j(name), *p)).collect();
    for side in ["l", "r"] {
        let lamp = |prefix: &str| lamps.get(&format!("{prefix}_{side}")).copied();
        let head = lamp("headlight").or_else(|| lamps.get(&format!("headlight_{side}f")).copied());
        let rear = lamp("taillight").or_else(|| lamp("brakelight"));
        let front_signal = lamps.get(&format!("indicator_{side}f")).copied();
        for (role, p) in [
            (format!("headlight_hi_{side}"), head),
            (format!("headlight_{side}"), head),
            (format!("headlight_{side}f"), head),
            (format!("indicator_{side}f"), head),
            (format!("indicator_{side}r"), rear),
            (format!("taillight_{side}"), rear),
            (format!("brakelight_{side}"), rear),
            (format!("reversinglight_{side}"), rear),
            (format!("marker_{side}s"), front_signal.or(head)),
            (format!("marker_{side}s1"), rear),
            (format!("foglight_{side}f"), head),
        ] {
            if let Some(p) = p {
                points.entry(j(&role)).or_insert(p);
            }
        }
    }
    if let Some(&p) = lamps.get("platelight") {
        points.entry(j("platelight1")).or_insert(p);
    }
    points
}

const BANK: usize = 272;
const ARCHETYPE: u32 = 0x35113883;

// Each bank begins with 16 control bytes followed by 16 records.
// Low 7 hash bits identify an occupied lane. The next bits select the bank.
// Each record names a contiguous range of (x,y,z,phase) samples.
fn relocate(
    points: &mut Vec<u8>,
    map: &mut Vec<u8>,
    lamps: &Positions,
    road: bool,
) -> Result<usize> {
    let banks = map.len() / BANK;
    if !banks.is_power_of_two() || banks * BANK != map.len() || points.len() % 16 != 0 {
        return Err("Invalid light table size".into());
    }
    let wanted = targets(lamps);
    let mut seen = HashSet::new();
    let mut entries = vec![];
    for (group, b) in map.chunks_exact(BANK).enumerate() {
        for (lane, row) in b[16..].chunks_exact(16).enumerate() {
            if b[lane] == 0x80 {
                continue;
            }
            let hash = u(row, 0);
            let first = u16at(row, 8);
            let count = u16at(row, 10);
            if b[lane] != (hash & 127) as u8
                || (hash as usize >> 7) & (banks - 1) != group
                || count == 0
                || first + count > points.len() / 16
                || !seen.insert(hash)
            {
                return Err("Invalid light sample range or key".into());
            }
            entries.push(<[u8; 16]>::try_from(row)?);
            let Some(&p) = wanted.get(&hash) else {
                continue;
            };
            let range = &mut points[first * 16..(first + count) * 16];
            // Translate multi-sample strips as a unit. Keep their spacing,
            // sample count and fourth component intact.
            for axis in 0..3 {
                let off = axis * 4;
                let center = range
                    .chunks_exact(16)
                    .map(|v| f32::from_bits(u(v, off)) as f64)
                    .sum::<f64>()
                    / count as f64;
                for sample in range.chunks_exact_mut(16) {
                    let delta = f32::from_bits(u(sample, off)) as f64 - center;
                    put(sample, off, ((p[axis] as f64 + delta) as f32).to_bits());
                }
            }
        }
    }
    let original = entries.len();
    if road {
        for &name in ROAD {
            let Some(&p) = lamps.get(name) else { continue };
            if !seen.insert(j(name)) {
                continue;
            }
            let mut row = [0; 16];
            put(&mut row, 0, j(name));
            row[8..10].copy_from_slice(&u16::try_from(points.len() / 16)?.to_le_bytes());
            row[10] = 1;
            for value in [p[0], p[1], p[2], 0.5] {
                points.extend(value.to_le_bytes());
            }
            entries.push(row);
        }
    }
    let added = entries.len() - original;
    if added > 0 {
        let mut size = banks;
        loop {
            let mut next = vec![0; size * BANK];
            for b in next.chunks_exact_mut(BANK) {
                b[..16].fill(0x80);
            }
            let fits = entries.iter().all(|e| {
                let hash = u(e, 0) as usize;
                let off = ((hash >> 7) & (size - 1)) * BANK;
                let Some(lane) = next[off..off + 16].iter().position(|&c| c == 128) else {
                    return false;
                };
                next[off + lane] = (hash & 127) as u8;
                let start = off + 16 + 16 * lane;
                next[start..start + 16].copy_from_slice(e);
                true
            });
            if fits {
                *map = next;
                break;
            }
            if size >= 16 {
                return Err("Too many vehicle lamp keys".into());
            }
            size *= 2;
        }
    }
    Ok(added)
}

pub(super) fn place(
    blocks: &mut [(u32, Vec<u8>)],
    base: usize,
    lamps: &Positions,
    road: bool,
) -> Result<()> {
    // Only touch the freshly appended private copies. Never follow a pointer
    // into the donor or another vehicle in the shared document.
    let arch = blocks.len() - 1;
    let (ty, row) = &blocks[arch];
    if *ty != ARCHETYPE || row.len() != 176 || arch <= base {
        return Err("Missing vehicle archetype".into());
    }
    let (pos, a) = loc(q(row, 120));
    let (keys, b) = loc(q(row, 168));
    if !(base < pos && pos < keys && keys < arch)
        || a != 0
        || b != 0
        || blocks[pos].0 != 0x34
        || blocks[pos].1.len() != u(row, 112) as usize * 16
        || blocks[keys].1.len() != u(row, 160) as usize * BANK
    {
        return Err("Unexpected vehicle light layout".into());
    }
    let (left, right) = blocks.split_at_mut(keys);
    let points = &mut left[pos].1;
    let map = &mut right[0].1;
    let added = relocate(points, map, lamps, road)?;
    if added == 0 {
        return Ok(());
    }
    let n = (points.len() / 16) as u32;
    let groups = (map.len() / BANK) as u32;
    let row = &mut blocks[arch].1;
    let total = u(row, 164) + added as u32;
    put(row, 112, n);
    put(row, 116, n);
    put(row, 160, groups);
    put(row, 164, total);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot<'a>(points: &'a [u8], map: &[u8], name: &str) -> &'a [u8] {
        let h = j(name);
        let off = ((h as usize >> 7) & (map.len() / BANK - 1)) * BANK;
        let b = &map[off..off + BANK];
        for k in 0..16 {
            let start = 16 + k * 16;
            if b[k] == (h & 127) as u8 && u(b, start) == h {
                let p = u16at(b, start + 8) * 16;
                return &points[p..p + 16 * u16at(b, start + 10)];
            }
        }
        panic!("missing lamp {name}")
    }

    #[test]
    fn high_beams_follow_donor_and_preserve_shared_and_authored_lamps() {
        let mut src = Positions::from([
            ("headlight_l".into(), [-0.6, 2., 0.4]),
            ("headlight_r".into(), [0.6, 2., 0.4]),
            ("extralight_1".into(), [0.44, 2.04, 0.41]),
            ("extralight_2".into(), [-0.44, 2.04, 0.41]),
        ]);
        assert!(high_beams(&src, |n| n == "headlight_hi_l").is_none());
        let pair = high_beams(&src, |_| true).unwrap();
        assert_eq!(pair.emitters, [Some("extralight_2"), Some("extralight_1")]);
        assert_eq!(pair.points[0], src["extralight_2"]);
        src.insert("headlight_hi_l".into(), [-0.5, 2., 0.4]);
        let pair = high_beams(&src, |_| true).unwrap();
        assert_eq!(pair.emitters, [None, Some("extralight_1")]);
        assert_eq!(pair.points[0], src["headlight_hi_l"]);
        src.remove("headlight_hi_l");
        src.get_mut("extralight_2").unwrap()[2] = 0.05;
        let shared = high_beams(&src, |n| !n.ends_with("_glass")).unwrap();
        assert_eq!(shared.glass, [false; 2]);
        assert_eq!(shared.emitters, [None; 2]);
        assert_eq!(shared.points, [src["headlight_l"], src["headlight_r"]]);
        src.remove("extralight_2");
        assert_eq!(high_beams(&src, |_| true).unwrap().emitters, [None; 2]);
    }

    #[test]
    #[ignore = "set BEAM_YFT and BEAM_DONOR for a car and a native dual-beam donor"]
    fn high_beam_mounts_survive_translation_and_match_emitters() -> Result<()> {
        use rageconv::gta6::from_v::{materials_and_geometry, PrepareOptions, SkeletonStage};
        use rageconv::skeleton::derive::{derive_with_lights, lamp_points, worlds_any};
        use rageconv::{geometry::vertexblock as vb, ir::ConversionReport, value::Value};
        let donor = vehicle::native(&fs::read(std::env::var_os("BEAM_DONOR").unwrap())?)?;
        let input = rageconv::gta5::read_yft(std::env::var_os("BEAM_YFT").unwrap())?;
        let d = &input.fragment.drawable;
        let rig = d.skeleton.as_ref().unwrap();
        let points = lamp_points(d, rig)?
            .into_iter()
            .map(|(n, p)| (n, p.map(|x| x as f32)))
            .collect();
        let pair = high_beams(&points, |n| donor.contains_key(n)).unwrap();
        let (out, _) = derive_with_lights(rig, "native", Some(d), None, None, Some(pair), &[])?;
        let translated = rageconv::skeleton::translate::translate_skeleton(&out, None, None)?;
        let bones = &translated.skeleton.bones;
        let worlds = worlds_any(bones)?;
        let mut expected = vec![];
        for (i, side) in ["l", "r"].into_iter().enumerate() {
            let name = format!("headlight_hi_{side}");
            let j = bones.iter().position(|b| b.name == name).unwrap();
            assert_eq!(bones[j].tag as u32, donor[&name].0);
            assert!((0..3).all(|k| (worlds[j][k][3] - pair.points[i][k] as f64).abs() < 1e-4));
            if pair.glass[i] {
                let glass = format!("{name}_glass");
                assert!(bones
                    .iter()
                    .any(|b| b.name == glass && b.parent == j as i64));
            }
            if pair.emitters[i].is_some() {
                expected.push(name);
            }
        }
        eprintln!("High beams {:?} at {:.3?}", pair.emitters, pair.points);
        if expected.is_empty() {
            return Ok(());
        }
        let mut isolated = d.clone();
        for m in &mut isolated.lods[0].as_mut().unwrap().models {
            m.geometries.retain(|g| {
                d.shaders[g.shader_index as usize].name.as_deref() == Some("vehicle_lightsemissive")
            });
        }
        let stage = SkeletonStage {
            bones: bones
                .iter()
                .map(|b| rageconv::ir::Bone {
                    name: b.name.clone(),
                    ..Default::default()
                })
                .collect(),
            skeleton: out,
            remap: translated.bone_remap.iter().map(|&i| i as i64).collect(),
            joint_limits: Value::None,
            derived_bones: Value::None,
        };
        let opt = PrepareOptions {
            high_beams: Some(pair),
            derived_bones: "native".into(),
            lods: Some(vec![0]),
            ..Default::default()
        };
        let (_, lods, _) = materials_and_geometry(
            &input,
            &isolated,
            &stage,
            &rageconv::materials::registry::ShaderRegistry::load()?,
            &opt,
            &mut ConversionReport::default(),
            &mut vec![],
        )?;
        let mut bound = HashSet::new();
        for g in lods
            .iter()
            .flatten()
            .flat_map(|l| &l.models)
            .flat_map(|m| &m.geometries)
        {
            let enc = g.encoded.as_ref().unwrap();
            let block = vb::parse(&enc.vertex_block, Some(&enc.declaration))?;
            if let Some(bi) = vb::to_vertexdata(&block)?.blend_indices {
                for i in 0..bi.size() {
                    bound.insert(bones[bi.get_int(i) as usize].name.clone());
                }
            }
        }
        for name in expected {
            assert!(bound.contains(&name), "{name} absent in {bound:?}");
        }
        Ok(())
    }

    #[test]
    fn aliases_and_shared_cluster_never_override_real_lamps() -> Result<()> {
        let p = [-0.75, -2., 0.6];
        let brake = [-0.45, -2., 0.6];
        let inputs = Positions::from([
            ("taillight_l".into(), p),
            ("brakelight_l".into(), brake),
            ("breaklight_l".into(), p),
            ("reversingslight_r".into(), [0.25, -2., 0.5]),
            ("brakelight_m".into(), [0.; 3]),
            ("chassis".into(), p),
        ]);
        let lamps = resolve(inputs);
        assert_eq!(lamps.len(), 3);
        let mapped = targets(&lamps);
        assert_eq!(mapped[&j("brakelight_l")], brake);
        assert_eq!(mapped[&j("indicator_lr")], p);
        assert_eq!(mapped[&j("reversinglight_r")], [0.25, -2., 0.5]);
        assert_eq!(
            from_manifest(&format!("[package]\nlamp_positions = {}", json!(lamps)))?,
            lamps
        );
        assert!(from_manifest("[package]\nroof = fixed")?.is_empty());
        assert!(from_manifest("lamp_positions = {\"brakelight_l\":[0,0,0]}").is_err());
        Ok(())
    }

    #[test]
    fn cabin_uses_only_existing_mount_samples_and_preserves_phase() -> Result<()> {
        let p = [0., 0.125, 1.];
        let lamps = resolve(Positions::from([
            ("interiorlight".into(), p),
            ("interiorlight_glass".into(), p),
            ("doorlight_lf".into(), p),
        ]));
        assert_eq!(lamps, Positions::from([("interiorlight".into(), p)]));
        assert_eq!(
            from_manifest(&format!("lamp_positions = {}", json!(lamps)))?,
            lamps
        );
        let mut map = vec![0; BANK];
        map[..16].fill(0x80);
        let mut data = vec![];
        assert_eq!(relocate(&mut data, &mut map, &lamps, true)?, 0);
        assert!(data.is_empty());
        let hash = j("interiorlight");
        assert_eq!(hash, 0x55b8ffb2);
        map[0] = (hash & 127) as u8;
        put(&mut map, 16, hash);
        map[26] = 2;
        data.extend(
            [0.25f32, -0.2, 0.6, 0.25, 0., -0.2, 0.6, 0.75]
                .into_iter()
                .flat_map(f32::to_le_bytes),
        );
        assert_eq!(relocate(&mut data, &mut map, &lamps, true)?, 0);
        assert_eq!(
            words(&data)
                .into_iter()
                .map(f32::from_bits)
                .collect::<Vec<_>>(),
            [0.125, 0.125, 1., 0.25, -0.125, 0.125, 1., 0.75]
        );
        Ok(())
    }

    #[test]
    fn preserve_strip_width_and_phase_and_add_missing_center() -> Result<()> {
        let mut map = vec![0; BANK];
        map[..16].fill(0x80);
        let h = j("taillight_l");
        map[0] = (h & 127) as u8;
        put(&mut map, 16, h);
        map[26] = 2;
        let mut data: Vec<_> = [-0.625f32, -2., 0.1, 0.25, -0.375, -2., 0.1, 0.75]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        let lamps = Positions::from([
            ("taillight_l".into(), [-0.75, -2.5, 0.5]),
            ("brakelight_m".into(), [0., -1.5, 0.8]),
        ]);
        assert_eq!(relocate(&mut data, &mut map, &lamps, true)?, 1);
        let strip = slot(&data, &map, "taillight_l");
        assert_eq!(
            words(strip)
                .into_iter()
                .map(f32::from_bits)
                .collect::<Vec<_>>(),
            [-0.875, -2.5, 0.5, 0.25, -0.625, -2.5, 0.5, 0.75]
        );
        let center = slot(&data, &map, "brakelight_m");
        assert_eq!(f32::from_bits(u(center, 8)), 0.8);
        let old = (data.clone(), map.clone());
        assert_eq!(relocate(&mut data, &mut map, &lamps, true)?, 0);
        assert_eq!((&data, &map), (&old.0, &old.1));
        map[26] = 80;
        assert!(relocate(&mut data, &mut map, &lamps, true).is_err());
        Ok(())
    }

    #[test]
    #[ignore = "set LAMP_YFT to a car with a parented center brake lamp"]
    fn center_light_uses_the_rear_emitter_even_with_an_origin_pivot() -> Result<()> {
        let source = rageconv::gta5::read_yft(std::env::var_os("LAMP_YFT").unwrap())?;
        let d = &source.fragment.drawable;
        let rig = d.skeleton.as_ref().unwrap();
        let (derived, _) =
            rageconv::skeleton::derive::derive_skeleton(rig, "native", Some(d), None)?;
        let positions = rageconv::skeleton::derive::lamp_positions(d, &derived)?;
        let data = rageconv::value::Value::Dict(positions);
        let lamps = resolve(serde_json::from_str(&rageconv::pyjson::dumps(
            &data,
            Some(1),
        ))?);
        let center = lamps["brakelight_m"];
        assert!(center[0].abs() < 0.1 && center[1] < -0.25);
        for side in ["l", "r"] {
            let sign = if side == "l" { -1. } else { 1. };
            for kind in ["taillight", "brakelight", "reversinglight", "headlight"] {
                let name = format!("{kind}_{side}");
                assert!(lamps.get(&name).is_some_and(|p| p[0] * sign > 0.), "{name}");
            }
        }
        eprintln!("Vehicle space {}", json!(lamps));
        Ok(())
    }

    #[test]
    #[ignore = "requires WORKSHOP_REFERENCE_DIR, only reads native registry data"]
    fn lamp_tables_round_trip_in_both_document_layouts() -> Result<()> {
        let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
        let mut shared = Doc::stock(fs::read(vi.join(MASTER))?)?;
        let road: Positions = ROAD
            .iter()
            .enumerate()
            .map(|(i, n)| (n.to_string(), [0.3, 1.8, 0.1 + i as f32 / 20.]))
            .collect();
        let mut checked = 0;
        for (name, layout) in layouts() {
            let mut lamps = road.clone();
            if layout.group.starts_with("cars_") {
                let dir = vi.join("native").join(&layout.group);
                let body = [
                    dir.join(format!("{name}.zft")),
                    dir.join(format!("hash_{:016x}.zft", h(&name))),
                ]
                .into_iter()
                .find(|p| p.is_file())
                .unwrap();
                if vehicle::native(&fs::read(body)?)?.contains_key("interiorlight") {
                    lamps.insert("interiorlight".into(), [0., 0.125, 1.]);
                }
            }
            let raw = fs::read(vi.join(&layout.registry))?;
            let mut local = Doc::new(
                fs::read(vi.join(&layout.identity))?,
                layout.root,
                layout.used,
            )?;
            let previous = shared.blocks.len();
            let mut tables = vec![];
            for doc in [&mut local, &mut shared] {
                doc.registry(&layout, &name, &raw, &lamps)?;
                let b = &doc.blocks;
                let row = &b.last().unwrap().1;
                let positions = &b[loc(q(row, 120)).0].1;
                let keys = &b[loc(q(row, 168)).0].1;
                assert_eq!(u(row, 112) as usize, positions.len() / 16);
                assert_eq!(
                    u(row, 164) as usize,
                    keys.chunks_exact(BANK)
                        .flat_map(|x| &x[..16])
                        .filter(|&&v| v != 128)
                        .count()
                );
                if layout.group.starts_with("cars_")
                    || matches!(layout.group.as_str(), "motorbikes" | "trucks")
                {
                    for (name, p) in &lamps {
                        let bytes = slot(positions, keys, name);
                        for axis in 0..3 {
                            let avg = bytes
                                .chunks_exact(16)
                                .map(|a| f32::from_bits(u(a, axis * 4)))
                                .sum::<f32>()
                                / (bytes.len() / 16) as f32;
                            assert!((avg - p[axis]).abs() < 1e-5, "{name}");
                        }
                    }
                }
                tables.push((positions.clone(), keys.clone()));
            }
            assert_eq!(tables[0], tables[1]);
            local.flush();
            let reopened = Doc::new(local.data, layout.root, 0)?;
            assert!(reopened.blocks == local.blocks, "private registry {name}");
            assert_eq!(shared.blocks.len() - previous, layout.blocks.len());
            checked += 1;
        }
        shared.flush();
        let reopened = Doc::new(shared.data, 68, 0)?;
        assert!(reopened.blocks == shared.blocks, "shared registry");
        eprintln!("Verified {checked} registry layouts");
        Ok(())
    }
}
