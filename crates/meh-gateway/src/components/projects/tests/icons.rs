use super::{
    super::{
        adding::add_project,
        icons::{discover_project_icon, set_project_icon},
        starting::start_project,
        store::icon_png,
    },
    *,
};
use crate::{
    base::stored_values::{ValueKind, load_all},
    test_harness::hello,
};
use meh_daemon_common::icon_drawing::draw_upload;
use meh_link::{
    api::{
        projects::{
            AddProject, AddProjectFrom, DiscoverProjectIcon, RemoveProject, SetProjectIcon,
            StartProject,
        },
        settings::Change,
    },
    icons::IconOverride,
    pairing::Bytes,
    rpc::{RpcError, RpcErrorKind},
};

const RED_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="3" y="3" width="18" height="18" rx="4" fill="#dc281e"/></svg>"##;
const BLUE_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="3" y="3" width="18" height="18" rx="4" fill="#2563eb"/></svg>"##;

fn kept_project_icons(bench: &Bench) -> BTreeMap<ProjectId, serde_json::Value> {
    let db = rusqlite::Connection::open(bench.database()).unwrap();
    load_all(&db, ValueKind::ProjectIcon).unwrap()
}

fn kept_pending_project_icons(bench: &Bench) -> BTreeMap<ProjectId, bool> {
    let db = rusqlite::Connection::open(bench.database()).unwrap();
    load_all(&db, ValueKind::PendingProjectIcon).unwrap()
}

fn is_find_icon(what: &GatewayRequest) -> bool {
    matches!(
        what,
        GatewayRequest::Worker(meh_link::api::gateway_rpc::Worker {
            command: meh_link::api::worker_commands::WorkerCommand::FindProjectIcon(_),
        })
    )
}

fn info_with_projects(projects: impl IntoIterator<Item = ProjectId>, release: &str) -> WorkerInfo {
    let mut info = WorkerInfo::default();
    info.projects.has.extend(projects);
    info.update.release = release.to_owned();
    info
}

#[tokio::test]
async fn replacing_project_icon_keeps_replacement_across_restart_and_reset_prunes() {
    let office = Office::new();
    let project = ProjectId::made_at(10);
    office.has(project, at(Some(API), None));

    let first = set_project_icon(
        office.gateway().clone(),
        office.caller(),
        SetProjectIcon {
            project,
            bytes: Bytes(RED_SVG.to_vec()),
        },
    )
    .await
    .unwrap();
    let first_png = office
        .gateway()
        .with(|core| icon_png(&core.view(), &first.sum));
    assert!(first_png.is_some());

    let second = set_project_icon(
        office.gateway().clone(),
        office.caller(),
        SetProjectIcon {
            project,
            bytes: Bytes(BLUE_SVG.to_vec()),
        },
    )
    .await
    .unwrap();
    assert_ne!(first.sum, second.sum);
    let second_png = office
        .gateway()
        .with(|core| icon_png(&core.view(), &second.sum));
    assert!(second_png.is_some());
    assert!(
        office
            .gateway()
            .with(|core| icon_png(&core.view(), &first.sum))
            .is_none()
    );

    let reopened = office.bench.opened_again();
    assert_eq!(
        reopened.with(|core| icon_png(&core.view(), &second.sum)),
        second_png
    );
    drop(reopened);

    office
        .bench
        .gateway
        .set(Change::ProjectIcon {
            project,
            icon: None,
        })
        .unwrap();
    assert!(
        office
            .gateway()
            .with(|core| icon_png(&core.view(), &second.sum))
            .is_none()
    );
    assert!(!kept_project_icons(&office.bench).contains_key(&project));
}

#[tokio::test]
async fn removing_project_prunes_its_stored_icon() {
    let office = Office::new();
    let project = ProjectId::made_at(11);
    office.has(project, at(Some(API), None));
    let icon = set_project_icon(
        office.gateway().clone(),
        office.caller(),
        SetProjectIcon {
            project,
            bytes: Bytes(RED_SVG.to_vec()),
        },
    )
    .await
    .unwrap();
    assert!(
        office
            .gateway()
            .with(|core| icon_png(&core.view(), &icon.sum))
            .is_some()
    );

    office.bench.gateway.set(RemoveProject { project }).unwrap();
    assert!(!kept_project_icons(&office.bench).contains_key(&project));
}

