//! Aperçu JPEG ou ImageBytes Alpaca — jamais le JSON `imagearray` (trop lourd).

use std::path::Path;

use image::{RgbImage, RgbaImage};

use super::types::AlpacaError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewSource {
    Jpeg,
    ImageBytes,
    /// Flux JSON-RPC / TCP 4800 (viseur temps réel).
    Live,
}

#[derive(Debug, Clone)]
pub struct PreviewFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub source: PreviewSource,
}

/// Phase Bayer brute. SeeStar : `sensortype` 2, décalage (1, 0) = GRBG.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BayerPhase {
    pub offset_x: i32,
    pub offset_y: i32,
}

const HEADER_LEN: usize = 44;
const MAX_EDGE: u32 = 1280;

pub fn decode_preview(
    bytes: &[u8],
    content_type: Option<&str>,
    bayer: Option<BayerPhase>,
) -> Result<PreviewFrame, AlpacaError> {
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
        return decode_image_bytes(bytes, bayer);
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

/// Phase CFA télé (GRBG) — `debayer_pattern: "GR"` / COLOR_BAYER_GRBG2BGR.
pub fn bayer_tele() -> BayerPhase {
    BayerPhase {
        offset_x: 1,
        offset_y: 0,
    }
}

/// Phase CFA grand-angle S30 (RGGB) — `debayer_pattern: "RG"`.
pub fn bayer_wide() -> BayerPhase {
    BayerPhase {
        offset_x: 0,
        offset_y: 0,
    }
}

/// Bayer 16-bit du flux TCP 4800/4804 (`begin_streaming`, img_type=1).
///
/// Contrairement à Alpaca ImageBytes (column-major), le payload SeeStar est
/// row-major (`reshape(height, width)`), comme NumPy / OpenCV.
pub fn decode_live_bayer_u16_endian(
    width: u32,
    height: u32,
    payload: &[u8],
    big_endian: bool,
    phase: BayerPhase,
) -> Result<PreviewFrame, AlpacaError> {
    if width == 0 || height == 0 {
        return Err(AlpacaError::Preview(
            "Trame live sans dimensions (ack ?).".into(),
        ));
    }
    let expected = width as usize * height as usize * 2;
    if payload.len() < expected {
        return Err(AlpacaError::Preview(format!(
            "Trame Bayer tronquée ({}/{} octets).",
            payload.len(),
            expected
        )));
    }
    let samples: Vec<f32> = payload[..expected]
        .chunks_exact(2)
        .map(|b| {
            let v = if big_endian {
                u16::from_be_bytes([b[0], b[1]])
            } else {
                u16::from_le_bytes([b[0], b[1]])
            };
            v as f32
        })
        .collect();
    let (w, h, rgba) = debayer_preview(
        width as usize,
        height as usize,
        &samples,
        phase,
        SampleLayout::RowMajor,
    );
    Ok(PreviewFrame {
        width: w,
        height: h,
        rgba,
        source: PreviewSource::Live,
    })
}

fn decode_image_bytes(bytes: &[u8], bayer: Option<BayerPhase>) -> Result<PreviewFrame, AlpacaError> {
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
    let rgba = if planes >= 3 {
        let n = dim1 * dim2;
        let mut red = vec![0f32; n];
        let mut green = vec![0f32; n];
        let mut blue = vec![0f32; n];
        for x in 0..dim1 {
            for y in 0..dim2 {
                let src = (x * dim2 + y) * planes;
                let dst = y * dim1 + x;
                red[dst] = samples[src];
                green[dst] = samples[src + 1];
                blue[dst] = samples[src + 2];
            }
        }
        stretch_color_to_rgba(&red, &green, &blue)
    } else if let Some(phase) = bayer {
        let (w, h, rgba) =
            debayer_preview(dim1, dim2, &samples, phase, SampleLayout::ColumnMajor);
        return Ok(PreviewFrame {
            width: w,
            height: h,
            rgba,
            source: PreviewSource::ImageBytes,
        });
    } else {
        let mut display = vec![0f32; dim1 * dim2];
        for x in 0..dim1 {
            for y in 0..dim2 {
                display[y * dim1 + x] = samples[x * dim2 + y];
            }
        }
        stretch_to_rgba(&display)
    };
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

fn stretch_to_rgba(samples: &[f32]) -> Vec<u8> {
    let (lo, span) = stretch_window(samples);
    let mut rgba = Vec::with_capacity(samples.len() * 4);
    for &v in samples {
        let g = scale_channel(v, lo, span);
        rgba.extend_from_slice(&[g, g, g, 255]);
    }
    rgba
}

/// Balance des blancs (le vert brut du Bayer est plus fort), puis le même étirement sur les trois canaux.
fn stretch_color_to_rgba(red: &[f32], green: &[f32], blue: &[f32]) -> Vec<u8> {
    let (sr, sg, sb) = gray_world_scales(red, green, blue);
    let lum: Vec<f32> = red
        .iter()
        .zip(green)
        .zip(blue)
        .map(|((r, g), b)| 0.2126 * r * sr + 0.7152 * g * sg + 0.0722 * b * sb)
        .collect();
    let (lo, span) = stretch_window(&lum);
    let mut rgba = Vec::with_capacity(red.len() * 4);
    for i in 0..red.len() {
        rgba.extend_from_slice(&[
            scale_channel(red[i] * sr, lo, span),
            scale_channel(green[i] * sg, lo, span),
            scale_channel(blue[i] * sb, lo, span),
            255,
        ]);
    }
    rgba
}

/// Ramène les médianes des trois canaux l’une vers l’autre. Sans cela le Bayer de jour sort vert.
fn gray_world_scales(red: &[f32], green: &[f32], blue: &[f32]) -> (f32, f32, f32) {
    let mr = median_level(red);
    let mg = median_level(green);
    let mb = median_level(blue);
    let present = [mr, mg, mb].into_iter().filter(|v| *v > 8.0).count();
    if present < 3 {
        return (1.0, 1.0, 1.0);
    }
    let target = (mr + mg + mb) / 3.0;
    (
        (target / mr).clamp(0.25, 6.0),
        (target / mg).clamp(0.25, 6.0),
        (target / mb).clamp(0.25, 6.0),
    )
}

fn median_level(samples: &[f32]) -> f32 {
    let mut vals: Vec<f32> = samples
        .iter()
        .copied()
        .filter(|v| v.is_finite() && *v > 0.0)
        .collect();
    if vals.is_empty() {
        return 0.0;
    }
    vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    percentile(&vals, 0.5)
}

fn stretch_window(samples: &[f32]) -> (f32, f32) {
    let mut finite: Vec<f32> = samples.iter().copied().filter(|v| v.is_finite()).collect();
    if finite.is_empty() {
        return (0.0, 1.0);
    }
    finite.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    // Viseur de jour : percentiles plus larges pour ne pas cramer les hautes lumières.
    let lo = percentile(&finite, 0.005);
    let hi = percentile(&finite, 0.998);
    let span = hi - lo;
    let peak = finite.last().copied().unwrap_or(hi).max(0.0);
    let sat_cut = peak * 0.92;
    let sat_frac = if peak > 100.0 {
        finite.iter().filter(|&&v| v >= sat_cut).count() as f32 / finite.len() as f32
    } else {
        0.0
    };
    let flat = span < 1.0 || (peak > 0.0 && span < peak * 0.02);
    if flat {
        // Une plage plate et haute (pose de jour saturée) doit rester claire, pas noire.
        let full: f32 = if peak > 4095.0 {
            65535.0
        } else if peak > 1.5 {
            255.0
        } else {
            1.0
        };
        return (0.0, full.max(1.0));
    }
    // Scène très saturée (fenêtre / ciel) : ancrer hi au pic pour limiter le blanc écrasé.
    if sat_frac > 0.08 {
        return (lo, (peak - lo).max(1.0));
    }
    (lo, span.max(1.0))
}

fn scale_channel(v: f32, lo: f32, span: f32) -> u8 {
    let t = ((v - lo) / span).clamp(0.0, 1.0);
    (t * 255.0).round() as u8
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SampleLayout {
    /// Alpaca ImageBytes : index `x * height + y`.
    ColumnMajor,
    /// Flux TCP 4800 / NumPy : index `y * width + x`.
    RowMajor,
}

#[inline]
fn sample_at(samples: &[f32], width: usize, height: usize, x: usize, y: usize, layout: SampleLayout) -> f32 {
    match layout {
        SampleLayout::ColumnMajor => samples[x * height + y],
        SampleLayout::RowMajor => samples[y * width + x],
    }
}

fn debayer_preview(
    width: usize,
    height: usize,
    samples: &[f32],
    phase: BayerPhase,
    layout: SampleLayout,
) -> (u32, u32, Vec<u8>) {
    let (nw, nh) = scaled_size(width as u32, height as u32);
    let shrink_x = if nw == 0 { 1 } else { width as u32 / nw };
    let shrink_y = if nh == 0 { 1 } else { height as u32 / nh };
    let (ow, oh, red, green, blue) = if shrink_x >= 2 && shrink_y >= 2 {
        let (red, green, blue) =
            bin_bayer(width, height, samples, phase, nw as usize, nh as usize, layout);
        (nw, nh, red, green, blue)
    } else {
        let (red, green, blue) = bilinear_bayer(width, height, samples, phase, layout);
        (width as u32, height as u32, red, green, blue)
    };
    let rgba = stretch_color_to_rgba(&red, &green, &blue);
    if ow == width as u32 && oh == height as u32 {
        downscale_rgba(ow, oh, &rgba)
    } else {
        (ow, oh, rgba)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cfa {
    R,
    G,
    B,
}

/// Phase RGGB décalée de (`offset_x`, `offset_y`) : (0,0) rouge, (1,0) vert, (0,1) vert, (1,1) bleu.
fn cfa(x: usize, y: usize, phase: BayerPhase) -> Cfa {
    let px = (x as i32 + phase.offset_x).rem_euclid(2);
    let py = (y as i32 + phase.offset_y).rem_euclid(2);
    match (px, py) {
        (0, 0) => Cfa::R,
        (1, 0) => Cfa::G,
        (0, 1) => Cfa::G,
        _ => Cfa::B,
    }
}

fn bin_bayer(
    width: usize,
    height: usize,
    samples: &[f32],
    phase: BayerPhase,
    out_w: usize,
    out_h: usize,
    layout: SampleLayout,
) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
    let n = out_w.saturating_mul(out_h);
    let mut red = vec![0f32; n];
    let mut green = vec![0f32; n];
    let mut blue = vec![0f32; n];
    if out_w == 0 || out_h == 0 || width == 0 || height == 0 {
        return (red, green, blue);
    }
    for oy in 0..out_h {
        let y0 = oy * height / out_h;
        let y1 = ((oy + 1) * height / out_h).max(y0 + 1).min(height);
        for ox in 0..out_w {
            let x0 = ox * width / out_w;
            let x1 = ((ox + 1) * width / out_w).max(x0 + 1).min(width);
            let mut rs = 0.0;
            let mut rn = 0.0;
            let mut gs = 0.0;
            let mut gn = 0.0;
            let mut bs = 0.0;
            let mut bn = 0.0;
            for y in y0..y1 {
                for x in x0..x1 {
                    let v = sample_at(samples, width, height, x, y, layout);
                    match cfa(x, y, phase) {
                        Cfa::R => {
                            rs += v;
                            rn += 1.0;
                        }
                        Cfa::G => {
                            gs += v;
                            gn += 1.0;
                        }
                        Cfa::B => {
                            bs += v;
                            bn += 1.0;
                        }
                    }
                }
            }
            let i = oy * out_w + ox;
            red[i] = if rn > 0.0 { rs / rn } else { 0.0 };
            green[i] = if gn > 0.0 { gs / gn } else { 0.0 };
            blue[i] = if bn > 0.0 { bs / bn } else { 0.0 };
        }
    }
    (red, green, blue)
}

fn bilinear_bayer(
    width: usize,
    height: usize,
    samples: &[f32],
    phase: BayerPhase,
    layout: SampleLayout,
) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
    let n = width.saturating_mul(height);
    let mut red = vec![0f32; n];
    let mut green = vec![0f32; n];
    let mut blue = vec![0f32; n];
    if width == 0 || height == 0 {
        return (red, green, blue);
    }
    let at = |x: isize, y: isize| -> f32 {
        let x = x.clamp(0, width as isize - 1) as usize;
        let y = y.clamp(0, height as isize - 1) as usize;
        sample_at(samples, width, height, x, y, layout)
    };
    for y in 0..height {
        for x in 0..width {
            let xi = x as isize;
            let yi = y as isize;
            let v = at(xi, yi);
            let (r, g, b) = match cfa(x, y, phase) {
                Cfa::R => (
                    v,
                    avg4(at(xi, yi - 1), at(xi, yi + 1), at(xi - 1, yi), at(xi + 1, yi)),
                    avg4(
                        at(xi - 1, yi - 1),
                        at(xi + 1, yi - 1),
                        at(xi - 1, yi + 1),
                        at(xi + 1, yi + 1),
                    ),
                ),
                Cfa::B => (
                    avg4(
                        at(xi - 1, yi - 1),
                        at(xi + 1, yi - 1),
                        at(xi - 1, yi + 1),
                        at(xi + 1, yi + 1),
                    ),
                    avg4(at(xi, yi - 1), at(xi, yi + 1), at(xi - 1, yi), at(xi + 1, yi)),
                    v,
                ),
                Cfa::G => {
                    let horiz = if x + 1 < width {
                        cfa(x + 1, y, phase)
                    } else {
                        cfa(x.saturating_sub(1), y, phase)
                    };
                    let horizontal = avg2(at(xi - 1, yi), at(xi + 1, yi));
                    let vertical = avg2(at(xi, yi - 1), at(xi, yi + 1));
                    if horiz == Cfa::R {
                        (horizontal, v, vertical)
                    } else {
                        (vertical, v, horizontal)
                    }
                }
            };
            let i = y * width + x;
            red[i] = r;
            green[i] = g;
            blue[i] = b;
        }
    }
    (red, green, blue)
}

fn avg2(a: f32, b: f32) -> f32 {
    (a + b) * 0.5
}

fn avg4(a: f32, b: f32, c: f32, d: f32) -> f32 {
    (a + b + c + d) * 0.25
}

fn scaled_size(width: u32, height: u32) -> (u32, u32) {
    let long = width.max(height);
    if long <= MAX_EDGE || width == 0 || height == 0 {
        return (width, height);
    }
    let scale = MAX_EDGE as f32 / long as f32;
    (
        (width as f32 * scale).max(1.0).round() as u32,
        (height as f32 * scale).max(1.0).round() as u32,
    )
}

fn percentile(sorted: &[f32], p: f32) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) as f32 * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn downscale_rgba(width: u32, height: u32, rgba: &[u8]) -> (u32, u32, Vec<u8>) {
    let (nw, nh) = scaled_size(width, height);
    if nw == width && nh == height {
        return (width, height, rgba.to_vec());
    }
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

/// Enregistre l’aperçu RGBA en JPEG sur disque.
pub fn save_preview_jpeg(frame: &PreviewFrame, path: &Path) -> Result<(), AlpacaError> {
    let img = RgbaImage::from_raw(frame.width, frame.height, frame.rgba.clone()).ok_or_else(
        || AlpacaError::Preview("Buffer d’aperçu invalide pour la sauvegarde.".into()),
    )?;
    let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
    rgb.save_with_format(path, image::ImageFormat::Jpeg)
        .map_err(|e| AlpacaError::Preview(format!("Écriture JPEG : {e}")))
}

/// Variance du laplacien sur la luminance. Une image nette score plus haut qu’un aplat.
pub fn contrast_score(width: u32, height: u32, rgba: &[u8]) -> f64 {
    let w = width as usize;
    let h = height as usize;
    if w < 3 || h < 3 || rgba.len() < w * h * 4 {
        return 0.0;
    }
    let luma = |x: usize, y: usize| -> f64 {
        let i = (y * w + x) * 4;
        let r = rgba[i] as f64;
        let g = rgba[i + 1] as f64;
        let b = rgba[i + 2] as f64;
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let mut sum = 0.0;
    let mut sum_sq = 0.0;
    let mut n = 0.0;
    for y in (1..h - 1).step_by(2) {
        for x in (1..w - 1).step_by(2) {
            let lap = luma(x, y - 1) + luma(x - 1, y) + luma(x + 1, y) + luma(x, y + 1)
                - 4.0 * luma(x, y);
            sum += lap;
            sum_sq += lap * lap;
            n += 1.0;
        }
    }
    if n < 1.0 {
        return 0.0;
    }
    let mean = sum / n;
    (sum_sq / n) - mean * mean
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_json() {
        let body = br#"{"Value":[[1,2],[3,4]],"ErrorNumber":0}"#;
        let err = decode_preview(body, Some("application/json"), None).unwrap_err();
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
        let frame = decode_preview(&bytes, Some("application/imagebytes"), None).unwrap();
        assert_eq!(frame.width, 2);
        assert_eq!(frame.height, 2);
        assert_eq!(frame.source, PreviewSource::ImageBytes);
        assert_eq!(frame.rgba.len(), 2 * 2 * 4);
        assert_eq!(frame.rgba[0], frame.rgba[1]);
        assert_eq!(frame.rgba[1], frame.rgba[2]);
    }

    #[test]
    fn imagebytes_color_keeps_red_and_blue() {
        let mut bytes = vec![0u8; 44];
        bytes[16..20].copy_from_slice(&44i32.to_le_bytes());
        bytes[24..28].copy_from_slice(&8i32.to_le_bytes());
        bytes[28..32].copy_from_slice(&3i32.to_le_bytes());
        bytes[32..36].copy_from_slice(&2i32.to_le_bytes());
        bytes[36..40].copy_from_slice(&1i32.to_le_bytes());
        bytes[40..44].copy_from_slice(&3i32.to_le_bytes());
        for v in [4000u16, 0, 0, 0, 0, 4000] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        let frame = decode_preview(&bytes, Some("application/imagebytes"), None).unwrap();
        assert_eq!((frame.width, frame.height), (2, 1));
        let red = &frame.rgba[0..3];
        let blue = &frame.rgba[4..7];
        assert!(red[0] > red[1] && red[0] > red[2], "{red:?}");
        assert!(blue[2] > blue[0] && blue[2] > blue[1], "{blue:?}");
    }

    #[test]
    fn grbg_bayer_red_photosite_stays_red() {
        let phase = BayerPhase {
            offset_x: 1,
            offset_y: 0,
        };
        assert_eq!(cfa(0, 0, phase), Cfa::G);
        assert_eq!(cfa(1, 0, phase), Cfa::R);
        assert_eq!(cfa(0, 1, phase), Cfa::B);
        let mut bytes = vec![0u8; 44];
        bytes[16..20].copy_from_slice(&44i32.to_le_bytes());
        bytes[24..28].copy_from_slice(&8i32.to_le_bytes());
        bytes[28..32].copy_from_slice(&2i32.to_le_bytes());
        bytes[32..36].copy_from_slice(&2i32.to_le_bytes());
        bytes[36..40].copy_from_slice(&2i32.to_le_bytes());
        // Ligne y=0 : G=0, R=4000. Ligne y=1 : B=0, G=0. Stockage colonne d’abord.
        let row_major = [0u16, 4000, 0, 0];
        for x in 0..2 {
            for y in 0..2 {
                bytes.extend_from_slice(&row_major[y * 2 + x].to_le_bytes());
            }
        }
        let frame = decode_preview(&bytes, Some("application/imagebytes"), Some(phase)).unwrap();
        let pix = &frame.rgba[4..7];
        assert!(pix[0] > pix[1] && pix[0] > pix[2], "{pix:?}");
    }

    #[test]
    fn grbg_bin_separates_channels() {
        let phase = BayerPhase {
            offset_x: 1,
            offset_y: 0,
        };
        let (w, h) = (4usize, 4usize);
        let mut samples = vec![0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                samples[x * h + y] = match cfa(x, y, phase) {
                    Cfa::R => 3000.0,
                    Cfa::G => 100.0,
                    Cfa::B => 20.0,
                };
            }
        }
        let (red, green, blue) =
            bin_bayer(w, h, &samples, phase, 2, 2, SampleLayout::ColumnMajor);
        assert!(red[0] > 2000.0, "{}", red[0]);
        assert!(green[0] < 200.0, "{}", green[0]);
        assert!(blue[0] < 50.0, "{}", blue[0]);
    }

    #[test]
    fn live_bayer_uses_row_major_layout() {
        // Motif 2×2 GRBG en row-major (comme TCP 4800) : seul R est fort.
        let mut payload = Vec::new();
        for v in [0u16, 4000, 0, 0] {
            payload.extend_from_slice(&v.to_le_bytes());
        }
        let frame = decode_live_bayer_u16_endian(2, 2, &payload, false, bayer_tele()).unwrap();
        assert_eq!((frame.width, frame.height), (2, 2));
        // Pixel (1,0) = rouge CFA.
        let pix = &frame.rgba[4..7];
        assert!(pix[0] > pix[1] && pix[0] > pix[2], "{pix:?}");
    }

    #[test]
    fn gray_world_pulls_a_green_cast_back() {
        let mut red = Vec::new();
        let mut green = Vec::new();
        let mut blue = Vec::new();
        for i in 0..80 {
            let t = (i + 1) as f32;
            red.push(t * 10.0);
            green.push(t * 30.0);
            blue.push(t * 10.0);
        }
        let rgba = stretch_color_to_rgba(&red, &green, &blue);
        let mid = 40 * 4;
        let (r, g, b) = (rgba[mid], rgba[mid + 1], rgba[mid + 2]);
        assert!((r as i32 - g as i32).abs() < 25, "{r} {g} {b}");
        assert!((b as i32 - g as i32).abs() < 25, "{r} {g} {b}");
    }

    #[test]
    fn saturated_flat_frame_stays_bright() {
        let mut bytes = vec![0u8; 44];
        bytes[16..20].copy_from_slice(&44i32.to_le_bytes());
        bytes[24..28].copy_from_slice(&8i32.to_le_bytes());
        bytes[28..32].copy_from_slice(&2i32.to_le_bytes());
        bytes[32..36].copy_from_slice(&2i32.to_le_bytes());
        bytes[36..40].copy_from_slice(&2i32.to_le_bytes());
        for _ in 0..4 {
            bytes.extend_from_slice(&65535u16.to_le_bytes());
        }
        let frame = decode_preview(&bytes, Some("application/imagebytes"), None).unwrap();
        assert!(frame.rgba[0] > 240, "{}", frame.rgba[0]);
        assert_eq!(frame.rgba[0], frame.rgba[1]);
        assert_eq!(frame.rgba[1], frame.rgba[2]);
    }

    #[test]
    fn sharp_edge_scores_higher_than_a_flat_field() {
        let flat = vec![40u8; 8 * 8 * 4];
        let mut edge = flat.clone();
        for y in 0..8 {
            for x in 4..8 {
                let i = (y * 8 + x) * 4;
                edge[i] = 220;
                edge[i + 1] = 220;
                edge[i + 2] = 220;
            }
        }
        let flat_score = contrast_score(8, 8, &flat);
        let edge_score = contrast_score(8, 8, &edge);
        assert!(flat_score < 1.0, "{flat_score}");
        assert!(
            edge_score > flat_score * 10.0 + 1.0,
            "{edge_score} vs {flat_score}"
        );
    }
}
