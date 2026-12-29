use meh_proto::media::fit_box;
pub use meh_proto::media::{Rung, SEGMENT_SECS, VideoInfo};
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Probed {
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub has_audio: bool,
}

pub fn build_ladder(width: u32, height: u32, has_audio: bool) -> Vec<Rung> {
    if width == 0 || height == 0 {
        return vec![];
    }
    let audio_codec = if has_audio { ",mp4a.40.2" } else { "" };
    let make_rung = |id: &str,
                     max_w: u32,
                     max_h: u32,
                     video_bps: u64,
                     audio_bps: u64,
                     profile: &'static str,
                     level: &'static str,
                     avc: &str| {
        let (w, h) = fit_box(width, height, max_w, max_h);
        let audio = if has_audio { audio_bps } else { 0 };
        Rung {
            id: id.to_owned(),
            label: format!("{h}p"),
            width: w,
            height: h,
            bandwidth: video_bps + audio,
            codecs: format!("{avc}{audio_codec}"),
            video_bps,
            audio_bps: audio,
            profile,
            level,
        }
    };

    let mut rungs = Vec::new();
    if height > 420 && width > 420 {
        rungs.push(make_rung(
            "360p",
            640,
            360,
            800_000,
            96_000,
            "main",
            "3.0",
            "avc1.4d401e",
        ));
    }
    if height > 540 && width > 540 {
        rungs.push(make_rung(
            "480p",
            854,
            480,
            1_500_000,
            128_000,
            "main",
            "3.1",
            "avc1.4d401f",
        ));
    }
    if height > 840 && width > 840 {
        rungs.push(make_rung(
            "720p",
            1280,
            720,
            3_200_000,
            128_000,
            "high",
            "3.1",
            "avc1.64001f",
        ));
    }
    let (top_w, top_h) = fit_box(width, height, 1920, 1080);
    let (v_bps, a_bps, profile, level, avc) = if top_h > 720 {
        (6_000_000, 128_000, "high", "4.2", "avc1.64002a")
    } else if top_h > 480 {
        (3_200_000, 128_000, "high", "3.1", "avc1.64001f")
    } else if top_h > 360 {
        (1_500_000, 128_000, "main", "3.1", "avc1.4d401f")
    } else {
        (800_000, 96_000, "main", "3.0", "avc1.4d401e")
    };
    rungs.push(make_rung(
        "source", top_w, top_h, v_bps, a_bps, profile, level, avc,
    ));
    rungs
}

pub fn segment_count(duration: f64) -> u32 {
    if !duration.is_finite() || duration <= 0.0 {
        return 0;
    }
    ((duration / f64::from(SEGMENT_SECS)).ceil() as u32).max(1)
}

pub fn info_from_probe(probed: Option<Probed>, size: u64, mime: String) -> VideoInfo {
    match probed {
        Some(p) => {
            let variants = build_ladder(p.width, p.height, p.has_audio);
            let segments = segment_count(p.duration);
            let mode = if !variants.is_empty() && segments > 0 {
                "hls"
            } else {
                "range"
            };
            VideoInfo {
                mode: mode.to_owned(),
                duration: p.duration,
                width: p.width,
                height: p.height,
                has_audio: p.has_audio,
                segment_duration: f64::from(SEGMENT_SECS),
                segments,
                variants,
                size,
                mime,
                initial_bps: None,
            }
        }
        None => VideoInfo::range_only(size, mime),
    }
}

pub fn render_master_playlist(variants: &[Rung]) -> String {
    let mut out = String::from("#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n");
    for rung in variants {
        out.push_str(&format!(
            "#EXT-X-STREAM-INF:BANDWIDTH={},RESOLUTION={}x{},CODECS=\"{}\"\nv/{}/index.m3u8\n",
            rung.bandwidth, rung.width, rung.height, rung.codecs, rung.id
        ));
    }
    out
}

pub fn render_vod_playlist(duration: f64) -> String {
    let count = segment_count(duration);
    let mut out = format!(
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:{SEGMENT_SECS}\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-INDEPENDENT-SEGMENTS\n#EXT-X-MAP:URI=\"init.mp4\"\n"
    );
    for i in 0..count {
        let start = f64::from(i) * f64::from(SEGMENT_SECS);
        let seg_dur = (duration - start).clamp(0.1, f64::from(SEGMENT_SECS));
        out.push_str(&format!("#EXTINF:{seg_dur:.6},\nseg-{i}.m4s\n"));
    }
    out.push_str("#EXT-X-ENDLIST\n");
    out
}

#[derive(Deserialize)]
struct FfprobeOutput {
    #[serde(default)]
    streams: Vec<FfprobeStream>,
    format: Option<FfprobeFormat>,
}

