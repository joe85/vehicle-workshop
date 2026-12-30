//! Shared handling.meta import, editor and catalog field definitions.
//! Offsets and component sizes are for the digest-pinned 1.0.2.1 catalog.
use super::*;

mod transmission;

pub const FILE: &str = "workshop-tune.json";
pub type Tune = BTreeMap<String, f64>;

// Keep numeric overrides in the original flat format. No donor means automatic selection.
#[derive(Default, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Settings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub donor: Option<String>,
    #[serde(flatten)]
    pub values: Tune,
}

impl Settings {
    pub fn is_empty(&self) -> bool {
        self.donor.is_none() && self.values.is_empty()
    }
}

#[derive(Clone, Copy)]
enum Component {
    Body,
    Driving,
    Engine,
    Suspension,
}
use Component::*;

impl Component {
    fn layout(self) -> (usize, usize) {
        match self {
            Body => (65, 208),
            Driving => (86, 528),
            Engine => (93, 352),
            Suspension => (96, 72),
        }
    }
}

struct Field {
    key: &'static str,
    component: Component,
    offset: usize,
    min: f64,
    max: f64,
    scale: f64,
}

impl Field {
    const fn new(
        key: &'static str,
        component: Component,
        offset: usize,
        min: f64,
        max: f64,
        scale: f64,
    ) -> Self {
        Self {
            key,
            component,
            offset,
            min,
            max,
            scale,
        }
    }

    fn xml(&self) -> Option<(&str, &str)> {
        // VI engine coefficients aren't equivalent to GTA V drive force or drive inertia.
        if matches!(self.key, "fEngineTorqueMultiplier" | "fEngineInertia") {
            return None;
        }
        Some(self.key.split_once('.').unwrap_or((self.key, "value")))
    }

    fn accepts(&self, v: f64) -> bool {
        (self.min..=self.max).contains(&v)
    }

    fn values(&self, p: &Pools, links: &[u64]) -> Result<Vec<f64>> {
        let (pool, size) = self.component.layout();
        let link = link_index(links, pool)?;
        let data = read(p, links[link], size);
        Ok(vec![f32::from_bits(u(&data, self.offset)) as f64 / self.scale])
    }
}

const FIELDS: &[Field] = &[
    // VI uses fDriveBias at 96. The similarly named front/rear slots are zero in stock data.
    Field::new("fDriveBiasFront", Driving, 96, 0., 1., 1.),
    Field::new("fEngineTorqueMultiplier", Engine, 32, 1., 3000., 1.),
    Field::new("fEngineInertia", Engine, 24, 0.01, 5., 1.),
    Field::new("fInitialDragCoeff", Body, 12, 0., 100., 0.0001),
    Field::new(
        "fSteeringLock",
        Driving,
        8,
        0.,
        90.,
        std::f64::consts::PI / 180.,
    ),
    Field::new("fTractionBiasFront", Driving, 256, 0., 1., 1.),
    Field::new("fLowSpeedTractionLossMult", Driving, 264, 0., 10., 1.),
    Field::new("fBrakeForce", Driving, 180, 0., 10., 1.),
    Field::new("fBrakeBiasFront", Driving, 184, 0., 1., 1.),
    Field::new("fHandBrakeForce", Driving, 204, 0., 10., 1.),
    Field::new("fMass", Body, 8, 1., 200000., 1.),
    Field::new("vecCentreOfMassOffset.x", Body, 32, -2., 2., 1.),
    Field::new("vecCentreOfMassOffset.y", Body, 36, -3., 3., 1.),
    Field::new("vecCentreOfMassOffset.z", Body, 40, -2., 2., 1.),
    Field::new("vecInertiaMultiplier.x", Body, 48, 0.01, 10., 1.),
    Field::new("vecInertiaMultiplier.y", Body, 52, 0.01, 10., 1.),
    Field::new("vecInertiaMultiplier.z", Body, 56, 0.01, 10., 1.),
    Field::new("fOilVolume", Engine, 72, 0., 1000., 1.),
];

