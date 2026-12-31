use crate::view::project_icon_json;
use meh_client::{
    attachments, automations,
    client_state::ClientState,
    devices,
    files::LARGEST_WORDS,
    formatting::{ago, bytes, sentence},
    markdown, now_ms,
    query::{Fresh, LiveQuery, Shows},
    spaces::{self, MEMORY_FILE, Memory, file_within, files_in_order, linked_projects},
    tabs::SpacePanel,
};
use meh_link::api::{
    Index, Listed, SpaceSummary,
    spaces::{GetSpaceBrief, GetSpaceFiles, GetSpaceMemory, SpaceBrief, SpaceEntry, SpaceFiles},
    views::{Looked, Saw},
};
use meh_proto::{
    id::{SpaceId, ThreadId},
    thread::ThreadTarget,
    ui::{Around, Icon, Row, Tone, View},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

const MANAGED_ELSEWHERE: &str = "Manage this Space on your computer.";
const AUTOMATIONS_MANAGED_ELSEWHERE: &str = "Manage automations on your computer.";
const NO_AUTOMATIONS: &str = "No automations yet.";
const NO_BRIEF: &str = "It has no brief yet";
const NOTHING_REMEMBERED: &str = "Nothing in MEMORY.md yet";
const NO_FILES: &str = "Nothing is in it yet";
const EMPTY_FILE: &str = "There's nothing in it";
const NOT_SHOWN: &str = "It can't be shown here";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpaceView {
    #[serde(rename = "space/brief")]
    Brief,
    #[serde(rename = "space/memory")]
    Memory,
    #[serde(rename = "space/files")]
    Files,
    #[serde(rename = "space/automations")]
    Automations,
}

impl SpaceView {
    fn of(panel: SpacePanel) -> Option<Self> {
        match panel {
            SpacePanel::Brief => Some(Self::Brief),
            SpacePanel::Memory => Some(Self::Memory),
            SpacePanel::Files => Some(Self::Files),
            SpacePanel::Settings => None,
        }
    }

    fn panel(self) -> Option<SpacePanel> {
        match self {
            Self::Brief => Some(SpacePanel::Brief),
            Self::Memory => Some(SpacePanel::Memory),
            Self::Files => Some(SpacePanel::Files),
            Self::Automations => None,
        }
    }

    pub fn title(self, at: Option<&Value>) -> (String, Option<String>) {
        if self == Self::Automations {
            return ("Automations".to_owned(), None);
        }
        let default_name = self.panel().map_or("Space", SpacePanel::name);
        let path = at.and_then(Value::as_str).filter(|path| !path.is_empty());
        let Some(path) = path else {
            return (default_name.to_owned(), None);
        };
        let name = path.rsplit('/').next().unwrap_or(path).to_owned();
        (name.clone(), (name != path).then(|| path.to_owned()))
    }
}

pub fn shown_space(index: &Index, thread: ThreadId) -> Option<(SpaceId, &SpaceSummary)> {
    let target = index.threads.get(&thread)?.target;
    let found = spaces::of_thread(index, thread);
    found.filter(|_| spaces::is_shown(index, target))
}

pub fn panel_rows(index: &Index, space: SpaceId, its: &SpaceSummary) -> Vec<Value> {
    let views = spaces::panels(its)
        .into_iter()
        .filter(|panel| matches!(panel, SpacePanel::Files))
        .filter_map(SpaceView::of);
    let mut rows: Vec<Value> = views
        .map(|view| {
            let panel = view
                .panel()
                .expect("SpaceView::of only returns SpacePanel views");
            json!({
                "panel": view,
                "name": panel.name(),
                "icon": panel.icon(),
                "about": "",
                "says": "",
                "counts": null,
                "failed": false,
            })
        })
        .collect();
    let owner = ThreadTarget::Space(space);
    if automations::is_shown_for_owner(index, owner) {
        let items = automations::for_owner(index, owner);
        let attention = items
            .iter()
            .filter(|summary| automations::needs_attention(summary))
            .count();
        let active = items.iter().filter(|summary| summary.enabled).count();
        let about = if items.is_empty() {
            String::new()
        } else if attention > 0 {
            if attention == 1 {
                "1 needs attention".to_owned()
            } else {
                format!("{attention} need attention")
            }
        } else if active > 0 {
            format!("{active} active")
        } else {
            format!("{} paused", items.len())
        };
        rows.push(json!({
            "panel": SpaceView::Automations,
            "name": "Automations",
            "icon": meh_client::icons::AUTOMATIONS,
            "about": about,
            "says": "",
            "counts": null,
            "failed": attention > 0,
        }));
    }
    rows
}

fn document_preview_json(
    view: SpaceView,
    panel: SpacePanel,
    markdown_source: Option<&str>,
    message: Option<String>,
) -> Value {
    let (blocks, truncated, message) = match markdown_source {
        Some(raw) if !raw.trim().is_empty() => {
            let (snippet, truncated) = markdown::preview_snippet(raw);
            let blocks = markdown::parse(snippet);
            if blocks.is_empty() {
                (None, false, message)
            } else {
                (Some(blocks), truncated, None)
            }
        }
        _ => (None, false, message),
    };
    json!({
        "panel": view,
        "name": panel.name(),
        "icon": panel.icon(),
        "blocks": blocks,
        "truncated": truncated,
        "message": message,
    })
}

fn brief_preview(brief: Option<Shows<SpaceBrief>>) -> Value {
    match brief {
        Some(Shows::Here { answer, .. }) => document_preview_json(
            SpaceView::Brief,
            SpacePanel::Brief,
            Some(&answer.text),
            Some("No brief yet.".to_owned()),
        ),
        Some(Shows::Not { why }) => document_preview_json(
            SpaceView::Brief,
            SpacePanel::Brief,
            None,
            Some(sentence(&why)),
        ),
        Some(Shows::NotYet { is_slow: true } | Shows::Before { is_slow: true, .. }) => {
            document_preview_json(
                SpaceView::Brief,
                SpacePanel::Brief,
                None,
                Some("Loading…".to_owned()),
            )
        }
        _ => document_preview_json(SpaceView::Brief, SpacePanel::Brief, None, None),
    }
}

fn memory_preview(memory: Option<Memory>) -> Value {
    match memory {
        Some(Memory::Live { memory, .. }) => document_preview_json(
            SpaceView::Memory,
            SpacePanel::Memory,
            Some(&memory.text),
            Some("Nothing in MEMORY.md yet.".to_owned()),
        ),
        Some(Memory::Snapshot { memory, says }) => document_preview_json(
            SpaceView::Memory,
            SpacePanel::Memory,
            Some(&memory.text),
            Some(says),
        ),
        Some(Memory::Unknown { why } | Memory::Not { why }) => document_preview_json(
            SpaceView::Memory,
            SpacePanel::Memory,
            None,
            Some(sentence(&why)),
        ),
        Some(Memory::NotYet { is_slow: true }) => document_preview_json(
            SpaceView::Memory,
            SpacePanel::Memory,
            None,
            Some("Loading…".to_owned()),
        ),
        _ => document_preview_json(SpaceView::Memory, SpacePanel::Memory, None, None),
    }
}

pub fn details(
    index: &Index,
    its: &SpaceSummary,
    listed: &Listed,
    brief: Option<Shows<SpaceBrief>>,
    memory: Option<Memory>,
) -> Value {
    let documents = vec![brief_preview(brief), memory_preview(memory)];
    let projects: Vec<Value> = linked_projects(index, its)
        .into_iter()
        .map(|(id, name, icon)| {
            json!({
                "id": id,
                "name": name,
                "project_icon": project_icon_json(&icon),
            })
        })
        .collect();
    let owner = index.device(its.owner_device_id);
    let device_name = index.state.device_name(its.owner_device_id);
    let computer = if owner.is_online() {
        device_name
    } else {
        format!(
            "{device_name}, {}",
            devices::in_a_word(owner.is).to_lowercase()
        )
    };
    let mut facts = vec![json!({"name": "Computer", "says": computer})];
    if spaces::can_archive(index, its)
        && let Some(profile) = index.state.profiles.get(&listed.summary.profile)
    {
        facts.push(json!({"name": "Profile", "says": profile.name}));
    }
    json!({
        "documents": documents,
        "projects": projects,
        "facts": facts,
        "note": MANAGED_ELSEWHERE,
    })
}

enum Query {
    Brief(LiveQuery<GetSpaceBrief>),
    Memory(LiveQuery<GetSpaceMemory>),
    Files(LiveQuery<GetSpaceFiles>),
    Automations,
}

pub struct SpaceReader {
    space: SpaceId,
    at: Option<Value>,
    query: Query,
}

fn path_of(at: Option<&Value>) -> String {
    at.and_then(Value::as_str).unwrap_or_default().to_owned()
}

impl SpaceReader {
    pub fn new(
        board: &ClientState,
        thread: ThreadId,
        view: SpaceView,
        at: Option<Value>,
    ) -> Option<Self> {
        let (space, _) = shown_space(&board.index, thread)?;
        let query = match view {
            SpaceView::Brief => Query::Brief(board.shows(GetSpaceBrief { space })),
            SpaceView::Memory => Query::Memory(board.shows(GetSpaceMemory { space })),
            SpaceView::Files => {
                let path = path_of(at.as_ref());
                Query::Files(board.shows(GetSpaceFiles { space, path }))
            }
            SpaceView::Automations => {
                if !automations::is_shown_for_owner(&board.index, ThreadTarget::Space(space)) {
                    return None;
                }
                Query::Automations
            }
        };
        Some(Self { space, at, query })
    }

    pub fn at(&self) -> Option<&Value> {
        self.at.as_ref()
    }

    pub fn turns_to(&mut self, at: Option<Value>) {
        if let Query::Files(files) = &mut self.query {
            files.turns_to(GetSpaceFiles {
                path: path_of(at.as_ref()),
                ..files.of().clone()
            });
        }
        self.at = at;
    }

    pub fn asks_again(&self) {
        match &self.query {
            Query::Brief(brief) => brief.asks_again(),
            Query::Memory(memory) => memory.asks_again(),
            Query::Files(files) => files.asks_again(),
            Query::Automations => {}
        }
    }

    pub fn now(&self, index: &Index, as_of: Option<String>) -> Shows<Looked> {
        let is_up_to_date = as_of.is_none();
        match &self.query {
            Query::Brief(brief) => drawn(brief.now(), draw_brief),
            Query::Memory(memory) => draw_memory(Memory::now(index, memory)),
            Query::Files(files) => {
                let path = &files.of().path;
                let offline = || spaces::offline_files_note(index, self.space, is_up_to_date);
                let shown = match files.now() {
                    Shows::Not { why } => Shows::Not {
                        why: offline().unwrap_or(why),
                    },
                    Shows::Here {
                        answer,
                        is: Fresh::Failed(why),
                    } => Shows::Here {
                        answer,
                        is: Fresh::Failed(offline().unwrap_or(why)),
                    },
                    shown => shown,
                };
                drawn(shown, |files, note| draw_files(path, files, note))
            }
            Query::Automations => draw_automations(index, self.space, as_of),
        }
    }

    pub fn picture(&self, path: &str) -> Option<Vec<u8>> {
        let Query::Files(files) = &self.query else {
            return None;
        };
        let answer = files.without_drawing().here().cloned()?;
        match &*answer {
            SpaceFiles::File { bytes, .. } if files.of().path == path => Some(bytes.0.clone()),
            _ => None,
        }
    }
}

fn looked(view: View, as_of: &str) -> Shows<Looked> {
    let answer = Looked {
        is: Saw::View(Box::new(view)),
        around: Around::default(),
        from: String::new(),
        as_of: as_of.to_owned(),
        page: None,
    };
    Shows::Here {
        answer: Arc::new(answer),
        is: Fresh::Now,
    }
}

fn drawn<T>(
    shown: Shows<T>,
    draw: impl FnOnce(&T, Option<String>) -> Shows<Looked>,
) -> Shows<Looked> {
    match shown {
        Shows::Here { answer, is } => {
            let note = match is {
                Fresh::AsOf(when) => Some(format!("{when}.")),
                Fresh::Failed(why) => Some(sentence(&why)),
                Fresh::Now | Fresh::Coming => None,
            };
            draw(&answer, note)
        }
        Shows::Before { is_slow, .. } | Shows::NotYet { is_slow } => Shows::NotYet { is_slow },
        Shows::Not { why } => Shows::Not { why },
    }
}

fn noted(note: Option<String>, view: View) -> View {
    match note {
        None => view,
        Some(text) => View::Column {
            children: vec![View::Quiet { text }, view],
        },
    }
}

fn draw_brief(brief: &SpaceBrief, note: Option<String>) -> Shows<Looked> {
    let view = match brief.text.trim().is_empty() {
        true => View::nothing_since(NO_BRIEF, MANAGED_ELSEWHERE),
        false => View::Markdown {
            text: brief.text.clone(),
        },
    };
    looked(noted(note, view), &brief.content_hash)
}

fn draw_memory(memory: Memory) -> Shows<Looked> {
    let (memory, note) = match memory {
        Memory::NotYet { is_slow } => return Shows::NotYet { is_slow },
        Memory::Not { why } => return Shows::Not { why },
        Memory::Unknown { why } => return looked(View::nothing_since(MEMORY_FILE, why), ""),
        Memory::Snapshot { memory, says } => (memory, Some(says)),
        Memory::Live { memory, .. } => (memory, None),
    };
    let view = match memory.text.trim().is_empty() {
        true => View::nothing(NOTHING_REMEMBERED),
        false => View::Markdown {
            text: memory.text.clone(),
        },
    };
    looked(noted(note, view), &memory.content_hash)
}

fn entry_row(path: &str, entry: &SpaceEntry) -> Row {
    let changed = ago(entry.changed_ms, now_ms());
    let (icon, detail) = match entry.is_folder {
        true => (Icon::Folder, changed),
        false => (Icon::File, format!("{} · {changed}", bytes(entry.bytes))),
    };
    Row {
        icon: Some(icon),
        title: entry.name.clone(),
        detail,
        open: Some(json!(file_within(path, &entry.name))),
        ..Row::default()
    }
}

fn draw_files(path: &str, files: &SpaceFiles, note: Option<String>) -> Shows<Looked> {
    let (bytes_here, hash) = match files {
        SpaceFiles::Folder { entries } => {
            let rows = files_in_order(entries).into_iter();
            let rows: Vec<_> = rows.map(|entry| entry_row(path, entry)).collect();
            let view = match rows.is_empty() {
                true if path.is_empty() => {
                    View::nothing_since(NO_FILES, "Its agent keeps its files here.")
                }
                true => View::nothing(NO_FILES),
                false => View::rows(rows),
            };
            return looked(noted(note, view), "");
        }
        SpaceFiles::File {
            bytes,
            content_hash,
            ..
        } => (&bytes.0, content_hash),
    };
    let path = path.to_owned();
    let view = match std::str::from_utf8(bytes_here) {
        _ if attachments::picture(&path).is_some() => View::File { path },
        Ok("") => View::nothing(EMPTY_FILE),
        Ok(text) if text.len() as u64 <= LARGEST_WORDS && !text.contains('\0') => {
            if markdown::is_markdown_path(&path) {
                if markdown::parse(text).is_empty() {
                    View::nothing(EMPTY_FILE)
                } else {
                    View::Markdown {
                        text: text.to_owned(),
                    }
                }
            } else {
                View::Code {
                    path,
                    text: text.to_owned(),
                    line: None,
                    saves: false,
                }
            }
        }
        _ => {
            let size = bytes(bytes_here.len() as u64);
            View::nothing_since(NOT_SHOWN, format!("It's {size}."))
        }
    };
    looked(noted(note, view), hash)
}

fn draw_automations(index: &Index, space: SpaceId, as_of: Option<String>) -> Shows<Looked> {
    let note = as_of.map(|when| format!("{when}."));
    let owner = ThreadTarget::Space(space);
    let items = automations::for_owner(index, owner);
    if items.is_empty() {
        let view = View::nothing_since(NO_AUTOMATIONS, AUTOMATIONS_MANAGED_ELSEWHERE);
        let key = format!("empty:{}", note.as_deref().unwrap_or_default());
        return looked(noted(note, view), &key);
    }
    let now = now_ms();
    let mut rows = Vec::with_capacity(items.len());
    let mut key = note.clone().unwrap_or_default();
    for summary in items {
        let attention = automations::needs_attention(summary);
        let detail = automations::describe_schedule_line(
            &summary.schedule,
            summary.active_hours.as_ref(),
            &summary.timezone,
            summary.report_mode,
        );
        let status = if summary.enabled {
            automations::format_next_run(summary.next_run_ms, now, &summary.timezone)
                .map(|next| format!("Next: {next}"))
                .unwrap_or_else(|| "Active".to_owned())
        } else if let Some(reason) = summary.paused_reason {
            automations::describe_paused_reason(reason, summary.paused_error.as_deref())
        } else {
            "Paused".to_owned()
        };
        let tone = if attention {
            Some(Tone::Bad)
        } else if summary.enabled {
            Some(Tone::Good)
        } else {
            None
        };
        key.push_str(&format!(
            "{}:{}:{:?}:{};",
            summary.id, summary.definition_rev, summary.next_run_ms, status
        ));
        rows.push(Row {
            title: summary.name.clone(),
            detail,
            body: Some(status),
            tone,
            ..Row::default()
        });
    }
    let view = View::Column {
        children: vec![
            View::rows(rows),
            View::Quiet {
                text: AUTOMATIONS_MANAGED_ELSEWHERE.to_owned(),
            },
        ],
    };
    looked(noted(note, view), &key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_preview_falls_back_when_markdown_has_no_blocks_and_flags_truncation() {
        let comment_only = document_preview_json(
            SpaceView::Brief,
            SpacePanel::Brief,
            Some("<!-- hidden -->"),
            Some("No brief yet.".to_owned()),
        );
        assert_eq!(comment_only["blocks"], Value::Null);
        assert_eq!(comment_only["truncated"], false);
        assert_eq!(comment_only["message"], "No brief yet.");

        let long = (0..40).map(|i| format!("- item {i}\n")).collect::<String>();
        let clipped = document_preview_json(
            SpaceView::Memory,
            SpacePanel::Memory,
            Some(&long),
            Some("Nothing in MEMORY.md yet.".to_owned()),
        );
        assert_eq!(clipped["truncated"], true);
        assert_eq!(clipped["message"], Value::Null);
        assert!(clipped["blocks"].is_array());
    }
}
