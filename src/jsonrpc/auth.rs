//! Handshake RSA firmware ≥ 7.18 : `get_verify_str` → signer → `verify_client`.
//!
//! La clé PEM n’est **pas** fournie avec dubSeeStar : l’utilisateur la place
//! lui-même (interop avec le matériel qu’il possède). Voir README.

use std::fs;
use std::path::{Path, PathBuf};

use base64::{engine::general_purpose::STANDARD as B64, Engine};
use rsa::pkcs1::DecodeRsaPrivateKey;
use rsa::pkcs1v15::SigningKey;
use rsa::pkcs8::DecodePrivateKey;
use rsa::signature::{SignatureEncoding, Signer};
use rsa::RsaPrivateKey;
use sha1::Sha1;
use tracing::info;

use super::client::JsonRpcError;

/// Charge et signe avec une clé RSA privée PEM (PKCS#1 ou PKCS#8).
/// Conserve aussi la clé pour déballer l’enveloppe `rpc1` (OAEP).
pub struct InteropKey {
    private_key: RsaPrivateKey,
    signing: SigningKey<Sha1>,
}

impl InteropKey {
    pub fn from_pem(pem: &str) -> Result<Self, JsonRpcError> {
        if pem.contains("BEGIN ENCRYPTED PRIVATE KEY") {
            return Err(JsonRpcError::Other(
                "Clé PEM chiffrée non supportée — retirez le mot de passe (openssl pkcs8)."
                    .into(),
            ));
        }
        let private_key = if pem.contains("BEGIN PRIVATE KEY") {
            RsaPrivateKey::from_pkcs8_pem(pem).map_err(|e| {
                JsonRpcError::Other(format!("PEM PKCS#8 illisible : {e}"))
            })?
        } else if pem.contains("BEGIN RSA PRIVATE KEY") {
            RsaPrivateKey::from_pkcs1_pem(pem).map_err(|e| {
                JsonRpcError::Other(format!("PEM PKCS#1 illisible : {e}"))
            })?
        } else {
            return Err(JsonRpcError::Other(
                "PEM non reconnu (attendu BEGIN PRIVATE KEY ou BEGIN RSA PRIVATE KEY).".into(),
            ));
        };
        Ok(Self {
            signing: SigningKey::<Sha1>::new(private_key.clone()),
            private_key,
        })
    }

    pub fn from_file(path: &Path) -> Result<Self, JsonRpcError> {
        let pem = fs::read_to_string(path).map_err(|e| {
            JsonRpcError::Other(format!("Lecture clé interop {} : {e}", path.display()))
        })?;
        info!("Clé interop chargée : {}", path.display());
        Self::from_pem(&pem)
    }

    pub fn sign_challenge(&self, challenge: &str) -> String {
        let sig = self.signing.sign(challenge.as_bytes());
        B64.encode(sig.to_bytes())
    }

    pub fn private_key(&self) -> &RsaPrivateKey {
        &self.private_key
    }
}

/// Chemins candidats pour `seestar.pem` (sans extraction APK automatique).
pub fn discover_interop_pem(configured: Option<&str>) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(p) = configured.map(str::trim).filter(|s| !s.is_empty()) {
        candidates.push(PathBuf::from(p));
    }
    if let Ok(p) = std::env::var("SEESTAR_KEY_PATH") {
        let p = p.trim();
        if !p.is_empty() {
            candidates.push(PathBuf::from(p));
        }
    }
    candidates.push(PathBuf::from("seestar.pem"));
    if let Some(home) = directories::UserDirs::new().map(|u| u.home_dir().to_path_buf()) {
        candidates.push(home.join(".seestarpy").join("seestar.pem"));
    }
    if let Some(dirs) = directories::ProjectDirs::from("ca", "offroy", "dubSeeStar") {
        candidates.push(dirs.config_dir().join("seestar.pem"));
    }
    candidates.into_iter().find(|p| p.is_file())
}