#[tokio::test]
async fn discovery_tries_next_worker_on_none_and_does_not_overwrite_newer_choice() {
    let mut office = Office::new();
    let mut second = Worker::joins(office.gateway(), 3);
    let project = ProjectId::made_at(12);
    office.has(project, at(Some(API), None));

    for worker in [&office.worker, &second] {
        let mut info = WorkerInfo::default();
        info.projects.has.insert(project);
        worker.reports(office.gateway(), hello(info, BTreeMap::new()));
    }

    let is_find = |what: &GatewayRequest| {
        matches!(
            what,
            GatewayRequest::Worker(meh_link::api::gateway_rpc::Worker {
                command: meh_link::api::worker_commands::WorkerCommand::FindProjectIcon(_),
            })
        )
    };
    let png = draw_upload(RED_SVG).unwrap().drawn.png;
    let discover = tokio::spawn(discover_project_icon(
        office.gateway().clone(),
        office.caller(),
        DiscoverProjectIcon {
            project,
            expected: None,
        },
    ));
    let first_order = office.worker.is_asked(is_find).await;
    office
        .worker
        .answers(office.gateway(), first_order, &None::<Bytes>);
    let second_order = second.is_asked(is_find).await;
    second.answers(office.gateway(), second_order, &Some(png.clone()));
    let found = discover.await.unwrap().unwrap();
    assert!(found.icon.is_some());
    assert!(!found.superseded);

    let discover_invalid = tokio::spawn(discover_project_icon(
        office.gateway().clone(),
        office.caller(),
        DiscoverProjectIcon {
            project,
            expected: office.projects()[&project].icon.clone(),
        },
    ));
    let invalid_first = office.worker.is_asked(is_find).await;
    office.worker.answers(
        office.gateway(),
        invalid_first,
        &Some(Bytes(b"not-a-png".to_vec())),
    );
    let valid_second = second.is_asked(is_find).await;
    second.answers(office.gateway(), valid_second, &Some(png.clone()));
    let recovered = discover_invalid.await.unwrap().unwrap();
    assert!(recovered.icon.is_some());
    assert!(!recovered.superseded);

    office
        .bench
        .gateway
        .set(Change::ProjectIcon {
            project,
            icon: Some(IconOverride {
                label: Some("AP".into()),
                tint: Some(2),
                ..IconOverride::default()
            }),
        })
        .unwrap();

    let discover_stale = tokio::spawn(discover_project_icon(
        office.gateway().clone(),
        office.caller(),
        DiscoverProjectIcon {
            project,
            expected: None,
        },
    ));
    let blue_png = draw_upload(BLUE_SVG).unwrap().drawn.png;
    let order = office.worker.is_asked(is_find).await;
    office
        .worker
        .answers(office.gateway(), order, &Some(blue_png));
    let kept_icon = discover_stale.await.unwrap().unwrap();
    assert!(kept_icon.icon.is_none());
    assert!(kept_icon.superseded);
}

#[tokio::test]
async fn add_folder_saves_discovered_icon_for_new_project_only() {
    let mut office = Office::new();
    let project = ProjectId::made_at(13);
    let png = draw_upload(RED_SVG).unwrap().drawn.png;
    let adding = tokio::spawn(add_project(
        office.gateway().clone(),
        office.caller(),
        AddProject {
            project,
            from: AddProjectFrom::Folder {
                device: office.worker.id,
                path: "/srv/api".into(),
            },
        },
    ));
    let look = office
        .worker
        .is_asked(|what| matches!(what, GatewayRequest::LookAtFolder(_)))
        .await;
    office.worker.answers(
        office.gateway(),
        look,
        &SeenFolder {
            path: "/srv/api".into(),
            repository: KnownProject {
                name: "api".into(),
                remote: Some(API.into()),
                is_for_chats: false,
                is_folder: false,
            },
            used_for: None,
            icon: Some(png),
        },
    );
    let checkout = office
        .worker
        .is_asked(|what| matches!(what, GatewayRequest::Worker(_)))
        .await;
    office.worker.answers(office.gateway(), checkout, &());
    let added = adding.await.unwrap().unwrap();
    assert_eq!(added.project, project);
    let saved_icon = office.projects()[&project]
        .icon
        .as_ref()
        .and_then(|it| it.image.clone())
        .unwrap();
    assert!(
        office
            .gateway()
            .with(|core| icon_png(&core.view(), &saved_icon.sum))
            .is_some()
    );
    assert!(!kept_pending_project_icons(&office.bench).contains_key(&project));
}

