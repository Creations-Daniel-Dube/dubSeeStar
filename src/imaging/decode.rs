use crate::alpaca::{
    bayer_tele, bayer_wide, decode_live_bayer_u16_endian, decode_preview, PreviewFrame,
    PreviewSource,
};

use super::client::{ImagingError, RawFrame};

/// Convertit une trame 4800/4804 en aperçu egui.
/// `wide` sélectionne la phase CFA RGGB (grand-angle) vs GRBG (télé).
pub fn frame_to_preview(frame: &RawFrame, wide: bool) -> Result<PreviewFrame, ImagingError> {
    match frame.img_type {
        0 => Err(ImagingError::Skip("ack")),
        1 => {
            let phase = if wide { bayer_wide() } else { bayer_tele() };
            decode_live_bayer_u16_endian(
                frame.width,
                frame.height,
                &frame.payload,
                frame.big_endian,
                phase,
            )
            .map(|mut p| {
                p.source = PreviewSource::Live;
                p
            })
            .map_err(|e| ImagingError::Decode(e.to_string()))
        }
        4 => decode_preview(&frame.payload, Some("image/jpeg"), None)
            .map(|mut p| {
                p.source = PreviewSource::Live;
                p
            })
            .map_err(|e| ImagingError::Decode(e.to_string())),
        5 => Err(ImagingError::Skip("raw stack")),
        other => Err(ImagingError::Decode(format!(
            "type d’image inconnu ({other})"
        ))),
    }
}
