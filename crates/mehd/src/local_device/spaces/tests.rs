use super::*;
use crate::{
    local_device::tests::with_a_thread,
    test_worker::{local_device, restart_local_device},
};
use meh_link::{
    api::gateway_rpc,
    shared::{Connector, LegacyScope, McpServer, Profile, Project, SpaceRef, State},
};
use meh_proto::{
    content::Block,
    event::{Archived, Event, ModelChoice},
    id::{ConnectorId, MessageId, ProfileId},
    profile::{Account, Harness},
};
use std::fs;

struct Bench {
    folder: meh_testing::TestDir,
    device: LocalDevice,
    space: SpaceId,
    thread: ThreadId,
}

fn profile_id() -> ProfileId {
    format!("{:026}", 1).parse().unwrap()
}

fn inputs(brief: &str, inputs_rev: u64) -> SpaceInputs {
    SpaceInputs {
        name: "Launch".into(),
        linked_projects: BTreeSet::new(),
        brief: brief.into(),
        inputs_rev,
    }
}

impl Bench {
    async fn new() -> Self {
        let folder = meh_testing::TestDir::new();
        let device = local_device(&folder);
        let space = SpaceId::made_at(1);
        let mut state = State::default();
        let profile = Profile {
            name: "Codex".into(),
            harness: Harness::Codex,
            account: Account::key("sk-1234"),
            group: None,
        };
        state.profiles.insert(profile_id(), profile);
        device.set_state(state);
        device.worker().hold_turns();
        let made = device.create_space_folder(space, inputs("Ship it", 1));
        made.await.unwrap();
        Self {
            folder,
            device,
            space,
            thread: ThreadId::made_at(5),
        }
    }

    fn at(&self, path: &str) -> PathBuf {
        self.device.space_folder(self.space).path().join(path)
    }

    fn agents_md(&self) -> String {
        fs::read_to_string(self.at("AGENTS.md")).unwrap()
    }

    fn asked(&self, message: MessageId) -> StartSpace {
        StartSpace {
            space: self.space,
            thread: self.thread,
            message,
            profile: profile_id(),
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            content: vec![Block::text("Plan it")],
            inputs: inputs("Ship it", 1),
            reply_to: None,
        }
    }

    async fn starts(&self) -> ThreadId {
        let asked = self.asked(MessageId::made_at(1));
        self.device.start_space(asked, None).await.unwrap()
    }

    fn events(&self, thread: ThreadId) -> Vec<Event> {
        self.device.worker().after(thread, 0, 100).unwrap()
    }

    fn memory_changes(&self, thread: ThreadId) -> usize {
        let events = self.events(thread).into_iter();
        let changes = events.filter(|its| matches!(its.kind, EventKind::MemoryChanged { .. }));
        changes.count()
    }

    fn writes(&self, text: &str) {
        fs::write(self.at("MEMORY.md"), text).unwrap();
    }
}

#[tokio::test]
async fn a_space_starts_in_its_folder_with_what_the_person_set() {
    let bench = Bench::new().await;
    assert!(bench.agents_md().contains("## Brief\n\nShip it\n"));
    let thread = bench.starts().await;
    let worker = bench.device.worker();
    assert!(worker.is_space(thread));
    assert_eq!(worker.target(thread).unwrap(), bench.space.into());
    assert_eq!(
        worker.habitat(thread).unwrap().work_dir(),
        bench.device.space_folder(bench.space).path()
    );
    let summary = worker.summary(thread).unwrap();
    assert_eq!(summary.title, "Launch");
    let folders = bench.device.info().spaces;
    assert!(folders.is_supported && folders.folders == [bench.space].into());
}

#[tokio::test]
async fn its_instructions_name_linked_projects_with_their_repositories() {
    let bench = Bench::new().await;
    let [web, notes] = [1, 2].map(ProjectId::made_at);
    let mut state = bench.device.state();
    for (id, name, remote) in [
        (web, "web", Some("git@github.com:acme/web.git")),
        (notes, "notes", None),
    ] {
        let project = Project {
            name: name.into(),
            remote: remote.map(str::to_owned),
            ..Project::default()
        };
        state.projects.insert(id, project);
    }
    bench.device.set_state(state);
    let linked = SpaceInputs {
        linked_projects: [web, notes].into(),
        ..inputs("Ship it", 2)
    };
    let all = [(bench.space, linked)].into();
    bench.device.use_space_inputs(all).await.unwrap();
    bench.device.prepare_space(bench.space).unwrap();
    let text = bench.agents_md();
    let linked = "## Linked projects\n\n- notes\n- web (acme/web)\n";
    assert!(text.contains(linked), "{text}");
}

