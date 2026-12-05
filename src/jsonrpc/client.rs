use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;
use tokio::sync::{oneshot, Mutex};
use tokio::task::JoinHandle;
use tracing::{debug, info, warn};

use super::auth::{discover_interop_pem, InteropKey};
use super::rpc1::{self, RpcSession};

/// Port de contrôle JSON-RPC du firmware SeeStar (téléobjectif).
pub const CONTROL_PORT: u16 = 4700;
/// Port de contrôle du second imageur (grand-angle, S30 / S30 Pro).
pub const WIDE_CONTROL_PORT: u16 = 4702;

const RESPONSE_TIMEOUT: Duration = Duration::from_secs(15);
const CRYPTO_PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const KEEPALIVE_EVERY: Duration = Duration::from_secs(8);

#[derive(Debug, Error)]
pub enum JsonRpcError {
    #[error("JSON-RPC injoignable ({0}) — fermez l’app officielle SeeStar et réessayez")]
    Unreachable(String),
    #[error("JSON-RPC : délai dépassé pour « {0} »")]
    Timeout(String),
    #[error("JSON-RPC code {code} : {message}")]
    Device { code: i64, message: String },
    #[error("JSON-RPC : {0}")]
    Protocol(String),
    #[error("JSON-RPC déconnecté")]
    Disconnected,
    #[error(
        "Firmware ≥ 7.18 : authentification RSA requise. Placez seestar.pem \
         (clé d’interop) dans %USERPROFILE%\\.seestarpy\\ ou indiquez le chemin \
         dans Réglages. Voir README."
    )]
    AuthRequired,
    #[error("Authentification JSON-RPC échouée : {0}")]
    AuthFailed(String),
    #[error("{0}")]
    Other(String),
}

struct Pending {
    map: Mutex<HashMap<u64, oneshot::Sender<Value>>>,
}

struct Shared {
    write: Mutex<OwnedWriteHalf>,
    pending: Pending,
    next_id: AtomicU64,
    closed: AtomicBool,
    /// Injecter le marqueur `verify` (firmwares intermédiaires uniquement).
    use_verify: AtomicBool,
    /// Session AES-GCM `rpc1` (firmware ≥ 10.03) — None = plaintext.
    crypto: Mutex<Option<RpcSession>>,
    /// Empêche le keepalive pendant le handshake.
    ready: AtomicBool,
}

/// Connexion persistante au port de contrôle (commandes + événements).
pub struct JsonRpcClient {
    shared: Arc<Shared>,
    control_port: u16,
    _reader: JoinHandle<()>,
    _keepalive: JoinHandle<()>,
}

pub struct ConnectOptions {
    pub interop_pem: Option<PathBuf>,
    /// Port TCP (4700 télé / 4702 grand-angle). Défaut : [`CONTROL_PORT`].
    pub control_port: u16,
}

impl Default for ConnectOptions {
    fn default() -> Self {
        Self {
            interop_pem: None,
            control_port: CONTROL_PORT,
        }
    }
}

impl JsonRpcClient {
    pub async fn connect(ip: &str) -> Result<Self, JsonRpcError> {
        Self::connect_with(ip, ConnectOptions::default()).await
    }

    pub async fn connect_with(ip: &str, opts: ConnectOptions) -> Result<Self, JsonRpcError> {
        let port = if opts.control_port == 0 {
            CONTROL_PORT
        } else {
            opts.control_port
        };
        let wide = port == WIDE_CONTROL_PORT;
        let addr = format!("{ip}:{port}");
        let stream = TcpStream::connect(&addr)
            .await
            .map_err(|e| JsonRpcError::Unreachable(format!("{addr} — {e}")))?;
        let _ = stream.set_nodelay(true);
        let (read, write) = stream.into_split();
        let shared = Arc::new(Shared {
            write: Mutex::new(write),
            pending: Pending {
                map: Mutex::new(HashMap::new()),
            },
            next_id: AtomicU64::new(1),
            closed: AtomicBool::new(false),
            use_verify: AtomicBool::new(false),
            crypto: Mutex::new(None),
            ready: AtomicBool::new(false),
        });
        let reader = spawn_reader(read, Arc::clone(&shared));
        let client = Self {
            shared: Arc::clone(&shared),
            control_port: port,
            _reader: reader,
            _keepalive: spawn_keepalive(Arc::clone(&shared)),
        };

        client.negotiate_auth(opts.interop_pem.as_deref(), wide).await?;

        if !wide {
            // Claim master + identité (télé uniquement).
            let host = hostname_fallback();
            let _ = client
                .call("set_setting", Some(json!({ "master_cli": true })))
                .await;
            let _ = client
                .call("set_setting", Some(json!({ "cli_name": host })))
                .await;
        }

        client.shared.ready.store(true, Ordering::SeqCst);
        info!("JSON-RPC session prête sur {addr}");
        Ok(client)
    }

