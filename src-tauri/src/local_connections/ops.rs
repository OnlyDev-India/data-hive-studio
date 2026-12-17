use super::model::{meta_from_input, LocalConnInput, LocalConnMeta, LocalConnectionSecret};
use crate::secret_store::{self, SecretRecord};
use std::collections::BTreeMap;
use std::path::Path;
use tauri::Manager;

fn connections_path(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("connections.json"))
}

fn load_meta_map(app: &tauri::AppHandle) -> Result<BTreeMap<String, LocalConnMeta>, String> {
    let path = connections_path(app)?;
    load_meta_map_in(path.parent().expect("connections.json has a folder"))
}

/// The saved entries in `dir`, each with a permanent id (spec 0032 AC-1).
/// An entry with no id, or with an id an earlier entry (by name) already
/// uses, gets a fresh one, and the file is written back before this
/// returns, so no id that is not on disk is ever handed out.
fn load_meta_map_in(dir: &Path) -> Result<BTreeMap<String, LocalConnMeta>, String> {
    let path = dir.join("connections.json");
    if !path.exists() {
        return Ok(BTreeMap::new());
    }
    let raw = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    if raw.trim().is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut map: BTreeMap<String, LocalConnMeta> =
        serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    if mint_ids(&mut map) {
        save_meta_map_in(dir, &map)?;
    }
    Ok(map)
}

/// Gives every entry a unique id, in name order: a missing id or a repeat
/// of one already seen gets a new UUID. True when anything changed.
fn mint_ids(map: &mut BTreeMap<String, LocalConnMeta>) -> bool {
    let mut seen = std::collections::HashSet::new();
    let mut changed = false;
    for meta in map.values_mut() {
        if meta.id.trim().is_empty() || seen.contains(&meta.id) {
            meta.id = new_id();
            changed = true;
        }
        seen.insert(meta.id.clone());
    }
    changed
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn save_meta_map_in(dir: &Path, map: &BTreeMap<String, LocalConnMeta>) -> Result<(), String> {
    let raw = serde_json::to_string_pretty(map).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("connections.json"), raw).map_err(|e| e.to_string())
}

/// Names of the connections saved in `dir`, for the secret store.
pub(crate) fn saved_names_in(dir: &Path) -> Result<Vec<String>, String> {
    Ok(load_meta_map_in(dir)?.into_keys().collect())
}

fn save_meta_map(
    app: &tauri::AppHandle,
    map: &BTreeMap<String, LocalConnMeta>,
) -> Result<(), String> {
    let path = connections_path(app)?;
    save_meta_map_in(path.parent().expect("connections.json has a folder"), map)
}

/// Every saved connection, read fresh, for matching an open connection's
/// target (spec 0030). A file that can't be read gives none.
pub(crate) fn saved_all(app: &tauri::AppHandle) -> Vec<LocalConnMeta> {
    load_meta_map(app)
        .map(|m| m.into_values().collect())
        .unwrap_or_default()
}

/// One saved connection by name, for the AI assistant's access level.
pub(crate) fn saved_meta(
    app: &tauri::AppHandle,
    name: &str,
) -> Result<Option<LocalConnMeta>, String> {
    Ok(load_meta_map(app)?.remove(name))
}

/// Sets only the AI access level of a saved connection (spec 0026). `None`
/// clears it, so the entry follows its label again (spec 0031 AC-2).
pub(crate) fn set_ai_access(
    app: &tauri::AppHandle,
    name: &str,
    level: Option<crate::ai::settings::AiAccess>,
) -> Result<(), String> {
    let mut map = load_meta_map(app)?;
    let meta = map.get_mut(name).ok_or("unknown_connection")?;
    meta.ai_access = level;
    save_meta_map(app, &map)
}

// ---- Commands ------------------------------------------------------------
#[tauri::command]
pub fn list_local_connections(app: tauri::AppHandle) -> Result<Vec<LocalConnMeta>, String> {
    Ok(load_meta_map(&app)?.into_values().collect())
}

/// The SSH fields only count while the tunnel is on.
fn ssh_field(
    input: &LocalConnInput,
    value: &Option<String>,
    stored: Option<String>,
) -> Option<String> {
    input.ssh_host.as_ref().and(value.clone().or(stored))
}

