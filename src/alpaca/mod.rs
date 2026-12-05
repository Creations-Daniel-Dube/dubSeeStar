mod client;
mod discovery;
mod preview;
mod types;

pub use client::{classify_connect_error, AlpacaClient, CameraExtras, ConnectKind};
pub use discovery::{discover, DiscoveredDevice};
pub use preview::{
    bayer_tele, bayer_wide, contrast_score, decode_live_bayer_u16_endian, decode_preview,
    save_preview_jpeg, PreviewFrame, PreviewSource,
};

/// Champ de vision S30 Pro (degré, grand côté image).
pub const FOV_TELE_DEG: f64 = 4.6;
pub const FOV_WIDE_DEG: f64 = 63.0;

/// Convertit un clic normalisé (0–1, origine haut-gauche) en Δaz / Δalt.
pub fn click_to_altaz_offset(
    nx: f64,
    ny: f64,
    image_w: u32,
    image_h: u32,
    optics: u8,
) -> (f64, f64) {
    let fov = if optics == 0 {
        FOV_TELE_DEG
    } else {
        FOV_WIDE_DEG
    };
    let w = image_w.max(1) as f64;
    let h = image_h.max(1) as f64;
    let (fov_x, fov_y) = if w >= h {
        (fov, fov * h / w)
    } else {
        (fov * w / h, fov)
    };
    let daz = (nx.clamp(0.0, 1.0) - 0.5) * fov_x;
    let dalt = (0.5 - ny.clamp(0.0, 1.0)) * fov_y;
    (daz, dalt)
}

#[cfg(test)]
mod fov_tests {
    use super::*;

    #[test]
    fn click_center_is_zero_offset() {
        let (daz, dalt) = click_to_altaz_offset(0.5, 0.5, 1000, 1000, 0);
        assert!(daz.abs() < 1e-9 && dalt.abs() < 1e-9);
    }

    #[test]
    fn click_right_moves_azimuth_positive_on_square_tele() {
        let (daz, dalt) = click_to_altaz_offset(1.0, 0.5, 1000, 1000, 0);
        assert!((daz - FOV_TELE_DEG / 2.0).abs() < 1e-9);
        assert!(dalt.abs() < 1e-9);
    }
}
pub use types::{
    camera_state_label, effective_focus_position, paired_channel, AlpacaError, CameraStatus,
    FocuserStatus, TelescopeStatus,
};
