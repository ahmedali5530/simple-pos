//! Phase 11: Ed25519 signed `.chaska` package archives.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use platform_kernel::error::AppError;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrustKey {
    pub kid: String,
    pub public_key_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignatureFile {
    pub kid: String,
    pub alg: String,
    pub signature_hex: String,
    pub content_sha256: String,
}

pub fn trust_keys_path() -> PathBuf {
    if let Ok(dir) = std::env::var("CHASKA_TRUST_KEYS") {
        return PathBuf::from(dir);
    }
    PathBuf::from("packages/trust/publisher_keys.json")
}

pub fn load_trust_keys() -> Result<Vec<TrustKey>, AppError> {
    let path = trust_keys_path();
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let text = fs::read_to_string(&path).map_err(|e| AppError::BadRequest(e.to_string()))?;
    let value: Value =
        serde_json::from_str(&text).map_err(|e| AppError::BadRequest(e.to_string()))?;
    let keys = value
        .get("keys")
        .cloned()
        .unwrap_or(Value::Array(vec![]));
    serde_json::from_value(keys).map_err(|e| AppError::BadRequest(e.to_string()))
}

fn hash_bytes(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

/// Build unsigned payload bytes: sorted zip of files under `dir` excluding SIGNATURE.
pub fn pack_dir_unsigned(dir: &Path) -> Result<(Vec<u8>, String), AppError> {
    let mut buffer = Vec::new();
    {
        let cursor = std::io::Cursor::new(&mut buffer);
        let mut zip = ZipWriter::new(cursor);
        let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        let mut files = Vec::new();
        collect_files(dir, dir, &mut files)?;
        files.sort();
        for rel in files {
            if rel == "SIGNATURE" {
                continue;
            }
            let full = dir.join(&rel);
            let data = fs::read(&full).map_err(|e| AppError::BadRequest(e.to_string()))?;
            zip.start_file(rel.replace('\\', "/"), options)
                .map_err(|e| AppError::BadRequest(e.to_string()))?;
            zip.write_all(&data)
                .map_err(|e| AppError::BadRequest(e.to_string()))?;
        }
        zip.finish()
            .map_err(|e| AppError::BadRequest(e.to_string()))?;
    }
    let digest = hash_bytes(&buffer);
    Ok((buffer, digest))
}

fn collect_files(root: &Path, current: &Path, out: &mut Vec<String>) -> Result<(), AppError> {
    for entry in fs::read_dir(current).map_err(|e| AppError::BadRequest(e.to_string()))? {
        let entry = entry.map_err(|e| AppError::BadRequest(e.to_string()))?;
        let path = entry.path();
        let rel = path
            .strip_prefix(root)
            .map_err(|e| AppError::BadRequest(e.to_string()))?
            .to_string_lossy()
            .into_owned();
        if path.is_dir() {
            collect_files(root, &path, out)?;
        } else {
            out.push(rel);
        }
    }
    Ok(())
}

pub fn sign_bytes(
    payload: &[u8],
    content_sha256: &str,
    kid: &str,
    signing_key: &SigningKey,
) -> SignatureFile {
    let sig = signing_key.sign(payload);
    SignatureFile {
        kid: kid.to_string(),
        alg: "ed25519".into(),
        signature_hex: hex::encode(sig.to_bytes()),
        content_sha256: content_sha256.to_string(),
    }
}

pub fn write_signed_archive(
    source_dir: &Path,
    out_path: &Path,
    kid: &str,
    signing_key: &SigningKey,
) -> Result<SignatureFile, AppError> {
    let (payload, digest) = pack_dir_unsigned(source_dir)?;
    let signature = sign_bytes(&payload, &digest, kid, signing_key);
    let mut out = Vec::new();
    {
        let mut zip = ZipWriter::new(std::io::Cursor::new(&mut out));
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        let mut archive = ZipArchive::new(std::io::Cursor::new(&payload))
            .map_err(|e| AppError::BadRequest(e.to_string()))?;
        let mut names: Vec<String> = (0..archive.len())
            .filter_map(|i| archive.by_index(i).ok().map(|f| f.name().to_string()))
            .collect();
        names.sort();
        for name in names {
            let mut file = archive
                .by_name(&name)
                .map_err(|e| AppError::BadRequest(e.to_string()))?;
            let mut data = Vec::new();
            file.read_to_end(&mut data)
                .map_err(|e| AppError::BadRequest(e.to_string()))?;
            zip.start_file(&name, options)
                .map_err(|e| AppError::BadRequest(e.to_string()))?;
            zip.write_all(&data)
                .map_err(|e| AppError::BadRequest(e.to_string()))?;
        }
        let sig_json = serde_json::to_vec_pretty(&signature)
            .map_err(|e| AppError::BadRequest(e.to_string()))?;
        zip.start_file("SIGNATURE", options)
            .map_err(|e| AppError::BadRequest(e.to_string()))?;
        zip.write_all(&sig_json)
            .map_err(|e| AppError::BadRequest(e.to_string()))?;
        zip.finish()
            .map_err(|e| AppError::BadRequest(e.to_string()))?;
    }
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(|e| AppError::BadRequest(e.to_string()))?;
    }
    fs::write(out_path, out).map_err(|e| AppError::BadRequest(e.to_string()))?;
    Ok(signature)
}

