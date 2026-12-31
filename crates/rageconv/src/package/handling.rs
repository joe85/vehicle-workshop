//! 1.0.2.1 vehiclehandling PSIN pools. Clone only affected components.
use super::*;
pub const CATALOG: &str = "vehiclehandling.zmt";
pub const GROUND: &str = "rvr-ground.txt";
pub const FLIGHT: &str = "rvr-vtol.txt";
const NORMAL: &str = "HANDLING_TYPE_FLYING";
const VERTICAL: &str = "HANDLING_TYPE_VERTICAL_FLYING";
const TILT_ENGINES: u32 = 0x5f4991ed;
const JET_NOZZLES: u32 = 0x7e3bac72;
pub mod tuning;
use tuning::Tune;
// GTA V stores opening angles in degrees per flight mode. The pinned
// 1.0.2.1 catalog stores radians in a separate, shared gear component.
const GEAR_DOORS: [(&str, usize); 4] = [
    ("fGearDoorFrontOpen", 40),
    ("fGearDoorRearOpen", 44),
    ("fGearDoorRearOpen2", 48),
    ("fGearDoorRearMOpen", 52),
];
const AIR: [(&str, usize); 20] = [
    ("fThrust", 0),
    ("fThrustFallOff", 4),
    ("fThrustVectoring", 12),
    ("fYawMult", 16),
    ("fYawStabilise", 20),
    ("fSideSlipMult", 24),
    ("fRollMult", 28),
    ("fRollStabilise", 32),
    ("fPitchMult", 36),
    ("fPitchStabilise", 40),
    ("fFormLiftMult", 44),
    ("fAttackLiftMult", 48),
    ("fAttackDiveMult", 52),
    ("fGearDownDragV", 56),
    ("fGearDownLiftMult", 60),
    ("fWindMult", 64),
    ("fMoveRes", 72),
    ("fBodyDamageControlEffectMult", 112),
    ("vecTurnRes", 80),
    ("vecSpeedRes", 96),
];
fn number(node: roxmltree::Node, key: &str) -> Option<f64> {
    node.attribute(key)?
        .parse::<f64>()
        .ok()
        .filter(|x| x.is_finite())
}
pub(super) fn ai_path(vi: &Path, t: &str) -> PathBuf {
    vi.join(format!(
        "native/metadata/hash_{:016x}.zmt",
        h(&format!("{t}/handlinginfo"))
    ))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Other,
    Car,
    HydraulicCar,
}

pub(super) fn create(
    vi: &Path,
    source: &Path,
    folder: &Path,
    t: &str,
    name: &str,
    id: &str,
    kind: Kind,
    tune: &Tune,
) -> Result<Option<Vec<u8>>> {
    let ai = ai_path(vi, t);
    if !ai.is_file() {
        if !tune.is_empty() {
            return Err("Missing native handling information".into());
        }
        return Ok(None);
    }
    let base = name.strip_suffix("_gta5").unwrap_or(name);
    let mut ground = tuning::profile(source, base, id, kind)?.values;
    if kind == Kind::HydraulicCar {
        ground.insert("__hydraulics".into(), 1.0);
    }
    tuning::validate(tune)?;
    ground.extend(tune.clone());
    if ground.is_empty() {
        return Ok(None);
    }
    let mut raw = fs::read(ai)?;
    rekey_ai(&mut raw, t, name)?;
    fs::write(folder.join(GROUND), serde_json::to_vec(&ground)?)?;
    Ok(Some(loose(3, raw, &[])))
}

/// Only a vehicle with thrust in both modes can switch between them.
pub(super) fn both_flight_modes(modes: &Value) -> bool {
    [NORMAL, VERTICAL].iter().all(|k| modes[k]["fThrust"].is_array())
}

