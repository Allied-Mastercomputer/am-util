//! An application's per-user folders, after the XDG base directory spec: config, data, state and cache under the
//! `XDG_*` variables (an unset, empty or relative value falls back to the spec's default under `HOME`), and the
//! runtime folder for sockets and pid files (`$XDG_RUNTIME_DIR/<app>`, else a private folder in the temp folder).

use std::ffi::OsString;
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

/// The variables the folders come from, read once so tests never touch the process's environment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Env {
    /// `HOME`.
    pub home: Option<OsString>,
    /// `XDG_CONFIG_HOME`.
    pub config_home: Option<OsString>,
    /// `XDG_DATA_HOME`.
    pub data_home: Option<OsString>,
    /// `XDG_STATE_HOME`.
    pub state_home: Option<OsString>,
    /// `XDG_CACHE_HOME`.
    pub cache_home: Option<OsString>,
    /// `XDG_RUNTIME_DIR`.
    pub runtime_dir: Option<OsString>,
}

impl Env {
    /// The process's environment.
    #[must_use]
    pub fn from_process() -> Self {
        let get = std::env::var_os;
        Self {
            home: get("HOME"),
            config_home: get("XDG_CONFIG_HOME"),
            data_home: get("XDG_DATA_HOME"),
            state_home: get("XDG_STATE_HOME"),
            cache_home: get("XDG_CACHE_HOME"),
            runtime_dir: get("XDG_RUNTIME_DIR"),
        }
    }

    /// `HOME` when it is an absolute path.
    #[must_use]
    pub fn home_dir(&self) -> Option<PathBuf> {
        absolute(self.home.as_ref())
    }
}

/// Why an application's folders cannot be named or made.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum DirsError {
    /// Neither the XDG variable nor `HOME` names a folder.
    #[error("no home folder: set HOME or {0}")]
    NoHome(&'static str),
    /// The runtime folder exists but is not private to this user.
    #[error("the runtime folder {} {reason}", .path.display())]
    Runtime {
        /// The folder.
        path: PathBuf,
        /// What is wrong with it.
        reason: &'static str,
    },
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// One application's folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppDirs {
    /// Settings the user writes: `$XDG_CONFIG_HOME/<app>` (`~/.config/<app>`).
    pub config: PathBuf,
    /// Shipped and installed data: `$XDG_DATA_HOME/<app>` (`~/.local/share/<app>`).
    pub data: PathBuf,
    /// History, logs and registries: `$XDG_STATE_HOME/<app>` (`~/.local/state/<app>`).
    pub state: PathBuf,
    /// Rebuildable files: `$XDG_CACHE_HOME/<app>` (`~/.cache/<app>`).
    pub cache: PathBuf,
    runtime: PathBuf,
}

fn absolute(value: Option<&OsString>) -> Option<PathBuf> {
    value.filter(|v| !v.is_empty()).map(PathBuf::from).filter(|p| p.is_absolute())
}

impl AppDirs {
    /// The folders of `app` from `env`; nothing is created.
    pub fn new(app: &str, env: &Env) -> Result<Self, DirsError> {
        let home = env.home_dir();
        let base = |value: Option<&OsString>, var: &'static str, default: &[&str]| -> Result<PathBuf, DirsError> {
            if let Some(path) = absolute(value) {
                return Ok(path.join(app));
            }
            let home = home.clone().ok_or(DirsError::NoHome(var))?;
            Ok(default.iter().fold(home, |path, part| path.join(part)).join(app))
        };
        Ok(Self {
            config: base(env.config_home.as_ref(), "XDG_CONFIG_HOME", &[".config"])?,
            data: base(env.data_home.as_ref(), "XDG_DATA_HOME", &[".local", "share"])?,
            state: base(env.state_home.as_ref(), "XDG_STATE_HOME", &[".local", "state"])?,
            cache: base(env.cache_home.as_ref(), "XDG_CACHE_HOME", &[".cache"])?,
            runtime: absolute(env.runtime_dir.as_ref())
                .map_or_else(|| std::env::temp_dir().join(format!("{app}-{}", user_id())), |dir| dir.join(app)),
        })
    }

    /// The runtime folder (sockets, pid and lock files); it may not exist yet.
    #[must_use]
    pub fn runtime(&self) -> &Path {
        &self.runtime
    }

    /// The runtime folder, created with mode 0700 when missing; one owned by another user or open to others is
    /// refused.
    pub fn ensure_runtime(&self) -> Result<&Path, DirsError> {
        private_folder(&self.runtime)?;
        Ok(&self.runtime)
    }
}

