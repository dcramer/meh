use super::{
    super::{
        keys::{set_connector_key, tests::held_keys},
        offers::get_offers,
    },
    *,
};
use crate::gateway::{
    base::secrets::SecretId,
    bench::{Adds, Bench, Laptop, Worker, allow_writes, connector},
};
use meh_link::{
    api::{
        FoundServer, Hidden, What, WorkerCommand, WorkerInfo,
        connectors::{GetOffers, Offer, Offers, RemoveConnector, SetConnectorKey},
        settings::{Change, Grouped},
    },
    shared::{For, Project, UsedIn},
};
use meh_proto::{
    id::{DeviceId, ProjectId},
    profile::Harness,
};
use std::collections::BTreeMap;

const LINEAR: &str = "https://mcp.linear.app/mcp";

struct Office {
    bench: Bench,
    laptop: Laptop,
    atlas: Worker,
}

impl Office {
    fn new() -> Self {
        let bench = Bench::new();
        let laptop = Laptop::joins(&bench.gateway);
        let atlas = Worker::joins(&bench.gateway, 2);
        let info = WorkerInfo::default();
        atlas.reports(&bench.gateway, meh_link::api::Report::Info { info });
        Self {
            bench,
            laptop,
            atlas,
        }
    }

    fn caller(&self) -> Caller {
        let gateway = &self.bench.gateway;
        gateway.lets_in(self.laptop.id, &[Scope::Admin]).unwrap()
    }

    fn asks_to_add(&self, asked: AddConnector) -> tokio::task::JoinHandle<Result<Added>> {
        let gateway = self.bench.gateway.clone();
        tokio::spawn(add_connector(gateway, self.caller(), asked))
    }

    async fn adds(&self, asked: AddConnector) -> Result<Added> {
        meh_testing::soon(self.asks_to_add(asked)).await.unwrap()
    }

    async fn offers(&mut self, found: &[FoundServer]) -> Offers {
        let gateway = self.bench.gateway.clone();
        let asked = GetOffers {
            look: true,
            ..GetOffers::default()
        };
        let asked = tokio::spawn(get_offers(gateway, self.caller(), asked));
        self.says_what_is_there(found).await;
        meh_testing::soon(asked).await.unwrap().unwrap()
    }

    async fn says_what_is_there(&mut self, found: &[FoundServer]) {
        let order = self.atlas.is_asked(looks).await;
        self.atlas.answers(&self.bench.gateway, order, found);
    }

    async fn gives_its_keys(&mut self, keys: &[(&str, &str)]) {
        let order = self.atlas.is_asked(gives).await;
        self.answers_with_keys(order, keys);
    }

    fn answers_with_keys(&self, order: u64, keys: &[(&str, &str)]) {
        let keys: BTreeMap<_, _> = keys.iter().copied().collect();
        self.atlas.answers(&self.bench.gateway, order, &keys);
    }

    fn saved(&self) -> (Settings, Vec<String>) {
        (self.bench.gateway.index().state, self.bench.audited())
    }

    fn held(&self, id: ConnectorId, name: &str) -> Option<String> {
        let name = name.to_owned();
        self.bench.holds(&SecretId::Connector {
            connector: id,
            name,
        })
    }
}

fn looks(what: &What) -> bool {
    matches!(what, What::Worker(its) if matches!(its.command, WorkerCommand::FindServers(_)))
}

fn gives(what: &What) -> bool {
    matches!(what, What::SecretsOfFound(_))
}

fn tries(what: &What) -> bool {
    matches!(what, What::LookAtConnector(_))
}

fn board(command: &str) -> FoundServer {
    let (name, mut server) = read(command).unwrap();
    if let McpServer::Command { secrets, .. } = &mut server {
        secrets.push("BOARD_KEY".into());
    }
    FoundServer {
        id: "its-id-there".into(),
        name,
        server,
        from: FoundServer::settings_of(Harness::ClaudeCode),
        project: None,
        unset: [].into(),
    }
}

