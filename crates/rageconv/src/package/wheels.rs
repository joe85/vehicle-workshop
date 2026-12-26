//! Preserve private wheel resources when regenerating a Workshop collection.
use super::*;
use rageconv::convert::wheels::{CYLINDER_SOURCE, DISC_SOURCE};

// Generation, registration and reinstalling older packages follow the same policy.
// `false` gives every vehicle its donor's wheels.
pub(super) const CUSTOM_WHEELS: bool = true;

/// Optional per-car choice beside the import, so that it survives rebuilding and tuning.
pub(super) const CHOICE: &str = "workshop-wheels.json";

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Wheels {
    /// Convert the wheels of the car itself.
    #[default]
    Own,
    /// Keep the donor's wheels, for a car whose own wheels convert badly.
    Stock,
}

/// Reads `{"wheels": "stock"}` from the import folder.
pub(super) fn choice(source: &Path) -> Result<Wheels> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct File {
        wheels: Wheels,
    }
    let path = source.join(CHOICE);
    if !path.try_exists()? {
        return Ok(Wheels::default());
    }
    install::plain(&path)?;
    let file: File =
        serde_json::from_slice(&fs::read(path)?).map_err(|e| format!("{CHOICE}: {e}"))?;
    Ok(file.wheels)
}

#[test]
fn a_car_can_keep_the_stock_wheels() -> Result<()> {
    let dir = tempfile::tempdir()?;
    assert_eq!(choice(dir.path())?, Wheels::Own);
    let write = |text: &str| fs::write(dir.path().join(CHOICE), text);
    for (text, expected) in [
        (r#"{"wheels": "stock"}"#, Wheels::Stock),
        (r#"{"wheels": "own"}"#, Wheels::Own),
    ] {
        write(text)?;
        assert_eq!(choice(dir.path())?, expected);
    }
    for typo in [r#"{"wheels": "stok"}"#, r#"{"wheel": "stock"}"#] {
        write(typo)?;
        assert!(choice(dir.path()).unwrap_err().to_string().contains(CHOICE));
    }
    Ok(())
}

/// Marker file beside the import: this car's wheels keep their own measured size.
/// Absent for every other car, whose recipes then stay byte for byte as they were.
pub(super) const OWN_SIZE: &str = "own-wheel-size";

/// Marker file beside the import: write the rim's width the way the game's own rims have it.
/// Absent for every other car, whose rims then stay byte for byte as they were.
pub(super) const NATIVE_RIM_WIDTH: &str = "native-rim-width";

/// Marker file beside the import: draw the game's own low-profile tyre instead of the track tyre.
/// It is narrower for the same axle, so a deep rim's lip stands at its face instead of behind it.
/// Only the drawable changes. Absent for every other car.
pub(super) const LOW_PROFILE_TYRE: &str = "low-profile-tyre";
pub(super) const LOW_PROFILE_DRAWABLE: &str = "tyre_lowpro_002";
/// Marker file beside the import: draw the car's own rim and tyre as one part (see `whole_wheel`), with a rear
/// wheel of its own where the axles differ. Includes `OWN_SIZE`. Absent for every other car.
pub(super) const WHOLE: &str = "original-wheels";
/// A native part's drawable when it isn't its template's.
pub(super) const DRAWABLE: &str = "drawable";

// A recipe can list a size step from the mod shop. A rim step replaces the car's own rim radius
// with a share of the tyre (step 0 is 0.70), and the others resize the tyre. A clone inherits the
// donor's steps, which were chosen for the donor's wheels. Spacing, camber, rim offset and
// suspension are other parts and are left alone.
fn size_steps() -> HashSet<u32> {
    let mut ids = HashSet::new();
    for what in ["rim_size", "wheel_size", "wheel_width"] {
        for axle in ["", "_front", "_rear"] {
            for way in ["increase", "decrease"] {
                for n in 0..=40 {
                    ids.insert(j(&format!("cmn_statmod_{what}{axle}_{way}_{n:02}")));
                }
            }
        }
    }
    ids
}

/// The mod shop's rim step for a rim of 0.75 of the tyre. A whole wheel registers that share and carries this step in
/// every recipe, so the game never has to fall back on another.
const RIM_STEP: &str = "cmn_statmod_rim_size_increase_05";

#[derive(serde::Deserialize)]
struct Graph {
    blocks: Vec<(u32, usize, usize, Vec<(usize, usize, bool)>)>,
    roots: Vec<usize>,
    structs: Vec<Schema>,
}
impl Graph {
    fn copy(&self, d: &mut Doc, raw: &[u8]) -> Vec<usize> {
        let base = d.blocks.len() - 1;
        for (t, o, n, fix) in &self.blocks {
            let mut b = raw[*o..o + n].to_vec();
            for &(pos, i, flag) in fix {
                set(&mut b, pos, (base + i) as u64 | if flag { FLAG } else { 0 })
            }
            d.blocks.push((*t, b))
        }
        d.schemas_from(&self.structs);
        self.roots.iter().map(|v| base + v).collect()
    }
}
// Catalogue part slots: rims, tyres, and the game's separate rims_rear and tyres_rear.
pub(super) const SLOTS: [u32; 4] = [0x5fbd8e4d, 0x85be39be, 0xcd3c05e8, 0xcdad26d9];
/// Stems of the parts in slot order.
const AXLES: [&str; 2] = ["", "_rear"];

// Diagnostic control. Keep both private archetypes, part IDs, choices and fit
// identical while switching only the drawables requested at spawn.
fn bind_drawable(component: &mut [u8], template: &str, stem: &str, native: bool) -> Result<()> {
    if component.len() != 48 || q(component, 32) != h(template) {
        return Err("Wheel component does not reference its template".into());
    }
    if !native {
        set(component, 32, h(stem));
    }
    Ok(())
}

#[test]
fn wheel_control_only_changes_drawable_name() {
    let mut source = [0x55; 48];
    set(&mut source, 32, h("rim_template"));
    let mut component = source;
    bind_drawable(&mut component, "rim_template", "rim_private", true).unwrap();
    assert_eq!(component, source);
    bind_drawable(&mut component, "rim_template", "rim_private", false).unwrap();
    assert_eq!(q(&component, 32), h("rim_private"));
    set(&mut component, 32, h("rim_template"));
    assert_eq!(component, source);
    assert!(bind_drawable(&mut component, "unknown", "rim_private", true).is_err());
}

// Front and rear [contact radius, full width] in metres. A stock rim and
// tyre still need to fit the collision discs in the imported fragment.
pub(super) type Axles = [[f64; 2]; 2];

fn valid_axles(axles: Axles) -> bool {
    axles
        .iter()
        .all(|&[r, w]| (0.15..=1.).contains(&r) && (0.06..=r * 1.6).contains(&w))
}

pub(super) fn width_scale() -> f64 {
    let pct = std::env::var("RAGECONV_WHEEL_WIDTH_PCT")
        .ok()
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && (50.0..=150.0).contains(v))
        .unwrap_or(100.0);
    pct / 100.0
}

pub(super) fn dimensions(report: &Value) -> Option<Axles> {
    dimensions_scaled(report, width_scale())
}

pub(super) fn dimensions_scaled(report: &Value, width_scale: f64) -> Option<Axles> {
    let wheels = report["wheels"].as_array()?;
    if wheels.len() != 4 {
        return None;
    }
    let axle = |suffix: &str| {
        let mut pair = Vec::new();
        for side in ["l", "r"] {
            let target = format!("wheel_{side}{suffix}");
            let w = wheels.iter().find(|w| {
                w["bone"]
                    .as_str()
                    .is_some_and(|b| b.eq_ignore_ascii_case(&target))
            })?;
            if !matches!(w["source"].as_str()?, DISC_SOURCE | CYLINDER_SOURCE) {
                return None;
            }
            pair.push([w["radius"].as_f64()?, w["width"].as_f64()? * width_scale]);
        }
        if (0..2).any(|k| (pair[0][k] - pair[1][k]).abs() > 0.01) {
            return None;
        }
        Some([0, 1].map(|k| (pair[0][k] + pair[1][k]) * 0.5))
    };
    let axles = [axle("f")?, axle("r")?];
    valid_axles(axles).then_some(axles)
}

pub(super) fn from_manifest(ini: &str) -> Result<Option<Axles>> {
    let Some(value) = ini
        .lines()
        .filter_map(|s| s.split_once('='))
        .find_map(|(k, v)| (k.trim() == "wheel_axles").then_some(v.trim()))
    else {
        return Ok(None);
    };
    let axles: Axles = serde_json::from_str(value)?;
    if !valid_axles(axles) {
        return Err("Invalid wheel axles".into());
    }
    Ok(Some(axles))
}

#[test]
fn axle_sizes_require_two_consistent_pairs() -> Result<()> {
    let rows = ["lr", "lf", "rf", "rr"].map(|c| {
        json!({
            "bone":format!("wheel_{c}"), "radius":0.312,
            "width":if c.ends_with('f'){0.21}else{0.24},
            "source":DISC_SOURCE
        })
    });
    let mut report = json!({"wheels": rows});
    let axles = dimensions(&report).unwrap();
    assert_eq!(axles, [[0.312, 0.21], [0.312, 0.24]]);
    assert_eq!(
        dimensions_scaled(&report, 0.85).unwrap(),
        [[0.312, 0.21 * 0.85], [0.312, 0.24 * 0.85]]
    );
    assert_eq!(
        from_manifest(&format!("wheel_axles = {}", json!(axles)))?,
        Some(axles)
    );
    assert_eq!(from_manifest("format = 1")?, None);
    assert!(from_manifest("wheel_axles = [[0,0],[1,1]]").is_err());
    report["wheels"][0]["width"] = json!(0.4);
    assert!(dimensions(&report).is_none());
    Ok(())
}

#[test]
#[ignore = "requires WORKSHOP_REFERENCE_DIR, reads only stock metadata"]
fn native_fit_round_trips() -> Result<()> {
    let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
    let mut shared = Doc::stock(fs::read(vi.join(MASTER))?)?;
    let sizes = [[0.312, 0.2332], [0.33, 0.24]];
    let mut checked = 0;
    for (t, layout) in layouts()
        .into_iter()
        .filter(|(_, l)| l.group.starts_with("cars_"))
    {
        let name = format!("{t}_axle_test");
        let donor = shared.model(&t).unwrap().1.to_vec();
        shared.insert(&t, &name, false)?;
        shared.registry(
            &layout,
            &name,
            &fs::read(vi.join(&layout.registry))?,
            &Default::default(),
        )?;
        fit_axles(&mut shared, &name, sizes, None)?;
        shared.flush();
        let (_, r) = shared
            .rows(0x6b510a2, 56)
            .find(|(_, r)| q(r, 8) == h(&name))
            .unwrap();
        let rows = shared.array(r, 16, 28);
        assert_eq!(rows.len(), 112);
        for r in rows.chunks_exact(28) {
            let axle = usize::from([j("wheel_lr"), j("wheel_rr")].contains(&u(r, 0)));
            assert_eq!(
                [8, 4].map(|k| f32::from_bits(u(r, k))),
                sizes[axle].map(|v| v as f32)
            );
        }
        assert_eq!(shared.model(&t).unwrap().1, donor);
        checked += 1;
    }
    assert!(Doc::new(shared.data, 68, 0)?.blocks == shared.blocks);
    assert!(checked > 0);
    eprintln!("Checked {checked} native wheel registries");
    Ok(())
}

/// `front` and `rear` are [rim radius, tyre radius, width].
fn fit(d: &mut Doc, name: &str, front: [f64; 3], rear: [f64; 3]) -> Result<()> {
    for [rim, outer, width] in [front, rear] {
        if !(0. < rim && rim < outer && outer < 5. && 0. < width && width < outer * 2.) {
            return Err("Invalid wheel dimensions".into());
        }
    }
    let axles = [front, rear].map(|[_, outer, width]| [outer, width]);
    fit_axles(d, name, axles, Some([front[0], rear[0]]))
}

pub(super) fn fit_axles(
    d: &mut Doc,
    name: &str,
    axles: Axles,
    custom_rim: Option<[f64; 2]>,
) -> Result<()> {
    let (_, row) = d
        .rows(0x6b510a2, 56)
        .find(|(_, r)| q(r, 8) == h(name))
        .ok_or("Missing wheel registry")?;
    if u(row, 16) != 4 {
        return Ok(());
    }
    let (bi, pos) = loc(q(row, 24));
    let (t, b) = &mut d.blocks[bi];
    if *t != 0xfa7cf588 || pos != 0 || b.len() != 112 {
        return Err("Unexpected wheel layout".into());
    }
    if !["wheel_lf", "wheel_rf", "wheel_lr", "wheel_rr"]
        .iter()
        .all(|k| b.chunks_exact(28).any(|r| u(r, 0) == j(k)))
    {
        return Ok(());
    }
    let mut ratios = [1.; 2];
    for r in b.chunks_exact_mut(28) {
        let f = |o| f32::from_bits(u(r, o)) as f64;
        let (w, rad) = (f(4), f(8));
        if !(w > 0. && rad > 0.) {
            return Err("Invalid donor wheel dimensions".into());
        }
        let axle = usize::from([j("wheel_lr"), j("wheel_rr")].contains(&u(r, 0)));
        let [outer, width] = axles[axle];
        ratios[axle] = outer / rad;
        let rim = custom_rim.map_or_else(|| f(16) * ratios[axle], |r| r[axle]);
        for (k, v) in [
            width,
            outer,
            width * f(12) / w,
            rim,
            f(20) * width / w,
            f(24) * outer / rad,
        ]
        .into_iter()
        .enumerate()
        {
            put(r, 4 + 4 * k, (v as f32).to_bits())
        }
    }
    // Only the shared vehicleinfo has the model with wheelScale fields.
    let Some((i, r)) = d.model(name) else {
        return if custom_rim.is_none() {
            Ok(())
        } else {
            Err("No model record".into())
        };
    };
    let off = r.as_ptr() as usize - d.blocks[i].1.as_ptr() as usize;
    for (axle, (k, ratio)) in [392, 396].into_iter().zip(ratios).enumerate() {
        let b = &mut d.blocks[i].1;
        let scale = custom_rim
            .map_or_else(|| f32::from_bits(u(b, off + k)) as f64 * ratio, |r| r[axle]);
        put(b, off + k, (scale as f32).to_bits())
    }
    // FIX: a whole wheel registers a rim of 0.75 of the tyre. The clone kept the donor share, and the rear axle drew that smaller share.
    if custom_rim.is_some() {
        let b = &mut d.blocks[i].1;
        put(b, off + 408, 0.75f32.to_bits());
    }
    Ok(())
}
pub fn link(d: &mut Doc, vi: &Path, path: &Path, name: &str) -> Result<Value> {
    let manifest = read_json(&path.join("rvr-wheels.txt"))?;
    let native = match manifest.get("use_reference_drawables") {
        None => false,
        Some(value) => value.as_bool().ok_or("Invalid wheel drawable selection")?,
    };
    let layouts: BTreeMap<String, [Graph; 2]> =
        serde_json::from_str(include_str!("wheel-layout.json"))?;
    let reg = fs::read(vi.join("wheels/hash_a95e3468b8ac9fca.zmt"))?;
    let cat = fs::read(vi.join("wheels/_common/wheels.zmt"))?;
    let mut slots = HashMap::new();
    let bo = (q(&cat, 56) - 0x50000000) as usize;
    for i in 0..u16at(&cat, 76) {
        let at = bo + 16 * i;
        if u(&cat, at) != 0xcaef606 {
            continue;
        }
        let pos = (q(&cat, at + 8) - 0x50000000) as usize;
        for r in cat[pos..pos + u(&cat, at + 4) as usize].chunks_exact(72) {
            if let Some(k) = SLOTS.iter().position(|&s| s == u(r, 12)) {
                slots.insert(u(r, 8), k);
            }
        }
    }
    let measures = manifest["resources"][format!("rim_{name}")].get("measurements");
    // A car with one wheel for both axles keeps to the first two slots.
    let whole = !manifest["whole_wheel"].is_null();
    let independent = !manifest["resources"][format!("rim_{name}_rear")].is_null();
    let count_parts = if independent { 4 } else { 2 };
    let mut refs = vec![];
    let mut assigned = vec![0; count_parts];
    let taken: Vec<u8> = d
        .blocks
        .iter()
        .flat_map(|(_, b)| b.iter().copied())
        .collect();
    let mut used = HashSet::new();
    let mut reference_parts = vec![];
    for k in 0..count_parts {
        let kind = ["rim", "tyre"][k % 2];
        let stem = format!("{kind}_{name}{}", AXLES[k / 2]);
        let template = manifest["resources"][&stem]["reference"]
            .as_str()
            .ok_or("No wheel reference")?;
        let [a, b] = layouts
            .get(template)
            .ok_or("Unrecognized wheel reference")?;
        let arch = a.copy(d, &reg)[0];
        let lod = loc(q(&d.blocks[arch].1, 24)).0;
        let hashes = loc(q(&d.blocks[lod].1, 16)).0;
        let mut bounds = [f32::INFINITY; 6];
        bounds[3..].fill(f32::NEG_INFINITY);
        for (i, suffix) in ["_hi", "_mid", ""].iter().enumerate() {
            let id = format!("{stem}{suffix}");
            let file = format!("{id}.zdr");
            let bytes = fs::read(path.join("addon").join(&file))?;
            if bytes.len() < 92
                || !bytes.starts_with(b"RSC8\xb1")
                || manifest["hashes"][&file] != digest(&bytes)
            {
                return Err(format!("Invalid wheel file {file}").into());
            }
            for (axis, x) in bounds.iter_mut().enumerate() {
                let v = f32::from_bits(u(&bytes, 64 + axis * 4 + if axis >= 3 { 4 } else { 0 }));
                *x = if axis < 3 { x.min(v) } else { x.max(v) }
            }
            set(&mut d.blocks[hashes].1, i * 8, h(&id));
        }
        let row = &mut d.blocks[arch].1;
        set(row, 8, h(&stem));
        for (axis, v) in bounds.into_iter().enumerate() {
            put(
                row,
                80 + axis * 4 + if axis >= 3 { 4 } else { 0 },
                v.to_bits(),
            )
        }
        let roots = b.copy(d, &cat);
        let (part, comp) = (roots[0], roots[1]);
        if u(&d.blocks[part].1, 12) != SLOTS[k % 2] {
            return Err("Mismatched wheel slots".into());
        }
        put(&mut d.blocks[part].1, 12, SLOTS[k]);
        let mut fresh = |id| -> Result<u32> {
            let s = format!("{name}_{id:08x}");
            (0..256)
                .map(|i| {
                    if i == 0 {
                        j(&s)
                    } else {
                        j(&format!("{s}_{i}"))
                    }
                })
                .find(|v| {
                    *v != 0
                        && memchr::memmem::find(&taken, &v.to_le_bytes()).is_none()
                        && used.insert(*v)
                })
                .ok_or("Wheel ID conflict".into())
        };
        let private = fresh(u(&d.blocks[comp].1, 8))?;
        let pid = fresh(j(template).wrapping_add(k as u32 / 2))?;
        assigned[k] = if measures.is_some() {
            let key = j(&stem);
            if slots.contains_key(&key)
                || !used.insert(key)
                || memchr::memmem::find(&taken, &key.to_le_bytes()).is_some()
            {
                return Err("Wheel part conflict".into());
            }
            key
        } else {
            pid
        };
        let ids = loc(q(&d.blocks[part].1, 40)).0;
        put(&mut d.blocks[part].1, 8, assigned[k]);
        put(&mut d.blocks[ids].1, 0, private);
        put(&mut d.blocks[comp].1, 8, private);
        let reference = native || reference_drawable(&manifest["resources"][&stem])?;
        if reference && !native {
            reference_parts.push(stem.clone());
        }
        bind_drawable(&mut d.blocks[comp].1, template, &stem, reference)?;
        if let Some(other) = other_drawable(&manifest["resources"][&stem], k % 2 == 1 && reference)? {
            set(&mut d.blocks[comp].1, 32, h(other));
        }
        refs.extend([arch as u64, comp as u64, part as u64])
    }
    let (gb, g) = d
        .rows(0x78814510, 208)
        .find(|(_, r)| q(r, 24) == h(name))
        .ok_or("Missing wheel group")?;
    let go = g.as_ptr() as usize - d.blocks[gb].1.as_ptr() as usize;
    let mut group = g.to_vec();
    let parent = u(&group, 8);
    let own_size = manifest["own_wheel_size"] == true;
    if own_size && measures.is_none() {
        return Err("Own wheel sizes need measured wheels".into());
    }
    let steps = if own_size { size_steps() } else { HashSet::new() };
    let mut dropped = 0;
    let mut count = 0;
    for (t, size, offset) in [(0x51019114, 144, 16), (0xfc1c7000, 240, 12)] {
        let items: Vec<_> = d
            .rows(t, size)
            .filter(|(_, r)| u(r, offset) == parent)
            .map(|(i, r)| {
                (
                    i,
                    r.as_ptr() as usize - d.blocks[i].1.as_ptr() as usize,
                    r.to_vec(),
                )
            })
            .collect();
        for (bi, pos, mut row) in items {
            if size == 144 {
                let mut ids = d.ids(&row, 32);
                let listed = ids.len();
                ids.retain(|id| !steps.contains(id));
                dropped += listed - ids.len();
                let mut seen = vec![0; count_parts];
                // Without a rear wheel of its own, a car keeps the donor's rear entries. A whole wheel would
                // then roll on one stock axle, so they go.
                ids.retain(|id| !whole || slots.get(id).is_none_or(|&k| k < count_parts));
                for id in &mut ids {
                    if let Some(&k) = slots.get(id).filter(|&&k| k < count_parts) {
                        *id = assigned[k];
                        seen[k] += 1
                    }
                }
                let paired = complete_set(&mut ids, &seen, &assigned, measures.is_some())?;
                if (whole || manifest["rim_step"] == true) && paired {
                    ids.push(j(RIM_STEP));
                }
                if !paired && ids.len() == listed {
                    continue;
                }
                d.replace(&mut row, 32, 0x4a, 4, 4, &pack(ids));
                count += usize::from(paired);
            } else if measures.is_some() {
                let mut groups: Vec<u8> = d
                    .array(&row, 48, 64)
                    .chunks_exact(64)
                    .filter(|g| !SLOTS[..if whole { 4 } else { 2 }].contains(&u(g, 0)))
                    .flatten()
                    .copied()
                    .collect();
                for (slot, id) in SLOTS.into_iter().zip(assigned.iter().copied()) {
                    let mut choice = [0; 64];
                    put(&mut choice, 0, slot);
                    d.replace(
                        &mut choice,
                        8,
                        0x6442e507,
                        8,
                        8,
                        &pack([id, 100f32.to_bits()]),
                    );
                    let mut list = [0; 16];
                    d.replace(&mut list, 0, 0x11, 1, 1, &[0]);
                    d.replace(&mut choice, 24, 0xb4e27fcc, 16, 16, &list);
                    groups.extend(choice)
                }
                d.replace(&mut row, 48, 0x3aace08d, 64, 16, &groups)
            }
            d.blocks[bi].1[pos..pos + size].copy_from_slice(&row)
        }
        if size == 144 && measures.is_some() {
            let mut ids = d.ids(&group, 40);
            ids.extend(assigned.iter().copied());
            d.replace(&mut group, 40, 0x4a, 4, 4, &pack(ids));
            d.blocks[gb].1[go..go + 208].copy_from_slice(&group);
            let front = serde_json::from_value(measures.unwrap().clone())?;
            let rear = match manifest["resources"][format!("rim_{name}_rear")].get("measurements") {
                Some(m) => serde_json::from_value(m.clone())?,
                None => front,
            };
            fit(d, name, front, rear)?
        }
    }
    if count == 0 {
        return Err("Missing wheel profiles".into());
    }
    d.root(&refs);
    let mut report =
        json!({"parts":{"rim":assigned[0],"tyre":assigned[1]},"refs":refs,"measurements":measures});
    if independent {
        report["parts"]["rim_rear"] = json!(assigned[2]);
        report["parts"]["tyre_rear"] = json!(assigned[3]);
    }
    if whole {
        report["whole_wheel"] = json!(true);
    }
    if native {
        report["use_reference_drawables"] = json!(true);
    }
    if own_size {
        report["own_wheel_size"] = json!({"steps_removed": dropped});
    }
    if !reference_parts.is_empty() {
        report["reference_drawable_parts"] = json!(reference_parts);
    }
    Ok(report)
}

/// The native tyre to draw instead of the template's, if the manifest names one.
fn other_drawable(resource: &Value, native_tyre: bool) -> Result<Option<&str>> {
    match resource.get(DRAWABLE) {
        None => Ok(None),
        Some(name) if native_tyre && name == LOW_PROFILE_DRAWABLE => Ok(Some(LOW_PROFILE_DRAWABLE)),
        Some(_) => Err("Unrecognized wheel drawable".into()),
    }
}

#[test]
fn only_a_native_tyre_can_be_the_low_profile_one() {
    let named = json!({ DRAWABLE: LOW_PROFILE_DRAWABLE });
    assert_eq!(other_drawable(&named, true).unwrap(), Some(LOW_PROFILE_DRAWABLE));
    assert_eq!(other_drawable(&json!({}), true).unwrap(), None);
    assert!(other_drawable(&named, false).is_err());
    assert!(other_drawable(&json!({ DRAWABLE: "tyre_unknown" }), true).is_err());
}

/// A part's `use_reference_drawable` switch (absent means the generated drawable).
fn reference_drawable(resource: &Value) -> Result<bool> {
    match resource.get(super::assemblies::REFERENCE_DRAWABLE) {
        None => Ok(false),
        Some(value) => Ok(value.as_bool().ok_or("Invalid wheel drawable selection")?),
    }
}

#[test]
fn reference_drawable_is_opt_in_per_part() {
    assert!(!reference_drawable(&json!({"reference": "tyre_track_002"})).unwrap());
    assert!(reference_drawable(&json!({"use_reference_drawable": true})).unwrap());
    assert!(reference_drawable(&json!({"use_reference_drawable": "yes"})).is_err());
}

// Measured wheels replace the group choices. Some native profiles list
// only some of the slots even when the group supplies all of them.
fn complete_set(
    ids: &mut Vec<u32>,
    seen: &[usize],
    assigned: &[u32],
    measured: bool,
) -> Result<bool> {
    if seen.iter().all(|&n| n == 0) {
        return Ok(false);
    }
    if seen.iter().any(|&n| n > 1) || (!measured && seen.contains(&0)) {
        return Err("Ambiguous wheel pair".into());
    }
    let missing = seen.iter().zip(assigned).filter(|(&n, _)| n == 0);
    ids.extend(missing.map(|(_, &id)| id));
    Ok(true)
}

#[test]
fn size_steps_cover_rim_tyre_and_width_but_not_stance() {
    let steps = size_steps();
    // Rim steps seen on the stock Banshee and Kamacho, a wheel size, a wheel width and a rear width.
    for id in [
        0x9bee0758, 0x89c9630b, 0x7f8f4e97, 0x633f15f7, 0xe6ba1cef, 0xd750fe1d, 0xc58a5a90,
        0xd31fd988, 0x1dc5eed7, 0x9bf86b3a, 0x81b0f228, 0x51f996f6, 0xcc46be7cu32,
    ] {
        assert!(steps.contains(&id), "{id:08x}");
    }
    for name in ["wheel_spacing_increase_05", "wheel_camber_rear_decrease_01", "rim_offset_increase_02"] {
        assert!(!steps.contains(&j(&format!("cmn_statmod_{name}"))), "{name}");
    }
    // Suspension parts seen on the Banshee.
    assert!(!steps.contains(&0xf865130e) && !steps.contains(&0x1bf8da35));
}

#[test]
fn measured_wheels_complete_only_partial_profiles() {
    for (seen, first, missing) in [([1, 0], 7, 8), ([0, 1], 8, 7)] {
        let mut ids = vec![first];
        assert!(complete_set(&mut ids, &seen, &[7, 8], false).is_err());
        assert!(complete_set(&mut ids, &seen, &[7, 8], true).unwrap());
        assert_eq!(ids, [first, missing]);
    }
    assert!(!complete_set(&mut vec![], &[0, 0], &[7, 8], true).unwrap());
    assert!(complete_set(&mut vec![], &[2, 1], &[7, 8], true).is_err());
    // A donor that never had a rear wheel of its own gets both rear slots.
    let mut ids = vec![7, 8];
    assert!(complete_set(&mut ids, &[1, 1, 0, 0], &[7, 8, 9, 10], true).unwrap());
    assert_eq!(ids, [7, 8, 9, 10]);
}
