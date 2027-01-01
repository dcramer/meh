use crate::*;
use meh_proto::{
    id::{DeviceId, ThreadId},
    thread::State,
};
use meh_testing::generated_file_is_current;

const FOLDER: &str = "../../android/app/src/test/resources/phone_api";
const DEVICE: &str = "01MB7GXXKJNHCTDAEGTVSGYPSS";
const THREAD: &str = "01MB7PZCP4K48AX857ANA442AE";

fn text(words: &str) -> String {
    words.to_owned()
}

fn device() -> DeviceId {
    DEVICE.parse().unwrap()
}

fn statuses() -> Vec<GatewayStatus> {
    let least = |standing| GatewayStatus {
        standing,
        access_revoked: None,
        gateway: None,
        gateway_key: None,
        address: None,
        last_heard_ms: None,
        outbox_waiting: 0,
        you: None,
    };
    let (trouble, why) = (|| text("Can't reach atlas"), || text("Nothing answered."));
    let offline = |why, is_updating| Standing::Offline {
        trouble: trouble(),
        why,
        is_updating,
    };
    vec![
        least(Standing::Unpaired),
        least(Standing::Connecting),
        GatewayStatus {
            standing: Standing::Online,
            access_revoked: None,
            gateway: Some(text("atlas")),
            gateway_key: Some(text("key")),
            address: Some(text("https://atlas:7433")),
            last_heard_ms: Some(1_797_300_000_000),
            outbox_waiting: u32::MAX,
            you: Some(text("phone")),
        },
        least(offline(Some(why()), false)),
        least(offline(None, true)),
        GatewayStatus {
            access_revoked: Some(AccessRevoked::Blocked),
            ..least(Standing::Suspended { why: why() })
        },
        GatewayStatus {
            access_revoked: Some(AccessRevoked::Removed),
            ..least(Standing::Removed { why: why() })
        },
        least(Standing::TooOld {
            trouble: trouble(),
            why: why(),
        }),
    ]
}

fn needs() -> Vec<DeviceNeed> {
    let need = |state, sign_in, actions| DeviceNeed {
        words: text("Needs you"),
        state,
        sign_in,
        actions,
    };
    let action = |command| DeviceAction {
        label: text("Do it"),
        device: device(),
        command,
    };
    let question = text("copied_key");
    let all = [
        DeviceCommand::Settle { question },
        DeviceCommand::Suspend,
        DeviceCommand::Resume,
        DeviceCommand::Remove,
    ];
    let sign_in = SignInButton {
        to: text("profile"),
        label: text("Sign in"),
    };
    vec![
        need(State::NeedsYou, Some(sign_in), vec![]),
        need(State::NeedsYou, None, all.map(action).into()),
        need(State::Failed, None, vec![]),
        need(State::Unread, None, vec![]),
        need(State::Working, None, vec![]),
        need(State::Later, None, vec![]),
        need(State::Quiet, None, vec![]),
    ]
}

fn device_lists() -> Vec<DeviceList> {
    let least = DeviceInfo {
        id: device(),
        name: text("ci"),
        icon: text("monitor"),
        kind: None,
        gateway: false,
        you: false,
        is_online: false,
        suspended: false,
        worker: false,
        state: text("Script"),
        says: text("Script"),
        is_short: false,
        mark: None,
        needs: vec![],
        switches: vec![],
        can_change_scopes: false,
        can_rename: false,
        can_manage: false,
        removal: DeviceRemoval {
            says: text("It will disconnect immediately."),
            commands: vec![],
        },
        tags: vec![],
        agents: vec![],
        installing_agents: vec![],
        agent_names: String::new(),
        system: String::new(),
        graphics: None,
        release: String::new(),
    };
    let most = DeviceInfo {
        kind: Some(text("Phone")),
        gateway: true,
        you: true,
        is_online: true,
        suspended: true,
        worker: true,
        is_short: true,
        mark: Some(State::NeedsYou),
        needs: needs(),
        switches: vec![ClientSwitch {
            scope: text("manage"),
            title: text("Make changes"),
            detail: text("Profiles and connectors"),
            on: true,
        }],
        can_change_scopes: true,
        can_rename: true,
        can_manage: true,
        removal: DeviceRemoval {
            says: text("It's cut off right away."),
            commands: vec![text("meh setup uninstall")],
        },
        tags: vec![text("fast"), text("home")],
        agents: vec![text("one")],
        installing_agents: vec![text("two")],
        agent_names: text("One, Two (installing)"),
        system: text("macOS 26.1"),
        graphics: Some(text("None")),
        release: text("Build 1538"),
        ..least.clone()
    };
    vec![
        DeviceList::default(),
        DeviceList {
            devices: vec![most, least],
            says: text("As of 5 minutes ago"),
            is_old: true,
        },
    ]
}

