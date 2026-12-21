//! Copying text through the session's clipboard tool, fed via stdin without a shell.

use crate::i18n::t;
use std::io::{self, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Longest wait for a clipboard tool before it is stopped.
#[cfg_attr(test, allow(dead_code))]
const WAIT: Duration = Duration::from_secs(2);

/// Tools to try in order: Wayland (Omarchy), X11, then macOS.
fn tools(wayland: bool, x11: bool) -> Vec<&'static [&'static str]> {
    let mut tools: Vec<&'static [&'static str]> = Vec::new();
    if wayland {
        tools.push(&["wl-copy"]);
    }
    if x11 {
        tools.push(&["xclip", "-selection", "clipboard"]);
        tools.push(&["xsel", "--clipboard", "--input"]);
    }
    if cfg!(target_os = "macos") {
        tools.push(&["pbcopy"]);
    }
    tools
}

#[cfg(not(test))]
pub fn copy(text: &str) -> Result<(), String> {
    let set = |name| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    for tool in tools(set("WAYLAND_DISPLAY"), set("DISPLAY")) {
        match run(tool, text, WAIT) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            result => return result.map_err(|e| e.to_string()),
        }
    }
    Err(t().no_clipboard_tool.into())
}

#[cfg(test)]
thread_local! {
    /// Texts the tests "copied": the real clipboard stays untouched.
    pub static COPIED: std::cell::RefCell<Vec<String>> = Default::default();
}

#[cfg(test)]
pub fn copy(text: &str) -> Result<(), String> {
    COPIED.with(|c| c.borrow_mut().push(text.into()));
    Ok(())
}

/// Runs `tool` with `text` on stdin and waits at most `wait`. Output is discarded,
/// so a tool that stays in the background to serve the clipboard cannot hold us.
fn run(tool: &[&str], text: &str, wait: Duration) -> io::Result<()> {
    let mut child = Command::new(tool[0])
        .args(&tool[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let mut stdin = child.stdin.take().unwrap();
    let text = text.to_owned();
    let (tx, rx) = mpsc::channel();
    // A separate writer cannot block us: killing a stuck tool breaks the pipe.
    std::thread::spawn(move || tx.send(stdin.write_all(text.as_bytes())));
    let deadline = Instant::now() + wait;
    let failed = || io::Error::other(format!("{} {}", tool[0], t().tool_failed));
    loop {
        if let Some(status) = child.try_wait()? {
            let written = rx.recv_timeout(deadline.saturating_duration_since(Instant::now()));
            return match written {
                Ok(Ok(())) if status.success() => Ok(()),
                _ => Err(failed()),
            };
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::other(format!("{} {}", tool[0], t().tool_silent)));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_order() {
        let mac: &[&[&str]] = if cfg!(target_os = "macos") {
            &[&["pbcopy"]]
        } else {
            &[]
        };
        let wl: &[&str] = &["wl-copy"];
        let x: [&[&str]; 2] = [
            &["xclip", "-selection", "clipboard"],
            &["xsel", "--clipboard", "--input"],
        ];
        assert_eq!(tools(true, true), [&[wl], &x[..], mac].concat());
        assert_eq!(tools(false, true), [&x[..], mac].concat());
        assert_eq!(tools(false, false), mac);
    }

    #[test]
    fn run_feeds_stdin_and_bounds_waits() {
        let short = Duration::from_millis(200);
        assert!(run(&["cat"], "a\nб", short).is_ok());
        assert!(run(&["false"], "a", short).is_err());
        let missing = run(&["tgtui-no-such-tool"], "a", short).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
        let started = Instant::now();
        let slow = run(&["sleep", "5"], "a", short).unwrap_err();
        assert!(slow.to_string().contains("не ответил"));
        assert!(started.elapsed() < Duration::from_secs(2));
    }
}
