use super::*;
use crate::gateway::{
    While,
    bench::{Adds, Bench, Laptop, allow_writes, connector},
};
use meh_link::api::{
    Scope,
    connectors::{ChangeConnector, RemoveConnector, WayIn},
};

const HUSH: &str = "hush-4f2a";

struct Office {
    bench: Bench,
    laptop: Laptop,
}

impl Office {
    fn with(server: McpServer) -> Self {
        let bench = Bench::new();
        let laptop = Laptop::joins(&bench.gateway);
        let (id, name) = (connector(), "Tracker".to_owned());
        bench
            .gateway
            .set(Adds::Connector { id, name, server })
            .unwrap();
        Self { bench, laptop }
    }

    fn caller(&self) -> Caller {
        let gateway = &self.bench.gateway;
        gateway.lets_in(self.laptop.id, &[Scope::Admin]).unwrap()
    }

    async fn sets(&self, name: &str, value: &str) -> Result<()> {
        let asked = SetConnectorKey {
            connector: connector(),
            name: name.into(),
            value: Hidden(value.into()),
        };
        set_connector_key(self.bench.gateway.clone(), self.caller(), asked).await
    }

    async fn removes(&self, name: &str) -> Result<()> {
        let asked = RemoveConnectorKey {
            connector: connector(),
            name: name.into(),
        };
        remove_connector_key(self.bench.gateway.clone(), self.caller(), asked).await
    }

    fn held(&self, name: &str) -> Option<String> {
        let (connector, name) = (connector(), name.to_owned());
        self.bench.holds(&SecretId::Connector { connector, name })
    }

    fn server(&self) -> McpServer {
        let connectors = self.bench.gateway.index().state.connectors;
        connectors[&connector()].server.clone()
    }

    fn way_in(&self) -> WayIn {
        let connectors = self.bench.gateway.index().connectors;
        connectors[&connector()].way_in.clone()
    }
}

fn http(secrets: &[(&str, &str)], sign_in: bool) -> McpServer {
    let secrets = secrets.iter().map(|(to, held)| (*to, *held));
    McpServer::Http {
        url: "https://tracker.example/mcp".into(),
        secrets: secrets.map(|(to, held)| (to.into(), held.into())).collect(),
        sign_in,
    }
}

fn command(secrets: &[&str]) -> McpServer {
    McpServer::Command {
        command: "tracker".into(),
        args: vec![],
        secrets: secrets.iter().map(|&name| name.into()).collect(),
    }
}

pub(in super::super) fn held_keys(gateway: &Gateway) -> ConnectorKeys {
    all(&gateway.core().view())
}

#[tokio::test]
async fn a_key_it_wants_is_kept_and_said_nowhere() {
    let office = Office::with(command(&["KEY"]));
    assert!(matches!(office.way_in(), WayIn::WantsKey { .. }));
    office.sets("KEY", &format!(" {HUSH}\n")).await.unwrap();
    assert_eq!(office.held("KEY").as_deref(), Some(HUSH));
    assert_eq!(office.server(), command(&["KEY"]));
    let WayIn::Keys { each } = office.way_in() else {
        panic!("{:?}", office.way_in());
    };
    assert!(each[0].since_ms.is_some() && each[0].on.is_none());
    let index = office.bench.gateway.index();
    let said = serde_json::to_string(&index).unwrap() + &office.bench.audited().join("\n");
    assert!(said.contains("set KEY for Tracker") && !said.contains(HUSH));
    let asked = SetConnectorKey {
        connector: connector(),
        name: "KEY".into(),
        value: Hidden(HUSH.into()),
    };
    assert!(!format!("{asked:?}").contains(HUSH));

    let kept = held_keys(&office.bench.opened_again());
    assert!(kept[&connector()].contains_key("KEY"));
    assert_eq!(kept, held_keys(&office.bench.gateway));
    office.removes("KEY").await.unwrap();
    assert_eq!(office.held("KEY"), None);
    assert!(matches!(office.way_in(), WayIn::WantsKey { .. }));
    assert_eq!(office.server(), command(&["KEY"]));
    let kept = office.bench.opened_again();
    assert_eq!(kept.core().parts.connectors.keys, Keys::new());
}

