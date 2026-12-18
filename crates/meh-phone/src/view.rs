use meh_client::{
    now_ms,
    pleasantries::{Moment, say},
    project_name, sidebar,
    system::{System, device_icon},
};
use meh_link::{api::Index, shared::Where};
use meh_proto::id::DeviceId;
use serde_json::{Value, json};

pub fn state(state: sidebar::State) -> &'static str {
    match state {
        sidebar::State::NeedsYou => "needs_you",
        sidebar::State::Failed => "failed",
        sidebar::State::Unread => "unread",
        sidebar::State::Working => "working",
        sidebar::State::Later => "later",
        sidebar::State::Quiet => "quiet",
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

fn icon(index: &Index, device: DeviceId) -> &'static str {
    device_icon(index, device, System::of(index, device))
}

pub fn place_icon(index: &Index, on: &Where) -> &'static str {
    match on {
        Where::Computer { id } => icon(index, *id),
        Where::Anywhere | Where::Tag { .. } => "globe",
    }
}

pub fn build(index: &Index, own: DeviceId, showing: &sidebar::Showing) -> Value {
    let sections: Vec<Value> = sidebar::sections(index, showing)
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
                    let beside = row.project_beside_title();
                    json!({
                        "beside": beside,
                        "thread": row.thread,
                        "title": row.title,
                        "state": state(row.state),
                        "working": row.is_working,
                        "says": row.says,
                        "branches_go_on": row.branches_go_on,
                        "project": row.project,
                        "detail": row.detail,
                        "lasted": row.background.and_then(|it| it.lasted(now_ms())),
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
                    "project": listed.project,
                    "project_name": project_name(index, listed.project),
                    "worker": listed.worker,
                    "worker_name": device_name(index, listed.worker),
                    "worker_icon": icon(index, listed.worker),
                    "online": online,
                    "agent": profile.map(|it| agent(it.harness)),
                    "profile_name": profile.map(|it| it.name.clone()),
                    "model": summary.choice.model,
                    "pinned": summary.pinned,
                    "archived": summary.archived.is_some(),
                    "question": summary.question.is_some(),
                    "goes_out_at_ms": summary.your_message_goes_out_at_ms(),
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
                "icon": icon(index, *id),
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
        "greeting": say(Moment::NewThread, now_ms()),
        "all_quiet": say(Moment::AllQuiet, now_ms()),
        "workers": index.workers.len(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::Listed;
    use meh_proto::id::{ProjectId, ThreadId};
    use meh_testing::Pretend as _;
    use std::path::Path;

    const ICONS: &str = "../../ios/Meh/Assets.xcassets/Icons";

    fn has_drawing(icon: &str) -> bool {
        let at = format!("{ICONS}/{icon}.imageset/{icon}.svg");
        Path::new(env!("CARGO_MANIFEST_DIR")).join(at).exists()
    }

    fn thread(project: ProjectId, title: &str, parent: Option<ThreadId>, running: bool) -> Listed {
        let summary = json!({
            "seq": 1, "title": title, "profile": meh_proto::id::ProfileId::made_at(1),
            "choice": {"model": "opus", "effort": null}, "parent": parent, "running": running,
            "question": null, "waiting_since_ms": null, "paused_until_ms": null,
            "auto_resume": false, "failed": false, "pr": null,
            "usage": meh_proto::event::Usage::default(), "last_active_ms": 0,
        });
        Listed {
            worker: DeviceId::made_at(1),
            project,
            summary: serde_json::from_value(summary).expect("a summary"),
        }
    }

    #[test]
    fn a_row_says_what_the_desktop_draws_from() {
        let mut index = Index::default();
        let project = ProjectId::made_at(1);
        let (parent, child) = (ThreadId::made_at(1), ThreadId::made_at(2));
        index
            .threads
            .insert(parent, thread(project, "Above", None, false));
        index
            .threads
            .insert(child, thread(project, "Below", Some(parent), true));
        index
            .state
            .projects
            .insert(project, meh_link::shared::Project::default());
        let showing = sidebar::Showing {
            open: Some(child),
            ..sidebar::Showing::default()
        };
        let view = build(&index, DeviceId::made_at(9), &showing);
        let rows = &view["sections"][0]["rows"];
        assert_eq!(rows[0]["branches_go_on"], json!([]));
        assert_eq!(rows[0]["working"], false);
        assert_eq!(rows[1]["branches_go_on"], json!([false]));
        assert_eq!(rows[1]["working"], true);
        assert_eq!(rows[1]["state"], "working");
    }

    #[test]
    fn a_message_goes_out_at_a_time_only_when_its_limit_says_when() {
        let goes_out = |change: fn(&mut meh_proto::thread::Summary)| {
            let (mut index, id) = (Index::default(), ThreadId::made_at(1));
            let mut listed = thread(ProjectId::made_at(1), "Fix it", None, false);
            listed.summary.pretend("paused_until_ms", 9);
            listed.summary.pretend("auto_resume", true);
            change(&mut listed.summary);
            index.threads.insert(id, listed);
            let view = build(&index, DeviceId::made_at(9), &sidebar::Showing::default());
            view["threads"][id.to_string()]["goes_out_at_ms"].clone()
        };
        assert_eq!(goes_out(|_| {}), json!(9));
        assert_eq!(goes_out(|s| s.pretend("auto_resume", false)), json!(null));
        assert_eq!(goes_out(|s| s.pretend("tries_again", true)), json!(null));
        let cut_off = |s: &mut meh_proto::thread::Summary| {
            s.pretend("cut_off", meh_proto::event::CutOff::Meh);
        };
        assert_eq!(goes_out(cut_off), json!(null));
    }

    #[test]
    fn the_phone_has_every_icon_it_is_told_to_draw() {
        let index = Index::default();
        let found = sidebar::jump(&index, "e", 0);
        let places = found.iter().filter_map(|found| found.place.icon(&index));
        let systems = System::ALL.map(System::icon);
        let devices = [
            "smartphone",
            "terminal",
            "laptop",
            "server",
            "plug",
            "folder",
        ];
        let anywhere = [place_icon(&index, &Where::Anywhere)];
        let all: Vec<_> = places
            .chain(systems)
            .chain(devices)
            .chain(anywhere)
            .collect();
        assert!(all.len() > systems.len() + devices.len());
        for icon in all {
            assert!(has_drawing(icon), "{icon} isn't in the phone's icons");
        }
    }
}
