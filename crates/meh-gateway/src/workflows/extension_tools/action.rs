use super::host::{
    ApprovedToolHost, ArtifactSnapshot, OFFICIAL_PUBLIC_ARTIFACTS_HOST, host_is_idempotent,
};
use crate::{
    Keep, Result, Step, View,
    components::{artifacts, extensions, permissions::is_subthread},
    now_ms,
    shared::permissions::{
        Approval, GuardedAction, Look, Moot, Outcome, Prompt, ToolReceiptStatus, asker,
        load_tool_receipt, save_tool_receipt_done, save_tool_receipt_may_have_worked,
    },
    workflows::{
        for_agents::may_access_existing_artifact,
        views::render::{in_turn, turns},
    },
};
use meh_extensions::{Artifact, Extension, ToolPromptHint};
use meh_link::{
    api::{
        Scope,
        permissions::{Asked, ICONS, Line, Question, QuestionTone},
    },
    rpc::RpcError,
    text_sanitize::on_one_line,
};
use meh_proto::{
    extension::{ExtensionId, ToolApproval, ToolTarget, ours_in},
    id::{ArtifactId, DeviceId, ThreadId},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc};

const MAX_QUOTED_NAME: usize = 72;
const MAX_HINT_TITLE: usize = 140;
const MAX_HINT_TEXT: usize = 320;
const MAX_HINT_CAUTION: usize = 360;
const MAX_HINT_BUTTON: usize = 48;
const MAX_HINT_SAYS: usize = 120;
const MAX_HINT_FACTS: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactPin {
    pub artifact_id: ArtifactId,
    pub pinned_version: u64,
    #[serde(default)]
    pub include_state: bool,
    #[serde(default)]
    pub had_active_note: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExtensionToolAction {
    pub extension: ExtensionId,
    pub extension_mark: String,
    pub tool: String,
    pub thread: ThreadId,
    pub worker: DeviceId,
    #[serde(default)]
    pub arguments: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_artifact: Option<ArtifactPin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_hint: Option<ToolPromptHint>,
    pub idempotency_key: String,
}

pub enum ToolPrepared {
    Done(Outcome),
    Gone(String),
}

impl ExtensionToolAction {
    pub fn same_target_slot(&self, other: &Self) -> bool {
        self.extension == other.extension
            && self.tool == other.tool
            && self.target_artifact.as_ref().map(|a| a.artifact_id)
                == other.target_artifact.as_ref().map(|a| a.artifact_id)
    }

    pub fn pinned_target_artifact(&self) -> Option<ArtifactId> {
        self.target_artifact.as_ref().map(|a| a.artifact_id)
    }
}

pub fn quote_one_line_capped(raw: &str, max_chars: usize) -> String {
    let cleaned = on_one_line(raw).replace('"', "'");
    let trimmed = cleaned.trim();
    let count = trimmed.chars().count();
    let capped = if count > max_chars {
        let head: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{}…", head.trim_end())
    } else if trimmed.is_empty() {
        "Untitled".to_owned()
    } else {
        trimmed.to_owned()
    };
    format!("\"{capped}\"")
}

fn sanitize_cap(raw: &str, max_chars: usize) -> String {
    let cleaned = on_one_line(raw);
    let trimmed = cleaned.trim();
    if trimmed.chars().count() > max_chars {
        let head: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{}…", head.trim_end())
    } else {
        trimmed.to_owned()
    }
}

fn safe_icon(icon: Option<&str>, fallback: &str) -> String {
    match icon {
        Some(name) if ICONS.contains(&name) => name.to_owned(),
        Some("trash-2") => "trash".to_owned(),
        _ => fallback.to_owned(),
    }
}

fn parse_tone(tone: Option<&str>) -> Option<QuestionTone> {
    match tone {
        Some("plain") => Some(QuestionTone::Plain),
        Some("caution") => Some(QuestionTone::Caution),
        Some("danger") => Some(QuestionTone::Danger),
        _ => None,
    }
}

pub fn ensure_safe_outcome_text(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "Completed.".to_owned();
    }
    let last_token = trimmed.split_whitespace().last().unwrap_or_default();
    if last_token.starts_with("http://") || last_token.starts_with("https://") {
        format!("{trimmed} (done).")
    } else {
        trimmed.to_owned()
    }
}

fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else {
        let kb = bytes.div_ceil(1024);
        if kb < 1024 {
            format!("{kb} KB")
        } else {
            format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
        }
    }
}

