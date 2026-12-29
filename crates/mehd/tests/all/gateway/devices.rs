use super::*;
use meh_link::api::{
    devices::{GetCloneFolders, GetLoad, GetReport, UseCloneFolder},
    members::GetLog,
};

#[tokio::test(flavor = "multi_thread")]
async fn a_device_says_how_it_is_and_where_it_clones_to() {
    let remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let device = remote.worker;
    let app = &remote.app;
    let its = app.ask(GetReport { device }).await.unwrap();
    assert!(its.report.starts_with("meh "), "{}", its.report);
    app.ask(GetLoad {
        device,
        knows_spaces: true,
        knows_chats: true,
    })
    .await
    .unwrap();

    let folder = remote.net.dir.join("one").display().to_string();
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
    let folders = app.ask(GetCloneFolders { device }).await.unwrap();
    assert!(folders.own.ends_with("/repositories"), "{folders:?}");
    let shows = |index: &Index| index.workers[&device].projects.clones_to.as_ref() == Some(&folder);
    until(&mut news, &mut index, shows).await;
    let log = app.ask(GetLog::default()).await.unwrap();
    let did = &log.items[0].what;
    let name = index.state.device_name(device);
    assert_eq!(
        *did,
        format!("chose {folder} for cloned repositories on {name}")
    );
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
