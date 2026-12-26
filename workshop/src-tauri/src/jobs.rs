//! Only disposable workers get cancellation pipes. Install and uninstall
//! publish shared game files and must always run to completion.
use super::{err, Result};
use std::{
    collections::HashMap,
    io::Write,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{LazyLock, Mutex},
};

type Key = (String, &'static str);
static JOBS: LazyLock<Mutex<HashMap<Key, Option<ChildStdin>>>> = LazyLock::new(Default::default);

pub struct Job(Key);

pub fn busy() -> Result<bool> {
    Ok(!JOBS.lock().map_err(err)?.is_empty())
}

impl Job {
    pub fn new(name: &str, kind: &'static str) -> Result<Self> {
        let key = (name.to_owned(), kind);
        let mut jobs = JOBS.lock().map_err(err)?;
        if jobs.contains_key(&key) {
            return Err(format!("{name} already has a {kind} job"));
        }
        jobs.insert(key.clone(), None);
        Ok(Self(key))
    }

    pub fn spawn(&self, cmd: &mut Command) -> Result<Child> {
        let mut jobs = JOBS.lock().map_err(err)?;
        let pipe = jobs.get_mut(&self.0).ok_or("Cancelled")?;
        let mut child = cmd
            .env("RAGECONV_CANCEL_PIPE", "1")
            .stdin(Stdio::piped())
            .spawn()
            .map_err(err)?;
        *pipe = child.stdin.take();
        Ok(child)
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        if let Ok(mut jobs) = JOBS.lock() {
            jobs.remove(&self.0);
        }
    }
}

#[tauri::command]
pub fn cancel_vehicle_jobs(name: String) -> Result<()> {
    let mut jobs = JOBS.lock().map_err(err)?;
    for kind in ["preview", "prepare", "mods"] {
        if let Some(Some(mut pipe)) = jobs.remove(&(name.clone(), kind)) {
            // The worker may have already exited. Its caller still waits for it.
            let _ = pipe.write_all(b"x");
        }
    }
    Ok(())
}

pub fn cancel_vehicle_kind(name: &str, kind: &'static str) -> Result<()> {
    let mut jobs = JOBS.lock().map_err(err)?;
    if let Some(Some(mut pipe)) = jobs.remove(&(name.to_owned(), kind)) {
        let _ = pipe.write_all(b"x");
    }
    Ok(())
}

pub fn cancel_kind(kind: &'static str) -> Result<()> {
    let mut jobs = JOBS.lock().map_err(err)?;
    let keys: Vec<_> = jobs.keys().filter(|(_, k)| *k == kind).cloned().collect();
    for key in keys {
        if let Some(Some(mut pipe)) = jobs.remove(&key) {
            let _ = pipe.write_all(b"x");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_is_scoped_to_one_vehicle_and_both_workers() {
        let preview = Job::new("one", "preview").unwrap();
        let prepare = Job::new("one", "prepare").unwrap();
        let other = Job::new("two", "preview").unwrap();
        cancel_vehicle_jobs("one".into()).unwrap();
        let jobs = JOBS.lock().unwrap();
        assert!(!jobs.contains_key(&preview.0));
        assert!(!jobs.contains_key(&prepare.0));
        assert!(jobs.contains_key(&other.0));
    }
}
