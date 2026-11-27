//! Readers for an agent's own session log (spec 0027 AC-6): the chat view
//! is drawn from these, never from screen text. Log formats are not a
//! stable contract, so each reader skips what it doesn't know.

pub mod claude;

use super::super::events::ChatItem;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// What a log line means for the session.
#[derive(Debug, Clone, PartialEq)]
pub enum LogEvent {
    Item(ChatItem),
    /// One of the agent's own tools started or got its result (for the 3
    /// second rule in AC-9).
    ToolStarted(String),
    ToolDone(String),
    Model(String),
    Mode(String),
    /// You sent a prompt; the turn runs until `TurnEnded`.
    TurnStarted,
    TurnEnded,
}

/// Follows a file that is appended to, a line at a time. A file that isn't
/// there yet reads as empty; one that shrank is read again from the start.
pub struct Tail {
    path: PathBuf,
    offset: u64,
    partial: Vec<u8>,
}

impl Tail {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            offset: 0,
            partial: Vec::new(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The whole lines written since the last call.
    pub fn lines(&mut self) -> Vec<String> {
        let Ok(mut f) = std::fs::File::open(&self.path) else {
            return Vec::new();
        };
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        if len < self.offset {
            self.offset = 0;
            self.partial.clear();
        }
        if len == self.offset || f.seek(SeekFrom::Start(self.offset)).is_err() {
            return Vec::new();
        }
        let mut buf = Vec::new();
        if f.take(len - self.offset).read_to_end(&mut buf).is_err() {
            return Vec::new();
        }
        self.offset += buf.len() as u64;
        self.partial.extend_from_slice(&buf);
        let Some(last_nl) = self.partial.iter().rposition(|&b| b == b'\n') else {
            return Vec::new();
        };
        let rest = self.partial.split_off(last_nl + 1);
        let done = std::mem::replace(&mut self.partial, rest);
        String::from_utf8_lossy(&done)
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect()
    }
}

/// A tool's input in a few words: the field that says what it does, on
/// one line, cut at 120 characters.
pub fn summary(input: &serde_json::Value) -> String {
    const KEYS: [&str; 9] = [
        "command",
        "file_path",
        "path",
        "pattern",
        "url",
        "query",
        "description",
        "prompt",
        "notebook_path",
    ];
    let pick = KEYS
        .iter()
        .find_map(|k| input.get(k).and_then(|v| v.as_str()))
        .or_else(|| input.as_object()?.values().find_map(|v| v.as_str()))
        .unwrap_or_default();
    let line = pick.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(120) {
        Some((i, _)) => format!("{}…", &line[..i]),
        None => line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn a_tail_returns_whole_new_lines() {
        let dir = std::env::temp_dir().join(format!("ai-tail-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("log.jsonl");
        let mut t = Tail::new(path.clone());
        assert!(t.lines().is_empty(), "a missing file reads empty");
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(b"one\ntw").unwrap();
        assert_eq!(t.lines(), vec!["one"]);
        f.write_all(b"o\nthree\n").unwrap();
        assert_eq!(t.lines(), vec!["two", "three"]);
        assert!(t.lines().is_empty());
        std::fs::write(&path, b"new\n").unwrap();
        assert_eq!(t.lines(), vec!["new"], "a shorter file starts over");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn summaries_are_short_and_on_one_line() {
        assert_eq!(
            summary(&serde_json::json!({"command": "ls -la\n  /tmp"})),
            "ls -la /tmp"
        );
        assert_eq!(summary(&serde_json::json!({"other": "x"})), "x");
        let long = "a".repeat(200);
        assert_eq!(
            summary(&serde_json::json!({ "query": long }))
                .chars()
                .count(),
            121
        );
    }
}