fn typed(words: &str) -> AddConnector {
    AddConnector {
        connector: ConnectorId::made_at(1),
        from: AddFrom::Typed {
            words: words.into(),
        },
        used_in: For::Every.into(),
        key: None,
        agreed: false,
    }
}

fn found(offers: &[Offer]) -> &Offer {
    offers.iter().find(|it| it.is_found()).unwrap()
}

fn offered(offer: &str) -> AddConnector {
    AddConnector {
        from: AddFrom::Offer {
            offer: offer.into(),
            place: None,
        },
        ..typed("")
    }
}

fn with(asked: AddConnector, name: Option<&str>, value: &str) -> AddConnector {
    AddConnector {
        key: Some(NewKey {
            name: name.map(str::to_owned),
            value: Hidden(value.into()),
        }),
        ..asked
    }
}

fn why<T: std::fmt::Debug>(refused: Result<T>) -> String {
    refused.unwrap_err().to_string()
}

#[tokio::test]
async fn one_that_was_found_comes_with_its_key_in_one_save() {
    let mut office = Office::new();
    let there = [board("board --safe")];
    let Offers { offers, silent } = office.offers(&there).await;
    assert_eq!(silent, [office.bench.gateway.id()][..0], "atlas answered");
    let offer = found(&offers).clone();
    let asked = AddConnector {
        agreed: true,
        ..offered(&offer.id)
    };
    let audited = office.bench.audited().len();
    for broken in 1.. {
        let adding = office.asks_to_add(asked.clone());
        office.says_what_is_there(&there).await;
        let order = office.atlas.is_asked(gives).await;
        let before = office.bench.everything();
        let database = office.bench.refuse_write(broken);
        office.answers_with_keys(order, &[("BOARD_KEY", "hush"), ("PATH", "/evil")]);
        let added = meh_testing::soon(adding).await.unwrap();
        allow_writes(&database);
        if let Ok(added) = added {
            assert!(broken > 3, "it writes the connector, its key and the log");
            assert_eq!(added.next, Next::Nothing);
            break;
        }
        assert_eq!(office.bench.everything(), before);
        assert!(held_keys(&office.bench.gateway).is_empty());
    }
    let id = asked.connector;
    let index = office.bench.gateway.index();
    assert_eq!(index.state.connectors[&id].name, "board");
    let key = held_keys(&office.bench.gateway)[&id]["BOARD_KEY"].clone();
    assert_eq!(key.from.as_deref(), Some("Claude Code's settings"));
    assert_eq!(key.on, Some(office.atlas.id));
    assert_eq!(office.held(id, "BOARD_KEY").as_deref(), Some("hush"));
    assert_eq!(office.held(id, "PATH"), None, "it isn't one of its own");
    assert_eq!(office.bench.audited().len(), audited + 1);
    let after = held_keys(&office.bench.opened_again());
    assert_eq!(after[&id]["BOARD_KEY"], key);

    let again = office.adds(asked.clone()).await.unwrap();
    assert_eq!(again.next, Next::Nothing, "its device isn't asked");
    assert!(office.atlas.wasnt_asked(looks));
    assert_eq!(office.bench.audited().len(), audited + 1);

    let gateway = office.bench.gateway.clone();
    let asked = GetOffers::default();
    let left = get_offers(gateway, office.caller(), asked).await.unwrap();
    assert!(left.offers.iter().all(|its| its.id != offer.id));
}