pub fn validate(tune: &Tune) -> Result<()> {
    transmission::overrides(tune)?;
    for (key, &v) in tune {
        if transmission::is_key(key) {
            continue;
        }
        if !FIELDS.iter().any(|f| f.key == key && f.accepts(v)) {
            return Err(format!("Invalid handling setting {key} = {v}").into());
        }
    }
    Ok(())
}

pub fn load(source: &Path) -> Result<Settings> {
    let path = source.join(FILE);
    if !path.try_exists()? {
        return Ok(Settings::default());
    }
    install::plain(&path)?;
    let mut tune: Settings = serde_json::from_slice(&fs::read(path)?)?;
    // Ignore retired v0.1.2 overrides on disk. Keep rejecting unknown settings
    // and new attempts to edit the donor's suspension.
    for key in [
        "fSuspensionCompDamp",
        "fSuspensionReboundDamp",
        "fSuspensionUpperLimit",
        "fSuspensionLowerLimit",
        "fSuspensionRaise",
        "fAntiRollBarForce",
    ] {
        tune.values.remove(key);
    }
    validate(&tune.values)?;
    Ok(tune)
}

const AXLE_SIZE: usize = 240;
const AXLE_POOL: usize = 105;
fn axles<'a>(p: &'a Pools, data: &[u8]) -> Result<&'a [u8]> {
    let (pool, start) = loc(q(data, 8));
    let n = u16at(data, 16);
    if pool != AXLE_POOL || n == 0 || n != u16at(data, 18) {
        return Err("Unexpected suspension array".into());
    }
    p[pool]
        .get(start..start + n * AXLE_SIZE)
        .ok_or_else(|| "Invalid suspension array".into())
}

// Applied only for cars whose source declares hydraulics. Not exposed as a user tune.
const SUSPENSION: &[Field] = &[
    Field::new("fSuspensionCompDamp", Suspension, 8, 0., 20., 0.1),
    Field::new("fSuspensionReboundDamp", Suspension, 12, 0., 20., 0.1),
    Field::new("fSuspensionUpperLimit", Suspension, 140, 0., 1., 1.),
    Field::new("fSuspensionLowerLimit", Suspension, 144, -1., 0., 1.),
    Field::new("fSuspensionRaise", Suspension, 156, -0.5, 0.5, 1.),
    Field::new("fAntiRollBarForce", Suspension, 172, 0., 10., 1.),
];

fn link_index(links: &[u64], pool: usize) -> Result<usize> {
    links
        .iter()
        .position(|&r| loc(r).0 == pool)
        .ok_or_else(|| format!("Missing handling component {pool}").into())
}

