use crate::timed_command::answer_within;
use meh_daemon_common::temp_dir::TempDir;
use meh_link::{
    api::files::VideoPart,
    icons,
    rpc::{RpcError, RpcErrorKind},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use tokio::{
    process::Command,
    sync::{Semaphore, watch},
    time::{Instant, sleep},
};

pub const SEGMENT_SECS: u32 = 4;
const MAX_CACHED_VIDEOS: usize = 8;
const MAX_CACHE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_CONCURRENT_ENCODES: usize = 2;
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const POSTER_TIMEOUT: Duration = Duration::from_secs(12);
const ENCODE_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const SEGMENT_WAIT_TIMEOUT: Duration = Duration::from_secs(15);
const POLL_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rung {
    pub id: String,
    pub label: String,
    pub width: u32,
    pub height: u32,
    pub bandwidth: u64,
    pub codecs: String,
    #[serde(skip)]
    video_bps: u64,
    #[serde(skip)]
    audio_bps: u64,
    #[serde(skip)]
    profile: &'static str,
    #[serde(skip)]
    level: &'static str,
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
}

pub struct VideoPartBytes {
    pub name: String,
    pub mime: String,
    pub bytes: Vec<u8>,
}

struct Tools {
    ffmpeg: PathBuf,
    ffprobe: PathBuf,
}

static TOOLS: OnceLock<Option<Tools>> = OnceLock::new();

fn find_on_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
        #[cfg(windows)]
        {
            let exe = dir.join(format!("{name}.exe"));
            if exe.is_file() {
                return Some(exe);
            }
        }
    }
    None
}

fn tools() -> Option<&'static Tools> {
    TOOLS
        .get_or_init(|| {
            Some(Tools {
                ffmpeg: find_on_path("ffmpeg")?,
                ffprobe: find_on_path("ffprobe")?,
            })
        })
        .as_ref()
}

#[derive(Clone, Debug, PartialEq)]
struct Probed {
    duration: f64,
    width: u32,
    height: u32,
    has_audio: bool,
}

fn even(n: u32) -> u32 {
    (n.max(2)) & !1
}

