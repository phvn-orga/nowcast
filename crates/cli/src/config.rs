//! Where the service listens and which session the tool declares.

use std::io;
use std::path::PathBuf;

use nowcast_types::SessionId;

use crate::error::CliError;

/// The socket given on the command line or in `NOWCAST_SOCKET`, otherwise
/// the system's `default` one.
pub fn socket_path(
    explicit: Option<PathBuf>,
    default: io::Result<PathBuf>,
) -> Result<PathBuf, CliError> {
    if let Some(path) = explicit {
        if path.as_os_str().is_empty() {
            return Err(CliError::Usage("the socket path is empty".into()));
        }
        return Ok(path);
    }
    default.map_err(|e| CliError::Usage(format!("{e}: pass --socket or set NOWCAST_SOCKET")))
}

/// The session the tool declares, and whether it replaces the anchor's.
pub struct Declaration {
    pub id: SessionId,
    pub replace: bool,
}

/// The session given on the command line or in `NOWCAST_SESSION`, which
/// replaces the anchor's, otherwise `cli-<pid>`: a tool anchored on itself is
/// its own session, while one run inside an agent keeps the agent's.
pub fn session(explicit: Option<String>, pid: u32) -> Result<Declaration, CliError> {
    match explicit {
        Some(id) if id.is_empty() => Err(CliError::Usage("the session id is empty".into())),
        Some(id) => Ok(Declaration {
            id: SessionId::new(id),
            replace: true,
        }),
        None => Ok(Declaration {
            id: SessionId::new(format!("cli-{pid}")),
            replace: false,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_default() -> io::Result<PathBuf> {
        Err(io::Error::new(io::ErrorKind::NotFound, "no default"))
    }

    #[test]
    fn an_explicit_socket_wins() {
        let path = socket_path(Some("/tmp/s.sock".into()), Ok("/run/s.sock".into())).unwrap();
        assert_eq!(path, PathBuf::from("/tmp/s.sock"));
        let path = socket_path(Some("/tmp/s.sock".into()), no_default()).unwrap();
        assert_eq!(path, PathBuf::from("/tmp/s.sock"));
    }

    #[test]
    fn the_default_socket_is_the_systems() {
        let path = socket_path(None, Ok("/run/s.sock".into())).unwrap();
        assert_eq!(path, PathBuf::from("/run/s.sock"));
    }

    #[test]
    fn no_default_socket_is_a_usage_error() {
        match socket_path(None, no_default()).unwrap_err() {
            CliError::Usage(message) => {
                assert_eq!(message, "no default: pass --socket or set NOWCAST_SOCKET")
            }
            error => panic!("{error:?}"),
        }
    }

    #[test]
    fn an_empty_socket_is_a_usage_error() {
        let error = socket_path(Some("".into()), Ok("/run/s.sock".into())).unwrap_err();
        assert!(matches!(error, CliError::Usage(_)));
    }

    #[test]
    fn the_default_session_names_the_process_without_replacing() {
        let declaration = session(None, 4242).unwrap();
        assert_eq!(declaration.id.as_str(), "cli-4242");
        assert!(!declaration.replace);
    }

    #[test]
    fn an_explicit_session_wins_and_replaces() {
        let declaration = session(Some("abc".into()), 1).unwrap();
        assert_eq!(declaration.id.as_str(), "abc");
        assert!(declaration.replace);
    }

    #[test]
    fn an_empty_session_is_a_usage_error() {
        assert!(matches!(
            session(Some(String::new()), 1),
            Err(CliError::Usage(_))
        ));
    }
}
