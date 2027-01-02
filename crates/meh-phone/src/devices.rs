use crate::{sign_ins, thread_info::device_icon as icon};
use meh_client::{
    device_alerts::{self, About, why_suspended},
    devices::{self, hardware},
    formatting::capital,
    todos,
};
use meh_link::{
    api::{
        Index, Scope, WorkerInfo,
        agents::Presence,
        devices::{DeviceIs, DeviceState},
        sign_ins::SignInTo,
    },
    pairing::DeviceKind,
    release::name as version_name,
    shared::Device,
    system_load::ResourcePressure,
    trust_alert::TrustAlert,
};
use meh_phone_api::{
    ClientSwitch, DeviceAction, DeviceCommand, DeviceInfo, DeviceList, DeviceNeed, DeviceRemoval,
    SignInButton,
};
use meh_proto::{id::DeviceId, profile::Harness, thread::State};

fn need(state: State, words: String) -> DeviceNeed {
    DeviceNeed {
        words,
        state,
        sign_in: None,
        actions: vec![],
    }
}

pub(crate) fn question_actions(
    index: &Index,
    own: DeviceId,
    device: DeviceId,
    about: TrustAlert,
) -> Vec<DeviceAction> {
    let asks = device_alerts::all(index, own);
    let Some(ask) = asks
        .into_iter()
        .find(|ask| ask.device == device && ask.about == About::Concern(about))
    else {
        return vec![];
    };
    let can_answer_others = index.may_answer.contains(&own);
    ask.answers
        .into_iter()
        .filter_map(|answer| {
            let allowed = match answer {
                device_alerts::Answer::Remove if device == own => true,
                device_alerts::Answer::Remove
                | device_alerts::Answer::Suspend
                | device_alerts::Answer::Settle(_) => can_answer_others,
                device_alerts::Answer::Update
                | device_alerts::Answer::RunNoThreads
                | device_alerts::Answer::SignIn(_) => false,
            };
            if !allowed {
                return None;
            }
            let label = device_alerts::label(answer, ask.about).trim_end_matches('…');
            let command = match answer {
                device_alerts::Answer::Settle(concern) => DeviceCommand::Settle {
                    question: concern.name().to_owned(),
                },
                device_alerts::Answer::Suspend => DeviceCommand::Suspend,
                device_alerts::Answer::Remove => DeviceCommand::Remove,
                _ => return None,
            };
            Some(DeviceAction {
                label: label.to_owned(),
                device,
                command,
            })
        })
        .collect()
}

fn sign_ins_on(index: &Index, id: DeviceId, its: &DeviceState) -> Vec<DeviceNeed> {
    let open = index.todos.iter();
    let open = open.filter(|todo| !todo.is_put_off || todo.runs_nothing);
    let needs = open.filter_map(|todo| {
        let to = todo.what.sign_in()?;
        let SignInTo::Profile { profile, on } = to else {
            return None;
        };
        let is_here = match on {
            Some(on) => on == id,
            None => its.wants_sign_in == Some(profile),
        };
        let account = &index.state.profiles.get(&profile)?.account;
        let words = todos::signed_out(index, profile, &[id]).filter(|_| is_here)?;
        Some(DeviceNeed {
            sign_in: Some(SignInButton {
                to: sign_ins::id(to),
                label: meh_client::sign_ins::button(account).to_owned(),
            }),
            ..need(State::NeedsYou, words)
        })
    });
    needs.collect()
}

fn questions_about(index: &Index, id: DeviceId, own: DeviceId) -> Vec<DeviceNeed> {
    let its = index.questions.iter().filter(|it| it.device == id);
    let its = its.filter(|it| id != own || it.about != TrustAlert::Joined);
    its.map(|it| DeviceNeed {
        actions: question_actions(index, own, id, it.about),
        ..need(
            State::NeedsYou,
            device_alerts::under_its_name(About::Concern(it.about)).to_owned(),
        )
    })
    .collect()
}

