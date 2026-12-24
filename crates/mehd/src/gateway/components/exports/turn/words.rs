use meh_proto::{
    cards::Kind,
    content::{Block, Card, Data},
    event::{EventKind, Step, StepKind},
    id::ThreadId,
};
use serde_json::{Value, json};
use std::iter;

pub(super) fn message(role: &str, parts: &Value) -> Value {
    json!({"role": role, "parts": parts})
}

pub(super) fn output(parts: &[Value], finish: &str) -> Value {
    json!({"role": "assistant", "parts": parts, "finish_reason": finish})
}

pub(super) fn tool_call(id: &str, name: &str, arguments: &Value) -> Value {
    json!({"type": "tool_call", "id": id, "name": name, "arguments": arguments})
}

pub(super) fn parts(content: &[Block]) -> Value {
    let all = content.iter().flat_map(|block| {
        let its = block.card().into_iter().flat_map(files);
        iter::once(part(block)).chain(its)
    });
    all.collect()
}

fn text(text: &str) -> Value {
    json!({"type": "text", "content": text})
}

fn part(block: &Block) -> Value {
    match block {
        Block::Text { text: said } => text(said),
        Block::Resource {
            data: Data::Text(said),
            ..
        } => text(said),
        Block::Structured { value } => text(&value.to_string()),
        Block::Image {
            mime, data, name, ..
        } => file("image", mime, data, name.as_deref()),
        Block::Audio { mime, data, .. } => file("audio", mime, data, None),
        Block::Resource {
            uri, mime, data, ..
        } => file("document", mime, data, Some(uri)),
        Block::ResourceLink { uri, mime, .. } => {
            json!({"type": "uri", "modality": "document", "mime_type": mime, "uri": uri})
        }
        Block::App { uri, result, .. } => {
            json!({"type": "app", "uri": uri, "result": result})
        }
    }
}

fn files(card: &Card) -> impl Iterator<Item = Value> {
    let drawn = card.drawn.as_ref().map(|drawn| &drawn.file);
    let all = [card.preview.as_ref(), drawn, card.original.as_ref()];
    all.into_iter().flatten().map(|its| {
        let modality = match Kind::of_type(&its.mime) {
            Kind::Picture => "image",
            Kind::Sound => "audio",
            _ => "document",
        };
        file(modality, &its.mime, &its.data, Some(&card.name))
    })
}

fn file(modality: &str, mime: &str, data: &Data, name: Option<&str>) -> Value {
    let id = match data {
        Data::Blob { id, .. } => Some(id.to_string()),
        Data::Text(_) | Data::Base64(_) => None,
    };
    let id = id.as_deref().or(name).unwrap_or("inline");
    json!({"type": "file", "modality": modality, "mime_type": mime, "file_id": id})
}

pub(super) fn tool_name(step: &Step) -> &str {
    step.tool.as_deref().unwrap_or(match step.kind {
        StepKind::Read => "read",
        StepKind::Edit => "edit",
        StepKind::Run => "run",
        StepKind::Search => "search",
        StepKind::Other => "other",
    })
}

pub(super) fn arguments(step: &Step) -> Value {
    let name = match step.kind {
        StepKind::Read | StepKind::Edit => "path",
        StepKind::Run => "command",
        StepKind::Search => "query",
        StepKind::Other => "subject",
    };
    json!({name: step.subject})
}

pub(super) fn result(step: &Step) -> Option<Value> {
    if step.brief.is_some_and(|brief| brief.is_gone) {
        return None;
    }
    if let [Block::Structured { value }] = &step.result[..] {
        return Some(match value.is_object() {
            true => value.clone(),
            false => json!({"value": value}),
        });
    }
    if let Some(said) = only_text(&step.result) {
        return Some(json!({"value": said}));
    }
    if !step.result.is_empty() {
        return Some(json!({"value": parts(&step.result)}));
    }
    (!step.files.is_empty()).then(|| json!({"files": step.files}))
}

fn only_text(content: &[Block]) -> Option<String> {
    let text = content.iter().map(|block| match block {
        Block::Text { text }
        | Block::Resource {
            data: Data::Text(text),
            ..
        } => Some(text.as_str()),
        _ => None,
    });
    let text = text.collect::<Option<Vec<_>>>()?;
    (!text.is_empty()).then(|| text.join("\n"))
}

pub(super) fn meh_tool(kind: &EventKind) -> Option<(&str, Value, Option<ThreadId>)> {
    Some(match kind {
        EventKind::Replied { content, .. } => {
            ("user_reply", json!({"content": parts(content)}), None)
        }
        EventKind::Shown { content, by } => {
            let first = content.first();
            let is_a_tools =
                |block: &Block| matches!(block, Block::App { .. }) || block.card().is_some();
            let tool = match first.map(Kind::of) {
                _ if first.is_some_and(is_a_tools) => by,
                Some(Kind::Picture | Kind::Model) => "image_show",
                Some(Kind::Link) => "page_open",
                _ => "html_show",
            };
            (tool, json!({"content": parts(content)}), None)
        }
        EventKind::Plan { items } => ("plan_update", json!({"items": items}), None),
        EventKind::Asked {
            question, choices, ..
        } => {
            let asked = json!({"question": question, "choices": choices});
            ("user_ask", asked, None)
        }
        EventKind::SecretAsked(its) => {
            let asked = json!({"name": its.name, "why": its.why});
            ("user_secret", asked, None)
        }
        EventKind::Waiting(wait) => ("wait", json!({"for": wait.what, "text": wait.text}), None),
        EventKind::Suggested(its) => {
            let mut said = json!({"title": its.title, "why": its.why, "prompt": its.prompt});
            if let Some(project) = &its.project {
                said["project"] = json!(project.name);
            }
            ("thread_suggest", said, None)
        }
        EventKind::SubthreadStarted { thread, title, .. }
        | EventKind::ThreadSplitOff { thread, title, .. } => {
            let its = json!({"thread": thread, "title": title});
            ("thread_start", its, Some(*thread))
        }
        EventKind::ThreadTold {
            thread,
            title,
            message,
            ..
        } => {
            let its = json!({"thread": thread, "title": title, "message": message});
            ("thread_send", its, None)
        }
        EventKind::ThreadRead { thread, title } => {
            let its = json!({"thread": thread, "title": title});
            ("thread_read", its, None)
        }
        EventKind::ThreadStopped { thread, title } => {
            let its = json!({"thread": thread, "title": title});
            ("thread_stop", its, None)
        }
        _ => return None,
    })
}