#[tauri::command]
pub fn save_local_connection(
    app: tauri::AppHandle,
    input: LocalConnInput,
) -> Result<LocalConnMeta, String> {
    let mut map = load_meta_map(&app)?;
    let mut meta = meta_from_input(&input)?;
    // Saving over an entry of the same name keeps its id (spec 0032 AC-1).
    meta.id = map.get(&meta.name).map_or_else(new_id, |m| m.id.clone());
    let store = secret_store::store(&app)?;
    if meta.remember_secret {
        let password = input
            .password
            .clone()
            .ok_or_else(|| "password is required to save a new connection".to_string())?;
        let record = SecretRecord {
            password: Some(password),
            ssh_password: ssh_field(&input, &input.ssh_password, None),
            ssh_key_passphrase: ssh_field(&input, &input.ssh_key_passphrase, None),
        };
        store.put(&meta.name, record)?;
    } else {
        store.remove(&meta.name)?;
    }
    map.insert(meta.name.clone(), meta.clone());
    save_meta_map(&app, &map)?;
    Ok(meta)
}

/// A field left blank keeps the stored one; a secret that was missing stays
/// missing without an error.
fn merged_record(input: &LocalConnInput, existing: &SecretRecord) -> SecretRecord {
    SecretRecord {
        password: input.password.clone().or(existing.password.clone()),
        ssh_password: ssh_field(input, &input.ssh_password, existing.ssh_password.clone()),
        ssh_key_passphrase: ssh_field(
            input,
            &input.ssh_key_passphrase,
            existing.ssh_key_passphrase.clone(),
        ),
    }
}

#[tauri::command]
pub fn update_local_connection(
    app: tauri::AppHandle,
    old_name: String,
    input: LocalConnInput,
) -> Result<LocalConnMeta, String> {
    let mut map = load_meta_map(&app)?;
    if !map.contains_key(&old_name) {
        return Err("connection not found".into());
    }
    let mut meta = meta_from_input(&input)?;
    let old = map.get(&old_name).expect("checked above");
    meta.ai_access = old.ai_access;
    // A rename or an edit keeps the entry's id (spec 0032 AC-3).
    meta.id = old.id.clone();
    let store = secret_store::store(&app)?;
    if meta.remember_secret {
        let existing = store.get(&old_name)?.unwrap_or_default();
        let record = merged_record(&input, &existing);
        store.rename(&old_name, &meta.name)?;
        if record != existing {
            store.put(&meta.name, record)?;
        }
    } else {
        store.remove(&old_name)?;
        store.remove(&meta.name)?;
    }
    map.remove(&old_name);
    map.insert(meta.name.clone(), meta.clone());
    save_meta_map(&app, &map)?;
    Ok(meta)
}

#[tauri::command]
pub fn delete_local_connection(app: tauri::AppHandle, name: String) -> Result<(), String> {
    let mut map = load_meta_map(&app)?;
    map.remove(&name);
    save_meta_map(&app, &map)?;
    if let Ok(store) = secret_store::store(&app) {
        let _ = store.remove(&name);
    }
    Ok(())
}

/// Fetch a saved connection's real secrets (DB password, and SSH
/// password/key-passphrase if it tunnels through SSH) — called right before
/// actually opening it (`connect_postgres`/`connect_mongodb`/…), never
/// stored back in plain state on the frontend beyond that.
#[tauri::command]
pub fn get_local_connection_secret(
    app: tauri::AppHandle,
    name: String,
) -> Result<LocalConnectionSecret, String> {
    let record = secret_store::store(&app)?.get(&name)?.unwrap_or_default();
    let password = record
        .password
        .ok_or_else(|| "no stored password for this connection".to_string())?;
    Ok(LocalConnectionSecret {
        password,
        ssh_password: record.ssh_password,
        ssh_key_passphrase: record.ssh_key_passphrase,
    })
}