#[tokio::test]
async fn adding_remote_project_discovers_icon_asynchronously_across_restart() {
    let office = Office::new();
    let project = ProjectId::made_at(14);
    let added = add_project(
        office.gateway().clone(),
        office.caller(),
        AddProject {
            project,
            from: AddProjectFrom::Remote { remote: API.into() },
        },
    )
    .await
    .unwrap();
    assert_eq!(added.project, project);
    assert!(office.projects()[&project].icon.is_none());
    assert!(kept_pending_project_icons(&office.bench).contains_key(&project));

    let reopened = office.bench.opened_again();
    let (link, mut orders) = reopened.link(office.worker.id);
    let working = tokio::spawn(reopened.clone().works());
    let info = info_with_projects([project], "0.5.0");
    reopened
        .report(office.worker.id, link, vec![hello(info, BTreeMap::new())])
        .unwrap();

    let order = meh_testing::soon(async {
        loop {
            let envelope = orders.recv().await.unwrap();
            if is_find_icon(&envelope.what) {
                return envelope.id;
            }
        }
    })
    .await;
    let png = draw_upload(RED_SVG).unwrap().drawn.png;
    reopened
        .report(
            office.worker.id,
            link,
            vec![Report::Answer {
                order,
                result: Ok(serde_json::to_value(Some(png)).unwrap()),
            }],
        )
        .unwrap();

    let image = meh_testing::until(
        async || {
            reopened
                .index()
                .state
                .projects
                .get(&project)
                .and_then(|it| it.icon.as_ref())
                .and_then(|it| it.image.clone())
        },
        Option::is_some,
    )
    .await
    .unwrap();
    assert!(
        reopened
            .with(|core| icon_png(&core.view(), &image.sum))
            .is_some()
    );
    assert!(!kept_pending_project_icons(&office.bench).contains_key(&project));
    working.abort();
}

#[tokio::test]
async fn adding_folder_without_inline_icon_discovers_icon_asynchronously() {
    let mut office = Office::new();
    let project = ProjectId::made_at(15);
    let adding = tokio::spawn(add_project(
        office.gateway().clone(),
        office.caller(),
        AddProject {
            project,
            from: AddProjectFrom::Folder {
                device: office.worker.id,
                path: "/srv/api".into(),
            },
        },
    ));
    let look = office
        .worker
        .is_asked(|what| matches!(what, GatewayRequest::LookAtFolder(_)))
        .await;
    office.worker.answers(
        office.gateway(),
        look,
        &SeenFolder {
            path: "/srv/api".into(),
            repository: KnownProject {
                name: "api".into(),
                remote: Some(API.into()),
                is_for_chats: false,
                is_folder: false,
            },
            used_for: None,
            icon: None,
        },
    );
    let checkout = office
        .worker
        .is_asked(|what| matches!(what, GatewayRequest::Worker(_)))
        .await;
    office.worker.answers(office.gateway(), checkout, &());
    let added = adding.await.unwrap().unwrap();
    assert_eq!(added.project, project);
    assert!(office.projects()[&project].icon.is_none());
    assert!(kept_pending_project_icons(&office.bench).contains_key(&project));

    let working = tokio::spawn(office.gateway().clone().works());
    office.worker.reports(
        office.gateway(),
        Report::Info {
            info: info_with_projects([project], "0.5.0"),
        },
    );
    let order = office.worker.is_asked(is_find_icon).await;
    let png = draw_upload(RED_SVG).unwrap().drawn.png;
    office.worker.answers(office.gateway(), order, &Some(png));

    let image = meh_testing::until(
        async || {
            office.projects()[&project]
                .icon
                .as_ref()
                .and_then(|it| it.image.clone())
        },
        Option::is_some,
    )
    .await
    .unwrap();
    assert!(
        office
            .gateway()
            .with(|core| icon_png(&core.view(), &image.sum))
            .is_some()
    );
    assert!(!kept_pending_project_icons(&office.bench).contains_key(&project));
    working.abort();
}