fn scope_label(scope: meh_proto::artifact::ArtifactScope) -> &'static str {
    match scope {
        meh_proto::artifact::ArtifactScope::Thread(_) => "Thread",
        meh_proto::artifact::ArtifactScope::Space(_) => "Space",
        meh_proto::artifact::ArtifactScope::Project(_) => "Project",
        meh_proto::artifact::ArtifactScope::Global => "Global",
    }
}

fn active_saved_link(
    saved: Option<&Value>,
    host: Option<&str>,
    now: u64,
) -> Option<(String, u64, String)> {
    let obj = saved?.as_object()?;
    let saved_host = obj.get("host")?.as_str()?;
    if let Some(expected) = host
        && saved_host != expected
    {
        return None;
    }
    let token = obj.get("token")?.as_str()?.to_owned();
    let url = obj.get("url")?.as_str()?.to_owned();
    let published_version = obj.get("published_version")?.as_u64()?;
    let expires_at_ms = obj.get("expires_at_ms")?.as_u64()?;
    if expires_at_ms <= now {
        return None;
    }
    Some((token, published_version, url))
}

fn strip_scheme(url: &str) -> &str {
    url.strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url)
}

impl GuardedAction for ExtensionToolAction {
    const NAME: &'static str = "extension_tool";
    const SCOPES: &'static [Scope] = &[Scope::Operate];
    const RECHECK_ON_APPLY: bool = false;
    type Prepared = ToolPrepared;

    fn subject(&self) -> String {
        format!("{}:{}", self.extension, self.tool)
    }

    fn is_same(&self, other: &Self) -> bool {
        self.extension == other.extension
            && self.extension_mark == other.extension_mark
            && self.tool == other.tool
            && self.thread == other.thread
            && self.arguments == other.arguments
            && self.target_artifact == other.target_artifact
    }

    fn prepared_moot(ready: &Self::Prepared) -> Option<Moot> {
        match ready {
            ToolPrepared::Done(_) => None,
            ToolPrepared::Gone(why) => Some(Moot::Gone(why.clone())),
        }
    }