/// Creates `path` 0700 when missing and checks that only this user can use it.
fn private_folder(path: &Path) -> Result<(), DirsError> {
    match std::fs::DirBuilder::new().recursive(true).mode(0o700).create(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    }
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.is_dir() {
        return Err(DirsError::Runtime { path: path.to_path_buf(), reason: "is not a folder" });
    }
    if meta.uid() != user_id() {
        return Err(DirsError::Runtime { path: path.to_path_buf(), reason: "belongs to another user" });
    }
    if meta.permissions().mode() & 0o077 != 0 {
        return Err(DirsError::Runtime {
            path: path.to_path_buf(),
            reason: "is open to other users (needs mode 0700)",
        });
    }
    Ok(())
}

#[allow(unsafe_code, reason = "libc getuid")]
fn user_id() -> u32 {
    // SAFETY: getuid takes no arguments, touches no memory of ours and cannot fail.
    unsafe { libc::getuid() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Env {
        let get = |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| OsString::from(v));
        Env {
            home: get("HOME"),
            config_home: get("XDG_CONFIG_HOME"),
            data_home: get("XDG_DATA_HOME"),
            state_home: get("XDG_STATE_HOME"),
            cache_home: get("XDG_CACHE_HOME"),
            runtime_dir: get("XDG_RUNTIME_DIR"),
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("am-host-util-dirs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn defaults_follow_the_spec_under_home() {
        let dirs = AppDirs::new("app", &env(&[("HOME", "/h")])).unwrap();
        assert_eq!(dirs.config, PathBuf::from("/h/.config/app"));
        assert_eq!(dirs.data, PathBuf::from("/h/.local/share/app"));
        assert_eq!(dirs.state, PathBuf::from("/h/.local/state/app"));
        assert_eq!(dirs.cache, PathBuf::from("/h/.cache/app"));
        assert!(dirs.runtime().starts_with(std::env::temp_dir()));
    }

    #[test]
    fn set_variables_win() {
        let e = env(&[
            ("HOME", "/h"),
            ("XDG_CONFIG_HOME", "/c"),
            ("XDG_DATA_HOME", "/d"),
            ("XDG_STATE_HOME", "/s"),
            ("XDG_CACHE_HOME", "/k"),
            ("XDG_RUNTIME_DIR", "/r"),
        ]);
        let dirs = AppDirs::new("app", &e).unwrap();
        assert_eq!(
            [&dirs.config, &dirs.data, &dirs.state, &dirs.cache, &dirs.runtime().to_path_buf()],
            [&PathBuf::from("/c/app"), &"/d/app".into(), &"/s/app".into(), &"/k/app".into(), &"/r/app".into()]
        );
    }

    #[test]
    fn empty_and_relative_values_count_as_unset() {
        let dirs =
            AppDirs::new("app", &env(&[("HOME", "/h"), ("XDG_CONFIG_HOME", ""), ("XDG_DATA_HOME", "rel")])).unwrap();
        assert_eq!(dirs.config, PathBuf::from("/h/.config/app"));
        assert_eq!(dirs.data, PathBuf::from("/h/.local/share/app"));
    }

    #[test]
    fn no_home_names_the_variable() {
        let err = AppDirs::new("app", &env(&[])).unwrap_err();
        assert!(err.to_string().contains("XDG_CONFIG_HOME"), "{err}");
    }

    #[test]
    fn the_runtime_folder_is_made_private() {
        let root = scratch("runtime");
        std::fs::create_dir_all(&root).unwrap();
        let e = env(&[("HOME", "/h"), ("XDG_RUNTIME_DIR", root.to_str().unwrap())]);
        let dirs = AppDirs::new("app", &e).unwrap();
        let folder = dirs.ensure_runtime().unwrap();
        let mode = std::fs::metadata(folder).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o755)).unwrap();
        let err = dirs.ensure_runtime().unwrap_err();
        assert!(err.to_string().contains("0700"), "{err}");
        std::fs::remove_dir_all(root).unwrap();
    }
}