pub(super) fn flight(source: &Path, folder: &Path, id: &str) -> Result<()> {
    if id.is_empty() || !source.join("handling.meta").is_file() {
        return Ok(());
    }
    let xml = fs::read_to_string(source.join("handling.meta"))?;
    // Ordinary planes inherit stock handling even if their other metadata is malformed.
    if !xml.contains(VERTICAL) {
        return Ok(());
    }
    let xml = rageconv::gta5::meta_xml(&xml);
    let doc = roxmltree::Document::parse(&xml)?;
    let mut items = doc
        .descendants()
        .filter(|n| n.has_tag_name("Item") && text(*n, "handlingName").eq_ignore_ascii_case(id));
    let Some(row) = items.next() else {
        return Ok(());
    };
    if items.next().is_some() {
        return Err("Ambiguous handling ID".into());
    }

    let mut modes = json!({});
    for mode in row
        .descendants()
        .filter(|n| n.attribute("type") == Some("CFlyingHandlingData"))
    {
        let key = text(mode, "handlingType");
        if !matches!(key, NORMAL | VERTICAL) {
            continue;
        }
        if modes.get(key).is_some() {
            return Err("Duplicate flight mode".into());
        }
        for (field, _) in AIR.into_iter().chain(GEAR_DOORS) {
            if let Some(ch) = mode.children().find(|n| n.has_tag_name(field)) {
                let keys: &[&str] = if field.starts_with("vec") {
                    &["x", "y", "z"]
                } else {
                    &["value"]
                };
                let values: Vec<_> = keys.iter().filter_map(|k| number(ch, k)).collect();
                if values.len() == keys.len() {
                    modes[key][field] = json!(values)
                }
            }
        }
    }
    if both_flight_modes(&modes) {
        fs::write(folder.join(FLIGHT), serde_json::to_vec(&modes)?)?
    }
    Ok(())
}

// CAIHandlingInfo.Name is a model hash. The map inside that record is
// indexed independently by 32-bit handling IDs, and can have other entries.
fn ai_layout(data: &[u8]) -> Result<(usize, usize)> {
    let offset = |at: usize| -> Result<usize> {
        let p = data.get(at..at + 8).ok_or("Truncated AI pointer")?;
        Ok(u64::from_le_bytes(p.try_into()?)
            .checked_sub(0x50000000)
            .filter(|v| *v < data.len() as u64)
            .ok_or("Invalid AI pointer")? as usize)
    };
    let table = offset(56)?;
    let count = u16at(data.get(..78).ok_or("Truncated AI header")?, 76);
    let entries = data
        .get(table..table + 16 * count)
        .ok_or("Invalid AI blocks")?;
    let mut records = entries
        .chunks_exact(16)
        .enumerate()
        .filter(|(_, b)| u(b, 0) == 0xb027d799);
    let (i, block) = records.next().ok_or("Missing CAIHandlingInfo")?;
    if records.next().is_some() || u(block, 4) != 32 {
        return Err("Unexpected CAIHandlingInfo layout".into());
    }
    let row = offset(table + 16 * i + 8)?;
    let r = data.get(row..row + 32).ok_or("Truncated CAIHandlingInfo")?;
    let (pool, at) = loc(q(r, 24));
    if u(r, 16) != 2 || pool == 0 || pool > count {
        return Err("Invalid AI map".into());
    }
    let entry = table + (pool - 1) * 16;
    let base = offset(entry + 8)? + at;
    if at + 1056 > u(data, entry + 4) as usize || base + 1056 > data.len() {
        return Err("Truncated AI map".into());
    }
    Ok((row, base))
}

fn ai_slot(raw: &[u8], base: usize, key: u32) -> Option<(usize, usize)> {
    let group = base + ((key as usize >> 7) & 1) * 528;
    (0..16)
        .map(|i| (group + i, group + 16 + 32 * i))
        .find(|&(ctrl, pos)| raw[ctrl] == (key & 127) as u8 && u(raw, pos) == key)
}

pub fn verify_ai(raw: &[u8], name: &str) -> Result<()> {
    let (row, base) = ai_layout(raw)?;
    if q(raw, row + 8) != h(name) || ai_slot(raw, base, j(name)).is_none() {
        return Err(format!("Private AI handling identity mismatch for {name}").into());
    }
    Ok(())
}

