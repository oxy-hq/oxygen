//! Where a local (single-workspace) run's workspace is: the nearest ancestor
//! of the working directory holding a `config.yml`. Moved from `oxy::config`
//! in depth G5b, so the crates below `oxy` find it at its home; `oxy`
//! re-exports it at the old path.

use std::path::PathBuf;

use oxy_shared::errors::OxyError;

pub fn resolve_local_workspace_path() -> Result<PathBuf, OxyError> {
    let mut current_dir = std::env::current_dir().expect("Could not get current directory");

    for _ in 0..10 {
        let config_path = current_dir.join("config.yml");
        if config_path.exists() {
            return Ok(current_dir);
        }

        if !current_dir.pop() {
            break;
        }
    }

    Err(OxyError::RuntimeError(
        "Could not find config.yml".to_string(),
    ))
}