#[tokio::test]
async fn starting_project_marks_pending_icon_only_for_existing_path() {
    let mut office = Office::new();
    let empty = ProjectId::made_at(16);
    let starting_empty = tokio::spawn(start_project(
        office.gateway().clone(),
        office.caller(),
        StartProject {
            project: empty,
            device: office.worker.id,
            name: "empty".into(),
            path: None,
            commit: None,
        },
    ));
    let make_empty = office
        .worker
        .is_asked(|what| matches!(what, GatewayRequest::MakeProject(_)))
        .await;
    office
        .worker
        .answers(office.gateway(), make_empty, "/srv/empty");
    starting_empty.await.unwrap().unwrap();
    assert!(!kept_pending_project_icons(&office.bench).contains_key(&empty));

    let existing = ProjectId::made_at(17);
    let starting_existing = tokio::spawn(start_project(
        office.gateway().clone(),
        office.caller(),
        StartProject {
            project: existing,
            device: office.worker.id,
            name: "existing".into(),
            path: Some("/srv/existing".into()),
            commit: None,
        },
    ));
    let make_existing = office
        .worker
        .is_asked(|what| matches!(what, GatewayRequest::MakeProject(_)))
        .await;
    office
        .worker
        .answers(office.gateway(), make_existing, "/srv/existing");
    starting_existing.await.unwrap().unwrap();
    assert!(kept_pending_project_icons(&office.bench).contains_key(&existing));
}

#[tokio::test]
async fn background_discovery_clears_not_found_and_respects_manual_overrides_and_removal() {
    let mut office = Office::new();
    let [not_found, raced, monogram, removed] = [18, 19, 20, 21].map(ProjectId::made_at);
    for (project, remote) in [
        (not_found, "https://github.com/acme/one"),
        (raced, "https://github.com/acme/two"),
        (monogram, "https://github.com/acme/three"),
        (removed, "https://github.com/acme/four"),
    ] {
        add_project(
            office.gateway().clone(),
            office.caller(),
            AddProject {
                project,
                from: AddProjectFrom::Remote {
                    remote: remote.into(),
                },
            },
        )
        .await
        .unwrap();
    }

    office
        .bench
        .gateway
        .set(Change::ProjectIcon {
            project: monogram,
            icon: Some(IconOverride {
                label: Some("MO".into()),
                tint: Some(1),
                ..IconOverride::default()
            }),
        })
        .unwrap();
    assert!(!kept_pending_project_icons(&office.bench).contains_key(&monogram));

    office
        .bench
        .gateway
        .set(RemoveProject { project: removed })
        .unwrap();
    assert!(!kept_pending_project_icons(&office.bench).contains_key(&removed));

    let working = tokio::spawn(office.gateway().clone().works());
    office.worker.reports(
        office.gateway(),
        Report::Info {
            info: info_with_projects([not_found, raced, monogram], "0.5.0"),
        },
    );

    let mut orders = BTreeMap::new();
    while orders.len() < 2 {
        let envelope = office.worker.next_order().await;
        if let GatewayRequest::Worker(meh_link::api::gateway_rpc::Worker {
            command: meh_link::api::worker_commands::WorkerCommand::FindProjectIcon(find),
        }) = envelope.what
        {
            orders.insert(find.project, envelope.id);
        }
    }
    assert!(orders.contains_key(&not_found));
    assert!(orders.contains_key(&raced));

    office
        .worker
        .answers(office.gateway(), orders[&not_found], &None::<Bytes>);
    meh_testing::until(
        async || kept_pending_project_icons(&office.bench).contains_key(&not_found),
        |pending| !pending,
    )
    .await;

    set_project_icon(
        office.gateway().clone(),
        office.caller(),
        SetProjectIcon {
            project: raced,
            bytes: Bytes(RED_SVG.to_vec()),
        },
    )
    .await
    .unwrap();
    office
        .bench
        .gateway
        .set(Change::ProjectIcon {
            project: raced,
            icon: None,
        })
        .unwrap();
    let blue_png = draw_upload(BLUE_SVG).unwrap().drawn.png;
    office
        .worker
        .answers(office.gateway(), orders[&raced], &Some(blue_png));
    meh_testing::comes_to_rest().await;
    assert!(office.projects()[&raced].icon.is_none());
    assert!(!kept_pending_project_icons(&office.bench).contains_key(&raced));

    office.worker.reports(
        office.gateway(),
        Report::Info {
            info: info_with_projects([not_found, raced, monogram], "0.5.0"),
        },
    );
    meh_testing::comes_to_rest().await;
    assert!(office.worker.wasnt_asked(is_find_icon));
    working.abort();
}

