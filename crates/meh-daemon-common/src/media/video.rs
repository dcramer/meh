use crate::{temp_dir::TempDir, timed_command::answer_within};
use meh_cards::video::{
    Probed, SEGMENT_SECS, VideoInfo, info_from_probe, parse_ffprobe, render_master_playlist,
    render_vod_playlist,
};
use meh_link::{
    api::files::VideoPart,
    icons,
    rpc::{RpcError, RpcErrorKind},
};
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

const MAX_CACHED_VIDEOS: usize = 8;
const MAX_CACHE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_CONCURRENT_ENCODES: usize = 2;
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const POSTER_TIMEOUT: Duration = Duration::from_secs(12);
const ENCODE_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const SEGMENT_WAIT_TIMEOUT: Duration = Duration::from_secs(15);
const POLL_INTERVAL: Duration = Duration::from_millis(50);

pub struct StreamPart {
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
pub struct VideoStreams(Arc<Mutex<Inner>>);

impl Default for VideoStreams {
    fn default() -> Self {
        Self::new()
    }
}

impl VideoStreams {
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
    ) -> Result<StreamPart, RpcError> {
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
    ) -> Result<StreamPart, RpcError> {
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
    ) -> Result<StreamPart, RpcError> {
        let entry = self.get_or_init(&key, source, size, mime).await?;
        let permits = self.0.lock().unwrap().encode_permits.clone();
        match part {
            VideoPart::Info => {
                let info = entry.lock().await.info.clone();
                let bytes = serde_json::to_vec(&info)
                    .map_err(|e| RpcError::new(RpcErrorKind::Other, e.to_string()))?;
                Ok(StreamPart {
                    name: "info.json".to_owned(),
                    mime: "application/json".to_owned(),
                    bytes,
                })
            }
            VideoPart::Poster => {
                let mut guard = entry.lock().await;
                if let Some(poster) = &guard.poster {
                    return Ok(StreamPart {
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
                Ok(StreamPart {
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
                Ok(StreamPart {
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
                    return Ok(StreamPart {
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
                Ok(StreamPart {
                    name: "index.m3u8".to_owned(),
                    mime: "application/vnd.apple.mpegurl".to_owned(),
                    bytes,
                })
            }
            VideoPart::Init { rung } => {
                let (job, _, _) = start_or_get_rung(&entry, &rung, permits).await?;
                let bytes = wait_for_file(&job, "init.mp4").await?;
                Ok(StreamPart {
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
                Ok(StreamPart {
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
        let info = info_from_probe(probed, size, mime);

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
    fn eviction_skips_in_use_entries_and_enforces_byte_budget() {
        let cache = VideoStreams::new();
        let mut inner = cache.0.lock().unwrap();
        let root = VideoStreams::ensure_root(&mut inner).unwrap();
        let make_entry = |name: &str, bytes: u64| {
            let dir = root.join(name);
            fs::create_dir_all(&dir).unwrap();
            Arc::new(tokio::sync::Mutex::new(CachedVideo {
                dir,
                input: PathBuf::new(),
                info: info_from_probe(None, bytes, "video/mp4".into()),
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

        let evicted = VideoStreams::evict_idle(&mut inner, "newest");
        assert!(inner.entries.contains_key("busy"));
        assert!(!inner.entries.contains_key("idle"));
        assert_eq!(evicted.len(), 1);
    }
}
