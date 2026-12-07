//! New SSH keys for SSH key items. Ed25519, made in memory, in the formats Bitwarden stores:
//! an OpenSSH private key, an `ssh-ed25519 …` public key and a `SHA256:…` fingerprint.

use serde_json::{Value, json};
use ssh_key::{Algorithm, HashAlg, LineEnding, PrivateKey, rand_core::OsRng};

/// The `sshKey` object of a new item.
pub fn generate() -> Result<Value, String> {
    let key = PrivateKey::random(&mut OsRng, Algorithm::Ed25519).map_err(|e| e.to_string())?;
    let private = key.to_openssh(LineEnding::LF).map_err(|e| e.to_string())?;
    let public = key.public_key().to_openssh().map_err(|e| e.to_string())?;
    let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
    Ok(json!({"privateKey": private.as_str(), "publicKey": public, "keyFingerprint": fingerprint}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ssh_key::PublicKey;

    #[test]
    fn keys_are_valid_and_match() {
        let k = generate().unwrap();
        let private = PrivateKey::from_openssh(k["privateKey"].as_str().unwrap()).unwrap();
        let public = PublicKey::from_openssh(k["publicKey"].as_str().unwrap()).unwrap();
        assert_eq!(private.public_key().key_data(), public.key_data());
        assert!(k["publicKey"].as_str().unwrap().starts_with("ssh-ed25519 "));
        assert_eq!(k["keyFingerprint"].as_str().unwrap(), public.fingerprint(HashAlg::Sha256).to_string());
        assert!(k["keyFingerprint"].as_str().unwrap().starts_with("SHA256:"));
        assert_ne!(generate().unwrap()["publicKey"], k["publicKey"]);
    }
}
