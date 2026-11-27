//! The pseudo terminal an installed agent runs in (spec 0027 AC-1, AC-5,
//! AC-14). Rust owns it: the child process, every key sent to it, its
//! output (batched to the webview and kept in a 2 MB scrollback), and the
//! kill of its whole process tree.
//!
//! Nothing read from the terminal is ever logged: the screen can hold your
//! prompts, schema and query results.

use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How much output a session keeps for a view that mounts later (AC-5).
pub const SCROLLBACK_BYTES: usize = 2 * 1024 * 1024;
/// Output is sent at most this often, or sooner once a batch is this big.
const BATCH_EVERY: Duration = Duration::from_millis(16);
const BATCH_BYTES: usize = 32 * 1024;
/// How many lines the exit panel shows (AC-13).
pub const TAIL_LINES: usize = 20;

/// What to start, and where.
#[derive(Debug, Clone)]
pub struct Spawn {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: PathBuf,
    pub cols: u16,
    pub rows: u16,
}

/// The last output, capped at `SCROLLBACK_BYTES`.
#[derive(Default)]
struct Scrollback {
    bytes: VecDeque<u8>,
    /// Bytes were dropped from the front, so the first line is partial.
    trimmed: bool,
}

impl Scrollback {
    fn push(&mut self, chunk: &[u8]) {
        self.bytes.extend(chunk);
        let over = self.bytes.len().saturating_sub(SCROLLBACK_BYTES);
        if over > 0 {
            self.bytes.drain(..over);
            self.trimmed = true;
        }
    }

    /// A copy that starts on a whole line once the front was trimmed, so a
    /// view never begins inside an escape sequence or a character.
    fn snapshot(&self) -> Vec<u8> {
        let mut out: Vec<u8> = self.bytes.iter().copied().collect();
        if self.trimmed {
            if let Some(nl) = out.iter().position(|&b| b == b'\n') {
                out.drain(..=nl);
            }
        }
        out
    }
}

pub struct Pty {
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: Mutex<Box<dyn Write + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    scrollback: Arc<Mutex<Scrollback>>,
    pub pid: Option<u32>,
    /// Set by `kill`, so the exit it causes is not reported as the agent
    /// stopping on its own.
    closing: Arc<AtomicBool>,
}

impl Pty {
    pub fn write(&self, data: &[u8]) -> Result<(), String> {
        let mut w = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        w.write_all(data)
            .and_then(|_| w.flush())
            .map_err(|_| "session_ended".to_string())
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        self.master
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .resize(size(cols, rows))
            .map_err(|_| "session_ended".to_string())
    }

    pub fn snapshot(&self) -> Vec<u8> {
        self.scrollback
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .snapshot()
    }

    pub fn is_closing(&self) -> bool {
        self.closing.load(Ordering::SeqCst)
    }

    /// Set once the session ends, so threads that follow it stop too.
    pub fn closing_flag(&self) -> Arc<AtomicBool> {
        self.closing.clone()
    }

    /// Ends the CLI and every process it started (AC-14).
    pub fn kill(&self) {
        if self.closing.swap(true, Ordering::SeqCst) {
            return;
        }
        match self.pid {
            Some(pid) => super::process::kill_tree(pid),
            None => {
                let _ = self.killer.lock().unwrap_or_else(|e| e.into_inner()).kill();
            }
        }
    }
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        rows: rows.max(2),
        cols: cols.max(10),
        pixel_width: 0,
        pixel_height: 0,
    }
}

/// Starts `spec` in a new terminal. `on_output` gets batched output;
/// `on_exit` gets the exit code and the last lines once the CLI exits on
/// its own (not after `kill`).
pub fn spawn(
    spec: Spawn,
    on_output: impl Fn(Vec<u8>) + Send + 'static,
    on_exit: impl FnOnce(Option<u32>, String) + Send + 'static,
) -> Result<Arc<Pty>, String> {
    let pair = native_pty_system()
        .openpty(size(spec.cols, spec.rows))
        .map_err(|e| format!("pty_failed: {e}"))?;
    let mut cmd = CommandBuilder::new(&spec.program);
    cmd.args(&spec.args);
    cmd.cwd(&spec.cwd);
    for (k, v) in &spec.env {
        cmd.env(k, v);
    }
    // portable-pty starts the child as a session leader on Unix, so its
    // process group is its pid and `kill_tree` reaches everything below.
    let mut child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|e| format!("pty_failed: {e}"))?;
    drop(pair.slave);
    let reader = pair
        .master
        .try_clone_reader()
        .map_err(|e| format!("pty_failed: {e}"))?;
    let writer = pair
        .master
        .take_writer()
        .map_err(|e| format!("pty_failed: {e}"))?;
    let pid = child.process_id();
    let killer = child.clone_killer();
    let scrollback: Arc<Mutex<Scrollback>> = Arc::default();
    let closing = Arc::new(AtomicBool::new(false));

    // Reader: blocking reads into the scrollback, handed on to the batcher.
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn({
        let scrollback = scrollback.clone();
        let mut reader = reader;
        move || {
            let mut buf = vec![0u8; 16 * 1024];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        scrollback
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .push(&buf[..n]);
                        if tx.send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                }
            }
        }
    });

    // Batcher: one event per 16 ms or 32 KB, whichever comes first.
    std::thread::spawn(move || batch(rx, on_output));

    // Waiter: the CLI exiting on its own reports its code and last lines.
    std::thread::spawn({
        let scrollback = scrollback.clone();
        let closing = closing.clone();
        move || {
            let code = child.wait().ok().map(|s| s.exit_code());
            if closing.load(Ordering::SeqCst) {
                return;
            }
            // Let the reader catch the last output.
            std::thread::sleep(Duration::from_millis(150));
            let snap = scrollback
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .snapshot();
            on_exit(code, tail(&snap, TAIL_LINES));
        }
    });

    Ok(Arc::new(Pty {
        master: Mutex::new(pair.master),
        writer: Mutex::new(writer),
        killer: Mutex::new(killer),
        scrollback,
        pid,
        closing,
    }))
}

