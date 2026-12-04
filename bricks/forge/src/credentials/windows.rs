//! The Windows side of the credentials: the keyring is not written yet (it
//! will be the Windows Credential Manager). No token is kept, and keeping or
//! removing one is an error.

use std::fs::Metadata;

use super::{Forge, Pending, Secrets};

/// The file's identity on the file system: none yet, since the stable
/// standard library gives no file index on Windows. The modification time
/// and the size still tell a rewritten file apart.
pub(super) fn file_id(_metadata: &Metadata) -> u64 {
    0
}

/// The system keyring: none until the Windows Credential Manager is written.
pub(super) struct Keyring;

fn none() -> String {
    nowcast_platform::unsupported("the keyring").to_string()
}

impl Secrets for Keyring {
    fn get(&self, _forge: Forge) -> Pending<'_, Option<String>> {
        Box::pin(async { None })
    }

    fn set<'a>(&'a self, _forge: Forge, _token: &'a str) -> Pending<'a, Result<(), String>> {
        Box::pin(async { Err(none()) })
    }

    fn delete(&self, _forge: Forge) -> Pending<'_, Result<(), String>> {
        Box::pin(async { Err(none()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_keyring_is_not_supported_yet() {
        let expected = "the keyring is not supported on Windows yet";
        assert_eq!(Keyring.get(Forge::GitHub).await, None);
        assert_eq!(
            Keyring.set(Forge::GitHub, "pat").await.unwrap_err(),
            expected
        );
        assert_eq!(Keyring.delete(Forge::Azure).await.unwrap_err(), expected);
    }
}
