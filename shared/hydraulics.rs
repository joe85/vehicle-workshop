//! Generate the hydraulics controller locally for flagged lowriders.
pub const SCRIPT: &str = "vehicle-workshop-hydraulics.luau";
pub const SOURCE: &str = include_str!("hydraulics.luau");

pub fn controller(models: &[&str]) -> std::io::Result<String> {
    super::render_values(
        SOURCE,
        models.iter().map(|&name| {
            let dict = format!("va_{name}_hydraulics");
            (name, format!("0x{:08x}", rageconv::hashes::joaat(&dict)))
        }),
    )
}

#[cfg(test)]
#[test]
fn only_registered_models_enter_the_controller() {
    let script = controller(&["impalass_gta5"]).unwrap();
    assert!(script.contains("[vise.mm3_64(\"impalass_gta5\")] = 0x"));
    assert!(controller(&["x\")\n--_gta5"]).is_err());
}

#[cfg(test)]
#[test]
fn jump_checks_wheels_and_sets_velocity() {
    let script = controller(&["impalass_gta5"]).unwrap();
    assert!(script.contains("IS_VEHICLE_ON_ALL_WHEELS"));
    assert!(script.contains("SET_ENTITY_VELOCITY"));
    assert!(script.contains("JUMP_IMPULSE_MPS"));
    assert!(script.contains("vise.input.just_pressed"));
}

#[cfg(test)]
#[test]
fn bounce_plays_and_stops_the_generated_clip() {
    let script = controller(&["impalass_gta5"]).unwrap();
    for native in ["REQUEST_ANIM_DICT", "HAS_ANIM_DICT_LOADED", "PLAY_ENTITY_SCRIPTED_ANIM", "STOP_ENTITY_ANIM"] {
        assert!(script.contains(native), "missing {native}");
    }
}
