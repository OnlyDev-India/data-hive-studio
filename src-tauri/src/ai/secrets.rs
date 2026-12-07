//! Provider API keys, sealed in `ai-secrets.bin` beside `secrets.bin` with
//! the same key and format (spec 0013). A key only goes in here; nothing
//! hands it back to the webview, which only ever learns `has_key`.

use crate::secret_store::{read_sealed, write_sealed, SealedRead, SecretStore};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const FILE: &str = "ai-secrets.bin";

type KeyMap = BTreeMap<String, String>;

/// A damaged file (the shared key was reset) reads as empty: the keys are
/// lost, like saved passwords, and you add them again.
fn load(dir: &Path, key: &crate::secret_store::Key) -> Result<KeyMap, String> {
    match read_sealed::<KeyMap>(&dir.join(FILE), key) {
        SealedRead::Opened(map) => Ok(map),
        SealedRead::Absent | SealedRead::Damaged => Ok(KeyMap::new()),
        SealedRead::Newer => Err("store_newer_version".into()),
    }
}

fn update(store: &SecretStore, f: impl FnOnce(&mut KeyMap)) -> Result<(), String> {
    store
        .with_key(|dir, key| {
            let mut map = load(dir, key)?;
            let before = map.clone();
            f(&mut map);
            if map == before {
                return Ok(());
            }
            write_sealed(&dir.join(FILE), key, &map)
        })
        .map_err(newer_code)
}

fn newer_code(e: String) -> String {
    if e == crate::secret_store::NEWER_VERSION {
        "store_newer_version".into()
    } else {
        e
    }
}

pub fn get(store: &SecretStore, provider_id: &str) -> Result<Option<String>, String> {
    store
        .with_key(|dir, key| Ok(load(dir, key)?.get(provider_id).cloned()))
        .map_err(newer_code)
}

/// Provider ids that have a saved key. An unreadable store reports none.
pub fn ids_with_key(store: &SecretStore) -> BTreeSet<String> {
    store
        .with_key(|dir, key| Ok(load(dir, key)?.into_keys().collect()))
        .unwrap_or_default()
}

/// An empty key removes the entry.
pub fn set(store: &SecretStore, provider_id: &str, value: &str) -> Result<(), String> {
    let value = value.trim().to_string();
    update(store, |map| {
        if value.is_empty() {
            map.remove(provider_id);
        } else {
            map.insert(provider_id.to_string(), value);
        }
    })
}

pub fn delete(store: &SecretStore, provider_id: &str) -> Result<(), String> {
    update(store, |map| {
        map.remove(provider_id);
    })
}

/// Drops keys whose provider was removed from the settings.
pub fn retain(store: &SecretStore, provider_ids: &BTreeSet<String>) -> Result<(), String> {
    update(store, |map| map.retain(|id, _| provider_ids.contains(id)))
}