fn loads() -> Vec<DeviceLoad> {
    let meter = |kind, needs_you| LoadMeter {
        kind,
        name: text("Memory"),
        value: text("18 GB left"),
        percent: 42,
        note: text("Of 64 GB"),
        is_short: needs_you,
        needs_you,
    };
    let line = || LoadThread {
        thread: THREAD.parse::<ThreadId>().unwrap(),
        title: text("Port the parser"),
        about: text("calc"),
        says: text("30%"),
    };
    let threads = |lines| LoadThreads {
        heading: text("Busiest threads"),
        none: text("No thread is busy"),
        lines,
    };
    let day = |split, steps, lines| LoadDay {
        title: text("Last 24 hours"),
        has_data: true,
        split,
        scale: LoadScale {
            top: text("100%"),
            middle: text("50%"),
            bottom: text("0"),
        },
        times: vec![text("10:00"), text("16:00")],
        steps,
        threads: threads(lines),
    };
    let split = |threads: Option<&str>| LoadSplit {
        threads: threads.map(text),
        others: threads.map(text),
    };
    let step = LoadStep {
        threads: 0.25,
        others: 0.5,
    };
    let least = DeviceLoad {
        device: device(),
        is_old: false,
        opens_on: LoadKind::Memory,
        beside: None,
        why_none: None,
        meters: vec![],
        report: None,
    };
    let report = LoadDetails {
        cpu: day(
            Some(split(Some("20%"))),
            vec![None, Some(step)],
            vec![line()],
        ),
        memory: day(Some(split(None)), vec![], vec![]),
        disk: LoadDisk {
            title: text("Used by meh"),
            total: text("3 GB"),
            of_used: text("of 300 GB used"),
            parts: vec![DiskPart {
                name: text("Worktrees"),
                size: text("2 GB"),
                share: 0.75,
            }],
            threads: threads(vec![line()]),
        },
        cleaned: Some(CleanedUp {
            freed: text("30 GB in 7 days"),
            threads: vec![line()],
        }),
        has_threads: true,
    };
    let bare = LoadDetails {
        cpu: day(None, vec![], vec![]),
        cleaned: None,
        has_threads: false,
        ..report.clone()
    };
    vec![
        least.clone(),
        DeviceLoad {
            is_old: true,
            why_none: Some(text("Can't reach atlas.")),
            report: Some(bare),
            ..least.clone()
        },
        DeviceLoad {
            opens_on: LoadKind::Disk,
            beside: Some(text("3 of 8 agents running")),
            meters: vec![
                meter(LoadKind::Cpu, false),
                meter(LoadKind::Memory, false),
                meter(LoadKind::Disk, true),
            ],
            report: Some(report),
            ..least
        },
    ]
}

#[test]
fn kotlin_reads_what_rust_sends() {
    let samples = [
        ("gateway_status", serde_json::to_string_pretty(&statuses())),
        ("device_list", serde_json::to_string_pretty(&device_lists())),
        ("device_load", serde_json::to_string_pretty(&loads())),
    ];
    for (name, all) in samples {
        let all = all.unwrap();
        generated_file_is_current(&format!("{FOLDER}/{name}.json"), &format!("{all}\n"));
    }
}
