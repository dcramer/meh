use base64::{Engine as _, engine::general_purpose::STANDARD};
use meh_link::api::living_artifacts::{
    ArtifactInspectEvent, ClaimArtifactEval, ClaimArtifactEvalReply, ClientEvalReply,
    EvalLivingArtifactOutcome, MAX_EVAL_RESULT_BYTES, MAX_EVAL_SCREENSHOT_BASE64_BYTES,
    MAX_EVAL_SCREENSHOT_BYTES, ReplyArtifactEval, UpdateArtifactFrame,
};
use meh_proto::id::{DeviceId, LivingArtifactId, ThreadId};
use rand::RngExt as _;
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicU64, Ordering},
};
use tokio::sync::{mpsc, oneshot};

const MAX_FRAMES_PER_ARTIFACT: usize = 32;
const MAX_TOTAL_FRAMES: usize = 512;
const INSPECT_CHANNEL_CAPACITY: usize = 4;
const MAX_SCREENSHOT_DIM: u32 = 1280;
const PNG_SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

fn validate_screenshot_png_base64(encoded: &str) -> Result<(), String> {
    if encoded.len() > MAX_EVAL_SCREENSHOT_BASE64_BYTES {
        return Err(format!(
            "eval screenshot exceeds maximum size of {MAX_EVAL_SCREENSHOT_BASE64_BYTES} bytes"
        ));
    }
    let bytes = STANDARD
        .decode(encoded)
        .map_err(|_| "eval screenshot is not valid base64".to_owned())?;
    if bytes.len() > MAX_EVAL_SCREENSHOT_BYTES {
        return Err(format!(
            "eval screenshot exceeds maximum decoded size of {MAX_EVAL_SCREENSHOT_BYTES} bytes"
        ));
    }
    if bytes.len() < 24 || bytes[..8] != PNG_SIGNATURE || &bytes[12..16] != b"IHDR" {
        return Err("eval screenshot is not a valid PNG image".to_owned());
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    if width == 0 || height == 0 || width > MAX_SCREENSHOT_DIM || height > MAX_SCREENSHOT_DIM {
        return Err(format!(
            "eval screenshot dimensions {width}x{height} exceed {MAX_SCREENSHOT_DIM}px limit"
        ));
    }
    Ok(())
}

static NEXT_CONN_GEN: AtomicU64 = AtomicU64::new(1);

pub struct RegisteredFrame {
    pub conn_gen: u64,
    pub device: DeviceId,
    pub device_name: String,
    pub version: u64,
    pub visible: bool,
    pub thread: Option<ThreadId>,
    pub eval_allowed: bool,
    pub seq: u64,
    pub last_active_ms: u64,
    pub tx: mpsc::Sender<ArtifactInspectEvent>,
    pub pending: Option<PendingEval>,
}

pub struct PendingEval {
    pub eval_id: String,
    pub script: String,
    pub screenshot: bool,
    pub deadline_ms: u64,
    pub caller_sandboxed: bool,
    pub claimed: bool,
    pub claimed_conn_gen: Option<u64>,
    pub reply: oneshot::Sender<EvalLivingArtifactOutcome>,
}

pub struct RegisterFrame {
    pub artifact: LivingArtifactId,
    pub frame_id: String,
    pub device: DeviceId,
    pub device_name: String,
    pub version: u64,
    pub visible: bool,
    pub thread: Option<ThreadId>,
    pub eval_allowed: bool,
    pub seq: u64,
    pub now_ms: u64,
}

pub struct ReserveEval<'a> {
    pub artifact: LivingArtifactId,
    pub caller_thread: ThreadId,
    pub caller_sandboxed: bool,
    pub requested_frame: Option<&'a str>,
    pub current_version: u64,
    pub script: String,
    pub screenshot: bool,
    pub agent_name: Option<String>,
    pub now_ms: u64,
    pub deadline_ms: u64,
}

#[derive(Default)]
pub struct InspectRegistry {
    frames: BTreeMap<(LivingArtifactId, String), RegisteredFrame>,
}

