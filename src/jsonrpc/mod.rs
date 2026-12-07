//! Client JSON-RPC LAN du SeeStar (TCP 4700) — hors Alpaca.
//!
//! Protocole documenté publiquement (seestarpy / seestar_alp / seestar-spec).
//! Pas de dépendance GPL ; méthodes inspirées des specs, code maison.
//! Auth RSA (≥ 7.18) via clé PEM embarquée (`assets/seestar.pem`), surchargeable.

mod auth;
mod client;
mod methods;
mod rpc1;

pub use auth::discover_interop_pem;
pub use client::{
    ConnectOptions, JsonRpcClient, JsonRpcError, CONTROL_PORT, WIDE_CONTROL_PORT,
};
pub use methods::FilterPosition;
