use super::{requests::as_if_older, *};
use meh_link::api::{
    devices::{GetCloneFolders, GetDebugReport, GetLoad, GetReport, UseCloneFolder},
    members::GetLog,
};

#[tokio::test(flavor = "multi_thread")]
async fn a_devices_report_and_clone_folder_come_from_an_older_gateway_too() {
    let remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let device = remote.worker;
    let older = as_if_older(&remote.net, &remote.app).await;
    for (app, name) in [(&remote.app, "one"), (&older, "other")] {
        let its = app.ask(GetReport { device }).await.unwrap();
        assert!(its.report.starts_with("meh "), "{}", its.report);
        app.ask(GetLoad { device }).await.unwrap();
        let folders = app.ask(GetCloneFolders { device }).await.unwrap();
        assert!(folders.own.ends_with("/repositories"), "{folders:?}");

        let folder = remote.net.dir.join(name).display().to_string();
        let chooses = |folder: &str| UseCloneFolder {
            device,
            folder: Some(folder.to_owned()),
        };
        let why = app.ask(chooses("code")).await.unwrap_err().to_string();
        assert!(why.contains("whole path"), "{why}");
        for _ in 0..2 {
            assert_eq!(app.ask(chooses(&folder)).await.unwrap(), folder);
        }
        let shows =
            |index: &Index| index.workers[&device].projects.clones_to.as_ref() == Some(&folder);
        until(&mut news, &mut index, shows).await;
        let log = app.ask(GetLog::default()).await.unwrap();
        let did = &log.items[0].what;
        let device = index.state.device_name(device);
        assert_eq!(
            *did,
            format!("chose {folder} for cloned repositories on {device}")
        );
    }
    let own = UseCloneFolder {
        device,
        folder: None,
    };
    assert!(
        remote
            .app
            .ask(own)
            .await
            .unwrap()
            .ends_with("/repositories")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_debug_report_has_every_device_and_an_older_gateway_says_its_older() {
    let remote = remote().await;
    let (_, index) = remote.ready().await;
    let report = remote.app.ask(GetDebugReport {}).await.unwrap();
    for id in index.workers.keys() {
        let its = format!("== {}\n", index.state.device_name(*id));
        assert!(report.contains(&its), "{report}");
    }
    assert!(report.contains("Latest from the log:"), "{report}");
    let older = as_if_older(&remote.net, &remote.app).await;
    let refused = older.ask(GetDebugReport {}).await.unwrap_err();
    let ClientError::Refused { code, .. } = refused else {
        panic!("{refused}");
    };
    assert_eq!(code, ErrorCode::UnknownRequest);
}