#[derive(Deserialize)]
struct FfprobeFormat {
    duration: Option<String>,
}

#[derive(Deserialize)]
struct FfprobeStream {
    codec_type: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    duration: Option<String>,
    channels: Option<u32>,
    #[serde(default)]
    tags: HashMap<String, String>,
    #[serde(default)]
    side_data_list: Vec<FfprobeSideData>,
}

#[derive(Deserialize)]
struct FfprobeSideData {
    rotation: Option<i32>,
}

fn is_rotated_90(stream: &FfprobeStream) -> bool {
    let tag = stream
        .tags
        .get("rotate")
        .and_then(|v| v.trim().parse::<i32>().ok());
    let side = stream.side_data_list.iter().find_map(|s| s.rotation);
    let deg = side.or(tag).unwrap_or(0).rem_euclid(360);
    deg == 90 || deg == 270
}

pub fn parse_ffprobe(json: &[u8]) -> Option<Probed> {
    let parsed: FfprobeOutput = serde_json::from_slice(json).ok()?;
    let video = parsed
        .streams
        .iter()
        .find(|s| s.codec_type.as_deref() == Some("video"))?;
    let mut width = video.width?;
    let mut height = video.height?;
    if width == 0 || height == 0 {
        return None;
    }
    if is_rotated_90(video) {
        std::mem::swap(&mut width, &mut height);
    }
    let duration = video
        .duration
        .as_deref()
        .and_then(|d| d.parse::<f64>().ok())
        .filter(|d| d.is_finite() && *d > 0.0)
        .or_else(|| {
            parsed
                .format
                .as_ref()?
                .duration
                .as_deref()?
                .parse::<f64>()
                .ok()
                .filter(|d| d.is_finite() && *d > 0.0)
        })?;
    let has_audio = parsed
        .streams
        .iter()
        .any(|s| s.codec_type.as_deref() == Some("audio") && s.channels.unwrap_or(1) > 0);
    Some(Probed {
        duration,
        width,
        height,
        has_audio,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ladder_scales_within_level_bounds_and_keeps_even_dimensions() {
        let hd = build_ladder(1920, 1080, true);
        let ids: Vec<_> = hd.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["360p", "480p", "720p", "source"]);
        assert_eq!(hd[0].width, 640);
        assert_eq!(hd[0].height, 360);
        assert_eq!(hd[3].width, 1920);
        assert_eq!(hd[3].height, 1080);
        assert!(hd[0].codecs.contains("mp4a.40.2"));

        let ultrawide = build_ladder(3840, 1080, false);
        assert!(ultrawide.last().unwrap().width <= 1920);
        assert!(ultrawide.last().unwrap().height <= 1080);
        assert_eq!(ultrawide.last().unwrap().width % 2, 0);
        assert_eq!(ultrawide.last().unwrap().height % 2, 0);

        let small_silent = build_ladder(480, 360, false);
        assert_eq!(small_silent.len(), 1);
        assert_eq!(small_silent[0].id, "source");
        assert!(!small_silent[0].codecs.contains("mp4a"));

        let four_k = build_ladder(3840, 2160, false);
        assert_eq!(four_k.last().unwrap().height, 1080);
        assert_eq!(four_k.last().unwrap().width, 1920);
    }

    #[test]
    fn master_and_vod_playlists_are_valid_hls_v7() {
        let rungs = build_ladder(1280, 720, true);
        let master = render_master_playlist(&rungs);
        assert!(master.contains("#EXT-X-VERSION:7"));
        assert!(master.contains("v/360p/index.m3u8"));
        assert!(master.contains("v/source/index.m3u8"));

        let vod = render_vod_playlist(10.0);
        assert!(vod.contains("#EXT-X-MAP:URI=\"init.mp4\""));
        assert!(vod.contains("seg-0.m4s"));
        assert!(vod.contains("seg-1.m4s"));
        assert!(vod.contains("seg-2.m4s"));
        assert!(!vod.contains("seg-3.m4s"));
        assert!(vod.contains("#EXT-X-ENDLIST"));
    }

    #[test]
    fn ffprobe_parser_handles_rotation_and_silent_streams() {
        let raw = br#"{
            "streams": [
                {
                    "codec_type": "video",
                    "width": 1920,
                    "height": 1080,
                    "duration": "12.5",
                    "side_data_list": [{ "rotation": -90 }]
                }
            ]
        }"#;
        let probed = parse_ffprobe(raw).unwrap();
        assert_eq!(probed.width, 1080);
        assert_eq!(probed.height, 1920);
        assert!(!probed.has_audio);
        assert!((probed.duration - 12.5).abs() < 1e-6);
    }
}