pub fn verify_archive(path: &Path) -> Result<(Value, SignatureFile), AppError> {
    let bytes = fs::read(path).map_err(|e| AppError::BadRequest(e.to_string()))?;
    let tmp = std::env::temp_dir().join(format!(
        "chaska-verify-{}",
        hex::encode(&Sha256::digest(path.to_string_lossy().as_bytes())[..8])
    ));
    if tmp.exists() {
        let _ = fs::remove_dir_all(&tmp);
    }
    fs::create_dir_all(&tmp).map_err(|e| AppError::BadRequest(e.to_string()))?;
    let mut signature: Option<SignatureFile> = None;
    {
        let mut archive = ZipArchive::new(std::io::Cursor::new(&bytes))
            .map_err(|e| AppError::BadRequest(e.to_string()))?;
        for i in 0..archive.len() {
            let mut file = archive
                .by_index(i)
                .map_err(|e| AppError::BadRequest(e.to_string()))?;
            let name = file.name().to_string();
            let mut data = Vec::new();
            file.read_to_end(&mut data)
                .map_err(|e| AppError::BadRequest(e.to_string()))?;
            if name == "SIGNATURE" {
                signature = Some(
                    serde_json::from_slice(&data).map_err(|e| AppError::BadRequest(e.to_string()))?,
                );
                continue;
            }
            let out = tmp.join(&name);
            if let Some(parent) = out.parent() {
                fs::create_dir_all(parent).map_err(|e| AppError::BadRequest(e.to_string()))?;
            }
            fs::write(out, data).map_err(|e| AppError::BadRequest(e.to_string()))?;
        }
    }
    let signature =
        signature.ok_or_else(|| AppError::BadRequest("archive missing SIGNATURE".into()))?;
    if signature.alg != "ed25519" {
        return Err(AppError::BadRequest(
            "unsupported signature algorithm".into(),
        ));
    }
    let (unsigned, digest) = pack_dir_unsigned(&tmp)?;
    let _ = fs::remove_dir_all(&tmp);
    if digest != signature.content_sha256 {
        return Err(AppError::BadRequest(
            "archive content hash does not match SIGNATURE".into(),
        ));
    }
    let keys = load_trust_keys()?;
    let key = keys
        .iter()
        .find(|k| k.kid == signature.kid)
        .ok_or_else(|| AppError::BadRequest(format!("unknown signing key {}", signature.kid)))?;
    let pk_bytes = hex::decode(&key.public_key_hex)
        .map_err(|e| AppError::BadRequest(format!("bad public key hex: {e}")))?;
    let pk_arr: [u8; 32] = pk_bytes
        .as_slice()
        .try_into()
        .map_err(|_| AppError::BadRequest("public key must be 32 bytes".into()))?;
    let verifying = VerifyingKey::from_bytes(&pk_arr)
        .map_err(|e| AppError::BadRequest(format!("invalid public key: {e}")))?;
    let sig_bytes = hex::decode(&signature.signature_hex)
        .map_err(|e| AppError::BadRequest(format!("bad signature hex: {e}")))?;
    let sig_arr: [u8; 64] = sig_bytes
        .as_slice()
        .try_into()
        .map_err(|_| AppError::BadRequest("signature must be 64 bytes".into()))?;
    let sig = Signature::from_bytes(&sig_arr);
    verifying
        .verify(&unsigned, &sig)
        .map_err(|_| AppError::BadRequest("signature verification failed".into()))?;

    let mut archive = ZipArchive::new(std::io::Cursor::new(&bytes))
        .map_err(|e| AppError::BadRequest(e.to_string()))?;
    let mut manifest_file = archive
        .by_name("manifest.json")
        .map_err(|_| AppError::BadRequest("archive missing manifest.json".into()))?;
    let mut manifest_bytes = Vec::new();
    manifest_file
        .read_to_end(&mut manifest_bytes)
        .map_err(|e| AppError::BadRequest(e.to_string()))?;
    let manifest: Value =
        serde_json::from_slice(&manifest_bytes).map_err(|e| AppError::BadRequest(e.to_string()))?;
    Ok((manifest, signature))
}

