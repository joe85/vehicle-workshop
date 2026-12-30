//! Transmission records in the pinned vehiclehandling catalog.
//! fGearRatios is a counted float array, reverse first. Count includes reverse.
//! Save a complete set for an edited gearbox so a later donor change can't
//! mix one car's ratios with another's. Untuned cars share stock data as usual.
use super::*;

const TRANSMISSION: usize = 111;
const SIZE: usize = 248;
const FLOATS: usize = 16;
const RATIOS: usize = 184;
const MAX_GEARS: usize = 10;
const PREFIX: &str = "gearRatio.";

pub(super) fn is_key(key: &str) -> bool {
    key == "gearCount" || key.starts_with(PREFIX)
}

fn check(ratios: &[f32]) -> Result<()> {
    if !(2..=MAX_GEARS + 1).contains(&ratios.len())
        || !(-10.0..=-0.1).contains(&ratios[0])
        || !ratios[1..].iter().all(|v| (0.1..=10.0).contains(v))
        || ratios[1..].windows(2).any(|w| w[0] <= w[1])
    {
        return Err("Expected negative reverse and 1–10 decreasing positive forward ratios".into());
    }
    Ok(())
}

pub(super) fn overrides(tune: &Tune) -> Result<Option<Vec<f32>>> {
    let keys = tune.keys().filter(|key| is_key(key)).count();
    if keys == 0 {
        return Ok(None);
    }
    let &count = tune.get("gearCount").ok_or("Missing forward gear count")?;
    if !(1.0..=MAX_GEARS as f64).contains(&count)
        || count.fract() != 0.0
        || keys != count as usize + 2
    {
        return Err("Invalid gear count or mismatched ratios".into());
    }
    let mut ratios = Vec::new();
    for i in 0..=count as usize {
        let &v = tune
            .get(&format!("{PREFIX}{i}"))
            .ok_or("Missing gear ratio")?;
        ratios.push(v as f32);
    }
    check(&ratios)?;
    Ok(Some(ratios))
}

fn gearbox(p: &Pools, links: &[u64]) -> Result<(usize, Vec<u8>, Vec<f32>)> {
    let index = link_index(links, TRANSMISSION)?;
    let (_, start) = loc(links[index]);
    let bytes = p[TRANSMISSION]
        .get(start..start + SIZE)
        .ok_or("Truncated transmission")?;
    let (pool, offset) = loc(q(bytes, RATIOS));
    let count = u16at(bytes, RATIOS + 8);
    if pool != FLOATS || count != u16at(bytes, RATIOS + 10) || offset % 4 != 0 {
        return Err("Unexpected transmission ratio array".into());
    }
    let floats = p[pool]
        .get(offset..offset + 4 * count)
        .ok_or("Truncated gear ratios")?;
    let ratios: Vec<_> = floats
        .chunks_exact(4)
        .map(|b| f32::from_bits(u(b, 0)))
        .collect();
    check(&ratios)?;
    Ok((index, bytes.to_vec(), ratios))
}

pub(super) fn describe(p: &Pools, links: &[u64]) -> Result<Value> {
    let (_, data, ratios) = gearbox(p, links)?;
    let speed = f32::from_bits(u(&data, 156));
    if !speed.is_finite() || speed <= 0. {
        return Err("Invalid gearbox maximum speed".into());
    }
    Ok(json!({"ratios":ratios,"maxSpeed":speed,"finalDrive":f32::from_bits(u(&data,216))}))
}

