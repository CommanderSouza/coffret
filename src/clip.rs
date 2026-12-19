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
    let _ = clear_command(value, CLEAR_AFTER_SECS).spawn();
}

/// The shell that clears the clipboard after `secs` if it still holds `value`. Both sides go
/// through `$(…)`, which drops trailing newlines, so values that end in one (SSH private keys,
/// notes) are recognised too.
fn clear_command(value: &str, secs: u64) -> Command {
    let script = format!(
        "sleep {secs}; cur=$(wl-paste --no-newline 2>/dev/null) || exit 0; \
         want=$(printf '%s' \"$COFFRET_CLIP\"); [ \"$cur\" = \"$want\" ] && wl-copy --clear"
    );
    let mut cmd = Command::new("sh");
    cmd.args(["-c", &script])
        .env("COFFRET_CLIP", value)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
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

    /// Runs the clear script against stand-in wl-paste and wl-copy that use files in a scratch
    /// folder, never the real clipboard.
    #[test]
    fn clear_script_handles_trailing_newlines() {
        let dir = std::env::temp_dir().join(format!("coffret-clip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("clip");
        let cleared = dir.join("cleared");
        std::fs::write(dir.join("wl-paste"), format!("#!/bin/sh\ncat '{}'\n", clip.display())).unwrap();
        std::fs::write(dir.join("wl-copy"), format!("#!/bin/sh\ntouch '{}'\n", cleared.display())).unwrap();
        for f in ["wl-paste", "wl-copy"] {
            std::process::Command::new("chmod").arg("+x").arg(dir.join(f)).status().unwrap();
        }
        let path = format!("{}:{}", dir.display(), std::env::var("PATH").unwrap_or_default());
        let key = "-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----\n";
        for (held, copied, want) in [(key, key, true), ("other\n", key, false), ("pw", "pw", true)] {
            let _ = std::fs::remove_file(&cleared);
            std::fs::write(&clip, held).unwrap();
            clear_command(copied, 0).env("PATH", &path).status().unwrap();
            assert_eq!(cleared.exists(), want, "{held:?} vs {copied:?}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