impl InspectRegistry {
    pub fn register(
        &mut self,
        req: RegisterFrame,
    ) -> Result<(u64, mpsc::Receiver<ArtifactInspectEvent>), String> {
        let RegisterFrame {
            artifact,
            frame_id,
            device,
            device_name,
            version,
            visible,
            thread,
            eval_allowed,
            seq,
            now_ms,
        } = req;
        let key = (artifact, frame_id.clone());
        if !self.frames.contains_key(&key) {
            if self.frames.len() >= MAX_TOTAL_FRAMES {
                return Err("too many live artifact inspection sessions".to_owned());
            }
            let per_art = self.frames.keys().filter(|(a, _)| *a == artifact).count();
            if per_art >= MAX_FRAMES_PER_ARTIFACT {
                return Err("too many live frames registered for this artifact".to_owned());
            }
        } else if let Some(prev) = self.frames.get(&key)
            && prev.device != device
        {
            return Err("frame belongs to another device".to_owned());
        }
        let conn_gen = NEXT_CONN_GEN.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel(INSPECT_CHANNEL_CAPACITY);
        let inherited_seq = if let Some(prev) = self.frames.remove(&key) {
            finish_pending_on_drop(frame_id, prev.pending, "frame reconnected");
            prev.seq.max(seq)
        } else {
            seq
        };
        self.frames.insert(
            key,
            RegisteredFrame {
                conn_gen,
                device,
                device_name,
                version,
                visible,
                thread,
                eval_allowed,
                seq: inherited_seq,
                last_active_ms: now_ms,
                tx,
                pending: None,
            },
        );
        Ok((conn_gen, rx))
    }

    pub fn unregister(&mut self, artifact: LivingArtifactId, frame_id: &str, conn_gen: u64) {
        let key = (artifact, frame_id.to_owned());
        let matches = self
            .frames
            .get(&key)
            .is_some_and(|frame| frame.conn_gen == conn_gen);
        if matches && let Some(frame) = self.frames.remove(&key) {
            finish_pending_on_drop(frame_id.to_owned(), frame.pending, "frame disconnected");
        }
    }

    pub fn update(
        &mut self,
        device: DeviceId,
        req: &UpdateArtifactFrame,
        now_ms: u64,
    ) -> Result<(), String> {
        let key = (req.artifact, req.frame_id.clone());
        let Some(frame) = self.frames.get_mut(&key) else {
            return Ok(());
        };
        if frame.device != device {
            return Err("frame belongs to another device".to_owned());
        }
        if req.seq <= frame.seq {
            return Ok(());
        }
        frame.seq = req.seq;
        frame.version = req.version;
        frame.visible = req.visible;
        frame.eval_allowed = req.eval_allowed;
        if req.visible {
            frame.last_active_ms = now_ms;
        }
        if !req.eval_allowed {
            if let Some(pending) = frame.pending.take() {
                let outcome = if pending.claimed {
                    EvalLivingArtifactOutcome::Indeterminate {
                        frame_id: req.frame_id.clone(),
                        reason: "stopped by user while script was executing".to_owned(),
                    }
                } else {
                    EvalLivingArtifactOutcome::StoppedByUser {
                        frame_id: req.frame_id.clone(),
                    }
                };
                let _ = pending.reply.send(outcome);
            }
        } else if !req.visible
            && let Some(pending) = frame.pending.take()
        {
            finish_pending_on_drop(req.frame_id.clone(), Some(pending), "frame hidden");
        }
        Ok(())
    }

