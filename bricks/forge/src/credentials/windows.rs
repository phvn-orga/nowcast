//! The Windows side of the credentials: the keyring is the Windows
//! Credential Manager, and a file has no identity of its own.

use std::collections::HashMap;
use std::fs::Metadata;

use keyring_core::api::CredentialStoreApi;
use keyring_core::{Entry, Error};
use windows_native_keyring_store::Store;

use super::{Forge, Pending, Secrets};

/// The file's identity on the file system: none, since the stable standard
/// library gives no file index on Windows. The modification time, to the
/// 100 ns, and the size still tell a rewritten file apart.
pub(super) fn file_id(_metadata: &Metadata) -> u64 {
    0
}

/// The system keyring: a generic credential per forge in the Windows
/// Credential Manager, named `nowcast/forge/<forge>` and kept on this
/// machine only, as the Secret Service keeps it on Linux.
///
/// The Credential Manager answers synchronously and at once, so its calls
/// run inside the futures.
pub(super) struct Keyring;

impl Secrets for Keyring {
    fn get(&self, forge: Forge) -> Pending<'_, Option<String>> {
        Box::pin(async move { get(&target(forge)) })
    }

    fn set<'a>(&'a self, forge: Forge, token: &'a str) -> Pending<'a, Result<(), String>> {
        Box::pin(async move { set(&target(forge), token) })
    }

    fn delete(&self, forge: Forge) -> Pending<'_, Result<(), String>> {
        Box::pin(async move { delete(&target(forge)) })
    }
}

/// The name of the forge's credential.
fn target(forge: Forge) -> String {
    format!("nowcast/{}/{}", crate::NAME, forge.key())
}

/// The credential named `target`, kept on this machine: `Local`, where the
/// default would follow a roaming profile to other machines.
fn entry(target: &str) -> keyring_core::Result<Entry> {
    let modifiers = HashMap::from([("target", target), ("persistence", "Local")]);
    Store::new()?.build("nowcast", "", Some(&modifiers))
}

/// The token kept under `target`; `None` when there is none or it cannot be
/// read.
fn get(target: &str) -> Option<String> {
    entry(target).and_then(|entry| entry.get_password()).ok()
}

/// Keeps `token` under `target`, replacing the one kept there.
fn set(target: &str, token: &str) -> Result<(), String> {
    entry(target)
        .and_then(|entry| entry.set_password(token))
        .map_err(|e| e.to_string())
}

/// Removes the token kept under `target`; none kept is not an error.
fn delete(target: &str) -> Result<(), String> {
    match entry(target).and_then(|entry| entry.delete_credential()) {
        Ok(()) | Err(Error::NoEntry) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A credential of the tests' own, removed when dropped: never one of
    /// the user's.
    struct TestTarget(String);

    impl TestTarget {
        fn new(name: &str) -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            Self(format!(
                "nowcast-test-forge-{name}-{}-{nanos}",
                std::process::id()
            ))
        }
    }

    impl Drop for TestTarget {
        fn drop(&mut self) {
            let _ = delete(&self.0);
        }
    }

    #[test]
    fn each_forge_has_its_credential() {
        assert_eq!(target(Forge::GitHub), "nowcast/forge/github");
        assert_eq!(target(Forge::Azure), "nowcast/forge/azure");
    }

    #[test]
    fn a_token_is_kept_replaced_and_removed() {
        let target = TestTarget::new("kept");
        assert_eq!(get(&target.0), None);
        set(&target.0, "first").unwrap();
        assert_eq!(get(&target.0).as_deref(), Some("first"));
        set(&target.0, "second é").unwrap();
        assert_eq!(get(&target.0).as_deref(), Some("second é"));
        delete(&target.0).unwrap();
        assert_eq!(get(&target.0), None);
    }

    #[test]
    fn removing_a_token_not_kept_is_no_error() {
        let target = TestTarget::new("absent");
        assert_eq!(delete(&target.0), Ok(()));
    }

    #[test]
    fn a_token_is_kept_on_this_machine_only() {
        let target = TestTarget::new("local");
        set(&target.0, "pat").unwrap();
        let attributes = entry(&target.0).unwrap().get_attributes().unwrap();
        assert_eq!(attributes["persistence"], "Local");
    }
}
