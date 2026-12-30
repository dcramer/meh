use super::*;
use meh_link::api::threads::{ListEvents, ListThings, ThingPage};

#[tokio::test(flavor = "multi_thread")]
async fn what_an_agent_showed_is_listed_searched_and_opened_through_the_gateway() {
    let remote = remote().await;
    remote.ready().await;
    let thread = remote.start("hello").await;
    settled(remote.local_device.worker()).await;
    let folder = remote
        .local_device
        .worker()
        .habitat(thread)
        .unwrap()
        .work_dir();
    let names: Vec<_> = (0..3).map(|at| format!("picture-{at}.gif")).collect();
    for name in &names {
        std::fs::write(folder.join(name), b"GIF89a\x01\x00\x01\x00").unwrap();
    }
    let tools = Tools::new();
    tools.connect(remote.local_device.clone());
    let show = tools.run(thread, "image_show", json!({ "files": names }));
    let shown: serde_json::Value = serde_json::from_str(&soon(show).await.unwrap()).unwrap();
    assert_eq!(shown["shown"], true);

    let is_told = async || {
        remote.net.gateway.index().threads[&thread]
            .summary
            .last_shown
    };
    let seq = meh_testing::until(is_told, Option::is_some).await.unwrap();

    let newest = ListThings {
        limit: Some(2),
        ..ListThings::newest(thread)
    };
    let page = remote.app.ask(newest.clone()).await.unwrap();
    let titles = |page: &ThingPage| -> Vec<String> {
        let titles = page.items.iter().map(|it| it.title.clone().unwrap());
        titles.collect()
    };
    assert_eq!(titles(&page), ["picture-2.gif", "picture-1.gif"]);
    assert_eq!((page.total, page.items[0].at.seq), (3, seq));
    let rest = ListThings {
        before: page.next,
        ..newest.clone()
    };
    let rest = remote.app.ask(rest).await.unwrap();
    assert_eq!((titles(&rest), rest.next), (vec![names[0].clone()], None));

    let found = ListThings {
        words: "TURE-1".into(),
        ..newest.clone()
    };
    let found = remote.app.ask(found).await.unwrap();
    assert_eq!((titles(&found), found.total), (vec![names[1].clone()], 3));

    let opens = ListEvents {
        thread,
        after: seq - 1,
        limit: Some(1),
        whole: true,
        widgets: false,
    };
    let opened = remote.app.ask(opens).await.unwrap().items.remove(0);
    let EventKind::Shown { content, .. } = opened.kind else {
        panic!("{opened:?}");
    };
    assert_eq!((opened.seq, content.len()), (seq, 3));

    remote.link.abort();
    remote.is_offline().await;
    let refused = remote.app.ask(newest).await.unwrap_err();
    let is_off = matches!(
        &refused,
        ClientError::Refused {
            code: ErrorCode::Offline,
            ..
        }
    );
    assert!(is_off, "{refused:?}");
}