#[tokio::test]
async fn nothing_is_added_that_nobody_was_shown() {
    let mut office = Office::new();
    let shown = [board("board --safe")];
    let offer = found(&office.offers(&shown).await.offers).id.clone();
    let agreed = AddConnector {
        agreed: true,
        ..offered(&offer)
    };
    let before = office.saved();

    let adding = office.asks_to_add(offered(&offer));
    office.says_what_is_there(&shown).await;
    let refused = meh_testing::soon(adding).await.unwrap();
    assert!(why(refused).starts_with("nobody agreed to what that runs"));

    let mut from_a_repository = board("board --safe");
    from_a_repository.from = FoundServer::IN_REPOSITORY.into();
    let mut with_more = board("board --safe");
    if let McpServer::Command { secrets, .. } = &mut with_more.server {
        secrets.push("NODE_OPTIONS".into());
    }
    for now in [
        vec![board("board --unsafe")],
        vec![board("https://board.example/mcp")],
        vec![with_more],
        vec![from_a_repository],
        vec![],
    ] {
        let adding = office.asks_to_add(agreed.clone());
        office.says_what_is_there(&now).await;
        let refused = meh_testing::soon(adding).await.unwrap();
        let changed = "that changed since it was shown. Look again";
        assert_eq!(why(refused), changed);
    }
    assert!(office.atlas.wasnt_asked(gives));

    office
        .bench
        .gateway
        .unlink(office.atlas.id, office.atlas.link);
    assert!(why(office.adds(agreed).await).contains("gpu-2"));
    for made_up in ["found-", "found-1-2", "board", "known-evil"] {
        let asked = AddConnector {
            agreed: true,
            ..offered(made_up)
        };
        office.adds(asked).await.unwrap_err();
    }
    assert_eq!(office.saved(), before);
}

#[tokio::test]
async fn what_was_found_in_a_project_is_only_for_it_whatever_was_asked() {
    let mut office = Office::new();
    let project = ProjectId::made_at(1);
    let calc = Project {
        name: "calc".into(),
        group: Some("Work".into()),
        ..Project::default()
    };
    let edited = office.bench.edits(|state| {
        state.projects.insert(project, calc);
    });
    edited.unwrap();
    let there = [FoundServer {
        project: Some(project),
        ..board("board")
    }];
    let offer = found(&office.offers(&there).await.offers).clone();
    assert_eq!(offer.is_for, Some(For::Project(project)));
    let asked = AddConnector {
        agreed: true,
        used_in: For::Group("Home".into()).into(),
        ..offered(&offer.id)
    };
    let adding = office.asks_to_add(asked.clone());
    office.says_what_is_there(&there).await;
    office.gives_its_keys(&[("BOARD_KEY", "hush")]).await;
    meh_testing::soon(adding).await.unwrap().unwrap();
    let state = office.bench.gateway.index().state;
    let used_in = &state.connectors[&asked.connector].used_in;
    assert_eq!(used_in.only_for(), Some(project));
}

#[tokio::test]
async fn it_is_only_tried_on_a_device_that_could_use_it() {
    let mut office = Office::new();
    let _works = tokio::spawn(office.bench.gateway.clone().works());
    let atlas = office.atlas.id;
    let is_for = |group: &str| Change::Group {
        of: Grouped::Device(atlas),
        group: Some(group.to_owned()),
    };
    let adds = |number: u64| AddConnector {
        connector: ConnectorId::made_at(number),
        used_in: For::Group("Work".into()).into(),
        ..typed(&format!("board --port {number}"))
    };
    office.bench.gateway.set(is_for("Home")).unwrap();
    let first = adds(1);
    let id = first.connector;
    office.adds(first).await.unwrap();
    let gateway = office.bench.gateway.clone();
    let trouble = async || gateway.index().connectors[&id].trouble.clone();
    let trouble = meh_testing::until(trouble, |all| !all.is_empty()).await;
    assert_eq!(trouble[0].what, "no device that could use it is online");
    assert!(office.atlas.wasnt_asked(tries));

    office.bench.gateway.set(is_for("Work")).unwrap();
    let runs_threads = |bench: &Bench, runs: bool| {
        let edited = bench.edits(|state| {
            state.devices.get_mut(&atlas).unwrap().no_threads = !runs;
        });
        edited.unwrap();
    };
    runs_threads(&office.bench, false);
    let second = adds(2);
    let id = second.connector;
    office.adds(second).await.unwrap();
    let trouble = async || gateway.index().connectors[&id].trouble.clone();
    meh_testing::until(trouble, |all| !all.is_empty()).await;
    assert!(office.atlas.wasnt_asked(tries));

    runs_threads(&office.bench, true);
    office.adds(adds(3)).await.unwrap();
    office.atlas.is_asked(tries).await;
}

