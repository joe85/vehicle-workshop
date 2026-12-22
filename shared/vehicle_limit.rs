//! Temporary limit for active Workshop add-ons on GTA VI 1.0.2.1.
//! Keep the desktop, collection importer and standalone installer in sync.
pub const MAX_INSTALLED: usize = 23;

pub fn warning() -> String {
    format!("A bug causes GTA VI to crash on launch when more than {MAX_INSTALLED} Workshop vehicles are installed. We're working on a fix.")
}

pub fn check_install(installed: usize, additional: usize) -> Result<(), String> {
    if additional > 0 && installed.saturating_add(additional) > MAX_INSTALLED {
        return Err(warning());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limit_applies_only_to_new_installations() {
        assert!(check_install(22, 1).is_ok());
        assert!(check_install(23, 1).is_err());
        assert!(check_install(24, 1).is_err());
        assert!(check_install(23, 0).is_ok());
        assert!(check_install(24, 0).is_ok());
        assert!(check_install(0, 23).is_ok());
        assert!(check_install(0, 24).is_err());
    }
}