fn fit_box(width: u32, height: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let scale = (f64::from(max_w) / f64::from(width))
        .min(f64::from(max_h) / f64::from(height))
        .min(1.0);
    let w = even((f64::from(width) * scale).round() as u32);
    let h = even((f64::from(height) * scale).round() as u32);
    (w.max(2), h.max(2))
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

fn segment_count(duration: f64) -> u32 {
    if !duration.is_finite() || duration <= 0.0 {
        return 0;
    }
    ((duration / f64::from(SEGMENT_SECS)).ceil() as u32).max(1)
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

fn parse_ffprobe(json: &[u8]) -> Option<Probed> {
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

async fn run_ffprobe(ffprobe: &Path, input: &Path) -> Option<Probed> {
    let mut cmd = Command::new(ffprobe);
    cmd.args([
        "-v",
        "error",
        "-print_format",
        "json",
        "-show_format",
        "-show_streams",
    ])
    .arg(input);
    let output = answer_within(PROBE_TIMEOUT, cmd).await?.ok()?;
    if !output.status.success() {
        return None;
    }
    parse_ffprobe(&output.stdout)
}

#[derive(Clone, Debug)]
enum JobState {
    Running,
    Done,
    Failed(String),
}

struct RungJob {
    dir: PathBuf,
    state: watch::Receiver<JobState>,
    _task: tokio::task::JoinHandle<()>,
}

impl Drop for RungJob {
    fn drop(&mut self) {
        self._task.abort();
    }
}

struct CachedVideo {
    dir: PathBuf,
    input: PathBuf,
    info: VideoInfo,
    poster: Option<Vec<u8>>,
    jobs: HashMap<String, Arc<RungJob>>,
    approx_bytes: u64,
}

impl CachedVideo {
    fn has_active_job(&self) -> bool {
        self.jobs
            .values()
            .any(|job| matches!(*job.state.borrow(), JobState::Running))
    }
}

struct Inner {
    root: Option<TempDir>,
    entries: HashMap<String, Arc<tokio::sync::Mutex<CachedVideo>>>,
    order: VecDeque<String>,
    encode_permits: Arc<Semaphore>,
}

enum SourceInput {
    Path {
        path: PathBuf,
        copy_into_cache: bool,
    },
    Bytes(Vec<u8>),
}

#[derive(Clone)]
pub struct VideoCache(Arc<Mutex<Inner>>);

impl Default for VideoCache {
    fn default() -> Self {
        Self::new()
    }
}

impl VideoCache {
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(Inner {
            root: None,
            entries: HashMap::new(),
            order: VecDeque::new(),
            encode_permits: Arc::new(Semaphore::new(MAX_CONCURRENT_ENCODES)),
        })))
    }

    fn ensure_root(inner: &mut Inner) -> Result<PathBuf, RpcError> {
        if let Some(root) = &inner.root {
            return Ok(root.to_path_buf());
        }
        let dir = TempDir::new().map_err(|e| RpcError::new(RpcErrorKind::Other, e.to_string()))?;
        let path = dir.to_path_buf();
        inner.root = Some(dir);
        Ok(path)
    }

    fn evict_idle(inner: &mut Inner, keep_key: &str) -> Vec<PathBuf> {
        inner.order.retain(|k| k != keep_key);
        inner.order.push_back(keep_key.to_owned());

        let mut total_bytes = 0_u64;
        for entry in inner.entries.values() {
            if let Ok(guard) = entry.try_lock() {
                total_bytes = total_bytes.saturating_add(guard.approx_bytes);
            }
        }

        let mut removed_dirs = Vec::new();
        let mut idx = 0;
        while (inner.entries.len() > MAX_CACHED_VIDEOS || total_bytes > MAX_CACHE_BYTES)
            && idx < inner.order.len()
        {
            let candidate = &inner.order[idx];
            if candidate == keep_key {
                idx += 1;
                continue;
            }
            let can_evict = inner.entries.get(candidate).and_then(|arc| {
                if Arc::strong_count(arc) > 1 {
                    return None;
                }
                let guard = arc.try_lock().ok()?;
                if guard.has_active_job() {
                    return None;
                }
                Some((guard.dir.clone(), guard.approx_bytes))
            });
            let Some((dir, bytes)) = can_evict else {
                idx += 1;
                continue;
            };
            let key = inner.order.remove(idx).unwrap();
            inner.entries.remove(&key);
            total_bytes = total_bytes.saturating_sub(bytes);
            removed_dirs.push(dir);
        }
        removed_dirs
    }

    pub async fn serve_file(
        &self,
        key: String,
        source_path: PathBuf,
        is_temp_copy: bool,
        size: u64,
        mime: String,
        part: VideoPart,
    ) -> Result<VideoPartBytes, RpcError> {
        self.serve(
            key,
            SourceInput::Path {
                path: source_path,
                copy_into_cache: is_temp_copy,
            },
            size,
            mime,
            part,
        )
        .await
    }

    pub async fn serve_bytes(
        &self,
        key: String,
        bytes: Vec<u8>,
        size: u64,
        mime: String,
        part: VideoPart,
    ) -> Result<VideoPartBytes, RpcError> {
        self.serve(key, SourceInput::Bytes(bytes), size, mime, part)
            .await
    }

    async fn serve(
        &self,
        key: String,
        source: SourceInput,
        size: u64,
        mime: String,
        part: VideoPart,
    ) -> Result<VideoPartBytes, RpcError> {
        let entry = self.get_or_init(&key, source, size, mime).await?;
        let permits = self.0.lock().unwrap().encode_permits.clone();
        match part {
            VideoPart::Info => {
                let info = entry.lock().await.info.clone();
                let bytes = serde_json::to_vec(&info)
                    .map_err(|e| RpcError::new(RpcErrorKind::Other, e.to_string()))?;
                Ok(VideoPartBytes {
                    name: "info.json".to_owned(),
                    mime: "application/json".to_owned(),
                    bytes,
                })
            }
            VideoPart::Poster => {
                let mut guard = entry.lock().await;
                if let Some(poster) = &guard.poster {
                    return Ok(VideoPartBytes {
                        name: "poster.jpg".to_owned(),
                        mime: "image/jpeg".to_owned(),
                        bytes: poster.clone(),
                    });
                }
                let Some(tools) = tools() else {
                    return Err(RpcError::new(
                        RpcErrorKind::NoPreview,
                        "ffmpeg isn't installed on that device",
                    ));
                };
                let _permit = permits
                    .acquire_owned()
                    .await
                    .map_err(|_| RpcError::new(RpcErrorKind::Other, "encoder stopped"))?;
                let poster_tmp = guard
                    .dir
                    .join(format!("poster-{:x}.jpg", rand::random::<u64>()));
                let poster_final = guard.dir.join("poster.jpg");
                let seek = (guard.info.duration * 0.1).clamp(0.0, 1.0);
                let mut cmd = Command::new(&tools.ffmpeg);
                cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
                    .args(["-ss", &format!("{seek:.3}")])
                    .arg("-i")
                    .arg(&guard.input)
                    .args([
                        "-frames:v",
                        "1",
                        "-vf",
                        "scale='min(1280,iw)':-2",
                        "-q:v",
                        "4",
                    ])
                    .arg(&poster_tmp);
                let output = answer_within(POSTER_TIMEOUT, cmd)
                    .await
                    .and_then(Result::ok);
                let bytes = if output.is_some_and(|o| o.status.success()) {
                    let tmp = poster_tmp.clone();
                    let dst = poster_final.clone();
                    meh_telemetry::blocking(move || {
                        let bytes = fs::read(&tmp)?;
                        let _ = fs::rename(&tmp, &dst);
                        let _ = fs::remove_file(&tmp);
                        Ok::<_, std::io::Error>(bytes)
                    })
                    .await
                    .ok()
                    .and_then(Result::ok)
                } else {
                    let _ = tokio::fs::remove_file(&poster_tmp).await;
                    None
                };
                let Some(bytes) = bytes.filter(|b| !b.is_empty()) else {
                    return Err(RpcError::new(
                        RpcErrorKind::NoPreview,
                        "couldn't extract a preview frame",
                    ));
                };
                guard.approx_bytes = guard.approx_bytes.saturating_add(bytes.len() as u64);
                guard.poster = Some(bytes.clone());
                Ok(VideoPartBytes {
                    name: "poster.jpg".to_owned(),
                    mime: "image/jpeg".to_owned(),
                    bytes,
                })
            }
            VideoPart::Master => {
                let info = entry.lock().await.info.clone();
                if info.mode != "hls" || info.variants.is_empty() {
                    return Err(RpcError::new(
                        RpcErrorKind::NoPreview,
                        "adaptive streaming isn't available for this video",
                    ));
                }
                let playlist = render_master_playlist(&info.variants);
                Ok(VideoPartBytes {
                    name: "master.m3u8".to_owned(),
                    mime: "application/vnd.apple.mpegurl".to_owned(),
                    bytes: playlist.into_bytes(),
                })
            }
            VideoPart::Playlist { rung } => {
                let (job, duration, _) = start_or_get_rung(&entry, &rung, permits).await?;
                let real = job.dir.join("index.m3u8");
                if matches!(*job.state.borrow(), JobState::Done)
                    && let Ok(bytes) = tokio::fs::read(&real).await
                {
                    return Ok(VideoPartBytes {
                        name: "index.m3u8".to_owned(),
                        mime: "application/vnd.apple.mpegurl".to_owned(),
                        bytes,
                    });
                }
                let _ = wait_for_file(&job, "init.mp4").await?;
                let bytes = if matches!(*job.state.borrow(), JobState::Done) {
                    tokio::fs::read(&real)
                        .await
                        .unwrap_or_else(|_| render_vod_playlist(duration).into_bytes())
                } else {
                    render_vod_playlist(duration).into_bytes()
                };
                Ok(VideoPartBytes {
                    name: "index.m3u8".to_owned(),
                    mime: "application/vnd.apple.mpegurl".to_owned(),
                    bytes,
                })
            }
            VideoPart::Init { rung } => {
                let (job, _, _) = start_or_get_rung(&entry, &rung, permits).await?;
                let bytes = wait_for_file(&job, "init.mp4").await?;
                Ok(VideoPartBytes {
                    name: "init.mp4".to_owned(),
                    mime: "video/mp4".to_owned(),
                    bytes,
                })
            }
            VideoPart::Segment { rung, index } => {
                let (job, _, segments) = start_or_get_rung(&entry, &rung, permits).await?;
                if index >= segments {
                    return Err(RpcError::new(
                        RpcErrorKind::Gone,
                        format!("seg-{index}.m4s isn't there"),
                    ));
                }
                let name = format!("seg-{index}.m4s");
                let bytes = wait_for_file(&job, &name).await?;
                Ok(VideoPartBytes {
                    name,
                    mime: "video/iso.segment".to_owned(),
                    bytes,
                })
            }
        }
    }

    async fn get_or_init(
        &self,
        key: &str,
        source: SourceInput,
        size: u64,
        mime: String,
    ) -> Result<Arc<tokio::sync::Mutex<CachedVideo>>, RpcError> {
        let (existing, evicted) = {
            let mut inner = self.0.lock().unwrap();
            let found = inner.entries.get(key).cloned();
            let evicted = if found.is_some() {
                Self::evict_idle(&mut inner, key)
            } else {
                vec![]
            };
            (found, evicted)
        };
        remove_dirs_async(evicted).await;
        if let Some(entry) = existing {
            return Ok(entry);
        }

        let dir = {
            let mut inner = self.0.lock().unwrap();
            let root = Self::ensure_root(&mut inner)?;
            root.join(icons::sum_of(key.as_bytes()))
        };
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|e| RpcError::new(RpcErrorKind::Other, e.to_string()))?;

        let (input_path, stored_bytes) = match source {
            SourceInput::Path {
                path,
                copy_into_cache: false,
            } => (path, 0_u64),
            SourceInput::Path {
                path,
                copy_into_cache: true,
            } => {
                let kept = dir.join("source.bin");
                let tmp = dir.join(format!("source-{:x}.tmp", rand::random::<u64>()));
                let dst = kept.clone();
                let copied = meh_telemetry::blocking(move || {
                    if !dst.is_file() {
                        if fs::hard_link(&path, &tmp).is_err() {
                            fs::copy(&path, &tmp)?;
                        }
                        let _ = fs::rename(&tmp, &dst);
                        let _ = fs::remove_file(&tmp);
                    }
                    Ok::<_, std::io::Error>(dst.metadata().map(|m| m.len()).unwrap_or(0))
                })
                .await
                .map_err(|e| RpcError::new(RpcErrorKind::Other, e.to_string()))?
                .map_err(|e| RpcError::new(RpcErrorKind::Other, e.to_string()))?;
                (kept, copied)
            }
            SourceInput::Bytes(data) => {
                let kept = dir.join("source.bin");
                let tmp = dir.join(format!("source-{:x}.tmp", rand::random::<u64>()));
                let dst = kept.clone();
                let len = data.len() as u64;
                meh_telemetry::blocking(move || {
                    if !dst.is_file() {
                        fs::write(&tmp, &data)?;
                        let _ = fs::rename(&tmp, &dst);
                        let _ = fs::remove_file(&tmp);
                    }
                    Ok::<_, std::io::Error>(())
                })
                .await
                .map_err(|e| RpcError::new(RpcErrorKind::Other, e.to_string()))?
                .map_err(|e| RpcError::new(RpcErrorKind::Other, e.to_string()))?;
                (kept, len)
            }
        };

        let probed = match tools() {
            Some(tools) => run_ffprobe(&tools.ffprobe, &input_path).await,
            None => None,
        };
        let info = match probed {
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
                }
            }
            None => VideoInfo {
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
            },
        };

        let entry = Arc::new(tokio::sync::Mutex::new(CachedVideo {
            dir,
            input: input_path,
            info,
            poster: None,
            jobs: HashMap::new(),
            approx_bytes: stored_bytes,
        }));

        let (entry, evicted) = {
            let mut inner = self.0.lock().unwrap();
            let entry = inner
                .entries
                .entry(key.to_owned())
                .or_insert_with(|| entry)
                .clone();
            let evicted = Self::evict_idle(&mut inner, key);
            (entry, evicted)
        };
        remove_dirs_async(evicted).await;
        Ok(entry)
    }
}

