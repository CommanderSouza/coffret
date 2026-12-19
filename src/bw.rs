//! The only module that talks to the `bw` command line tool.
//!
//! Every call runs in a child process with a timeout. Error text comes from stderr.
//! The master password and the session key are only ever put in the child's environment.

use base64::Engine;
use serde_json::Value;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use zeroize::Zeroize;

#[derive(Clone)]
pub struct Bw {
    pub path: String,
    pub timeout: Duration,
    /// Extra environment for every call (used by the tests to point the fake bw at a scratch vault).
    pub env: Vec<(String, String)>,
}

pub fn b64(json: &Value) -> String {
    let mut text = json.to_string();
    let out = base64::engine::general_purpose::STANDARD.encode(&text);
    text.zeroize();
    out
}

/// Options for `bw generate`.
#[derive(Clone, Debug, PartialEq)]
pub struct GenOpts {
    pub passphrase: bool,
    pub length: u32,
    pub upper: bool,
    pub lower: bool,
    pub number: bool,
    pub special: bool,
    pub words: u32,
    pub separator: String,
}

impl Default for GenOpts {
    fn default() -> Self {
        GenOpts {
            passphrase: false,
            length: 20,
            upper: true,
            lower: true,
            number: true,
            special: true,
            words: 4,
            separator: "-".into(),
        }
    }
}

impl GenOpts {
    pub fn args(&self) -> Vec<String> {
        let mut a = vec!["generate".to_string()];
        if self.passphrase {
            a.push("--passphrase".into());
            a.push("--words".into());
            a.push(self.words.max(3).to_string());
            a.push("--separator".into());
            a.push(self.separator.clone());
        } else {
            let (mut u, l, n, s) = (self.upper, self.lower, self.number, self.special);
            if !(u || l || n || s) {
                u = true;
            }
            for (on, f) in [(u, "-u"), (l, "-l"), (n, "-n"), (s, "-s")] {
                if on {
                    a.push(f.into());
                }
            }
            a.push("--length".into());
            a.push(self.length.clamp(5, 128).to_string());
        }
        a
    }
}

impl Bw {
    pub fn from_env() -> Bw {
        Bw {
            path: std::env::var("COFFRET_BW").unwrap_or_else(|_| "bw".into()),
            timeout: Duration::from_secs(60),
            env: vec![],
        }
    }

    /// Run `bw` with arguments. `session` and `env` go to the child's environment only.
    pub fn run(
        &self,
        args: &[&str],
        session: Option<&str>,
        env: &[(&str, &str)],
    ) -> Result<String, String> {
        self.exec(args, session, env, None)
    }

    /// Like `run`, but feeds `input` on stdin. Item and folder JSON go this way: on the command
    /// line it would be readable by any process through `/proc/<pid>/cmdline`.
    fn run_with_input(&self, args: &[&str], session: &str, input: String) -> Result<String, String> {
        self.exec(args, Some(session), &[], Some(input))
    }

