//! The Windows directories: everything under `%LOCALAPPDATA%\nowcast\`.
//!
//! The `XDG_*` variables are ignored: the service, started by the task
//! scheduler, does not see them, while a client started from Git Bash often
//! does, and following them would make the two look in different places.

use std::ffi::OsString;
use std::io;
use std::os::windows::fs::{symlink_dir, symlink_file};
use std::path::{Path, PathBuf};

use crate::Dirs;

/// nowcast's directory under `%LOCALAPPDATA%`.
const ROOT: &str = "nowcast";
const SOCKET_NAME: &str = "nowcast.sock";

/// `ERROR_PRIVILEGE_NOT_HELD`: what creating a symbolic link answers
/// without Developer Mode or administrator rights.
const ERROR_PRIVILEGE_NOT_HELD: i32 = 1314;

/// The directories of Windows, from the variables read once.
#[derive(Debug, Clone, Default)]
pub struct SystemDirs {
    local_app_data: Option<OsString>,
    user_profile: Option<OsString>,
}

impl SystemDirs {
    /// The directories the environment gives.
    pub fn from_env() -> Self {
        Self::from_vars(std::env::var_os)
    }

    fn from_vars(var: impl Fn(&'static str) -> Option<OsString>) -> Self {
        Self {
            local_app_data: var("LOCALAPPDATA"),
            user_profile: var("USERPROFILE"),
        }
    }

    /// `%LOCALAPPDATA%\nowcast\logs\`, where the service writes its logs,
    /// having no console and no system journal to write them to.
    pub fn logs_dir(&self) -> io::Result<PathBuf> {
        Ok(self.root()?.join("logs"))
    }

    /// `%LOCALAPPDATA%\nowcast\`, which holds every other directory: it
    /// stays on the machine, unlike `%APPDATA%`, as the socket, the state
    /// and the bricks' links are the machine's own.
    fn root(&self) -> io::Result<PathBuf> {
        absolute("LOCALAPPDATA", &self.local_app_data).map(|dir| dir.join(ROOT))
    }
}

/// The variable `var`, of value `value`, when it holds an absolute path.
fn absolute(var: &str, value: &Option<OsString>) -> io::Result<PathBuf> {
    match value.as_ref().map(PathBuf::from) {
        Some(dir) if dir.is_absolute() => Ok(dir),
        _ => Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("{var} is not set to an absolute path"),
        )),
    }
}

impl Dirs for SystemDirs {
    /// `%LOCALAPPDATA%\nowcast\config\`.
    fn config_dir(&self) -> io::Result<PathBuf> {
        Ok(self.root()?.join("config"))
    }

    /// `%LOCALAPPDATA%\nowcast\config\bricks\`.
    fn bricks_dir(&self) -> io::Result<PathBuf> {
        Ok(self.config_dir()?.join("bricks"))
    }

    /// `%LOCALAPPDATA%\nowcast\config\clients\`.
    fn clients_dir(&self) -> io::Result<PathBuf> {
        Ok(self.config_dir()?.join("clients"))
    }

    /// `%LOCALAPPDATA%\nowcast\data\bricks\`.
    fn native_dir(&self) -> io::Result<PathBuf> {
        Ok(self.root()?.join("data").join("bricks"))
    }

    /// `%LOCALAPPDATA%\nowcast\state\`.
    fn state_dir(&self) -> io::Result<PathBuf> {
        Ok(self.root()?.join("state"))
    }

    /// `%LOCALAPPDATA%\nowcast\nowcast.sock`.
    fn socket_path(&self) -> io::Result<PathBuf> {
        Ok(self.root()?.join(SOCKET_NAME))
    }

    /// `%USERPROFILE%`, which stands for `HOME` on Windows.
    fn home(&self) -> io::Result<PathBuf> {
        absolute("USERPROFILE", &self.user_profile)
    }

    /// A symbolic link, to a directory when `target` is one, to a file
    /// otherwise. Windows refuses it without Developer Mode or
    /// administrator rights, which the error then says.
    fn link(&self, target: &Path, link: &Path) -> io::Result<()> {
        let resolved = link.parent().unwrap_or(Path::new("")).join(target);
        let made = if resolved.is_dir() {
            symlink_dir(target, link)
        } else {
            symlink_file(target, link)
        };
        made.map_err(refused_link)
    }
}