fn failures(index: &Index, id: DeviceId, its: &DeviceState, now: u64) -> Vec<DeviceNeed> {
    let problems = its.problems.iter().map(|problem| capital(problem));
    let update = index.update_of(id).filter(|update| update.has_failed());
    let update = update.map(|update| devices::what_it_waits_for(index, &update, now));
    let all = problems.chain(update);
    all.map(|words| need(State::Failed, words)).collect()
}

struct Needs {
    first: Option<DeviceNeed>,
    all: Vec<DeviceNeed>,
}

fn needs(index: &Index, id: DeviceId, own: DeviceId, gateway: Option<DeviceId>, now: u64) -> Needs {
    let its = index.device(id);
    if its.is == DeviceIs::Suspended {
        let can_manage = devices::can_manage_device(index, own, gateway, id);
        let unblock = can_manage.then_some(DeviceAction {
            label: "Unblock".to_owned(),
            device: id,
            command: DeviceCommand::Resume,
        });
        let suspended = index.state.devices.get(&id).and_then(|it| it.suspended);
        let all = suspended.map(|suspended| DeviceNeed {
            actions: unblock.into_iter().collect(),
            ..need(State::NeedsYou, why_suspended(&suspended).to_owned())
        });
        let all = all.into_iter().collect();
        return Needs { first: None, all };
    }
    let mut all = sign_ins_on(index, id, &its);
    all.extend(questions_about(index, id, own));
    let disk = its.is_short_of(ResourcePressure::Disk);
    let disk = disk.then(|| need(State::NeedsYou, ResourcePressure::Disk.words().to_owned()));
    let failures = failures(index, id, &its, now);
    let first = all.first().cloned().or(disk);
    let first = first.or_else(|| failures.first().cloned());
    all.extend(failures);
    Needs { first, all }
}

fn state(index: &Index, id: DeviceId, device: &Device, now: u64) -> String {
    let its = index.device(id);
    let was_open = index.apps.contains_key(&id);
    if devices::is_worker(index, id) {
        return devices::since_when(&its, now);
    }
    match device.kind {
        DeviceKind::Script if !was_open && its.is != DeviceIs::Suspended => "Script".to_owned(),
        _ => devices::seen(&its, now),
    }
}

pub fn online(index: &Index) -> String {
    let all = index.state.devices.iter();
    let computers: Vec<_> = all
        .filter(|(id, _)| devices::is_worker(index, **id))
        .collect();
    let is_online = |(id, _): &&(&DeviceId, &Device)| index.device(**id).is_online();
    share_of(
        computers.iter().filter(is_online).count(),
        computers.len(),
        "online",
    )
}

pub fn share_of(some: usize, all: usize, are: &str) -> String {
    match all {
        0 => String::new(),
        _ if some == all => format!("{all} {are}"),
        _ => format!("{some} of {all} {are}"),
    }
}

fn activity(index: &Index, id: DeviceId, device: &Device) -> String {
    let running = match index.running_on(id) {
        0 if device.no_threads => "doesn't run threads".to_owned(),
        0 => "nothing running".to_owned(),
        1 => "1 thread running".to_owned(),
        running => format!("{running} threads running"),
    };
    match index.device(id).short_of.first() {
        Some(short) => format!("{}, {running}", short.words()),
        None => capital(&running),
    }
}

pub fn view(
    index: &Index,
    own: DeviceId,
    gateway: Option<DeviceId>,
    gateway_name: &str,
    as_of: Option<String>,
    now: u64,
) -> DeviceList {
    let mut devices = list(index, own, gateway, gateway_name, now);
    if !devices::may(index, own, DeviceKind::Phone, Scope::Manage) {
        for need in devices.iter_mut().flat_map(|its| &mut its.needs) {
            need.sign_in = None;
        }
    }
    DeviceList {
        devices,
        is_old: as_of.is_some(),
        says: as_of.unwrap_or_else(|| online(index)),
    }
}

fn list(
    index: &Index,
    own: DeviceId,
    gateway: Option<DeviceId>,
    gateway_name: &str,
    now: u64,
) -> Vec<DeviceInfo> {
    let all = index.state.devices.iter();
    let mut all: Vec<_> = all
        .map(|(id, device)| one(index, *id, device, own, gateway, gateway_name, now))
        .collect();
    all.sort_by_cached_key(|it| {
        let needs_you = it.mark == Some(State::NeedsYou);
        (!needs_you, !it.gateway, it.name.to_lowercase())
    });
    all
}

