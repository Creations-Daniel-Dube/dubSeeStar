//! Auto-exposition logicielle pour le viseur TCP 4800/4804.
//!
//! Le firmware n’a pas d’AGC sur ContinuousExposure : on mesure la moyenne
//! Bayer brute (centre) et on ajuste `exp_ms.continuous` puis le gain.

use std::time::{Duration, Instant};

use super::client::RawFrame;

const TARGET: f32 = 0.36;
const DEADBAND: f32 = 0.05;
const MIN_EXP_MS: u32 = 1;
const MAX_EXP_MS: u32 = 500;
const MIN_GAIN: i32 = 0;
/// Rester en LCG (< 80) pour le viseur de jour.
const MAX_GAIN: i32 = 60;
const MIN_INTERVAL: Duration = Duration::from_millis(1000);
const SKIP_AFTER_CHANGE: u32 = 2;

/// Contrôleur AE (état mutable par session viseur).
pub struct AutoExposure {
    pub exp_ms: u32,
    pub gain: i32,
    enabled: bool,
    last_change: Instant,
    skip_frames: u32,
    last_mean: f32,
}

impl AutoExposure {
    pub fn new(exp_ms: u32, gain: i32) -> Self {
        Self {
            exp_ms: exp_ms.clamp(MIN_EXP_MS, MAX_EXP_MS),
            gain: gain.clamp(MIN_GAIN, MAX_GAIN),
            enabled: true,
            last_change: Instant::now() - MIN_INTERVAL,
            skip_frames: 0,
            last_mean: 0.0,
        }
    }

    pub fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
        if on {
            self.skip_frames = 0;
            self.last_change = Instant::now() - MIN_INTERVAL;
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn last_mean(&self) -> f32 {
        self.last_mean
    }

    /// Point de départ quand l’utilisateur change manuellement la pose.
    pub fn set_exposure_s(&mut self, duration_s: f64) {
        let ms = (duration_s.clamp(0.001, 2.0) * 1000.0).round() as u32;
        self.exp_ms = ms.clamp(MIN_EXP_MS, MAX_EXP_MS);
        self.skip_frames = SKIP_AFTER_CHANGE;
        self.last_change = Instant::now();
    }

    /// Retourne `(exp_ms, gain)` si un nouveau réglage doit être poussé au firmware.
    pub fn on_mean(&mut self, mean: f32) -> Option<(u32, i32)> {
        if !mean.is_finite() || mean <= 0.0 {
            return None;
        }
        self.last_mean = mean;
        if !self.enabled {
            return None;
        }
        if self.skip_frames > 0 {
            self.skip_frames -= 1;
            return None;
        }
        if self.last_change.elapsed() < MIN_INTERVAL {
            return None;
        }
        if (mean - TARGET).abs() <= DEADBAND {
            return None;
        }

        // Correction amortie (évite l’oscillation).
        let ratio = (TARGET / mean).clamp(0.55, 1.85);
        let (new_exp, new_gain) = propose(self.exp_ms, self.gain, ratio);
        if new_exp == self.exp_ms && new_gain == self.gain {
            return None;
        }
        // Ignore les micro-ajustements (< 8 %).
        let exp_delta = (new_exp as f32 - self.exp_ms as f32).abs() / self.exp_ms.max(1) as f32;
        let gain_delta = (new_gain - self.gain).unsigned_abs();
        if exp_delta < 0.08 && gain_delta == 0 {
            return None;
        }

        self.exp_ms = new_exp;
        self.gain = new_gain;
        self.last_change = Instant::now();
        self.skip_frames = SKIP_AFTER_CHANGE;
        Some((new_exp, new_gain))
    }
}

fn propose(exp_ms: u32, gain: i32, ratio: f32) -> (u32, i32) {
    let exp = exp_ms.max(1) as f32;
    let g = gain.max(0) as f32;
    let desired_exp = exp * ratio;

    if desired_exp >= MIN_EXP_MS as f32 && desired_exp <= MAX_EXP_MS as f32 {
        return (desired_exp.round() as u32, gain.clamp(MIN_GAIN, MAX_GAIN));
    }

    if desired_exp > MAX_EXP_MS as f32 {
        // Pose au max : monter le gain.
        let overflow = desired_exp / MAX_EXP_MS as f32;
        let new_gain = ((g.max(1.0)) * overflow).round() as i32;
        return (MAX_EXP_MS, new_gain.clamp(MIN_GAIN, MAX_GAIN));
    }

    // Pose au min : baisser le gain si possible.
    let underflow = desired_exp / MIN_EXP_MS as f32;
    let new_gain = if g > 0.0 {
        (g * underflow).round() as i32
    } else {
        0
    };
    (MIN_EXP_MS, new_gain.clamp(MIN_GAIN, MAX_GAIN))
}

/// Moyenne normalisée [0,1] du centre de la trame Bayer 16-bit.
pub fn measure_raw_mean(frame: &RawFrame) -> Option<f32> {
    if frame.img_type != 1 || frame.width < 32 || frame.height < 32 {
        return None;
    }
    let w = frame.width as usize;
    let h = frame.height as usize;
    let expected = w * h * 2;
    if frame.payload.len() < expected {
        return None;
    }
    let x0 = w / 4;
    let x1 = w - w / 4;
    let y0 = h / 4;
    let y1 = h - h / 4;
    let step = ((x1 - x0).max(1) / 64).max(1);

    let mut sum = 0u64;
    let mut n = 0u64;
    let mut peak = 0u16;
    let be = frame.big_endian;
    for y in (y0..y1).step_by(step) {
        for x in (x0..x1).step_by(step) {
            let i = (y * w + x) * 2;
            let v = if be {
                u16::from_be_bytes([frame.payload[i], frame.payload[i + 1]])
            } else {
                u16::from_le_bytes([frame.payload[i], frame.payload[i + 1]])
            };
            peak = peak.max(v);
            sum += u64::from(v);
            n += 1;
        }
    }
    if n == 0 {
        return None;
    }
    // 12-bit dans conteneur 16-bit vs vrai 16-bit.
    let full = if peak > 4095 { 65535.0 } else { 4095.0 };
    Some(((sum as f32 / n as f32) / full).clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bright_scene_shortens_exposure() {
        let mut ae = AutoExposure::new(100, 0);
        let adj = ae.on_mean(0.85);
        assert!(adj.is_some());
        let (ms, g) = adj.unwrap();
        assert!(ms < 100, "{ms}");
        assert_eq!(g, 0);
    }

    #[test]
    fn dark_scene_lengthens_or_raises_gain() {
        let mut ae = AutoExposure::new(10, 0);
        let adj = ae.on_mean(0.05);
        assert!(adj.is_some());
        let (ms, g) = adj.unwrap();
        assert!(ms > 10 || g > 0, "{ms} {g}");
    }

    #[test]
    fn deadband_holds() {
        let mut ae = AutoExposure::new(50, 0);
        assert!(ae.on_mean(0.36).is_none());
    }
}
