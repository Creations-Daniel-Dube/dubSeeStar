//! Chiffrement whole-message `rpc1:` (firmware ≥ 10.03, port 4700).
//!
//! Spec publique (seestar_alp `rpc_crypto.py` / scopinator) : après
//! `verify_client`, l’enveloppe RSA-OAEP livre un secret 48 octets ; chaque
//! ligne JSON devient `rpc1:` + AES-128-GCM (HKDF-SHA256, compteur BE).

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes128Gcm, Nonce};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use hkdf::Hkdf;
use rsa::{Oaep, RsaPrivateKey};
use serde_json::Value;
use sha2::Sha256;
use thiserror::Error;

use super::client::JsonRpcError;

const PREFIX: &str = "rpc1:";
const ENVELOPE_LABEL: &str = "seestar-rpc-envelope-v1:";
const KDF_INFO: &[u8] = b"seestar-rpc-v1/json/";
const SECRET_LEN: usize = 48;
const HEADER_LEN: usize = 36; // session_id(16) + counter(8) + nonce(12)
const TAG_LEN: usize = 16;
/// Namespace « json » + method/field vides (layout firmware).
const AAD_CONTEXT: &[u8] = b"\x00\x04json\x00\x00\x00\x00\x00\x00";

#[derive(Debug, Error)]
pub enum Rpc1Error {
    #[error("enveloppe rpc1 : {0}")]
    Envelope(String),
    #[error("message rpc1 : {0}")]
    Message(String),
}

impl From<Rpc1Error> for JsonRpcError {
    fn from(e: Rpc1Error) -> Self {
        JsonRpcError::Other(e.to_string())
    }
}

/// `true` si `verify_client` exige le chiffrement whole-message.
pub fn wants_message_crypto(result: &Value) -> bool {
    result
        .get("key_envelope")
        .and_then(|e| e.get("msg_fmt"))
        .and_then(|m| m.as_str())
        == Some("rpc1")
}

struct Direction {
    cipher: Aes128Gcm,
    nonce_prefix: [u8; 4],
    aad_byte: u8,
}

/// Session crypto pour une connexion 4700.
pub struct RpcSession {
    session_id: [u8; 16],
    send: Direction,
    recv: Direction,
    send_counter: u64,
}

impl RpcSession {
    pub fn from_envelope(
        private_key: &RsaPrivateKey,
        challenge: &str,
        envelope: &Value,
    ) -> Result<Self, Rpc1Error> {
        let data_b64 = envelope
            .get("data")
            .and_then(|d| d.as_str())
            .ok_or_else(|| Rpc1Error::Envelope("champ data manquant".into()))?;
        let ciphertext = B64
            .decode(data_b64)
            .map_err(|e| Rpc1Error::Envelope(format!("base64: {e}")))?;
        let label = format!("{ENVELOPE_LABEL}{challenge}");
        let padding = Oaep::new_with_label::<Sha256, _>(label);
        let secret = private_key
            .decrypt(padding, &ciphertext)
            .map_err(|e| Rpc1Error::Envelope(format!("OAEP: {e}")))?;
        Self::from_secret(&secret)
    }

    fn from_secret(secret: &[u8]) -> Result<Self, Rpc1Error> {
        if secret.len() != SECRET_LEN {
            return Err(Rpc1Error::Envelope(format!(
                "secret {} octets, attendu {SECRET_LEN}",
                secret.len()
            )));
        }
        let mut session_id = [0u8; 16];
        session_id.copy_from_slice(&secret[..16]);
        Ok(Self {
            session_id,
            send: derive(secret, b"c2s", 0x00)?,
            recv: derive(secret, b"s2c", 0x01)?,
            send_counter: 0,
        })
    }