    pub fn reserve(
        &mut self,
        req: ReserveEval<'_>,
    ) -> Result<
        (String, String, oneshot::Receiver<EvalLivingArtifactOutcome>),
        Box<EvalLivingArtifactOutcome>,
    > {
        let ReserveEval {
            artifact,
            caller_thread,
            caller_sandboxed,
            requested_frame,
            current_version,
            script,
            screenshot,
            agent_name,
            now_ms,
            deadline_ms,
        } = req;
        let chosen_key = if let Some(wanted) = requested_frame {
            let key = (artifact, wanted.to_owned());
            match self.frames.get(&key) {
                None => {
                    return Err(Box::new(EvalLivingArtifactOutcome::NoVisibleFrame {
                        reason: format!("frame '{wanted}' is not connected"),
                    }));
                }
                Some(f) if !f.eval_allowed => {
                    return Err(Box::new(EvalLivingArtifactOutcome::StoppedByUser {
                        frame_id: wanted.to_owned(),
                    }));
                }
                Some(f) if !f.visible => {
                    return Err(Box::new(EvalLivingArtifactOutcome::NoVisibleFrame {
                        reason: format!("frame '{wanted}' is not currently visible"),
                    }));
                }
                Some(f) if f.version != current_version => {
                    return Err(Box::new(EvalLivingArtifactOutcome::FrameOutdated {
                        frame_id: wanted.to_owned(),
                        frame_version: f.version,
                        current_version,
                    }));
                }
                Some(f) if f.pending.is_some() => {
                    return Err(Box::new(EvalLivingArtifactOutcome::Busy {
                        frame_id: wanted.to_owned(),
                    }));
                }
                Some(_) => key,
            }
        } else {
            let mut candidates: Vec<(&(LivingArtifactId, String), &RegisteredFrame)> = self
                .frames
                .iter()
                .filter(|((a, _), _)| *a == artifact)
                .collect();
            candidates.sort_by(|(_, a), (_, b)| {
                let a_same = a.thread == Some(caller_thread);
                let b_same = b.thread == Some(caller_thread);
                b_same
                    .cmp(&a_same)
                    .then_with(|| b.last_active_ms.cmp(&a.last_active_ms))
            });
            let mut picked = None;
            let mut first_outdated = None;
            let mut first_stopped = None;
            let mut first_busy = None;
            for (key, frame) in candidates {
                if !frame.visible {
                    continue;
                }
                if !frame.eval_allowed {
                    first_stopped.get_or_insert_with(|| key.1.clone());
                    continue;
                }
                if frame.version != current_version {
                    first_outdated.get_or_insert_with(|| (key.1.clone(), frame.version));
                    continue;
                }
                if frame.pending.is_some() {
                    first_busy.get_or_insert_with(|| key.1.clone());
                    continue;
                }
                picked = Some(key.clone());
                break;
            }
            if let Some(key) = picked {
                key
            } else if let Some(frame_id) = first_busy {
                return Err(Box::new(EvalLivingArtifactOutcome::Busy { frame_id }));
            } else if let Some((frame_id, frame_version)) = first_outdated {
                return Err(Box::new(EvalLivingArtifactOutcome::FrameOutdated {
                    frame_id,
                    frame_version,
                    current_version,
                }));
            } else if let Some(frame_id) = first_stopped {
                return Err(Box::new(EvalLivingArtifactOutcome::StoppedByUser {
                    frame_id,
                }));
            } else {
                return Err(Box::new(EvalLivingArtifactOutcome::NoVisibleFrame {
                    reason: "artifact is not open and visible on any device; use artifact_read or artifact_check instead".to_owned(),
                }));
            }
        };

        let eval_id = format!("eval-{:016x}", rand::rng().random::<u64>());
        let (tx, rx) = oneshot::channel();
        let frame_id = chosen_key.1.clone();
        let frame = self
            .frames
            .get_mut(&chosen_key)
            .expect("selected frame must exist");
        let remaining_ms = deadline_ms.saturating_sub(now_ms);
        let sent = frame.tx.try_send(ArtifactInspectEvent::EvalPending {
            eval_id: eval_id.clone(),
            deadline_ms,
            remaining_ms,
            agent_name,
        });
        if sent.is_err() {
            return Err(Box::new(EvalLivingArtifactOutcome::NoVisibleFrame {
                reason: "live inspection channel is full or closed".to_owned(),
            }));
        }
        frame.pending = Some(PendingEval {
            eval_id: eval_id.clone(),
            script,
            screenshot,
            deadline_ms,
            caller_sandboxed,
            claimed: false,
            claimed_conn_gen: None,
            reply: tx,
        });
        Ok((frame_id, eval_id, rx))
    }

