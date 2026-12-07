//! Finding the agents installed on your machine (AC-3). One table row per
//! agent: the binary it ships and the command that signs it in from a
//! terminal. How each one starts, with its own tools switched off, lives
//! in its driver (spec 0029 AC-3, AC-4).
//!
//! Detection runs nothing but `--version`, and needs no Node.js: no agent
//! runs through a downloaded adapter.

use super::settings::AgentKind;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

/// The name DH Studio's MCP server goes by inside an agent.
pub const MCP_SERVER_NAME: &str = "dhstudio";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectStatus {
    Found,
    /// Installed, but DH Studio can't hold its own tools off yet, so it
    /// is not offered (spec 0029 AC-4).
    NotLocked,
    NotFound,
    Error,
}

#[derive(Debug, Clone, Serialize)]
pub struct DetectedAgent {
    pub agent: AgentKind,
    pub label: &'static str,
    pub path: Option<String>,
    pub version: Option<String>,
    pub status: DetectStatus,
    pub note: Option<String>,
    /// The terminal command that signs this agent in (AC-17).
    pub sign_in: &'static str,
}

struct AgentSpec {
    kind: AgentKind,
    label: &'static str,
    bin: &'static str,
    sign_in: &'static str,
}

const AGENTS: [AgentSpec; 4] = [
    AgentSpec {
        kind: AgentKind::Claude,
        label: "Claude Code",
        bin: "claude",
        sign_in: "claude",
    },
    AgentSpec {
        kind: AgentKind::Codex,
        label: "Codex",
        bin: "codex",
        sign_in: "codex login",
    },
    AgentSpec {
        kind: AgentKind::Gemini,
        label: "Gemini CLI",
        bin: "gemini",
        sign_in: "gemini",
    },
    AgentSpec {
        kind: AgentKind::Opencode,
        label: "OpenCode",
        bin: "opencode",
        sign_in: "opencode auth login",
    },
];

fn spec(kind: AgentKind) -> Option<&'static AgentSpec> {
    AGENTS.iter().find(|a| a.kind == kind)
}

pub fn label(kind: AgentKind) -> &'static str {
    spec(kind).map(|s| s.label).unwrap_or("Custom agent")
}

const MARK: &str = "__DH_PATH__";

/// The PATH printed between the markers, so a login shell's own greeting
/// or prompt output around it doesn't end up in the PATH.
fn between_marks(out: &str) -> Option<String> {
    let start = out.find(MARK)? + MARK.len();
    let len = out[start..].find(MARK)?;
    Some(out[start..start + len].to_string())
}

/// Runs `cmd` and returns its stdout, or `None` after `timeout`.
fn output_within(mut cmd: Command, timeout: Duration) -> Option<std::process::Output> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    no_window(&mut cmd);
    let child = cmd.spawn().ok()?;
    let (tx, rx) = std::sync::mpsc::channel();
    let pid = child.id();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    match rx.recv_timeout(timeout) {
        Ok(out) => out.ok(),
        Err(_) => {
            kill_pid(pid);
            None
        }
    }
}

#[cfg(windows)]
fn no_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn no_window(_cmd: &mut Command) {}

#[cfg(unix)]
fn kill_pid(pid: u32) {
    // SAFETY: plain signal to a process this module started.
    unsafe {
        libc::kill(pid as i32, libc::SIGKILL);
    }
}

#[cfg(not(unix))]
fn kill_pid(pid: u32) {
    let _ = Command::new("taskkill")
        .args(["/F", "/T", "/PID", &pid.to_string()])
        .output();
}

/// Your login shell's PATH, read once per app run: an app opened from the
/// Dock or Finder gets a bare PATH that misses Homebrew, nvm and friends.
fn login_path() -> &'static str {
    static PATH: OnceLock<String> = OnceLock::new();
    PATH.get_or_init(|| {
        let fallback = std::env::var("PATH").unwrap_or_default();
        if cfg!(windows) {
            return fallback;
        }
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
        let mut cmd = Command::new(shell);
        cmd.args(["-l", "-c", &format!("printf '{MARK}%s{MARK}' \"$PATH\"")]);
        output_within(cmd, Duration::from_secs(5))
            .and_then(|o| between_marks(&String::from_utf8_lossy(&o.stdout)))
            .filter(|p| !p.is_empty())
            .unwrap_or(fallback)
    })
}

pub(crate) fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

/// Where these tools install themselves when the shell doesn't say.
fn known_folders() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(h) = home() {
        for sub in [
            ".local/bin",
            ".claude/local",
            ".npm-global/bin",
            ".bun/bin",
            ".volta/bin",
            ".cargo/bin",
        ] {
            out.push(h.join(sub));
        }
        // nvm: every installed Node, newest name last so it wins ties.
        if let Ok(rd) = std::fs::read_dir(h.join(".nvm/versions/node")) {
            let mut versions: Vec<PathBuf> = rd.flatten().map(|e| e.path().join("bin")).collect();
            versions.sort();
            out.extend(versions.into_iter().rev());
        }
    }
    if cfg!(windows) {
        for var in ["APPDATA", "LOCALAPPDATA"] {
            if let Some(d) = std::env::var_os(var).map(PathBuf::from) {
                out.push(d.join("npm"));
                out.push(d.join("Programs").join("nodejs"));
            }
        }
        out.push(PathBuf::from(r"C:\Program Files\nodejs"));
    } else {
        out.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"].map(PathBuf::from));
    }
    out
}

