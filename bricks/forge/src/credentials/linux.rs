//! The Linux side of the credentials: the keyring is the Secret Service, and
//! a file is known by its inode.

use std::fs::Metadata;
use std::os::unix::fs::MetadataExt;

use super::{Forge, Pending, Secrets};

/// The file's identity on the file system: its inode.
pub(super) fn file_id(metadata: &Metadata) -> u64 {
    metadata.ino()
}

/// The system keyring, through the Secret Service.
pub(super) struct Keyring;

impl Keyring {
    fn attributes(forge: Forge) -> [(&'static str, &'static str); 3] {
        [
            ("application", "nowcast"),
            ("brick", crate::NAME),
            ("forge", forge.key()),
        ]
    }
}

impl Secrets for Keyring {
    fn get(&self, forge: Forge) -> Pending<'_, Option<String>> {
        Box::pin(async move {
            let keyring = oo7::Keyring::new().await.ok()?;
            let items = keyring.search_items(&Self::attributes(forge)).await.ok()?;
            let secret = items.first()?.secret().await.ok()?;
            secret.as_str().map(str::to_owned)
        })
    }

    fn set<'a>(&'a self, forge: Forge, token: &'a str) -> Pending<'a, Result<(), String>> {
        Box::pin(async move {
            let keyring = oo7::Keyring::new().await.map_err(|e| e.to_string())?;
            keyring.unlock().await.map_err(|e| e.to_string())?;
            let label = format!("nowcast forge: {} token", forge.title());
            keyring
                .create_item(&label, &Self::attributes(forge), token, true)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn delete(&self, forge: Forge) -> Pending<'_, Result<(), String>> {
        Box::pin(async move {
            let keyring = oo7::Keyring::new().await.map_err(|e| e.to_string())?;
            keyring.unlock().await.map_err(|e| e.to_string())?;
            keyring
                .delete(&Self::attributes(forge))
                .await
                .map_err(|e| e.to_string())
        })
    }
}