    pub fn claim(
        &mut self,
        device: DeviceId,
        req: &ClaimArtifactEval,
        current_version: u64,
        sandbox_tainted: bool,
        now_ms: u64,
    ) -> Result<ClaimArtifactEvalReply, String> {
        let key = (req.artifact, req.frame_id.clone());
        let frame = self
            .frames
            .get_mut(&key)
            .ok_or_else(|| "frame is not registered".to_owned())?;
        if frame.device != device {
            return Err("frame belongs to another device".to_owned());
        }
        if !frame.visible || !frame.eval_allowed {
            return Err("frame is not eligible for inspection".to_owned());
        }
        if req.version != current_version {
            return Err("frame version is outdated".to_owned());
        }
        let conn_gen = frame.conn_gen;
        let pending = frame
            .pending
            .as_mut()
            .filter(|p| p.eval_id == req.eval_id)
            .ok_or_else(|| "evaluation request is no longer active".to_owned())?;
        if pending.caller_sandboxed != sandbox_tainted {
            if let Some(p) = frame.pending.take() {
                let _ = p.reply.send(EvalLivingArtifactOutcome::NoVisibleFrame {
                    reason: "artifact sandbox isolation changed before evaluation started"
                        .to_owned(),
                });
            }
            return Err("artifact sandbox eligibility changed".to_owned());
        }
        if pending.claimed {
            return Err("evaluation request was already claimed".to_owned());
        }
        if now_ms >= pending.deadline_ms {
            let expired = frame.pending.take();
            if let Some(p) = expired {
                let _ = p.reply.send(EvalLivingArtifactOutcome::NoVisibleFrame {
                    reason: "frame missed evaluation claim deadline".to_owned(),
                });
            }
            return Err("evaluation deadline expired".to_owned());
        }
        pending.claimed = true;
        pending.claimed_conn_gen = Some(conn_gen);
        Ok(ClaimArtifactEvalReply {
            script: pending.script.clone(),
            screenshot: pending.screenshot,
            deadline_ms: pending.deadline_ms,
            remaining_ms: pending.deadline_ms.saturating_sub(now_ms),
        })
    }

    pub fn reply(&mut self, device: DeviceId, req: ReplyArtifactEval) -> Result<(), String> {
        let key = (req.artifact, req.frame_id.clone());
        let frame = self
            .frames
            .get_mut(&key)
            .ok_or_else(|| "frame is not registered".to_owned())?;
        if frame.device != device {
            return Err("frame belongs to another device".to_owned());
        }
        let conn_gen = frame.conn_gen;
        let matches = frame.pending.as_ref().is_some_and(|p| {
            p.eval_id == req.eval_id && p.claimed && p.claimed_conn_gen == Some(conn_gen)
        });
        if !matches {
            return Ok(());
        }
        let Some(pending) = frame.pending.take() else {
            return Ok(());
        };
        let device_name = frame.device_name.clone();
        let outcome = match req.reply {
            ClientEvalReply::Ok {
                value,
                screenshot_png_base64,
            } => {
                let bytes = serde_json::to_string(&value).unwrap_or_default().len();
                let screenshot_png_base64 = if pending.screenshot {
                    screenshot_png_base64.filter(|s| !s.is_empty())
                } else {
                    None
                };
                if bytes > MAX_EVAL_RESULT_BYTES {
                    EvalLivingArtifactOutcome::Error {
                        frame_id: req.frame_id,
                        device_name,
                        message: format!(
                            "eval result exceeds maximum size of {MAX_EVAL_RESULT_BYTES} bytes"
                        ),
                    }
                } else if pending.screenshot {
                    match screenshot_png_base64 {
                        None => EvalLivingArtifactOutcome::Error {
                            frame_id: req.frame_id,
                            device_name,
                            message: "Connected client did not return a screenshot (update the meh app on that device to support live artifact screenshots)".to_owned(),
                        },
                        Some(encoded) => match validate_screenshot_png_base64(&encoded) {
                            Ok(()) => EvalLivingArtifactOutcome::Ok {
                                frame_id: req.frame_id,
                                device_name,
                                value,
                                screenshot_png_base64: Some(encoded),
                            },
                            Err(message) => EvalLivingArtifactOutcome::Error {
                                frame_id: req.frame_id,
                                device_name,
                                message,
                            },
                        },
                    }
                } else {
                    EvalLivingArtifactOutcome::Ok {
                        frame_id: req.frame_id,
                        device_name,
                        value,
                        screenshot_png_base64: None,
                    }
                }
            }
            ClientEvalReply::Error { message } => EvalLivingArtifactOutcome::Error {
                frame_id: req.frame_id,
                device_name,
                message: message.chars().take(4096).collect(),
            },
            ClientEvalReply::Indeterminate { reason } => EvalLivingArtifactOutcome::Indeterminate {
                frame_id: req.frame_id,
                reason: reason.chars().take(512).collect(),
            },
            ClientEvalReply::StoppedByUser => {
                if pending.claimed {
                    EvalLivingArtifactOutcome::Indeterminate {
                        frame_id: req.frame_id,
                        reason: "stopped by user while script was executing".to_owned(),
                    }
                } else {
                    EvalLivingArtifactOutcome::StoppedByUser {
                        frame_id: req.frame_id,
                    }
                }
            }
        };
        let _ = pending.reply.send(outcome);
        Ok(())
    }

