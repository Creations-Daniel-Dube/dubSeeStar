//! Flux image SeeStar (TCP 4800 télé / 4804 grand-angle) — viseur temps réel.
//!
//! Framing binaire documenté (seestarpy image stream protocol).

mod ae;
mod client;
mod decode;

pub use ae::{measure_raw_mean, AutoExposure};
pub use client::{ImagingClient, ImagingError, IMAGE_PORT, WIDE_IMAGE_PORT};
pub use decode::frame_to_preview;
