use serde::{Deserialize, Serialize};

pub const HEADROOM: f64 = 0.8;
pub const EWMA_UP: f64 = 0.25;
pub const EWMA_DOWN: f64 = 0.65;
pub const MAX_SAMPLE_BPS: f64 = 50_000_000.0;
pub const SEGMENT_SECS: u32 = 4;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rung {
    pub id: String,
    pub label: String,
    pub width: u32,
    pub height: u32,
    pub bandwidth: u64,
    pub codecs: String,
    #[serde(skip)]
    pub video_bps: u64,
    #[serde(skip)]
    pub audio_bps: u64,
    #[serde(skip)]
    pub profile: &'static str,
    #[serde(skip)]
    pub level: &'static str,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VideoInfo {
    pub mode: String,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub has_audio: bool,
    pub segment_duration: f64,
    pub segments: u32,
    pub variants: Vec<Rung>,
    pub size: u64,
    pub mime: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_bps: Option<u64>,
}

impl VideoInfo {
    pub fn range_only(size: u64, mime: String) -> Self {
        Self {
            mode: "range".to_owned(),
            duration: 0.0,
            width: 0,
            height: 0,
            has_audio: false,
            segment_duration: f64::from(SEGMENT_SECS),
            segments: 0,
            variants: vec![],
            size,
            mime,
            initial_bps: None,
        }
    }
}

pub fn even(n: u32) -> u32 {
    n.max(2) & !1
}

pub fn fit_box(width: u32, height: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let scale = (f64::from(max_w) / f64::from(width))
        .min(f64::from(max_h) / f64::from(height))
        .min(1.0);
    let w = even((f64::from(width) * scale).round() as u32);
    let h = even((f64::from(height) * scale).round() as u32);
    (w.max(2), h.max(2))
}

#[derive(Clone, Copy, Debug, Default)]
pub struct BandwidthEstimate {
    ewma_bps: Option<f64>,
}

impl BandwidthEstimate {
    pub fn record(&mut self, bytes: u64, elapsed_ms: f64) {
        if bytes == 0 || !elapsed_ms.is_finite() || elapsed_ms <= 0.0 {
            return;
        }
        let bps = ((bytes as f64 * 8.0 * 1000.0) / elapsed_ms.max(1.0)).min(MAX_SAMPLE_BPS);
        self.ewma_bps = Some(match self.ewma_bps {
            None => bps,
            Some(prev) => {
                let alpha = if bps < prev { EWMA_DOWN } else { EWMA_UP };
                alpha * bps + (1.0 - alpha) * prev
            }
        });
    }

    pub fn bps(&self) -> Option<u64> {
        self.ewma_bps
            .filter(|v| v.is_finite() && *v > 0.0)
            .map(|v| v.round() as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ewma_clamps_fast_bursts_drops_quickly_and_rises_cautiously() {
        let mut est = BandwidthEstimate::default();
        est.record(10_000_000, 1.0);
        assert_eq!(est.bps(), Some(MAX_SAMPLE_BPS as u64));

        est.record(125_000, 1000.0);
        est.record(125_000, 1000.0);
        est.record(125_000, 1000.0);
        assert!(est.bps().unwrap() < 4_000_000);

        let low = est.bps().unwrap();
        est.record(1_000_000, 1000.0);
        let after_up = est.bps().unwrap();
        assert!(after_up > low && after_up < 6_000_000);
    }
}