pub fn inspect_archive(path: &Path) -> Result<Value, AppError> {
    let (manifest, signature) = verify_archive(path)?;
    Ok(json!({
        "id": manifest.get("id"),
        "name": manifest.get("name"),
        "version": manifest.get("version"),
        "tier": manifest.get("tier"),
        "kid": signature.kid,
        "path": path.display().to_string(),
    }))
}

pub fn generate_dev_keypair() -> (SigningKey, TrustKey) {
    let mut rng = rand::rngs::OsRng;
    let signing = SigningKey::generate(&mut rng);
    let verifying = signing.verifying_key();
    let trust = TrustKey {
        kid: "dev".into(),
        public_key_hex: hex::encode(verifying.as_bytes()),
    };
    (signing, trust)
}

pub fn signing_key_from_hex(secret_hex: &str) -> Result<SigningKey, AppError> {
    let bytes = hex::decode(secret_hex)
        .map_err(|e| AppError::BadRequest(format!("bad secret hex: {e}")))?;
    let arr: [u8; 32] = bytes
        .as_slice()
        .try_into()
        .map_err(|_| AppError::BadRequest("secret key must be 32 bytes".into()))?;
    Ok(SigningKey::from_bytes(&arr))
}

/// Verify an extracted package directory that still contains a `SIGNATURE` sidecar.
/// Packages without `SIGNATURE` (dev fixtures) are accepted.
pub fn verify_installed_dir(dir: &Path) -> Result<Option<SignatureFile>, AppError> {
    let sig_path = dir.join("SIGNATURE");
    if !sig_path.is_file() {
        return Ok(None);
    }
    let signature: SignatureFile = serde_json::from_slice(
        &fs::read(&sig_path).map_err(|e| AppError::BadRequest(e.to_string()))?,
    )
    .map_err(|e| AppError::BadRequest(e.to_string()))?;
    if signature.alg != "ed25519" {
        return Err(AppError::BadRequest(
            "unsupported signature algorithm".into(),
        ));
    }
    let (unsigned, digest) = pack_dir_unsigned(dir)?;
    if digest != signature.content_sha256 {
        return Err(AppError::BadRequest(
            "installed package content hash does not match SIGNATURE".into(),
        ));
    }
    let keys = load_trust_keys()?;
    let key = keys
        .iter()
        .find(|k| k.kid == signature.kid)
        .ok_or_else(|| AppError::BadRequest(format!("unknown signing key {}", signature.kid)))?;
    let pk_bytes = hex::decode(&key.public_key_hex)
        .map_err(|e| AppError::BadRequest(format!("bad public key hex: {e}")))?;
    let pk_arr: [u8; 32] = pk_bytes
        .as_slice()
        .try_into()
        .map_err(|_| AppError::BadRequest("public key must be 32 bytes".into()))?;
    let verifying = VerifyingKey::from_bytes(&pk_arr)
        .map_err(|e| AppError::BadRequest(format!("invalid public key: {e}")))?;
    let sig_bytes = hex::decode(&signature.signature_hex)
        .map_err(|e| AppError::BadRequest(format!("bad signature hex: {e}")))?;
    let sig_arr: [u8; 64] = sig_bytes
        .as_slice()
        .try_into()
        .map_err(|_| AppError::BadRequest("signature must be 64 bytes".into()))?;
    let sig = Signature::from_bytes(&sig_arr);
    verifying
        .verify(&unsigned, &sig)
        .map_err(|_| AppError::BadRequest("installed package signature verification failed".into()))?;
    Ok(Some(signature))
}

