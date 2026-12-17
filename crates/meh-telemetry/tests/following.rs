use meh_telemetry::{Setting, Uuid, follow, start, test};
use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::mpsc::{Receiver, channel},
    time::Duration,
};

fn receiver() -> (u16, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tell, told) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let (mut got, mut part) = (vec![], [0; 4096]);
            loop {
                let read = stream.read(&mut part).unwrap_or(0);
                got.extend_from_slice(&part[..read]);
                let text = String::from_utf8_lossy(&got);
                let length = text
                    .to_lowercase()
                    .split_once("content-length: ")
                    .and_then(|(_, rest)| rest.lines().next()?.trim().parse::<usize>().ok());
                let body = text.find("\r\n\r\n").map(|at| got.len() - at - 4);
                if read == 0 || body.is_some_and(|body| Some(body) >= length) {
                    break;
                }
            }
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{}");
            let _ = tell.send(String::from_utf8_lossy(&got).into_owned());
        }
    });
    (port, told)
}

fn go_wrong() {
    let why = std::io::Error::other("fatal: secret-plan isn't in /home/dana/secret/plan.md");
    meh_telemetry::report!(why, "couldn't save");
}

#[test]
fn a_device_follows_the_setting_without_starting_again() {
    let _telemetry = start("mehd");
    let (port, told) = receiver();
    let heard = |wait| told.recv_timeout(Duration::from_millis(wait)).ok();
    let mut setting = Setting {
        share: false,
        dsn: Some(format!("http://key@127.0.0.1:{port}/7")),
        full: false,
        install: Some(Uuid::from_u128(7)),
    };
    let trying = tokio::runtime::Builder::new_current_thread();
    let trying = { trying }.enable_all().build().unwrap();

    go_wrong();
    follow(&setting);
    go_wrong();
    assert_eq!(heard(300), None, "sent before anybody said yes");
    assert_eq!(trying.block_on(test()), Err("Diagnostics are off".into()));

    setting.share = true;
    follow(&setting);
    go_wrong();
    let report = heard(5000).expect("nothing was sent after a yes");
    assert!(report.contains("/api/7/envelope/"), "{report}");
    assert!(report.contains("couldn't save"), "{report}");
    assert!(
        report.contains("Custom { kind: Other, error: … }"),
        "{report}"
    );
    assert!(report.contains("app_start_time"), "{report}");
    assert!(!report.contains("secret"), "{report}");
    {
        let turn = tracing::info_span!(
            target: "mehd",
            "invoke_agent",
            sentry.op = "gen_ai.invoke_agent",
            sentry.name = "invoke_agent Codex",
            sentry.trace = "0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-0",
            gen_ai.request.model = "gpt-6-luna",
            gen_ai.conversation.id = "secret",
        );
        let _in = turn.enter();
    }
    let report = heard(5000).expect("a trace wasn't sent");
    assert!(report.contains("invoke_agent Codex"), "{report}");
    let install = r#""user":{"id":"00000000-0000-0000-0000-000000000007"}"#;
    assert!(report.contains(install), "{report}");
    assert!(report.contains("gpt-6-luna"), "{report}");
    assert!(report.contains(r#""public_key":"key""#), "{report}");
    assert!(!report.contains("secret"), "{report}");
    assert_eq!(trying.block_on(test()), Ok(()));
    assert!(heard(5000).unwrap().contains("A test report from meh"));

    setting.full = true;
    follow(&setting);
    go_wrong();
    let report = heard(5000).expect("nothing was sent in full");
    let why = "fatal: secret-plan isn't in /home/dana/secret/plan.md";
    assert!(report.contains(why), "{report}");

    setting.share = false;
    follow(&setting);
    go_wrong();
    assert_eq!(heard(300), None, "sent after a no");
}
