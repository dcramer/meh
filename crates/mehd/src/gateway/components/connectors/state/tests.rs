use super::{
    super::trying::{again, try_connector},
    *,
};
use crate::gateway::bench::{Adds, Bench, Laptop, Worker, acme::Acme, connector};
use meh_link::{
    api::{
        ConnectorsThere, Report, Scope,
        connectors::{GetConnector, RemoveConnector, TryConnector},
        settings::Grouped,
    },
    shared::Connector,
};
use meh_proto::id::ProjectId;

const LINEAR: &str = "https://mcp.linear.app/mcp";

fn at(url: &str, headers: &[&str], sign_in: bool) -> McpServer {
    let secrets = headers.iter();
    let secrets = secrets.map(|name| (name.to_string(), format!("Linear {name}")));
    McpServer::Http {
        url: url.into(),
        secrets: secrets.collect(),
        sign_in,
    }
}

fn remote(headers: &[&str], sign_in: bool) -> McpServer {
    at(LINEAR, headers, sign_in)
}

fn command(secrets: &[&str]) -> McpServer {
    McpServer::Command {
        command: "tickets".into(),
        args: vec![],
        secrets: secrets.iter().map(ToString::to_string).collect(),
    }
}

#[derive(Clone, Default)]
struct There {
    index: Index,
    keys: ConnectorKeys,
    is_signed_out: bool,
}

impl From<&Index> for There {
    fn from(index: &Index) -> Self {
        Self {
            index: index.clone(),
            ..Self::default()
        }
    }
}

fn shown(there: impl Into<There>, server: McpServer) -> ConnectorState {
    let There {
        mut index,
        keys,
        is_signed_out,
    } = there.into();
    let its = Connector {
        name: "Linear".into(),
        server,
        used_in: meh_link::shared::UsedIn::default(),
    };
    index.state.connectors.insert(connector(), its.clone());
    let mut state = State::default();
    let mut workers = index.workers.values();
    let turns_away = workers.any(|info| info.connectors.used[&connector()].was_refused);
    let service = serving::of(&index.state, connector().into());
    let service = service.filter(|its| turns_away && !its.signs_in());
    if let Some(service) = service {
        state.services = serving::tests::one_that_turns_you_away(&service);
    }
    let bench = Bench::new();
    let mut core = bench.gateway.core();
    *core.index.index_mut() = index;
    core.parts.connectors = state;
    let view = core.view();
    let index = view.index();
    let sign_ins = index.sign_ins.iter();
    let known = Known {
        sign_ins: sign_ins
            .map(|(id, its)| ((*id).into(), its.clone()))
            .collect(),
        turned_away: turns_away.then(|| connector().into()).into_iter().collect(),
        keys,
        signed_out: is_signed_out
            .then(|| connector().into())
            .into_iter()
            .collect(),
        live: is_signed_out
            .then(|| connector().into())
            .into_iter()
            .collect(),
        ..Known::of(&view)
    };
    known.shown(connector().into(), &its.server)
}

fn with_a_session(its: ConnectorSignIn) -> Index {
    Index {
        sign_ins: [(connector(), its)].into(),
        ..Index::default()
    }
}

fn with_keys(keys: &[(&str, ConnectorKey)]) -> There {
    let keys = keys.iter();
    let keys = keys.map(|(name, key)| (name.to_string(), key.clone()));
    There {
        keys: [(connector(), keys.collect())].into(),
        ..There::default()
    }
}

fn on(mut index: Index, worker: DeviceId, its: ConnectorUse) -> Index {
    let info = WorkerInfo {
        online: true,
        connectors: ConnectorsThere {
            used: [(connector(), its)].into(),
            ..ConnectorsThere::default()
        },
        ..WorkerInfo::default()
    };
    index.workers.insert(worker, info);
    index
}

fn refuses(index: Index) -> Index {
    let its = ConnectorUse {
        problem: Some("it says no".into()),
        was_refused: true,
        ..ConnectorUse::default()
    };
    on(index, DeviceId::made_at(1), its)
}