fn rekey_ai(raw: &mut [u8], t: &str, name: &str) -> Result<()> {
    let (row, base) = ai_layout(raw)?;
    let old = donors::CARS.get(t).map_or_else(|| j(t), |p| p.ai);
    let key = j(name);
    if q(raw, row + 8) != h(t) || ai_slot(raw, base, key).is_some() {
        return Err("Unexpected AI owner or duplicate key".into());
    }
    let (ctrl, at) = ai_slot(raw, base, old).ok_or("Missing AI handling key")?;
    let dest = base + ((key as usize >> 7) & 1) * 528;
    let free = (0..16)
        .find(|&i| dest + i == ctrl || raw[dest + i] >= 128)
        .ok_or("Full handling map")?;
    let slot = raw[at..at + 32].to_vec();
    raw[ctrl] = 128;
    raw[at..at + 32].fill(0);
    raw[dest + free] = (key & 127) as u8;
    let target = dest + 16 + free * 32;
    raw[target..target + 32].copy_from_slice(&slot);
    put(raw, target, key);
    set(raw, row + 8, h(name));
    verify_ai(raw, name)
}
type Pools = Vec<Vec<u8>>;
fn read(p: &Pools, r: u64, n: usize) -> Vec<u8> {
    let (i, a) = loc(r);
    p[i][a..a + n].to_vec()
}
fn refs(p: &Pools, r: u64, n: usize) -> Vec<u64> {
    read(p, r, n * 8).chunks_exact(8).map(|b| q(b, 0)).collect()
}
fn push(p: &mut Pools, i: usize, bytes: &[u8], align: usize) -> u64 {
    let a = p[i].len().next_multiple_of(align);
    p[i].resize(a, 0);
    p[i].extend(bytes);
    ((a as u64) << 20) | i as u64
}
fn vector(p: &mut Pools, refs: &[u64]) -> u64 {
    push(
        p,
        7,
        &refs
            .iter()
            .flat_map(|r| r.to_le_bytes())
            .collect::<Vec<_>>(),
        8,
    )
}
fn components(p: &Pools, head: &[u8]) -> Vec<u64> {
    refs(p, q(head, 24), u(head, 16) as usize)
}
fn catalog(vi: &Path) -> Result<(Vec<u8>, Pools, usize)> {
    const START: usize = 16 * 121;
    let raw = fs::read(vi.join(CATALOG))?;
    if digest(&raw) != "4d7adac9aba0ed0e68e7f182caefe062a41176b8456ab84312cb376aaef8becd" {
        return Err("Handling catalog version mismatch".into());
    }
    let mut pos = START;
    let mut p = vec![vec![]];
    for i in 0..120 {
        let n = u(&raw, 12 + 16 * i) as usize;
        p.push(raw[pos..pos + n].to_vec());
        pos = (pos + n).next_multiple_of(16)
    }
    Ok((raw, p, pos))
}
fn apply_gear_doors(p: &mut Pools, links: &mut [u64], modes: &Value) {
    const GEAR: usize = 1;
    let Some(link) = links.iter_mut().find(|r| loc(**r).0 == GEAR) else {
        // Fixed-gear donors have no gear mechanism to configure.
        return;
    };
    let mut gear = read(p, *link, 72);
    let mut changed = false;
    for (field, offset) in GEAR_DOORS {
        // Both modes drive the same doors. Prefer the forward setting.
        let degrees = [NORMAL, VERTICAL].into_iter().find_map(|mode| {
            modes[mode][field][0].as_f64().filter(|v| v.abs() <= 180.0)
        });
        if let Some(angle) = degrees {
            let bits = (angle as f32).to_radians().to_bits();
            changed |= u(&gear, offset) != bits;
            put(&mut gear, offset, bits);
        }
    }
    if changed {
        *link = push(p, GEAR, &gear, 8);
    }
}

