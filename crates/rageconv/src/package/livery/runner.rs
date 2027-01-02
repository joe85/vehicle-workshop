//! Read-only check for VISE Textures. The Workshop reference cache can be
//! built from a different folder, so it isn't proof the runner sees the pool.
use super::*;
use std::env;

const POOL: &str = "data/ttdb/vehicles/ttdb_vehicles_loose_0_1.ttpf";
const MASK_POOL: &str = "data/ttdb/vehicles/ttdb_vehicles_loose_1_1.ttpf";

pub(super) fn available(runner: &Path) -> bool {
    supports(runner, |key| env::var_os(key).map(PathBuf::from))
}

fn supports(runner: &Path, env: impl Fn(&str) -> Option<PathBuf>) -> bool {
    supports_pool(runner, env, POOL)
}

pub(super) fn masks_available(runner: &Path) -> bool {
    supports_pool(runner, |key| env::var_os(key).map(PathBuf::from), MASK_POOL)
}

fn supports_pool(runner: &Path, env: impl Fn(&str) -> Option<PathBuf>, pool: &str) -> bool {
    if !runner.join("plugins/vise-textures.asi").is_file()
        || !runner.join("plugins/vise-luau.asi").is_file()
    {
        return false;
    }
    // Older standalone plugins only know the executable and sibling game
    // folders. Do not infer launcher support from an unrelated local config.
    let modern = read_json(&runner.join("vise-bundle.json"))
        .ok()
        .is_some_and(|v| {
            v["target_build"] == "1.0.2.1"
                && v["version"]
                    .as_str()
                    .and_then(|s| semver::Version::parse(s).ok())
                    .is_some_and(|v| v >= semver::Version::new(1, 2, 2))
        });
    let parent = runner.parent().unwrap_or(runner);
    if !modern {
        return [runner.to_owned(), parent.join("game")]
            .into_iter()
            .find(|dir| dir.join("data/ttdb").is_dir())
            .is_some_and(|dir| dir.join(pool).is_file());
    }
    // Follow VISE's runner_paths.hpp in order. Once it finds data/ttdb it
    // stops looking, even if that installation is missing the vehicle pool.
    let probe = |dir: PathBuf| {
        if !dir.is_absolute() {
            return None;
        }
        ["", "game", "GTA6", "content"]
            .into_iter()
            .map(|p| dir.join(p))
            .find(|p| p.join("data/ttdb").is_dir())
            .map(|p| p.join(pool).is_file())
    };
    let local = env("LOCALAPPDATA");
    let roaming = env("APPDATA");
    let dirs = [
        env("VISE_GAME_DIR"),
        env("LARP_GAME_DIR"),
        env("VICTORY_GAME_EXE").and_then(|p| p.parent().map(Path::to_owned)),
        Some(runner.to_owned()),
        Some(parent.to_owned()),
    ];
    if let Some(found) = dirs.into_iter().flatten().find_map(probe) {
        return found;
    }
    let roots = [
        Some(runner.to_owned()),
        Some(parent.to_owned()),
        local.as_ref().map(|d| d.join("Darner")),
        roaming.as_ref().map(|d| d.join("Darner")),
        local.as_ref().map(|d| d.join("Hustler")),
    ];
    for dir in roots.into_iter().flatten() {
        if let Ok(text) = fs::read_to_string(dir.join("game-dir.txt")) {
            let path = text
                .lines()
                .next()
                .unwrap_or("")
                .trim_start_matches('\u{feff}')
                .trim()
                .trim_matches('"');
            if let Some(found) = probe(PathBuf::from(path)) {
                return found;
            }
        }
    }
    let mut launchers = ["app.skuza.vodka", "app.tequila.launcher"];
    if runner.join("tequila.exe").is_file() && !runner.join("vodka.exe").is_file() {
        launchers.reverse();
    }
    let configs = [
        roaming.as_ref().map(|d| d.join(launchers[0])),
        roaming.as_ref().map(|d| d.join(launchers[1])),
        local.as_ref().map(|d| d.join("VODKA")),
        local.as_ref().map(|d| d.join("app.skuza.vodka")),
    ];
    for dir in configs.into_iter().flatten() {
        let Ok(config) = read_json(&dir.join("launcher-config.json")) else {
            continue;
        };
        let path = [
            "gameDir",
            "game_dir",
            "gamePath",
            "game_path",
            "installDir",
            "titleDir",
        ]
        .into_iter()
        .find_map(|k| config["paths"][k].as_str().or_else(|| config[k].as_str()));
        if let Some(found) = path.map(PathBuf::from).and_then(probe) {
            return found;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_separate_launcher_game_only_for_compatible_bundles() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let runner = root.join("runner");
        let config = root.join("app.skuza.vodka/launcher-config.json");
        let game = root.join("Game Files");
        let pool = game.join(POOL);
        for file in [
            &config,
            &pool,
            &runner.join("plugins/vise-textures.asi"),
            &runner.join("plugins/vise-luau.asi"),
        ] {
            fs::create_dir_all(file.parent().unwrap())?;
            fs::write(file, [])?;
        }
        let env = |key: &str| (key == "APPDATA").then(|| root.to_owned());
        fs::write(&config, json!({"paths":{"gameDir":game}}).to_string())?;
        assert!(!supports(&runner, env));
        fs::write(
            runner.join("vise-bundle.json"),
            json!({"version":"1.2.5","target_build":"1.0.2.1"}).to_string(),
        )?;
        assert!(supports(&runner, env));
        fs::create_dir_all(runner.join("data/ttdb"))?;
        assert!(!supports(&runner, env));
        let direct = |key: &str| (key == "VISE_GAME_DIR").then(|| game.clone());
        assert!(supports(&runner, direct));
        fs::remove_file(&pool)?;
        assert!(!supports(&runner, direct));
        Ok(())
    }
}
