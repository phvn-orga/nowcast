//! Where discovery reads its declarations.

use std::io;
use std::path::PathBuf;

use nowcast_platform::Dirs;

use crate::EMBEDDED_CLIENTS;

/// What a discovery reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveryConfig {
    /// Holds links to brick declaration files.
    pub bricks: PathBuf,
    /// Holds the user's client kind declarations.
    pub clients: PathBuf,
    /// The client kind declarations compiled in, as (file name, contents).
    pub embedded_clients: Vec<(String, String)>,
}

impl DiscoveryConfig {
    /// The service's configuration: the bricks and client kinds directories
    /// of `dirs`, and [`EMBEDDED_CLIENTS`].
    pub fn from_dirs(dirs: &dyn Dirs) -> io::Result<Self> {
        Ok(Self {
            bricks: dirs.bricks_dir()?,
            clients: dirs.clients_dir()?,
            embedded_clients: EMBEDDED_CLIENTS
                .iter()
                .map(|&(file, text)| (file.to_owned(), text.to_owned()))
                .collect(),
        })
    }
}