pub(super) fn apply(p: &mut Pools, links: &mut [u64], params: &Value) -> Result<()> {
    let mut tune = Tune::new();
    for (key, value) in params.as_object().ok_or("Expected handling settings")? {
        if is_key(key) {
            tune.insert(
                key.clone(),
                value.as_f64().ok_or("Invalid transmission value")?,
            );
        }
    }
    let Some(ratios) = overrides(&tune)? else {
        return Ok(());
    };
    let (index, mut bytes, _) = gearbox(p, links)?;
    let floats: Vec<_> = ratios.iter().flat_map(|v| v.to_le_bytes()).collect();
    let ptr = push(p, FLOATS, &floats, 4);
    set(&mut bytes, RATIOS, ptr);
    put(&mut bytes, RATIOS + 8, ratios.len() as u32 * 65537);
    // Preserve fGearboxMaxSpeed, fFinalDriveRatio (-1), and unrelated arrays.
    links[index] = push(p, TRANSMISSION, &bytes, 8);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tune(ratios: &[f64]) -> Tune {
        let mut values = Tune::from([("gearCount".to_string(), (ratios.len() - 1) as f64)]);
        for (i, &v) in ratios.iter().enumerate() {
            values.insert(format!("gearRatio.{i}"), v);
        }
        values
    }

    #[test]
    #[ignore = "requires WORKSHOP_REFERENCE_DIR"]
    fn saved_transmission_survives_catalog_serialization() -> Result<()> {
        let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let donor = "banshee";
        let name = "gear_test_gta5";
        let other = "second_test_gta5";
        let settings = tune(&[-3.4, 3.4, 1.44, 1.1, 0.86, 0.69]);
        fs::write(dir.join(FILE), serde_json::to_vec(&settings)?)?;
        let saved = load(dir)?.values;
        assert!(create(&vi, dir, dir, donor, name, "", Kind::Car, &saved)?.is_some());
        let models = BTreeMap::from([
            (name.to_owned(), donor.to_owned()),
            (other.to_owned(), donor.to_owned()),
        ]);
        let ground = BTreeMap::from([
            (name.to_owned(), read_json(&dir.join(GROUND))?),
            (
                other.to_owned(),
                json!(tune(&[-2., 4., 3., 2., 1., 0.9, 0.8, 0.7, 0.6])),
            ),
        ]);
        let raw = extend(&vi, &models, &ground, &BTreeMap::new())?;
        let mut pos = 121 * 16;
        let mut pools = vec![vec![]];
        for i in 0..120 {
            let end = pos + u(&raw, 12 + i * 16) as usize;
            pools.push(raw[pos..end].to_vec());
            pos = end.next_multiple_of(16);
        }
        let read_ratios = |id: &str| -> Result<Vec<f32>> {
            let head = refs(&pools, q(&pools[62], 0), u16at(&pools[62], 8))
                .into_iter()
                .map(|r| read(&pools, r, 72))
                .find(|row| u(row, 8) == j(id))
                .unwrap();
            let (_, data, ratios) = gearbox(&pools, &components(&pools, &head))?;
            assert_eq!(f32::from_bits(u(&data, 216)), -1.);
            Ok(ratios)
        };
        assert_eq!(read_ratios(name)?, [-3.4, 3.4, 1.44, 1.1, 0.86, 0.69]);
        assert_eq!(
            read_ratios(other)?,
            [-2., 4., 3., 2., 1., 0.9, 0.8, 0.7, 0.6]
        );
        assert_eq!(
            read_ratios(donor)?,
            [-3.06, 2.36, 1.44, 1.1, 0.86, 0.69, 0.58]
        );
        Ok(())
    }

    #[test]
    fn reject_bad_gearboxes() {
        for ratios in [
            &[3., 2., 1.][..],
            &[-3., 1., 1.],
            &[-3., 0., 0.5],
            &[-3., 0.5, 1.],
            &[-3., f64::NAN],
            &[-3., 1.00000001, 1.],
        ] {
            assert!(validate(&tune(ratios)).is_err());
        }
        let mut t = tune(&[-3., 2., 1.]);
        for n in [0., 1.5, 1., 3., 11.] {
            t.insert("gearCount".into(), n);
            assert!(validate(&t).is_err());
        }
        t.insert("gearCount".into(), 2.);
        t.remove("gearRatio.1");
        t.insert("gearRatio.foo".into(), 1.6);
        assert!(validate(&t).is_err());
    }

    #[test]
    fn private_transmission_resizes_without_touching_donor() -> Result<()> {
        let mut p = vec![vec![]; 121];
        let mut data = vec![0; SIZE];
        let original = [-2.5f32, 3.2, 1.5, 0.8];
        let bytes: Vec<_> = original.iter().flat_map(|v| v.to_le_bytes()).collect();
        set(&mut data, RATIOS, push(&mut p, FLOATS, &bytes, 4));
        put(&mut data, RATIOS + 8, 0x40004);
        put(&mut data, 156, 75f32.to_bits());
        put(&mut data, 216, (-1f32).to_bits());
        let donor = [push(&mut p, TRANSMISSION, &data, 8)];
        let mut links = donor;
        apply(&mut p, &mut links, &json!({"fMass":1000}))?;
        assert_eq!(links, donor);
        for ratios in [
            &[-2., 3.][..],
            &[-2.5, 4., 3., 2., 1., 0.8, 0.6, 0.5, 0.4, 0.3, 0.2],
        ] {
            let t = tune(ratios);
            validate(&t)?;
            apply(&mut p, &mut links, &json!(t))?;
            let (_, mut actual, r) = gearbox(&p, &links)?;
            assert_eq!(r, ratios.iter().map(|v| *v as f32).collect::<Vec<_>>());
            actual[RATIOS..RATIOS + 12].copy_from_slice(&data[RATIOS..RATIOS + 12]);
            assert_eq!(actual, data);
            assert_eq!(gearbox(&p, &donor)?.2, original);
        }
        Ok(())
    }
}