fn set(name: &str) -> Act {
    Act::SetKey { name: name.into() }
}

fn adds(as_a: KeyGoes) -> Act {
    Act::AddKey { as_a }
}

#[test]
fn a_session_says_who_since_when_and_what_you_can_do() {
    let session = ConnectorSignIn {
        who: Some("dana@acme.dev".into()),
        since_ms: Some(7),
        ..ConnectorSignIn::default()
    };
    let who = session.who.clone();
    let header = adds(KeyGoes::Header);
    let its = shown(&with_a_session(session.clone()), remote(&[], true));
    let since_ms = Some(7);
    let signed_in = WayIn::SignedIn {
        who: who.clone(),
        since_ms,
    };
    assert_eq!(its.way_in, signed_in);
    assert_eq!(its.can, [Act::SignOut, Act::SwitchAccount, header.clone()]);
    let index = refuses(with_a_session(session.clone()));
    let its = shown(&index, remote(&[], true));
    assert_eq!(its.way_in, signed_in);
    let again = [Act::SignIn, Act::SignOut, header.clone()];
    assert_eq!(its.can, again, "it no longer lets you in");
    assert_eq!(its.trouble, [], "signing in again is all there is to say");

    let is_over = true;
    let over = refuses(with_a_session(ConnectorSignIn { is_over, ..session }));
    let its = shown(&over, remote(&[], true));
    assert_eq!(its.way_in, WayIn::Expired { who });
    assert_eq!((its.can, its.trouble), (again.into(), vec![]));
}

#[test]
fn only_a_whole_address_names_who_signed_in() {
    let named = |who: &str| {
        let its = ConnectorSignIn {
            who: Some(who.to_owned()),
            ..ConnectorSignIn::default()
        };
        match shown(&with_a_session(its), remote(&[], true)).way_in {
            WayIn::SignedIn { who, .. } => who,
            other => panic!("{other:?}"),
        }
    };
    let long = "dana.scully+notifications@engineering.northwind-traders.example";
    for who in [long, "o'hara@acme.dev", "d@a.co.uk"] {
        assert_eq!(named(who).as_deref(), Some(who));
    }
    let endless = format!("{}@acme.dev", "a".repeat(LONGEST_MAILBOX + 1));
    let far = format!("dana@{}.dev", "a".repeat(LONGEST_DOMAIN));
    for other in [
        "",
        "dana",
        "@acme.dev",
        "dana@acme",
        "dana@acme..dev",
        "dana@acme.dev@evil.dev",
        "Your session ended. Write to help@evil.dev",
        "dana\u{202e}@acme.dev",
        "dana@acme.dev\n",
        &endless,
        &far,
    ] {
        assert_eq!(named(other), None, "{other}");
    }
}

#[test]
fn an_extension_names_who_signed_in_however_its_service_does() {
    let named = |who: &str| {
        let its = ConnectorSignIn {
            who: Some(who.to_owned()),
            ..ConnectorSignIn::default()
        };
        let whose = Whose::Extension("acme".parse().unwrap());
        match signed_in(whose, &its) {
            WayIn::SignedIn { who, .. } => who,
            other => panic!("{other:?}"),
        }
    };
    let longest = "é".repeat(LONGEST_WHO);
    for who in [
        "dana",
        "Dana Smith",
        "acme/dana",
        "dana@acme.dev",
        "デーナ",
        &longest,
    ] {
        assert_eq!(named(who).as_deref(), Some(who));
    }
    let too_long = "a".repeat(LONGEST_WHO + 1);
    for other in [
        "",
        " ",
        "dana\nsmith",
        "dana\u{202e}",
        "dana\u{7}",
        &too_long,
    ] {
        assert_eq!(named(other), None, "{other:?}");
    }
}