async fn remove_dirs_async(dirs: Vec<PathBuf>) {
    if dirs.is_empty() {
        return;
    }
    let _ = meh_telemetry::blocking(move || {
        for dir in dirs {
            let _ = fs::remove_dir_all(dir);
        }
    })
    .await;
}

async fn start_or_get_rung(
    entry: &Arc<tokio::sync::Mutex<CachedVideo>>,
    rung_id: &str,
    permits: Arc<Semaphore>,
) -> Result<(Arc<RungJob>, f64, u32), RpcError> {
    let mut guard = entry.lock().await;
    let duration = guard.info.duration;
    let segments = guard.info.segments;
    if let Some(job) = guard.jobs.get(rung_id)
        && !matches!(*job.state.borrow(), JobState::Failed(_))
    {
        return Ok((job.clone(), duration, segments));
    }
    let Some(rung) = guard
        .info
        .variants
        .iter()
        .find(|r| r.id == rung_id)
        .cloned()
    else {
        return Err(RpcError::new(
            RpcErrorKind::Gone,
            format!("unknown video quality {rung_id}"),
        ));
    };
    let Some(tools) = tools() else {
        return Err(RpcError::new(
            RpcErrorKind::NoPreview,
            "ffmpeg isn't installed on that device",
        ));
    };
    let dir = guard.dir.join("v").join(&rung.id);
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| RpcError::new(RpcErrorKind::Other, e.to_string()))?;
    let est_rung_bytes = ((rung.bandwidth as f64 / 8.0) * duration.max(1.0)) as u64;
    guard.approx_bytes = guard.approx_bytes.saturating_add(est_rung_bytes);
    let input = guard.input.clone();
    let has_audio = guard.info.has_audio;
    let ffmpeg = tools.ffmpeg.clone();
    let (tx, rx) = watch::channel(JobState::Running);
    let out_dir = dir.clone();
    let task = tokio::spawn(async move {
        let Ok(_permit) = permits.acquire_owned().await else {
            let _ = tx.send(JobState::Failed("video encoder stopped".into()));
            return;
        };
        let mut cmd = Command::new(&ffmpeg);
        cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
            .arg("-i")
            .arg(&input)
            .args(["-map", "0:v:0"]);
        if has_audio {
            cmd.args(["-map", "0:a:0?"]);
        }
        let maxrate = (rung.video_bps * 12) / 10;
        let bufsize = rung.video_bps * 2;
        cmd.args([
            "-vf",
            &format!("scale={}:{}", rung.width, rung.height),
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-pix_fmt",
            "yuv420p",
            "-profile:v",
            rung.profile,
            "-level:v",
            rung.level,
            "-b:v",
            &rung.video_bps.to_string(),
            "-maxrate",
            &maxrate.to_string(),
            "-bufsize",
            &bufsize.to_string(),
            "-sc_threshold",
            "0",
            "-force_key_frames",
            &format!("expr:gte(t,n_forced*{SEGMENT_SECS})"),
        ]);
        if has_audio {
            cmd.args([
                "-c:a",
                "aac",
                "-b:a",
                &rung.audio_bps.to_string(),
                "-ac",
                "2",
            ]);
        } else {
            cmd.arg("-an");
        }
        let seg_pattern = out_dir.join("seg-%d.m4s");
        let playlist = out_dir.join("index.m3u8");
        cmd.args([
            "-f",
            "hls",
            "-hls_time",
            &SEGMENT_SECS.to_string(),
            "-hls_playlist_type",
            "vod",
            "-hls_segment_type",
            "fmp4",
            "-hls_flags",
            "independent_segments+temp_file",
            "-hls_fmp4_init_filename",
            "init.mp4",
            "-hls_segment_filename",
        ])
        .arg(&seg_pattern)
        .arg(&playlist);
        match answer_within(ENCODE_TIMEOUT, cmd).await {
            Some(Ok(out)) if out.status.success() => {
                let _ = tx.send(JobState::Done);
            }
            Some(Ok(out)) => {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                let why = if stderr.is_empty() {
                    format!("ffmpeg exited with {}", out.status)
                } else {
                    stderr
                };
                let _ = tx.send(JobState::Failed(why));
            }
            Some(Err(err)) => {
                let _ = tx.send(JobState::Failed(err.to_string()));
            }
            None => {
                let _ = tx.send(JobState::Failed("ffmpeg timed out".to_owned()));
            }
        }
    });
    let job = Arc::new(RungJob {
        dir,
        state: rx,
        _task: task,
    });
    guard.jobs.insert(rung_id.to_owned(), job.clone());
    Ok((job, duration, segments))
}