    fn prompt(&self, view: &View) -> Result<std::result::Result<Prompt, Moot>> {
        if let Some(receipt) = view.read(|db| load_tool_receipt(db, &self.idempotency_key))? {
            match receipt.status {
                ToolReceiptStatus::Done => {
                    let says = receipt
                        .result_text
                        .unwrap_or_else(|| "Completed.".to_owned());
                    return Ok(Err(Moot::Done(Outcome {
                        says,
                        renews_agent: false,
                        awaits: None,
                    })));
                }
                ToolReceiptStatus::MayHaveWorked => {
                    let why = receipt.result_text.unwrap_or_else(|| {
                        "It may have already run before meh stopped.".to_owned()
                    });
                    return Ok(Err(Moot::Gone(why)));
                }
                ToolReceiptStatus::Started => {
                    let host = receipt
                        .host
                        .as_deref()
                        .unwrap_or(OFFICIAL_PUBLIC_ARTIFACTS_HOST);
                    let is_live_update = self.target_artifact.as_ref().is_some_and(|pin| {
                        pin.had_active_note
                            && view
                                .read(|db| {
                                    Ok(artifacts::load_extension_note(
                                        db,
                                        pin.artifact_id,
                                        self.extension.as_str(),
                                    )
                                    .ok()
                                    .flatten())
                                })
                                .ok()
                                .flatten()
                                .is_some_and(|note| {
                                    active_saved_link(Some(&note), Some(host), now_ms()).is_some()
                                })
                    });
                    let host_ok = host == OFFICIAL_PUBLIC_ARTIFACTS_HOST
                        || view
                            .read(|db| {
                                crate::shared::permissions::host_supports_idempotency(db, host)
                            })
                            .unwrap_or(false);
                    if !is_live_update && !host_ok {
                        let why = format!(
                            "It may have published to {host} — meh stopped after the upload started and {host} hasn't confirmed idempotent retries. Check {host} before trying again."
                        );
                        return Ok(Err(Moot::Gone(why)));
                    }
                }
            }
        }

        let state = &view.index().state;
        let ext_id = self.extension.as_str();
        let Some(kept) = state.extensions.get(ext_id) else {
            return Ok(Err(Moot::Gone("that extension was removed".to_owned())));
        };
        if !state.has_on(ext_id) {
            return Ok(Err(Moot::Gone("that extension is turned off".to_owned())));
        }
        if kept.mark != self.extension_mark {
            return Ok(Err(Moot::Gone(
                "that extension changed since the request was made".to_owned(),
            )));
        }
        let Ok(ours) = ours_in(&kept.manifest) else {
            return Ok(Err(Moot::Gone("that extension can't be read".to_owned())));
        };
        let Some(tool_def) = ours.tools.iter().find(|t| t.name == self.tool) else {
            return Ok(Err(Moot::Gone(
                "that tool is no longer available".to_owned(),
            )));
        };
        if tool_def.approval != ToolApproval::Always {
            return Ok(Err(Moot::Gone(
                "that tool's approval setting changed".to_owned(),
            )));
        }

        let Some(listed) = view.index().threads.get(&self.thread) else {
            return Ok(Err(Moot::Gone("that thread is gone".to_owned())));
        };
        if listed.summary.archived.is_some() {
            return Ok(Err(Moot::Gone("that thread is archived".to_owned())));
        }
        if listed.is_hidden_automation() {
            return Ok(Err(Moot::Gone(
                "an unattended automation run cannot run this tool".to_owned(),
            )));
        }
        if is_subthread(view, self.thread)? {
            return Ok(Err(Moot::Gone(
                "a subthread cannot request permission for this tool".to_owned(),
            )));
        }
        if listed.summary.is_sandboxed {
            return Ok(Err(Moot::Gone(
                "sandboxed threads can't run gated external actions".to_owned(),
            )));
        }
        if !state.uses(listed.target, ext_id) {
            return Ok(Err(Moot::Gone(
                "that extension isn't enabled in this thread".to_owned(),
            )));
        }

        let ext_name = state.extension_name(ext_id);
        let hosts = kept.hosts();
        let primary_host = hosts.first().cloned();
        let now = now_ms();

        if let Some(pin) = &self.target_artifact {
            if tool_def.target != Some(ToolTarget::Artifact) {
                return Ok(Err(Moot::Gone(
                    "that tool no longer targets artifacts".to_owned(),
                )));
            }
            if may_access_existing_artifact(view.index(), self.worker, self.thread, pin.artifact_id)
                .is_err()
            {
                return Ok(Err(Moot::Gone(
                    "this thread can no longer access that artifact".to_owned(),
                )));
            }
            let Some((summary, version, live_state_rev, live_state_bytes, saved_note)) = view
                .read(|db| {
                    let Ok(summary) = artifacts::load_summary(db, pin.artifact_id) else {
                        return Ok(None);
                    };
                    let Ok(version) =
                        artifacts::load_version(db, pin.artifact_id, summary.latest_version)
                    else {
                        return Ok(None);
                    };
                    let Ok((rev, _, state_val)) = artifacts::load_state(db, pin.artifact_id) else {
                        return Ok(None);
                    };
                    let state_bytes = serde_json::to_vec(&state_val)
                        .map(|v| v.len() as u64)
                        .unwrap_or(0);
                    let saved =
                        artifacts::load_extension_note(db, pin.artifact_id, ext_id).unwrap_or(None);
                    Ok(Some((summary, version, rev, state_bytes, saved)))
                })?
            else {
                return Ok(Err(Moot::Gone("that artifact no longer exists".to_owned())));
            };

            if summary.archived_at_ms.is_some() {
                return Ok(Err(Moot::Gone("that artifact is archived".to_owned())));
            }
            if summary.is_sandboxed {
                return Ok(Err(Moot::Gone(
                    "sandboxed artifacts can't be published or shared externally".to_owned(),
                )));
            }
            if summary.latest_version != pin.pinned_version {
                return Ok(Err(Moot::Gone(format!(
                    "artifact changed to v{} (was v{})",
                    summary.latest_version, pin.pinned_version
                ))));
            }

            let active_link = active_saved_link(saved_note.as_ref(), primary_host.as_deref(), now);
            let has_active_link = active_link.is_some();
            let note_flipped = pin.had_active_note && !has_active_link;

            let quoted_name = quote_one_line_capped(&summary.name, MAX_QUOTED_NAME);
            let plain_name = sanitize_cap(&summary.name, MAX_QUOTED_NAME);
            let file_count = version.files.len();
            let total_bytes: u64 = version.files.values().map(|m| m.bytes).sum();
            let total_size = format_bytes(total_bytes);
            let files_word = if file_count == 1 { "file" } else { "files" };
            let state_kb = if live_state_bytes == 0 {
                "0 B".to_owned()
            } else {
                format_bytes(live_state_bytes)
            };
            let scope_word = scope_label(summary.scope);
            let host_display = primary_host.as_deref().unwrap_or("configured host");

            let hint = self.prompt_hint.as_ref().filter(|_| !note_flipped);
            let version_label = format!("v{}", summary.latest_version);
            let rev_label = live_state_rev.to_string();
            let expand = |s: &str| {
                expand_tokens(
                    s,
                    &[
                        ("{name}", quoted_name.as_str()),
                        ("{version}", version_label.as_str()),
                        ("{state_rev}", rev_label.as_str()),
                        ("{state_kb}", state_kb.as_str()),
                        ("{host}", host_display),
                    ],
                )
            };

            let (
                title,
                text,
                caution,
                button,
                badge_icon,
                tone,
                card_says,
                doing,
                done,
                declined,
                facts,
            ) = if let Some((_token, prev_ver, url)) = &active_link {
                let title = hint
                    .and_then(|h| h.title.as_deref())
                    .map(|s| sanitize_cap(&expand(s), MAX_HINT_TITLE))
                    .unwrap_or_else(|| format!("Update public link for {quoted_name}"));
                let text = hint
                    .and_then(|h| h.text.as_deref())
                    .map(|s| sanitize_cap(&expand(s), MAX_HINT_TEXT))
                    .unwrap_or_else(|| {
                        "Replaces the live public copy in place and resets its 30-day expiry."
                            .to_owned()
                    });
                let default_caution = if pin.include_state {
                    format!(
                        "Everything in v{}’s files and saved state ({state_kb}) immediately replaces the public version at this URL.",
                        summary.latest_version
                    )
                } else {
                    format!(
                        "Everything in v{}’s files immediately replaces the public version at this URL.",
                        summary.latest_version
                    )
                };
                let caution = hint
                    .and_then(|h| h.caution.as_deref())
                    .map(|s| sanitize_cap(&expand(s), MAX_HINT_CAUTION))
                    .unwrap_or(default_caution);
                let button = hint
                    .and_then(|h| h.button.as_deref())
                    .map(|s| sanitize_cap(&expand(s), MAX_HINT_BUTTON))
                    .unwrap_or_else(|| "Update public link".to_owned());
                let badge_icon =
                    safe_icon(hint.and_then(|h| h.badge_icon.as_deref()), "refresh-cw");
                let tone = parse_tone(hint.and_then(|h| h.tone.as_deref()))
                    .unwrap_or(QuestionTone::Caution);
                let card_says = hint
                    .and_then(|h| h.says.as_deref())
                    .map(|s| sanitize_cap(&expand(s), MAX_HINT_SAYS))
                    .unwrap_or_else(|| format!("{ext_name} · Updates existing link"));
                let doing = hint
                    .and_then(|h| h.doing.as_deref())
                    .map(|s| sanitize_cap(&expand(s), MAX_HINT_TITLE))
                    .unwrap_or_else(|| format!("Updating public link for {quoted_name}…"));
                let done = hint
                    .and_then(|h| h.done.as_deref())
                    .map(|s| sanitize_cap(&expand(s), MAX_HINT_TITLE))
                    .unwrap_or_else(|| {
                        format!(
                            "Updated public link for {quoted_name} (v{})",
                            summary.latest_version
                        )
                    });
                let declined = hint
                    .and_then(|h| h.declined.as_deref())
                    .map(|s| sanitize_cap(&expand(s), MAX_HINT_TITLE))
                    .unwrap_or_else(|| format!("Declined — {title}"));
                let ver_words = if *prev_ver != summary.latest_version {
                    format!("v{prev_ver} → v{}", summary.latest_version)
                } else {
                    format!("v{}", summary.latest_version)
                };
                let state_detail = if pin.include_state {
                    format!("saved state included · rev {live_state_rev} ({state_kb})")
                } else {
                    "saved state not included".to_owned()
                };
                let mut facts = vec![
                    Line {
                        icon: "diff".to_owned(),
                        words: ver_words,
                        more: Some(format!(
                            "{file_count} {files_word} ({total_size}) · {state_detail}"
                        )),
                        ..Line::default()
                    },
                    Line {
                        icon: "link".to_owned(),
                        words: strip_scheme(url).to_owned(),
                        more: Some("Same link · expiry resets to 30 days from now".to_owned()),
                        is_mono: true,
                        ..Line::default()
                    },
                ];
                if pin.include_state {
                    facts.insert(
                        1,
                        Line {
                            icon: "database".to_owned(),
                            words: format!(
                                "Saved state snapshot · rev {live_state_rev} ({state_kb})"
                            ),
                            more: Some(
                                "Includes saved state — check for private details".to_owned(),
                            ),
                            ..Line::default()
                        },
                    );
                }
                (
                    title, text, caution, button, badge_icon, tone, card_says, doing, done,
                    declined, facts,
                )
            } else {
                let default_title = if pin.include_state {
                    format!("Publish {quoted_name} with state")
                } else {
                    format!("Publish {quoted_name} publicly")
                };
                let title = hint
                    .and_then(|h| h.title.as_deref())
                    .map(|s| sanitize_cap(&expand(s), MAX_HINT_TITLE))
                    .unwrap_or(default_title);
                let default_text = if pin.include_state {
                    "Publishes this artifact and a snapshot of its saved state for 30 days."
                        .to_owned()
                } else {
                    "Anyone with the link can view this artifact for 30 days.".to_owned()
                };
                let text = hint
                    .and_then(|h| h.text.as_deref())
                    .map(|s| sanitize_cap(&expand(s), MAX_HINT_TEXT))
                    .unwrap_or(default_text);
                let default_caution = if pin.include_state {
                    format!(
                        "Everything in the artifact’s files and its saved state ({state_kb}) becomes public. Live meh workspace queries won’t run on the public copy."
                    )
                } else {
                    "Everything in this artifact’s files becomes public. Check for private data or hardcoded tokens before publishing."
                            .to_owned()
                };
                let caution = hint
                    .and_then(|h| h.caution.as_deref())
                    .map(|s| sanitize_cap(&expand(s), MAX_HINT_CAUTION))
                    .unwrap_or(default_caution);
                let default_button = if pin.include_state {
                    "Publish with state".to_owned()
                } else {
                    "Publish publicly".to_owned()
                };
                let button = hint
                    .and_then(|h| h.button.as_deref())
                    .map(|s| sanitize_cap(&expand(s), MAX_HINT_BUTTON))
                    .unwrap_or(default_button);
                let badge_icon = safe_icon(hint.and_then(|h| h.badge_icon.as_deref()), "globe");
                let tone = parse_tone(hint.and_then(|h| h.tone.as_deref()))
                    .unwrap_or(QuestionTone::Caution);
                let default_says = if pin.include_state {
                    format!("{ext_name} · {host_display} · Includes saved state")
                } else {
                    format!("{ext_name} · {host_display}")
                };
                let card_says = hint
                    .and_then(|h| h.says.as_deref())
                    .map(|s| sanitize_cap(&expand(s), MAX_HINT_SAYS))
                    .unwrap_or(default_says);
                let doing = hint
                    .and_then(|h| h.doing.as_deref())
                    .map(|s| sanitize_cap(&expand(s), MAX_HINT_TITLE))
                    .unwrap_or_else(|| format!("Publishing {quoted_name}…"));
                let done = hint
                    .and_then(|h| h.done.as_deref())
                    .map(|s| sanitize_cap(&expand(s), MAX_HINT_TITLE))
                    .unwrap_or_else(|| {
                        if pin.include_state {
                            format!(
                                "Published {quoted_name} v{} with saved state",
                                summary.latest_version
                            )
                        } else {
                            format!("Published {quoted_name} v{}", summary.latest_version)
                        }
                    });
                let declined = hint
                    .and_then(|h| h.declined.as_deref())
                    .map(|s| sanitize_cap(&expand(s), MAX_HINT_TITLE))
                    .unwrap_or_else(|| format!("Declined — {title}"));
                let mut facts = vec![Line {
                    icon: "layout-dashboard".to_owned(),
                    words: format!("{plain_name} · v{}", summary.latest_version),
                    more: Some(if pin.include_state {
                        format!("{scope_word} artifact · {file_count} {files_word} ({total_size})")
                    } else {
                        format!(
                            "{scope_word} artifact · {file_count} {files_word} ({total_size}) · Saved state not included"
                        )
                    }),
                    ..Line::default()
                }];
                if pin.include_state {
                    facts.push(Line {
                        icon: "database".to_owned(),
                        words: format!("Saved state snapshot · rev {live_state_rev} ({state_kb})"),
                        more: Some("Includes saved state — check for private details".to_owned()),
                        ..Line::default()
                    });
                }
                if let Some(host) = &primary_host {
                    facts.push(Line {
                        icon: "globe".to_owned(),
                        words: host.clone(),
                        more: Some("New public link · expires after 30 days".to_owned()),
                        ..Line::default()
                    });
                }
                (
                    title, text, caution, button, badge_icon, tone, card_says, doing, done,
                    declined, facts,
                )
            };

            let mut facts = facts;
            if let Some(hint) = hint {
                for fact in hint.facts.iter().take(MAX_HINT_FACTS) {
                    let words = sanitize_cap(&expand(&fact.words), MAX_HINT_SAYS);
                    if words.is_empty() {
                        continue;
                    }
                    let more = fact
                        .more
                        .as_deref()
                        .map(|m| sanitize_cap(&expand(m), MAX_HINT_TEXT))
                        .filter(|m| !m.is_empty());
                    facts.push(Line {
                        icon: safe_icon(fact.icon.as_deref(), "info"),
                        words,
                        more,
                        is_mono: fact.is_mono,
                        ..Line::default()
                    });
                }
            }

            let question = Question {
                title: title.clone(),
                text,
                caution: Some(caution),
                tone: Some(tone),
                badge_icon: Some(badge_icon),
                button,
                asker: Some(asker(view.index(), self.thread)),
                extensions: vec![Asked {
                    name: ext_name,
                    may: facts,
                    ..Asked::default()
                }],
                ..Question::default()
            };

            let basis = json!({
                "mark": self.extension_mark,
                "host": primary_host,
                "artifact": pin.artifact_id,
                "version": summary.latest_version,
                "state_rev": pin.include_state.then_some(live_state_rev),
                "existing_token": active_link.as_ref().map(|(tok, _, _)| tok),
                "include_state": pin.include_state,
            })
            .to_string();

            return Ok(Ok(Prompt {
                title,
                doing,
                done,
                declined,
                question,
                basis,
                card_says: Some(card_says),
                target_artifact: Some(pin.artifact_id),
            }));
        }

        let hint = self.prompt_hint.as_ref();
        let title = hint
            .and_then(|h| h.title.as_deref())
            .map(|s| sanitize_cap(s, MAX_HINT_TITLE))
            .unwrap_or_else(|| format!("Run \"{}\" on {ext_name}", self.tool));
        let text = hint
            .and_then(|h| h.text.as_deref())
            .map(|s| sanitize_cap(s, MAX_HINT_TEXT))
            .unwrap_or_else(|| sanitize_cap(&tool_def.description, MAX_HINT_TEXT));
        let caution = hint
            .and_then(|h| h.caution.as_deref())
            .map(|s| sanitize_cap(s, MAX_HINT_CAUTION));
        let button = hint
            .and_then(|h| h.button.as_deref())
            .map(|s| sanitize_cap(s, MAX_HINT_BUTTON))
            .unwrap_or_else(|| "Allow".to_owned());
        let badge_icon = safe_icon(
            hint.and_then(|h| h.badge_icon.as_deref()),
            meh_proto::icons::CONNECTOR,
        );
        let tone =
            parse_tone(hint.and_then(|h| h.tone.as_deref())).unwrap_or(if caution.is_some() {
                QuestionTone::Caution
            } else {
                QuestionTone::Plain
            });
        let card_says = hint
            .and_then(|h| h.says.as_deref())
            .map(|s| sanitize_cap(s, MAX_HINT_SAYS))
            .unwrap_or_else(|| match &primary_host {
                Some(host) => format!("{ext_name} · {host}"),
                None => ext_name.clone(),
            });
        let doing = hint
            .and_then(|h| h.doing.as_deref())
            .map(|s| sanitize_cap(s, MAX_HINT_TITLE))
            .unwrap_or_else(|| format!("Running \"{}\"…", self.tool));
        let done = hint
            .and_then(|h| h.done.as_deref())
            .map(|s| sanitize_cap(s, MAX_HINT_TITLE))
            .unwrap_or_else(|| format!("Ran \"{}\" on {ext_name}", self.tool));
        let declined = hint
            .and_then(|h| h.declined.as_deref())
            .map(|s| sanitize_cap(s, MAX_HINT_TITLE))
            .unwrap_or_else(|| format!("Declined — {title}"));
        let mut facts: Vec<Line> = hint
            .map(|h| {
                h.facts
                    .iter()
                    .take(MAX_HINT_FACTS)
                    .map(|f| Line {
                        icon: safe_icon(f.icon.as_deref(), "wrench"),
                        words: sanitize_cap(&f.words, MAX_HINT_TITLE),
                        more: f.more.as_deref().map(|m| sanitize_cap(m, MAX_HINT_TEXT)),
                        is_mono: f.is_mono,
                        ..Line::default()
                    })
                    .collect()
            })
            .unwrap_or_default();
        if facts.is_empty() {
            facts.push(Line {
                icon: "wrench".to_owned(),
                words: self.tool.clone(),
                more: Some(sanitize_cap(&tool_def.description, MAX_HINT_TEXT)),
                ..Line::default()
            });
        }
        if let Some(host) = &primary_host {
            facts.push(Line {
                icon: "globe".to_owned(),
                words: host.clone(),
                more: Some("Configured extension host".to_owned()),
                ..Line::default()
            });
        }
        let question = Question {
            title: title.clone(),
            text,
            caution,
            tone: Some(tone),
            badge_icon: Some(badge_icon),
            button,
            asker: Some(asker(view.index(), self.thread)),
            extensions: vec![Asked {
                name: ext_name,
                may: facts,
                ..Asked::default()
            }],
            ..Question::default()
        };
        let basis = json!({
            "mark": self.extension_mark,
            "hosts": hosts,
            "tool": self.tool,
            "arguments": self.arguments,
        })
        .to_string();
        Ok(Ok(Prompt {
            title,
            doing,
            done,
            declined,
            question,
            basis,
            card_says: Some(card_says),
            target_artifact: None,
        }))
    }

