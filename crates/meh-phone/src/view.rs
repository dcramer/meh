use crate::{
    profiles,
    services::{Doing, Services},
    session_state::Last,
    settings,
    sidebar::{self, SidebarPages},
    sign_ins, thread_info, todos,
};
use meh_client::{
    active_updates::{self, Mark, Row},
    automations,
    client_state::ClientState,
    devices::Shows,
    empty_states::{Moment, say},
    formatting,
    notifications::{self, History, Line, Security},
    now_ms,
    sidebar::Showing,
    spaces,
};
use meh_link::{
    api::{Index, Scope, automations::RunStatus},
    placement,
    shared::ToolOwner,
};
use meh_phone_api::{LastOpen, PhoneView, ProjectInfo};
use meh_proto::id::{DeviceId, ProjectId};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const WHAT_MANAGES: [&str; 4] = ["act", "button", "sign_in", "sign_in_button"];
const IF_IT_MANAGES: [&str; 2] = ["can_sign_in", "can_sign_in_again"];

fn only_to_read(shown: Value) -> Value {
    match shown {
        Value::Array(all) => all.into_iter().map(only_to_read).collect(),
        Value::Object(its) => {
            let its = its.into_iter().map(|(name, value)| {
                let value = match &*name {
                    name if WHAT_MANAGES.contains(&name) => Value::Null,
                    name if IF_IT_MANAGES.contains(&name) => json!(false),
                    _ => only_to_read(value),
                };
                (name, value)
            });
            Value::Object(its.collect())
        }
        shown => shown,
    }
}

fn lines(index: &Index, all: Vec<Line>) -> Vec<Value> {
    let said = all.into_iter().map(|line| {
        let mut said = json!(line);
        let logo = line.logo.as_ref();
        said["logo"] = json!(logo.map(|logo| crate::todos::drawing(index, logo)));
        said["is_unread"] = json!(line.is_unread());
        said["aloud"] = json!(line.aloud());
        said["takes_a_click"] = json!(line.takes_a_click());
        said["in_short"] = json!(line.security.as_ref().and_then(Security::in_short));
        said
    });
    said.collect()
}

fn updates(index: &Index, rows: &[Row]) -> Vec<Value> {
    let said = rows.iter().map(|row| {
        json!({
            "key": row.what.to_string(),
            "logo": crate::todos::drawing(index, &row.logo),
            "name": row.name,
            "version": row.version,
            "status": row.status(),
            "aloud": row.aloud(),
            "stage": match row.shows {
                Shows::Ready | Shows::Waiting => "waiting",
                Shows::Sending(_) | Shows::Restarting | Shows::Proving => "going",
                Shows::Updated => "done",
            },
            "share": row.percent().map(|percent| f64::from(percent) / 100.),
        })
    });
    said.collect()
}

fn mark(mark: Mark) -> &'static str {
    match mark {
        Mark::Turning => "turning",
        Mark::Waiting => "waiting",
    }
}

pub struct Context<'a> {
    pub own: DeviceId,
    pub showing: &'a Showing,
    pub page_project: Option<ProjectId>,
    pub last_project: Option<ProjectId>,
    pub history: Option<&'a History>,
    pub in_browser: Option<ToolOwner>,
    pub synced: bool,
    pub disconnected: bool,
    pub notify_finished: bool,
    pub last: &'a Last,
}

