//! Build scripts from local templates only, including for collection imports.
#[path = "popups.rs"]
pub mod popups;
#[path = "hydraulics.rs"]
pub mod hydraulics;

pub const CLEAN_SCRIPT: &str = "vehicle-workshop-clean-spawn.luau";
pub const CLEAN_DIGEST: &str = "clean_spawn_script_sha256";

pub fn clean_spawn(names: &[&str]) -> std::io::Result<String> {
    render(include_str!("clean_spawn.luau"), names.iter().map(|&n| (n, true)))
}

fn render<'a>(
    source: &str,
    names: impl Iterator<Item = (&'a str, bool)>,
) -> std::io::Result<String> {
    render_values(
        source,
        names.map(|(name, value)| (name, if value { "true" } else { "false" }.to_string())),
    )
}

pub(super) fn render_values<'a>(
    source: &str,
    rows: impl Iterator<Item = (&'a str, String)>,
) -> std::io::Result<String> {
    let mut table = String::new();
    for (name, value) in rows {
        if !name.ends_with("_gta5")
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Invalid Workshop vehicle name",
            ));
        }
        table.push_str(&format!("    [vise.mm3_64(\"{name}\")] = {value},\n"));
    }
    let (before, after) = source.split_once("    -- WORKSHOP_MODELS").ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Missing controller template marker",
        )
    })?;
    Ok(format!("{before}{table}{after}"))
}

#[test]
fn cleanup_only_observes_registered_cars() {
    let script = clean_spawn(&["car_gta5"]).unwrap();
    assert!(script.contains("[vise.mm3_64(\"car_gta5\")] = true,"));
    assert!(clean_spawn(&["x\")\n--_gta5"]).is_err());
    assert!(clean_spawn(&["banshee"]).is_err());
}