#[tokio::test]
async fn manual_discover_not_found_clears_pending_icon() {
    let mut office = Office::new();
    let project = ProjectId::made_at(22);
    add_project(
        office.gateway().clone(),
        office.caller(),
        AddProject {
            project,
            from: AddProjectFrom::Remote { remote: API.into() },
        },
    )
    .await
    .unwrap();
    office.worker.reports(
        office.gateway(),
        Report::Info {
            info: info_with_projects([project], "0.5.0"),
        },
    );
    assert!(kept_pending_project_icons(&office.bench).contains_key(&project));

    let discover = tokio::spawn(discover_project_icon(
        office.gateway().clone(),
        office.caller(),
        DiscoverProjectIcon {
            project,
            expected: None,
        },
    ));
    let order = office.worker.is_asked(is_find_icon).await;
    office
        .worker
        .answers(office.gateway(), order, &None::<Bytes>);
    let outcome = discover.await.unwrap().unwrap();
    assert!(outcome.icon.is_none());
    assert!(!kept_pending_project_icons(&office.bench).contains_key(&project));
}

#[tokio::test]
async fn background_discovery_skips_too_old_worker_until_upgraded() {
    let mut office = Office::new();
    let project = ProjectId::made_at(23);
    add_project(
        office.gateway().clone(),
        office.caller(),
        AddProject {
            project,
            from: AddProjectFrom::Remote { remote: API.into() },
        },
    )
    .await
    .unwrap();
    let working = tokio::spawn(office.gateway().clone().works());
    office.worker.reports(
        office.gateway(),
        Report::Info {
            info: info_with_projects([project], "0.4.0"),
        },
    );
    let order = office.worker.is_asked(is_find_icon).await;
    office.worker.refuses(
        office.gateway(),
        order,
        RpcError::new(RpcErrorKind::TooOld, "Update meh."),
    );
    meh_testing::until(
        async || {
            office.gateway().with(|core| {
                core.view()
                    .mine::<State>()
                    .icon_too_old
                    .contains_key(&office.worker.id)
            })
        },
        |marked| *marked,
    )
    .await;

    office
        .gateway()
        .unlink(office.worker.id, office.worker.link);
    let (link, mut orders) = office.gateway().link(office.worker.id);
    office
        .gateway()
        .report(
            office.worker.id,
            link,
            vec![hello(
                info_with_projects([project], "0.4.0"),
                BTreeMap::new(),
            )],
        )
        .unwrap();
    meh_testing::comes_to_rest().await;
    let asked_while_old =
        std::iter::from_fn(|| orders.try_recv().ok()).any(|envelope| is_find_icon(&envelope.what));
    assert!(!asked_while_old);

    office
        .gateway()
        .report(
            office.worker.id,
            link,
            vec![Report::Info {
                info: info_with_projects([project], "0.5.0"),
            }],
        )
        .unwrap();
    let order = meh_testing::soon(async {
        loop {
            let envelope = orders.recv().await.unwrap();
            if is_find_icon(&envelope.what) {
                return envelope.id;
            }
        }
    })
    .await;
    let png = draw_upload(RED_SVG).unwrap().drawn.png;
    office
        .gateway()
        .report(
            office.worker.id,
            link,
            vec![Report::Answer {
                order,
                result: Ok(serde_json::to_value(Some(png)).unwrap()),
            }],
        )
        .unwrap();
    meh_testing::until(
        async || office.projects()[&project].icon.is_some(),
        |has| *has,
    )
    .await;
    assert!(!kept_pending_project_icons(&office.bench).contains_key(&project));
    working.abort();
}