/// The login PATH, then the known folders, without repeats.
pub fn search_path() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for dir in std::env::split_paths(login_path()).chain(known_folders()) {
        if !dir.as_os_str().is_empty() && !out.contains(&dir) {
            out.push(dir);
        }
    }
    out
}

/// The PATH an agent runs with, so `npx` finds `node` and the adapters find
/// the agent's own helpers.
pub fn child_path() -> String {
    std::env::join_paths(search_path())
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| login_path().to_string())
}

fn is_executable(p: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(p) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

fn find_in(bin: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    let names: Vec<String> = if cfg!(windows) {
        ["exe", "cmd", "bat"]
            .iter()
            .map(|e| format!("{bin}.{e}"))
            .collect()
    } else {
        vec![bin.to_string()]
    };
    dirs.iter()
        .flat_map(|d| names.iter().map(move |n| d.join(n)))
        .find(|p| is_executable(p))
}

/// A binary by name on the search path, or a path you gave as is.
pub fn find(bin_or_path: &str) -> Option<PathBuf> {
    let given = Path::new(bin_or_path);
    if given.components().count() > 1 || given.is_absolute() {
        return is_executable(given).then(|| given.to_path_buf());
    }
    find_in(bin_or_path, &search_path())
}

/// The first line `--version` prints.
fn version_of(path: &Path) -> Result<String, String> {
    let mut cmd = Command::new(path);
    cmd.arg("--version").env("PATH", child_path());
    let out = output_within(cmd, Duration::from_secs(10)).ok_or("--version did not answer")?;
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().map(str::trim).find(|l| !l.is_empty());
    match line {
        Some(l) if out.status.success() => Ok(l.to_string()),
        _ => {
            let err = String::from_utf8_lossy(&out.stderr);
            Err(err
                .lines()
                .next()
                .unwrap_or("--version failed")
                .trim()
                .to_string())
        }
    }
}

/// Checks each known agent: the path you set for it, else the search path,
/// confirmed with `--version`. Blocking: call it off the async runtime.
pub fn detect(overrides: &BTreeMap<AgentKind, String>) -> Vec<DetectedAgent> {
    AGENTS
        .iter()
        .map(|a| {
            let path = match overrides.get(&a.kind).filter(|p| !p.trim().is_empty()) {
                Some(p) => find(p.trim()),
                None => find(a.bin),
            };
            let row = |path: Option<&Path>, version, status, note: Option<String>| DetectedAgent {
                agent: a.kind,
                label: a.label,
                path: path.map(|p| p.display().to_string()),
                version,
                status,
                note,
                sign_in: a.sign_in,
            };
            let Some(path) = path else {
                let note = overrides
                    .contains_key(&a.kind)
                    .then(|| "Nothing runnable at the path you set.".to_string());
                return row(None, None, DetectStatus::NotFound, note);
            };
            match version_of(&path) {
                Ok(v) if !offered(a.kind) => row(
                    Some(&path),
                    Some(v),
                    DetectStatus::NotLocked,
                    Some("DH Studio can't switch its own tools off yet".into()),
                ),
                Ok(v) => row(Some(&path), Some(v), DetectStatus::Found, None),
                Err(e) => row(Some(&path), None, DetectStatus::Error, Some(e)),
            }
        })
        .collect()
}

/// Whether the chat offers this agent: Claude Code always; Codex and an
/// ACP agent only once a real run proved its lockdown.
fn offered(kind: AgentKind) -> bool {
    use super::agent::drivers::{acp, codex};
    match kind {
        AgentKind::Claude => true,
        AgentKind::Codex => codex::launch::locked(),
        _ => acp::launch::locked(kind),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_path_is_read_between_the_marks() {
        let out = format!("Welcome!\n{MARK}/opt/homebrew/bin:/usr/bin{MARK}\nlast login");
        assert_eq!(
            between_marks(&out).as_deref(),
            Some("/opt/homebrew/bin:/usr/bin")
        );
        assert_eq!(between_marks("no marks"), None);
    }

    #[cfg(unix)]
    #[test]
    fn finds_only_executable_files() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("ai-detect-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("fake-agent");
        std::fs::write(&bin, "#!/bin/sh\necho 'fake 1.2.3'\n").unwrap();
        assert_eq!(find_in("fake-agent", std::slice::from_ref(&dir)), None);
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            find_in("fake-agent", std::slice::from_ref(&dir)),
            Some(bin.clone())
        );
        assert_eq!(version_of(&bin).as_deref(), Ok("fake 1.2.3"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unproven_agents_are_found_but_not_offered() {
        assert!(offered(AgentKind::Claude) && offered(AgentKind::Opencode));
        assert!(!offered(AgentKind::Gemini) && !offered(AgentKind::Codex));
        assert!(AGENTS.iter().any(|a| a.kind == AgentKind::Opencode));
    }
}
