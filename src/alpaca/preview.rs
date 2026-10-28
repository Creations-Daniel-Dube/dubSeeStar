//! Aperçu JPEG ou ImageBytes Alpaca — jamais le JSON `imagearray` (trop lourd).

use image::RgbImage;

use super::types::AlpacaError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewSource {
    Jpeg,
    ImageBytes,
}

#[derive(Debug, Clone)]
pub struct PreviewFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub source: PreviewSource,
}

const HEADER_LEN: usize = 44;
const MAX_EDGE: u32 = 1280;

pub fn decode_preview(bytes: &[u8], content_type: Option<&str>) -> Result<PreviewFrame, AlpacaError> {
    let ct = content_type.unwrap_or("").to_ascii_lowercase();
    if looks_like_json(bytes, &ct) {
        return Err(AlpacaError::Preview(
            "Le serveur a renvoyé imagearray en JSON : trop volumineux, aperçu ignoré.".into(),
        ));
    }
    if looks_like_jpeg(bytes, &ct) {
        return decode_jpeg(bytes);
    }
    if ct.contains("imagebytes") || bytes.len() >= HEADER_LEN {
        return decode_image_bytes(bytes);
    }
    Err(AlpacaError::Preview(
        "Réponse d’image inconnue (ni JPEG, ni ImageBytes Alpaca).".into(),
    ))
}

fn looks_like_json(bytes: &[u8], ct: &str) -> bool {
    if ct.contains("json") {
        return true;
    }
    let skip = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(0);
    bytes.get(skip) == Some(&b'{')
}

fn looks_like_jpeg(bytes: &[u8], ct: &str) -> bool {
    ct.contains("jpeg") || ct.contains("jpg") || bytes.starts_with(&[0xFF, 0xD8, 0xFF])
}

fn decode_jpeg(bytes: &[u8]) -> Result<PreviewFrame, AlpacaError> {
    let img = image::load_from_memory(bytes)
        .map_err(|e| AlpacaError::Preview(format!("JPEG illisible : {e}")))?
        .to_rgba8();
    let (w, h) = img.dimensions();
    let resized = downscale_rgba(w, h, &img.into_raw());
    Ok(PreviewFrame {
        width: resized.0,
        height: resized.1,
        rgba: resized.2,
        source: PreviewSource::Jpeg,
    })
}

fn decode_image_bytes(bytes: &[u8]) -> Result<PreviewFrame, AlpacaError> {
    if bytes.len() < HEADER_LEN {
        return Err(AlpacaError::Preview("En-tête ImageBytes trop court.".into()));
    }
    let error_number = i32::from_le_bytes(bytes[4..8].try_into().unwrap());
    let data_start = i32::from_le_bytes(bytes[16..20].try_into().unwrap()) as usize;
    if error_number != 0 {
        let msg = String::from_utf8_lossy(bytes.get(data_start.min(bytes.len())..).unwrap_or(&[]))
            .trim()
            .to_string();
        return Err(AlpacaError::Device {
            code: error_number,
            message: if msg.is_empty() {
                "Erreur ImageBytes.".into()
            } else {
                msg
            },
        });
    }
    let image_ty = i32::from_le_bytes(bytes[20..24].try_into().unwrap());
    let xmit_ty = i32::from_le_bytes(bytes[24..28].try_into().unwrap());
    let rank = i32::from_le_bytes(bytes[28..32].try_into().unwrap());
    let dim1 = i32::from_le_bytes(bytes[32..36].try_into().unwrap()).max(0) as usize;
    let dim2 = i32::from_le_bytes(bytes[36..40].try_into().unwrap()).max(0) as usize;
    let dim3 = i32::from_le_bytes(bytes[40..44].try_into().unwrap()).max(0) as usize;
    let _ = image_ty;
    if data_start > bytes.len() || dim1 == 0 || dim2 == 0 {
        return Err(AlpacaError::Preview("Dimensions ImageBytes invalides.".into()));
    }
    let payload = &bytes[data_start..];
    let samples = decode_samples(payload, xmit_ty)?;
    // ASCOM : Dimension1 = X (largeur), Dimension2 = Y (hauteur), Y varie le plus vite.
    let width = dim1 as u32;
    let height = dim2 as u32;
    let planes = if rank >= 3 { dim3.max(1) } else { 1 };
    let expected = dim1 * dim2 * planes;
    if samples.len() < expected {
        return Err(AlpacaError::Preview(format!(
            "ImageBytes tronqué ({}/{} échantillons).",
            samples.len(),
            expected
        )));
    }
    let mut display = vec![0f32; dim1 * dim2];
    if planes >= 3 {
        for x in 0..dim1 {
            for y in 0..dim2 {
                let src = (x * dim2 + y) * planes;
                let r = samples[src];
                let g = samples[src + 1];
                let b = samples[src + 2];
                display[y * dim1 + x] = 0.299 * r + 0.587 * g + 0.114 * b;
            }
        }
    } else {
        for x in 0..dim1 {
            for y in 0..dim2 {
                let src = x * dim2 + y;
                display[y * dim1 + x] = samples[src];
            }
        }
    }
    let rgba = stretch_to_rgba(width, height, &display);
    let (w, h, rgba) = downscale_rgba(width, height, &rgba);
    Ok(PreviewFrame {
        width: w,
        height: h,
        rgba,
        source: PreviewSource::ImageBytes,
    })
}