pub fn build(board: &ClientState, ctx: &Context<'_>) -> Value {
    let Context {
        own,
        showing,
        page_project,
        last_project,
        history,
        in_browser,
        synced,
        disconnected: _,
        notify_finished,
        last,
    } = *ctx;
    let (index, now) = (&*board.index, now_ms());
    let own_may = |scope: Scope| {
        meh_client::devices::may(index, own, meh_link::pairing::DeviceKind::Phone, scope)
    };
    let can_operate = own_may(Scope::Operate);
    let as_of = board.as_of();
    let underway = active_updates::rows(as_of.is_none().then_some(index), None);
    let here = showing
        .open
        .and_then(|id| index.threads.get(&id))
        .and_then(|its| its.target.project())
        .or(page_project);
    let pages = SidebarPages::of(index, here, last_project);
    let sections = sidebar::sections(board, ctx, can_operate, now);
    let can_create_space = can_operate && spaces::can_create(index);
    let threads = thread_info::all(board, showing, can_operate, now);
    let projects = index.state.projects.iter();
    let projects = projects.map(|(id, project)| (*id, project.name.clone()));
    let chats = index.state.chats.iter();
    let chats = chats.map(|(id, chat)| (id.as_project(), chat.name()));
    let projects: BTreeMap<_, _> = chats.chain(projects).collect();
    let projects = projects.into_iter();
    let projects = projects.map(|(id, name)| ProjectInfo { id, name });
    let manages = own_may(Scope::Manage);
    let profiles = profiles::list(index);
    let groups = placement::groups(&index.state);
    let agent_choices = profiles::agent_choices(&index.state);
    let todos = todos::view(index, own, in_browser, history, now);
    let gateway = board.link.as_ref().map(|link| link.paired().gateway);
    let devices = crate::devices::view(
        index,
        own,
        gateway,
        &board.gateway_name(),
        as_of.clone(),
        now,
    );
    let conversation_view = last.conversation_view();
    let was_here = last.left().is_some() && board.knows_a_list();
    let last = was_here.then(|| {
        let thread = last.thread().filter(|its| {
            index.threads.get(its).is_some_and(|listed| {
                !thread_info::is_hidden(index, *its) && !automations::is_unpromoted_run(listed)
            })
        });
        LastOpen {
            thread,
            is_covered: last.is_covered(),
        }
    });
    let automation_findings: Vec<Value> = automations::all_findings(index)
        .into_iter()
        .map(|finding| {
            let is_error = finding.status.is_failure() || finding.status == RunStatus::SkippedDrift;
            let summary = automations::finding_body(finding);
            let owner_name = automations::owner_name(index, finding.owner);
            let when = formatting::age(automations::finding_timestamp_ms(finding), now);
            let aloud = [
                finding.automation_name.as_str(),
                owner_name.as_str(),
                summary.as_str(),
                when.as_str(),
            ]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
            json!({
                "id": finding.id,
                "automation_id": finding.automation_id,
                "automation_name": finding.automation_name,
                "owner_name": owner_name,
                "thread": finding.thread_id,
                "is_error": is_error,
                "status_label": automations::describe_run_status(finding.status),
                "summary": summary,
                "when": when,
                "can_dismiss": can_operate,
                "aloud": aloud,
            })
        })
        .collect();
    let [profiles, todos] =
        [json!(profiles), todos].map(|all| if manages { all } else { only_to_read(all) });
    let stale = as_of.is_some() || !board.is_up_to_date();
    let doing = |owner| Doing::of(board, owner);
    let services = Services {
        in_browser,
        may: &own_may,
        doing: &doing,
        stale,
    };
    let connectors = settings::connectors(index, &services);
    let skill_sources = settings::skill_sources(index, manages, stale, now);
    let extensions = settings::extensions(index, &services);
    let settings_summary = settings::summary(settings::SummaryInputs {
        devices: &devices.devices,
        profiles: profiles.as_array().map_or(&[], Vec::as_slice),
        connectors: &connectors,
        skill_sources: &skill_sources,
        extensions: &extensions,
        manages,
        stale,
        notify_finished,
    });
    let mut words: Vec<_> = index.state.words.iter().collect();
    words.sort_by_key(|(word, _)| word.to_lowercase());
    let words: Vec<Value> = words
        .into_iter()
        .map(|(word, of)| json!({"word": word, "heard_as": of.heard_as}))
        .collect();
    let history_json = history.map(|all| {
        let days = all.days(index, now);
        let can_clear = days
            .iter()
            .any(|day| notifications::can_be_cleared(&day.lines));
        let has_todos = todos.as_array().is_some_and(|rows| !rows.is_empty());
        let has_findings = !all.is_security() && !automation_findings.is_empty();
        let is_empty = days.is_empty() && !has_todos && !has_findings;
        let not_yet = board.has_no_list_yet().filter(|_| is_empty);
        let ends_with = not_yet.or_else(|| all.ends_with(is_empty));
        let days = days.into_iter();
        let days = days.map(|day| json!({"name": day.name, "lines": lines(index, day.lines)}));
        let days: Vec<_> = days.collect();
        json!({
            "is_security": all.is_security(),
            "days": days,
            "complete": all.is_complete(),
            "can_clear": can_clear && !all.is_security(),
            "ends_with": ends_with,
        })
    });
    let now = now_ms();
    let typed = PhoneView {
        pages: pages.pinned,
        page_groups: pages.groups,
        unpinned_pages_unread: pages.unpinned_unread,
        pinned_artifacts: sidebar::pinned_artifacts(index, can_operate),
        sections,
        waiting: meh_client::sidebar::waiting(index),
        last,
        threads,
        projects: projects.collect(),
        devices,
        artifact_glyphs: meh_link::icons::GLYPHS
            .iter()
            .map(|glyph| (*glyph).to_owned())
            .collect(),
    };
    let mut view = json!({
        "heard": "view",
        "synced": synced,
        "greeting": say(Moment::NewThread, now),
        "illustration": board.illustrations.drawing(now),
        "all_quiet": say(Moment::AllQuiet, now_ms()),
        "workers": index.workers.len(),
        "conversation_view": conversation_view,
        "manages": manages,
        "can_operate": can_operate,
        "can_admin": own_may(Scope::Admin),
        "can_create_space": can_create_space,
        "words": words,
        "profiles": profiles,
        "todos": todos,
        "sign_ins": meh_client::sign_ins::wanted(index)
            .filter(|_| manages)
            .map(sign_ins::id)
            .collect::<Vec<_>>(),
        "groups": groups,
        "agent_choices": agent_choices,
        "ways_to_pay": profiles::ways_to_pay(&index.state),
        "news": notifications::news(index, own),
        "updates": updates(index, &underway),
        "updating": active_updates::mark(&underway).map(mark),
        "unread": lines(index, notifications::unread(index, now)),
        "automation_findings": automation_findings,
        "push_relay": !index.state.no_push_relay,
        "new_needs_project": board.drafts().needs_project(),
        "history": history_json,
    });
    if let (Some(map), Value::Object(typed)) = (view.as_object_mut(), json!(typed)) {
        map.extend(typed);
        map.insert("connectors".into(), json!(connectors));
        map.insert("skill_sources".into(), json!(skill_sources));
        map.insert("extensions".into(), json!(extensions));
        map.insert("settings".into(), settings_summary);
    }
    view
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search_results;
    use meh_client::{
        client_state::Stores, extensions::Pages, search, system::System, tabs::SpacePanel,
    };
    use meh_link::api::{
        DerivedStates, Listed, WorkerInfo,
        profiles::{ProfileState, Room},
        views::Inside,
    };
    use meh_proto::{
        event::PrStatus,
        extension::{InstalledExtension, Package},
        id::{SpaceId, ThreadId},
        profile::Harness,
        thread::ThreadTarget,
        ui::{PageUnread, Tone},
    };
    use meh_testing::PatchSummary as _;
    use std::collections::BTreeSet;

    fn found(
        index: &Index,
        typed: &str,
        looking: &search::Looking,
        now: u64,
        connected: bool,
        can_operate: bool,
    ) -> Value {
        json!(search_results::groups(
            index,
            typed,
            looking,
            now,
            connected,
            can_operate
        ))
    }

    fn board(index: &Index) -> ClientState {
        let (mut board, _) = ClientState::new(Stores::memory());
        board.index.beneath(|its| its.clone_from(index));
        board
    }

    #[test]
    fn it_finds_only_what_a_phone_can_open() {
        let index = Index::default();
        let titles = |typed| {
            let found = found(&index, typed, &search::Looking::default(), 0, true, true);
            let groups = found.as_array().unwrap().iter();
            let rows = groups.flat_map(|group| group["found"].as_array().unwrap());
            let titles = rows.map(|row| row["title"].as_str().unwrap().to_owned());
            titles.collect::<Vec<_>>()
        };
        assert_eq!(titles("notifications"), ["Inbox"]);
        assert_eq!(titles("activity"), [""; 0]);
        assert_eq!(titles(""), ["New thread", "Inbox"]);
        assert_eq!(titles("add a device"), [""; 0]);
        let settings = [
            "Connectors settings",
            "Devices settings",
            "General settings",
            "Profiles settings",
            "Skills settings",
        ];
        let mut found = titles("settings");
        found.sort();
        assert_eq!(found, settings);
        assert_eq!(titles("extensions"), ["Extensions settings"]);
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
        let profile_id = index.threads[&child].summary.profile;
        index.state.profiles.insert(
            profile_id,
            meh_link::shared::Profile {
                name: "Work Claude".into(),
                harness: Harness::ClaudeCode,
                account: meh_proto::profile::Account::Subscription {
                    email: None,
                    plan: None,
                    organization: None,
                },
                group: None,
            },
        );
        let showing = Showing {
            open: Some(child),
            ..Showing::default()
        };
        let last = Last::default();
        let view = build(
            &board(&index),
            &Context {
                own: DeviceId::made_at(9),
                showing: &showing,
                page_project: None,
                last_project: None,
                history: None,
                in_browser: None,
                synced: true,
                disconnected: false,
                notify_finished: true,
                last: &last,
            },
        );
        let rows = &view["sections"][0]["rows"];
        assert_eq!(rows.as_array().map(Vec::len), Some(1));
        assert_eq!(rows[0]["thread"], json!(parent));
        assert_eq!(rows[0]["is_working"], true);
        assert_eq!(rows[0]["state"], "working");
        assert_eq!(view["threads"][parent.to_string()]["top"], json!(parent));
        assert_eq!(view["threads"][child.to_string()]["top"], json!(parent));
        assert_eq!(view["threads"][parent.to_string()]["can_stop"], false);
        assert_eq!(view["threads"][child.to_string()]["can_stop"], true);
        let asks = |thread: ThreadId| &view["threads"][thread.to_string()]["asks_to_archive"];
        assert_eq!(asks(parent)["text"], "1 subthread is running.");
        assert_eq!(asks(child)["text"], "This thread is running.");
        let child_info = &view["threads"][child.to_string()];
        assert_eq!(child_info["in_another_project"], false);
        assert_eq!(child_info["profile"], json!(profile_id));
        assert_eq!(child_info["profile_name"], "Work Claude");
        assert_eq!(child_info["profile_says"], "Work Claude");
        assert_eq!(child_info["usage_says"], Value::Null);

        let mut says = |resets_at_ms: u64| {
            let room = Room::Left {
                percent: 9.0,
                window: "5-hour".into(),
                as_of_ms: now_ms(),
                resets_at_ms: Some(resets_at_ms),
            };
            let its = ProfileState {
                room,
                ..ProfileState::default()
            };
            let said_by_the_gateway = DerivedStates {
                profiles: [(profile_id, its)].into(),
                ..DerivedStates::default()
            };
            index.states = Some(said_by_the_gateway);
            let (own, showing, last) = (DeviceId::made_at(9), Showing::default(), Last::default());
            let view = build(
                &board(&index),
                &Context {
                    own,
                    showing: &showing,
                    page_project: None,
                    last_project: None,
                    history: None,
                    in_browser: None,
                    synced: true,
                    disconnected: false,
                    notify_finished: true,
                    last: &last,
                },
            );
            let its = &view["threads"][child.to_string()];
            ["profile_says", "usage_says"].map(|what| its[what].clone())
        };
        let low = [json!("Work Claude, 9% left"), json!("9% of 5-hour left")];
        assert_eq!(says(now_ms() + 3_600_000), low);
        assert_eq!(says(now_ms() - 1), [json!("Work Claude"), Value::Null]);
        assert_eq!(child_info["profile_icon"], "agent-claude");
        assert_eq!(child_info["model_name"], "Opus");
    }

    #[test]
    fn a_device_that_updates_isnt_away() {
        let (mut index, id) = (Index::default(), ThreadId::made_at(1));
        let listed = thread(ProjectId::made_at(1), "Fix it", None, true);
        let worker = listed.worker;
        index.threads.insert(id, listed);
        index.workers.insert(worker, WorkerInfo::default());
        let its = |index: &Index| {
            let (showing, last) = (Showing::default(), Last::default());
            let view = build(
                &board(index),
                &Context {
                    own: DeviceId::made_at(9),
                    showing: &showing,
                    page_project: None,
                    last_project: None,
                    history: None,
                    in_browser: None,
                    synced: true,
                    disconnected: false,
                    notify_finished: true,
                    last: &last,
                },
            );
            let thread = &view["threads"][id.to_string()];
            ["is_there", "worker_state"].map(|what| thread[what].clone())
        };
        assert_eq!(its(&index), [json!(false), json!("Offline")]);
        let info = index.workers.get_mut(&worker).expect("it's there");
        info.update.is_restarting = true;
        assert_eq!(its(&index), [json!(true), json!("Updating")]);
    }

    #[test]
    fn a_message_goes_out_at_a_time_only_when_its_limit_says_when() {
        let goes_out = |change: fn(&mut meh_proto::thread::Summary)| {
            let (mut index, id) = (Index::default(), ThreadId::made_at(1));
            let mut listed = thread(ProjectId::made_at(1), "Fix it", None, false);
            listed.changes(|summary| {
                summary.patch("paused_until_ms", 9);
                summary.patch("auto_resume", true);
                change(summary);
            });
            index.threads.insert(id, listed);
            let (showing, last) = (Showing::default(), Last::default());
            let view = build(
                &board(&index),
                &Context {
                    own: DeviceId::made_at(9),
                    showing: &showing,
                    page_project: None,
                    last_project: None,
                    history: None,
                    in_browser: None,
                    synced: true,
                    disconnected: false,
                    notify_finished: true,
                    last: &last,
                },
            );
            view["threads"][id.to_string()]["prompt"].clone()
        };
        let waits = format!(
            "Reply. Your message will be sent at {}",
            meh_client::formatting::clock(9)
        );
        assert_eq!(goes_out(|_| {}), json!(waits));
        assert_eq!(goes_out(|s| s.patch("auto_resume", false)), json!("Reply"));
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
        let view = found(
            &index,
            "token",
            &search::Looking::default(),
            3 * day,
            true,
            true,
        );
        assert_eq!(view[0]["name"], "Threads");
        let its = &view[0]["found"][0];
        assert_eq!(its["place"]["id"], json!(id));
        assert_eq!(
            (&its["mark"]["name"], &its["age"]),
            (&json!("archive"), &json!("3d"))
        );
        assert_eq!(its["is_archived"], true);

        let running_id = ThreadId::made_at(2);
        index
            .threads
            .insert(running_id, thread(project, "Active token job", None, true));
        let online = found(
            &index,
            "Active",
            &search::Looking::default(),
            3 * day,
            true,
            true,
        );
        assert_eq!(online[0]["found"][0]["mark"]["is_working"], true);
        let offline = found(
            &index,
            "Active",
            &search::Looking::default(),
            3 * day,
            false,
            true,
        );
        assert_eq!(offline[0]["found"][0]["mark"]["is_working"], false);
    }

    #[test]
    fn the_phone_has_every_icon_it_is_told_to_draw() {
        let index = Index::default();
        let groups = search::groups(
            &index,
            "e",
            &search::Looking::default(),
            &Pages::default(),
            0,
        );
        let found = groups.iter().flat_map(|group| &group.found);
        let places = found.filter_map(|found| found.icon.as_deref());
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
            "book-open",
            "layout-grid",
            "pin",
            "pinned",
            "pin-off",
        ];
        let pull_requests = PrStatus::ALL.map(meh_proto::pr::display::icon);
        let agents: Vec<String> = Harness::IN_MEH
            .into_iter()
            .map(meh_client::harness::agent_icon)
            .collect();
        let all: Vec<&str> = places
            .chain(systems)
            .chain(devices)
            .chain(pull_requests)
            .chain(meh_link::icons::GLYPHS.iter().copied())
            .chain(meh_link::api::permissions::ICONS)
            .chain([SpacePanel::Brief, SpacePanel::Memory, SpacePanel::Files].map(SpacePanel::icon))
            .chain(agents.iter().map(String::as_str))
            .collect();
        assert!(all.len() > systems.len() + devices.len());
        for icon in all {
            crate::tests::assert_drawing(icon);
        }
    }

    #[test]
    fn the_phone_has_the_icon_of_every_page_and_panel_we_ship() {
        let mut state = meh_link::shared::State::default();
        for name in meh_bundle::names() {
            let package = Package::new(meh_bundle::manifest(name), "");
            let kept = InstalledExtension::without_files(&package);
            state.extensions.insert(name.to_owned(), kept);
        }
        let places = state.views(&BTreeMap::new());
        let views = places
            .into_iter()
            .filter(|its| its.inside != Inside::Settings);
        let icons: Vec<_> = views.map(|its| its.icon).collect();
        assert!(!icons.is_empty());
        for icon in icons {
            crate::tests::assert_drawing(&icon);
        }
    }

    #[test]
    fn the_phone_draws_the_buttons_of_every_extension_we_ship() {
        let programs = meh_bundle::names().filter_map(|name| {
            let mut package = meh_bundle::package(name);
            package.files.remove("server.mjs")
        });
        let mut drawn = 0;
        for program in programs {
            for icon in program.split("icon: \"").skip(1) {
                let icon = icon.split('"').next().unwrap_or_default();
                crate::tests::assert_drawing(icon);
                drawn += 1;
            }
        }
        assert!(drawn > 0);
    }

    #[test]
    fn a_phone_that_doesnt_manage_sees_it_all_without_the_buttons() {
        let own = DeviceId::made_at(9);
        let shown = json!({"id": 1, "act": "update", "can_sign_in": true,
            "devices": [{"name": "gpu", "sign_in": 2, "can_sign_in_again": true}]});
        let read = json!({"id": 1, "act": null, "can_sign_in": false,
            "devices": [{"name": "gpu", "sign_in": null, "can_sign_in_again": false}]});
        assert_eq!(only_to_read(shown), read);

        let mut index = Index::default();
        let mut phone = meh_link::shared::Device::new(
            "phone".into(),
            meh_link::pairing::DeviceKind::Phone,
            meh_link::keys::DeviceKey::generate().public(),
        );
        let may = |index: &Index, what: &str| {
            let (showing, last) = (Showing::default(), Last::default());
            let view = build(
                &board(index),
                &Context {
                    own,
                    showing: &showing,
                    page_project: None,
                    last_project: None,
                    history: None,
                    in_browser: None,
                    synced: true,
                    disconnected: false,
                    notify_finished: true,
                    last: &last,
                },
            );
            view[what] == true
        };
        assert!(may(&index, "manages"), "an older gateway has no switches");
        index.state.devices.insert(own, phone.clone());
        assert!(may(&index, "manages"));
        assert!(
            !may(&index, "can_admin"),
            "a phone isn't an admin by itself"
        );
        phone.turn(Scope::Manage, false);
        phone.turn(Scope::Admin, true);
        index.state.devices.insert(own, phone);
        assert!(!may(&index, "manages"));
        assert!(may(&index, "can_admin"));
    }

    #[test]
    fn pinned_extension_pages_are_listed_in_the_phone_view() {
        let mut index = Index::default();
        let project = ProjectId::made_at(1);
        index
            .state
            .projects
            .insert(project, meh_link::shared::Project::default());
        let manifest = json!({
            "extensions": {
                "tools.meh": {
                    "api": 17,
                    "page": {
                        "name": "Board",
                        "icon": "kanban"
                    }
                }
            }
        })
        .to_string();
        let kept = InstalledExtension::without_files(&Package::new(manifest, ""));
        let ext_id: meh_proto::extension::ExtensionId = "board".parse().unwrap();
        index.state.extensions.insert("board".to_owned(), kept);
        index.state.pages_pinned.insert(ext_id, true);
        index.views = Some(index.state.views(&BTreeMap::new()));

        let (showing, last) = (Showing::default(), Last::default());
        let view = build(
            &board(&index),
            &Context {
                own: DeviceId::made_at(9),
                showing: &showing,
                page_project: None,
                last_project: None,
                history: None,
                in_browser: None,
                synced: true,
                disconnected: false,
                notify_finished: true,
                last: &last,
            },
        );
        let pages = view["pages"].as_array().expect("pages");
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0]["name"], "Board");
        assert_eq!(pages[0]["icon"], "kanban");
        assert_eq!(pages[0]["unread"], Value::Null);
        assert_eq!(
            (&pages[0]["extension_id"], &pages[0]["project"]),
            (&json!(ext_id), &json!(project))
        );

        index.pages_unread.insert(
            meh_proto::ui::PageKey::Project {
                project,
                extension: ext_id,
                page: None,
            },
            PageUnread {
                tone: Some(Tone::Warn),
            },
        );
        let view = build(
            &board(&index),
            &Context {
                own: DeviceId::made_at(9),
                showing: &showing,
                page_project: None,
                last_project: None,
                history: None,
                in_browser: None,
                synced: true,
                disconnected: false,
                notify_finished: true,
                last: &last,
            },
        );
        assert_eq!(view["pages"][0]["unread"], "warn");

        let second = ProjectId::made_at(2);
        index
            .state
            .projects
            .insert(second, meh_link::shared::Project::default());
        let view = build(
            &board(&index),
            &Context {
                own: DeviceId::made_at(9),
                showing: &showing,
                page_project: Some(second),
                last_project: Some(project),
                history: None,
                in_browser: None,
                synced: true,
                disconnected: false,
                notify_finished: true,
                last: &last,
            },
        );
        let pages = view["pages"].as_array().expect("pages");
        assert_eq!(
            (&pages[0]["extension_id"], &pages[0]["project"]),
            (&json!(ext_id), &json!(second))
        );
    }

    #[test]
    fn page_groups_and_unpinned_unread_are_listed_in_the_phone_view() {
        let mut index = Index::default();
        let project = ProjectId::made_at(1);
        index.state.projects.insert(
            project,
            meh_link::shared::Project {
                name: "meh".to_owned(),
                ..meh_link::shared::Project::default()
            },
        );
        let project_manifest = json!({
            "extensions": {
                "tools.meh": {
                    "api": 17,
                    "page": {
                        "name": "Graph",
                        "icon": "network"
                    }
                }
            }
        })
        .to_string();
        let account_manifest = json!({
            "extensions": {
                "tools.meh": {
                    "api": 19,
                    "name": "Sentry",
                    "pages": {
                        "issues": {
                            "name": "Issues",
                            "icon": "bug",
                            "of": "account"
                        },
                        "traces": {
                            "name": "Traces",
                            "icon": "activity",
                            "of": "account"
                        }
                    }
                }
            }
        })
        .to_string();
        let graph_id: meh_proto::extension::ExtensionId = "graph".parse().unwrap();
        let sentry_id: meh_proto::extension::ExtensionId = "sentry".parse().unwrap();
        let issues_id: meh_proto::extension::PageId = "issues".parse().unwrap();
        let traces_id: meh_proto::extension::PageId = "traces".parse().unwrap();
        index.state.extensions.insert(
            "graph".to_owned(),
            InstalledExtension::without_files(&Package::new(project_manifest, "")),
        );
        index.state.extensions.insert(
            "sentry".to_owned(),
            InstalledExtension::without_files(&Package::new(account_manifest, "")),
        );
        index
            .state
            .accounts
            .insert(sentry_id, meh_link::shared::SignedIn::default());
        index
            .state
            .named_pages_pinned
            .entry(sentry_id)
            .or_default()
            .insert(issues_id, true);
        index.pages_unread.insert(
            meh_proto::ui::PageKey::Account {
                extension: sentry_id,
                page: Some(issues_id),
            },
            PageUnread {
                tone: Some(Tone::Bad),
            },
        );
        index.pages_unread.insert(
            meh_proto::ui::PageKey::Account {
                extension: sentry_id,
                page: Some(traces_id),
            },
            PageUnread {
                tone: Some(Tone::Warn),
            },
        );
        index.views = Some(index.state.views(&BTreeMap::new()));

        let (showing, last) = (Showing::default(), Last::default());
        let view = build(
            &board(&index),
            &Context {
                own: DeviceId::made_at(9),
                showing: &showing,
                page_project: None,
                last_project: None,
                history: None,
                in_browser: None,
                synced: true,
                disconnected: false,
                notify_finished: true,
                last: &last,
            },
        );

        assert_eq!(view["unpinned_pages_unread"], "warn");
        let groups = view["page_groups"].as_array().expect("page_groups");
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0]["name"], "Across your projects");
        assert_eq!(groups[0]["pages"].as_array().map(Vec::len), Some(2));
        assert_eq!(groups[0]["pages"][0]["name"], "Issues");
        assert_eq!(groups[0]["pages"][0]["extension_id"], json!(sentry_id));
        assert_eq!(groups[0]["pages"][0]["page"], json!(issues_id));
        assert_eq!(groups[0]["pages"][0]["by"], "Sentry");
        assert_eq!(groups[0]["pages"][0]["is_pinned"], true);
        assert_eq!(groups[0]["pages"][0]["unread"], "bad");
        assert_eq!(groups[0]["pages"][1]["name"], "Traces");
        assert_eq!(groups[0]["pages"][1]["is_pinned"], false);
        assert_eq!(groups[0]["pages"][1]["unread"], "warn");

        assert_eq!(groups[1]["name"], "In meh");
        assert_eq!(groups[1]["pages"][0]["name"], "Graph");
        assert_eq!(groups[1]["pages"][0]["extension_id"], json!(graph_id));
        assert_eq!(groups[1]["pages"][0]["page"], Value::Null);
        assert_eq!(groups[1]["pages"][0]["is_pinned"], false);

        index
            .state
            .named_pages_pinned
            .entry(sentry_id)
            .or_default()
            .insert(traces_id, true);
        let view = build(
            &board(&index),
            &Context {
                own: DeviceId::made_at(9),
                showing: &showing,
                page_project: None,
                last_project: None,
                history: None,
                in_browser: None,
                synced: true,
                disconnected: false,
                notify_finished: true,
                last: &last,
            },
        );
        assert_eq!(view["unpinned_pages_unread"], Value::Null);
    }

    #[test]
    fn the_conversation_view_is_the_one_last_chosen() {
        let index = Index::default();
        let showing = Showing::default();
        let mut last = Last::default();
        let built = |last: &Last| {
            build(
                &board(&index),
                &Context {
                    own: DeviceId::made_at(9),
                    showing: &showing,
                    page_project: None,
                    last_project: None,
                    history: None,
                    in_browser: None,
                    synced: true,
                    disconnected: false,
                    notify_finished: true,
                    last,
                },
            )
        };

        assert_eq!(built(&last)["conversation_view"], "summary");
        last.set_shows_transcript(true);
        assert_eq!(built(&last)["conversation_view"], "transcript");
    }

    #[test]
    fn space_sidebar_artifacts_report_direct_pin_eligibility() {
        let mut index = Index::default();
        let project = ProjectId::made_at(1);
        let space = SpaceId::made_at(1);
        let space_thread = ThreadId::made_at(1);
        let device = DeviceId::made_at(1);
        index.spaces.insert(
            space,
            meh_link::api::SpaceSummary {
                thread_id: space_thread,
                owner_device_id: device,
                name: "Demo Space".into(),
                group: None,
                icon: None,
                linked_projects: BTreeSet::new(),
                inputs_rev: 0,
                has_begun: true,
                unavailable: false,
                deleting: false,
                memory_hash: None,
                files_rev: 0,
            },
        );
        let mut main = thread(project, "Demo Space", None, false);
        main.target = ThreadTarget::Space(space);
        index.threads.insert(space_thread, main);

        let space_art = meh_proto::id::ArtifactId::made_at(10);
        let thread_art = meh_proto::id::ArtifactId::made_at(11);
        let regular_thread = ThreadId::made_at(12);
        index.threads.insert(
            regular_thread,
            thread(project, "Regular Thread", None, false),
        );
        let mk = |id, name: &str, owner| meh_proto::artifact::ArtifactSummary {
            id,
            name: name.into(),
            kind: meh_proto::artifact::ArtifactKind::Widget,
            owner,
            owner_device: None,
            ownership_generation: 0,
            state_schema_version: 1,
            latest_version: 1,
            state_rev: 1,
            is_sandboxed: false,
            icon: None,
            has_errors: false,
            archived_at_ms: None,
            created_at_ms: 1,
            updated_at_ms: 1,
        };
        index
            .artifacts
            .insert(space_art, mk(space_art, "Space Artifact", space_thread));
        index.artifacts.insert(
            thread_art,
            mk(thread_art, "Thread Artifact", regular_thread),
        );

        let showing = Showing::default();
        let last = Last::default();
        let view = build(
            &board(&index),
            &Context {
                own: DeviceId::made_at(9),
                showing: &showing,
                page_project: None,
                last_project: None,
                history: None,
                in_browser: None,
                synced: true,
                disconnected: false,
                notify_finished: true,
                last: &last,
            },
        );
        let rows = view["sections"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|s| s["rows"].as_array().unwrap())
            .collect::<Vec<_>>();
        let space_row = rows
            .iter()
            .find(|r| r["thread"] == space_thread.to_string())
            .expect("space row");
        let space_entry = space_row["artifacts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == space_art.to_string())
            .expect("space artifact");
        assert_eq!(space_entry["menu"][1][0]["name"], "Pin");

        let regular_row = rows
            .iter()
            .find(|r| r["thread"] == regular_thread.to_string())
            .expect("regular thread row");
        assert_eq!(regular_row["total_artifacts"], 1);
        assert_eq!(regular_row["shows_artifacts"], false);
        let thread_entry = regular_row["artifacts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == thread_art.to_string())
            .expect("regular thread artifact");
        assert_eq!(thread_entry["menu"][1][0]["name"], "Pin");
        assert!(regular_row["artifact_overflow"].is_null());
    }
}