    async fn why_not(look: &Look, approval: &Approval<Self>) -> Result<Option<String>> {
        let action = approval.action();
        let gateway = look.gateway();
        let receipt = gateway.with(|core| {
            core.view()
                .read(|db| load_tool_receipt(db, &action.idempotency_key))
        })?;
        let Some(receipt) = receipt else {
            return Ok(None);
        };
        match receipt.status {
            ToolReceiptStatus::Done => Ok(None),
            ToolReceiptStatus::MayHaveWorked => {
                Ok(Some(receipt.result_text.unwrap_or_else(|| {
                    "It may have already run before meh stopped.".to_owned()
                })))
            }
            ToolReceiptStatus::Started => {
                let host = receipt
                    .host
                    .as_deref()
                    .unwrap_or(OFFICIAL_PUBLIC_ARTIFACTS_HOST);
                let is_update = action.target_artifact.as_ref().is_some_and(|pin| {
                    if !pin.had_active_note {
                        return false;
                    }
                    let note = gateway.with(|core| {
                        core.view().read(|db| {
                            Ok(artifacts::load_extension_note(
                                db,
                                pin.artifact_id,
                                action.extension.as_str(),
                            )
                            .ok()
                            .flatten())
                        })
                    });
                    note.ok().flatten().is_some_and(|n| {
                        active_saved_link(Some(&n), Some(host), now_ms()).is_some()
                    })
                });
                if is_update || host_is_idempotent(gateway, host) {
                    return Ok(None);
                }
                let why = format!(
                    "It may have published to {host} — meh stopped after the upload started and {host} hasn't confirmed idempotent retries. Check {host} before trying again."
                );
                let key = action.idempotency_key.clone();
                let by = Some(approval.by());
                let _ = gateway.with(|core| {
                    core.save_by(by, crate::While::ItsTheGateway, Keep::ForSure, |step| {
                        save_tool_receipt_may_have_worked(step, &key, &why)
                    })
                });
                Ok(Some(why))
            }
        }
    }