    pub fn timeout(
        &mut self,
        artifact: LivingArtifactId,
        frame_id: &str,
        eval_id: &str,
    ) -> EvalLivingArtifactOutcome {
        let key = (artifact, frame_id.to_owned());
        if let Some(frame) = self.frames.get_mut(&key)
            && frame.pending.as_ref().is_some_and(|p| p.eval_id == eval_id)
            && let Some(pending) = frame.pending.take()
        {
            return if pending.claimed {
                EvalLivingArtifactOutcome::Indeterminate {
                    frame_id: frame_id.to_owned(),
                    reason: "timed out after script began executing in the open frame".to_owned(),
                }
            } else {
                EvalLivingArtifactOutcome::NoVisibleFrame {
                    reason: "open frame did not claim the evaluation before timeout".to_owned(),
                }
            };
        }
        EvalLivingArtifactOutcome::Indeterminate {
            frame_id: frame_id.to_owned(),
            reason: "evaluation timed out".to_owned(),
        }
    }

    pub fn invalidate_artifact(&mut self, artifact: LivingArtifactId, reason: &str) {
        let keys: Vec<(LivingArtifactId, String)> = self
            .frames
            .keys()
            .filter(|(a, _)| *a == artifact)
            .cloned()
            .collect();
        for key in keys {
            if let Some(frame) = self.frames.get_mut(&key) {
                finish_pending_on_drop(key.1, frame.pending.take(), reason);
            }
        }
    }

    pub fn remove_artifact(&mut self, artifact: LivingArtifactId, reason: &str) {
        let keys: Vec<(LivingArtifactId, String)> = self
            .frames
            .keys()
            .filter(|(a, _)| *a == artifact)
            .cloned()
            .collect();
        for key in keys {
            if let Some(mut frame) = self.frames.remove(&key) {
                finish_pending_on_drop(key.1, frame.pending.take(), reason);
            }
        }
    }
}

fn finish_pending_on_drop(frame_id: String, pending: Option<PendingEval>, reason: &str) {
    let Some(pending) = pending else {
        return;
    };
    let outcome = if pending.claimed {
        EvalLivingArtifactOutcome::Indeterminate {
            frame_id,
            reason: format!("{reason} while script was executing"),
        }
    } else {
        EvalLivingArtifactOutcome::NoVisibleFrame {
            reason: format!("{reason} before script started"),
        }
    };
    let _ = pending.reply.send(outcome);
}
