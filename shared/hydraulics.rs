//! Generate the hydraulics controller locally for flagged lowriders.
pub const SCRIPT: &str = "vehicle-workshop-hydraulics.luau";
pub const SOURCE: &str = include_str!("hydraulics.luau");

pub fn controller(models: &[&str]) -> std::io::Result<String> {
    super::render(SOURCE, models.iter().map(|&n| (n, true)))
}

#[cfg(test)]
#[test]
fn only_registered_models_enter_the_controller() {
    let script = controller(&["impalass_gta5"]).unwrap();
    assert!(script.contains("[vise.mm3_64(\"impalass_gta5\")] = true,"));
    assert!(controller(&["x\")\n--_gta5"]).is_err());
}
