//! `ai-settings.json` in the app data folder: whether the assistant is on,
//! the providers you added, and the limits. Read and written only here; it
//! never holds a key (those live in `ai-secrets.bin`, see `secrets.rs`).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const FILE: &str = "ai-settings.json";
const VERSION: u32 = 1;

pub const TOOL_CALLS_RANGE: (u32, u32) = (5, 100);
pub const READ_TIMEOUT_RANGE: (u32, u32) = (5, 300);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Agent,
    Api,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentKind {
    Claude,
    Codex,
    Gemini,
    Opencode,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApiKind {
    Anthropic,
    Openai,
    Gemini,
    OpenaiCompat,
}

/// How much of a connection may leave the machine (AC-12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiAccess {
    Off,
    Schema,
    SchemaResults,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderConfig {
    pub id: String,
    pub kind: ProviderKind,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api: Option<ApiKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiSettings {
    pub version: u32,
    pub enabled: bool,
    pub setup_done: bool,
    pub default_provider_id: Option<String>,
    pub max_tool_calls: u32,
    pub read_timeout_secs: u32,
    pub providers: Vec<ProviderConfig>,
    /// The agent workspace folder of each connection that isn't saved
    /// locally (shared or opened without saving), by stable connection key
    /// (spec 0027). Only Rust writes it; a save from the webview keeps it.
    pub shared_workspaces: BTreeMap<String, String>,
    /// The view each installed agent opens in, by provider id (spec 0027
    /// AC-10). Missing means chat. Only `ai_view_set` writes it.
    pub agent_views: BTreeMap<String, AgentView>,
    /// Your last picks per installed agent, by provider id (spec 0029).
    /// Only Rust writes it; a save from the webview keeps it.
    pub agent_prefs: BTreeMap<String, AgentPref>,
    /// The view moves to what the agent opens (spec 0029 AC-11).
    pub follow_agent: bool,
    /// When Clear history last ran, in ms, by provider id (spec 0029
    /// AC-31): History hides an agent's sessions older than this when DH
    /// Studio can't delete them. Only Rust writes it.
    pub history_cleared_at: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentPref {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentView {
    Chat,
    Terminal,
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            version: VERSION,
            enabled: false,
            setup_done: false,
            default_provider_id: None,
            max_tool_calls: 25,
            read_timeout_secs: 30,
            providers: Vec::new(),
            shared_workspaces: BTreeMap::new(),
            agent_views: BTreeMap::new(),
            agent_prefs: BTreeMap::new(),
            follow_agent: true,
            history_cleared_at: BTreeMap::new(),
        }
    }
}

impl AiSettings {
    pub fn provider(&self, id: &str) -> Option<&ProviderConfig> {
        self.providers.iter().find(|p| p.id == id)
    }

    /// Rejects out of range limits, a default that names no provider, and a
    /// provider missing the fields its kind needs. Errors are the command
    /// error codes (`invalid_range`, `unknown_provider`).
    pub fn validate(&self) -> Result<(), String> {
        let in_range = |v: u32, (lo, hi): (u32, u32)| (lo..=hi).contains(&v);
        if !in_range(self.max_tool_calls, TOOL_CALLS_RANGE)
            || !in_range(self.read_timeout_secs, READ_TIMEOUT_RANGE)
        {
            return Err("invalid_range".into());
        }
        if let Some(id) = &self.default_provider_id {
            if self.provider(id).is_none() {
                return Err("unknown_provider".into());
            }
        }
        for p in &self.providers {
            let ok = match p.kind {
                ProviderKind::Agent => match p.agent {
                    Some(AgentKind::Custom) => {
                        p.command.as_deref().is_some_and(|c| !c.trim().is_empty())
                    }
                    Some(_) => true,
                    None => false,
                },
                ProviderKind::Api => {
                    let has_model = p.model.as_deref().is_some_and(|m| !m.trim().is_empty());
                    match p.api {
                        Some(ApiKind::OpenaiCompat) => {
                            has_model && p.base_url.as_deref().is_some_and(|u| !u.trim().is_empty())
                        }
                        Some(_) => has_model,
                        None => false,
                    }
                }
            };
            if !ok || p.id.is_empty() {
                return Err(format!("invalid_provider: {}", p.label));
            }
        }
        Ok(())
    }
}

pub fn path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

/// A missing or unreadable file is the default (off), so a damaged file can
/// never turn the assistant on.
pub fn load(dir: &Path) -> AiSettings {
    let Ok(raw) = std::fs::read(path(dir)) else {
        return AiSettings::default();
    };
    match serde_json::from_slice::<AiSettings>(&raw) {
        Ok(s) => s,
        Err(e) => {
            log::warn!("ai settings unreadable, using defaults: {e}");
            AiSettings::default()
        }
    }
}

/// Writes `<file>.tmp` then renames it over the file, so a crash leaves the
/// old settings or the new ones, never half.
pub fn save(dir: &Path, settings: &AiSettings) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let bytes = serde_json::to_vec_pretty(settings).map_err(|e| e.to_string())?;
    let file = path(dir);
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &file).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anthropic(id: &str) -> ProviderConfig {
        ProviderConfig {
            id: id.into(),
            kind: ProviderKind::Api,
            label: "Anthropic".into(),
            agent: None,
            command: None,
            args: vec![],
            api: Some(ApiKind::Anthropic),
            base_url: None,
            model: Some("claude-opus-5-5".into()),
        }
    }

    #[test]
    fn fresh_install_is_off() {
        let dir = std::env::temp_dir().join(format!("ai-settings-{}", uuid::Uuid::new_v4()));
        let s = load(&dir);
        assert!(!s.enabled);
        assert!(!s.setup_done);
        assert_eq!(s.max_tool_calls, 25);
        assert_eq!(s.read_timeout_secs, 30);
    }

    #[test]
    fn round_trips_and_damaged_file_reads_as_off() {
        let dir = std::env::temp_dir().join(format!("ai-settings-{}", uuid::Uuid::new_v4()));
        let mut s = AiSettings {
            enabled: true,
            ..Default::default()
        };
        s.providers.push(anthropic("p1"));
        s.default_provider_id = Some("p1".into());
        save(&dir, &s).unwrap();
        assert_eq!(load(&dir), s);
        std::fs::write(path(&dir), b"{not json").unwrap();
        assert!(!load(&dir).enabled);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// spec 0030 AC-11: an old file with the retired key still loads, and
    /// the next save drops it.
    #[test]
    fn an_old_shared_access_key_loads_and_is_dropped_on_save() {
        let dir = std::env::temp_dir().join(format!("ai-settings-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            path(&dir),
            br#"{"enabled": true, "shared_access": {"postgres:shop": "schema_results"}}"#,
        )
        .unwrap();
        let s = load(&dir);
        assert!(s.enabled, "the file loaded rather than falling back to defaults");
        save(&dir, &s).unwrap();
        let raw = std::fs::read_to_string(path(&dir)).unwrap();
        assert!(!raw.contains("shared_access"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_rejects_bad_ranges_and_unknown_default() {
        let mut s = AiSettings {
            max_tool_calls: 4,
            ..Default::default()
        };
        assert_eq!(s.validate().unwrap_err(), "invalid_range");
        s.max_tool_calls = 25;
        s.read_timeout_secs = 301;
        assert_eq!(s.validate().unwrap_err(), "invalid_range");
        s.read_timeout_secs = 30;
        s.default_provider_id = Some("nope".into());
        assert_eq!(s.validate().unwrap_err(), "unknown_provider");
        s.providers.push(anthropic("nope"));
        assert!(s.validate().is_ok());
        s.providers[0].model = None;
        assert!(s.validate().unwrap_err().starts_with("invalid_provider"));
    }
}