#[tokio::test]
async fn it_has_the_tools_of_its_linked_projects_connectors_while_theyre_linked() {
    let bench = Bench::new().await;
    let thread = bench.starts().await;
    let [web, api, calc] = [1, 2, 3].map(ProjectId::made_at);
    let mut state = bench.device.state();
    for (id, group) in [(web, None), (api, None), (calc, Some("Work".to_owned()))] {
        let project = Project {
            group,
            ..Project::default()
        };
        state.projects.insert(id, project);
    }
    let service = |name: &str| McpServer::Http {
        url: format!("https://{name}.example/mcp"),
        secrets: BTreeMap::new(),
        sign_in: false,
    };
    let program = McpServer::Command {
        command: "node".into(),
        args: vec![],
        secrets: vec![],
    };
    let connectors = [
        ("web", web, service("web")),
        ("api", api, service("api")),
        ("calc", calc, service("calc")),
        ("program", web, program),
    ];
    for (at, (name, project, server)) in (1..).zip(connectors) {
        let connector = Connector {
            name: name.into(),
            server,
            used_in: LegacyScope::Project(project).into(),
        };
        state.connectors.insert(ConnectorId::made_at(at), connector);
    }
    for (linked, expected) in [
        (&[][..], &[][..]),
        (&[web], &["web"]),
        (&[web, api, calc], &["web", "api"]),
        (&[api], &["api"]),
        (&[], &[]),
    ] {
        let space = SpaceRef {
            linked_projects: linked.iter().copied().collect(),
            ..SpaceRef::default()
        };
        state.spaces.insert(bench.space, space);
        bench.device.set_state(state.clone());
        let servers = bench.device.servers(thread).into_iter();
        let names: BTreeSet<_> = servers.map(|its| its.name).collect();
        let expected: BTreeSet<_> = expected.iter().map(|its| (*its).to_owned()).collect();
        assert_eq!(names, expected, "{linked:?}");
    }
}

#[tokio::test]
async fn a_space_that_began_only_gets_the_message() {
    let bench = Bench::new().await;
    let thread = bench.starts().await;
    let messages = || {
        let events = bench.events(thread).into_iter();
        let said = events.filter(|its| matches!(its.kind, EventKind::UserMessage { .. }));
        said.count()
    };
    let (first, other) = (MessageId::made_at(7), MessageId::made_at(8));
    let before = messages();
    for (message, more) in [(first, 1), (first, 1), (other, 2)] {
        let again = bench.device.start_space(bench.asked(message), None);
        assert_eq!(again.await.unwrap(), thread);
        assert_eq!(messages(), before + more, "each comes once");
    }
    assert_eq!(bench.device.worker().all().unwrap().len(), 1);
}

#[tokio::test]
async fn what_the_person_set_is_known_after_a_restart_without_a_gateway() {
    let bench = Bench::new().await;
    let all = |brief, rev| BTreeMap::from([(bench.space, inputs(brief, rev))]);
    let device = &bench.device;
    device.use_space_inputs(all("Wait", 3)).await.unwrap();
    device.cache_space_inputs(all("Too late", 2), true).unwrap();
    let again = restart_local_device(device);
    let prepared = again.prepare_space(bench.space).unwrap();
    assert_eq!(prepared.inputs_rev, 3);
    assert!(bench.agents_md().contains("Wait"));
    let unknown = again.prepare_space(SpaceId::made_at(2)).unwrap_err();
    assert_eq!(unknown, NOT_KNOWN);
}

#[tokio::test]
async fn a_space_is_renamed_with_its_thread() {
    let bench = Bench::new().await;
    let thread = bench.starts().await;
    let renamed = SpaceInputs {
        name: "Big launch".into(),
        ..inputs("Ship it", 2)
    };
    let all = [(bench.space, renamed)].into();
    bench.device.use_space_inputs(all).await.unwrap();
    let summary = bench.device.worker().summary(thread).unwrap();
    assert_eq!(summary.title, "Big launch");
}

#[tokio::test]
async fn a_memory_that_changed_is_noted_once_without_making_it_unread() {
    let bench = Bench::new().await;
    let thread = bench.starts().await;
    let device = &bench.device;
    let notes = async || device.note_changed_memory(bench.space).await.unwrap();
    notes().await;
    assert_eq!(bench.memory_changes(thread), 0);
    let before = device.worker().summary(thread).unwrap();
    bench.writes("Fridays");
    notes().await;
    notes().await;
    assert_eq!(bench.memory_changes(thread), 1);
    let after = device.worker().summary(thread).unwrap();
    assert_eq!(after.unread, before.unread);
    assert_eq!(after.last_active_ms, before.last_active_ms);
}