async fn wait_for_file(job: &RungJob, file_name: &str) -> Result<Vec<u8>, RpcError> {
    let path = job.dir.join(file_name);
    let deadline = Instant::now() + SEGMENT_WAIT_TIMEOUT;
    let mut state_rx = job.state.clone();
    loop {
        if let Ok(meta) = tokio::fs::metadata(&path).await
            && meta.len() > 0
            && let Ok(bytes) = tokio::fs::read(&path).await
            && !bytes.is_empty()
        {
            return Ok(bytes);
        }
        let state = state_rx.borrow().clone();
        match state {
            JobState::Done => {
                return tokio::fs::read(&path)
                    .await
                    .ok()
                    .filter(|b| !b.is_empty())
                    .ok_or_else(|| {
                        RpcError::new(RpcErrorKind::Gone, format!("{file_name} isn't there"))
                    });
            }
            JobState::Failed(why) => {
                return Err(RpcError::new(RpcErrorKind::Other, why));
            }
            JobState::Running => {}
        }
        if Instant::now() >= deadline {
            return Err(RpcError::new(
                RpcErrorKind::TimedOut,
                format!("timed out preparing {file_name}"),
            ));
        }
        tokio::select! {
            _ = state_rx.changed() => {}
            _ = sleep(POLL_INTERVAL) => {}
        }
    }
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

    #[test]
    fn eviction_skips_in_use_entries_and_enforces_byte_budget() {
        let cache = VideoCache::new();
        let mut inner = cache.0.lock().unwrap();
        let root = VideoCache::ensure_root(&mut inner).unwrap();
        let make_entry = |name: &str, bytes: u64| {
            let dir = root.join(name);
            fs::create_dir_all(&dir).unwrap();
            Arc::new(tokio::sync::Mutex::new(CachedVideo {
                dir,
                input: PathBuf::new(),
                info: VideoInfo {
                    mode: "range".into(),
                    duration: 0.0,
                    width: 0,
                    height: 0,
                    has_audio: false,
                    segment_duration: 4.0,
                    segments: 0,
                    variants: vec![],
                    size: bytes,
                    mime: "video/mp4".into(),
                },
                poster: None,
                jobs: HashMap::new(),
                approx_bytes: bytes,
            }))
        };
        let busy = make_entry("busy", 300 * 1024 * 1024);
        let _hold_busy = busy.clone();
        let idle = make_entry("idle", 300 * 1024 * 1024);
        let newest = make_entry("newest", 100 * 1024 * 1024);
        inner.entries.insert("busy".into(), busy);
        inner.order.push_back("busy".into());
        inner.entries.insert("idle".into(), idle);
        inner.order.push_back("idle".into());
        inner.entries.insert("newest".into(), newest);
        inner.order.push_back("newest".into());

        let evicted = VideoCache::evict_idle(&mut inner, "newest");
        assert!(inner.entries.contains_key("busy"));
        assert!(!inner.entries.contains_key("idle"));
        assert_eq!(evicted.len(), 1);
    }
}
