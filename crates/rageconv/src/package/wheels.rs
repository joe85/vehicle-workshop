//! Preserve private wheel resources when regenerating a Workshop collection.
use super::*;
use rageconv::convert::wheels::{CYLINDER_SOURCE, DISC_SOURCE};

// Generation, registration and reinstalling older packages follow the same policy.
// `false` gives every vehicle its donor's wheels.
pub(super) const CUSTOM_WHEELS: bool = true;

/// Optional per-car choice beside the import, so that it survives rebuilding and tuning.
pub(super) const CHOICE: &str = "workshop-wheels.json";

/// Optional GTA V mod shop wheel beside the import. It replaces the design of the car's own wheels at their size.
pub(super) const ADDON: &str = "workshop-wheel.ydr";

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Wheels {
    /// Convert the wheels of the car itself.
    #[default]
    Own,
    /// Keep the donor's wheels, for a car whose own wheels convert badly.
    Stock,
}

pub(super) fn parse_choice(raw: &str) -> Result<Wheels> {
    match raw.trim() {
        "own" => Ok(Wheels::Own),
        "stock" => Ok(Wheels::Stock),
        other => Err(format!("Invalid wheel choice: {other}").into()),
    }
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

/// The mod shop's rim step for a rim of 0.75 of the tyre (`whole_wheel::RIM_SHARE`). A car's own wheels register that
/// share and carry this step in every recipe, so the game never has to fall back on another.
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
/// Slots of a car's own wheel parts, in the order of `stems`: "rims", "tyres", "rims_rear" and "tyres_rear".
pub(super) const SLOTS: [u32; 4] = [0x5fbd8e4d, 0x85be39be, 0xcd3c05e8, 0xcdad26d9];
/// Index of the rear rim in `SLOTS`. The game mounts a rim on all wheels, and a rear rim replaces it on the rear ones.
const REAR_RIM: usize = 2;
/// Index of the rear tyre in `SLOTS`.
const REAR_TYRE: usize = 3;
/// The other slots for the wheels of one axle: "rims_front" and "tyres_front".
const AXLE_SLOTS: [u32; 2] = [0xbb36e0ee, 0xa5fd0d42];

/// Names of a car's own wheel parts. Only cars with a second wheel design have the last two, for the rear wheels.
pub(super) fn stems(name: &str) -> [String; 4] {
    [
        format!("rim_{name}"),
        format!("tyre_{name}"),
        format!("rim_{name}_rear"),
        format!("tyre_{name}_rear"),
    ]
}

#[test]
fn slots_are_the_games_own_names() {
    assert_eq!(SLOTS, ["rims", "tyres", "rims_rear", "tyres_rear"].map(j));
    assert_eq!(AXLE_SLOTS, ["rims_front", "tyres_front"].map(j));
}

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

/// Width of the game's own rim model. The game scales its wheel models so that this width becomes the width of the
/// wheel.
const RIM_MODEL_WIDTH: f64 = 0.5;
/// Width of the game's tyre model for cars. Its sidewalls bulge out past the rim, so a tyre is drawn wider than its
/// wheel. Stock cars allow for it: their wheels have the nominal width of the tyre.
const TYRE_MODEL_WIDTH: f64 = 0.5444;

/// Wheel width that makes the game draw a tyre one metre wide, times the user's own scale.
pub(super) fn nominal_scale() -> f64 {
    width_scale() * RIM_MODEL_WIDTH / TYRE_MODEL_WIDTH
}

pub(super) fn width_scale() -> f64 {
    let pct = std::env::var("RAGECONV_WHEEL_WIDTH_PCT")
        .ok()
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && (50.0..=150.0).contains(v))
        .unwrap_or(100.0);
    pct / 100.0
}

