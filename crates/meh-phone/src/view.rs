use meh_client::{project_name, sidebar};
use meh_link::{api::Index, pairing::DeviceKind};
use meh_proto::{
    id::{DeviceId, ThreadId},
    thread::Mark,
};
use serde_json::{Value, json};

pub fn mark(mark: Mark) -> &'static str {
    match mark {
        Mark::NeedsYou => "needs_you",
        Mark::Running => "running",
        Mark::Waiting => "waiting",
        Mark::Paused => "paused",
        Mark::Failed => "failed",
        Mark::Done => "done",
        Mark::Idle => "idle",
    }
}

fn state(state: sidebar::State) -> &'static str {
    match state {
        sidebar::State::NeedsYou => "needs_you",
        sidebar::State::Failed => "failed",
        sidebar::State::Unread => "unread",
        sidebar::State::Working => "working",
        sidebar::State::Later => "later",
        sidebar::State::Quiet => "quiet",
    }
}

fn kind(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Computer => "computer",
        DeviceKind::App => "app",
        DeviceKind::Phone => "phone",
        DeviceKind::Script => "script",
    }
}

pub fn agent(harness: meh_proto::profile::Harness) -> &'static str {
    match harness {
        meh_proto::profile::Harness::ClaudeCode => "Claude",
        meh_proto::profile::Harness::Codex => "Codex",
        meh_proto::profile::Harness::Antigravity => "Antigravity",
    }
}

pub fn device_name(index: &Index, device: DeviceId) -> String {
    index
        .state
        .devices
        .get(&device)
        .map_or_else(|| "A device".to_owned(), |it| it.name.clone())
}

pub fn build(index: &Index, own: DeviceId, open: Option<ThreadId>) -> Value {
    let showing = sidebar::Showing {
        open,
        ..sidebar::Showing::default()
    };
    let sections: Vec<Value> = sidebar::sections(index, &showing)
        .into_iter()
        .map(|section| {
            let (group, project) = match section.group {
                sidebar::Group::Pinned => ("pinned", None),
                sidebar::Group::Project(project) => ("project", Some(project)),
            };
            let rows: Vec<Value> = section
                .rows
                .into_iter()
                .map(|row| {
                    json!({
                        "thread": row.thread,
                        "title": row.title,
                        "state": state(row.state),
                        "says": row.says,
                        "subthread": row.subthread,
                        "project": row.project,
                        "detail": row.detail,
                        "lasted": row.background.and_then(|it| it.lasted(meh_client::now_ms())),
                    })
                })
                .collect();
            json!({
                "id": project.map_or_else(|| group.to_owned(), |project| project.to_string()),
                "name": section.name,
                "group": group,
                "project": project,
                "folded": section.is_folded,
                "rows": rows,
            })
        })
        .collect();
    let threads: serde_json::Map<String, Value> = index
        .threads
        .iter()
        .map(|(id, listed)| {
            let summary = &listed.summary;
            let profile = index.state.profiles.get(&summary.profile);
            let online = index
                .workers
                .get(&listed.worker)
                .is_some_and(|worker| worker.online);
            (
                id.to_string(),
                json!({
                    "title": summary.title,
                    "mark": mark(summary.mark()),
                    "project": listed.project,
                    "project_name": project_name(index, listed.project),
                    "worker": listed.worker,
                    "worker_name": device_name(index, listed.worker),
                    "online": online,
                    "agent": profile.map(|it| agent(it.harness)),
                    "profile_name": profile.map(|it| it.name.clone()),
                    "model": summary.choice.model,
                    "pinned": summary.pinned,
                    "archived": summary.archived.is_some(),
                    "question": summary.question.is_some(),
                    "running": summary.running,
                    "paused_until_ms": summary.paused_until_ms,
                    "sign_in": summary.sign_in,
                    "pr": summary.pr.as_ref().map(|pr| pr.number),
                    "parent": summary.parent,
                    "last_active_ms": summary.last_active_ms,
                }),
            )
        })
        .collect();
    let projects: Vec<Value> = index
        .state
        .projects
        .iter()
        .map(|(id, project)| json!({"id": id, "name": project.name}))
        .collect();
    let devices: Vec<Value> = index
        .state
        .devices
        .iter()
        .map(|(id, device)| {
            let worker = index.workers.get(id);
            let app = index.apps.get(id);
            json!({
                "id": id,
                "name": device.name,
                "kind": kind(device.kind),
                "gateway": device.gateway.is_some(),
                "you": *id == own,
                "online": worker.map(|it| it.online).or(app.map(|it| it.online)).unwrap_or(false),
                "system": worker.map(|it| it.system.clone()).or(app.map(|it| it.system.clone())).unwrap_or_default(),
                "release": worker.map(|it| it.release.clone()).or(app.map(|it| it.release.clone())).unwrap_or_default(),
            })
        })
        .collect();
    let profiles: Vec<Value> = index
        .state
        .profiles
        .iter()
        .map(|(id, profile)| json!({"id": id, "name": profile.name, "agent": agent(profile.harness)}))
        .collect();
    json!({
        "heard": "view",
        "sections": sections,
        "waiting": sidebar::waiting(index),
        "threads": threads,
        "projects": projects,
        "devices": devices,
        "profiles": profiles,
    })
}

pub fn names(index: &Index, own: DeviceId) -> Value {
    let devices: serde_json::Map<String, Value> = index
        .state
        .devices
        .iter()
        .map(|(id, device)| {
            let name = if *id == own {
                "this phone".to_owned()
            } else {
                device.name.clone()
            };
            (id.to_string(), Value::String(name))
        })
        .collect();
    let profiles: serde_json::Map<String, Value> = index
        .state
        .profiles
        .iter()
        .map(|(id, profile)| {
            (
                id.to_string(),
                json!({"agent": agent(profile.harness), "name": profile.name}),
            )
        })
        .collect();
    json!({"devices": devices, "profiles": profiles, "models": {}})
}
