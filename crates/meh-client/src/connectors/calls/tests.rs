use super::*;
use crate::connectors::tests::{on_a_computer, remote, with};
use meh_link::{
    api::{ConnectorUse, Listed, WorkerInfo, calls::Call as Told},
    keys::DeviceKey,
    pairing::{DeviceKind, Introduction},
};
use meh_proto::{
    event::{Event, EventKind, ModelChoice},
    id::{ProfileId, ProjectId},
    thread::Summary,
};

const NOW: u64 = 40 * 24 * 60 * 60 * 1000;

fn has_a_thread(index: &mut Index, title: &str) -> ThreadId {
    let kind = EventKind::Created {
        title: title.into(),
        profile: ProfileId::made_at(1),
        choice: ModelChoice {
            model: "m".into(),
            effort: None,
        },
        parent: None,
        is_sandboxed: false,
    };
    let created = Event {
        seq: 1,
        at_ms: 1,
        kind,
    };
    let listed = Listed::new(
        DeviceId::made_at(1),
        ProjectId::made_at(1),
        Summary::start(&created).unwrap(),
    );
    let thread = ThreadId::made_at(1);
    index.threads.insert(thread, listed);
    thread
}

fn told(thread: ThreadId, took_ms: u64, error: Option<&str>) -> OnADevice {
    let call = Told {
        thread,
        did: Did {
            tool: "find\u{202e}_ticket".into(),
            at_ms: NOW - 4 * 60 * 1000,
            took_ms,
            error: error.map(str::to_owned),
        },
    };
    let worker = DeviceId::made_at(1);
    OnADevice { worker, call }
}

#[test]
fn a_call_says_what_its_thread_is_called_and_how_it_went() {
    let mut index = Index::default();
    let thread = has_a_thread(&mut index, "Fix race");
    let its = ConnectorCalls {
        calls: vec![
            told(thread, 320, None),
            told(thread, 1_290, Some("not\nallowed")),
            told(thread, 62_000, Some(" ")),
            told(ThreadId::made_at(1), 1, None),
        ],
        silent: vec![],
        ..ConnectorCalls::default()
    };
    let shown = calls(&index, &its, NOW);
    let first = Call {
        thread: Some(thread),
        at_ms: NOW - 4 * 60 * 1000,
        tool: "find_ticket".into(),
        title: "Fix race".into(),
        took: "320 ms".into(),
        when: "4 minutes ago".into(),
        why_it_failed: None,
    };
    assert_eq!(shown[0], first);
    let how: Vec<_> = shown[1..]
        .iter()
        .map(|it| (&*it.took, it.why_it_failed.as_deref().unwrap()))
        .collect();
    let expected = [("1.2 s", "Not allowed"), ("62 s", "It didn't say why")];
    assert_eq!(how, expected, "one from a thread that's gone isn't shown");
}

#[test]
fn a_change_from_its_settings_is_listed_among_them_without_a_thread() {
    let mut index = Index::default();
    let thread = has_a_thread(&mut index, "Fix race");
    let change = |at_ms| Did {
        tool: "POST acme.dev/things".into(),
        at_ms,
        took_ms: 1,
        error: None,
    };
    let its = ConnectorCalls {
        calls: vec![told(thread, 320, None)],
        from_settings: vec![change(NOW), change(1)],
        ..ConnectorCalls::default()
    };
    let shown = calls(&index, &its, NOW);
    let shown: Vec<_> = shown.iter().map(|it| (it.thread, &*it.title)).collect();
    let from_settings = (None, "From its settings");
    let all = [from_settings, (Some(thread), "Fix race"), from_settings];
    assert_eq!(shown, all, "newest first");
}

#[test]
fn a_device_thats_missing_is_named() {
    let mut index = Index::default();
    let mut add = |name: &str, online: bool| {
        let id = DeviceId::made_at(1);
        let device = Introduction {
            id,
            key: DeviceKey::generate().public(),
            name: name.into(),
            kind: DeviceKind::Computer,
        };
        index.state.add_device(device);
        let info = WorkerInfo {
            online,
            ..WorkerInfo::default()
        };
        index.workers.insert(id, info);
        id
    };
    let (forge, mini, atlas) = (add("forge", false), add("mini", false), add("atlas", true));
    let says = |silent: &[DeviceId]| {
        let silent = silent.to_vec();
        let its = ConnectorCalls {
            calls: vec![],
            silent,
            ..ConnectorCalls::default()
        };
        whose_are_missing(&index, &its)
    };
    assert_eq!(says(&[]), None);
    let one = "forge is offline, so its calls aren't here";
    assert_eq!(says(&[forge]).as_deref(), Some(one));
    let all = "forge and mini are offline, so their calls aren't here. \
               atlas didn't answer, so its calls aren't here";
    assert_eq!(says(&[forge, mini, atlas]).as_deref(), Some(all));
}

#[test]
fn an_older_meh_that_only_counts_calls_shows_none() {
    let (mut index, id) = with(remote(false));
    assert!(are_known(&index, id.into()), "nobody called it");
    let mut its = ConnectorUse {
        calls_this_week: 2,
        ..ConnectorUse::default()
    };
    on_a_computer(&mut index, id, its.clone());
    assert!(!are_known(&index, id.into()));
    let before = Called::so_far(&index, id.into());
    assert!(before.is_nothing());
    its.called_ms = Some(5);
    index.workers.clear();
    on_a_computer(&mut index, id, its);
    assert!(are_known(&index, id.into()) && Called::so_far(&index, id.into()) != before);
}