pub(super) fn apply(p: &mut Pools, links: &mut [u64], params: &Value) -> Result<()> {
    transmission::apply(p, links, params)?;
    // Older installed packages can still supply suspension keys. Only clone
    // components in FIELDS so those packages keep their donor suspension too.
    let mut cloned = HashSet::new();
    for f in FIELDS {
        let Some(value) = params[f.key].as_f64() else {
            continue;
        };
        if !f.accepts(value) {
            return Err(format!("Out of range handling setting {}", f.key).into());
        }
        let (pool, size) = f.component.layout();
        let idx = link_index(links, pool)?;
        if cloned.insert(pool) {
            let data = read(p, links[idx], size);
            links[idx] = push(p, pool, &data, 16)
        }
        let start = loc(links[idx]).1;
        let bits = ((value * f.scale) as f32).to_bits();
        put(&mut p[pool], start + f.offset, bits);
        // Native three-component vectors repeat X in the fourth SIMD lane.
        if f.key.ends_with(".x") {
            put(&mut p[pool], start + f.offset + 12, bits)
        }
    }
    if params["__hydraulics"].as_f64().is_none() {
        return Ok(());
    }
    for f in SUSPENSION {
        let Some(value) = params[f.key].as_f64() else { continue };
        if !f.accepts(value) {
            return Err(format!("Out of range handling setting {}", f.key).into());
        }
        let (pool, size) = f.component.layout();
        let idx = link_index(links, pool)?;
        if cloned.insert(pool) {
            let mut data = read(p, links[idx], size);
            let copy = axles(p, &data)?.to_vec();
            set(&mut data, 8, push(p, AXLE_POOL, &copy, 16));
            // Pool 96 is a packed array of 72-byte records. Aligning to 16
            // inserts a gap before every other record and breaks game loading.
            links[idx] = push(p, pool, &data, 8);
        }
        let start = loc(links[idx]).1;
        let bits = ((value * f.scale) as f32).to_bits();
        let base = loc(q(&p[pool], start + 8)).1;
        for axle in 0..u16at(&p[pool], start + 16) {
            put(&mut p[AXLE_POOL], base + axle * AXLE_SIZE + f.offset, bits);
        }
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Profile {
    pub values: Tune,
    matched: Option<String>,
    skipped: Vec<String>,
}

pub(super) fn profile(source: &Path, base: &str, id: &str, kind: Kind) -> Result<Profile> {
    let car = kind != Kind::Other;
    let mut profile = Profile::default();
    let path = source.join("handling.meta");
    if !path.try_exists()? {
        return Ok(profile);
    }
    let xml = fs::read_to_string(path)?;
    let xml = rageconv::gta5::MetaXml::new(&xml);
    let doc = xml.parse()?;
    let rows: Vec<_> = doc
        .descendants()
        .filter(|n| n.has_tag_name("Item") && !text(*n, "handlingName").is_empty())
        .collect();
    // A multi-vehicle archive must never silently borrow another vehicle's settings.
    let key = if id.is_empty() { base } else { id };
    let mut matches = rows
        .iter()
        .filter(|n| text(**n, "handlingName").eq_ignore_ascii_case(key));
    let row = matches
        .next()
        .or_else(|| (id.is_empty() && car && rows.len() == 1).then(|| &rows[0]));
    let Some(&row) = row else { return Ok(profile) };
    if matches.next().is_some() {
        return Err("Ambiguous handling ID".into());
    }
    profile.matched = Some(text(row, "handlingName").into());
    // Suspension requires an exact match, even when ordinary tuning can
    // fall back to the sole row when the model has no handling ID.
    let suspension = kind == Kind::HydraulicCar && text(row, "handlingName").eq_ignore_ascii_case(key);
    for node in row
        .children()
        .filter(|n| n.is_element() && !n.has_tag_name("handlingName"))
    {
        let tag = node.tag_name().name();
        if suspension && SUSPENSION.iter().any(|f| f.key == tag) {
            if let Some(v) = number(node, "value") {
                profile.values.entry(tag.into()).or_insert(v);
            }
            continue;
        }
        let mut used = false;
        for f in FIELDS {
            if !car
                && !matches!(
                    f.key,
                    "fMass"
                        | "fDriveBiasFront"
                        | "fBrakeForce"
                        | "fHandBrakeForce"
                        | "fSteeringLock"
                        | "fLowSpeedTractionLossMult"
                        | "fOilVolume"
                )
            {
                continue;
            }
            let Some((field, attr)) = f.xml() else {
                continue;
            };
            if field != tag {
                continue;
            }
            used = true;
            if let Some(v) = number(node, attr).filter(|&v| f.accepts(v)) {
                profile.values.insert(f.key.into(), v);
            } else {
                profile.skipped.push(format!("{} (invalid value)", f.key));
            }
        }
        if !used {
            profile.skipped.push(tag.to_owned())
        }
    }
    Ok(profile)
}

pub fn describe(
    vi: &Path,
    source: &Path,
    base: &str,
    layouts: &BTreeMap<String, Layout>,
) -> Result<Value> {
    let (recommended, id, ..) = vehicle::select(vi, source, base, layouts)?;
    if !layouts[&recommended].group.starts_with("cars_") || !vehicle::car_donor(vi, layouts, &recommended) {
        return Err("Tuning requires a car with a supported handling profile.".into());
    }
    let profile = profile(source, base, &id, Kind::Car)?;
    let tune = load(source)?;
    let (_, p, _) = catalog(vi)?;
    let selected = tune.donor.as_ref().unwrap_or(&recommended);
    let heads: HashMap<_,_> = refs(&p, q(&p[62], 0), u16at(&p[62], 8))
        .into_iter().map(|r| read(&p, r, 72)).map(|h| (u(&h,8),h)).collect();
    let mut donors = BTreeMap::new();
    for name in layouts.keys().filter(|n| vehicle::car_donor(vi, layouts, n)) {
        let head = heads.get(&donors::handling_key(name)).ok_or("Missing handling donor")?;
        let links = components(&p, head);
        let mut fields = Vec::new();
        for f in FIELDS {
            let donor = f.values(&p, &links)?;
            fields.push(json!({"key":f.key,"min":f.min,"max":f.max,"donor":donor,"source":profile.values.get(f.key)}));
        }
        donors.insert(name, json!({"fields":fields,"wheels":donors::CARS[name].wheels,"transmission":transmission::describe(&p,&links)?}));
    }
    let current = donors.get(selected).ok_or("Unsupported car donor")?;
    Ok(json!({
        "donor":selected, "recommended":recommended, "donorOverride":tune.donor, "donors":donors,
        "handling":profile.matched, "skipped":profile.skipped, "overrides":tune.values,
        "fields":current["fields"], "transmission":current["transmission"]
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hydraulic_cars_keep_suspension_records_contiguous() -> Result<()> {
        let mut p = vec![vec![]; AXLE_POOL + 1];
        p[AXLE_POOL] = vec![0; 2 * AXLE_SIZE];
        let (pool, size) = Suspension.layout();
        let mut donor = vec![0; size];
        set(&mut donor, 8, AXLE_POOL as u64);
        put(&mut donor, 16, 2 | (2 << 16));
        p[pool] = donor.repeat(2);
        for index in 2..=3 {
            let mut links = [pool as u64];
            apply(&mut p, &mut links, &json!({"__hydraulics":1, "fSuspensionRaise":0.03}))?;
            assert_eq!(loc(links[0]), (pool, index * size));
            assert_eq!(p[pool].len(), (index + 1) * size);
        }
        Ok(())
    }

    #[test]
    fn source_selection_vectors_and_invalid_fields() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let src = tmp.path();
        assert!(profile(src, "sample", "", Kind::Car)?.values.is_empty());
        let path = src.join("handling.meta");
        fs::write(
            &path,
            r#"<root><Item><handlingName>OTHER</handlingName><fMass value="3000"/></Item>
          <Item><handlingName>DEMO</handlingName><fMass value="1380"/><fBrakeBiasFront value="0.6"/>
          <fDriveBiasFront value="NaN"/><vecCentreOfMassOffset x="-0.1" y="0.25" z="3"/>
          <fEngineInertia value="1.5"/><fTractionBiasFront value="2"/></Item></root>"#,
        )?;
        let selected = profile(src, "other", "demo", Kind::Car)?;
        assert_eq!(
            serde_json::to_value(&selected.values)?,
            json!({"fMass":1380.0,"fBrakeBiasFront":0.6,"vecCentreOfMassOffset.x":-0.1,"vecCentreOfMassOffset.y":0.25})
        );
        assert_eq!(selected.skipped.len(), 4);
        assert_eq!(profile(src, "demo", "", Kind::Car)?.values, selected.values);
        assert!(profile(src, "other", "missing", Kind::Car)?.values.is_empty());
        assert!(profile(src, "unknown", "", Kind::Car)?.values.is_empty());
        assert_eq!(profile(src, "other", "demo", Kind::Other)?.values.len(), 1);
        fs::write(
            &path,
            "<Item><handlingName>ONE</handlingName><fMass value=\"890\"/></Item>",
        )?;
        assert_eq!(profile(src, "model", "", Kind::Car)?.values["fMass"], 890.);
        Ok(())
    }

    #[test]
    fn extra_close_keeps_the_parent_handling_values_and_source_file() -> Result<()> {
        let input = r#"<Item type="CHandlingData"><handlingName>CAR</handlingName>
            <fMass value="1450" /><SubHandlingData><Item type="NULL" /></SubHandlingData>
            <Item type="CCarHandlingData"><fMass value="500" /></Item>
            </SubHandlingData></Item>"#;
        let invalid = "<Item><SubHandlingData></SubHandlingData><bad></SubHandlingData></Item>";
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("handling.meta");
        fs::write(&path, input)?;
        assert_eq!(profile(dir.path(), "car", "CAR", Kind::Car)?.values["fMass"], 1450.);
        assert_eq!(fs::read_to_string(&path)?, input);
        fs::write(&path, invalid)?;
        assert!(profile(dir.path(), "car", "CAR", Kind::Car).is_err());
        Ok(())
    }

    #[test]
    fn imports_drag_but_reserves_suspension_for_matching_hydraulic_cars() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        fs::write(
            tmp.path().join("handling.meta"),
            r#"<Item><handlingName>TEST</handlingName>
            <fDriveBiasFront value="1"/><fInitialDragCoeff value="8.5"/>
            <fBrakeBiasFront value="0.45"/><fTractionBiasFront value="0.5"/>
            <fSuspensionCompDamp value="1"/><fSuspensionReboundDamp value="2"/>
            <fSuspensionUpperLimit value="0.1"/><fSuspensionLowerLimit value="-0.1"/>
            <fSuspensionRaise value="0"/><fAntiRollBarForce value="0.9"/>
            <vecInertiaMultiplier x="1" y="1" z="1.5"/></Item>"#,
        )?;
        let imported = profile(tmp.path(), "test", "", Kind::Car)?;
        let hydraulic = profile(tmp.path(), "other", "test", Kind::HydraulicCar)?;
        assert_eq!(hydraulic.values.len(), imported.values.len() + SUSPENSION.len());
        assert_eq!(hydraulic.values["fSuspensionLowerLimit"], -0.1);
        assert_eq!(hydraulic.values["fAntiRollBarForce"], 0.9);
        let fallback = profile(tmp.path(), "other", "", Kind::HydraulicCar)?;
        assert_eq!(fallback.values, imported.values);
        assert_eq!(
            imported.skipped,
            [
                "fSuspensionCompDamp",
                "fSuspensionReboundDamp",
                "fSuspensionUpperLimit",
                "fSuspensionLowerLimit",
                "fSuspensionRaise",
                "fAntiRollBarForce",
            ]
        );
        assert_eq!(
            serde_json::to_value(imported.values)?,
            json!({"fInitialDragCoeff":8.5,
                "fDriveBiasFront":1.0,"fBrakeBiasFront":0.45,"fTractionBiasFront":0.5,
                "vecInertiaMultiplier.x":1.0,"vecInertiaMultiplier.y":1.0,"vecInertiaMultiplier.z":1.5})
        );
        Ok(())
    }

    #[test]
    fn invalid_edits_are_rejected() {
        for (key, v) in [
            ("fMass", f64::NAN),
            ("fMass", -1.),
            ("fBrakeBiasFront", 1.1),
            ("fDriveForce", 1.),
        ] {
            assert!(validate(&Tune::from([(key.to_string(), v)])).is_err())
        }
    }

    #[test]
    fn legacy_tunes_keep_supported_edits_and_reject_new_suspension_edits() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join(FILE);
        let legacy = json!({
            "fMass": 1420.0, "fDriveBiasFront": 1.0,
            "fSuspensionCompDamp": 1.2, "fSuspensionReboundDamp": 2.1,
            "fSuspensionUpperLimit": 0.09, "fSuspensionLowerLimit": -0.1,
            "fSuspensionRaise": 0.05, "fAntiRollBarForce": 0.8
        });
        let bytes = serde_json::to_vec(&legacy)?;
        fs::write(&path, &bytes)?;
        assert!(validate(&serde_json::from_slice(&bytes)?).is_err());
        assert_eq!(
            serde_json::to_value(load(tmp.path())?)?,
            json!({"fMass": 1420.0, "fDriveBiasFront": 1.0})
        );
        assert_eq!(fs::read(&path)?, bytes);
        fs::write(&path, r#"{"fSuspensionRaise":0.1,"unknown":1}"#)?;
        assert!(load(tmp.path()).is_err());
        Ok(())
    }

    #[test]
    fn old_profiles_reuse_donor_suspension_and_preserve_body_units() -> Result<()> {
        let mut p = vec![vec![]; 121];
        let mut component = [0; 72];
        let ptr = push(&mut p, 105, &[1; 480], 16);
        set(&mut component, 8, ptr);
        put(&mut component, 16, 0x20002);
        let suspension = push(&mut p, 96, &component, 8);
        let donor = [suspension, push(&mut p, 65, &[0; 208], 16)];
        for _ in 0..2 {
            let mut links = donor;
            apply(
                &mut p,
                &mut links,
                &json!({"fSuspensionRaise":0.05,"fSuspensionReboundDamp":2.1,
                    "fAntiRollBarForce":0.7,"fInitialDragCoeff":9.5,"vecCentreOfMassOffset.x":-0.11}),
            )?;
            assert_eq!(links[0], suspension);
            assert_eq!(p[96], component);
            assert_eq!(p[105], [1; 480]);
            let body = read(&p, links[1], 208);
            assert_eq!(u(&body, 12), 0.00095f32.to_bits());
            assert_eq!(u(&body, 32), (-0.11f32).to_bits());
            assert_eq!(u(&body, 44), u(&body, 32));
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires WORKSHOP_REFERENCE_DIR"]
    fn every_car_supports_private_tuning() -> Result<()> {
        let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
        let (_, mut p, _) = catalog(&vi)?;
        for (t, l) in layouts() {
            if !l.group.starts_with("cars_") {
                continue;
            }
            assert!(ai_path(&vi, &t).is_file(), "{t}");
            let head = refs(&p, q(&p[62], 0), u16at(&p[62], 8))
                .into_iter()
                .map(|r| read(&p, r, 72))
                .find(|h| u(h, 8) == j(&t))
                .unwrap();
            let orig = components(&p, &head);
            let mut links = orig.clone();
            let mut tune = json!({});
            for f in FIELDS {
                let defaults = f.values(&p, &orig)?;
                assert!(
                    defaults.iter().all(|&v| f.accepts(v)),
                    "{t} {} {defaults:?}",
                    f.key
                );
                tune[f.key] = json!((f.max + f.min) * 0.5);
            }
            let gearbox = transmission::describe(&p, &orig)?;
            assert_eq!(gearbox["finalDrive"], -1.0);
            tune["gearCount"] = json!(3);
            for (i, v) in [-3., 3.5, 2., 1.].iter().enumerate() {
                tune[format!("gearRatio.{i}")] = json!(v);
            }
            let before = p.clone();
            apply(&mut p, &mut links, &tune)?;
            let edited = transmission::describe(&p, &links)?;
            assert_eq!(edited["ratios"], json!([-3., 3.5, 2., 1.]));
            let suspension = link_index(&orig, 96)?;
            assert_eq!(links[suspension], orig[suspension]);
            assert_eq!(p[96], before[96]);
            assert_eq!(p[105], before[105]);
            assert_eq!(edited["maxSpeed"], gearbox["maxSpeed"]);
            assert_eq!(transmission::describe(&p, &orig)?, gearbox);
            for (pool, bytes) in before.iter().enumerate() {
                assert!(p[pool].starts_with(bytes))
            }
            for f in FIELDS {
                let expected = tune[f.key].as_f64().unwrap();
                assert!(
                    f.values(&p, &links)?
                        .iter()
                        .all(|v| (v - expected).abs() < 0.001),
                    "{t} {}",
                    f.key
                );
            }
        }
        Ok(())
    }
}