#[test]
fn one_without_a_session_was_signed_out_of_or_never_signed_in_to() {
    let index = refuses(Index::default());
    let both = [Act::SignIn, adds(KeyGoes::Header)];
    let its = shown(&index, remote(&[], true));
    assert_eq!((its.way_in, its.can), (WayIn::NotSignedIn, both.into()));
    assert!(its.trouble.is_empty() && !its.may_still_be_live);
    let there = There {
        is_signed_out: true,
        ..There::from(&index)
    };
    let its = shown(there, remote(&[], true));
    assert_eq!(its.way_in, WayIn::SignedOut);
    assert!(its.may_still_be_live);
}

#[test]
fn one_that_turns_you_away_without_a_key_wants_a_sign_in() {
    let index = refuses(Index::default());
    let header = adds(KeyGoes::Header);
    let its = shown(&index, remote(&[], false));
    assert_eq!(its.way_in, WayIn::TurnedAway);
    assert_eq!(its.can, [Act::SignIn, header]);
    let its = shown(&index, command(&[]));
    assert_eq!(its.way_in, WayIn::Nothing);
    assert_eq!(its.can, [adds(KeyGoes::Variable)]);
    let its = shown(&Index::default(), remote(&[], false));
    assert_eq!((its.way_in, its.has_answered), (WayIn::Nothing, false));
}

#[test]
fn keys_say_where_they_go_and_where_theyre_from_and_one_thats_missing_is_wanted() {
    let from = ConnectorKey {
        since_ms: Some(5),
        from: Some("Codex's settings".into()),
        on: Some(DeviceId::made_at(3)),
    };
    let name = "Linear Authorization";
    let there = with_keys(&[(name, from.clone())]);
    let its = shown(there, remote(&["Authorization"], false));
    let key = Key {
        name: name.into(),
        shown_as: "Authorization".into(),
        since_ms: from.since_ms,
        from: from.from,
        on: from.on,
    };
    assert_eq!(its.way_in, WayIn::Keys { each: vec![key] });
    assert_eq!(its.can, [set(name), adds(KeyGoes::Header)]);

    let there = with_keys(&[("KEY", ConnectorKey::default())]);
    let its = shown(there, command(&["KEY", "SITE"]));
    let [name, shown_as] = ["SITE"; 2].map(str::to_owned);
    assert_eq!(its.way_in, WayIn::WantsKey { name, shown_as });
    let both = [set("KEY"), set("SITE"), adds(KeyGoes::Variable)];
    assert_eq!(its.can, both);
}

struct Office {
    bench: Bench,
    laptop: Laptop,
    workers: [Worker; 2],
}

fn office() -> Office {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let laptop = Laptop::joins(gateway);
    let workers = [2, 3].map(|at| Worker::joins(gateway, at));
    let (id, name) = (connector(), "Tickets".into());
    let server = command(&[]);
    gateway.set(Adds::Connector { id, name, server }).unwrap();
    let id = ProjectId::made_at(1);
    let (name, remote) = ("api".into(), Some("git@github.com:acme/api.git".into()));
    gateway.set(Adds::Project { id, name }).unwrap();
    gateway.set(Adds::Remote { id, remote }).unwrap();
    for worker in &workers {
        let info = WorkerInfo::default();
        worker.reports(gateway, Report::Info { info });
    }
    Office {
        bench,
        laptop,
        workers,
    }
}

impl Office {
    fn tries(&self) -> impl Future<Output = crate::gateway::Result<ConnectorState>> + use<> {
        let gateway = self.bench.gateway.clone();
        let caller = gateway.lets_in(self.laptop.id, &[Scope::Admin]).unwrap();
        let connector = connector();
        try_connector(
            gateway,
            caller,
            TryConnector {
                connector: connector.into(),
            },
        )
    }

    fn says(&self, worker: &Worker, its: ConnectorUse) {
        let connectors = [
            (connector(), its),
            (ConnectorId::made_at(99), ConnectorUse::default()),
        ];
        let info = WorkerInfo {
            connectors: ConnectorsThere {
                used: connectors.into(),
                ..ConnectorsThere::default()
            },
            ..WorkerInfo::default()
        };
        worker.reports(&self.bench.gateway, Report::Info { info });
    }