/// The wheel sizes of the source vehicle (4 wheels for cars, 2 left-side wheels for motorbikes), with widths times `width_scale`.
pub(super) fn dimensions(report: &Value, width_scale: f64) -> Option<Axles> {
    let wheels = report["wheels"].as_array()?;
    let sides: &[&str] = match wheels.len() {
        4 => &["l", "r"],
        2 => &["l"],
        _ => return None,
    };
    let axle = |suffix: &str| {
        let mut pair = Vec::new();
        for side in sides {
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
        if pair.len() == 2 && (0..2).any(|k| (pair[0][k] - pair[1][k]).abs() > 0.01) {
            return None;
        }
        let n = pair.len() as f64;
        Some([0, 1].map(|k| pair.iter().map(|p| p[k]).sum::<f64>() / n))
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
    let axles = dimensions(&report, 1.).unwrap();
    assert_eq!(axles, [[0.312, 0.21], [0.312, 0.24]]);
    assert_eq!(
        dimensions(&report, 0.85).unwrap(),
        [[0.312, 0.21 * 0.85], [0.312, 0.24 * 0.85]]
    );
    assert_eq!(
        from_manifest(&format!("wheel_axles = {}", json!(axles)))?,
        Some(axles)
    );
    assert_eq!(from_manifest("format = 1")?, None);
    assert!(from_manifest("wheel_axles = [[0,0],[1,1]]").is_err());
    report["wheels"][0]["width"] = json!(0.4);
    assert!(dimensions(&report, 1.).is_none());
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
        // The car's own wheels: a size per axle, and the single size of older packages.
        for (manifest, expected) in [
            (
                json!([[0.27, 0.33, 0.28, 0.26], [0.26, 0.32, 0.31, 0.3]]),
                [[0.26f32, 0.33, 0.28, 0.27], [0.3, 0.32, 0.31, 0.26]],
            ),
            (json!([0.27, 0.33, 0.28]), [[0.28, 0.33, 0.28, 0.27]; 2]),
        ] {
            fit(&mut shared, &name, measurements(&manifest, &Value::Null)?)?;
            shared.flush();
            let (_, r) = shared
                .rows(0x6b510a2, 56)
                .find(|(_, r)| q(r, 8) == h(&name))
                .unwrap();
            for r in shared.array(r, 16, 28).chunks_exact(28) {
                let axle = usize::from([j("wheel_lr"), j("wheel_rr")].contains(&u(r, 0)));
                assert_eq!(
                    [4, 8, 12, 16].map(|k| f32::from_bits(u(r, k))),
                    expected[axle]
                );
            }
            let (i, r) = shared.model(&name).unwrap();
            let off = r.as_ptr() as usize - shared.blocks[i].1.as_ptr() as usize;
            let rims = [392, 396].map(|k| f32::from_bits(u(&shared.blocks[i].1, off + k)));
            assert_eq!(rims, expected.map(|size| size[3]));
        }
        assert_eq!(shared.model(&t).unwrap().1, donor);
        checked += 1;
    }
    assert!(Doc::new(shared.data, 68, 0)?.blocks == shared.blocks);
    assert!(checked > 0);
    eprintln!("Checked {checked} native wheel registries");
    Ok(())
}

#[test]
fn measurements_hold_one_size_per_axle() -> Result<()> {
    let axles = [[0.27, 0.33, 0.28, 0.26], [0.26, 0.32, 0.31, 0.3]];
    assert_eq!(measurements(&json!(axles), &Value::Null)?, axles);
    let old = json!([0.27, 0.33, 0.28]);
    assert_eq!(measurements(&old, &Value::Null)?, [[0.27, 0.33, 0.28, 0.28]; 2]);
    assert_eq!(
        measurements(&old, &json!([0.26, 0.32, 0.31]))?,
        [[0.27, 0.33, 0.28, 0.28], [0.26, 0.32, 0.31, 0.31]]
    );
    for broken in [json!([0.27, 0.33]), json!([axles[0]]), json!(null)] {
        assert!(measurements(&broken, &Value::Null).is_err());
    }
    Ok(())
}

/// The car's own rim. Its width sets how deep the rim sits in the tyre.
#[derive(Clone, Copy)]
pub(super) struct Rim {
    radius: f64,
    width: f64,
}

/// Rim radius, tyre radius, rim width and tyre width of the front and of the rear wheels.
pub(super) type Measurements = [[f64; 4]; 2];

/// Reads the sizes from the front rim's entry. Older packages hold three numbers there, with one width for both the rim
/// and the tyre, and three more in the entry of a rear rim.
fn measurements(front: &Value, rear: &Value) -> Result<Measurements> {
    let old = |v: &Value| -> Result<[f64; 4]> {
        let [radius, outer, width]: [f64; 3] = serde_json::from_value(v.clone())?;
        Ok([radius, outer, width, width])
    };
    if let Ok(axle) = old(front) {
        return Ok([axle, if rear.is_null() { axle } else { old(rear)? }]);
    }
    Ok(serde_json::from_value(front.clone())?)
}

fn fit(d: &mut Doc, name: &str, axles: Measurements) -> Result<()> {
    for [radius, outer, width, tyre] in axles {
        let valid = |width: f64| 0. < width && width < outer * 2.;
        if !(0. < radius && radius < outer && outer < 5. && valid(width) && valid(tyre)) {
            return Err("Invalid wheel dimensions".into());
        }
    }
    let rims = axles.map(|[radius, _, width, _]| Rim { radius, width });
    let tyres = axles.map(|[_, outer, _, tyre]| [outer, tyre]);
    fit_axles(d, name, tyres, Some(rims))
}

pub(super) fn fit_axles(
    d: &mut Doc,
    name: &str,
    axles: Axles,
    custom_rims: Option<[Rim; 2]>,
) -> Result<()> {
    let mut ratios = [1.; 2];
    let row = d
        .rows(0x6b510a2, 56)
        .find(|(_, r)| q(r, 8) == h(name))
        .map(|(_, r)| (u(r, 16), q(r, 24)));
    if let Some((count, ptr)) = row {
        let expected: &[&str] = match count {
            4 => &["wheel_lf", "wheel_rf", "wheel_lr", "wheel_rr"],
            2 => &["wheel_lf", "wheel_lr"],
            _ => return Ok(()),
        };
        let (bi, pos) = loc(ptr);
        let (t, b) = &mut d.blocks[bi];
        if *t != 0xfa7cf588 || pos != 0 || b.len() != count as usize * 28 {
            return Err("Unexpected wheel layout".into());
        }
        if !expected
            .iter()
            .all(|k| b.chunks_exact(28).any(|r| u(r, 0) == j(k)))
        {
            return Ok(());
        }
        for r in b.chunks_exact_mut(28) {
            let f = |o| f32::from_bits(u(r, o)) as f64;
            let (w, rad) = (f(4), f(8));
            if !(w > 0. && rad > 0.) {
                return Err("Invalid donor wheel dimensions".into());
            }
            let axle = usize::from([j("wheel_lr"), j("wheel_rr")].contains(&u(r, 0)));
            let [outer, width] = axles[axle];
            ratios[axle] = outer / rad;
            let rim = custom_rims.map_or_else(
                || Rim {
                    radius: f(16) * ratios[axle],
                    width: width * f(12) / w,
                },
                |rims| rims[axle],
            );
            for (k, v) in [
                width,
                outer,
                rim.width,
                rim.radius,
                f(20) * width / w,
                f(24) * outer / rad,
            ]
            .into_iter()
            .enumerate()
            {
                put(r, 4 + 4 * k, (v as f32).to_bits())
            }
        }
    } else if custom_rims.is_none() {
        // Motorbikes have no 0x6b510a2 axle table; only custom rims (which size wheelScale directly) can bypass it.
        return Err("Missing wheel registry".into());
    }
    // Only the shared vehicleinfo has the model with wheelScale fields.
    let Some((i, r)) = d.model(name) else {
        return if custom_rims.is_none() {
            Ok(())
        } else {
            Err("No model record".into())
        };
    };
    let off = r.as_ptr() as usize - d.blocks[i].1.as_ptr() as usize;
    for (axle, k) in [392, 396].into_iter().enumerate() {
        let b = &mut d.blocks[i].1;
        let scale = custom_rims.map_or_else(
            || f32::from_bits(u(b, off + k)) as f64 * ratios[axle],
            |rims| rims[axle].radius,
        );
        put(b, off + k, (scale as f32).to_bits())
    }
    Ok(())
}

/// Registers the rim share of `RIM_STEP`. The rear axle would draw the donor's share, which a new model starts with.
fn set_rim_share(d: &mut Doc, name: &str) -> Result<()> {
    let (i, r) = d.model(name).ok_or("No model record")?;
    let off = r.as_ptr() as usize - d.blocks[i].1.as_ptr() as usize;
    put(&mut d.blocks[i].1, off + 408, (whole_wheel::RIM_SHARE as f32).to_bits());
    Ok(())
}
/// The rims of a car's own wheels, front and rear.
pub(super) fn rim_stems(name: &str) -> [String; 2] {
    let stems = stems(name);
    [stems[0].clone(), stems[REAR_RIM].clone()]
}
/// Adds the model record of a wheel part from its three drawings. The document stays as it was if a drawing is damaged.
fn archetype(d: &mut Doc, graph: &Graph, reg: &[u8], path: &Path, stem: &str, hashes: &Value) -> Result<usize> {
    let ids = ["_hi", "_mid", ""].map(|suffix| format!("{stem}{suffix}"));
    let mut bounds = [f32::INFINITY; 6];
    bounds[3..].fill(f32::NEG_INFINITY);
    for id in &ids {
        let file = format!("{id}.zdr");
        let bytes = fs::read(path.join("addon").join(&file))?;
        if bytes.len() < 92
            || !bytes.starts_with(b"RSC8\xb1")
            || hashes[&file] != digest(&bytes)
        {
            return Err(format!("Invalid wheel file {file}").into());
        }
        for (axis, x) in bounds.iter_mut().enumerate() {
            let v = f32::from_bits(u(&bytes, 64 + axis * 4 + if axis >= 3 { 4 } else { 0 }));
            *x = if axis < 3 { x.min(v) } else { x.max(v) }
        }
    }
    let arch = graph.copy(d, reg)[0];
    let lod = loc(q(&d.blocks[arch].1, 24)).0;
    let names = loc(q(&d.blocks[lod].1, 16)).0;
    for (i, id) in ids.iter().enumerate() {
        set(&mut d.blocks[names].1, i * 8, h(id));
    }
    let row = &mut d.blocks[arch].1;
    set(row, 8, h(stem));
    for (axis, v) in bounds.into_iter().enumerate() {
        put(
            row,
            80 + axis * 4 + if axis >= 3 { 4 } else { 0 },
            v.to_bits(),
        )
    }
    Ok(arch)
}

/// The numbers of all parts and components, from the records of the game and of the imported cars.
fn part_numbers(d: &Doc, cat: &[u8]) -> HashSet<u32> {
    const PART: u32 = 0xcaef606;
    const PART_SIZE: usize = 72;
    let numbers = |kind: u32, block: &[u8]| -> Vec<u32> {
        let size = if kind == PART { PART_SIZE } else { block.len().max(1) };
        block
            .chunks_exact(size)
            .flat_map(|row| [0, 8].into_iter().filter(|at| at + 4 <= row.len()).map(|at| u(row, at)))
            .collect()
    };
    let mut taken: HashSet<u32> = d.blocks.iter().flat_map(|(kind, block)| numbers(*kind, block)).collect();
    let table = (q(cat, 56) - 0x50000000) as usize;
    for i in 0..u16at(cat, 76) {
        let at = table + 16 * i;
        let pos = (q(cat, at + 8) - 0x50000000) as usize;
        if let Some(block) = cat.get(pos..pos + u(cat, at + 4) as usize) {
            taken.extend(numbers(u(cat, at), block));
        }
    }
    taken
}

/// Registers the rims that every car can wear, each for the front and for the rear slot. No car lists them, so they
/// only show up where the Workshop menu puts them on. Returns the part of every rim.
pub(super) fn link_shared(d: &mut Doc, vi: &Path, path: &Path) -> Result<Value> {
    let manifest = rims::manifest(path);
    let layouts: BTreeMap<String, [Graph; 2]> = serde_json::from_str(include_str!("wheel-layout.json"))?;
    let reg = fs::read(vi.join("wheels/hash_a95e3468b8ac9fca.zmt"))?;
    let cat = fs::read(vi.join("wheels/_common/wheels.zmt"))?;
    // A search for the bare bytes would hit unrelated data by chance, so this only compares with real numbers.
    let mut taken = part_numbers(d, &cat);
    let mut free = |key: String| -> Result<u32> {
        let id = j(&key);
        if !taken.insert(id) {
            return Err(format!("Wheel part conflict: {key}").into());
        }
        Ok(id)
    };
    let mut refs = vec![];
    let mut parts = serde_json::Map::new();
    for (stem, resource) in manifest["resources"].as_object().ok_or("No shared rims")? {
        let template = resource["reference"].as_str().ok_or("No wheel reference")?;
        let [a, b] = layouts.get(template).ok_or("Unrecognized wheel reference")?;
        // The cars don't need the shared rims, so a damaged one is left out instead of stopping them all.
        let Ok(arch) = archetype(d, a, &reg, path, stem, &manifest["hashes"]) else {
            println!("workshop:Skipping damaged wheel {}", manifest["rims"][stem]["name"].as_str().unwrap_or(stem));
            continue;
        };
        refs.push(arch as u64);
        for (slot, name) in [(SLOTS[0], stem.clone()), (SLOTS[REAR_RIM], format!("{stem}_rear"))] {
            let roots = b.copy(d, &cat);
            let (part, comp) = (roots[0], roots[1]);
            let component = free(format!("{name}_component"))?;
            let id = free(name.clone())?;
            let ids = loc(q(&d.blocks[part].1, 40)).0;
            put(&mut d.blocks[part].1, 8, id);
            put(&mut d.blocks[part].1, 12, slot);
            put(&mut d.blocks[ids].1, 0, component);
            put(&mut d.blocks[comp].1, 8, component);
            bind_drawable(&mut d.blocks[comp].1, template, stem, false)?;
            refs.extend([comp as u64, part as u64]);
            parts.insert(name, json!(id));
        }
    }
    d.root(&refs);
    Ok(Value::Object(parts))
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
            let slot = u(r, 12);
            if SLOTS.contains(&slot) || AXLE_SLOTS.contains(&slot) {
                slots.insert(u(r, 8), slot);
            }
        }
    }
    let stems = stems(name);
    let measures = manifest["resources"][&stems[0]].get("measurements");
    let rear_measures = &manifest["resources"][&stems[REAR_RIM]]["measurements"];
    let mut refs = vec![];
    let mut assigned = [None; SLOTS.len()];
    let taken: Vec<u8> = d
        .blocks
        .iter()
        .flat_map(|(_, b)| b.iter().copied())
        .collect();
    let mut used = HashSet::new();
    let mut reference_parts = vec![];
    for (k, stem) in stems.iter().enumerate() {
        let resource = &manifest["resources"][stem];
        if k >= REAR_RIM && resource.is_null() {
            continue;
        }
        let template = resource["reference"].as_str().ok_or("No wheel reference")?;
        // A rear rim without a tyre of its own comes from the game's rear layout.
        let rear_layout = k == REAR_RIM && manifest["resources"][&stems[REAR_TYRE]].is_null();
        let part_name = if rear_layout {
            format!("{template}_rear")
        } else {
            template.to_string()
        };
        let [a, b] = layouts
            .get(&part_name)
            .ok_or("Unrecognized wheel reference")?;
        let arch = archetype(d, a, &reg, path, stem, &manifest["hashes"])?;
        let roots = b.copy(d, &cat);
        let (part, comp) = (roots[0], roots[1]);
        // The rear parts are copies of the front ones, moved to the rear slot.
        let slot = if rear_layout { SLOTS[k] } else { SLOTS[k % 2] };
        if u(&d.blocks[part].1, 12) != slot {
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
        let pid = fresh(j(&part_name).wrapping_add(k as u32 / 2))?;
        let id = if measures.is_some() {
            let key = j(stem);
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
        assigned[k] = Some(id);
        let ids = loc(q(&d.blocks[part].1, 40)).0;
        put(&mut d.blocks[part].1, 8, id);
        put(&mut d.blocks[ids].1, 0, private);
        put(&mut d.blocks[comp].1, 8, private);
        let reference = native || reference_drawable(resource)?;
        if reference && !native {
            reference_parts.push(stem.clone());
        }
        bind_drawable(&mut d.blocks[comp].1, template, stem, reference)?;
        refs.extend([arch as u64, comp as u64, part as u64])
    }
    let [Some(rim), Some(tyre), rear @ ..] = assigned else {
        return Err("Missing wheel part".into());
    };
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
    let rim_step = manifest["rim_step"] == true;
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
                let removed = listed - ids.len();
                dropped += removed;
                match own_wheels(&ids, &slots, [rim, tyre], rear, measures.is_some())? {
                    Some(own) => {
                        ids = own;
                        ids.extend(rim_step.then(|| j(RIM_STEP)));
                        count += 1;
                    }
                    None if removed == 0 => continue,
                    None => {}
                }
                d.replace(&mut row, 32, 0x4a, 4, 4, &pack(ids));
            } else if measures.is_some() {
                let mut groups: Vec<u8> = d
                    .array(&row, 48, 64)
                    .chunks_exact(64)
                    .filter(|g| !SLOTS.contains(&u(g, 0)) && !AXLE_SLOTS.contains(&u(g, 0)))
                    .flatten()
                    .copied()
                    .collect();
                for (slot, id) in SLOTS.into_iter().zip(assigned) {
                    let Some(id) = id else { continue };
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
        if let (144, Some(measures)) = (size, measures) {
            let mut ids = d.ids(&group, 40);
            ids.extend(assigned.into_iter().flatten());
            d.replace(&mut group, 40, 0x4a, 4, 4, &pack(ids));
            d.blocks[gb].1[go..go + 208].copy_from_slice(&group);
            fit(d, name, measurements(measures, rear_measures)?)?;
            if rim_step {
                set_rim_share(d, name)?
            }
        }
    }
    if count == 0 {
        return Err("Missing wheel profiles".into());
    }
    d.root(&refs);
    let mut report = json!({"parts":{"rim":rim,"tyre":tyre},"refs":refs,"measurements":measures});
    for (key, id) in ["rear_rim", "rear_tyre"].into_iter().zip(rear) {
        if let Some(id) = id {
            report["parts"][key] = json!(id);
        }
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

// Measured pairs replace both group choices. Some native profiles list
// only one slot even when the group supplies both.
/// Puts the car's own wheels in place of the stock ones in a list of parts. The donor's parts for a single axle go too,
/// because the game would draw them instead. `None` leaves a list without wheels alone.
fn own_wheels(
    ids: &[u32],
    slots: &HashMap<u32, u32>,
    pair: [u32; 2],
    rear: [Option<u32>; 2],
    measured: bool,
) -> Result<Option<Vec<u32>>> {
    let mut seen = [0; 2];
    let mut out = vec![];
    for &id in ids {
        match slots.get(&id) {
            None => out.push(id),
            Some(slot) => {
                if let Some(k) = SLOTS[..pair.len()].iter().position(|s| s == slot) {
                    out.push(pair[k]);
                    seen[k] += 1;
                }
            }
        }
    }
    if !complete_pair(&mut out, seen, pair, measured)? {
        return Ok(None);
    }
    out.extend(rear.into_iter().flatten());
    Ok(Some(out))
}

#[test]
fn own_wheels_replace_every_stock_wheel() -> Result<()> {
    // Stock parts: rim 1, tyre 2, rear rim 3, rear tyre 4 and front rim 5. Part 9 is not a wheel.
    let slots = [
        (1, SLOTS[0]),
        (2, SLOTS[1]),
        (3, SLOTS[2]),
        (4, SLOTS[3]),
        (5, AXLE_SLOTS[0]),
    ]
    .into();
    let own = |ids: &[u32], rear| own_wheels(ids, &slots, [11, 12], rear, true);
    let (none, rim, both) = ([None; 2], [Some(13), None], [Some(13), Some(14)]);
    assert_eq!(own(&[1, 9, 2], none)?, Some(vec![11, 9, 12]));
    assert_eq!(own(&[3, 1, 9, 2, 4, 5], none)?, Some(vec![11, 9, 12]));
    assert_eq!(own(&[3, 1, 9, 2, 4], rim)?, Some(vec![11, 9, 12, 13]));
    assert_eq!(own(&[3, 1, 9, 2, 4], both)?, Some(vec![11, 9, 12, 13, 14]));
    assert_eq!(own(&[2, 9], rim)?, Some(vec![12, 9, 11, 13]));
    assert_eq!(own(&[9], both)?, None);
    Ok(())
}

fn complete_pair(
    ids: &mut Vec<u32>,
    seen: [usize; 2],
    assigned: [u32; 2],
    measured: bool,
) -> Result<bool> {
    match seen {
        [0, 0] => return Ok(false),
        [1, 1] => {}
        [1, 0] if measured => ids.push(assigned[1]),
        [0, 1] if measured => ids.push(assigned[0]),
        _ => return Err("Ambiguous wheel pair".into()),
    }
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
        assert!(complete_pair(&mut ids, seen, [7, 8], false).is_err());
        assert!(complete_pair(&mut ids, seen, [7, 8], true).unwrap());
        assert_eq!(ids, [first, missing]);
    }
    assert!(!complete_pair(&mut vec![], [0, 0], [7, 8], true).unwrap());
    assert!(complete_pair(&mut vec![], [2, 1], [7, 8], true).is_err());
}

#[test]
fn motorbike_axle_dimensions_work_for_two_wheels() -> Result<()> {
    let rows = ["lf", "lr"].map(|c| {
        json!({
            "bone": format!("wheel_{c}"),
            "radius": 0.239,
            "width": if c == "lf" { 0.118 } else { 0.149 },
            "source": DISC_SOURCE
        })
    });
    let report = json!({"wheels": rows});
    let axles = dimensions(&report, 1.0).unwrap();
    assert_eq!(axles, [[0.239, 0.118], [0.239, 0.149]]);
    assert_eq!(
        from_manifest(&format!("wheel_axles = {}", json!(axles)))?,
        Some(axles)
    );
    Ok(())
}
