//! Generate the hydraulics controller locally for flagged lowriders.
pub const SCRIPT: &str = "vehicle-workshop-hydraulics.luau";
pub const SOURCE: &str = include_str!("hydraulics.luau");

pub fn controller(models: &[&str]) -> std::io::Result<String> {
    super::render_values(
        SOURCE,
        models.iter().map(|&name| {
            let dict = format!("vise.joaat(\"va_{name}_hydraulics\")");
            (name, dict)
        }),
    )
}

#[cfg(test)]
#[test]
fn only_registered_models_enter_the_controller() {
    let script = controller(&["impalass_gta5"]).unwrap();
    assert!(script.contains("[vise.mm3_64(\"impalass_gta5\")] = vise.joaat(\"va_impalass_gta5_hydraulics\"),"));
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
    assert!(script.contains("JUMP_IMPULSE_MPS = 5.0"));
    assert!(script.contains("PAGEUP"));
    assert!(script.contains("PAGEDOWN"));
    assert!(script.contains("GET_ENTITY_ROTATION"));
    assert!(script.contains("SET_ENTITY_ROTATION"));
    assert!(script.contains("pad_axis(\"LX\")"));
    assert!(script.contains("just_pressed(FRONT_KEY)"));
    assert!(script.contains("jump(car, front and 1 or -1)"));
    assert!(script.contains("holdAttitude"));
    assert!(script.contains("HOLD_PITCH"));
    assert!(script.contains("APPLY_FORCE_TO_ENTITY"));
    assert!(script.contains("hold_mode"));
    assert!(script.contains("RAISE_PHASE"));
    assert!(script.contains("poseHold"));
    assert!(script.contains("workshop:hydraulics"));
    assert!(script.contains("plugin_ready"));
    assert!(script.contains("gameui.notice"));
    assert!(script.contains("workshop:hydraulics:set_mode"));
}