    /// Ligne `rpc1:…` (sans CRLF) pour un JSON plaintext.
    pub fn encrypt(&mut self, message: &str) -> Result<String, Rpc1Error> {
        self.send_counter = self.send_counter.wrapping_add(1);
        let counter = self.send_counter.to_be_bytes();
        let mut nonce = [0u8; 12];
        nonce[..4].copy_from_slice(&self.send.nonce_prefix);
        nonce[4..].copy_from_slice(&counter);

        let mut header = [0u8; HEADER_LEN];
        header[..16].copy_from_slice(&self.session_id);
        header[16..24].copy_from_slice(&counter);
        header[24..].copy_from_slice(&nonce);

        let aad = build_aad(self.send.aad_byte, &header);
        let sealed = self
            .send
            .cipher
            .encrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: message.as_bytes(),
                    aad: &aad,
                },
            )
            .map_err(|e| Rpc1Error::Message(format!("GCM seal: {e}")))?;

        let mut frame = Vec::with_capacity(HEADER_LEN + sealed.len());
        frame.extend_from_slice(&header);
        frame.extend_from_slice(&sealed);
        Ok(format!("{PREFIX}{}", B64.encode(frame)))
    }

    /// JSON plaintext depuis une ligne `rpc1:…`.
    pub fn decrypt(&self, line: &str) -> Result<String, Rpc1Error> {
        let b64 = line
            .strip_prefix(PREFIX)
            .ok_or_else(|| Rpc1Error::Message("préfixe rpc1: manquant".into()))?;
        let frame = B64
            .decode(b64.trim())
            .map_err(|e| Rpc1Error::Message(format!("base64: {e}")))?;
        if frame.len() < HEADER_LEN + TAG_LEN {
            return Err(Rpc1Error::Message("trame trop courte".into()));
        }
        if frame[..16] != self.session_id {
            return Err(Rpc1Error::Message("session_id incongru".into()));
        }
        let header = &frame[..HEADER_LEN];
        let counter = &header[16..24];
        let nonce = &header[24..36];
        let mut expected = [0u8; 12];
        expected[..4].copy_from_slice(&self.recv.nonce_prefix);
        expected[4..].copy_from_slice(counter);
        if nonce != expected {
            return Err(Rpc1Error::Message("nonce inattendu".into()));
        }
        let aad = build_aad(self.recv.aad_byte, header);
        let plain = self
            .recv
            .cipher
            .decrypt(
                Nonce::from_slice(nonce),
                Payload {
                    msg: &frame[HEADER_LEN..],
                    aad: &aad,
                },
            )
            .map_err(|e| Rpc1Error::Message(format!("GCM open: {e}")))?;
        String::from_utf8(plain).map_err(|e| Rpc1Error::Message(format!("utf-8: {e}")))
    }
}

fn derive(secret: &[u8], label: &[u8], aad_byte: u8) -> Result<Direction, Rpc1Error> {
    let hk = Hkdf::<Sha256>::new(Some(&secret[..16]), &secret[16..]);
    let mut info = Vec::with_capacity(KDF_INFO.len() + label.len());
    info.extend_from_slice(KDF_INFO);
    info.extend_from_slice(label);
    let mut okm = [0u8; 20];
    hk.expand(&info, &mut okm)
        .map_err(|_| Rpc1Error::Envelope("HKDF expand échoué".into()))?;
    let cipher = Aes128Gcm::new_from_slice(&okm[..16])
        .map_err(|e| Rpc1Error::Envelope(format!("AES key: {e}")))?;
    let mut nonce_prefix = [0u8; 4];
    nonce_prefix.copy_from_slice(&okm[16..20]);
    Ok(Direction {
        cipher,
        nonce_prefix,
        aad_byte,
    })
}

fn build_aad(aad_byte: u8, header: &[u8]) -> Vec<u8> {
    let mut aad = Vec::with_capacity(16 + 1 + HEADER_LEN + AAD_CONTEXT.len());
    aad.extend_from_slice(b"seestar-field-v1");
    aad.push(aad_byte);
    aad.extend_from_slice(header);
    aad.extend_from_slice(AAD_CONTEXT);
    aad
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_fake_secret() {
        let secret = [7u8; SECRET_LEN];
        let mut session = RpcSession::from_secret(&secret).unwrap();
        let sealed = session.encrypt(r#"{"id":1,"method":"ping"}"#).unwrap();
        assert!(sealed.starts_with(PREFIX));
        // Decrypt with a peer that has swapped directions — not applicable.
        // Instead re-derive a recv-as-send session mirror:
        let peer = RpcSession {
            session_id: session.session_id,
            send: derive(&secret, b"s2c", 0x01).unwrap(),
            recv: derive(&secret, b"c2s", 0x00).unwrap(),
            send_counter: 0,
        };
        let plain = peer.decrypt(&sealed).unwrap();
        assert_eq!(plain, r#"{"id":1,"method":"ping"}"#);
    }
}
