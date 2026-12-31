//! What a vehicle can do in the game, for the Overview in Workshop.
//!
//! Every rule reads the package that the game uses, or the one that would be installed next, with the installer's own
//! checks. A feature without a confirmed rule stays hidden. Labels and icons are in `workshop/src/Features.tsx`.
use super::*;
use install::Controllers;

struct Package {
    folder: PathBuf,
    name: String,
    template: String,
    ini: String,
    /// `None` for vehicles that do not register as a car.
    controllers: Option<Controllers>,
    source: PathBuf,
}

type Rule = fn(&Package) -> Result<bool>;

/// All known features in the order in which they are shown. A new one also needs a label and an icon in the app.
const FEATURES: [(&str, Option<Rule>); 12] = [
    ("convertible", Some(|p| Ok(p.controllers.as_ref().is_some_and(|c| c.convertible)))),
    ("hydraulics", Some(|p| Ok(p.controllers.as_ref().is_some_and(|c| c.hydraulics)))),
    ("rockets", Some(rockets)),
    ("vtol", Some(vtol)),
    ("popup_headlights", Some(|p| Ok(p.controllers.as_ref().is_some_and(Controllers::popup_headlights)))),
    // Converted helicopters get the Lazer's gun or the Valkyrie's front gun, whatever the source declares. Neither part
    // is known to be a minigun.
    ("minigun", None),
    ("cold_gas_thrusters", Some(time_machine_kit)),
    ("time_travel", Some(time_machine_kit)),
    ("tuned", Some(tuned)),
    ("custom_wheels", Some(custom_wheels)),
    // Only packages with a converted recording have one. A car keeps the donor's sound if its recording is unsupported.
    ("custom_engine_sounds", Some(|p| native_audio::custom(&p.folder))),
    // Reserved. No vehicle has one yet.
    ("laser", None),
];

/// Only converted helicopters are certain to fire: their sockets are turned to the axes of the Lazer's missiles. Jets
/// inherit the Lazer's registration, but nothing checks their sockets.
fn rockets(p: &Package) -> Result<bool> {
    Ok(vehicle::armament(&p.folder, &p.name, &p.template)?.is_some_and(|parts| parts.contains(&vehicle::LAZER_MISSILES)))
}

fn vtol(p: &Package) -> Result<bool> {
    Ok(install::handling_profile(&p.folder, handling::FLIGHT)?.is_some_and(|(_, modes)| handling::both_flight_modes(&modes)))
}

fn time_machine_kit(p: &Package) -> Result<bool> {
    let pack = p.folder.join(time_machine::PACK);
    if p.name != time_machine::MODEL || !pack.try_exists()? {
        return Ok(false);
    }
    time_machine::read_pack(&pack)?;
    Ok(true)
}

fn tuned(p: &Package) -> Result<bool> {
    if install::option(&p.ini, "customized", "true") {
        return Ok(true);
    }
    // Older packages do not say. The saved settings only change together with the package.
    let recorded = install::option(&p.ini, "customized", "false");
    Ok(!recorded && p.source.is_dir() && install::saved_customization(&p.source).unwrap_or(false))
}

fn custom_wheels(p: &Package) -> Result<bool> {
    // A package holds the car's own wheels unless the donor's are selected.
    Ok(wheels::CUSTOM_WHEELS
        && (p.folder.join("rvr-wheels.txt").is_file() || install::option(&p.ini, "custom_wheels", "true")))
}