    fn exec(
        &self,
        args: &[&str],
        session: Option<&str>,
        env: &[(&str, &str)],
        input: Option<String>,
    ) -> Result<String, String> {
        let mut cmd = Command::new(&self.path);
        cmd.args(args)
            .arg("--nointeraction")
            .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("NO_COLOR", "1");
        if let Some(s) = session {
            cmd.env("BW_SESSION", s);
        }
        for (k, v) in self.env.iter().map(|(k, v)| (k.as_str(), v.as_str())).chain(env.iter().copied()) {
            cmd.env(k, v);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("cannot run `{}`: {e}", self.path))?;
        if let Some(mut data) = input {
            let mut si = child.stdin.take().expect("piped");
            std::thread::spawn(move || {
                let _ = si.write_all(data.as_bytes());
                data.zeroize();
            });
        }
        let mut so = child.stdout.take().expect("piped");
        let mut se = child.stderr.take().expect("piped");
        let t_out = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = so.read_to_string(&mut s);
            s
        });
        let t_err = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = se.read_to_string(&mut s);
            s
        });
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) => {
                    if start.elapsed() > self.timeout {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(format!("bw timed out after {} s", self.timeout.as_secs()));
                    }
                    std::thread::sleep(Duration::from_millis(15));
                }
                Err(e) => return Err(e.to_string()),
            }
        };
        let out = t_out.join().unwrap_or_default();
        let err = t_err.join().unwrap_or_default();
        if status.success() {
            Ok(out)
        } else {
            let msg = err.trim();
            let msg = if msg.is_empty() { out.trim() } else { msg };
            Err(if msg.is_empty() {
                format!("bw failed ({status})")
            } else {
                msg.lines().last().unwrap_or(msg).to_string()
            })
        }
    }

    pub fn status(&self) -> Result<Value, String> {
        let out = self.run(&["status"], None, &[])?;
        serde_json::from_str(out.trim()).map_err(|e| format!("bad status output: {e}"))
    }

    pub fn unlock(&self, password: &str) -> Result<String, String> {
        let out = self.run(
            &["unlock", "--raw", "--passwordenv", "COFFRET_PW"],
            None,
            &[("COFFRET_PW", password)],
        )?;
        let key = out.trim().to_string();
        if key.is_empty() {
            Err("bw returned no session key".into())
        } else {
            Ok(key)
        }
    }

    /// Items, folders and trash, as one JSON object `{items, folders, trash}`.
    pub fn load_all(&self, session: &str) -> Result<Value, String> {
        let get = |args: &[&str]| -> Result<Value, String> {
            let mut o = self.run(args, Some(session), &[])?;
            let v = serde_json::from_str(o.trim()).map_err(|e| format!("bad bw output: {e}"));
            o.zeroize();
            v
        };
        let items = get(&["list", "items"])?;
        let folders = get(&["list", "folders"])?;
        let trash = get(&["list", "items", "--trash"])?;
        Ok(serde_json::json!({"items": items, "folders": folders, "trash": trash}))
    }

    pub fn sync(&self, session: &str) -> Result<(), String> {
        self.run(&["sync"], Some(session), &[]).map(|_| ())
    }

    pub fn create_item(&self, session: &str, item: &Value) -> Result<(), String> {
        self.run_with_input(&["create", "item"], session, b64(item))
            .map(|_| ())
    }

    pub fn edit_item(&self, session: &str, id: &str, item: &Value) -> Result<(), String> {
        self.run_with_input(&["edit", "item", id], session, b64(item))
            .map(|_| ())
    }

    pub fn delete_item(&self, session: &str, id: &str, permanent: bool) -> Result<(), String> {
        let mut a = vec!["delete", "item", id];
        if permanent {
            a.push("--permanent");
        }
        self.run(&a, Some(session), &[]).map(|_| ())
    }

    pub fn restore_item(&self, session: &str, id: &str) -> Result<(), String> {
        self.run(&["restore", "item", id], Some(session), &[])
            .map(|_| ())
    }

    pub fn create_folder(&self, session: &str, name: &str) -> Result<(), String> {
        let j = serde_json::json!({ "name": name });
        self.run_with_input(&["create", "folder"], session, b64(&j))
            .map(|_| ())
    }

    pub fn rename_folder(&self, session: &str, id: &str, name: &str) -> Result<(), String> {
        let j = serde_json::json!({ "name": name });
        self.run_with_input(&["edit", "folder", id], session, b64(&j))
            .map(|_| ())
    }

    pub fn delete_folder(&self, session: &str, id: &str) -> Result<(), String> {
        self.run(&["delete", "folder", id], Some(session), &[])
            .map(|_| ())
    }

    pub fn generate(&self, session: Option<&str>, opts: &GenOpts) -> Result<String, String> {
        let args = opts.args();
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = self.run(&refs, session, &[])?;
        Ok(out.trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_roundtrip() {
        let j = serde_json::json!({"name": "Démo", "n": 1});
        let enc = b64(&j);
        let dec = base64::engine::general_purpose::STANDARD.decode(enc).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&dec).unwrap(), j);
        assert_eq!(b64(&serde_json::json!({"a": "b"})), "eyJhIjoiYiJ9");
    }

    #[test]
    fn generator_args() {
        let a = GenOpts::default().args();
        assert_eq!(a, ["generate", "-u", "-l", "-n", "-s", "--length", "20"]);
        let p = GenOpts { passphrase: true, words: 5, ..GenOpts::default() }.args();
        assert_eq!(p, ["generate", "--passphrase", "--words", "5", "--separator", "-"]);
        let none = GenOpts { upper: false, lower: false, number: false, special: false, ..GenOpts::default() };
        assert!(none.args().contains(&"-u".to_string()));
    }

    #[test]
    fn missing_binary_is_an_error() {
        let bw = Bw { path: "/nonexistent/bw".into(), timeout: Duration::from_secs(1), env: vec![] };
        assert!(bw.status().is_err());
    }
}