fn one(
    index: &Index,
    id: DeviceId,
    device: &Device,
    own: DeviceId,
    gateway: Option<DeviceId>,
    gateway_name: &str,
    now: u64,
) -> DeviceInfo {
    let (worker, app) = (index.workers.get(&id), index.apps.get(&id));
    let is_worker = devices::is_worker(index, id);
    let its = index.device(id);
    let needs = needs(index, id, own, gateway, now);
    let needs_you = (its.needs_you && id != own).then_some(State::NeedsYou);
    let is_away = is_worker && its.is == DeviceIs::Offline;
    let reason = needs.first.as_ref().filter(|_| !is_away);
    let agents = |are: fn(Presence) -> bool| {
        let all = index.state.agents();
        let all = all.filter(|harness| are(its.presence(*harness)));
        all.collect::<Vec<_>>()
    };
    let here = agents(|is| is == Presence::Here);
    let coming = agents(Presence::is_on_its_way);
    let state = state(index, id, device, now);
    let says = match reason {
        Some(first) => first.words.clone(),
        None if is_worker && its.is_online() => activity(index, id, device),
        None => state.clone(),
    };
    let slugs = |of: &[Harness]| of.iter().map(|it| it.slug().to_owned()).collect();
    let coming_names = coming
        .iter()
        .map(|of| format!("{} (installing)", of.name()));
    let agent_names = here.iter().map(|of| of.name().to_owned());
    let agent_names: Vec<_> = agent_names.chain(coming_names).collect();
    let system = worker.map(|it| &it.system).or(app.map(|it| &it.system));
    let system = system.map(|system| devices::system_name(system));
    let system = worker.and_then(hardware::system).or(system);
    let release = worker.map(|it| &it.update.release);
    let release = release.or(app.map(|it| &it.release));
    let nothing_said = WorkerInfo::default();
    let graphics = || hardware::graphics(worker.unwrap_or(&nothing_said));
    let graphics = is_worker.then(graphics);
    let switches = devices::client_switches(index, id).into_iter();
    let switches = switches.map(|item| ClientSwitch {
        scope: item.scope.name().to_owned(),
        title: item.title.to_owned(),
        detail: item.detail.to_owned(),
        on: item.on,
    });
    let removal = devices::Removal::of(index, own, id, false, gateway_name);
    let commands = removal.commands.into_iter().map(|(_, command)| command);
    let kind = (!is_worker).then(|| devices::client_kind_label(device.kind));
    DeviceInfo {
        id,
        name: device.name.clone(),
        icon: icon(index, id).to_owned(),
        kind: kind.map(str::to_owned),
        gateway: device.gateway.is_some(),
        you: id == own,
        is_online: its.is_online() || id == own,
        suspended: its.is == DeviceIs::Suspended,
        worker: is_worker,
        state,
        says,
        is_short: its.is_online() && !its.short_of.is_empty(),
        mark: needs.first.as_ref().map(|first| first.state).or(needs_you),
        needs: needs.all,
        switches: switches.collect(),
        can_change_scopes: devices::can_change_scopes(index, own, id),
        can_rename: devices::may(index, own, DeviceKind::Phone, Scope::Admin),
        can_manage: devices::can_manage_device(index, own, gateway, id),
        removal: DeviceRemoval {
            says: removal.says,
            commands: commands.collect(),
        },
        tags: index.tags_of(id).into_iter().collect(),
        agents: slugs(&here),
        installing_agents: slugs(&coming),
        agent_names: agent_names.join(", "),
        system: system.unwrap_or_default().to_owned(),
        graphics,
        release: release
            .map(|release| capital(&version_name(release)))
            .unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client_mock::{Mock, Pacing, Scenario};
    use meh_link::{
        api::{AppInfo, Scope, members::Question},
        hardware::Hardware,
        keys::DeviceKey,
        system_load::{Capacity, SystemLoad},
        trust_alert::Suspended,
    };

    const NOW: u64 = 1_797_300_000_000;
    const HOUR: u64 = 60 * 60 * 1000;

    struct Bench {
        index: Index,
        laptop: DeviceId,
        app: DeviceId,
        phone: DeviceId,
        script: DeviceId,
    }

    fn bench() -> Bench {
        let [laptop, app, phone, script] = [1, 2, 3, 4].map(DeviceId::made_at);
        let mut index = Index::default();
        for (id, name, kind) in [
            (laptop, "MacBook", DeviceKind::Computer),
            (app, "MacBook", DeviceKind::App),
            (phone, "iPhone", DeviceKind::Phone),
            (script, "ci", DeviceKind::Script),
        ] {
            let device = Device::new(name.into(), kind, DeviceKey::generate().public());
            index.state.devices.insert(id, device);
        }
        let mut worker = WorkerInfo {
            online: true,
            system: "macos".into(),
            ..WorkerInfo::default()
        };
        worker.update.release = "0.1.1-dev.1538+ed7e7f5".into();
        worker.agents.installed = vec![Harness::ClaudeCode.name().into()];
        index.workers.insert(laptop, worker);
        for (id, online, system) in [(app, false, "macos"), (phone, true, "ios")] {
            let info = AppInfo {
                online,
                seen_ms: NOW - 5 * HOUR,
                release: "0.1.1".into(),
                system: system.into(),
                ..AppInfo::default()
            };
            index.apps.insert(id, info);
        }
        Bench {
            index,
            laptop,
            app,
            phone,
            script,
        }
    }

    fn its(bench: &Bench, id: DeviceId) -> DeviceInfo {
        let all = list(&bench.index, bench.phone, None, "MacBook", NOW);
        let its = all.into_iter().find(|it| it.id == id);
        its.expect("it's listed")
    }

    #[test]
    fn a_device_says_what_removing_it_does() {
        let bench = bench();
        let removal = |id| its(&bench, id).removal.clone();
        let worker = removal(bench.laptop);
        assert!(worker.says.contains("lose the keys"));
        assert_eq!(worker.commands, ["meh setup uninstall"]);
        let app = removal(bench.app);
        assert!(app.says.starts_with("It will disconnect"));
        assert_eq!(app.commands, [""; 0]);
        let own = removal(bench.phone);
        assert!(own.says.contains("a link from MacBook"));
        assert_eq!(own.commands, ["meh setup code"]);
    }

    #[test]
    fn a_closed_app_was_seen_and_only_a_computer_is_offline() {
        let mut bench = bench();
        assert_eq!(its(&bench, bench.laptop).state, "Online");
        assert_eq!(its(&bench, bench.app).state, "Seen 5 hours ago");
        assert_eq!(its(&bench, bench.phone).state, "Connected");
        assert_eq!(its(&bench, bench.script).state, "Script");
        assert_eq!(online(&bench.index), "1 online");

        let worker = bench.index.workers.get_mut(&bench.laptop).unwrap();
        (worker.online, worker.gone_ms) = (false, Some(NOW - HOUR));
        let state = its(&bench, bench.laptop).state.clone();
        assert!(state.starts_with("Offline since "));
        assert_eq!(online(&bench.index), "0 of 1 online");

        let script = bench.index.state.devices.get_mut(&bench.script).unwrap();
        let (since_ms, why) = (1, None);
        script.suspended = Some(Suspended { since_ms, why });
        assert_eq!(its(&bench, bench.script).state, "Blocked");
        assert_eq!(online(&Index::default()), "");
    }

    #[test]
    fn a_blocked_device_says_why_also_to_a_phone_that_cant_unblock_it() {
        let mut bench = bench();
        let mut blocked = |why, is_admin| {
            let devices = &mut bench.index.state.devices;
            let phone = devices.get_mut(&bench.phone).unwrap();
            phone.turn(Scope::Admin, is_admin);
            let suspended = Suspended { since_ms: 1, why };
            devices.get_mut(&bench.laptop).unwrap().suspended = Some(suspended);
            let needs = its(&bench, bench.laptop).needs.clone();
            assert_eq!(needs.len(), 1);
            let commands = needs[0].actions.iter().map(|it| &it.command);
            let can_unblock = commands.eq([&DeviceCommand::Resume]);
            (needs[0].words.clone(), can_unblock)
        };
        let cut_off = "The device can't connect until you unblock it.".to_owned();
        assert_eq!(blocked(None, true), (cut_off.clone(), true));
        assert_eq!(blocked(None, false), (cut_off, false));
        let (copied, _) = blocked(Some(TrustAlert::CopiedKey), true);
        assert!(
            copied.starts_with("The device's key was copied."),
            "{copied}"
        );
    }

    #[tokio::test]
    async fn a_device_says_what_it_needs_and_first_what_you_can_do() {
        let mock = Mock::new(Scenario::SignIns, Pacing::Instant);
        let link = mock.link(tokio::runtime::Handle::current());
        let index = link.index().await.unwrap();
        let all = list(&index, DeviceId::made_at(9), None, "MacBook", NOW);
        let studio = all.iter().find(|its| its.name == "studio").unwrap();
        assert_eq!(studio.mark, Some(State::NeedsYou));
        assert_eq!(studio.says, "Work Claude is signed out");
        let needs = &studio.needs;
        assert_eq!(needs.len(), 2);
        let sign_in = needs[0].sign_in.as_ref().unwrap();
        assert_eq!(sign_in.label, "Sign in");
        let to = sign_ins::named(&sign_in.to).unwrap();
        assert!(meh_client::sign_ins::wanted(&index).any(|its| its == to));
        let failed = "Codex isn't installed yet: the download failed. Retrying";
        assert_eq!((&*needs[1].words, needs[1].state), (failed, State::Failed));
        assert_eq!(needs[1].sign_in, None);
        let rest = all.iter().filter(|its| its.name != "studio");
        assert!(rest.clone().count() > 0);
        for its in rest {
            assert_eq!(its.mark, None);
        }
    }

    #[test]
    fn a_computer_says_what_its_doing_and_what_its_short_of() {
        let mut bench = bench();
        let says = |bench: &Bench| {
            let laptop = its(bench, bench.laptop);
            (laptop.says, laptop.is_short)
        };
        assert_eq!(says(&bench), ("Nothing running".to_owned(), false));
        let gigabytes = |left: u64| Capacity {
            left_bytes: left * 1_000_000_000,
            all_bytes: 1_000_000_000_000,
        };
        let load = SystemLoad {
            cores: 8,
            cpu_percent: 1,
            average: 0.1,
            memory: gigabytes(1),
            disk: gigabytes(900),
            most_turns: 4,
        };
        bench.index.loads.insert(bench.laptop, load);
        let low = "Low memory, nothing running".to_owned();
        assert_eq!(says(&bench), (low, true));
        bench.index.loads.clear();
        let laptop = bench.index.state.devices.get_mut(&bench.laptop).unwrap();
        laptop.no_threads = true;
        assert_eq!(says(&bench).0, "Doesn't run threads");
    }

    #[test]
    fn low_disk_is_a_reason_that_the_page_has_under_load() {
        let mut bench = bench();
        let room = |left_bytes| Capacity {
            left_bytes,
            all_bytes: 1_000_000_000_000,
        };
        let load = SystemLoad {
            cores: 8,
            cpu_percent: 1,
            average: 0.1,
            memory: room(900_000_000_000),
            disk: room(1_000_000_000),
            most_turns: 4,
        };
        bench.index.loads.insert(bench.laptop, load);
        let laptop = its(&bench, bench.laptop);
        assert_eq!(
            (laptop.mark, &*laptop.says),
            (Some(State::NeedsYou), "Low disk")
        );
        assert_eq!(laptop.needs, []);
    }

    #[test]
    fn a_question_is_a_reason_but_not_whether_this_app_joined() {
        let mut bench = bench();
        for (device, about) in [
            (bench.script, TrustAlert::CopiedKey),
            (bench.phone, TrustAlert::Joined),
        ] {
            bench.index.questions.push(Question {
                device,
                about,
                since_ms: 1,
                answers: vec![],
            });
        }
        assert_eq!(its(&bench, bench.script).says, "Duplicate key");
        let phone = its(&bench, bench.phone);
        assert_eq!((phone.mark, &*phone.says), (None, "Connected"));
    }

    #[test]
    fn a_computer_thats_off_says_so_before_anything_else() {
        let mut bench = bench();
        let worker = bench.index.workers.get_mut(&bench.laptop).unwrap();
        (worker.online, worker.gone_ms) = (false, Some(NOW - HOUR));
        bench.index.questions.push(Question {
            device: bench.laptop,
            about: TrustAlert::Outdated,
            since_ms: 1,
            answers: vec![],
        });
        let laptop = its(&bench, bench.laptop);
        assert_eq!(laptop.mark, Some(State::NeedsYou));
        assert_eq!(laptop.says, laptop.state);
        assert!(laptop.says.starts_with("Offline"));
        assert_eq!(laptop.needs[0].words, "Needs an update");
    }

    #[test]
    fn a_devices_facts_are_names_and_not_what_programs_call_them() {
        let bench = bench();
        let laptop = its(&bench, bench.laptop);
        assert_eq!(laptop.system, "macOS");
        assert_eq!(laptop.release, "Build 1538");
        assert_eq!(laptop.agents, ["claude"]);
        assert_eq!(laptop.agent_names, "Claude Code");
        assert_eq!(laptop.graphics.as_deref(), Some("Unknown"));
        assert_eq!(its(&bench, bench.phone).system, "iOS");
        assert_eq!(its(&bench, bench.phone).graphics, None);
        assert_eq!(its(&bench, bench.app).release, "0.1.1");
    }

    #[test]
    fn a_computer_says_which_system_and_graphics_it_has() {
        let mut bench = bench();
        let worker = bench.index.workers.get_mut(&bench.laptop).unwrap();
        worker.hardware = Some(Hardware {
            system: Some("macOS 26.1".into()),
            gpus: Some(vec![]),
            ..Hardware::default()
        });
        let laptop = its(&bench, bench.laptop);
        assert_eq!(laptop.system, "macOS 26.1");
        assert_eq!(laptop.graphics.as_deref(), Some("None"));
        bench.index.workers.clear();
        let laptop = its(&bench, bench.laptop);
        assert_eq!(laptop.graphics.as_deref(), Some("Unknown"));
    }

    #[test]
    fn the_gateway_is_first_then_they_go_by_name() {
        let mut bench = bench();
        let laptop = bench.index.state.devices.get_mut(&bench.laptop).unwrap();
        laptop.name = "zeus".into();
        laptop.gateway = Some(meh_link::shared::Gateway {
            addresses: vec![],
            on_a_vpn: vec![],
            only_lead_out: vec![],
            certificate: meh_link::pairing::Bytes(vec![0; 32]),
        });
        let all = list(&bench.index, bench.phone, None, "MacBook", NOW);
        let names: Vec<_> = all.iter().map(|its| its.name.clone()).collect();
        assert_eq!(names, ["zeus", "ci", "iPhone", "MacBook"]);
    }

    #[test]
    fn clients_list_their_switches_and_admin_phones_can_change_them_and_answer_questions() {
        let mut bench = bench();
        bench.index.questions.push(Question {
            device: bench.app,
            about: TrustAlert::Joined,
            since_ms: 1,
            answers: vec![
                meh_link::api::members::Answer::Remove,
                meh_link::api::members::Answer::Settle,
            ],
        });
        let app = its(&bench, bench.app);
        assert!(!app.can_change_scopes);
        assert!(!app.can_rename);
        assert!(!app.can_manage);
        assert_eq!(app.switches.len(), 3);
        assert_eq!(app.needs[0].actions, []);

        bench
            .index
            .state
            .devices
            .get_mut(&bench.phone)
            .unwrap()
            .turn(meh_link::api::Scope::Admin, true);
        bench.index.may_answer = bench.index.state.may_answer();
        let app = its(&bench, bench.app);
        assert!(app.can_change_scopes);
        assert!(app.can_rename);
        assert!(app.can_manage);
        assert_eq!(app.needs[0].actions.len(), 2);
        let own = its(&bench, bench.phone);
        assert!(!own.can_change_scopes);
        assert!(own.can_rename);
        assert!(!own.can_manage);
    }
}