fn decode_samples(payload: &[u8], xmit_ty: i32) -> Result<Vec<f32>, AlpacaError> {
    // ImageArrayElementTypes : Int16=1 Int32=2 Double=3 Single=4 Byte=6 Int64=7 UInt16=8 UInt32=9
    match xmit_ty {
        1 => chunks_to_f32(payload, 2, |b| i16::from_le_bytes(b.try_into().unwrap()) as f32),
        2 => chunks_to_f32(payload, 4, |b| i32::from_le_bytes(b.try_into().unwrap()) as f32),
        3 => chunks_to_f32(payload, 8, |b| f64::from_le_bytes(b.try_into().unwrap()) as f32),
        4 => chunks_to_f32(payload, 4, |b| f32::from_le_bytes(b.try_into().unwrap())),
        6 => Ok(payload.iter().map(|&b| b as f32).collect()),
        7 => chunks_to_f32(payload, 8, |b| i64::from_le_bytes(b.try_into().unwrap()) as f32),
        8 => chunks_to_f32(payload, 2, |b| u16::from_le_bytes(b.try_into().unwrap()) as f32),
        9 => chunks_to_f32(payload, 4, |b| u32::from_le_bytes(b.try_into().unwrap()) as f32),
        other => Err(AlpacaError::Preview(format!(
            "Type d’échantillon ImageBytes non géré ({other})."
        ))),
    }
}

fn chunks_to_f32<F>(payload: &[u8], size: usize, mut conv: F) -> Result<Vec<f32>, AlpacaError>
where
    F: FnMut(&[u8]) -> f32,
{
    if size == 0 {
        return Err(AlpacaError::Preview("Taille d’échantillon nulle.".into()));
    }
    Ok(payload.chunks_exact(size).map(&mut conv).collect())
}

fn stretch_to_rgba(width: u32, height: u32, samples: &[f32]) -> Vec<u8> {
    let mut finite: Vec<f32> = samples.iter().copied().filter(|v| v.is_finite()).collect();
    if finite.is_empty() {
        return vec![0; samples.len() * 4];
    }
    finite.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let lo = percentile(&finite, 0.01);
    let hi = percentile(&finite, 0.99).max(lo + 1.0);
    let span = hi - lo;
    let mut rgba = Vec::with_capacity(samples.len() * 4);
    for &v in samples {
        let t = ((v - lo) / span).clamp(0.0, 1.0);
        let g = (t * 255.0).round() as u8;
        rgba.extend_from_slice(&[g, g, g, 255]);
    }
    let _ = (width, height);
    rgba
}

fn percentile(sorted: &[f32], p: f32) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) as f32 * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn downscale_rgba(width: u32, height: u32, rgba: &[u8]) -> (u32, u32, Vec<u8>) {
    let long = width.max(height);
    if long <= MAX_EDGE || width == 0 || height == 0 {
        return (width, height, rgba.to_vec());
    }
    let scale = MAX_EDGE as f32 / long as f32;
    let nw = (width as f32 * scale).max(1.0).round() as u32;
    let nh = (height as f32 * scale).max(1.0).round() as u32;
    let Some(src) = RgbImage::from_raw(
        width,
        height,
        rgba.chunks_exact(4)
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect(),
    ) else {
        return (width, height, rgba.to_vec());
    };
    let resized = image::imageops::resize(&src, nw, nh, image::imageops::FilterType::Triangle);
    let out: Vec<u8> = resized
        .pixels()
        .flat_map(|p| [p[0], p[1], p[2], 255])
        .collect();
    (nw, nh, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_json() {
        let body = br#"{"Value":[[1,2],[3,4]],"ErrorNumber":0}"#;
        let err = decode_preview(body, Some("application/json")).unwrap_err();
        assert!(matches!(err, AlpacaError::Preview(_)));
    }

    #[test]
    fn imagebytes_2x2_uint16() {
        let mut bytes = vec![0u8; 44];
        bytes[16..20].copy_from_slice(&44i32.to_le_bytes()); // DataStart
        bytes[24..28].copy_from_slice(&8i32.to_le_bytes()); // UInt16
        bytes[28..32].copy_from_slice(&2i32.to_le_bytes()); // rank
        bytes[32..36].copy_from_slice(&2i32.to_le_bytes()); // dim1 width
        bytes[36..40].copy_from_slice(&2i32.to_le_bytes()); // dim2 height
        for v in [1000u16, 2000, 3000, 4000] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        let frame = decode_preview(&bytes, Some("application/imagebytes")).unwrap();
        assert_eq!(frame.width, 2);
        assert_eq!(frame.height, 2);
        assert_eq!(frame.source, PreviewSource::ImageBytes);
        assert_eq!(frame.rgba.len(), 2 * 2 * 4);
    }
}
