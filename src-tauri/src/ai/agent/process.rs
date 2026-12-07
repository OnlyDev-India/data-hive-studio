//! A child process an agent runs as: ended with its whole process tree,
//! and its stderr kept in a small ring for the exit banner (spec 0029
//! AC-35, AC-36). Nothing kept here is ever logged.

use std::collections::VecDeque;
use std::sync::Mutex;

/// How much stderr a driver keeps.
pub const STDERR_BYTES: usize = 64 * 1024;
/// How many lines the exit banner shows.
pub const TAIL_LINES: usize = 20;

/// The last `STDERR_BYTES` an agent wrote to stderr.
#[derive(Default)]
pub struct StderrRing {
    buf: Mutex<VecDeque<u8>>,
}

impl StderrRing {
    pub fn push(&self, bytes: &[u8]) {
        let mut buf = self.buf.lock().unwrap_or_else(|e| e.into_inner());
        buf.extend(bytes);
        let over = buf.len().saturating_sub(STDERR_BYTES);
        buf.drain(..over);
    }

    /// The last `TAIL_LINES` non empty lines, escapes removed.
    pub fn tail(&self) -> String {
        let bytes: Vec<u8> = self
            .buf
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .copied()
            .collect();
        let text = strip_escapes(&String::from_utf8_lossy(&bytes));
        let lines: Vec<&str> = text
            .lines()
            .map(str::trim_end)
            .filter(|l| !l.is_empty())
            .collect();
        lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n")
    }
}

/// Plain text out of terminal output: escape sequences and control
/// characters removed, newlines, carriage returns and tabs kept.
pub(crate) fn strip_escapes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            if !c.is_control() || c == '\n' || c == '\r' || c == '\t' {
                out.push(c);
            }
            continue;
        }
        match chars.next() {
            // CSI: parameters, then one final byte in @..~.
            Some('[') => {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            // OSC and friends: up to BEL or ESC \.
            Some(']' | 'P' | '_' | '^') => {
                while let Some(c) = chars.next() {
                    if c == '\u{7}' {
                        break;
                    }
                    if c == '\u{1b}' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            // A charset pick takes one more character.
            Some('(' | ')' | '*' | '+') => {
                chars.next();
            }
            _ => {}
        }
    }
    out
}

/// Ends the CLI and everything it started: the whole process group on
/// Unix (SIGHUP and SIGTERM, then SIGKILL after 2 seconds), the process
/// tree on Windows.
#[cfg(unix)]
pub(crate) fn kill_tree(pid: u32) {
    let pgid = pid as i32;
    // SAFETY: signals to the process group this module started.
    unsafe {
        libc::killpg(pgid, libc::SIGHUP);
        libc::killpg(pgid, libc::SIGTERM);
    }
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(2));
        unsafe {
            libc::killpg(pgid, libc::SIGKILL);
        }
    });
}

#[cfg(not(unix))]
pub(crate) fn kill_tree(pid: u32) {
    let mut cmd = std::process::Command::new("taskkill");
    cmd.args(["/F", "/T", "/PID", &pid.to_string()]);
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let _ = cmd.output();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_keeps_the_last_bytes_and_lines_without_escapes() {
        let ring = StderrRing::default();
        ring.push(b"\x1b[31merror:\x1b[0m one\n\n");
        for i in 0..30 {
            ring.push(format!("line {i}\n").as_bytes());
        }
        let tail = ring.tail();
        assert_eq!(tail.lines().count(), TAIL_LINES);
        assert!(tail.ends_with("line 29") && !tail.contains('\x1b'));
        ring.push(&vec![b'x'; STDERR_BYTES * 2]);
        assert_eq!(ring.buf.lock().unwrap().len(), STDERR_BYTES);
    }

    /// Starts a parent that starts a child, and returns both pids. The
    /// parent leads its own process group on Unix, as the drivers do.
    fn parent_with_child() -> (std::process::Child, u32) {
        use std::io::BufRead;
        #[cfg(unix)]
        let mut cmd = {
            use std::os::unix::process::CommandExt;
            let mut cmd = std::process::Command::new("sh");
            cmd.args(["-c", "sleep 60 </dev/null >/dev/null 2>&1 & echo $!; wait"]);
            cmd.process_group(0);
            cmd
        };
        #[cfg(windows)]
        let mut cmd = {
            let mut cmd = std::process::Command::new("powershell");
            cmd.args([
                "-NoProfile",
                "-Command",
                "$p = Start-Process ping -ArgumentList '-n','60','127.0.0.1' \
                 -PassThru -WindowStyle Hidden; $p.Id; Wait-Process -Id $p.Id",
            ]);
            cmd
        };
        let mut parent = cmd.stdout(std::process::Stdio::piped()).spawn().unwrap();
        let mut line = String::new();
        std::io::BufReader::new(parent.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        (parent, line.trim().parse().unwrap())
    }

    fn alive(pid: u32) -> bool {
        #[cfg(unix)]
        {
            // SAFETY: signal 0 only checks that the process exists.
            unsafe { libc::kill(pid as i32, 0) == 0 }
        }
        #[cfg(windows)]
        {
            let out = std::process::Command::new("tasklist")
                .args(["/FI", &format!("PID eq {pid}"), "/NH"])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).contains(&pid.to_string())
        }
    }

    /// Runs on every CI platform (spec 0029 step 10): the child a CLI starts
    /// ends with it.
    #[test]
    fn kill_tree_ends_the_child_with_its_parent() {
        let (mut parent, child) = parent_with_child();
        assert!(alive(child), "the child runs before the kill");
        kill_tree(parent.id());
        let _ = parent.wait();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while alive(child) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(!alive(child), "the child outlived its parent");
    }
}