#[tokio::test]
async fn your_own_change_of_the_memory_isnt_noted() {
    let bench = Bench::new().await;
    let thread = bench.starts().await;
    let device = &bench.device;
    let empty = meh_link::icons::sum_of(b"");
    let written = device.write_space_memory(bench.space, "Mondays".into(), empty);
    assert_eq!(written.await.unwrap().text, "Mondays");
    device.note_changed_memory(bench.space).await.unwrap();
    assert_eq!(bench.memory_changes(thread), 0, "the person did that");
}

#[tokio::test]
async fn a_deleted_space_takes_its_thread_and_folder_along() {
    let bench = Bench::new().await;
    let thread = bench.starts().await;
    bench.writes("Fridays");
    for _ in 0..2 {
        let deleted = bench.device.delete_space_folder(bench.space);
        deleted.await.unwrap();
        assert!(!bench.device.space_folder(bench.space).path().exists());
        assert!(bench.device.worker().local(thread).is_err());
    }
    assert!(bench.device.info().spaces.folders.is_empty());
    assert!(bench.device.prepare_space(bench.space).is_err());
}

#[tokio::test]
async fn a_space_is_deleted_while_its_thread_is() {
    let bench = Bench::new().await;
    let thread = bench.starts().await;
    let (thread, space) = tokio::join!(
        bench.device.worker().delete(thread),
        bench.device.delete_space_folder(bench.space),
    );
    thread.unwrap();
    space.unwrap();
    assert!(!bench.device.space_folder(bench.space).path().exists());
}

#[tokio::test]
async fn what_a_space_started_stays_open_when_its_archived() {
    let bench = Bench::new().await;
    let space = bench.starts().await;
    let child = with_a_thread(&bench.device, &bench.folder).await;
    let worker = bench.device.worker();
    let parent = Some(meh_proto::event::Sender {
        thread: space,
        title: "Launch".into(),
    });
    let below = EventKind::ParentChanged { parent };
    worker.record(child, below).await.unwrap();
    assert_eq!(worker.summary(child).unwrap().parent, Some(space));
    bench.device.archive(space, Archived::ByHand).await.unwrap();
    assert_eq!(worker.summary(child).unwrap().archived, None);
    assert!(worker.summary(space).unwrap().archived.is_some());
}

#[tokio::test]
async fn a_link_opens_only_what_is_in_the_spaces_own_folder() {
    let bench = Bench::new().await;
    let thread = bench.starts().await;
    let other = SpaceId::made_at(2);
    let made = bench.device.create_space_folder(other, inputs("", 1));
    made.await.unwrap();
    fs::write(bench.at("files/plan.md"), "Plan").unwrap();
    let theirs = bench.device.space_folder(other).path().join("MEMORY.md");
    let link = bench.at("files/link.md");
    std::os::unix::fs::symlink(&theirs, &link).unwrap();
    let opens = |path: PathBuf| bench.device.file_at(thread, path).is_ok();
    assert!(opens(bench.at("files/plan.md")) && opens(bench.at("MEMORY.md")));
    assert!(!opens(theirs.clone()) && !opens(link.clone()));
    assert!(!opens(bench.device.home().0.join("threads.db")));
    let follows = |space: SpaceId, rel: &str| {
        let folder = bench.device.space_folder(space).path().to_owned();
        let checked = bench
            .device
            .check_in_folder_path(thread, &folder, rel, true);
        checked.is_ok()
    };
    assert!(follows(bench.space, "files/plan.md"));
    assert!(!follows(other, "MEMORY.md"));
}

#[tokio::test]
async fn an_order_with_all_spaces_replaces_what_each_was_told() {
    let bench = Bench::new().await;
    let spaces = [(bench.space, inputs("", 1))].into();
    let gateway_rpc::Spaces { spaces } = gateway_rpc::Spaces { spaces };
    bench.device.use_space_inputs(spaces).await.unwrap();
    bench.device.prepare_space(bench.space).unwrap();
    assert!(!bench.agents_md().contains("## Brief"));
}

#[tokio::test]
async fn apply_newer_space_inputs_ignores_stale_revisions_and_keeps_newer_title() {
    let bench = Bench::new().await;
    let thread = bench.starts().await;
    let newer = SpaceInputs {
        name: "Newer launch".into(),
        ..inputs("Newer brief", 3)
    };
    bench
        .device
        .use_space_inputs([(bench.space, newer)].into())
        .await
        .unwrap();
    let stale = SpaceInputs {
        name: "Stale launch".into(),
        ..inputs("Stale brief", 2)
    };
    let applied = bench
        .device
        .apply_newer_space_inputs(bench.space, stale)
        .await
        .unwrap();
    assert!(!applied);
    assert_eq!(
        bench.device.worker().summary(thread).unwrap().title,
        "Newer launch"
    );
    let prepared = bench.device.prepare_space(bench.space).unwrap();
    assert_eq!(prepared.inputs_rev, 3);
    assert!(bench.agents_md().contains("Newer brief"));
}
