use super::host::{ApprovedToolHost, may_have_run};
use crate::{
    Gateway, Keep, Result, Step, View,
    components::{artifacts, extensions, permissions::is_subthread},
    shared::permissions::{
        Approval, GuardedAction, Look, Moot, Outcome, Prompt, ToolReceiptStatus, asker,
        host_supports_idempotency, load_tool_receipt, save_tool_receipt_done,
    },
    workflows::{
        artifacts::snapshot::{PinnedArtifactSnapshot, load_pinned_snapshot, saved_hash},
        for_agents::may_access_existing_artifact,
        views::{
            context::artifact_for_extension,
            render::{in_turn, turns},
        },
    },
};
use meh_extensions::{Artifact, Extension, ToolPromptHint};
use meh_link::{
    api::{
        Scope,
        permissions::{Asked, ICONS, Line, Question, QuestionTone},
    },
    rpc::{RpcError, RpcErrorKind},
    text_sanitize::on_one_line,
};
use meh_proto::{
    extension::{ExtensionId, ToolApproval, ToolTarget, ours_in},
    id::{ArtifactId, DeviceId, ThreadId},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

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
    #[serde(default)]
    pub ownership_generation: u64,
    pub pinned_version: u64,
    #[serde(default)]
    pub manifest_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_state_rev: Option<u64>,
    #[serde(default)]
    pub include_state: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_hash: Option<String>,
    #[serde(default)]
    pub file_count: usize,
    #[serde(default)]
    pub total_bytes: u64,
    #[serde(default)]
    pub state_bytes: u64,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawn_for: Option<String>,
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

fn scope_label(index: &meh_link::api::Index, owner: ThreadId) -> &'static str {
    if meh_link::api::artifacts::space_for_owner(index, owner).is_some() {
        "Space"
    } else {
        "Thread"
    }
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
            && self.drawn_for == other.drawn_for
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
                    let host = receipt.host.as_deref().unwrap_or("its server");
                    if !view.read(|db| host_supports_idempotency(db, host))? {
                        return Ok(Err(Moot::Gone(may_have_run(host, "meh stopped halfway"))));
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
        if state.resource_sign_in(self.extension) != self.drawn_for {
            return Ok(Err(Moot::Gone(
                "its sign-in changed since the request was made. Ask again".to_owned(),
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
        let mut tokens = vec![(
            "{host}",
            primary_host
                .clone()
                .unwrap_or_else(|| "configured host".to_owned()),
        )];
        let mut facts = Vec::new();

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
            let Some((summary, saved_note)) = view.read(|db| {
                let Ok(summary) = artifacts::load_summary(db, pin.artifact_id) else {
                    return Ok(None);
                };
                let saved =
                    artifacts::load_extension_note(db, pin.artifact_id, ext_id).unwrap_or(None);
                Ok(Some((summary, saved)))
            })?
            else {
                return Ok(Err(Moot::Gone("that artifact no longer exists".to_owned())));
            };

            if summary.archived_at_ms.is_some() {
                return Ok(Err(Moot::Gone("that artifact is archived".to_owned())));
            }
            if summary.is_sandboxed {
                return Ok(Err(Moot::Gone(
                    "sandboxed artifacts can't be sent outside meh".to_owned(),
                )));
            }
            if summary.ownership_generation != pin.ownership_generation {
                return Ok(Err(Moot::Gone(
                    "artifact was moved since permission was requested".to_owned(),
                )));
            }
            if summary.latest_version != pin.pinned_version {
                return Ok(Err(Moot::Gone(format!(
                    "artifact changed to v{} (was v{})",
                    summary.latest_version, pin.pinned_version
                ))));
            }

            if let Some(hash) = &pin.saved_hash
                && *hash != saved_hash(saved_note.as_ref())
            {
                return Ok(Err(Moot::Gone(format!(
                    "{ext_name} changed what it keeps about this artifact since the request was made. Ask again"
                ))));
            }

            let state_size = format_bytes(pin.state_bytes);
            let files_word = if pin.file_count == 1 { "file" } else { "files" };
            let mut more = format!(
                "{} artifact · {} {files_word} ({})",
                scope_label(view.index(), summary.owner),
                pin.file_count,
                format_bytes(pin.total_bytes),
            );
            if !pin.include_state {
                more.push_str(" · Saved state not included");
            }
            facts.push(Line {
                icon: "layout-dashboard".to_owned(),
                words: format!(
                    "{} · v{}",
                    sanitize_cap(&summary.name, MAX_QUOTED_NAME),
                    summary.latest_version
                ),
                more: Some(more),
                ..Line::default()
            });
            if pin.include_state {
                facts.push(Line {
                    icon: "database".to_owned(),
                    words: format!("Saved state ({state_size})"),
                    more: Some("As it is when this runs".to_owned()),
                    ..Line::default()
                });
            }
            let state_rev = pin.pinned_state_rev.unwrap_or(summary.state_rev);
            tokens.extend([
                (
                    "{name}",
                    quote_one_line_capped(&summary.name, MAX_QUOTED_NAME),
                ),
                ("{version}", format!("v{}", summary.latest_version)),
                ("{state_rev}", state_rev.to_string()),
                ("{state_kb}", state_size),
            ]);
        }

        let hint = self.prompt_hint.clone().unwrap_or_default();
        let fill =
            |words: &str, max_chars: usize| sanitize_cap(&expand_tokens(words, &tokens), max_chars);
        let given = |words: &Option<String>, max_chars: usize| {
            words.as_deref().map(|its| fill(its, max_chars))
        };
        let title = given(&hint.title, MAX_HINT_TITLE)
            .unwrap_or_else(|| format!("Run \"{}\" on {ext_name}", self.tool));
        let text = given(&hint.text, MAX_HINT_TEXT)
            .unwrap_or_else(|| sanitize_cap(&tool_def.description, MAX_HINT_TEXT));
        let caution = given(&hint.caution, MAX_HINT_CAUTION);
        let button = given(&hint.button, MAX_HINT_BUTTON).unwrap_or_else(|| "Allow".to_owned());
        let badge_icon = safe_icon(hint.badge_icon.as_deref(), meh_proto::icons::CONNECTOR);
        let tone = parse_tone(hint.tone.as_deref()).unwrap_or(if caution.is_some() {
            QuestionTone::Caution
        } else {
            QuestionTone::Plain
        });
        let card_says = given(&hint.says, MAX_HINT_SAYS).unwrap_or_else(|| match &primary_host {
            Some(host) => format!("{ext_name} · {host}"),
            None => ext_name.clone(),
        });
        let doing = given(&hint.doing, MAX_HINT_TITLE)
            .unwrap_or_else(|| format!("Running \"{}\"…", self.tool));
        let done = given(&hint.done, MAX_HINT_TITLE)
            .unwrap_or_else(|| format!("Ran \"{}\" on {ext_name}", self.tool));
        let declined =
            given(&hint.declined, MAX_HINT_TITLE).unwrap_or_else(|| format!("Declined — {title}"));
        facts.extend(hint.facts.iter().take(MAX_HINT_FACTS).filter_map(|fact| {
            let words = fill(&fact.words, MAX_HINT_TITLE);
            (!words.is_empty()).then(|| Line {
                icon: safe_icon(fact.icon.as_deref(), "wrench"),
                words,
                more: given(&fact.more, MAX_HINT_TEXT).filter(|its| !its.is_empty()),
                is_mono: fact.is_mono,
                ..Line::default()
            })
        }));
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
        let mut basis = json!({
            "mark": self.extension_mark,
            "hosts": hosts,
            "tool": self.tool,
            "arguments": self.arguments,
        });
        if let Some(sign_in) = &self.drawn_for {
            basis["sign_in"] = json!(sign_in);
        }
        Ok(Ok(Prompt {
            title,
            doing,
            done,
            declined,
            question,
            basis: basis.to_string(),
            card_says: Some(card_says),
            target_artifact: self.pinned_target_artifact(),
        }))
    }

    async fn prepare(look: &Look, approval: &Approval<Self>) -> Result<Self::Prepared> {
        let gateway = look.gateway().clone();
        let action = approval.action().clone();

        let (package, hosts) = look.as_approved(approval, |view| -> Result<_> {
            let ext_id = action.extension.as_str();
            let package = extensions::package(view, ext_id)
                .ok_or_else(|| RpcError::from("that extension is no longer installed"))?;
            let hosts = view
                .index()
                .state
                .extensions
                .get(ext_id)
                .map(|kept| kept.hosts())
                .unwrap_or_default();
            Ok((package, hosts))
        })??;

        let snapshot = match &action.target_artifact {
            Some(pin) => {
                let snap = load_pinned_snapshot(
                    &gateway,
                    approval.by(),
                    pin.artifact_id,
                    Some(pin.pinned_version),
                    Some(pin.ownership_generation),
                    pin.include_state,
                    action.extension.as_str(),
                )
                .await?;
                let has_same_files =
                    pin.manifest_hash.is_empty() || snap.manifest_hash == pin.manifest_hash;
                let has_same_note = pin
                    .saved_hash
                    .as_ref()
                    .is_none_or(|hash| *hash == saved_hash(snap.saved.as_ref()));
                let is_latest = snap.summary.latest_version == pin.pinned_version;
                if !(has_same_files && has_same_note && is_latest) {
                    return Err(RpcError::new(
                        RpcErrorKind::MovedOn,
                        "the artifact changed since permission was requested",
                    )
                    .into());
                }
                Some(snap)
            }
            None => None,
        };

        let artifact_arg = snapshot.as_ref().map(|snap| Artifact {
            idempotency_key: Some(action.idempotency_key.clone()),
            ..artifact_in(&gateway, action.extension, snap)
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
                if !host.had_uncertain_write() {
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

pub fn artifact_in(
    gateway: &Gateway,
    extension: ExtensionId,
    snapshot: &PinnedArtifactSnapshot,
) -> Artifact {
    let (id, saved) = (extension.as_str(), snapshot.saved.clone());
    let its = gateway.with(|core| {
        artifact_for_extension(&core.view().index().state, id, &snapshot.summary, saved)
    });
    Artifact {
        version: snapshot.version.version,
        ..its
    }
}

fn expand_tokens(input: &str, tokens: &[(&str, String)]) -> String {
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