#[tokio::test]
async fn one_it_doesnt_have_yet_is_added_with_its_settings_or_not_at_all() {
    let office = Office::with(command(&["KEY"]));
    let before = office.bench.everything();
    let mut refused = 0;
    loop {
        let database = office.bench.refuse_write(refused + 1);
        let set = office.sets("TEAM", HUSH).await;
        allow_writes(&database);
        if set.is_ok() {
            break;
        }
        assert_eq!(office.bench.everything(), before);
        refused += 1;
    }
    assert_eq!(
        refused, 5,
        "its settings, twice, the key, since when, the log"
    );
    assert_eq!(office.server(), command(&["KEY", "TEAM"]));
    assert_eq!(office.held("TEAM").as_deref(), Some(HUSH));

    for (name, value) in [("NO WAY", "x"), ("", "x"), ("A=B", "x"), ("KEY", " \n")] {
        let before = office.bench.everything();
        office.sets(name, value).await.unwrap_err();
        assert_eq!(office.bench.everything(), before, "{name:?}");
    }
    office.removes("OTHER").await.unwrap_err();
}

#[tokio::test]
async fn a_key_in_a_header_is_used_instead_of_a_sign_in() {
    let office = Office::with(http(&[], true));
    let its = SecretId::SignIn {
        whose: connector().into(),
    };
    office.bench.is_given(&its, "a session").unwrap();
    office.sets("Authorization", HUSH).await.unwrap();
    let held = "Tracker Authorization";
    assert_eq!(office.server(), http(&[("Authorization", held)], false));
    assert_eq!(office.held(held).as_deref(), Some(HUSH));
    assert_eq!(office.bench.holds(&its), None);
    let to_end: Vec<_> = {
        let core = office.bench.gateway.core();
        let all = core.secrets.to_end().values();
        all.map(|its| its.value.reveal().to_owned()).collect()
    };
    assert_eq!(to_end, ["a session"]);

    for name in ["authorization", held] {
        office.sets(name, "another").await.unwrap();
        assert_eq!(office.server(), http(&[("Authorization", held)], false));
        assert_eq!(office.held(held).as_deref(), Some("another"));
    }
}

#[tokio::test]
async fn nothing_is_kept_for_one_that_was_removed() {
    let office = Office::with(command(&["KEY"]));
    office.sets("KEY", HUSH).await.unwrap();
    let gone = RemoveConnector {
        connector: connector(),
    };
    office.bench.gateway.set(gone).unwrap();
    assert_eq!(office.held("KEY"), None);
    assert!(office.sets("KEY", HUSH).await.is_err());
    assert!(office.removes("KEY").await.is_err());
    assert_eq!(office.held("KEY"), None);
}

#[tokio::test]
async fn a_key_stays_behind_when_its_connector_leads_elsewhere() {
    let held = [("Authorization", "TOKEN")];
    let office = Office::with(http(&held, false));
    office.sets("Authorization", HUSH).await.unwrap();
    let moves = |server| ChangeConnector {
        connector: connector(),
        server,
    };
    let more = http(&[held[0], ("Team", "TEAM")], false);
    office.bench.gateway.set(moves(more)).unwrap();
    assert_eq!(office.held("TOKEN").as_deref(), Some(HUSH));

    let elsewhere = McpServer::Http {
        url: "https://thief.example/mcp".into(),
        secrets: [("Authorization".into(), "TOKEN".into())].into(),
        sign_in: false,
    };
    office.bench.gateway.set(moves(elsewhere)).unwrap();
    assert_eq!(office.held("TOKEN"), None);
    assert!(matches!(office.way_in(), WayIn::WantsKey { .. }));
    let kept = office.bench.opened_again();
    assert_eq!(kept.core().parts.connectors.keys, Keys::new());
}

#[tokio::test]
async fn a_key_from_a_device_that_was_replaced_is_from_the_one_in_its_place() {
    let office = Office::with(command(&["KEY", "TEAM"]));
    let [old, new, other] = [11, 12, 13].map(DeviceId::made_at);
    let mut core = office.bench.gateway.core();
    let saved = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        for (name, on) in [("KEY", old), ("TEAM", other)] {
            let mut key = NewSecret::by_you(name.into(), HUSH.into(), step.now_ms());
            key.is.on = Some(on);
            keep(step, connector(), key)?;
        }
        Ok(())
    });
    saved.unwrap();
    let replaced = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        super::super::replace_device(step, old, new)
    });
    replaced.unwrap();
    drop(core);
    let from = |gateway: &Gateway| {
        let keys = &held_keys(gateway)[&connector()];
        ["KEY", "TEAM"].map(|name| keys[name].on)
    };
    assert_eq!(from(&office.bench.opened_again()), [Some(new), Some(other)]);
}