#[tokio::test]
async fn background_discovery_preserves_backoff_across_reconnect() {
    let mut office = Office::new();
    let project = ProjectId::made_at(24);
    add_project(
        office.gateway().clone(),
        office.caller(),
        AddProject {
            project,
            from: AddProjectFrom::Remote { remote: API.into() },
        },
    )
    .await
    .unwrap();
    let working = tokio::spawn(office.gateway().clone().works());
    office.worker.reports(
        office.gateway(),
        Report::Info {
            info: info_with_projects([project], "0.5.0"),
        },
    );
    let order = office.worker.is_asked(is_find_icon).await;
    office.worker.refuses(
        office.gateway(),
        order,
        RpcError::from("timed out looking for an icon"),
    );
    meh_testing::until(
        async || {
            office.gateway().with(|core| {
                core.view()
                    .mine::<State>()
                    .icon_retry_after_ms
                    .contains_key(&project)
            })
        },
        |backed_off| *backed_off,
    )
    .await;

    office
        .gateway()
        .unlink(office.worker.id, office.worker.link);
    let (link, mut orders) = office.gateway().link(office.worker.id);
    office
        .gateway()
        .report(
            office.worker.id,
            link,
            vec![hello(
                info_with_projects([project], "0.5.0"),
                BTreeMap::new(),
            )],
        )
        .unwrap();
    meh_testing::comes_to_rest().await;
    let asked_too_soon =
        std::iter::from_fn(|| orders.try_recv().ok()).any(|envelope| is_find_icon(&envelope.what));
    assert!(!asked_too_soon);
    working.abort();
}

#[tokio::test]
async fn background_discovery_handles_mid_probe_upgrade_partial_errors_and_removal_race() {
    let mut office = Office::new();
    let mut second = Worker::joins(office.gateway(), 3);
    let [upgraded, partial, removed] = [25, 26, 27].map(ProjectId::made_at);
    for (project, remote) in [
        (upgraded, "https://github.com/acme/upgraded"),
        (partial, "https://github.com/acme/partial"),
        (removed, "https://github.com/acme/removed"),
    ] {
        add_project(
            office.gateway().clone(),
            office.caller(),
            AddProject {
                project,
                from: AddProjectFrom::Remote {
                    remote: remote.into(),
                },
            },
        )
        .await
        .unwrap();
    }

    let working = tokio::spawn(office.gateway().clone().works());
    let mut old_info = info_with_projects([upgraded], "0.5.0-dev");
    old_info.update.number = meh_link::release::BuildNumber::of("0.5.0-dev.1");
    office
        .worker
        .reports(office.gateway(), Report::Info { info: old_info });
    let first_order = office.worker.is_asked(is_find_icon).await;
    let mut new_info = info_with_projects([upgraded], "0.5.0-dev");
    new_info.update.number = meh_link::release::BuildNumber::of("0.5.0-dev.2");
    office
        .worker
        .reports(office.gateway(), Report::Info { info: new_info });
    office.worker.refuses(
        office.gateway(),
        first_order,
        RpcError::new(RpcErrorKind::TooOld, "Update meh."),
    );
    let retry_order = office.worker.is_asked(is_find_icon).await;
    let png = draw_upload(RED_SVG).unwrap().drawn.png;
    office
        .worker
        .answers(office.gateway(), retry_order, &Some(png));
    meh_testing::until(
        async || office.projects()[&upgraded].icon.is_some(),
        |has| *has,
    )
    .await;

    office.worker.reports(
        office.gateway(),
        Report::Info {
            info: info_with_projects([partial], "0.5.0"),
        },
    );
    second.reports(
        office.gateway(),
        Report::Info {
            info: info_with_projects([partial], "0.5.0"),
        },
    );
    let partial_first = office.worker.is_asked(is_find_icon).await;
    office
        .worker
        .answers(office.gateway(), partial_first, &None::<Bytes>);
    let partial_second = second.is_asked(is_find_icon).await;
    second.refuses(
        office.gateway(),
        partial_second,
        RpcError::from("timed out looking for an icon"),
    );
    meh_testing::until(
        async || {
            office.gateway().with(|core| {
                core.view()
                    .mine::<State>()
                    .icon_retry_after_ms
                    .contains_key(&partial)
            })
        },
        |backed_off| *backed_off,
    )
    .await;
    assert!(kept_pending_project_icons(&office.bench).contains_key(&partial));

    office.worker.reports(
        office.gateway(),
        Report::Info {
            info: info_with_projects([removed], "0.5.0"),
        },
    );
    let removed_order = office.worker.is_asked(is_find_icon).await;
    office
        .bench
        .gateway
        .set(RemoveProject { project: removed })
        .unwrap();
    office.worker.refuses(
        office.gateway(),
        removed_order,
        RpcError::from("timed out looking for an icon"),
    );
    meh_testing::comes_to_rest().await;
    assert!(office.gateway().with(|core| {
        !core
            .view()
            .mine::<State>()
            .icon_retry_after_ms
            .contains_key(&removed)
    }));
    working.abort();
}