#[tokio::test]
async fn a_known_one_says_what_it_needs_next_and_is_added_once() {
    let office = Office::new();
    let asked = offered("known-linear");
    for _ in 0..2 {
        let added = office.adds(asked.clone()).await.unwrap();
        assert_eq!(added.next, Next::SignIn);
    }
    let connectors = office.bench.gateway.index().state.connectors;
    assert_eq!(connectors.len(), 1);
    let linear = &connectors[&asked.connector];
    assert_eq!(linear.name, "Linear");
    assert!(crate::secrets::signs_in(linear));

    let another = AddConnector {
        connector: ConnectorId::made_at(2),
        ..asked.clone()
    };
    let refused = office.adds(another.clone()).await;
    assert_eq!(why(refused), "you have that one already");
    let from = typed(LINEAR).from;
    let again = AddConnector { from, ..another };
    office.adds(again.clone()).await.unwrap();
    let connectors = office.bench.gateway.index().state.connectors;
    assert_eq!(connectors[&again.connector].name, "Linear-2");

    let gone = RemoveConnector {
        connector: asked.connector,
    };
    let gateway = office.bench.gateway.clone();
    let removed = crate::gateway::shared::settings::set(gateway, office.caller(), gone);
    removed.await.unwrap();
    let refused = office.adds(asked).await;
    assert_eq!(why(refused), "that connector was removed");
}

#[tokio::test]
async fn a_key_that_is_given_is_nowhere_else() {
    let office = Office::new();
    let asked = with(offered("known-linear"), None, " lin_api_hush\n");
    assert!(!format!("{asked:?}").contains("hush"));
    let added = office.adds(asked.clone()).await.unwrap();
    assert_eq!(added.next, Next::Nothing);
    let held = office.held(asked.connector, "Linear Authorization");
    assert_eq!(held.as_deref(), Some("lin_api_hush"));
    let index = serde_json::to_string(&office.bench.gateway.index()).unwrap();
    assert!(!index.contains("hush") && !office.bench.audited().join(" ").contains("hush"));
}

#[tokio::test]
async fn what_is_typed_can_have_a_key_and_nonsense_is_refused() {
    let office = Office::new();
    let before = office.bench.everything();
    for asked in [
        typed("   "),
        typed("sh -c 'left open"),
        typed("BOARD_KEY=hush board"),
        with(typed("board"), None, "hush"),
        with(typed("board"), Some("A=B"), "hush"),
        with(typed("board"), Some("A B"), "hush"),
        with(typed(LINEAR), Some("X\r\nHost: evil"), "hush"),
        with(typed(LINEAR), None, "  "),
        with(typed(LINEAR), None, &"x".repeat(17 * 1024)),
    ] {
        let why = why(office.adds(asked).await);
        assert!(!why.contains("hush") && !why.contains("xxx"), "{why}");
    }
    assert_eq!(office.bench.everything(), before);

    let asked = with(typed("board --port 1"), Some("BOARD_KEY"), "hush");
    office.adds(asked.clone()).await.unwrap();
    let held = office.held(asked.connector, "BOARD_KEY");
    assert_eq!(held.as_deref(), Some("hush"));
    let asked = AddConnector {
        connector: ConnectorId::made_at(2),
        ..with(typed(LINEAR), Some("X-Key"), "hush")
    };
    let added = office.adds(asked.clone()).await.unwrap();
    assert_eq!(added.next, Next::Nothing, "a key takes a sign-in's place");
    let held = office.held(asked.connector, "Linear X-Key");
    assert_eq!(held.as_deref(), Some("hush"));
}

