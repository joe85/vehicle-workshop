//! Shared handling.meta import, editor and catalog field definitions.
//! Offsets and component sizes are for the digest-pinned 1.0.2.1 catalog.
use super::*;

mod transmission;

pub const FILE: &str = "workshop-tune.json";
pub type Tune = BTreeMap<String, f64>;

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
        let decode = |bytes: &[u8]| f32::from_bits(u(bytes, self.offset)) as f64 / self.scale;
        if matches!(self.component, Suspension) {
            Ok(axles(p, &data)?
                .chunks_exact(AXLE_SIZE)
                .map(decode)
                .collect())
        } else {
            Ok(vec![decode(&data)])
        }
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
    Field::new("fSuspensionCompDamp", Suspension, 8, 0., 20., 0.1),
    Field::new("fSuspensionReboundDamp", Suspension, 12, 0., 20., 0.1),
    Field::new("fSuspensionUpperLimit", Suspension, 140, 0., 1., 1.),
    Field::new("fSuspensionLowerLimit", Suspension, 144, -1., 0., 1.),
    Field::new("fSuspensionRaise", Suspension, 156, -0.5, 0.5, 1.),
    Field::new("fAntiRollBarForce", Suspension, 172, 0., 10., 1.),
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

pub fn load(source: &Path) -> Result<Tune> {
    let path = source.join(FILE);
    if !path.try_exists()? {
        return Ok(Tune::new());
    }
    install::plain(&path)?;
    let tune = serde_json::from_slice(&fs::read(path)?)?;
    validate(&tune)?;
    Ok(tune)
}