    pub fn control_port(&self) -> u16 {
        self.control_port
    }

    async fn negotiate_auth(
        &self,
        configured_pem: Option<&std::path::Path>,
        wide: bool,
    ) -> Result<(), JsonRpcError> {
        let challenge_resp = match self.call_raw("get_verify_str", None, false).await {
            Ok(v) => v,
            Err(JsonRpcError::Device { code: 103, .. }) => {
                info!("Firmware legacy (pas de get_verify_str)");
                return Ok(());
            }
            Err(JsonRpcError::Timeout(_)) => {
                warn!("get_verify_str sans réponse — essai marqueur verify");
                return self.try_marker_mode().await;
            }
            Err(e) => return Err(e),
        };

        let challenge = challenge_resp
            .get("str")
            .and_then(|s| s.as_str())
            .map(str::to_string)
            .ok_or_else(|| {
                JsonRpcError::Protocol(format!("challenge illisible : {challenge_resp}"))
            })?;

        let configured = configured_pem.map(|p| p.display().to_string());
        let pem_path = discover_interop_pem(configured.as_deref());
        let Some(path) = pem_path else {
            return Err(JsonRpcError::AuthRequired);
        };
        let key = InteropKey::from_file(&path)?;
        let sign = key.sign_challenge(&challenge);
        let verify = self
            .call_raw(
                "verify_client",
                Some(json!({ "sign": sign, "data": challenge })),
                false,
            )
            .await
            .map_err(|e| JsonRpcError::AuthFailed(e.to_string()))?;

        let ok = match &verify {
            Value::Null => true,
            Value::Number(n) => n.as_i64() == Some(0),
            Value::Object(map) if map.contains_key("key_envelope") => true,
            Value::Bool(true) => true,
            other => {
                debug!("verify_client result={other}");
                true
            }
        };
        if !ok {
            return Err(JsonRpcError::AuthFailed(format!("{verify}")));
        }

        if rpc1::wants_message_crypto(&verify) {
            let envelope = verify.get("key_envelope").ok_or_else(|| {
                JsonRpcError::AuthFailed("key_envelope manquant malgré msg_fmt=rpc1".into())
            })?;
            let session = RpcSession::from_envelope(key.private_key(), &challenge, envelope)
                .map_err(|e| JsonRpcError::AuthFailed(e.to_string()))?;
            *self.shared.crypto.lock().await = Some(session);
            info!("JSON-RPC chiffrement rpc1 activé");

            // Sonde immédiate : sur 4702 certains FW annoncent rpc1 mais
            // n’y répondent jamais — on repasse alors en clair.
            match self
                .call_raw_timeout("test_connection", None, false, CRYPTO_PROBE_TIMEOUT)
                .await
            {
                Ok(_) => info!("JSON-RPC rpc1 validé (test_connection)"),
                Err(err) => {
                    warn!("rpc1 ne répond pas après enveloppe ({err}) — repli en clair");
                    *self.shared.crypto.lock().await = None;
                    // Best-effort : une sonde en clair pour confirmer le canal.
                    match self
                        .call_raw_timeout("test_connection", None, false, CRYPTO_PROBE_TIMEOUT)
                        .await
                    {
                        Ok(_) => info!("JSON-RPC canal clair OK après repli"),
                        Err(e2) => warn!("Sonde claire aussi en échec : {e2}"),
                    }
                }
            }
        } else if verify.get("key_envelope").is_some() {
            info!("Enveloppe reçue sans msg_fmt=rpc1 — reste en clair (FW ~9.75)");
        }

        if !wide {
            let _ = self.call_raw("pi_is_verified", None, false).await;
        }
        self.shared.use_verify.store(false, Ordering::SeqCst);
        info!("JSON-RPC authentifié (RSA interop)");
        Ok(())
    }

    async fn try_marker_mode(&self) -> Result<(), JsonRpcError> {
        self.shared.use_verify.store(true, Ordering::SeqCst);
        match self
            .call_raw("test_connection", Some(json!(["verify"])), false)
            .await
        {
            Ok(_) => {
                info!("JSON-RPC mode marqueur verify");
                Ok(())
            }
            Err(_) => {
                self.shared.use_verify.store(false, Ordering::SeqCst);
                Err(JsonRpcError::AuthRequired)
            }
        }
    }

    pub async fn call(&self, method: &str, params: Option<Value>) -> Result<Value, JsonRpcError> {
        let use_verify = self.shared.use_verify.load(Ordering::SeqCst);
        self.call_raw(method, params, use_verify).await
    }

