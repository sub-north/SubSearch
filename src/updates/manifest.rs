//! The Ed25519 signature covers the decoded payload bytes exactly as published.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt::Write;

pub const MAX_EXE: usize = 32 * 1024 * 1024;
pub const MAX_DLL: usize = 4 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub product: String,
    pub version: String,
    pub build: u32,
    pub exe_bytes: u64,
    pub exe_sha256: String,
    pub dll_bytes: u64,
    pub dll_sha256: String,
}

fn object<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, ()> {
    // Serde can otherwise accept a positional array for a named struct.
    if !bytes.trim_ascii_start().starts_with(b"{") {
        return Err(());
    }
    serde_json::from_slice(bytes).map_err(|_| ())
}

pub fn verify(raw: &[u8], public_key: &[u8; 32]) -> Result<Manifest, ()> {
    if raw.len() > 8192 {
        return Err(());
    }
    let envelope: Envelope = object(raw)?;
    let payload = STANDARD.decode(envelope.payload).map_err(|_| ())?;
    let signature = STANDARD.decode(envelope.signature).map_err(|_| ())?;
    let signature = Signature::from_slice(&signature).map_err(|_| ())?;
    let key = VerifyingKey::from_bytes(public_key).map_err(|_| ())?;
    key.verify_strict(&payload, &signature).map_err(|_| ())?;
    let manifest: Manifest = object(&payload)?;
    manifest.valid().then_some(manifest).ok_or(())
}

fn sha256(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(&mut hex, "{byte:02x}").unwrap();
    }
    hex
}

impl Manifest {
    fn valid(&self) -> bool {
        let valid_hash = |hash: &str| {
            hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        };
        self.product == "sub-search-windows-x64"
            && self.build != 0
            && self.version.len() <= 64
            && self
                .version
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_digit)
            && self
                .version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
            && (1..=MAX_EXE as u64).contains(&self.exe_bytes)
            && (1..=MAX_DLL as u64).contains(&self.dll_bytes)
            && valid_hash(&self.exe_sha256)
            && valid_hash(&self.dll_sha256)
    }

    pub fn verify_files(&self, exe: &[u8], dll: &[u8]) -> bool {
        self.valid()
            && exe.len() as u64 == self.exe_bytes
            && dll.len() as u64 == self.dll_bytes
            && sha256(exe) == self.exe_sha256
            && sha256(dll) == self.dll_sha256
    }
}

#[cfg(test)]
fn sign_test_payload(payload: &[u8]) -> (Vec<u8>, [u8; 32]) {
    use ed25519_dalek::{Signer, SigningKey};
    // Publicly known synthetic seed for unit tests only.
    let key = SigningKey::from_bytes(&[0x42; 32]);
    let envelope = serde_json::json!({
        "payload": STANDARD.encode(payload),
        "signature": STANDARD.encode(key.sign(payload).to_bytes()),
    });
    (
        serde_json::to_vec(&envelope).unwrap(),
        key.verifying_key().to_bytes(),
    )
}

#[cfg(test)]
pub fn fixture(build: u32, exe: &[u8], dll: &[u8]) -> (Vec<u8>, [u8; 32]) {
    let payload = serde_json::json!({
        "product": "sub-search-windows-x64",
        "version": "0.9.0-preview.1",
        "build": build,
        "exe_bytes": exe.len(), "exe_sha256": sha256(exe),
        "dll_bytes": dll.len(), "dll_sha256": sha256(dll),
    });
    sign_test_payload(&serde_json::to_vec(&payload).unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn authenticates_both_lengths_and_both_hashes() {
        let (raw, key) = fixture(9001, b"abc", b"dll");
        let manifest = verify(&raw, &key).unwrap();
        assert_eq!(manifest.build, 9001);
        assert_eq!(
            manifest.exe_sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(manifest.verify_files(b"abc", b"dll"));
        assert!(!manifest.verify_files(b"def", b"dll"));
        assert!(!manifest.verify_files(b"abc", b"bad"));
        let mut wrong = manifest.clone();
        wrong.exe_bytes += 1;
        assert!(!wrong.verify_files(b"abc", b"dll"));
        let mut wrong = manifest;
        wrong.dll_bytes += 1;
        assert!(!wrong.verify_files(b"abc", b"dll"));
    }

    #[test]
    fn rejects_another_key_and_changes_to_the_exact_signed_bytes() {
        let (raw, key) = fixture(9001, b"abc", b"dll");
        assert!(verify(&raw, &[1; 32]).is_err());
        let mut envelope: Value = serde_json::from_slice(&raw).unwrap();
        let mut payload = STANDARD
            .decode(envelope["payload"].as_str().unwrap())
            .unwrap();
        payload.push(b' ');
        envelope["payload"] = json!(STANDARD.encode(payload));
        assert!(verify(&serde_json::to_vec(&envelope).unwrap(), &key).is_err());
    }

    #[test]
    fn rejects_ambiguous_or_oversized_envelopes() {
        let (mut raw, key) = fixture(9001, b"abc", b"dll");
        let envelope: Value = serde_json::from_slice(&raw).unwrap();
        let payload = &envelope["payload"];
        let signature = &envelope["signature"];
        for bad in [
            format!(r#"{{"payload":{payload},"signature":{signature},"extra":0}}"#),
            format!(r#"{{"payload":{payload},"payload":{payload},"signature":{signature}}}"#),
            format!("[{payload},{signature}]"),
            format!(r#"{{"payload":{payload},"signature":"!"}}"#),
        ] {
            assert!(verify(bad.as_bytes(), &key).is_err());
        }
        raw.resize(8192, b' ');
        assert!(verify(&raw, &key).is_ok());
        raw.push(b' ');
        assert!(verify(&raw, &key).is_err());
    }

    #[test]
    fn rejects_invalid_metadata_even_when_signed() {
        let (raw, key) = fixture(9001, b"abc", b"dll");
        let manifest = verify(&raw, &key).unwrap();
        for (field, value) in [
            ("product", json!("sub-search-windows-arm64")),
            ("version", json!("0.9\nupdate")),
            ("version", json!("1".repeat(65))),
            ("build", json!(0)),
            ("build", json!(4294967296_u64)),
            ("exe_bytes", json!(0)),
            ("exe_bytes", json!(MAX_EXE + 1)),
            ("dll_bytes", json!(0)),
            ("dll_bytes", json!(MAX_DLL + 1)),
            ("exe_sha256", json!("f".repeat(63))),
            ("dll_sha256", json!("G".repeat(64))),
            ("unexpected", json!(1)),
        ] {
            let mut bad = serde_json::to_value(&manifest).unwrap();
            bad[field] = value;
            let (raw, key) = sign_test_payload(&serde_json::to_vec(&bad).unwrap());
            assert!(verify(&raw, &key).is_err(), "{field}");
        }
    }
}
