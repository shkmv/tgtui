//! Clipboard access through session tools without a shell.

use crate::i18n::t;
use std::io::{self, Read, Write};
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

pub enum Content {
    Photo(Vec<u8>),
    Text(String),
}

fn target(types: &str) -> Option<&str> {
    [
        "image/png",
        "image/jpeg",
        "UTF8_STRING",
        "text/plain;charset=utf-8",
        "text/plain",
    ]
    .into_iter()
    .find_map(|want| types.lines().find(|line| line.eq_ignore_ascii_case(want)))
}

pub fn paste() -> crate::Result<Content> {
    let set = |name| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    for (session, list, get) in [
        (
            "WAYLAND_DISPLAY",
            &["wl-paste", "--list-types"][..],
            &["wl-paste", "--no-newline", "--type"][..],
        ),
        (
            "DISPLAY",
            &["xclip", "-selection", "clipboard", "-o", "-t", "TARGETS"],
            &["xclip", "-selection", "clipboard", "-o", "-t"],
        ),
    ] {
        if !set(session) {
            continue;
        }
        let types = match read_tool(list, 65536) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            result => String::from_utf8(result?)?,
        };
        let mime = target(&types).ok_or(t().clipboard_empty)?;
        let mut args = get.to_vec();
        args.push(mime);
        let bytes = read_tool(&args, crate::PHOTO_BYTES)?;
        return if mime.to_ascii_lowercase().starts_with("image/") {
            Ok(Content::Photo(bytes))
        } else {
            Ok(Content::Text(String::from_utf8(bytes)?))
        };
    }
    Err(t().no_paste_tool.into())
}

fn read_tool(tool: &[&str], limit: u64) -> io::Result<Vec<u8>> {
    let mut child = Command::new(tool[0])
        .args(&tool[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let stdout = child.stdout.take().unwrap();
    let bytes = transfer(child, tool[0], WAIT, move || {
        let mut bytes = Vec::new();
        stdout.take(limit + 1).read_to_end(&mut bytes)?;
        Ok(bytes)
    })?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::other(t().photo_size));
    }
    Ok(bytes)
}

fn run(tool: &[&str], text: &str, wait: Duration) -> io::Result<()> {
    let mut child = Command::new(tool[0])
        .args(&tool[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let mut stdin = child.stdin.take().unwrap();
    let text = text.to_owned();
    transfer(child, tool[0], wait, move || {
        stdin.write_all(text.as_bytes())
    })
}

// Keep both pipe I/O and process exit under the same deadline.
fn transfer<T: Send + 'static>(
    mut child: std::process::Child,
    tool: &str,
    wait: Duration,
    io: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || tx.send(io()));
    let deadline = Instant::now() + wait;
    let failed = || io::Error::other(format!("{} {}", tool, t().tool_failed));
    loop {
        if let Some(status) = child.try_wait()? {
            let result = rx.recv_timeout(deadline.saturating_duration_since(Instant::now()));
            return match result {
                Ok(Ok(value)) if status.success() => Ok(value),
                _ => Err(failed()),
            };
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::other(format!("{} {}", tool, t().tool_silent)));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_formats_and_bounds() {
        assert_eq!(target("UTF8_STRING\nimage/png\n"), Some("image/png"));
        assert_eq!(
            target("text/plain;charset=UTF-8"),
            Some("text/plain;charset=UTF-8")
        );
        assert_eq!(target("image/webp"), None);
        assert_eq!(read_tool(&["printf", "abc"], 3).unwrap(), b"abc");
        assert!(read_tool(&["printf", "abcd"], 3).is_err());
    }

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