    /// Comme [`call`], mais ignore le timeout (utile pour `iscope_start_view` wide).
    pub async fn call_best_effort(
        &self,
        method: &str,
        params: Option<Value>,
        timeout: Duration,
    ) -> Result<Option<Value>, JsonRpcError> {
        let use_verify = self.shared.use_verify.load(Ordering::SeqCst);
        match self
            .call_raw_timeout(method, params, use_verify, timeout)
            .await
        {
            Ok(v) => Ok(Some(v)),
            Err(JsonRpcError::Timeout(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    async fn call_raw(
        &self,
        method: &str,
        params: Option<Value>,
        inject_verify: bool,
    ) -> Result<Value, JsonRpcError> {
        self.call_raw_timeout(method, params, inject_verify, RESPONSE_TIMEOUT)
            .await
    }

    async fn call_raw_timeout(
        &self,
        method: &str,
        params: Option<Value>,
        inject_verify: bool,
        timeout: Duration,
    ) -> Result<Value, JsonRpcError> {
        if self.shared.closed.load(Ordering::SeqCst) {
            return Err(JsonRpcError::Disconnected);
        }
        let id = self.shared.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        {
            let mut map = self.shared.pending.map.lock().await;
            map.insert(id, tx);
        }
        let mut msg = json!({ "id": id, "method": method });
        if inject_verify {
            msg["params"] = inject_verify_marker(params);
        } else if let Some(p) = params {
            msg["params"] = p;
        }
        let plaintext = msg.to_string();
        let line = {
            let mut crypto = self.shared.crypto.lock().await;
            match crypto.as_mut() {
                Some(session) => {
                    let sealed = session.encrypt(&plaintext)?;
                    format!("{sealed}\r\n")
                }
                None => format!("{plaintext}\r\n"),
            }
        };
        {
            let mut w = self.shared.write.lock().await;
            if let Err(e) = w.write_all(line.as_bytes()).await {
                self.shared.pending.map.lock().await.remove(&id);
                self.shared.closed.store(true, Ordering::SeqCst);
                return Err(JsonRpcError::Unreachable(e.to_string()));
            }
            if let Err(e) = w.flush().await {
                self.shared.pending.map.lock().await.remove(&id);
                return Err(JsonRpcError::Other(e.to_string()));
            }
        }
        debug!("jsonrpc → {method} id={id}");
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(value)) => parse_response(method, value),
            Ok(Err(_)) => Err(JsonRpcError::Disconnected),
            Err(_) => {
                self.shared.pending.map.lock().await.remove(&id);
                Err(JsonRpcError::Timeout(method.to_string()))
            }
        }
    }

    pub async fn ping(&self) -> Result<Value, JsonRpcError> {
        match self.call("get_device_state", None).await {
            Ok(v) => Ok(v),
            Err(_) => self.call_raw("get_verify_str", None, false).await,
        }
    }
}

impl Drop for JsonRpcClient {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::SeqCst);
        self._reader.abort();
        self._keepalive.abort();
    }
}

fn inject_verify_marker(params: Option<Value>) -> Value {
    match params {
        None => json!({"verify": true}),
        Some(Value::Object(mut map)) => {
            map.insert("verify".into(), Value::Bool(true));
            Value::Object(map)
        }
        Some(Value::Array(mut arr)) => {
            arr.push(Value::String("verify".into()));
            Value::Array(arr)
        }
        Some(other) => json!([other, "verify"]),
    }
}

fn parse_response(method: &str, value: Value) -> Result<Value, JsonRpcError> {
    if let Some(code) = value.get("code").and_then(|c| c.as_i64()) {
        if code != 0 {
            let message = value
                .get("error")
                .and_then(|e| e.as_str())
                .or_else(|| value.get("msg").and_then(|m| m.as_str()))
                .unwrap_or("erreur firmware")
                .to_string();
            return Err(JsonRpcError::Device { code, message });
        }
    }
    if let Some(result) = value.get("result") {
        return Ok(result.clone());
    }
    if value.get("code").and_then(|c| c.as_i64()) == Some(0) {
        return Ok(Value::Null);
    }
    Err(JsonRpcError::Protocol(format!(
        "réponse sans result pour {method}: {value}"
    )))
}

fn extract_id(value: &Value) -> Option<u64> {
    let id = value.get("id")?;
    id.as_u64()
        .or_else(|| id.as_i64().and_then(|n| u64::try_from(n).ok()))
        .or_else(|| id.as_f64().map(|n| n as u64))
        .or_else(|| id.as_str().and_then(|s| s.parse().ok()))
}