fn link_index(links: &[u64], pool: usize) -> Result<usize> {
    links
        .iter()
        .position(|&r| loc(r).0 == pool)
        .ok_or_else(|| format!("Missing handling component {pool}").into())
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

pub(super) fn apply(p: &mut Pools, links: &mut [u64], params: &Value) -> Result<()> {
    transmission::apply(p, links, params)?;
    // Copy each component once. Axle records are shared through another pointer.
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
            let mut data = read(p, links[idx], size);
            if matches!(f.component, Suspension) {
                let copy = axles(p, &data)?.to_vec();
                set(&mut data, 8, push(p, AXLE_POOL, &copy, 16));
            }
            links[idx] = push(p, pool, &data, 16)
        }
        let start = loc(links[idx]).1;
        let bits = ((value * f.scale) as f32).to_bits();
        if matches!(f.component, Suspension) {
            let base = loc(q(&p[pool], start + 8)).1;
            for axle in 0..u16at(&p[pool], start + 16) {
                put(&mut p[AXLE_POOL], base + axle * AXLE_SIZE + f.offset, bits)
            }
        } else {
            put(&mut p[pool], start + f.offset, bits);
            // Native three-component vectors repeat X in the fourth SIMD lane.
            if f.key.ends_with(".x") {
                put(&mut p[pool], start + f.offset + 12, bits)
            }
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

pub(super) fn profile(source: &Path, base: &str, id: &str, car: bool) -> Result<Profile> {
    let mut profile = Profile::default();
    let path = source.join("handling.meta");
    if !path.try_exists()? {
        return Ok(profile);
    }
    let xml = fs::read_to_string(path)?;
    let doc = roxmltree::Document::parse(&xml)?;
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
    for node in row
        .children()
        .filter(|n| n.is_element() && !n.has_tag_name("handlingName"))
    {
        let tag = node.tag_name().name();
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
    let (t, id, ..) = vehicle::select(vi, source, base, layouts)?;
    if !layouts[&t].group.starts_with("cars_") || !ai_path(vi, &t).is_file() {
        return Err("Tuning requires a car with a supported handling profile.".into());
    }
    let profile = profile(source, base, &id, true)?;
    let tune = load(source)?;
    let (_, p, _) = catalog(vi)?;
    let head = refs(&p, q(&p[62], 0), u16at(&p[62], 8))
        .into_iter()
        .map(|r| read(&p, r, 72))
        .find(|h| u(h, 8) == j(&t))
        .ok_or("Missing handling donor")?;
    let links = components(&p, &head);
    let mut fields = Vec::new();
    for f in FIELDS {
        let donor = f.values(&p, &links)?;
        fields.push(json!({"key":f.key,"min":f.min,"max":f.max,"donor":donor,"source":profile.values.get(f.key)}));
    }
    Ok(
        json!({"donor":t,"handling":profile.matched,"skipped":profile.skipped,"fields":fields,"overrides":tune,"transmission":transmission::describe(&p,&links)?}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_selection_vectors_and_invalid_fields() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let src = tmp.path();
        assert!(profile(src, "sample", "", true)?.values.is_empty());
        let path = src.join("handling.meta");
        fs::write(
            &path,
            r#"<root><Item><handlingName>OTHER</handlingName><fMass value="3000"/></Item>
          <Item><handlingName>DEMO</handlingName><fMass value="1380"/><fBrakeBiasFront value="0.6"/>
          <fDriveBiasFront value="NaN"/><vecCentreOfMassOffset x="-0.1" y="0.25" z="3"/>
          <fEngineInertia value="1.5"/><fTractionBiasFront value="2"/></Item></root>"#,
        )?;
        let selected = profile(src, "other", "demo", true)?;
        assert_eq!(
            serde_json::to_value(&selected.values)?,
            json!({"fMass":1380.0,"fBrakeBiasFront":0.6,"vecCentreOfMassOffset.x":-0.1,"vecCentreOfMassOffset.y":0.25})
        );
        assert_eq!(selected.skipped.len(), 4);
        assert_eq!(profile(src, "demo", "", true)?.values, selected.values);
        assert!(profile(src, "other", "missing", true)?.values.is_empty());
        assert!(profile(src, "unknown", "", true)?.values.is_empty());
        assert_eq!(profile(src, "other", "demo", false)?.values.len(), 1);
        fs::write(
            &path,
            "<Item><handlingName>ONE</handlingName><fMass value=\"890\"/></Item>",
        )?;
        assert_eq!(profile(src, "model", "", true)?.values["fMass"], 890.);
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
    fn cloned_axles_preserve_untouched_data_and_units() -> Result<()> {
        let mut p = vec![vec![]; 121];
        let mut axle = vec![0; AXLE_SIZE * 2];
        put(&mut axle, 8, 0.28f32.to_bits());
        put(&mut axle, AXLE_SIZE + 8, 0.254f32.to_bits());
        let ptr = push(&mut p, AXLE_POOL, &axle, 16);
        let mut component = [0; 72];
        set(&mut component, 8, ptr);
        put(&mut component, 16, 0x20002);
        let mut links = [
            push(&mut p, 96, &component, 16),
            push(&mut p, 65, &[0; 208], 16),
        ];
        apply(
            &mut p,
            &mut links,
            &json!({"fSuspensionRaise":0.05,"fSuspensionReboundDamp":2.1,
           "fInitialDragCoeff":9.5,"vecCentreOfMassOffset.x":-0.11}),
        )?;
        assert_eq!(read(&p, ptr, axle.len()), axle);
        assert_eq!(read(&p, 96, 72), component);
        let new = read(&p, links[0], 72);
        let changed = axles(&p, &new)?;
        for offset in [0, AXLE_SIZE] {
            assert_eq!(u(changed, offset + 8), u(&axle, offset + 8));
            assert_eq!(u(changed, offset + 12), 0.21f32.to_bits());
            assert_eq!(u(changed, offset + 156), 0.05f32.to_bits());
        }
        let body = read(&p, links[1], 208);
        assert_eq!(u(&body, 12), 0.00095f32.to_bits());
        assert_eq!(u(&body, 32), (-0.11f32).to_bits());
        assert_eq!(u(&body, 44), u(&body, 32));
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
