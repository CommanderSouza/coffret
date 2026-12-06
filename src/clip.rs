//! Clipboard through wl-clipboard, with a delayed clear that only fires if the clipboard
//! still holds the copied value.

use std::io::Write;
use std::process::{Command, Stdio};

pub const CLEAR_AFTER_SECS: u64 = 30;

/// The clipboard-clear rule: clear only when what is there now is what we copied.
pub fn should_clear(current: Option<&str>, copied: &str) -> bool {
    match current {
        Some(c) => c.trim_end_matches('\n') == copied.trim_end_matches('\n'),
        None => false,
    }
}

pub fn copy(value: &str) -> Result<(), String> {
    let mut child = Command::new("wl-copy")
        .args(["--sensitive", "--type", "text/plain"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot run wl-copy: {e}"))?;
    {
        let mut stdin = child.stdin.take().ok_or("no stdin")?;
        stdin.write_all(value.as_bytes()).map_err(|e| e.to_string())?;
    }
    // wl-copy forks into the background once it owns the selection, so this returns quickly.
    let st = child.wait().map_err(|e| e.to_string())?;
    if st.success() { Ok(()) } else { Err("wl-copy failed (no Wayland session?)".into()) }
}

/// Schedule the clear in a detached shell so it still happens if Coffret quits. The value
/// travels in the child's environment, never on a command line.
pub fn schedule_clear(value: &str) {
    let script = format!(
        "sleep {CLEAR_AFTER_SECS}; cur=$(wl-paste --no-newline 2>/dev/null) || exit 0; \
         [ \"$cur\" = \"$COFFRET_CLIP\" ] && wl-copy --clear"
    );
    let _ = Command::new("sh")
        .args(["-c", &script])
        .env("COFFRET_CLIP", value)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clears_only_when_unchanged() {
        assert!(should_clear(Some("hunter2"), "hunter2"));
        assert!(should_clear(Some("hunter2\n"), "hunter2"));
        assert!(!should_clear(Some("something else"), "hunter2"));
        assert!(!should_clear(None, "hunter2"));
    }
}
