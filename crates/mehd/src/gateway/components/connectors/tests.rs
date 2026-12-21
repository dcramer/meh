use super::{keys::set_connector_key, *};
use crate::gateway::{
    Gateway, Keep, While,
    bench::{
        Adds, Bench, Laptop,
        acme::{Acme, package},
        allow, allow_writes, at_once,
    },
};
use meh_link::{
    api::{
        Hidden, Scope,
        calls::GetConnectorCalls,
        connectors::{RemoveConnector, SetConnectorKey},
        extensions::WriteToAccount,
        tools::ConnectorTool,
    },
    shared::McpServer,
};
use meh_proto::id::ClickId;
use serde_json::json;
use std::sync::LazyLock;

fn connector() -> ConnectorId {
    static ONE: LazyLock<ConnectorId> = LazyLock::new(|| ConnectorId::made_at(1));
    *ONE
}

fn at(url: &str) -> McpServer {
    McpServer::Http {
        url: url.into(),
        secrets: BTreeMap::new(),
        sign_in: false,
    }
}

fn office() -> (Bench, Laptop) {
    let bench = Bench::new();
    let laptop = Laptop::joins(&bench.gateway);
    bench
        .gateway
        .set(moves("https://mcp.linear.app/mcp"))
        .unwrap();
    (bench, laptop)
}

fn moves(url: &str) -> Adds {
    Adds::Connector {
        id: connector(),
        name: "Linear".into(),
        server: at(url),
    }
}

fn finds(about: &str) -> ConnectorTools {
    let tool = ConnectorTool {
        name: "find".into(),
        about: about.into(),
        ..ConnectorTool::default()
    };
    ConnectorTools {
        sum: format!("sum of {about}"),
        tools: vec![tool],
        left_out: 3,
        skills: vec![],
    }
}

fn describe(bench: &Bench, url: &str, tools: &ConnectorTools) -> Result<()> {
    bench.gateway.with(|core| {
        core.save(While::ItMoves, Keep::Soon, |step| {
            tools_described(step, connector(), at(url).mark(), tools)
        })
    })
}

#[test]
fn what_tools_do_is_kept_as_it_was_said_or_not_at_all() {
    let (bench, _) = office();
    let here = "https://mcp.linear.app/mcp";
    describe(&bench, here, &finds("Finds")).unwrap();
    assert_eq!(bench.gateway.tools_of(connector()).unwrap(), finds("Finds"));
    let before = bench.everything();
    let nothing_changed = |tools: &ConnectorTools, url: &str| {
        assert!(describe(&bench, url, tools).is_err());
        assert_eq!(bench.everything(), before);
    };
    nothing_changed(&finds(&"a".repeat(MOST_BYTES)), here);
    nothing_changed(&finds("Looks"), "https://mcp.linear.app/before");
    let database = bench.refuse_write(1);
    assert!(describe(&bench, here, &finds("Looks")).is_err());
    allow_writes(&database);
    assert_eq!(bench.everything(), before);
    let again = bench.opened_again();
    assert_eq!(again.index().connector_tools[&connector()], "sum of Finds");
    assert_eq!(again.tools_of(connector()).unwrap(), finds("Finds"));
}

#[test]
fn they_go_with_their_connector_and_when_it_moves() {
    let (bench, _laptop) = office();
    let (here, there) = ("https://mcp.linear.app/mcp", "https://mcp.linear.app/v2");
    let gateway = &bench.gateway;
    let gone = RemoveConnector {
        connector: connector(),
    };
    let ways: [(_, &dyn Fn() -> Result<()>); 2] = [
        (here, &|| gateway.set(moves(there))),
        (there, &|| gateway.set(gone)),
    ];
    for (from, asks) in ways {
        describe(&bench, from, &finds("Finds")).unwrap();
        let before = bench.everything();
        let refused = (1..).take_while(|number| {
            let database = bench.refuse_write(*number);
            let is_refused = asks().is_err();
            allow_writes(&database);
            if is_refused {
                assert_eq!(bench.everything(), before, "both or neither");
            }
            is_refused
        });
        assert!(refused.count() > 1);
        assert!(bench.gateway.index().connector_tools.is_empty());
        assert!(bench.gateway.tools_of(connector()).is_err());
        assert!(bench.opened_again().index().connector_tools.is_empty());
    }
}