/// Extract archive into a directory after verification.
pub fn extract_verified(path: &Path, dest: &Path) -> Result<Value, AppError> {
    let (manifest, _) = verify_archive(path)?;
    if dest.exists() {
        fs::remove_dir_all(dest).map_err(|e| AppError::BadRequest(e.to_string()))?;
    }
    fs::create_dir_all(dest).map_err(|e| AppError::BadRequest(e.to_string()))?;
    let bytes = fs::read(path).map_err(|e| AppError::BadRequest(e.to_string()))?;
    let mut archive =
        ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| AppError::BadRequest(e.to_string()))?;
    for i in 0..archive.len() {
        let mut file = archive
            .by_index(i)
            .map_err(|e| AppError::BadRequest(e.to_string()))?;
        let name = file.name().to_string();
        let out = dest.join(&name);
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).map_err(|e| AppError::BadRequest(e.to_string()))?;
        }
        let mut data = Vec::new();
        file.read_to_end(&mut data)
            .map_err(|e| AppError::BadRequest(e.to_string()))?;
        fs::write(out, data).map_err(|e| AppError::BadRequest(e.to_string()))?;
    }
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn tmp(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("chaska-signing-{name}-{nanos}"))
    }

    #[test]
    fn sign_verify_roundtrip_stable_hash() {
        let dir = tmp("pkg");
        fs::create_dir_all(dir.join("ui")).unwrap();
        fs::write(
            dir.join("manifest.json"),
            br#"{"id":"demo","version":"1.0.0","tier":"sandbox"}"#,
        )
        .unwrap();
        fs::write(dir.join("ui/index.html"), b"<html></html>").unwrap();

        let (signing, trust) = generate_dev_keypair();
        let trust_dir = tmp("trust");
        fs::create_dir_all(&trust_dir).unwrap();
        let keys_path = trust_dir.join("publisher_keys.json");
        fs::write(
            &keys_path,
            serde_json::to_vec_pretty(&json!({ "keys": [trust] })).unwrap(),
        )
        .unwrap();
        std::env::set_var("CHASKA_TRUST_KEYS", &keys_path);

        let out1 = tmp("a.chaska");
        let out2 = tmp("b.chaska");
        let sig1 = write_signed_archive(&dir, &out1, "dev", &signing).unwrap();
        let sig2 = write_signed_archive(&dir, &out2, "dev", &signing).unwrap();
        assert_eq!(sig1.content_sha256, sig2.content_sha256);

        let (manifest, _) = verify_archive(&out1).unwrap();
        assert_eq!(manifest.get("id").and_then(|v| v.as_str()), Some("demo"));

        let dest = tmp("extracted");
        extract_verified(&out1, &dest).unwrap();
        assert!(dest.join("SIGNATURE").is_file());
        assert!(dest.join("ui/index.html").is_file());
        verify_installed_dir(&dest).unwrap();

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&out1);
        let _ = fs::remove_file(&out2);
        let _ = fs::remove_dir_all(&dest);
        let _ = fs::remove_dir_all(&trust_dir);
        std::env::remove_var("CHASKA_TRUST_KEYS");
    }
}
