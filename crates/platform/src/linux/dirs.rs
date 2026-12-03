//! The Linux directories, following the XDG Base Directory specification.

use std::ffi::OsString;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use crate::Dirs;

/// The socket's directory under `$XDG_RUNTIME_DIR`, and its file name.
const SOCKET_DIR: &str = "nowcast";
const SOCKET_NAME: &str = "nowcast.sock";

/// The directories of Linux, from the variables read once.
#[derive(Debug, Clone, Default)]
pub struct SystemDirs {
    config_home: Option<OsString>,
    data_home: Option<OsString>,
    state_home: Option<OsString>,
    runtime_dir: Option<OsString>,
    home: Option<OsString>,
}

impl SystemDirs {
    /// The directories the environment gives.
    pub fn from_env() -> Self {
        Self::from_vars(std::env::var_os)
    }

    fn from_vars(var: impl Fn(&'static str) -> Option<OsString>) -> Self {
        Self {
            config_home: var("XDG_CONFIG_HOME"),
            data_home: var("XDG_DATA_HOME"),
            state_home: var("XDG_STATE_HOME"),
            runtime_dir: var("XDG_RUNTIME_DIR"),
            home: var("HOME"),
        }
    }

    /// `$XDG_CONFIG_HOME`, or `~/.config`: where other programs read their
    /// configuration too, systemd its user units among them.
    pub fn config_home(&self) -> io::Result<PathBuf> {
        let (xdg, home) = self.base("XDG_CONFIG_HOME", &self.config_home)?;
        Ok(config_home(xdg.as_deref(), &home))
    }

    /// The variable `var`, of value `value`, when it holds an absolute path,
    /// and `$HOME` otherwise. The home directory is empty when the variable
    /// is used.
    fn base(&self, var: &str, value: &Option<OsString>) -> io::Result<(Option<PathBuf>, PathBuf)> {
        let xdg = value
            .clone()
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute());
        let home = match (&xdg, &self.home) {
            (Some(_), _) => PathBuf::new(),
            (None, Some(home)) if !home.is_empty() => PathBuf::from(home),
            (None, _) => return Err(no_home(var)),
        };
        Ok((xdg, home))
    }
}

/// `$HOME` is needed to find a directory and is not set: the variable named
/// is not an absolute path either.
fn no_home(var: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("HOME is not set and {var} is not an absolute path"),
    )
}

impl Dirs for SystemDirs {
    /// `$XDG_CONFIG_HOME/nowcast/`, by default `~/.config/nowcast/`.
    fn config_dir(&self) -> io::Result<PathBuf> {
        Ok(self.config_home()?.join("nowcast"))
    }

    /// `$XDG_CONFIG_HOME/nowcast/bricks/`, by default `~/.config/nowcast/bricks/`.
    fn bricks_dir(&self) -> io::Result<PathBuf> {
        let (xdg, home) = self.base("XDG_CONFIG_HOME", &self.config_home)?;
        Ok(bricks_dir(xdg.as_deref(), &home))
    }

    /// `$XDG_CONFIG_HOME/nowcast/clients/`, by default
    /// `~/.config/nowcast/clients/`.
    fn clients_dir(&self) -> io::Result<PathBuf> {
        let (xdg, home) = self.base("XDG_CONFIG_HOME", &self.config_home)?;
        Ok(clients_dir(xdg.as_deref(), &home))
    }

    /// `$XDG_DATA_HOME/nowcast/bricks/`, by default
    /// `~/.local/share/nowcast/bricks/`.
    fn native_dir(&self) -> io::Result<PathBuf> {
        let (xdg, home) = self.base("XDG_DATA_HOME", &self.data_home)?;
        Ok(native_dir(xdg.as_deref(), &home))
    }

    /// `$XDG_STATE_HOME/nowcast/`, by default `~/.local/state/nowcast/`.
    fn state_dir(&self) -> io::Result<PathBuf> {
        state_dir(self.state_home.clone(), self.home.clone())
            .ok_or_else(|| no_home("XDG_STATE_HOME"))
    }

    /// `$XDG_RUNTIME_DIR/nowcast/nowcast.sock`.
    fn socket_path(&self) -> io::Result<PathBuf> {
        socket_path(self.runtime_dir.clone())
    }

