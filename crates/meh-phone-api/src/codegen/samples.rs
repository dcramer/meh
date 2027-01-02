mod inbox;
mod profiles;
mod services;

use crate::*;
use meh_proto::{
    id::{ArtifactId, DeviceId, ProfileId, ProjectId, ThreadId},
    pr::display::{PrDisplay, Tone},
    thread::State,
};
use meh_testing::generated_file_is_current;

const FOLDER: &str = "../../android/app/src/test/resources/phone_api";
const DEVICE: &str = "01MB7GXXKJNHCTDAEGTVSGYPSS";
const THREAD: &str = "01MB7PZCP4K48AX857ANA442AE";
const OTHER_THREAD: &str = "01MB7PZCP4K48AX857ANA442A1";

fn text(words: &str) -> String {
    words.to_owned()
}

fn device() -> DeviceId {
    DEVICE.parse().unwrap()
}

fn thread() -> ThreadId {
    THREAD.parse().unwrap()
}

fn artifact() -> ArtifactId {
    THREAD.parse().unwrap()
}

fn project() -> ProjectId {
    THREAD.parse().unwrap()
}

fn profile() -> ProfileId {
    THREAD.parse().unwrap()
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
            says: text("It will disconnect immediately."),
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
        thread: thread(),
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

fn tile() -> ProjectIcon {
    ProjectIcon::Tile {
        label: text("M"),
        tint: 3,
        glyph: Some(text("rocket")),
        image: Some(ProjectImage {
            sum: text("sum"),
            fades_on_dark: true,
            fades_on_light: false,
        }),
    }
}

fn plain_tile() -> ProjectIcon {
    ProjectIcon::Tile {
        label: text("M"),
        tint: 0,
        glyph: None,
        image: None,
    }
}

fn pulls() -> PullRequests {
    let pull = |tone| PrDisplay {
        number: 12,
        title: text("Renew sessions"),
        is_open: true,
        url: text("https://example.com/12"),
        icon: "git-pull-request",
        tone,
        status: text("Ready"),
        says: text("Pull request 12, ready"),
    };
    let tones = [
        Tone::Quiet,
        Tone::Open,
        Tone::Failed,
        Tone::Queued,
        Tone::Merged,
    ];
    PullRequests {
        icon: text("git-pull-request"),
        tone: Tone::Open,
        words: text("5"),
        says: text("5 pull requests, 5 open"),
        each: tones.map(pull).into(),
    }
}

fn artifact_menus() -> Vec<Vec<Vec<ArtifactMenuItem>>> {
    let item = |action| ArtifactMenuItem {
        name: text("Do it"),
        icon: text("pin"),
        is_destructive: action == ArtifactMenuAction::Delete,
        action,
    };
    let inside = [
        ArtifactMenuAction::ShowHistory,
        ArtifactMenuAction::ViewSource,
        ArtifactMenuAction::ExportHtml,
        ArtifactMenuAction::Reload,
        ArtifactMenuAction::PauseInspection,
        ArtifactMenuAction::ResumeInspection,
    ];
    let all = [
        ArtifactMenuAction::Open,
        ArtifactMenuAction::Ask,
        ArtifactMenuAction::Pin { pinned: true },
        ArtifactMenuAction::MoveTo { thread: thread() },
        ArtifactMenuAction::Archive,
        ArtifactMenuAction::Restore,
        ArtifactMenuAction::Rename,
        ArtifactMenuAction::Settings,
        ArtifactMenuAction::OpenExtension {
            extension_id: text("own:share"),
        },
        ArtifactMenuAction::OpenThread { thread: thread() },
        ArtifactMenuAction::Submenu {
            groups: vec![inside.map(item).into()],
        },
        ArtifactMenuAction::Delete,
    ];
    vec![vec![], vec![all.map(item).into(), vec![]]]
}

fn sections() -> Vec<SidebarSection> {
    let least = SidebarRow {
        id: text("row:recent:1"),
        thread: thread(),
        title: text("Port the parser"),
        state: State::Quiet,
        is_working: false,
        is_for_you: false,
        aloud: text("Port the parser"),
        project_icon: ProjectIcon::Chat,
        asks: None,
        detail: String::new(),
        pr: None,
        moves: vec![],
        adopters: vec![],
        artifacts: vec![],
        total_artifacts: 0,
        shows_artifacts: false,
        artifact_overflow: None,
    };
    let moves = [MoveDirection::Up, MoveDirection::Down].map(|direction| RowMove {
        direction,
        words: text("Move"),
    });
    let most = SidebarRow {
        state: State::NeedsYou,
        is_working: true,
        is_for_you: true,
        project_icon: tile(),
        asks: Some(text("Which one?")),
        detail: text("3m"),
        pr: Some(pulls()),
        moves: moves.into(),
        adopters: vec![thread()],
        artifacts: vec![SidebarArtifact {
            id: artifact(),
            name: text("Latency"),
            icon: text("layout-grid"),
            has_errors: true,
            menu: artifact_menus().remove(1),
        }],
        total_artifacts: 7,
        shows_artifacts: true,
        artifact_overflow: Some(ArtifactOverflowAction::ShowMore { count: 2 }),
        ..least.clone()
    };
    vec![
        SidebarSection {
            id: text("recent"),
            name: text("Recent"),
            is_folded: false,
            hides: None,
            rows: vec![most, least],
        },
        SidebarSection {
            id: text("other"),
            name: text("Other"),
            is_folded: true,
            hides: Some(HiddenRows {
                state: State::Failed,
                says: text("1 failed"),
            }),
            rows: vec![],
        },
    ]
}

fn page_groups() -> Vec<SidebarPageGroup> {
    let page = |unread: Option<UnreadTone>| SidebarPage {
        id: text("sentry/issues"),
        extension_id: "sentry".parse().unwrap(),
        page: unread.map(|_| "issues".parse().unwrap()),
        project: unread.map(|_| project()),
        name: text("Issues"),
        by: unread.map(|_| text("Sentry")),
        icon: text("bug"),
        is_pinned: unread.is_some(),
        unread,
    };
    let unread = [
        UnreadTone::Bad,
        UnreadTone::Warn,
        UnreadTone::Good,
        UnreadTone::News,
    ];
    vec![SidebarPageGroup {
        name: text("Across your projects"),
        pages: unread
            .map(Some)
            .into_iter()
            .chain([None])
            .map(page)
            .collect(),
    }]
}

fn thread_infos() -> [ThreadInfo; 2] {
    let least = ThreadInfo {
        title: text("Port the parser"),
        project_name: text("calc"),
        project_icon: text("folder"),
        project_tile: None,
        space: None,
        worker_name: text("ci"),
        worker_icon: text("monitor"),
        worker_state: text("Offline"),
        is_there: false,
        is_online: false,
        prompt: text("Reply"),
        profile: profile(),
        profile_name: None,
        profile_icon: None,
        profile_says: None,
        usage_says: None,
        model_name: text("Large"),
        has_expired: false,
        can_stop: false,
        menu: vec![],
        asks_to_archive: None,
        pr: None,
        in_another_project: false,
        parent: None,
        parent_title: None,
        top: None,
    };
    let actions = [
        ThreadMenuAction::Stop,
        ThreadMenuAction::Pin { pinned: false },
        ThreadMenuAction::MarkRead,
        ThreadMenuAction::MarkUnread,
        ThreadMenuAction::Detach,
        ThreadMenuAction::Restore,
        ThreadMenuAction::Archive,
        ThreadMenuAction::Rename,
        ThreadMenuAction::SetGoal,
        ThreadMenuAction::PromoteToSpace,
    ];
    let menu = actions.map(|action| ThreadMenuItem {
        name: text("Do it"),
        icon: text("pin"),
        action,
    });
    let most = ThreadInfo {
        project_tile: Some(plain_tile()),
        space: Some(SpaceInfo {
            device_name: text("ci"),
            device_icon: text("monitor"),
            device_state: text("Online"),
            is_online: true,
            unavailable: Some(text("It's on a device that's gone.")),
            has_begun: true,
            picks_its_model: true,
            notice: Some(text("It starts on ci.")),
        }),
        is_there: true,
        is_online: true,
        profile_name: Some(text("Work")),
        profile_icon: Some(text("cpu")),
        profile_says: Some(text("40% left")),
        usage_says: Some(text("5% left")),
        has_expired: true,
        can_stop: true,
        menu: vec![menu.into()],
        asks_to_archive: Some(ArchiveQuestion {
            title: text("Archive it?"),
            text: text("It stops."),
            button: text("Archive"),
        }),
        pr: Some(pulls()),
        in_another_project: true,
        parent: Some(thread()),
        parent_title: Some(text("Launch")),
        top: Some(thread()),
        ..least.clone()
    };
    [least, most]
}

fn views() -> Vec<PhoneView> {
    let least = PhoneView {
        synced: false,
        greeting: text("What's next?"),
        illustration: text("night"),
        all_quiet: text("All quiet."),
        workers: 0,
        conversation_view: ConversationView::Summary,
        manages: false,
        can_operate: false,
        can_admin: false,
        can_create_space: false,
        new_needs_project: false,
        push_relay: false,
        pages: vec![],
        page_groups: vec![],
        unpinned_pages_unread: None,
        pinned_artifacts: vec![],
        sections: vec![],
        waiting: vec![],
        last: None,
        threads: BTreeMap::new(),
        projects: vec![],
        devices: DeviceList::default(),
        artifact_glyphs: vec![],
        groups: vec![],
        profiles: vec![],
        agent_choices: vec![],
        billing_options: BillingOptions {
            plans: vec![],
            oauth_providers: vec![],
            key_names: None,
            keys: vec![],
        },
        connectors: vec![],
        extensions: vec![],
        skill_sources: vec![],
        settings: services::settings(false),
        words: vec![],
        sign_ins: vec![],
        todos: vec![],
        news: None,
        unread: vec![],
        history: None,
        updates: vec![],
        updating: None,
        automation_findings: vec![],
    };
    let ids = [thread(), OTHER_THREAD.parse().unwrap()];
    let most = PhoneView {
        synced: true,
        greeting: text("What's next?"),
        illustration: text("night"),
        all_quiet: text("All quiet."),
        workers: 2,
        conversation_view: ConversationView::Transcript,
        manages: true,
        can_operate: true,
        can_admin: true,
        can_create_space: true,
        new_needs_project: true,
        push_relay: true,
        pages: page_groups().remove(0).pages,
        page_groups: page_groups(),
        unpinned_pages_unread: Some(UnreadTone::Warn),
        pinned_artifacts: vec![PinnedArtifact {
            id: artifact(),
            name: text("Latency"),
            icon: text("layout-grid"),
            menu: artifact_menus().remove(1),
        }],
        sections: sections(),
        waiting: vec![thread()],
        last: Some(LastOpen {
            thread: Some(thread()),
            is_covered: true,
        }),
        threads: ids.into_iter().zip(thread_infos()).collect(),
        projects: vec![ProjectInfo {
            id: project(),
            name: text("calc"),
        }],
        devices: device_lists().remove(1),
        artifact_glyphs: vec![text("house"), text("rocket")],
        groups: vec![text("Work")],
        profiles: profiles::profiles(),
        agent_choices: profiles::agent_choices(),
        billing_options: profiles::billing_options(),
        connectors: services::connectors(),
        extensions: services::extensions(),
        skill_sources: services::skill_sources(),
        settings: services::settings(true),
        words: vec![SpeechWord {
            word: text("Cramer"),
            heard_as: vec![text("Kramer")],
        }],
        sign_ins: vec![text("profile")],
        todos: inbox::todos(),
        news: Some(State::NeedsYou),
        unread: inbox::notifications(),
        history: Some(inbox::history()),
        updates: inbox::updates(),
        updating: Some(UpdateMark::Turning),
        automation_findings: inbox::automation_findings(),
    };
    let waits = PhoneView {
        updating: Some(UpdateMark::Waiting),
        ..least.clone()
    };
    vec![least, most, waits]
}

fn searches() -> Vec<SearchResults> {
    let message = FoundMessage {
        seq: 42,
        words: vec![text("parser")],
        icon: Some(text("terminal")),
        parts: [("port the ", false), ("parser", true)]
            .map(|(words, is_found)| FoundPart {
                text: text(words),
                is_found,
            })
            .into(),
    };
    let state = FoundMark::State {
        state: State::Working,
        is_working: true,
    };
    let least = FoundItem {
        place: FoundPlace::NewThread,
        title: text("New thread"),
        mark: FoundMark::Icon {
            name: text("new-thread"),
        },
        detail: String::new(),
        age: None,
        is_archived: false,
        message: None,
    };
    let of_thread = FoundItem {
        place: FoundPlace::Thread { id: thread() },
        mark: state,
        detail: text("calc"),
        age: Some(text("3m")),
        is_archived: true,
        message: Some(message),
        ..least.clone()
    };
    let of_project = FoundItem {
        place: FoundPlace::Project { id: project() },
        mark: FoundMark::Project { icon: tile() },
        ..least.clone()
    };
    let settings = [
        SettingsPage::General,
        SettingsPage::Devices,
        SettingsPage::Profiles,
        SettingsPage::Connectors,
        SettingsPage::Skills,
        SettingsPage::Extensions,
    ];
    let settings = settings.map(|page| FoundPlace::Settings { page });
    let places = [
        FoundPlace::Artifact {
            id: artifact(),
            name: text("Latency"),
        },
        FoundPlace::NewSpace,
        FoundPlace::Profile { id: profile() },
        FoundPlace::Device { id: device() },
        FoundPlace::Connector { id: text("sentry") },
        FoundPlace::SkillSource { from: text("home") },
        FoundPlace::Notifications,
        FoundPlace::Page {
            extension_id: "sentry".parse().unwrap(),
            page: Some("issues".parse().unwrap()),
            project: Some(project()),
        },
        FoundPlace::Page {
            extension_id: "graph".parse().unwrap(),
            page: None,
            project: None,
        },
    ];
    let others = places.into_iter().chain(settings).map(|place| FoundItem {
        place,
        ..least.clone()
    });
    vec![
        SearchResults {
            typed: text("zzz"),
            groups: vec![],
            empty: Some(text("No matches.")),
            note: Some(text("Older threads weren't searched.")),
        },
        SearchResults {
            typed: text("parser"),
            groups: vec![FoundGroup {
                name: text("Threads"),
                found: [least.clone(), of_thread, of_project]
                    .into_iter()
                    .chain(others)
                    .collect(),
            }],
            empty: None,
            note: None,
        },
    ]
}

fn thread_artifacts_sheets() -> Vec<ThreadArtifactsSheet> {
    vec![ThreadArtifactsSheet {
        thread: thread(),
        title: text("Launch"),
        artifacts: vec![
            ThreadArtifactItem {
                id: artifact(),
                name: text("Latency"),
                icon: text("layout-grid"),
                has_errors: true,
                is_archived: false,
                menu: artifact_menus().remove(1),
            },
            ThreadArtifactItem {
                id: OTHER_THREAD.parse().unwrap(),
                name: text("Old chart"),
                icon: text("chart-column"),
                has_errors: false,
                is_archived: true,
                menu: artifact_menus().remove(0),
            },
        ],
    }]
}

#[test]
fn kotlin_reads_what_rust_sends() {
    let samples = [
        ("gateway_status", serde_json::to_string_pretty(&statuses())),
        ("phone_view", serde_json::to_string_pretty(&views())),
        (
            "artifact_menu",
            serde_json::to_string_pretty(&artifact_menus()),
        ),
        ("search_results", serde_json::to_string_pretty(&searches())),
        ("device_load", serde_json::to_string_pretty(&loads())),
        (
            "thread_artifacts",
            serde_json::to_string_pretty(&thread_artifacts_sheets()),
        ),
    ];
    for (name, all) in samples {
        let all = all.unwrap();
        generated_file_is_current(&format!("{FOLDER}/{name}.json"), &format!("{all}\n"));
    }
}
