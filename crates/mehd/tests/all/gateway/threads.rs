use super::*;
use meh_link::api::terminals::{CloseTerminal, FollowTerminal, TerminalNews, TypeInTerminal};

async fn says_until(news: &mut Stream<TerminalNews>, wanted: &str) -> (String, u64) {
    let (mut said, mut seen) = (String::new(), None);
    soon(async {
        while !said.contains(wanted) {
            let TerminalNews::Output { at, bytes, .. } = news.next().await.unwrap() else {
                panic!("it ended after {said:?}");
            };
            let is_next = seen.is_none_or(|seen| seen == at);
            assert!(is_next, "something is missing or comes twice at {at}");
            seen = Some(at + bytes.0.len() as u64);
            said += &String::from_utf8_lossy(&bytes.0);
        }
        (said, seen.unwrap())
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_shows_all_it_printed_whenever_you_look() {
    let remote = remote().await;
    remote.ready().await;
    let thread = remote.start("one").await;
    settled(remote.local_device.worker()).await;
    let opens = UsePanel {
        thread,
        panel: "terminal".into(),
        action: Value::Null,
    };
    remote.app.ask(opens).await.unwrap();
    let (device, terminal) = (remote.worker, format!("thread-{thread}"));
    let follow = async |after| {
        let terminal = terminal.clone();
        let asked = FollowTerminal {
            device,
            terminal,
            after,
        };
        remote.app.follow(asked).await.unwrap()
    };
    let types = async |line: &str| {
        let (terminal, bytes) = (terminal.clone(), Bytes(line.into()));
        let typed = TypeInTerminal {
            device,
            terminal,
            bytes,
        };
        remote.app.ask(typed).await.unwrap();
    };
    let mut first = follow(0).await;
    types("echo one-$((40 + 1))\r").await;
    let (_, seen) = says_until(&mut first, "one-41").await;
    drop(first);
    types("echo two-$((40 + 2))\r").await;
    let (missed, _) = says_until(&mut follow(seen).await, "two-42").await;
    assert!(!missed.contains("one-41"), "{missed:?}");
    let mut late = follow(0).await;
    let (all, _) = says_until(&mut late, "two-42").await;
    assert!(all.contains("one-41"), "{all:?}");

    let closed = CloseTerminal { device, terminal };
    remote.app.ask(closed).await.unwrap();
    let ended = async { while late.next().await.unwrap() != TerminalNews::Closed {} };
    soon(ended).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn threads_are_listed_a_page_at_a_time() {
    let remote = remote().await;
    remote.ready().await;
    let mut kept = [remote.start("one").await, remote.start("two").await];
    kept.sort_unstable();
    let [first, last] = kept;
    let archived = remote.start("three").await;
    settled(remote.local_device.worker()).await;
    remote
        .app
        .ask(ArchiveThread { thread: archived })
        .await
        .unwrap();
    let is_archived = async || {
        remote.net.gateway.index().threads[&archived]
            .summary
            .archived
    };
    meh_testing::until(is_archived, Option::is_some).await;

    let page = async |archived, after, limit| {
        let asked = ListThreads {
            chat: None,
            knows_chats: true,
            project: Some(remote.project),
            archived,
            after,
            limit,
            knows_spaces: true,
        };
        let page = remote.app.ask(asked).await.unwrap();
        let its = page.items.into_iter().map(|it| it.thread);
        (its.collect::<Vec<_>>(), page.next)
    };
    assert_eq!(page(false, None, None).await, (kept.to_vec(), None));
    assert_eq!(page(false, None, Some(1)).await, (vec![first], Some(first)));
    assert_eq!(page(false, Some(first), Some(1)).await, (vec![last], None));
    assert_eq!(page(true, None, None).await, (vec![archived], None));
}
