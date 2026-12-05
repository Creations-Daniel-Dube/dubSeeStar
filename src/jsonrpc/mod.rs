//! Client JSON-RPC LAN du SeeStar (TCP 4700) — hors Alpaca.
//!
//! Protocole documenté publiquement (seestarpy / seestar_alp / seestar-spec).
//! Pas de dépendance GPL ; méthodes inspirées des specs, code maison.

mod client;
mod methods;

pub use client::{JsonRpcClient, JsonRpcError, CONTROL_PORT};
pub use methods::FilterPosition;
