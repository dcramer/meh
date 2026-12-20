use super::*;
use meh_link::api::{
    devices::{GetCloneFolders, GetDebugReport, GetLoad, GetReport, UseCloneFolder},
    members::GetLog,
};

#[tokio::test(flavor = "multi_thread")]
async fn a_device_says_how_it_is_and_where_it_clones_to() {
    let remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let device = remote.worker;
    let app = &remote.app;
    for name in ["one", "other"] {
        let its = app.ask(GetReport { device }).await.unwrap();
        assert!(its.report.starts_with("meh "), "{}", its.report);
        app.ask(GetLoad { device }).await.unwrap();
        let folders = app.ask(GetCloneFolders { device }).await.unwrap();
        assert!(folders.own.ends_with("/repositories"), "{folders:?}");

        let folder = remote.net.dir.join(name).display().to_string();
        let chooses = |folder: &str| UseCloneFolder {
            device,
            folder: Some(folder.to_owned()),
            move_repos: false,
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
        move_repos: false,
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
async fn a_debug_report_has_every_device() {
    let remote = remote().await;
    let (_, index) = remote.ready().await;
    let report = remote.app.ask(GetDebugReport {}).await.unwrap();
    for id in index.workers.keys() {
        let its = format!("== {}\n", index.state.device_name(*id));
        assert!(report.contains(&its), "{report}");
    }
    assert!(report.contains("Latest from the log:"), "{report}");
}