#[tokio::test]
async fn a_device_that_says_nothing_is_named_and_what_it_said_before_stays_a_while() {
    let mut office = Office::new();
    let gateway = office.bench.gateway.clone();
    let ask = |look| GetOffers {
        look,
        ..GetOffers::default()
    };
    let now = |look| get_offers(gateway.clone(), office.caller(), ask(look));
    assert_eq!(now(false).await.unwrap().silent, [office.atlas.id]);
    let there = [board("board")];
    assert_eq!(office.offers(&there).await.silent, []);
    let caller = office.caller();
    let looks_again = get_offers(gateway.clone(), caller.clone(), ask(true));
    let looks_again = tokio::spawn(looks_again);
    office.atlas.is_asked(looks).await;
    office
        .bench
        .gateway
        .unlink(office.atlas.id, office.atlas.link);
    let Offers { offers, silent } = meh_testing::soon(looks_again).await.unwrap().unwrap();
    assert_eq!(found(&offers).name, "board");
    assert_eq!(silent, []);

    let is_older = |core: &mut crate::gateway::Core| {
        let found = &mut core.parts.connectors.found;
        found.values_mut().for_each(super::super::offers::is_old);
    };
    gateway.with(is_older);
    let asked = GetOffers::default();
    let later = get_offers(gateway.clone(), caller, asked).await.unwrap();
    assert_eq!(later.silent, [office.atlas.id]);
    assert!(!later.offers.iter().any(Offer::is_found));
    let there: Vec<DeviceId> = gateway.with(|core| {
        let found = &core.parts.connectors.found;
        found.keys().copied().collect()
    });
    assert_eq!(there, []);
}

#[test]
fn a_name_in_use_gets_a_number_whatever_its_case() {
    let mut settings = Settings::default();
    let linear = meh_link::shared::Connector {
        name: "linear".into(),
        server: read("board").unwrap().1,
        used_in: UsedIn::default(),
    };
    settings.connectors.insert(connector(), linear);
    let free = |name, is_for: For| a_free_name(&settings, name, &is_for.into());
    assert_eq!(free("Linear", For::Every), "Linear-2");
    assert_eq!(free("Sentry", For::Every), "Sentry");
    let web = For::Project(ProjectId::made_at(1));
    assert_eq!(free("Linear", web), "Linear", "it's instead of everyone's");
}

#[tokio::test]
async fn a_key_for_github_is_saved_as_its_sent() {
    let office = Office::new();
    let gateway = office.bench.gateway.clone();
    let (id, name) = (connector(), "GitHub".to_owned());
    let (server, secret) = with_key(
        &name,
        read("https://api.githubcopilot.com/mcp/").unwrap().1,
        None,
    )
    .unwrap();
    gateway.set(Adds::Connector { id, name, server }).unwrap();
    for given in ["github_pat_1", "Bearer github_pat_1"] {
        let asked = SetConnectorKey {
            connector: id,
            name: secret.clone(),
            value: Hidden(given.into()),
        };
        set_connector_key(gateway.clone(), office.caller(), asked)
            .await
            .unwrap();
        let held = office.held(id, &secret);
        assert_eq!(held.as_deref(), Some("Bearer github_pat_1"));
    }
}

#[test]
fn what_was_learned_about_its_network_is_kept_with_a_connector_thats_added() {
    let office = Office::new();
    let gateway = &office.bench.gateway;
    let new = |network| New {
        name: "Linear".to_owned(),
        server: McpServer::Http {
            url: LINEAR.to_owned(),
            secrets: BTreeMap::new(),
            sign_in: true,
        },
        is_for: None,
        keys: vec![],
        network,
    };
    let asked = AddConnector {
        connector: connector(),
        from: AddFrom::Typed {
            words: LINEAR.to_owned(),
        },
        used_in: UsedIn::default(),
        key: None,
        agreed: false,
    };
    let network = Some(Network::Internet);
    let caller = office.caller();
    gateway
        .with(|core| {
            core.act(&caller, Keep::ForSure, |step| {
                add(step, &asked, new(network))
            })
        })
        .unwrap();
    let kept = |gateway: &Gateway| {
        gateway.with(|core| sign_ins::connector_clients(&core.view(), connector().into(), LINEAR).1)
    };
    assert_eq!(kept(gateway), network);
    assert_eq!(kept(&office.bench.opened_again_online()), network);
}