/// One-time import from the frontend's pre-keychain `localStorage` storage.
/// The frontend calls this exactly once, when `list_local_connections`
/// comes back empty but `localStorage` still has saved connections. Skips
/// any name already present, so it's safe to call more than once.
#[tauri::command]
pub fn migrate_local_connections(
    app: tauri::AppHandle,
    entries: Vec<LocalConnInput>,
) -> Result<usize, String> {
    let mut map = load_meta_map(&app)?;
    let store = secret_store::store(&app)?;
    let mut migrated = 0usize;
    for input in entries {
        if map.contains_key(&input.name) {
            continue;
        }
        let Some(password) = input.password.clone() else {
            continue;
        };
        // Entries from before labels existed carry no guard, so this only
        // skips an entry whose label or colour is invalid.
        let Ok(mut meta) = meta_from_input(&input) else {
            continue;
        };
        meta.id = new_id();
        store.put(
            &meta.name,
            SecretRecord {
                password: Some(password),
                ..Default::default()
            },
        )?;
        map.insert(meta.name.clone(), meta);
        migrated += 1;
    }
    save_meta_map(&app, &map)?;
    Ok(migrated)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(extra: serde_json::Value) -> LocalConnInput {
        let mut base = serde_json::json!({
            "name": "a", "kind": "postgres", "host": "h", "port": 5432, "user": "u", "database": "d"
        });
        base.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(base).unwrap()
    }

    fn stored() -> SecretRecord {
        SecretRecord {
            password: Some("pw".into()),
            ssh_password: Some("sp".into()),
            ssh_key_passphrase: Some("kp".into()),
        }
    }

    fn temp_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("dh-saved-ids-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Spec 0032 AC-1: an older file loads with ids, writes them, and the
    /// next load hands out the same ones.
    #[test]
    fn older_files_get_ids_written_back_once() {
        let dir = temp_dir();
        let raw = serde_json::json!({
            "a": {"name":"a","kind":"postgres","host":"h","port":5432,"user":"u","database":"d"},
            "b": {"name":"b","kind":"sqlite","host":"","port":0,"user":"","database":"","source_path":"/x.db"}
        });
        std::fs::write(dir.join("connections.json"), raw.to_string()).unwrap();
        let first = load_meta_map_in(&dir).unwrap();
        let (a, b) = (first["a"].id.clone(), first["b"].id.clone());
        assert!(uuid::Uuid::parse_str(&a).is_ok() && uuid::Uuid::parse_str(&b).is_ok());
        assert_ne!(a, b);
        let on_disk = std::fs::read_to_string(dir.join("connections.json")).unwrap();
        assert!(on_disk.contains(&a) && on_disk.contains(&b));
        let second = load_meta_map_in(&dir).unwrap();
        assert_eq!(second["a"].id, a);
        assert_eq!(second["b"].id, b);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A repeated id (a hand edited file) is replaced on the entry that
    /// sorts later by name; the first keeps it.
    #[test]
    fn duplicate_ids_are_repaired_on_the_later_entry() {
        let dir = temp_dir();
        let raw = serde_json::json!({
            "b": {"id":"same","name":"b","kind":"postgres","host":"h","port":5432,"user":"u","database":"d"},
            "a": {"id":"same","name":"a","kind":"postgres","host":"h","port":5432,"user":"u","database":"d"}
        });
        std::fs::write(dir.join("connections.json"), raw.to_string()).unwrap();
        let map = load_meta_map_in(&dir).unwrap();
        assert_eq!(map["a"].id, "same");
        assert_ne!(map["b"].id, "same");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Ids already unique are never rewritten, so a plain load doesn't write.
    #[test]
    fn unique_ids_are_left_alone() {
        let mut map = BTreeMap::new();
        for (n, id) in [("a", "1"), ("b", "2")] {
            let mut m: LocalConnMeta = serde_json::from_value(serde_json::json!({
                "id": id, "name": n, "kind":"postgres","host":"h","port":5432,"user":"u","database":"d"
            }))
            .unwrap();
            m.name = n.into();
            map.insert(n.to_string(), m);
        }
        assert!(!mint_ids(&mut map));
    }

    /// A load that can't write the minted ids back fails rather than hand
    /// out ids that aren't on disk.
    #[cfg(unix)]
    #[test]
    fn a_failed_write_back_is_an_error() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir();
        let raw = serde_json::json!({
            "a": {"name":"a","kind":"postgres","host":"h","port":5432,"user":"u","database":"d"}
        });
        let file = dir.join("connections.json");
        std::fs::write(&file, raw.to_string()).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o444)).unwrap();
        assert!(load_meta_map_in(&dir).is_err());
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn blank_fields_keep_the_stored_secrets() {
        let edit = input(serde_json::json!({ "ssh_host": "jump" }));
        assert_eq!(merged_record(&edit, &stored()), stored());
    }

    #[test]
    fn new_values_replace_the_stored_ones() {
        let edit = input(
            serde_json::json!({ "password": "new", "ssh_host": "jump", "ssh_password": "s2" }),
        );
        let merged = merged_record(&edit, &stored());
        assert_eq!(merged.password.as_deref(), Some("new"));
        assert_eq!(merged.ssh_password.as_deref(), Some("s2"));
        assert_eq!(merged.ssh_key_passphrase.as_deref(), Some("kp"));
    }

    #[test]
    fn turning_the_tunnel_off_clears_the_ssh_fields() {
        let merged = merged_record(&input(serde_json::json!({})), &stored());
        assert_eq!(merged.password.as_deref(), Some("pw"));
        assert!(merged.ssh_password.is_none() && merged.ssh_key_passphrase.is_none());
    }

    #[test]
    fn editing_with_a_missing_secret_leaves_it_missing() {
        let merged = merged_record(&input(serde_json::json!({})), &SecretRecord::default());
        assert!(merged.is_empty());
    }
}