/// `error`, explained when it is Windows refusing symbolic links.
fn refused_link(error: io::Error) -> io::Error {
    if error.raw_os_error() != Some(ERROR_PRIVILEGE_NOT_HELD) {
        return error;
    }
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!(
            "Windows refuses to create the symbolic link that activates a brick: \
             turn on Developer Mode (Settings > System > For developers), \
             or run as an administrator ({error})"
        ),
    )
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
    fn everything_is_under_local_app_data() {
        let dirs = dirs(&[
            ("LOCALAPPDATA", r"C:\Users\u\AppData\Local"),
            ("USERPROFILE", r"C:\Users\u"),
        ]);
        let root = Path::new(r"C:\Users\u\AppData\Local\nowcast");
        assert_eq!(dirs.config_dir().unwrap(), root.join("config"));
        assert_eq!(dirs.bricks_dir().unwrap(), root.join(r"config\bricks"));
        assert_eq!(dirs.clients_dir().unwrap(), root.join(r"config\clients"));
        assert_eq!(dirs.native_dir().unwrap(), root.join(r"data\bricks"));
        assert_eq!(dirs.state_dir().unwrap(), root.join("state"));
        assert_eq!(dirs.socket_path().unwrap(), root.join("nowcast.sock"));
        assert_eq!(dirs.logs_dir().unwrap(), root.join("logs"));
        assert_eq!(dirs.home().unwrap(), Path::new(r"C:\Users\u"));
    }

    #[test]
    fn the_xdg_variables_are_ignored() {
        let dirs = dirs(&[
            ("LOCALAPPDATA", r"C:\local"),
            ("XDG_CONFIG_HOME", r"C:\config"),
            ("XDG_DATA_HOME", r"C:\data"),
            ("XDG_STATE_HOME", r"C:\state"),
            ("XDG_RUNTIME_DIR", r"C:\run"),
            ("HOME", r"C:\home"),
        ]);
        let root = Path::new(r"C:\local\nowcast");
        assert_eq!(dirs.bricks_dir().unwrap(), root.join(r"config\bricks"));
        assert_eq!(dirs.native_dir().unwrap(), root.join(r"data\bricks"));
        assert_eq!(dirs.state_dir().unwrap(), root.join("state"));
        assert_eq!(dirs.socket_path().unwrap(), root.join("nowcast.sock"));
        assert!(dirs.home().is_err());
    }

    #[test]
    fn a_missing_or_relative_variable_is_an_error_naming_it() {
        for value in [None, Some(""), Some(r"relative\dir")] {
            let vars: Vec<_> = value
                .map(|value| vec![("LOCALAPPDATA", value), ("USERPROFILE", value)])
                .unwrap_or_default();
            let dirs = dirs(&vars);
            for dir in [
                dirs.config_dir(),
                dirs.bricks_dir(),
                dirs.clients_dir(),
                dirs.native_dir(),
                dirs.state_dir(),
                dirs.socket_path(),
                dirs.logs_dir(),
            ] {
                let error = dir.unwrap_err();
                assert_eq!(error.kind(), io::ErrorKind::NotFound);
                assert_eq!(
                    error.to_string(),
                    "LOCALAPPDATA is not set to an absolute path"
                );
            }
            assert_eq!(
                dirs.home().unwrap_err().to_string(),
                "USERPROFILE is not set to an absolute path"
            );
        }
    }

    #[test]
    fn linking_makes_a_symbolic_link_to_a_file_or_a_directory() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("target.toml");
        std::fs::write(&file, "").unwrap();
        let link = root.path().join("link.toml");
        SystemDirs::default().link(&file, &link).unwrap();
        assert_eq!(std::fs::read_link(&link).unwrap(), file);
        assert!(std::fs::metadata(&link).unwrap().is_file());

        let dir = root.path().join("target");
        std::fs::create_dir(&dir).unwrap();
        let link = root.path().join("link");
        SystemDirs::default().link(&dir, &link).unwrap();
        assert_eq!(std::fs::read_link(&link).unwrap(), dir);
        assert!(std::fs::metadata(&link).unwrap().is_dir());
    }

    #[test]
    fn a_refused_link_names_developer_mode() {
        let error = refused_link(io::Error::from_raw_os_error(ERROR_PRIVILEGE_NOT_HELD));
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(error.to_string().contains("Developer Mode"), "{error}");

        let other = refused_link(io::Error::from_raw_os_error(5));
        assert_eq!(other.raw_os_error(), Some(5));
    }
}
