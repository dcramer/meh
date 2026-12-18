use super::*;
use meh_link::{api::CallService, shared::Package};
use meh_proto::{
    extension::{By, mark},
    known::Known,
};

#[tokio::test(flavor = "multi_thread")]
async fn an_extension_calls_only_what_reads_and_only_what_was_agreed_to() {
    let tracker = tracker::Tracker::start().await;
    let set = |change: fn(&mut tracker::Seen)| change(&mut tracker.seen.lock().unwrap());
    let inputs = || tracker.seen.lock().unwrap().inputs.clone();
    let remote = remote_in(Net::new().await).await;
    let (mut news, mut index) = remote.ready().await;
    let app = &remote.app;
    let thread = remote.start("One").await;
    let project = app.get::<Index>("/v1/index").await.unwrap().threads[&thread].project;

    let host = tracker.at.strip_prefix("http://").unwrap().to_owned();
    let may = json!({"extensions": {"tools.meh": {"may": {"ask": [host]}}}});
    let package = Package {
        manifest: may.to_string().into(),
        code: "1".into(),
    };
    let call = async |client: &Client, query: &str, at_most_s: u64| {
        let call = CallService {
            service: host.clone(),
            tool: "find".into(),
            input: serde_json::from_value(json!({"query": query})).unwrap(),
            at_most_s,
            by: By {
                id: "own:errors".into(),
                mark: mark(&package.manifest, &package.code),
                tried: false,
            },
        };
        let path = format!("/v1/threads/{thread}/call");
        let known = client.post::<Known<Value>>(&path, &call).await;
        known.map(|known| known.is)
    };

    assert!(refusal(call(app, "a", 60).await).contains("is off, or was removed"));
    let kept = Op::ExtensionKept {
        id: "own:errors".into(),
        package: Some(package.clone()),
    };
    change(app, [kept]).await;
    let missing = refusal(call(app, "a", 60).await);
    assert!(
        missing.contains("isn't in Settings, under Connectors"),
        "{missing}"
    );

    let id = ConnectorId::made_at(1);
    let server = McpServer::Http {
        url: format!("{}/mcp", tracker.at),
        secrets: Default::default(),
        sign_in: true,
    };
    let name = "Tracker".to_owned();
    change(app, [Op::Connector { id, name, server }]).await;
    let signed_out = refusal(call(app, "a", 60).await);
    assert!(signed_out.contains("isn't signed in"), "{signed_out}");
    sign_in_to(app, id).await;
    until(&mut news, &mut index, |index| {
        index.sign_ins.get(&id).is_some_and(|its| !its.is_over)
    })
    .await;

    let writes = refusal(call(app, "a", 60).await);
    assert!(
        writes.contains("doesn't say that find only reads"),
        "{writes}"
    );
    assert!(inputs().is_empty(), "it was never called");

    set(|seen| seen.only_reads = true);
    change(app, [Op::ConnectorGone { id }]).await;
    let id = ConnectorId::made_at(2);
    let server = McpServer::Http {
        url: format!("{}/mcp", tracker.at),
        secrets: Default::default(),
        sign_in: true,
    };
    let name = "Tracker".to_owned();
    change(app, [Op::Connector { id, name, server }]).await;
    sign_in_to(app, id).await;
    assert_eq!(call(app, "a", 60).await.unwrap(), json!("found"));
    assert_eq!(call(app, "a", 60).await.unwrap(), json!("found"));
    assert_eq!(inputs(), [json!({"query": "a"})], "the second was held");
    call(app, "a", 0).await.unwrap();
    call(app, "b", 60).await.unwrap();
    assert_eq!(inputs().len(), 3);

    let worker = call(&remote.client, "a", 60).await;
    assert!(worker.is_err(), "only an app runs extensions");
    let group = |group: &str| Some(group.to_owned());
    change(
        app,
        [
            Op::ConnectorGroup {
                id,
                group: group("work"),
            },
            Op::ProjectGroup {
                id: project,
                group: group("home"),
            },
        ],
    )
    .await;
    let other_group = refusal(call(app, "a", 60).await);
    assert!(
        other_group.contains("because of its group"),
        "{other_group}"
    );
    change(app, [Op::ConnectorGroup { id, group: None }]).await;
    let off = Op::Extension {
        id: "own:errors".into(),
        on: false,
    };
    change(app, [off]).await;
    assert!(refusal(call(app, "a", 60).await).contains("is off"));
    assert_eq!(inputs().len(), 3);
}