fn batch(rx: mpsc::Receiver<Vec<u8>>, on_output: impl Fn(Vec<u8>)) {
    let mut pending: Vec<u8> = Vec::new();
    let mut since: Option<Instant> = None;
    loop {
        let wait = since.map_or(Duration::from_secs(3600), |t| {
            BATCH_EVERY.saturating_sub(t.elapsed())
        });
        match rx.recv_timeout(wait) {
            Ok(chunk) => {
                pending.extend_from_slice(&chunk);
                since.get_or_insert_with(Instant::now);
                if pending.len() >= BATCH_BYTES {
                    on_output(std::mem::take(&mut pending));
                    since = None;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if !pending.is_empty() {
                    on_output(std::mem::take(&mut pending));
                }
                since = None;
            }
            Err(RecvTimeoutError::Disconnected) => {
                if !pending.is_empty() {
                    on_output(pending);
                }
                return;
            }
        }
    }
}

/// The last `n` lines of terminal output as plain text: escape sequences
/// removed, and a line redrawn with `\r` kept as its last state.
pub fn tail(bytes: &[u8], n: usize) -> String {
    let text = super::process::strip_escapes(&String::from_utf8_lossy(bytes));
    let lines: Vec<&str> = text
        .split('\n')
        .map(|l| l.trim_end_matches('\r'))
        .map(|l| l.rsplit('\r').next().unwrap_or(l).trim_end())
        .collect();
    let end = lines
        .iter()
        .rposition(|l| !l.is_empty())
        .map_or(0, |i| i + 1);
    lines[end.saturating_sub(n)..end].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrollback_keeps_the_last_bytes_from_a_whole_line() {
        let mut s = Scrollback::default();
        s.push(b"first line\n");
        assert_eq!(s.snapshot(), b"first line\n");
        let big = vec![b'x'; SCROLLBACK_BYTES];
        s.push(&big);
        s.push(b"\nlast");
        let snap = s.snapshot();
        assert!(snap.len() < SCROLLBACK_BYTES);
        assert_eq!(snap, b"last");
    }

    #[test]
    fn the_tail_is_plain_text() {
        let out = b"\x1b[1;32mhello\x1b[0m\r\nprogress 10%\rprogress 100%\r\n\x1b]0;title\x07done\r\n\r\n";
        assert_eq!(tail(out, 20), "hello\nprogress 100%\ndone");
        assert_eq!(tail(out, 1), "done");
        assert_eq!(tail(b"", 5), "");
    }

    #[cfg(unix)]
    #[test]
    fn output_is_batched_and_the_tree_is_killed() {
        let dir = std::env::temp_dir().join(format!("ai-pty-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let out: Arc<Mutex<Vec<u8>>> = Arc::default();
        let sink = out.clone();
        // Prints the folder, starts a child that outlives a plain kill of
        // its parent, then waits for input.
        let spec = Spawn {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                "pwd; sleep 60 & echo child $!; read line; echo got $line".into(),
            ],
            env: vec![],
            cwd: dir.clone(),
            cols: 80,
            rows: 24,
        };
        let pty = spawn(spec, move |b| sink.lock().unwrap().extend(b), |_, _| {}).unwrap();
        let text = || String::from_utf8_lossy(&out.lock().unwrap()).to_string();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !text().contains("child ") && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let dir_name = dir.file_name().unwrap().to_string_lossy().to_string();
        assert!(text().contains(&dir_name), "{}", text());
        pty.write(b"hi\r").unwrap();
        while !text().contains("got hi") && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(text().contains("got hi"));
        assert_eq!(pty.snapshot(), out.lock().unwrap().clone());

        let t = text();
        let child: i32 = t
            .split("child ")
            .nth(1)
            .and_then(|s| s.split_whitespace().next())
            .and_then(|s| s.parse().ok())
            .unwrap();
        pty.kill();
        std::thread::sleep(Duration::from_millis(500));
        // SAFETY: signal 0 only checks whether the process still exists.
        let alive = unsafe { libc::kill(child, 0) } == 0;
        assert!(!alive, "the background child was killed with the group");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