#[test]
fn where_a_key_is_from_outlasts_a_restart_and_goes_with_the_key() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let app = Laptop::joins(gateway);
    let (id, name) = (connector(), "Tickets".to_owned());
    let server = McpServer::Command {
        command: "tickets".into(),
        args: vec![],
        secrets: vec!["KEY".into()],
    };
    gateway.set(Adds::Connector { id, name, server }).unwrap();
    let sets = |value: &str| {
        let asked = SetConnectorKey {
            connector: id,
            name: "KEY".into(),
            value: Hidden(value.into()),
        };
        let caller = gateway.lets_in(app.id, &[Scope::Admin]).unwrap();
        at_once(set_connector_key(gateway.clone(), caller, asked))
    };
    sets("one").unwrap();
    let since = |gateway: &Gateway| {
        let keys = gateway.index().keys;
        keys.get(&id).and_then(|keys| keys["KEY"].since_ms)
    };
    let first = since(gateway);
    assert!(first.is_some());

    let database = bench.refuse("INSERT ON secrets");
    sets("two").unwrap_err();
    allow(&database);
    assert_eq!(since(gateway), first, "the old key is still the one");
    assert_eq!(since(&bench.opened_again()), first);

    gateway.set(RemoveConnector { connector: id }).unwrap();
    assert_eq!(since(gateway), None);
    for gateway in [gateway, &bench.opened_again()] {
        assert!(gateway.core().parts.connectors.keys.is_empty());
    }
}

#[tokio::test]
async fn what_settings_change_is_among_the_calls_without_a_server_until_its_removed() {
    let (acme, bench) = Acme::opens().await;
    acme.keeps(package(|its| {
        its["api"] = json!(3);
        its["settings_writes"] = json!(true);
    }));
    acme.signs_in().await;
    let url = "https://acme.dev/things";
    let whose = Whose::Extension(acme.id);
    let writes = async |click| {
        let state = acme.gateway.index().state;
        let asked = WriteToAccount {
            extension: acme.id,
            drawn_for: acme.drawn_for(),
            mark: state.extensions[acme.id.as_str()].mark.clone(),
            click: ClickId::made_at(click),
            url: url.to_owned(),
            body: json!({"name": "hush"}),
        };
        let wrote = requests::write_to_account(acme.gateway.clone(), acme.caller(), asked);
        meh_testing::soon(wrote).await.unwrap()
    };
    let calls = async || {
        let (connector, most) = (whose, 9);
        let asked = GetConnectorCalls { connector, most };
        requests::get_connector_calls(acme.gateway.clone(), acme.caller(), asked).await
    };
    acme.says(url, 201, None, "");
    writes(1).await;
    acme.says(url, 409, None, "");
    writes(2).await;
    let listed = calls().await.unwrap();
    assert!(listed.calls.is_empty());
    let did = listed.from_settings.iter();
    let did: Vec<_> = did.map(|it| (&*it.tool, it.error.as_deref())).collect();
    let tool = "POST acme.dev/things";
    assert_eq!(did, [(tool, Some("It answered 409")), (tool, None)]);
    let counted = |now_ms| {
        let kept = acme
            .gateway
            .with(|core| core.view().read(|db| Ok(store::counted(db, now_ms)?)));
        kept.unwrap().get(&whose).copied()
    };
    let (now, days) = (crate::now_ms(), 24 * 60 * 60 * 1000);
    let its = counted(now).unwrap();
    assert!(its.last_ms.is_some());
    assert_eq!(its.this_week, 2);
    assert_eq!(counted(now + 8 * days).unwrap().this_week, 0);

    acme.removes();
    assert!(calls().await.is_err());
    assert_eq!(counted(now), None);
    drop(bench);
}
