//! Flux image SeeStar (TCP 4800) — viseur temps réel.
//!
//! Framing binaire documenté (seestarpy image stream protocol).

mod client;
mod decode;

pub use client::{ImagingClient, ImagingError};
pub use decode::frame_to_preview;
