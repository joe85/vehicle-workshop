//! Opt-in car registrations for 1.0.2.1. The two catalogs contain offsets,
//! layout descriptions and identifiers only. Stock bytes stay on the user's machine.
use super::*;
use std::sync::LazyLock;

#[derive(serde::Deserialize)]
pub(super) struct Profile {
    // ModelInfo.handling, AI map key and wheel registry length can differ
    // even between vehicles with the same native layout.
    pub handling: u32,
    pub ai: u32,
    pub wheels: usize,
}

pub(super) static CARS: LazyLock<BTreeMap<String, Profile>> =
    LazyLock::new(|| serde_json::from_str(include_str!("car-donors.json")).unwrap());

pub(super) fn handling_key(name: &str) -> u32 {
    CARS.get(name)
        .map_or_else(|| j(name), |profile| profile.handling)
}

pub(super) fn all() -> BTreeMap<String, Layout> {
    let mut stock = layouts();
    let extra: BTreeMap<String, Layout> =
        serde_json::from_str(include_str!("manual-donors.json")).unwrap();
    for (name, mut layout) in extra {
        layout.manual_only = true;
        assert!(stock.insert(name, layout).is_none());
    }
    stock
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_catalog_preserves_automatic_pool() {
        let all = all();
        let auto = layouts();
        assert_eq!(CARS.len(), 193);
        assert_eq!(all.len(), auto.len() + 184);
        for (name, entry) in &all {
            assert_eq!(entry.manual_only, !auto.contains_key(name));
            if entry.manual_only {
                assert!(CARS.contains_key(name));
            }
        }
        for (name, p) in CARS.iter() {
            assert!(all.contains_key(name));
            assert!(!matches!(name.as_str(), "asterope2" | "blista2"));
            assert!(p.wheels >= 4 && p.wheels % 2 == 0);
        }
    }

    fn verify(vi: &Path, layouts: &BTreeMap<String, Layout>, t: &str, p: &Profile) -> Result<()> {
        let layout = &layouts[t];
        let name = "donor_probe_gta5";
        let dir = vi.join("native").join(&layout.group);
        let path = [
            dir.join(format!("{t}.zft")),
            dir.join(format!("hash_{:016x}.zft", h(t))),
        ]
        .into_iter()
        .find(|p| p.is_file())
        .ok_or("Missing rig")?;
        let bones = vehicle::native(&fs::read(path)?)?;
        if !bones.contains_key("chassis") {
            return Err("Missing chassis".into());
        }
        let cpu = vehicle::identity(vi, layout, t, name)?;
        let own = Doc::new(cpu, layout.root, layout.used)?;
        if own
            .array(&own.blocks[layout.root].1, 40, 8)
            .chunks_exact(8)
            .any(|r| matches!(own.blocks[loc(q(r, 0)).0].0, 0x35113883 | 0x06b510a2))
        {
            return Err("Duplicate registry in private file".into());
        }
        let mut shared = Doc::stock(fs::read(vi.join(MASTER))?)?;
        let donor = shared.model(t).ok_or("No model")?.1.to_vec();
        if u(&donor, 560) != 0 || u(&donor, 172) != p.handling {
            return Err("Wrong model link".into());
        }
        let tmp = tempfile::tempdir()?;
        let tune = BTreeMap::from([("fMass".to_owned(), 1450.)]);
        let ai = handling::create(vi, tmp.path(), tmp.path(), t, name, "", handling::Kind::Car, &tune)?
            .ok_or("No AI data")?;
        handling::verify_ai(&ai[16..], name)?;
        let ground = read_json(&tmp.path().join(handling::GROUND))?;
        let models = BTreeMap::from([(name.to_owned(), t.to_owned())]);
        handling::extend(
            vi,
            &models,
            &BTreeMap::from([(name.to_owned(), ground)]),
            &BTreeMap::new(),
        )?;
        let mut lamps = lights::Lamps::default();
        lamps
            .positions
            .insert("headlight_l".into(), [-0.7, 1.8, 0.4]);
        lamps
            .positions
            .insert("headlight_r".into(), [0.7, 1.8, 0.4]);
        lamps.glowing = ["brakelight_l", "indicator_lm"].map(String::from).into();
        register(&mut shared, vi, name, t, layout, true, true, &lamps)?;
        shared.set_car_flags(name, true)?;
        wheels::fit_axles(&mut shared, name, [[0.31, 0.22], [0.32, 0.23]], None)?;
        shared.flush();
        let output = Doc::new(shared.data, 68, 0)?;
        family::verify_private(&output, t, name)?;
        family_graph::Graph::new(&output)?.check(name, t)?;
        if output.model(t).unwrap().1 != donor {
            return Err("Modified stock donor".into());
        }
        let row = output
            .rows(0x06b510a2, 56)
            .find(|(_, r)| q(r, 8) == h(name))
            .ok_or("No wheels")?
            .1;
        if u(row, 16) as usize != p.wheels {
            return Err("Wheel count mismatch".into());
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires WORKSHOP_REFERENCE_DIR with all manual donor references"]
    fn all_car_profiles_round_trip() {
        let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
        let layouts = all();
        let mut failures = Vec::new();
        for (name, p) in CARS.iter() {
            if let Err(e) = verify(&vi, &layouts, name, p) {
                failures.push(format!("{name}: {e}"));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
