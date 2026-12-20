use crate::profiles;
use meh_client::{
    notifications::{self, History},
    now_ms,
    pleasantries::{Moment, say},
    project_name,
    pull_request::Drawn,
    search, sidebar,
    system::{System, device_icon},
};
use meh_link::{api::Index, pairing::DeviceKind, shared::Where};
use meh_proto::{id::DeviceId, thread::State};
use serde_json::{Value, json};

pub fn state(state: State) -> &'static str {
    match state {
        State::NeedsYou => "needs_you",
        State::Failed => "failed",
        State::Unread => "unread",
        State::Working => "working",
        State::Later => "later",
        State::Quiet => "quiet",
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

pub fn found(index: &Index, typed: &str, now: u64) -> Value {
    let groups = search::groups(index, typed, &search::Looking::default(), now);
    let groups = groups.into_iter().map(|group| {
        let found = group.found.into_iter().map(one_found);
        json!({"name": group.name, "found": found.collect::<Vec<_>>()})
    });
    groups.collect()
}

fn one_found(found: search::Found) -> Value {
    let place = match found.place {
        sidebar::Place::Thread(thread) => json!({"thread": thread}),
        sidebar::Place::Project(project) => json!({"project": project}),
        sidebar::Place::NewThread => json!({"new_thread": true}),
        sidebar::Place::Settings(page) => json!({"settings": page.name()}),
        sidebar::Place::Profile(id) => json!({"profile": id}),
        sidebar::Place::Notifications => json!({"notifications": true}),
        _ => json!({"elsewhere": true}),
    };
    let (title, icon) = (found.title, found.icon);
    match found.is {
        search::Is::Elsewhere { kind } => {
            json!({"place": place, "title": title, "icon": icon, "detail": kind})
        }
        search::Is::Thread(its) => json!({
            "place": place,
            "title": title,
            "icon": icon,
            "detail": its.within,
            "age": its.age,
            "archived": its.is_archived,
            "state": state(its.mark.0),
            "working": its.mark.1,
        }),
    }
}

pub fn build(
    index: &Index,
    own: DeviceId,
    showing: &sidebar::Showing,
    history: Option<&History>,
) -> Value {
    let now = now_ms();
    let sections: Vec<Value> = sidebar::sections(index, showing)
        .into_iter()
        .map(|section| {
            let (group, project) = match section.group {
                sidebar::Group::Pinned => ("pinned", None),
                sidebar::Group::Project(project) => ("project", Some(project)),
                sidebar::Group::Chats => ("project", index.state.chats().next()),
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
                        "pr": row.pr,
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
                    "project_icon": meh_client::project_icon(index, listed.project),
                    "worker": listed.worker,
                    "worker_name": device_name(index, listed.worker),
                    "worker_icon": icon(index, listed.worker),
                    "online": online,
                    "agent": profile.map(|it| it.harness.short_name()),
                    "profile_name": profile.map(|it| it.name.clone()),
                    "model": summary.choice.model,
                    "pinned": summary.pinned,
                    "archived": summary.archived.is_some(),
                    "question": summary.question.is_some(),
                    "stoppable": listed.status.can_stop,
                    "goes_out_at_ms": listed.status.your_message_goes_out_ms,
                    "pr": summary.pr.as_ref().map(Drawn::from),
                    "parent": summary.parent,
                    "parent_title": meh_client::parent(index, *id).map(|(_, title)| title),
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
                "worker": device.kind == DeviceKind::Computer,
                "agents": worker.map(|it| {
                    meh_proto::profile::Harness::ALL
                        .into_iter()
                        .filter(|harness| meh_link::place::presence(it, *harness) == meh_link::place::Presence::Here)
                        .map(meh_proto::profile::Harness::slug)
                        .collect::<Vec<_>>()
                }).unwrap_or_default(),
                "installing_agents": worker.map(|it| {
                    meh_proto::profile::Harness::ALL
                        .into_iter()
                        .filter(|harness| matches!(
                            meh_link::place::presence(it, *harness),
                            meh_link::place::Presence::Coming | meh_link::place::Presence::ComingOrFailed
                        ))
                        .map(meh_proto::profile::Harness::slug)
                        .collect::<Vec<_>>()
                }).unwrap_or_default(),
                "system": worker.map(|it| it.system.clone()).or(app.map(|it| it.system.clone())).unwrap_or_default(),
                "release": worker.map(|it| it.update.release.clone()).or(app.map(|it| it.release.clone())).unwrap_or_default(),
            })
        })
        .collect();
    let profiles = profiles::list(index);
    let groups = profiles::groups(index);
    let agent_choices = profiles::agent_choices();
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
        "groups": groups,
        "agent_choices": agent_choices,
        "news": notifications::news(index).map(state),
        "unread": notifications::unread(index, now),
        "history": history.map(|all| {
            let days = all.days(index, now);
            let can_clear = days.iter().any(|day| notifications::can_be_cleared(&day.lines));
            json!({"days": days, "complete": all.is_complete(), "can_clear": can_clear})
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::Listed;
    use meh_proto::{
        event::PrState,
        id::{ProjectId, ThreadId},
    };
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
        Listed::new(
            DeviceId::made_at(1),
            project,
            serde_json::from_value(summary).expect("a summary"),
        )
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
        let view = build(&index, DeviceId::made_at(9), &showing, None);
        let rows = &view["sections"][0]["rows"];
        assert_eq!(rows[0]["branches_go_on"], json!([]));
        assert_eq!(rows[0]["working"], false);
        assert_eq!(rows[1]["branches_go_on"], json!([false]));
        assert_eq!(rows[1]["working"], true);
        assert_eq!(rows[1]["state"], "working");
        assert_eq!(view["threads"][parent.to_string()]["stoppable"], false);
        assert_eq!(view["threads"][child.to_string()]["stoppable"], true);
    }

    #[test]
    fn a_message_goes_out_at_a_time_only_when_its_limit_says_when() {
        let goes_out = |change: fn(&mut meh_proto::thread::Summary)| {
            let (mut index, id) = (Index::default(), ThreadId::made_at(1));
            let mut listed = thread(ProjectId::made_at(1), "Fix it", None, false);
            listed.changes(|summary| {
                summary.pretend("paused_until_ms", 9);
                summary.pretend("auto_resume", true);
                change(summary);
            });
            index.threads.insert(id, listed);
            let showing = sidebar::Showing::default();
            let view = build(&index, DeviceId::made_at(9), &showing, None);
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
    fn an_archived_thread_that_was_found_has_its_icon_and_its_age() {
        let project = ProjectId::made_at(1);
        let mut index = Index::default();
        let mut old = thread(project, "Fix the token", None, false);
        old.summary.archived = Some(meh_proto::event::Archived::ByHand);
        old.summary.last_active_ms = 0;
        let id = ThreadId::made_at(1);
        index.threads.insert(id, old);
        let day = 24 * 60 * 60 * 1000;
        let view = found(&index, "token", 3 * day);
        assert_eq!(view[0]["name"], "Threads");
        let its = &view[0]["found"][0];
        assert_eq!(its["place"]["thread"], json!(id));
        assert_eq!(
            (&its["icon"], &its["age"]),
            (&json!("archive"), &json!("3d"))
        );
        assert_eq!(its["archived"], true);
    }

    #[test]
    fn the_phone_has_every_icon_it_is_told_to_draw() {
        let index = Index::default();
        let groups = search::groups(&index, "e", &search::Looking::default(), 0);
        let found = groups.iter().flat_map(|group| &group.found);
        let places = found.filter_map(|found| found.icon);
        let systems = System::ALL.map(System::icon);
        let devices = [
            "smartphone",
            "terminal",
            "laptop",
            "server",
            "plug",
            "folder",
            "bell",
            "check",
            "check-check",
            "archive",
            "archive-restore",
            "circle-dot",
            "chevron-left",
            "brush-cleaning",
            "log-in",
            "message-circle-question-mark",
            "circle-alert",
            "circle-check",
        ];
        let states = [
            PrState::Draft,
            PrState::Open,
            PrState::Merged,
            PrState::Closed,
        ];
        let pull_requests = states.map(meh_client::pull_request::icon);
        let anywhere = [place_icon(&index, &Where::Anywhere)];
        let all: Vec<_> = places
            .chain(systems)
            .chain(devices)
            .chain(anywhere)
            .chain(pull_requests)
            .collect();
        assert!(all.len() > systems.len() + devices.len());
        for icon in all {
            assert!(has_drawing(icon), "{icon} isn't in the phone's icons");
        }
    }

    #[test]
    fn the_phone_draws_the_buttons_of_every_extension_we_ship() {
        let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("../meh-extensions/extensions");
        let programs = std::fs::read_dir(all).expect("the extensions");
        let programs = programs.filter_map(|its| {
            let its = its.expect("an extension").path().join("server.mjs");
            std::fs::read_to_string(its).ok()
        });
        let mut drawn = 0;
        for program in programs {
            for icon in program.split("icon: \"").skip(1) {
                let icon = icon.split('"').next().unwrap_or_default();
                assert!(has_drawing(icon), "{icon} isn't in the phone's icons");
                drawn += 1;
            }
        }
        assert!(drawn > 0);
    }
}