fn hostname_fallback() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "dubSeeStar".into())
}

fn spawn_reader(mut read: OwnedReadHalf, shared: Arc<Shared>) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut buf = Vec::with_capacity(4096);
        let mut tmp = [0u8; 2048];
        loop {
            if shared.closed.load(Ordering::SeqCst) {
                break;
            }
            match read.read(&mut tmp).await {
                Ok(0) => {
                    shared.closed.store(true, Ordering::SeqCst);
                    break;
                }
                Ok(n) => {
                    buf.extend_from_slice(&tmp[..n]);
                    while let Some(msg) = pop_message(&mut buf) {
                        dispatch_message(&shared, &msg).await;
                    }
                    if buf.len() > 512 * 1024 {
                        warn!("jsonrpc buffer trop grand — reset");
                        buf.clear();
                    }
                }
                Err(e) => {
                    warn!("jsonrpc lecture : {e}");
                    shared.closed.store(true, Ordering::SeqCst);
                    break;
                }
            }
        }
        shared.pending.map.lock().await.clear();
    })
}

fn pop_message(buf: &mut Vec<u8>) -> Option<String> {
    let nl = buf.iter().position(|&b| b == b'\n')?;
    let mut end = nl;
    if end > 0 && buf[end - 1] == b'\r' {
        end -= 1;
    }
    let line = String::from_utf8_lossy(&buf[..end]).into_owned();
    buf.drain(..=nl);
    if line.trim().is_empty() {
        return pop_message(buf);
    }
    Some(line)
}

async fn dispatch_message(shared: &Shared, line: &str) {
    let trimmed = line.trim();
    let json_line = if trimmed.starts_with("rpc1:") {
        let crypto = shared.crypto.lock().await;
        let Some(session) = crypto.as_ref() else {
            warn!("jsonrpc rpc1 reçu sans session crypto");
            return;
        };
        // Normalise `rpc1: <b64>` → `rpc1:<b64>`.
        let normalized = match trimmed.strip_prefix("rpc1:") {
            Some(rest) => format!("rpc1:{}", rest.trim_start()),
            None => trimmed.to_string(),
        };
        match session.decrypt(&normalized) {
            Ok(j) => j,
            Err(e) => {
                warn!("jsonrpc déchiffrement rpc1 : {e}");
                return;
            }
        }
    } else {
        trimmed.to_string()
    };

    let Ok(value) = serde_json::from_str::<Value>(&json_line) else {
        debug!("jsonrpc non-JSON ignoré");
        return;
    };
    if value.get("Event").is_some() {
        return;
    }
    let Some(id) = extract_id(&value) else {
        return;
    };
    if let Some(tx) = shared.pending.map.lock().await.remove(&id) {
        let _ = tx.send(value);
    }
}

fn spawn_keepalive(shared: Arc<Shared>) -> JoinHandle<()> {
    tokio::spawn(async move {
        // Attendre que le handshake soit terminé avant le premier ping.
        for _ in 0..50 {
            if shared.closed.load(Ordering::SeqCst) {
                return;
            }
            if shared.ready.load(Ordering::SeqCst) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        tokio::time::sleep(KEEPALIVE_EVERY).await;
        let mut tick = tokio::time::interval(KEEPALIVE_EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            if shared.closed.load(Ordering::SeqCst) {
                break;
            }
            if !shared.ready.load(Ordering::SeqCst) {
                continue;
            }
            let id = shared.next_id.fetch_add(1, Ordering::SeqCst);
            let use_verify = shared.use_verify.load(Ordering::SeqCst);
            // `test_connection` est accepté sur 4700 et 4702 ; `scope_get_equ_coord`
            // n’existe pas sur l’imageur grand-angle.
            let plaintext = if use_verify {
                format!(
                    "{{\"id\":{id},\"method\":\"test_connection\",\"params\":{{\"verify\":true}}}}"
                )
            } else {
                format!("{{\"id\":{id},\"method\":\"test_connection\"}}")
            };
            let line = {
                let mut crypto = shared.crypto.lock().await;
                match crypto.as_mut() {
                    Some(session) => match session.encrypt(&plaintext) {
                        Ok(sealed) => format!("{sealed}\r\n"),
                        Err(e) => {
                            warn!("jsonrpc keepalive encrypt : {e}");
                            shared.closed.store(true, Ordering::SeqCst);
                            break;
                        }
                    },
                    None => format!("{plaintext}\r\n"),
                }
            };
            let mut w = shared.write.lock().await;
            if w.write_all(line.as_bytes()).await.is_err() || w.flush().await.is_err() {
                shared.closed.store(true, Ordering::SeqCst);
                break;
            }
        }
    })
}