    /// `$HOME`.
    fn home(&self) -> io::Result<PathBuf> {
        self.home
            .clone()
            .map(PathBuf::from)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is not set"))
    }

    /// A symbolic link.
    fn link(&self, target: &Path, link: &Path) -> io::Result<()> {
        symlink(target, link)
    }
}

/// The bricks directory: `$XDG_CONFIG_HOME/nowcast/bricks/`, by default
/// `~/.config/nowcast/bricks/`.
pub fn bricks_dir(xdg_config_home: Option<&Path>, home: &Path) -> PathBuf {
    config_home(xdg_config_home, home).join("nowcast/bricks")
}

/// The user's client kinds directory: `$XDG_CONFIG_HOME/nowcast/clients/`, by
/// default `~/.config/nowcast/clients/`.
pub fn clients_dir(xdg_config_home: Option<&Path>, home: &Path) -> PathBuf {
    config_home(xdg_config_home, home).join("nowcast/clients")
}

/// Where native bricks are written: `$XDG_DATA_HOME/nowcast/bricks/`, by
/// default `~/.local/share/nowcast/bricks/`.
fn native_dir(xdg_data_home: Option<&Path>, home: &Path) -> PathBuf {
    base_dir(xdg_data_home, home, ".local/share").join("nowcast/bricks")
}

/// `$XDG_STATE_HOME/nowcast/` when it is absolute, else
/// `$HOME/.local/state/nowcast/`; `None` without either.
fn state_dir(xdg_state_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let base = match xdg_state_home.map(PathBuf::from) {
        Some(xdg) if xdg.is_absolute() => xdg,
        _ => PathBuf::from(home?).join(".local/state"),
    };
    Some(base.join("nowcast"))
}

/// `$XDG_RUNTIME_DIR/nowcast/nowcast.sock`. The XDG specification says to
/// ignore a relative runtime directory.
fn socket_path(runtime_dir: Option<OsString>) -> io::Result<PathBuf> {
    match runtime_dir.map(PathBuf::from) {
        Some(dir) if dir.is_absolute() => Ok(dir.join(SOCKET_DIR).join(SOCKET_NAME)),
        _ => Err(io::Error::new(
            io::ErrorKind::NotFound,
            "XDG_RUNTIME_DIR is not set to an absolute path",
        )),
    }
}

/// `$XDG_CONFIG_HOME`, or `~/.config` when it is unset, empty or relative.
fn config_home(xdg_config_home: Option<&Path>, home: &Path) -> PathBuf {
    base_dir(xdg_config_home, home, ".config")
}