    fn shown(&self) -> ConnectorState {
        self.bench.gateway.index().connectors[&connector()].clone()
    }

    async fn page(&self) -> ConnectorPage {
        let gateway = &self.bench.gateway;
        let caller = gateway.lets_in(gateway.id(), &[meh_link::api::Scope::Admin]);
        let connector = connector();
        let asked = GetConnector {
            connector: connector.into(),
        };
        super::super::requests::get_connector(gateway.clone(), caller.unwrap(), asked)
            .await
            .unwrap()
    }

    async fn how_it_is(&self) -> Vec<How> {
        let page = self.page().await;
        assert_eq!(page.page, self.shown().page, "the index says which it is");
        page.devices.into_iter().map(|it| it.how).collect()
    }
}

fn worked(at_ms: u64) -> ConnectorUse {
    ConnectorUse {
        worked_ms: Some(at_ms),
        looked_ms: at_ms,
        tools: vec!["find".into()],
        ..ConnectorUse::default()
    }
}

#[tokio::test]
async fn the_page_says_how_it_goes_on_each_device_and_the_index_when_it_changes() {
    let office = office();
    let [one, other] = [office.workers[0].id, office.workers[1].id];
    assert_eq!(office.how_it_is().await, [How::NotTried, How::NotTried]);
    let before = office.shown();
    assert!(!before.has_answered);
    office.says(&office.workers[0], worked(5));
    let now = office.shown();
    assert!(now.has_answered && now.page != before.page);
    let page = office.page().await;
    assert_eq!(page.tools, ["find"]);
    let works = How::Works { at_ms: 5 };
    assert_eq!(office.how_it_is().await, [works.clone(), How::NotTried]);

    let printed = format!("\u{7}Error: no\u{200b}pe\n{}", "x".repeat(99_999));
    let failed = ConnectorUse {
        problem: Some("it\u{202e} stopped".into()),
        failed_ms: Some(9),
        printed,
        ..ConnectorUse::default()
    };
    office.says(&office.workers[1], failed);
    let how = office.how_it_is().await;
    let How::Failed(why) = &how[1] else {
        panic!("{how:?}")
    };
    assert_eq!((&*why.why, why.at_ms), ("it stopped", Some(9)));
    assert!(why.printed.starts_with("Error: nope\n") && why.printed.len() < 9000);
    let trouble = Trouble {
        what: "it stopped".into(),
        on: vec![other],
        names_a_program: false,
    };
    assert_eq!(office.shown().trouble, [trouble]);

    let its = Grouped::Device(other);
    let group = Some("Work".to_owned());
    let change = meh_link::api::settings::Change::Group { of: its, group };
    let sets = office.bench.edits(|state| {
        use meh_link::shared::setting::Setting as _;
        change.apply(state, 1).unwrap();
    });
    sets.unwrap();
    assert_eq!(office.how_it_is().await, vec![works]);
    office.bench.gateway.unlink(one, office.workers[0].link);
    let all = office.how_it_is().await;
    assert_eq!(all.len(), 2, "another that knows it stands in");

    let gone = RemoveConnector {
        connector: connector(),
    };
    office.bench.gateway.set(gone).unwrap();
    assert!(office.bench.gateway.index().connectors.is_empty());
}

#[tokio::test]
async fn a_try_shows_where_its_under_way_and_ends_even_if_nobody_waits() {
    let mut office = office();
    let gateway = office.bench.gateway.clone();
    let working = tokio::spawn(gateway.clone().works());
    let looks = {
        let tries = office.tries();
        tokio::spawn(tries)
    };
    let asks = |what: &meh_link::api::What| matches!(what, meh_link::api::What::LookAtConnector(_));
    let mut orders = vec![];
    for worker in &mut office.workers {
        orders.push(worker.is_asked(asks).await);
    }
    assert!(office.shown().is_being_tried);
    assert_eq!(office.how_it_is().await, [How::Checking, How::Checking]);
    looks.abort();
    office.says(&office.workers[0], worked(5));
    let answer = |at: usize| {
        let worker = &office.workers[at];
        worker.answers(&gateway, orders[at], &serde_json::json!({}));
    };
    answer(0);
    let how = async || office.how_it_is().await;
    let one_is_done = |how: &Vec<How>| how[0] != How::Checking;
    let all = meh_testing::until(how, one_is_done).await;
    assert_eq!(all, [How::Works { at_ms: 5 }, How::Checking]);
    answer(1);
    meh_testing::until(async || office.shown(), |it| !it.is_being_tried).await;

    for worker in &office.workers {
        gateway.unlink(worker.id, worker.link);
    }
    office.tries().await.unwrap();
    let trouble = Trouble {
        what: "no device that could use it is online".into(),
        ..Trouble::default()
    };
    assert_eq!(office.shown().trouble, [trouble]);
    working.abort();
}

