//! The house, set up by itself on the first run (the window does it when
//! there is none): the same defaults as `snowctl house create` without
//! options. Snow's own prefix, the library from `config.toml` or
//! `~/Games/SnowLauncher`, the configured Proton or the newest GE-Proton,
//! and the desktop's scale. Each step reports progress; a failed step
//! undoes what this run created (see `house::create`).

use std::path::{Path, PathBuf};

use directories::BaseDirs;
use snowlauncher_core::config::{Config, expand_home};
use snowlauncher_core::display::choose_dpi;
use snowlauncher_core::house::{Existing, HouseInputs, HouseStep, plan_house};

use crate::config_file::{default_config_path, read_config};
use crate::desktop::desktop_dpi;
use crate::house::{UmuRunner, create, create_log_path, load_record, record_path, save_record};
use crate::prefix::{default_prefix_path, prefixes_root};
use crate::runtime::{
    Runtime, default_runtime, find_runtimes, find_umu_run, on_path, runtime_dirs,
};

/// Where the games go by default, under the home folder.
pub const DEFAULT_LIBRARY: &str = "Games/SnowLauncher";

/// Something the user must install before the house can be set up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Missing {
    /// `umu-run`, from umu-launcher (or Lutris, which bundles it).
    UmuRun,
    /// A Proton build: none at all (GE-Proton preferred, any will do).
    Proton,
    /// Python 3, which umu-run is written in.
    Python,
}

impl Missing {
    /// What to tell the user.
    pub fn explain(&self) -> &'static str {
        match self {
            Missing::UmuRun => {
                "umu-launcher, which runs Windows programs with Proton (Lutris also brings it)"
            }
            Missing::Proton => {
                "a Proton build, like GE-Proton (install it with ProtonPlus or ProtonUp-Qt)"
            }
            Missing::Python => "Python 3 (the python3 package of your distribution)",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum FirstRunError {
    #[error("missing: {}", .0.iter().map(Missing::explain).collect::<Vec<_>>().join("; "))]
    Missing(Vec<Missing>),
    #[error("there is already a house")]
    AlreadyThere,
    #[error("could not find the home, data or state folders")]
    NoFolders,
    #[error("{0}")]
    Plan(#[from] snowlauncher_core::house::PlanError),
    #[error("the house was not set up; everything this try created was removed: {0}")]
    House(#[from] crate::house::HouseError),
}

fn config() -> Config {
    default_config_path()
        .and_then(|path| read_config(&path).ok().flatten())
        .map(|loaded| loaded.config)
        .unwrap_or_default()
}

/// The configured Proton (if it is one), else the default one (the newest
/// GE-Proton, else any other Proton found).
fn runtime(config: &Config, home: &Path) -> Option<Runtime> {
    let found = find_runtimes(&runtime_dirs());
    if let Some(path) = &config.house.runtime {
        let path = expand_home(path, home);
        if path.join("proton").is_file() {
            // One Snow knows: what it really is (GE-Proton or not) comes
            // from its `version` file.
            let canonical = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if let Some(known) = found.iter().find(|runtime| runtime.path == canonical) {
                return Some(known.clone());
            }
            let name = path.file_name()?.to_string_lossy().into_owned();
            return Some(Runtime {
                label: name.clone(),
                name,
                path,
                version: None,
            });
        }
    }
    default_runtime(&found).cloned()
}

/// What is missing before the house can be set up (nothing: ready).
pub fn house_prerequisites() -> Vec<Missing> {
    let home = BaseDirs::new().map(|dirs| dirs.home_dir().to_owned());
    let mut missing = Vec::new();
    if find_umu_run().is_none() {
        missing.push(Missing::UmuRun);
    } else if on_path("python3").is_none() {
        missing.push(Missing::Python);
    }
    if home.is_none_or(|home| runtime(&config(), &home).is_none()) {
        missing.push(Missing::Proton);
    }
    missing
}

/// Sets the house up with the defaults (see the module docs). `progress`
/// sees each step as it starts, with its number and the total. Returns
/// the Proton used, to say so when it is not a GE-Proton.
pub fn create_default_house(
    mut progress: impl FnMut(&HouseStep, usize, usize),
) -> Result<Runtime, FirstRunError> {
    let missing = house_prerequisites();
    if !missing.is_empty() {
        return Err(FirstRunError::Missing(missing));
    }
    let home = BaseDirs::new()
        .map(|dirs| dirs.home_dir().to_owned())
        .ok_or(FirstRunError::NoFolders)?;
    let record_file = record_path().ok_or(FirstRunError::NoFolders)?;
    if load_record(&record_file)?.is_some() {
        return Err(FirstRunError::AlreadyThere);
    }
    let config = config();
    let runtime = runtime(&config, &home).ok_or(FirstRunError::Missing(vec![Missing::Proton]))?;
    let umu_run = find_umu_run().ok_or(FirstRunError::Missing(vec![Missing::UmuRun]))?;
    let prefix = default_prefix_path().ok_or(FirstRunError::NoFolders)?;
    let library: PathBuf = config.house.library.as_deref().map_or_else(
        || home.join(DEFAULT_LIBRARY),
        |path| expand_home(path, &home),
    );
    let inputs = HouseInputs {
        prefix: prefix.clone(),
        runtime_name: runtime.name.clone(),
        library: library.clone(),
        dpi: choose_dpi(config.display.ui_scale, desktop_dpi()),
    };
    let existing = Existing {
        prefix: prefix.exists(),
        library: library.is_dir(),
    };
    let steps = plan_house(&inputs, existing)?;
    let root = prefixes_root().ok_or(FirstRunError::NoFolders)?;
    let mut runner = UmuRunner {
        umu_run,
        prefix,
        runtime: runtime.path.clone(),
        log: create_log_path().ok_or(FirstRunError::NoFolders)?,
        extra_env: Vec::new(),
    };
    let total = steps.len();
    let mut number = 0;
    let record = create(&steps, &inputs, &runtime.path, &root, &mut runner, |step| {
        number += 1;
        progress(step, number, total);
    })?;
    save_record(&record_file, &record)?;
    Ok(runtime)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_tools_are_explained() {
        let error = FirstRunError::Missing(vec![Missing::UmuRun, Missing::Proton]);
        let text = error.to_string();
        assert!(
            text.contains("umu-launcher") && text.contains("ProtonPlus"),
            "{text}"
        );
    }
}