/// An XDG base directory, or `home` joined with its default when it is
/// unset, empty or relative, as the XDG Base Directory specification asks.
fn base_dir(xdg: Option<&Path>, home: &Path, default: &str) -> PathBuf {
    match xdg {
        Some(dir) if dir.is_absolute() => dir.to_path_buf(),
        _ => home.join(default),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(vars: &[(&str, &str)]) -> SystemDirs {
        SystemDirs::from_vars(|var| {
            vars.iter()
                .find(|(name, _)| *name == var)
                .map(|(_, value)| OsString::from(value))
        })
    }

    #[test]
    fn a_relative_xdg_config_home_is_ignored() {
        let home = Path::new("/home/user");
        assert_eq!(
            bricks_dir(Some(Path::new("relative")), home),
            Path::new("/home/user/.config/nowcast/bricks")
        );
        assert_eq!(
            clients_dir(Some(Path::new("")), home),
            Path::new("/home/user/.config/nowcast/clients")
        );
    }

    #[test]
    fn the_native_dir_follows_xdg() {
        let home = Path::new("/home/u");
        assert_eq!(
            native_dir(None, home),
            Path::new("/home/u/.local/share/nowcast/bricks")
        );
        assert_eq!(
            native_dir(Some(Path::new("relative")), home),
            Path::new("/home/u/.local/share/nowcast/bricks")
        );
        assert_eq!(
            native_dir(Some(Path::new("/data")), home),
            Path::new("/data/nowcast/bricks")
        );
    }

    #[test]
    fn the_state_dir_follows_xdg_state_home_when_absolute() {
        let home = Some(OsString::from("/home/u"));
        assert_eq!(
            state_dir(Some("/state".into()), home.clone()),
            Some(PathBuf::from("/state/nowcast"))
        );
        assert_eq!(
            state_dir(Some("relative".into()), home.clone()),
            Some(PathBuf::from("/home/u/.local/state/nowcast"))
        );
        assert_eq!(state_dir(None, None), None);
    }

    #[test]
    fn the_default_socket_is_under_the_runtime_dir() {
        let path = socket_path(Some("/run/user/1000".into())).unwrap();
        assert_eq!(path, PathBuf::from("/run/user/1000/nowcast/nowcast.sock"));
    }

    #[test]
    fn no_usable_runtime_dir_is_an_error() {
        for runtime_dir in [None, Some("".into()), Some("relative/dir".into())] {
            let error = socket_path(runtime_dir).unwrap_err();
            assert!(error.to_string().contains("XDG_RUNTIME_DIR"), "{error}");
        }
    }

    #[test]
    fn the_directories_come_from_the_variables() {
        let dirs = dirs(&[
            ("XDG_CONFIG_HOME", "/config"),
            ("XDG_DATA_HOME", "/data"),
            ("XDG_STATE_HOME", "/state"),
            ("XDG_RUNTIME_DIR", "/run/user/1"),
            ("HOME", "/home/u"),
        ]);
        assert_eq!(dirs.config_home().unwrap(), Path::new("/config"));
        assert_eq!(dirs.config_dir().unwrap(), Path::new("/config/nowcast"));
        assert_eq!(
            dirs.bricks_dir().unwrap(),
            Path::new("/config/nowcast/bricks")
        );
        assert_eq!(
            dirs.clients_dir().unwrap(),
            Path::new("/config/nowcast/clients")
        );
        assert_eq!(
            dirs.native_dir().unwrap(),
            Path::new("/data/nowcast/bricks")
        );
        assert_eq!(dirs.state_dir().unwrap(), Path::new("/state/nowcast"));
        assert_eq!(
            dirs.socket_path().unwrap(),
            Path::new("/run/user/1/nowcast/nowcast.sock")
        );
        assert_eq!(dirs.home().unwrap(), Path::new("/home/u"));
    }

    #[test]
    fn home_stands_for_the_variables_unset() {
        let dirs = dirs(&[("HOME", "/home/u")]);
        assert_eq!(
            dirs.config_dir().unwrap(),
            Path::new("/home/u/.config/nowcast")
        );
        assert_eq!(
            dirs.bricks_dir().unwrap(),
            Path::new("/home/u/.config/nowcast/bricks")
        );
        assert_eq!(
            dirs.native_dir().unwrap(),
            Path::new("/home/u/.local/share/nowcast/bricks")
        );
        assert_eq!(
            dirs.state_dir().unwrap(),
            Path::new("/home/u/.local/state/nowcast")
        );
    }

    #[test]
    fn a_variable_set_needs_no_home() {
        let dirs = dirs(&[("XDG_CONFIG_HOME", "/config"), ("HOME", "")]);
        assert_eq!(
            dirs.bricks_dir().unwrap(),
            Path::new("/config/nowcast/bricks")
        );
        let error = dirs.native_dir().unwrap_err();
        assert_eq!(
            error.to_string(),
            "HOME is not set and XDG_DATA_HOME is not an absolute path"
        );
    }

    #[test]
    fn no_home_is_an_error_naming_the_variable() {
        let dirs = dirs(&[]);
        assert_eq!(
            dirs.bricks_dir().unwrap_err().to_string(),
            "HOME is not set and XDG_CONFIG_HOME is not an absolute path"
        );
        assert!(dirs.state_dir().is_err());
        assert_eq!(dirs.home().unwrap_err().to_string(), "HOME is not set");
    }

    #[test]
    fn linking_makes_a_symbolic_link() {
        let root = tempfile::tempdir().unwrap();
        let (target, link) = (
            root.path().join("target.toml"),
            root.path().join("link.toml"),
        );
        std::fs::write(&target, "").unwrap();
        SystemDirs::default().link(&target, &link).unwrap();
        assert_eq!(std::fs::read_link(&link).unwrap(), target);
    }
}
