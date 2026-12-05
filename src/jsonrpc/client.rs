use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;
use tokio::sync::{oneshot, Mutex};
use tokio::task::JoinHandle;
use tracing::{debug, warn};

/// Port de contrôle JSON-RPC du firmware SeeStar.
pub const CONTROL_PORT: u16 = 4700;

const RESPONSE_TIMEOUT: Duration = Duration::from_secs(12);
const KEEPALIVE_EVERY: Duration = Duration::from_secs(10);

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
}

/// Connexion persistante au port 4700 (commandes + événements).
pub struct JsonRpcClient {
    shared: Arc<Shared>,
    _reader: JoinHandle<()>,
    _keepalive: JoinHandle<()>,
}

impl JsonRpcClient {
    pub async fn connect(ip: &str) -> Result<Self, JsonRpcError> {
        let addr = format!("{ip}:{CONTROL_PORT}");
        let stream = TcpStream::connect(&addr).await.map_err(|e| {
            JsonRpcError::Unreachable(format!("{addr} — {e}"))
        })?;
        let _ = stream.set_nodelay(true);
        let (read, write) = stream.into_split();
        let shared = Arc::new(Shared {
            write: Mutex::new(write),
            pending: Pending {
                map: Mutex::new(HashMap::new()),
            },
            next_id: AtomicU64::new(1),
            closed: AtomicBool::new(false),
        });
        let reader = spawn_reader(read, Arc::clone(&shared));
        let keepalive = spawn_keepalive(Arc::clone(&shared));
        Ok(Self {
            shared,
            _reader: reader,
            _keepalive: keepalive,
        })
    }

    pub async fn call(&self, method: &str, params: Option<Value>) -> Result<Value, JsonRpcError> {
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
        if let Some(p) = params {
            msg["params"] = p;
        }
        let line = format!("{msg}\r\n");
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
        match tokio::time::timeout(RESPONSE_TIMEOUT, rx).await {
            Ok(Ok(value)) => parse_response(method, value),
            Ok(Err(_)) => Err(JsonRpcError::Disconnected),
            Err(_) => {
                self.shared.pending.map.lock().await.remove(&id);
                Err(JsonRpcError::Timeout(method.to_string()))
            }
        }
    }

    pub async fn ping(&self) -> Result<Value, JsonRpcError> {
        self.call("get_device_state", None).await
    }
}

impl Drop for JsonRpcClient {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::SeqCst);
        self._reader.abort();
        self._keepalive.abort();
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
    // Certaines réponses n’ont que code:0.
    if value.get("code").and_then(|c| c.as_i64()) == Some(0) {
        return Ok(Value::Null);
    }
    Err(JsonRpcError::Protocol(format!(
        "réponse sans result pour {method}: {value}"
    )))
}

fn spawn_reader(read: OwnedReadHalf, shared: Arc<Shared>) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut reader = BufReader::new(read);
        let mut buf = String::new();
        loop {
            if shared.closed.load(Ordering::SeqCst) {
                break;
            }
            buf.clear();
            match reader.read_line(&mut buf).await {
                Ok(0) => {
                    shared.closed.store(true, Ordering::SeqCst);
                    break;
                }
                Ok(_) => {
                    let line = buf.trim_end_matches(['\r', '\n']);
                    if line.is_empty() {
                        continue;
                    }
                    let Ok(value) = serde_json::from_str::<Value>(line) else {
                        debug!("jsonrpc ligne non JSON ignorée");
                        continue;
                    };
                    if value.get("Event").is_some() {
                        continue;
                    }
                    let Some(id) = value.get("id").and_then(|i| i.as_u64()) else {
                        continue;
                    };
                    if let Some(tx) = shared.pending.map.lock().await.remove(&id) {
                        let _ = tx.send(value);
                    }
                }
                Err(e) => {
                    warn!("jsonrpc lecture : {e}");
                    shared.closed.store(true, Ordering::SeqCst);
                    break;
                }
            }
        }
        let mut map = shared.pending.map.lock().await;
        map.clear();
    })
}

fn spawn_keepalive(shared: Arc<Shared>) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(KEEPALIVE_EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            if shared.closed.load(Ordering::SeqCst) {
                break;
            }
            // scope_get_equ_coord est léger et maintient le socket (~15 s idle).
            let id = shared.next_id.fetch_add(1, Ordering::SeqCst);
            let line = format!("{{\"id\":{id},\"method\":\"scope_get_equ_coord\"}}\r\n");
            let mut w = shared.write.lock().await;
            if w.write_all(line.as_bytes()).await.is_err() || w.flush().await.is_err() {
                shared.closed.store(true, Ordering::SeqCst);
                break;
            }
            // Pas d’attente de réponse dédiée : le reader peut l’ignorer si pas de pending.
        }
    })
}