    async fn prepare(look: &Look, approval: &Approval<Self>) -> Result<Self::Prepared> {
        let gateway = look.gateway().clone();
        let action = approval.action().clone();

        if let Some(receipt) = gateway.with(|core| {
            core.view()
                .read(|db| load_tool_receipt(db, &action.idempotency_key))
        })? {
            match receipt.status {
                ToolReceiptStatus::Done => {
                    return Ok(ToolPrepared::Done(Outcome {
                        says: receipt
                            .result_text
                            .unwrap_or_else(|| "Completed.".to_owned()),
                        renews_agent: false,
                        awaits: None,
                    }));
                }
                ToolReceiptStatus::MayHaveWorked => {
                    return Ok(ToolPrepared::Gone(
                        receipt
                            .result_text
                            .unwrap_or_else(|| "It may have already run.".to_owned()),
                    ));
                }
                ToolReceiptStatus::Started => {}
            }
        }

        let (package, hosts, snapshot) = {
            let gateway_for_snap = gateway.clone();
            let approval_for_snap = approval.clone();
            let action_for_snap = action.clone();
            meh_telemetry::blocking(move || -> Result<_> {
                let blobs = gateway_for_snap
                    .with(|core| core.view().mine::<artifacts::State>().blobs().clone());
                let _gc = blobs.hold_gc();
                let snap_look = Look::new(gateway_for_snap.clone());
                let loaded = snap_look.as_approved(&approval_for_snap, |view| -> Result<_> {
                    let ext_id = action_for_snap.extension.as_str();
                    let package = extensions::package(view, ext_id)
                        .ok_or_else(|| RpcError::from("that extension is no longer installed"))?;
                    let hosts = view
                        .index()
                        .state
                        .extensions
                        .get(ext_id)
                        .map(|kept| kept.hosts())
                        .unwrap_or_default();
                    let art_meta = match &action_for_snap.target_artifact {
                        Some(pin) => view.read(|db| {
                            Ok((|| -> Result<_> {
                                let summary = artifacts::load_summary(db, pin.artifact_id)?;
                                let version = artifacts::load_version(
                                    db,
                                    pin.artifact_id,
                                    pin.pinned_version,
                                )?;
                                let (_, _, state) = artifacts::load_state(db, pin.artifact_id)?;
                                let saved =
                                    artifacts::load_extension_note(db, pin.artifact_id, ext_id)?;
                                Ok(Some((summary, version, state, saved)))
                            })())
                        })??,
                        None => None,
                    };
                    Ok((package, hosts, art_meta))
                })??;
                let (package, hosts, art_meta) = loaded;
                let snapshot = match art_meta {
                    Some((summary, version, state, saved)) => {
                        let mut files = BTreeMap::new();
                        for (path, meta) in &version.files {
                            let raw = blobs.get(&meta.hash)?.ok_or_else(|| {
                                RpcError::from(format!("blob missing for {path}"))
                            })?;
                            files.insert(path.clone(), raw);
                        }
                        Some(ArtifactSnapshot {
                            summary,
                            version,
                            files,
                            state,
                            saved,
                        })
                    }
                    None => None,
                };
                Ok((package, hosts, snapshot))
            })
            .await
            .map_err(|err| RpcError::from(err.to_string()))??
        };

        let artifact_arg = snapshot.as_ref().map(|snap| Artifact {
            id: snap.summary.id,
            name: snap.summary.name.clone(),
            icon: snap.summary.icon.clone(),
            version: snap.version.version,
            state_rev: snap.summary.state_rev,
            updated_at_ms: snap.summary.updated_at_ms,
            scope: snap.summary.scope.kind_str().to_owned(),
            archived: snap.summary.archived_at_ms.is_some(),
            is_sandboxed: snap.summary.is_sandboxed,
            hosts: hosts.clone(),
            saved: snap.saved.clone(),
            idempotency_key: Some(action.idempotency_key.clone()),
        });

        let host = Arc::new(ApprovedToolHost::new(
            gateway.clone(),
            approval.clone(),
            hosts.clone(),
            snapshot,
        ));
        let ext_id = action.extension.as_str().to_owned();
        let tool_name = action.tool.clone();
        let arguments = action.arguments.clone();
        let idempotency_key = action.idempotency_key.clone();
        let host_for_run = host.clone();

        let turn = turns(&gateway).for_a_click().await;
        let ran = in_turn(turn, move || async move {
            let ext = Extension::kept(&ext_id, &package).map_err(RpcError::from)?;
            let out = ext
                .run_tool(
                    &tool_name,
                    arguments,
                    artifact_arg.as_ref(),
                    hosts,
                    Some(idempotency_key),
                    |ask| {
                        let host = host_for_run.clone();
                        async move { host.answer(ask).await }
                    },
                )
                .await
                .map_err(RpcError::from)?;
            Ok(out)
        })
        .await;

        match ran {
            Ok(out) => {
                let text = ensure_safe_outcome_text(&out.text);
                let receipt_host = host.last_host();
                let art_id = action.pinned_target_artifact();
                let by = Some(approval.by());
                gateway.with(|core| {
                    core.save_by(by, crate::While::ItsTheGateway, Keep::ForSure, |step| {
                        save_tool_receipt_done(
                            step,
                            &action.idempotency_key,
                            approval.request(),
                            action.extension.as_str(),
                            &action.tool,
                            art_id,
                            receipt_host.as_deref(),
                            &text,
                        )
                    })
                })?;
                Ok(ToolPrepared::Done(Outcome {
                    says: text,
                    renews_agent: false,
                    awaits: None,
                }))
            }
            Err(err) => {
                if let Some(why) = host.may_have_worked() {
                    return Ok(ToolPrepared::Gone(why));
                }
                if host.cleared_stale_on_404() || !host.had_uncertain_write() {
                    host.clear_started_receipt();
                }
                Err(err)
            }
        }
    }

    fn apply(step: &mut Step, approval: Approval<Self>, ready: Self::Prepared) -> Result<Outcome> {
        let _ = (step, approval);
        match ready {
            ToolPrepared::Done(outcome) => Ok(outcome),
            ToolPrepared::Gone(why) => Err(RpcError::from(why).into()),
        }
    }
}

fn expand_tokens(input: &str, tokens: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while !rest.is_empty() {
        if let Some((needle, value)) = tokens.iter().find(|(k, _)| rest.starts_with(k)) {
            out.push_str(value);
            rest = &rest[needle.len()..];
        } else {
            let mut chars = rest.chars();
            if let Some(ch) = chars.next() {
                out.push(ch);
                rest = chars.as_str();
            }
        }
    }
    out
}