// The two vertical components in 1.0.2.1 differ in more than just thrust.
// One tilts engine_l/r and has no jet outlets. The other tilts nozzles_f/r
// and routes thrust effects to exhaust through exhaust_4. Imported twin props
// use the latter hinge names even though the engines are propeller driven.
fn vertical_component(p: &Pools, ids: &HashMap<u32, u64>, twin_prop: bool) -> Result<Vec<u8>> {
    let component = |key| -> Result<Vec<u8>> {
        let head = *ids.get(&key).ok_or("Missing VTOL handling donor")?;
        let link = components(p, &read(p, head, 72))
            .into_iter()
            .find(|&r| loc(r).0 == 59)
            .ok_or("Missing vertical flight component")?;
        Ok(read(p, link, 192))
    };
    let jet = component(JET_NOZZLES)?;
    if !twin_prop {
        return Ok(jet);
    }
    let mut tilt = component(TILT_ENGINES)?;
    tilt[16..32].copy_from_slice(&jet[16..32]);
    Ok(tilt)
}

pub fn extend(
    vi: &Path,
    models: &BTreeMap<String, String>,
    ground: &BTreeMap<String, Value>,
    flights: &BTreeMap<String, Value>,
) -> Result<Vec<u8>> {
    let start = 16 * 121;
    let (raw, mut p, pos) = catalog(vi)?;
    let mut heads = refs(&p, q(&p[62], 0), u16at(&p[62], 8));
    let mut ids: HashMap<u32, u64> = heads.iter().map(|&r| (u(&read(&p, r, 72), 8), r)).collect();
    for (air, values) in [(true, flights), (false, ground)] {
        for (name, params) in values {
            let key = j(name);
            if key == 0 || ids.contains_key(&key) {
                return Err("Handling key collision".into());
            }
            let mut head = read(
                &p,
                *ids.get(&donors::handling_key(&models[name])).ok_or("Missing handling donor")?,
                72,
            );
            let mut links = components(&p, &head);
            if air {
                apply_gear_doors(&mut p, &mut links, params);
                for (mode, pool, base, len) in [(NORMAL, 3, 192, 352), (VERTICAL, 59, 32, 192)] {
                    let (replace, mut data) = if pool == 3 {
                        let idx = links
                            .iter()
                            .position(|&r| loc(r).0 == pool)
                            .ok_or("Missing flight component")?;
                        (Some(idx), read(&p, links[idx], len))
                    } else {
                        // select() reserves this donor for twin propeller planes.
                        let twin_prop = models[name] == "216cstreamer";
                        (None, vertical_component(&p, &ids, twin_prop)?)
                    };
                    for (field, o) in AIR {
                        if let Some(v) = params[mode][field].as_array() {
                            let n = if field.starts_with("vec") { 3 } else { 1 };
                            if v.len() != n {
                                return Err("Bad flight vector".into());
                            }
                            for i in 0..if n == 3 { 4 } else { 1 } {
                                put(
                                    &mut data,
                                    base + o + 4 * i,
                                    (v[i % n].as_f64().ok_or("Invalid flight setting")? as f32)
                                        .to_bits(),
                                )
                            }
                        }
                    }
                    let r = push(&mut p, pool, &data, 16);
                    if let Some(idx) = replace {
                        links[idx] = r
                    } else {
                        links.push(r)
                    }
                }
            } else {
                tuning::apply(&mut p, &mut links, params)?;
            }
            put(&mut head, 8, key);
            put(&mut head, 16, links.len() as u32);
            put(&mut head, 20, links.len() as u32);
            set(&mut head, 24, vector(&mut p, &links));
            let new = push(&mut p, 79, &head, 8);
            heads.push(new);
            ids.insert(key, new);
        }
    }
    let r = vector(&mut p, &heads);
    set(&mut p[62], 0, r);
    put(&mut p[62], 8, heads.len() as u32 * 65537);
    let mut out = raw[..start].to_vec();
    for (i, b) in p.iter().skip(1).enumerate() {
        put(&mut out, 12 + 16 * i, b.len() as u32);
        out.extend(b);
        out.resize(out.len().next_multiple_of(16), b'p')
    }
    let end = out.len() as u32;
    out[4..8].copy_from_slice(&end.to_be_bytes());
    out.extend(&raw[pos..]);
    finish_psin(&mut out);
    Ok(out)
}