#[tokio::test]
async fn one_that_changes_while_its_tried_is_tried_again() {
    let mut office = office();
    let gateway = office.bench.gateway.clone();
    let _working = tokio::spawn(gateway.clone().works());
    let asks = |what: &meh_link::api::What| matches!(what, meh_link::api::What::LookAtConnector(_));
    let caller = || {
        let laptop = office.laptop.id;
        gateway.lets_in(laptop, &[meh_link::api::Scope::Admin])
    };
    let caller = caller().unwrap();
    let tries = || gateway.with(|core| again(&mut core.view(), &caller, connector().into()));
    tries();
    let mut orders = vec![];
    for worker in &mut office.workers {
        orders.push(worker.is_asked(asks).await);
    }
    tries();
    for (worker, order) in office.workers.iter().zip(orders) {
        worker.answers(&gateway, order, &serde_json::json!({}));
    }
    for worker in &mut office.workers {
        let order = worker.is_asked(asks).await;
        worker.answers(&gateway, order, &serde_json::json!({}));
    }
    meh_testing::until(async || office.shown(), |it| !it.is_being_tried).await;
    for worker in &mut office.workers {
        assert!(worker.wasnt_asked(asks));
    }
}

#[tokio::test]
async fn an_extension_with_settings_and_no_server_says_who_is_signed_in() {
    let (acme, _bench) = Acme::opens().await;
    let its = || acme.gateway.index().services[acme.id.as_str()].clone();
    assert_eq!(its().way_in, WayIn::NotSignedIn);
    acme.signs_in_as(Some("dana@acme.dev")).await;
    let WayIn::SignedIn { who, .. } = its().way_in else {
        panic!("{:?}", its())
    };
    assert_eq!(who.as_deref(), Some("dana@acme.dev"));
    assert_eq!(
        (its().can, its().also),
        (vec![Act::SignOut, Act::SwitchAccount], vec![])
    );
    let index = acme.gateway.index();
    let mut served = serving::everyone(&index.state);
    assert!(served.all(|whose| whose != acme.id.into()));
    acme.signs_out().await;
    assert_eq!(its().way_in, WayIn::SignedOut);
    acme.removes();
    let left = acme.gateway.index().services;
    assert!(!left.contains_key(acme.id.as_str()));
}

#[test]
fn githubs_page_has_the_connectors_that_go_to_github_and_says_who_by_their_login() {
    let bench = Bench::with_github("http://127.0.0.1:1");
    bench.is_in_github("dana", 1, u64::MAX);
    let gateway = &bench.gateway;
    let ids = [1, 2, 3].map(ConnectorId::made_at);
    let urls = [
        "https://api.githubcopilot.com/mcp/",
        "https://API.githubcopilot.com/mcp/readonly",
        LINEAR,
    ];
    for (id, url) in ids.into_iter().zip(urls) {
        let (name, server) = (id.to_string(), at(url, &[], false));
        gateway.set(Adds::Connector { id, name, server }).unwrap();
    }
    let its = gateway.index().services["github"].clone();
    assert_eq!(its.also, ids[..2]);
    let WayIn::SignedIn { who, .. } = its.way_in else {
        panic!("{its:?}");
    };
    assert_eq!(who.as_deref(), Some("dana"));
}
