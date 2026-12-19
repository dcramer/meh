use super::*;
use crate::gateway::{
    bench::{Bench, Laptop, allow_writes},
    together::reports,
};
use meh_link::{
    api::tools::ConnectorTool,
    shared::{McpServer, Op},
};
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
    let mut laptop = Laptop::joins(&bench.gateway);
    laptop.changes(&bench.gateway, moves("https://mcp.linear.app/mcp"));
    (bench, laptop)
}

fn moves(url: &str) -> Op {
    Op::Connector {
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
    }
}

fn describe(bench: &Bench, url: &str, tools: &ConnectorTools) -> Result<()> {
    let mut core = bench.gateway.core();
    reports::tools(&mut core, connector(), at(url).mark(), tools)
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
    let (bench, mut laptop) = office();
    let (here, there) = ("https://mcp.linear.app/mcp", "https://mcp.linear.app/v2");
    for (from, op) in [
        (here, moves(there)),
        (there, Op::ConnectorGone { id: connector() }),
    ] {
        describe(&bench, from, &finds("Finds")).unwrap();
        let before = bench.everything();
        let signed = [laptop.signs(op)];
        let gateway = &bench.gateway;
        let refused = (1..).take_while(|number| {
            let database = bench.refuse_write(*number);
            let is_refused = gateway.change(laptop.id, &signed).is_err();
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