pub(super) use crate::psin::finish_psin;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flight_requires_both_modes_on_the_selected_handling_id() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let mode = |kind, thrust| format!(
            r#"<Item type="CFlyingHandlingData"><handlingType>{kind}</handlingType><fThrust value="{thrust}"/></Item>"#
        );
        let forward = mode(NORMAL, 0.9);
        let hover = mode(VERTICAL, 1.3);
        fs::write(dir.join("handling.meta"), format!(
            "<root><Item><handlingName>JET</handlingName>{forward}</Item>\
             <Item><handlingName>OTHER</handlingName>{hover}</Item>\
             <Item><handlingName>DUAL</handlingName>{hover}{forward}</Item></root>"
        ))?;
        for id in ["jet", "other", "missing"] {
            flight(dir, dir, id)?;
            assert!(!dir.join(FLIGHT).exists());
        }
        flight(dir, dir, "dual")?;
        let modes = read_json(&dir.join(FLIGHT))?;
        assert_eq!(modes[NORMAL]["fThrust"], json!([0.9]));
        assert_eq!(modes[VERTICAL]["fThrust"], json!([1.3]));
        Ok(())
    }

    #[test]
    fn gear_doors_use_private_radians_and_preserve_other_fields() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        fs::write(dir.join("handling.meta"), r#"
            <Item><handlingName>TEST</handlingName>
              <Item type="CFlyingHandlingData">
                <handlingType>HANDLING_TYPE_FLYING</handlingType>
                <fThrust value="0.9"/><fGearDoorFrontOpen value="12"/>
                <fGearDoorRearOpen value="-90"/><fGearDoorRearMOpen value="999"/>
              </Item>
              <Item type="CFlyingHandlingData">
                <handlingType>HANDLING_TYPE_VERTICAL_FLYING</handlingType>
                <fThrust value="1.3"/><fGearDoorFrontOpen value="90"/>
                <fGearDoorRearOpen2 value="0"/>
              </Item>
            </Item>"#)?;
        flight(dir, dir, "TEST")?;
        let modes = read_json(&dir.join(FLIGHT))?;
        let mut pools = vec![vec![], vec![0x55; 72]];
        let mut expected = pools[1].clone();
        let mut links = [3, 1, 59];
        apply_gear_doors(&mut pools, &mut links, &json!({}));
        apply_gear_doors(&mut pools, &mut [3, 59], &modes);
        assert_eq!(pools[1].len(), 72);
        apply_gear_doors(&mut pools, &mut links, &modes);
        assert_eq!(links, [3, (72 << 20) | 1, 59]);
        assert_eq!(&pools[1][..72], expected);
        put(&mut expected, 40, 12_f32.to_radians().to_bits());
        put(&mut expected, 44, (-std::f32::consts::FRAC_PI_2).to_bits());
        put(&mut expected, 48, 0);
        assert_eq!(read(&pools, links[1], 72), expected);
        Ok(())
    }

    #[test]
    fn invalid_ai_blocks_return_an_error() {
        for data in [&[][..], &[0; 80], &[255; 1024]] {
            assert!(ai_layout(data).is_err());
        }
    }

    #[test]
    fn vertical_profiles_share_only_the_hinge_list() -> Result<()> {
        let mut p = vec![vec![]; 80];
        let mut ids = HashMap::new();
        for (key, value) in [(JET_NOZZLES, 1), (TILT_ENGINES, 2)] {
            let link = push(&mut p, 59, &[value; 192], 16);
            let mut head = [0; 72];
            put(&mut head, 16, 1);
            set(&mut head, 24, vector(&mut p, &[link]));
            ids.insert(key, push(&mut p, 79, &head, 8));
        }
        let mut expected = [2; 192];
        expected[16..32].fill(1);
        assert_eq!(vertical_component(&p, &ids, true)?, expected);
        ids.remove(&TILT_ENGINES);
        assert_eq!(vertical_component(&p, &ids, false)?, [1; 192]);
        assert!(vertical_component(&p, &ids, true).is_err());
        Ok(())
    }

    fn pool(raw: &[u8]) -> Pools {
        let mut p = vec![vec![]];
        let mut pos = 16 * 121;
        for i in 0..120 {
            let end = pos + u(raw, 12 + 16 * i) as usize;
            p.push(raw[pos..end].to_vec());
            pos = end.next_multiple_of(16);
        }
        p
    }

    fn component(p: &Pools, key: u32, kind: usize, size: usize) -> Vec<u8> {
        let head = refs(p, q(&p[62], 0), u16at(&p[62], 8))
            .into_iter()
            .map(|r| read(p, r, 72))
            .find(|row| u(row, 8) == key)
            .unwrap();
        let links: Vec<_> = components(p, &head).into_iter().filter(|&r| loc(r).0 == kind).collect();
        assert_eq!(links.len(), 1);
        read(p, links[0], size)
    }

    #[test]
    #[ignore = "requires WORKSHOP_REFERENCE_DIR"]
    fn vtol_twin_props_keep_hinges_without_jet_outlets() -> Result<()> {
        let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
        let models = BTreeMap::from([
            ("prop_test_gta5".to_owned(), "216cstreamer".to_owned()),
            ("jet_test_gta5".to_owned(), "lazer".to_owned()),
        ]);
        let modes = json!({(NORMAL): {"fThrust": [0.9]}, (VERTICAL): {"fThrust": [1.3]}});
        let flights = models.keys().map(|k| (k.clone(), modes.clone())).collect();
        let stock = pool(&fs::read(vi.join(CATALOG))?);
        let out = pool(&extend(&vi, &models, &BTreeMap::new(), &flights)?);
        let vertical = |p: &Pools, key| component(p, key, 59, 192);
        let jet = vertical(&stock, JET_NOZZLES);
        let mut prop = vertical(&stock, TILT_ENGINES);
        assert_eq!(vertical(&out, JET_NOZZLES), jet);
        assert_eq!(vertical(&out, TILT_ENGINES), prop);
        assert_eq!(u16at(&jet, 176), 4);
        assert_eq!(&prop[168..184], &[0; 16]);
        prop[16..32].copy_from_slice(&jet[16..32]);
        for (key, mut expected) in [(j("prop_test_gta5"), prop), (j("jet_test_gta5"), jet)] {
            put(&mut expected, 32, 1.3_f32.to_bits());
            assert_eq!(vertical(&out, key), expected);
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires WORKSHOP_REFERENCE_DIR"]
    fn drive_bias_changes_only_the_private_driving_component() -> Result<()> {
        let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let name = "drive_test_gta5";
        let donor = "banshee";
        let models = BTreeMap::from([(name.to_owned(), donor.to_owned())]);
        let stock = fs::read(vi.join(CATALOG))?;
        let driving = |p: &Pools, model: &str| component(p, j(model), 86, 528);
        let original = driving(&pool(&stock), donor);
        for bias in [0.0_f32, 0.375, 1.0, -0.1, 1.1] {
            fs::write(
                dir.join("handling.meta"),
                format!(
                    r#"<Item><handlingName>TEST</handlingName><fDriveBiasFront value="{bias}"/></Item>"#
                ),
            )?;
            let created = create(&vi, dir, dir, donor, name, "test", Kind::Car, &Tune::new())?;
            if !(0.0..=1.0).contains(&bias) {
                assert!(created.is_none());
                continue;
            }
            assert!(created.is_some());
            let ground = BTreeMap::from([(name.to_owned(), read_json(&dir.join(GROUND))?)]);
            let out = pool(&extend(&vi, &models, &ground, &BTreeMap::new())?);
            assert_eq!(driving(&out, donor), original);
            let mut expected = original.clone();
            put(&mut expected, 96, bias.to_bits());
            assert_eq!(driving(&out, name), expected);
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires WORKSHOP_REFERENCE_DIR"]
    fn flight_family_roundtrip() -> Result<()> {
        let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
        let stock = Doc::stock(fs::read(vi.join(MASTER))?)?;
        let mut tested = HashSet::new();
        for (donor, layout) in layouts() {
            if !stock.model(&donor).is_some_and(|(_, row)| u(row, 560) == vehicle::PLANE) {
                continue;
            }
            for rekey in [false, true] {
                let name = "test_vtol_gta5";
                let mut doc = Doc::stock(fs::read(vi.join(MASTER))?)?;
                register(&mut doc, &vi, name, &donor, &layout, true, rekey, &Default::default())?;
                doc.flush();
                let out = Doc::new(doc.data, 68, 0)?;
                assert_eq!(u(out.model(&donor).unwrap().1, 172), j(&donor));
                assert_eq!(u(out.model(name).unwrap().1, 172), j(name));
                assert_eq!(family::verify_links(&out, &donor, name).is_ok(), rekey, "{donor}");
            }
            tested.insert(donor);
        }
        assert!(tested.contains("216cstreamer") && tested.contains("lazer"));
        Ok(())
    }

    #[test]
    #[ignore = "requires WORKSHOP_REFERENCE_DIR"]
    fn private_handling_roundtrip() -> Result<()> {
        let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
        let mut doc = Doc::stock(fs::read(vi.join(MASTER))?)?;
        let mut tested = 0;
        for (t, layout) in layouts() {
            let file = vi.join(format!(
                "native/metadata/hash_{:016x}.zmt",
                h(&format!("{t}/handlinginfo"))
            ));
            if !file.exists() {
                continue;
            }
            let name = format!("private_{t}_gta5");
            let mut ai = fs::read(file)?;
            assert!(verify_ai(&ai, &name).is_err());
            let (row, base) = ai_layout(&ai)?;
            let before = ai.clone();
            rekey_ai(&mut ai, &t, &name)?;
            verify_ai(&ai, &name)?;
            assert_eq!(u(&ai, row + 20), u(&before, row + 20));
            let mut changed = 0;
            for group in [base, base + 528] {
                for i in 0..16 {
                    if before[group + i] >= 128 {
                        continue;
                    }
                    let at = group + 16 + i * 32;
                    let key = u(&before, at);
                    let new = ai_slot(&ai, base, key).unwrap_or_else(|| {
                        changed += 1;
                        ai_slot(&ai, base, j(&name)).unwrap()
                    });
                    assert_eq!(&ai[new.1 + 4..new.1 + 32], &before[at + 4..at + 32]);
                }
            }
            assert_eq!(changed, 1);
            register(
                &mut doc,
                &vi,
                &name,
                &t,
                &layout,
                true,
                true,
                &Default::default(),
            )?;
            doc.flush();
            // Reopen serialized blocks so the assertions also cover relocation.
            let mut out = Doc::new(doc.data.clone(), 68, 0)?;
            family::verify_private(&out, &t, &name)?;
            let m = out.model(&name).unwrap().1;
            assert_eq!(u(m, 172), j(&name));
            let deps = out.ids(m, 64);
            for suffix in ["vehicleinfostr", "handlinginfo"] {
                assert!(
                    deps.contains(&j(&format!("{name}_{suffix}"))),
                    "{t} {suffix}"
                );
            }
            let group = out
                .rows(0x78814510, 208)
                .find(|(_, r)| q(r, 24) == h(&name))
                .unwrap()
                .1;
            for (ty, size, parent, offset) in [(0xfc1c7000, 240, 12, 16), (0x51019114, 144, 16, 20)]
            {
                let rows: Vec<_> = out
                    .rows(ty, size)
                    .filter(|(_, r)| u(r, parent) == u(group, 8))
                    .collect();
                assert!(!rows.is_empty(), "{t}");
                assert!(rows.iter().all(|(_, r)| u(r, offset) != j(&t)), "{t}");
            }
            let parent = u(group, 8);
            let profile = out
                .blocks
                .iter_mut()
                .filter(|(ty, _)| *ty == 0x51019114)
                .flat_map(|(_, b)| b.chunks_exact_mut(144))
                .find(|r| u(r, 16) == parent)
                .unwrap();
            put(profile, 20, j(&t));
            assert!(family::verify_private(&out, &t, &name).is_err());
            tested += 1;
        }
        assert_eq!(tested, 15);
        Ok(())
    }
}
