use super::{super::sets_key, Bench, KEY, call, text};
use meh_link::servers::CONNECTORS;
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_from_before_still_has_all_as_one_server() {
    let bench = Bench::new().await;
    let thread = bench.remote.start("One").await;
    let hello = bench
        .ask(thread, CONNECTORS, "initialize", json!({}))
        .await
        .unwrap();
    let said = "tracker_, notes_: each tool's name starts with its connector's. \
                Notes: Look first. Tracker: Ask for a board.\n\n\
                # Tracker\nAsk for a board.\n\n# Notes\nLook first.";
    assert_eq!(hello["instructions"], said);
    let names = [
        "tracker_find",
        "tracker_chart",
        "tracker_slow",
        "notes_find",
        "notes_ask",
        "notes_slow",
        "notes_grow",
    ];
    assert_eq!(bench.tools(thread, CONNECTORS).await, names);

    let found = bench
        .ask(thread, CONNECTORS, "tools/call", call("tracker_find"))
        .await;
    let found = found.unwrap();
    assert_eq!(text(&found), "through the gateway");
    assert_eq!(found["content"][1]["uri"], "tracker+a://b");
    let read = json!({"uri": "tracker+a://b"});
    let read = bench
        .ask(thread, CONNECTORS, "resources/read", read)
        .await
        .unwrap();
    assert_eq!(read["contents"][0]["uri"], "tracker+a://b");
    let listed = bench
        .ask(thread, CONNECTORS, "resources/list", json!({}))
        .await;
    assert_eq!(
        listed.unwrap()["resources"][0]["uri"],
        "tracker+a://b",
        "one that can't list any holds up nothing"
    );
    let prompts = bench
        .ask(thread, CONNECTORS, "prompts/list", json!({}))
        .await
        .unwrap();
    assert_eq!(prompts["prompts"][0]["name"], "tracker_plan");
    let plan = json!({"name": "tracker_plan"});
    let plan = bench
        .ask(thread, CONNECTORS, "prompts/get", plan)
        .await
        .unwrap();
    assert_eq!(plan["messages"][0]["content"]["text"], "plan");
    let here = bench
        .ask(thread, CONNECTORS, "tools/call", call("notes_find"))
        .await;
    assert_eq!(text(&here.unwrap()), "found, the old way");

    let local_device = &bench.remote.local_device;
    let proxy = local_device.mcp_proxy();
    let origin = |tool: &str, uri: &str| {
        let found = proxy.resolve_resource_origin(local_device, thread, CONNECTORS, tool, uri);
        found.map(|origin| origin.uri)
    };
    let found = origin("tracker_find", "tracker+a://b");
    assert_eq!(found.as_deref(), Some("a://b"));
    assert_eq!(origin("tracker_find", "file:///home/you/output.txt"), None);
    proxy.on_agent_start(thread);
    let found = origin("notes_find", "notes+a://b");
    assert_eq!(found.as_deref(), Some("a://b"), "also after mehd restarted");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_running_agent_goes_on_using_a_name_that_was_cut() {
    let bench = Bench::new().await;
    let long = "The one with a name that hardly ends";
    let (connector, _service) = bench.adds_its_own(long).await;
    sets_key(&bench.remote.app, connector, "KEY", KEY).await;
    let thread = bench.remote.start("One").await;
    bench.thread_has(thread, connector, true).await;
    let tools = bench.tools(thread, CONNECTORS).await;
    let mut cut = tools.iter().filter(|name| name.contains("_find"));
    let cut = cut.find(|name| name.starts_with("the_one")).unwrap();
    assert!(cut.len() < "the_one_with_a_name_that_hardly_ends_find".len());
    let found = bench.calls(thread, CONNECTORS, cut).await.unwrap();
    assert_eq!(text(&found), "through the gateway");
}
