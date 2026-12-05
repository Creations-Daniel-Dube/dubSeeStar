use crate::alpaca::{decode_live_bayer_u16_endian, decode_preview, PreviewFrame, PreviewSource};

use super::client::{ImagingError, RawFrame};

/// Convertit une trame 4800 en aperçu egui.
pub fn frame_to_preview(frame: &RawFrame) -> Result<PreviewFrame, ImagingError> {
    match frame.img_type {
        0 => Err(ImagingError::Skip("ack")),
        1 => {
            // Preview Bayer 16-bit row-major (begin_streaming).
            decode_live_bayer_u16_endian(
                frame.width,
                frame.height,
                &frame.payload,
                frame.big_endian,
            )
                .map(|mut p| {
                    p.source = PreviewSource::Live;
                    p
                })
                .map_err(|e| ImagingError::Decode(e.to_string()))
        }
        4 => {
            // JPEG stack / preview.
            decode_preview(&frame.payload, Some("image/jpeg"), None)
                .map(|mut p| {
                    p.source = PreviewSource::Live;
                    p
                })
                .map_err(|e| ImagingError::Decode(e.to_string()))
        }
        5 => {
            // Raw 16-bit RGB (souvent trop lourd) — on ignore pour le viseur.
            Err(ImagingError::Skip("raw stack"))
        }
        other => Err(ImagingError::Decode(format!(
            "type d’image inconnu ({other})"
        ))),
    }
}
