//! Where Claude Code keeps its own files, so History can find the app wide
//! chat's sessions: `<config>/projects/<encoded folder>/<id>.jsonl`.

use super::super::detect;
use std::path::{Path, PathBuf};

/// Claude Code's own folder: `CLAUDE_CONFIG_DIR`, else `~/.claude`.
pub fn config_dir() -> Option<PathBuf> {
    match std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) {
        Some(d) => Some(PathBuf::from(d)),
        None => detect::home().map(|h| h.join(".claude")),
    }
}

/// How Claude Code names a folder's project: every character that isn't a
/// letter or a digit becomes `-`.
pub fn encode(dir: &Path) -> String {
    dir.display()
        .to_string()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_encode_the_way_claude_code_names_them() {
        assert_eq!(
            encode(Path::new("/Users/me/Library/Application Support/x.y/ai")),
            "-Users-me-Library-Application-Support-x-y-ai"
        );
    }
}
