use super::{
    super::{
        adding::add_project,
        icons::{discover_project_icon, set_project_icon},
        store::icon_png,
    },
    *,
};
use crate::{
    base::stored_values::{ValueKind, load_all},
    bench::hello,
};
use meh_daemon_common::icon_drawing::draw_upload;
use meh_link::{
    api::{
        projects::{
            AddProject, AddProjectFrom, DiscoverProjectIcon, RemoveProject, SetProjectIcon,
        },
        settings::Change,
    },
    pairing::Bytes,
    shared::ProjectIconOverride,
};

const RED_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="3" y="3" width="18" height="18" rx="4" fill="#dc281e"/></svg>"##;
const BLUE_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="3" y="3" width="18" height="18" rx="4" fill="#2563eb"/></svg>"##;

fn kept_project_icons(bench: &Bench) -> BTreeMap<ProjectId, serde_json::Value> {
    let db = rusqlite::Connection::open(bench.database()).unwrap();
    load_all(&db, ValueKind::ProjectIcon).unwrap()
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
            icon: Some(ProjectIconOverride {
                label: Some("AP".into()),
                tint: Some(2),
                image: None,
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
}