/// The features of a vehicle. Empty until it has a package that can be installed.
pub(super) fn find(
    root: &Path,
    library: &Path,
    name: &str,
    layouts: &BTreeMap<String, Layout>,
) -> Result<Vec<&'static str>> {
    let Some((folder, template)) = install::current_package(root, library, name, layouts)? else {
        return Ok(vec![]);
    };
    let ini = fs::read_to_string(folder.join("rvr-package.ini"))?;
    let controllers = Controllers::read(&ini, &template, &layouts[&template])?;
    let source = library.join(name.strip_suffix("_gta5").unwrap_or(name));
    let package = Package { folder, name: name.into(), template, ini, controllers, source };
    let mut found = vec![];
    for (key, rule) in FEATURES {
        if let Some(rule) = rule {
            if rule(&package)? {
                found.push(key);
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mods folder and an import library with one car.
    struct Workshop {
        temp: tempfile::TempDir,
        layouts: BTreeMap<String, Layout>,
    }
    const NAME: &str = "car_gta5";

    impl Workshop {
        fn new() -> Result<Self> {
            let temp = tempfile::tempdir()?;
            for dir in ["mods/stream/vehicles", "mods/.workshop/vehicles", "imports/car", "prepared/car_gta5"] {
                fs::create_dir_all(temp.path().join(dir))?;
            }
            for file in ["car.yft", "car.ytd"] {
                fs::write(temp.path().join("imports/car").join(file), file)?;
            }
            Ok(Self { temp, layouts: donors::all() })
        }
        fn path(&self, path: &str) -> PathBuf {
            self.temp.path().join(path)
        }
        fn installed(&self) -> PathBuf {
            self.path("mods/stream/vehicles").join(NAME)
        }
        fn parked(&self) -> PathBuf {
            self.path("mods/.workshop/vehicles").join(NAME)
        }
        fn ready(&self) -> PathBuf {
            self.path("prepared").join(NAME).join("rust-ready")
        }
        fn find(&self, name: &str) -> Result<Vec<&'static str>> {
            find(&self.path("mods/stream/vehicles"), &self.path("imports"), name, &self.layouts)
        }
        /// Writes a package that passes the installer's checks.
        fn package(&self, folder: &Path, name: &str, template: &str, options: &str) -> Result<()> {
            self.package_with(folder, name, template, options, b"body")
        }
        fn package_with(&self, folder: &Path, name: &str, template: &str, options: &str, body: &[u8]) -> Result<()> {
            if folder.exists() {
                fs::remove_dir_all(folder)?;
            }
            fs::create_dir_all(folder.join("addon"))?;
            let mut files: Vec<(String, Vec<u8>)> = ["", "_hi", "_mid"].map(|s| (format!("{name}{s}.zft"), body.to_vec())).into();
            files.push((format!("{name}_vehicleinfostr.zmt"), b"identity".to_vec()));
            if options.contains("roof = convertible") || options.contains("popup_headlights = true") {
                let mut clip = vec![0; 256];
                clip[..4].copy_from_slice(b"RSC8");
                put(&mut clip, 16 + 0x68, j(&format!("va_{name}")));
                files.push((format!("va_{name}.zcd"), clip));
            }
            let mut ini = format!(
                "[package]\nname = {name}\ntitle_build = 1.0.2.1\ntemplate = {template}\nclass = {}\nhandling = none\n\
                 converter = rageconv\nworkshop_version = {}\n{options}\n[files]\n",
                self.layouts[template].group,
                install::workshop_version()?
            );
            for (file, data) in files {
                fs::write(folder.join("addon").join(&file), &data)?;
                ini += &format!("{file} = {}\n", digest(&data));
            }
            fs::write(folder.join("rvr-package.ini"), ini)?;
            fs::write(folder.join("rvr-source.txt"), install::stamp(&self.path("imports/car"))?)?;
            Ok(())
        }
    }

    #[test]
    fn controllers_name_what_registration_connects() -> Result<()> {
        let w = Workshop::new()?;
        for (template, options, expected) in [
            ("banshee", "", &[][..]),
            ("banshee", "roof = fixed", &[]),
            ("banshee", "roof = open", &[]),
            ("banshee", "roof = convertible", &["convertible"]),
            ("banshee", "hydraulics = true", &["hydraulics"]),
            // Both headlight mechanisms are one feature.
            ("banshee", "roof = fixed\npopup_headlights = true", &["popup_headlights"]),
            ("banshee", "popup_headlights = door_dside_r", &["popup_headlights"]),
            (
                "banshee",
                "roof = convertible\nhydraulics = true\npopup_headlights = door_dside_r",
                &["convertible", "hydraulics", "popup_headlights"],
            ),
            // Nothing connects these on a vehicle that is not registered as a car.
            ("sfb1000", "hydraulics = true\npopup_headlights = door_dside_r", &[]),
        ] {
            w.package(&w.installed(), NAME, template, options)?;
            assert_eq!(w.find(NAME)?, expected, "{template} {options}");
        }
        // Registration rejects this package.
        w.package(&w.installed(), NAME, "banshee", "popup_headlights = true")?;
        assert!(w.find(NAME).is_err());
        Ok(())
    }

    #[test]
    fn features_come_from_the_package_that_the_game_would_use() -> Result<()> {
        let w = Workshop::new()?;
        let car = w.path("imports/car");
        assert!(w.find(NAME)?.is_empty());
        w.package(&w.ready(), NAME, "banshee", "hydraulics = true")?;
        assert_eq!(w.find(NAME)?, ["hydraulics"]);
        w.package(&w.parked(), NAME, "banshee", "roof = convertible")?;
        assert_eq!(w.find(NAME)?, ["convertible"]);

        // The import changed, so installing it converts it again.
        fs::write(car.join("car.yft"), "another car")?;
        assert!(w.find(NAME)?.is_empty());
        w.package(&w.ready(), NAME, "banshee", "popup_headlights = door_dside_r")?;
        assert_eq!(w.find(NAME)?, ["popup_headlights"]);

        // An installed car keeps its features until it is rebuilt.
        fs::rename(w.parked(), w.installed())?;
        assert_eq!(w.find(NAME)?, ["convertible"]);
        fs::rename(w.installed(), w.parked())?;
        // Without its import, a parked package is installed as it is.
        fs::remove_dir_all(&car)?;
        assert_eq!(w.find(NAME)?, ["convertible"]);

        fs::write(w.parked().join("addon/car_gta5.zft"), "damaged")?;
        assert!(w.find(NAME).is_err());
        assert!(w.find("../car_gta5").is_err());
        assert!(w.find("missing_gta5")?.is_empty());
        Ok(())
    }

    /// A body file with nothing but joints of the given names, all below the first one.
    fn body(joints: &[&str]) -> Vec<u8> {
        const BASE: u64 = 0x50000000;
        let mut b = vec![0u8; 256 + 80 * joints.len()];
        for (at, to) in [(24, 32), (56, 64), (104, 256)] {
            set(&mut b, at, BASE + to);
        }
        put(&mut b, 172, joints.len() as u32);
        for (i, name) in joints.iter().enumerate() {
            let (at, text) = (256 + 80 * i, b.len() as u64);
            set(&mut b, at + 48, BASE + text);
            b[at + 74..at + 76].copy_from_slice(&(rageconv::hashes::bone_tag(name) as u16).to_le_bytes());
            b.extend(name.as_bytes());
            b.push(0);
        }
        [vec![0; 16], b].concat()
    }

    #[test]
    fn rockets_need_the_missiles_that_registration_adds() -> Result<()> {
        let w = Workshop::new()?;
        let sockets = ["chassis", "seat_dside_f", "seat_pside_f", "rotor_main", "weapon_1a", "weapon_2a", "weapon_2b"];
        let pilot = w.installed().join("rvr-pilot.txt");
        w.package_with(&w.installed(), NAME, "maverick", "", &body(&sockets))?;
        // Weapon joints alone do not arm a helicopter.
        assert!(w.find(NAME)?.is_empty());
        fs::write(&pilot, r#"{"weapon_1a":"weapon_1a"}"#)?;
        assert_eq!(w.find(NAME)?, ["rockets"]);
        // Nothing fits the missiles to the joints of a jet.
        w.package_with(&w.installed(), NAME, "lazer", "", &body(&sockets))?;
        fs::write(&pilot, r#"{"weapon_1a":"weapon_1a"}"#)?;
        assert!(w.find(NAME)?.is_empty());
        // The installer refuses a helicopter without its sockets.
        w.package_with(&w.installed(), NAME, "maverick", "", &body(&sockets[..5]))?;
        fs::write(&pilot, r#"{"weapon_1a":"weapon_1a"}"#)?;
        assert!(w.find(NAME).is_err());
        Ok(())
    }

    #[test]
    fn vtol_needs_thrust_in_both_modes_and_its_own_profile() -> Result<()> {
        let w = Workshop::new()?;
        w.package(&w.installed(), NAME, "lazer", "")?;
        let profile = w.installed().join(handling::FLIGHT);
        let thrust = json!({"fThrust": [1.0]});
        fs::write(&profile, json!({"HANDLING_TYPE_FLYING": thrust}).to_string())?;
        assert!(w.find(NAME)?.is_empty());
        let both = json!({"HANDLING_TYPE_FLYING": thrust, "HANDLING_TYPE_VERTICAL_FLYING": thrust}).to_string();
        fs::write(&profile, &both)?;
        assert_eq!(w.find(NAME)?, ["vtol"]);
        // The installer leaves a profile out that equals the donor's.
        fs::write(w.installed().join("rvr-native-handling.txt"), digest(both.as_bytes()))?;
        assert!(w.find(NAME)?.is_empty());
        Ok(())
    }

    #[test]
    fn any_saved_change_counts_as_tuned() -> Result<()> {
        let w = Workshop::new()?;
        let car = w.path("imports/car");
        w.package(&w.installed(), NAME, "banshee", "customized = true")?;
        assert_eq!(w.find(NAME)?, ["tuned"]);
        // Packages from before this was recorded use the settings beside the import.
        w.package(&w.installed(), NAME, "banshee", "")?;
        assert!(w.find(NAME)?.is_empty());
        for (file, data) in [
            (paint_choice::FILE, r##"{"paint":"#ff0000"}"##),
            (wheels::CHOICE, r#"{"wheels":"stock"}"#),
            (mods::FILE, r#"{"VMT_SPOILER":"spoiler_a"}"#),
            (handling::tuning::FILE, r#"{"fMass":1500}"#),
            (identifier::FILE, r#"{"make":"Own","model":"Name"}"#),
        ] {
            fs::write(car.join(file), data)?;
            assert_eq!(w.find(NAME)?, ["tuned"], "{file}");
            fs::remove_file(car.join(file))?;
        }
        fs::write(car.join(paint_choice::FILE), "damaged")?;
        assert!(w.find(NAME)?.is_empty());
        fs::write(car.join(paint_choice::FILE), r##"{"paint":"#ff0000"}"##)?;
        w.package(&w.installed(), NAME, "banshee", "customized = false")?;
        assert!(w.find(NAME)?.is_empty());
        Ok(())
    }

    #[test]
    fn custom_wheels_stay_available_while_the_donor_wheels_are_selected() -> Result<()> {
        let w = Workshop::new()?;
        w.package(&w.installed(), NAME, "banshee", "customized = false\ncustom_wheels = false")?;
        assert!(w.find(NAME)?.is_empty());
        w.package(&w.installed(), NAME, "banshee", "customized = false\ncustom_wheels = true")?;
        assert_eq!(w.find(NAME)?, ["custom_wheels"]);
        w.package(&w.installed(), NAME, "banshee", "customized = false")?;
        fs::write(w.installed().join("rvr-wheels.txt"), "{}")?;
        assert_eq!(w.find(NAME)?, ["custom_wheels"]);
        Ok(())
    }

    #[test]
    fn engine_sounds_need_a_recording_that_the_installer_accepts() -> Result<()> {
        let w = Workshop::new()?;
        // A recording in the import is not enough: the package may keep the donor's sound.
        fs::write(w.path("imports/car/car.awc"), "unsupported")?;
        w.package(&w.installed(), NAME, "banshee", "customized = false")?;
        assert!(w.find(NAME)?.is_empty());
        native_audio::tests::add_recording(&w.installed())?;
        assert_eq!(w.find(NAME)?, ["custom_engine_sounds"]);
        // The installer refuses a damaged one.
        fs::write(w.installed().join("rvr-engine-source.bin"), "damaged")?;
        assert!(w.find(NAME).is_err());
        Ok(())
    }

    #[test]
    fn a_car_named_like_the_time_machine_has_none_of_its_features() -> Result<()> {
        let w = Workshop::new()?;
        let folder = w.path("mods/stream/vehicles").join(time_machine::MODEL);
        w.package(&folder, time_machine::MODEL, "banshee", "customized = false")?;
        assert!(w.find(time_machine::MODEL)?.is_empty());
        // The installer refuses a changed kit.
        fs::write(folder.join(time_machine::PACK), "changed")?;
        assert!(w.find(time_machine::MODEL).is_err());
        // Another car does not become one by carrying the file.
        w.package(&w.installed(), NAME, "banshee", "")?;
        fs::write(w.installed().join(time_machine::PACK), "changed")?;
        assert!(w.find(NAME)?.is_empty());
        Ok(())
    }

    #[test]
    #[ignore = "requires WORKSHOP_DMC_PACK, the rvr-dmc.bin of an imported Back to the Future V 2.3.2"]
    fn the_equipped_time_machine_has_its_features() -> Result<()> {
        let w = Workshop::new()?;
        let folder = w.path("mods/stream/vehicles").join(time_machine::MODEL);
        w.package(&folder, time_machine::MODEL, "banshee", "customized = false")?;
        fs::copy(std::env::var_os("WORKSHOP_DMC_PACK").unwrap(), folder.join(time_machine::PACK))?;
        assert_eq!(w.find(time_machine::MODEL)?, ["cold_gas_thrusters", "time_travel"]);
        Ok(())
    }

    #[test]
    fn unconfirmed_features_have_no_rule() {
        let hidden: Vec<_> = FEATURES.iter().filter(|(_, rule)| rule.is_none()).map(|(key, _)| *key).collect();
        assert_eq!(hidden, ["minigun", "laser"]);
    }
}
