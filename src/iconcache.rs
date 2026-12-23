// SPDX-License-Identifier: GPL-3.0-or-later
//! Website icons kept on disk between runs, so they need not be fetched at every start.
//!
//! Each icon is sealed with XChaCha20-Poly1305 under a key made from the master password with
//! Argon2id, and named by an HMAC of its site with that key: while the vault is locked, the
//! files tell nothing about which sites it holds. Renewed after [`MAX_AGE`]; files not used for
//! [`UNUSED`] are deleted at unlock. A site without an icon is kept as an empty one.

use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng, rand_core::RngCore};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use zeroize::Zeroizing;

const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);
const UNUSED: Duration = Duration::from_secs(90 * 24 * 3600);
const NONCE: usize = 24;

/// The key for one vault, made at unlock and dropped at lock.
pub struct Key {
    dir: PathBuf,
    secret: Zeroizing<[u8; 32]>,
}

/// `$XDG_CACHE_HOME/coffret/icons`, or `~/.cache/coffret/icons`.
pub fn default_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join("coffret").join("icons"))
}

impl Key {
    /// Makes the key from the master password and the folder's salt (made once, not secret).
    pub fn derive(dir: &Path, password: &str) -> Option<Key> {
        fs::create_dir_all(dir).ok()?;
        let salt_file = dir.join("salt");
        let salt = match fs::read(&salt_file) {
            Ok(s) if s.len() == 16 => s,
            _ => {
                let mut s = vec![0u8; 16];
                OsRng.fill_bytes(&mut s);
                write_private(&salt_file, &s).ok()?;
                s
            }
        };
        let params = argon2::Params::new(19 * 1024, 2, 1, Some(32)).ok()?;
        let argon = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
        let mut secret = Zeroizing::new([0u8; 32]);
        argon.hash_password_into(password.as_bytes(), &salt, secret.as_mut()).ok()?;
        Some(Key { dir: dir.to_path_buf(), secret })
    }

    fn path(&self, host: &str) -> PathBuf {
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(self.secret.as_ref()).expect("any key length");
        mac.update(b"icon:");
        mac.update(host.as_bytes());
        let name: String = mac.finalize().into_bytes().iter().map(|b| format!("{b:02x}")).collect();
        self.dir.join(name)
    }

    /// The kept icon of `host` (None inside for a site without one), and whether it is still fresh.
    pub fn read(&self, host: &str) -> Option<(Option<Vec<u8>>, bool)> {
        let path = self.path(host);
        let data = fs::read(&path).ok()?;
        let fresh = fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_some_and(|age| age < MAX_AGE);
        let opened = (data.len() > NONCE)
            .then(|| {
                let cipher = XChaCha20Poly1305::new(self.secret.as_ref().into());
                cipher.decrypt(XNonce::from_slice(&data[..NONCE]), &data[NONCE..]).ok()
            })
            .flatten();
        match opened {
            Some(plain) => Some(((!plain.is_empty()).then_some(plain), fresh)),
            None => {
                // Damaged, or sealed with an older master password
                let _ = fs::remove_file(&path);
                None
            }
        }
    }

    /// Keeps the icon of `host`; None for a site without one. Only a cache: errors are ignored.
    pub fn write(&self, host: &str, icon: Option<&[u8]>) {
        let cipher = XChaCha20Poly1305::new(self.secret.as_ref().into());
        let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
        let Ok(sealed) = cipher.encrypt(&nonce, icon.unwrap_or_default()) else { return };
        let path = self.path(host);
        let part = path.with_extension("part");
        let mut data = nonce.to_vec();
        data.extend_from_slice(&sealed);
        if write_private(&part, &data).is_err() || fs::rename(&part, &path).is_err() {
            let _ = fs::remove_file(&part);
        }
    }

    /// Deletes the icons not renewed for a long while.
    pub fn prune(&self) {
        let Ok(entries) = fs::read_dir(&self.dir) else { return };
        for e in entries.flatten() {
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| SystemTime::now().duration_since(t).ok())
                .is_some_and(|age| age > UNUSED);
            if old && e.file_name() != "salt" {
                let _ = fs::remove_file(e.path());
            }
        }
    }
}

fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    f.write_all(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("coffret-iconcache-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn keeps_and_hides() {
        let dir = scratch("keep");
        let key = Key::derive(&dir, "correct horse").unwrap();
        key.write("example.org", Some(b"PNGDATA"));
        key.write("no-icon.org", None);
        assert_eq!(key.read("example.org"), Some((Some(b"PNGDATA".to_vec()), true)));
        assert_eq!(key.read("no-icon.org"), Some((None, true)));
        assert_eq!(key.read("other.org"), None);
        // Neither the site nor the icon shows on disk
        for e in fs::read_dir(&dir).unwrap().flatten() {
            let data = fs::read(e.path()).unwrap();
            assert!(!e.file_name().to_string_lossy().contains("example"));
            assert!(!data.windows(7).any(|w| w == b"PNGDATA"));
        }
        // Another password opens nothing, and drops what it cannot open
        let other = Key::derive(&dir, "wrong").unwrap();
        assert_eq!(other.read("example.org"), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn same_password_same_key() {
        let dir = scratch("again");
        Key::derive(&dir, "pw").unwrap().write("a.io", Some(b"x"));
        assert_eq!(Key::derive(&dir, "pw").unwrap().read("a.io"), Some((Some(b"x".to_vec()), true)));
        let _ = fs::remove_dir_all(&dir);
    }
}
