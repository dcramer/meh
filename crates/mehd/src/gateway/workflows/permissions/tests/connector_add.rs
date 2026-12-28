use super::*;
use crate::{
    gateway::{
        bench::on_the_internet,
        components::connectors,
        shared::sign_ins::{self, Access},
        workflows::settings_areas,
    },
    internet::Internet,
};
use axum::{
    extract::Request,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use meh_link::shared::{Connector, For, McpServer, Project, UsedIn};
use meh_proto::id::ConnectorId;
use std::sync::{Arc, Mutex};

const ACME: &str = "https://mcp.acme.dev/mcp";
const LINEAR: &str = "https://mcp.linear.app/mcp";

type Heard = Arc<Mutex<Vec<String>>>;

struct Shop {
    office: Office,
    project: ProjectId,
    heard: Heard,
}

fn answers_to(host_and_path: &str) -> Response {
    let host = host_and_path.split('/').next().unwrap();
    let issuer = json!({
        "issuer": "https://login.acme.dev", "authorization_endpoint": "https://login.acme.dev/a",
        "token_endpoint": "https://login.acme.dev/t", "registration_endpoint": "https://login.acme.dev/r",
        "code_challenge_methods_supported": ["S256"],
    });
    match host {
        "open.acme.dev" | "mcp.context7.com" => "hello".into_response(),
        "down.acme.dev" => StatusCode::BAD_GATEWAY.into_response(),
        "key.acme.dev" => StatusCode::UNAUTHORIZED.into_response(),
        "sly.acme.dev" if host_and_path.ends_with("/mcp") && !host_and_path.contains("known") => {
            let named = "Bearer resource_metadata=\"https://192.168.1.1/its\"";
            (StatusCode::UNAUTHORIZED, [("www-authenticate", named)]).into_response()
        }
        "login.acme.dev" => axum::Json(issuer).into_response(),
        "mcp.acme.dev" if host_and_path.contains("well-known") => {
            let servers = json!({"authorization_servers": ["https://login.acme.dev"]});
            axum::Json(servers).into_response()
        }
        "mcp.acme.dev" => StatusCode::UNAUTHORIZED.into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

impl Shop {
    async fn new() -> Self {
        let heard = Heard::default();
        let hears = heard.clone();
        let internet = on_the_internet(move |to: String, _: Request| {
            hears.lock().unwrap().push(to.clone());
            async move { answers_to(&to) }
        });
        Self::on(internet.await, heard)
    }

    fn on(internet: Internet, heard: Heard) -> Self {
        let office = Office::with_bench(Bench::on(internet));
        sign_ins::trust_any_certificate(&office.gateway);
        let project = office.project;
        let shop = Self {
            office,
            project,
            heard,
        };
        shop.adds_project(project, "meh", None);
        shop.office.works();
        shop
    }

    fn adds_project(&self, id: ProjectId, name: &str, group: Option<&str>) {
        let project = Project {
            name: name.to_owned(),
            group: group.map(str::to_owned),
            ..Project::default()
        };
        let edits = |state: &mut State| {
            state.projects.insert(id, project);
        };
        self.edits(edits);
    }

    fn edits(&self, change: impl FnOnce(&mut State)) {
        self.office.edits(change);
    }

    fn has_one(&self, number: u64, name: &str, address: &str, used_in: UsedIn) {
        let connector = Connector {
            name: name.to_owned(),
            server: McpServer::Http {
                url: address.to_owned(),
                secrets: BTreeMap::new(),
                sign_in: false,
            },
            used_in,
        };
        self.edits(|state| {
            let id = ConnectorId::made_at(number);
            state.connectors.insert(id, connector);
        });
    }

    async fn asks(&self, call: &str, with: Value) -> std::result::Result<PermissionAnswer, String> {
        let office = &self.office;
        office
            .asks_for("connector_add", office.thread, call, with)
            .await
    }

    async fn asked(&self, call: &str, with: Value) -> PermissionId {
        let answer = self.asks(call, with).await.unwrap();
        answer.permission.unwrap_or_else(|| panic!("{answer:?}"))
    }

    async fn hears(&mut self, id: PermissionId) -> (String, bool) {
        let (order, over) = self.office.hears_outcome().await;
        assert_eq!(over.permission, id);
        self.office.has_noted(order, true);
        (over.outcome.for_the_agent, over.outcome.renews_agent)
    }

    async fn says_yes_and_hears(&mut self, id: PermissionId) -> (String, bool) {
        let looked = self.office.question(id).unwrap();
        assert_eq!(self.office.yes_to(id, &looked).unwrap(), None);
        self.hears(id).await
    }

    fn connectors(&self) -> Vec<Connector> {
        let state = self.office.gateway.index().state;
        state.connectors.values().cloned().collect()
    }

    fn access(&self, address: &str) -> Access {
        let gateway = &self.office.gateway;
        let whose = (*gateway.index().state.connectors.keys().next().unwrap()).into();
        let (clients, network) =
            gateway.with(|core| sign_ins::connector_clients(&core.view(), whose, address));
        clients.access(&address.parse().unwrap(), network)
    }

    fn listed(&self) -> Value {
        self.reads("connectors")
    }

    fn reads(&self, about: &str) -> Value {
        let gateway = &self.office.gateway;
        let read = |core: &mut crate::gateway::Core| {
            settings_areas::read(&core.view(), self.office.thread, about)
        };
        serde_json::from_str(&gateway.with(read).unwrap()).unwrap()
    }
}

#[tokio::test]
async fn a_known_one_is_added_by_name_and_its_sign_in_is_said() {
    let mut shop = Shop::new().await;
    let id = shop.asked("1", json!({"name": "linear"})).await;
    let question = shop.office.question(id).unwrap().question;
    assert_eq!(question.title, "Add Linear?");
    assert_eq!(question.text, "Only for meh.");
    let may = &question.extensions[0].may;
    assert_eq!(may[0].more.as_deref(), Some(LINEAR));
    assert!(may.iter().any(|line| line.icon == "log-in"));
    let (heard, renews) = shop.says_yes_and_hears(id).await;
    assert!(
        heard.contains("needs a sign-in, under Settings > Connectors"),
        "{heard}"
    );
    assert!(!renews, "there are no tools yet");
    let all = shop.connectors();
    assert_eq!(all[0].used_in, For::Project(shop.project).into());
    assert_eq!((all.len(), &*all[0].name), (1, "Linear"));
    assert!(matches!(&all[0].server, McpServer::Http { url, sign_in: true, .. } if url == LINEAR));
    assert!(
        shop.heard
            .lock()
            .unwrap()
            .iter()
            .all(|to| to.starts_with("linear.app")),
        "only its icon"
    );

    let answer = shop.asks("2", json!({"address": LINEAR})).await.unwrap();
    assert_eq!(answer.permission, None);
    let says = &answer.for_the_agent;
    assert!(
        says.contains("Linear is there already") && says.contains("needs a sign-in"),
        "{says}"
    );
}

#[tokio::test]
async fn nothing_is_sent_to_an_unknown_address_before_the_yes() {
    let mut shop = Shop::new().await;
    let id = shop.asked("1", json!({"address": ACME})).await;
    let question = shop.office.question(id).unwrap().question;
    assert_eq!(question.title, "Add mcp.acme.dev?");
    assert!(
        question.text.contains("Settings lists it as acme."),
        "{}",
        question.text
    );
    assert_eq!(question.extensions[0].may[0].more.as_deref(), Some(ACME));
    shop.office.says_no(id).unwrap();
    let (heard, _) = shop.hears(id).await;
    assert!(heard.contains("no"), "{heard}");
    assert!(shop.connectors().is_empty());
    assert!(shop.heard.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_agent_hears_what_each_server_needs() {
    for (address, says, signs_in, is_ready) in [
        (ACME, "needs a sign-in", true, false),
        (
            "https://key.acme.dev/mcp",
            "doesn't let meh in",
            false,
            false,
        ),
        ("https://down.acme.dev/mcp", "doesn't answer", false, false),
        (
            "https://sly.acme.dev/mcp",
            "doesn't let meh in",
            false,
            false,
        ),
        ("https://open.acme.dev/mcp", "is on for meh", false, true),
        ("https://mcp.context7.com/mcp", "is on for meh", false, true),
    ] {
        let mut shop = Shop::new().await;
        let id = shop.asked("1", json!({"address": address})).await;
        let (heard, renews) = shop.says_yes_and_hears(id).await;
        assert!(heard.contains(says), "{address}: {heard}");
        assert_eq!(renews, is_ready, "{address}");
        assert_eq!(shop.access(address), Access::Guarded, "{address}");
        let server = &shop.connectors()[0].server;
        let signs = matches!(server, McpServer::Http { sign_in: true, .. });
        assert_eq!(signs, signs_in, "{address}");
        assert!(
            !shop
                .heard
                .lock()
                .unwrap()
                .iter()
                .any(|to| to.contains("192.168"))
        );
    }
}

#[tokio::test]
async fn a_name_that_leads_home_ends_it_and_one_that_isnt_found_can_be_tried_again() {
    let looks = |name: &str| match name {
        "home.acme.dev" => vec!["10.0.0.5"],
        "both.acme.dev" => vec!["8.8.8.8", "10.0.0.5"],
        _ => vec![],
    };
    let internet = Internet::led_by(meh_link::tls::internet(), looks, None);
    let mut shop = Shop::on(internet, Heard::default());
    for (call, address) in [
        ("1", "https://home.acme.dev/mcp"),
        ("2", "https://both.acme.dev/mcp"),
    ] {
        let id = shop.asked(call, json!({"address": address})).await;
        let (heard, _) = shop.says_yes_and_hears(id).await;
        assert!(
            heard.contains("leads to this computer or the local network"),
            "{heard}"
        );
    }
    let id = shop
        .asked("3", json!({"address": "https://gone.acme.dev/mcp"}))
        .await;
    let looked = shop.office.question(id).unwrap();
    shop.office.yes_to(id, &looked).unwrap();
    let trouble = async || shop.office.shown(id).unwrap().trouble;
    let trouble = meh_testing::until(trouble, Option::is_some).await.unwrap();
    assert!(trouble.contains("couldn't be looked up"), "{trouble}");
    assert!(shop.connectors().is_empty());
}

#[tokio::test]
async fn behind_a_proxy_an_unknown_address_isnt_asked_for() {
    let shop = Shop::on(Internet::through_sandbox_proxy(), Heard::default());
    let why = shop.asks("1", json!({"address": ACME})).await.unwrap_err();
    assert!(
        why.contains("proxy") && why.contains("Settings > Connectors"),
        "{why}"
    );
    shop.asked("2", json!({"name": "Linear"})).await;
}

#[tokio::test]
async fn whats_the_persons_is_refused_and_said_where() {
    let shop = Shop::new().await;
    for with in [
        json!({"address": "npx -y board"}),
        json!({"address": "https://localhost/mcp"}),
        json!({"address": "https://acme.dev/s/sk-hush-hush/mcp"}),
        json!({"address": "https://acme.dev/mcp?key=hush"}),
    ] {
        let why = shop.asks("1", with).await.unwrap_err();
        assert!(why.contains("Settings > Connectors"), "{why}");
        assert!(!why.contains("hush") && !why.contains("board"), "{why}");
    }
    for with in [
        json!({"name": "Acme"}),
        json!({"name": "Acme", "address": ACME}),
        json!({"name": "Linear", "address": ACME}),
        json!({"name": "Linear", "command": "npx"}),
        json!({}),
    ] {
        shop.asks("1", with).await.unwrap_err();
    }
    let sites = shop.asks("1", json!({"name": "Datadog"})).await.unwrap();
    let says = sites.for_the_agent;
    assert!(says.contains("https://mcp.datadoghq.eu/v1/mcp"), "{says}");
    let known = shop
        .asked("2", json!({"address": "https://mcp.datadoghq.eu/v1/mcp/"}))
        .await;
    assert_eq!(
        shop.office.question(known).unwrap().question.title,
        "Add Datadog?"
    );
}

#[tokio::test]
async fn one_that_looks_like_another_goes_by_its_whole_address() {
    let mut shop = Shop::new().await;
    shop.has_one(
        5,
        "Acme  Tracker",
        "https://real.example/mcp",
        UsedIn::default(),
    );
    for (call, host, warns) in [
        ("1", "linear.evil.dev", true),
        ("2", "app.1inear.evil.dev", true),
        ("3", "linear-cloud.evil.dev", true),
        ("4", "mcp.acme-tracker.dev", false),
    ] {
        let address = format!("https://{host}/mcp");
        let id = shop.asked(call, json!({"address": address})).await;
        let question = shop.office.question(id).unwrap().question;
        assert_eq!(question.title, format!("Add {host}?"));
        assert!(
            !question.text.contains("Settings lists it as"),
            "{}",
            question.text
        );
        let warning = "Linear's own address is mcp.linear.app.";
        assert_eq!(
            question.text.starts_with(warning),
            warns,
            "{}",
            question.text
        );
    }
    let first = shop
        .asked("6", json!({"address": "https://linear.evil.dev/mcp"}))
        .await;
    let (heard, _) = shop.says_yes_and_hears(first).await;
    assert!(heard.contains("linear.evil.dev"), "{heard}");
    assert!(
        shop.connectors()
            .iter()
            .any(|its| its.name == "linear.evil.dev")
    );
}

#[tokio::test]
async fn what_only_another_project_has_changes_nothing_an_agent_hears() {
    let mut heard = vec![];
    for has_others in [false, true] {
        let mut shop = Shop::new().await;
        let (private, client) = (ProjectId::made_at(2), ProjectId::made_at(3));
        shop.adds_project(private, "private", None);
        shop.adds_project(client, "client", Some("Work"));
        if has_others {
            shop.has_one(5, "acme", ACME, For::Project(private).into());
            shop.has_one(6, "Linear", LINEAR, For::Project(client).into());
            let work = For::Group("Work".to_owned()).into();
            shop.has_one(7, "Notion", "https://mcp.notion.com/mcp", work);
        }
        let mut all = vec![shop.listed().to_string()];
        for (call, with) in [
            ("1", json!({"address": ACME})),
            ("2", json!({"name": "Linear"})),
            ("3", json!({"name": "Notion"})),
        ] {
            let answer = shop.asks(call, with).await.unwrap();
            let id = answer.permission.unwrap();
            all.push(answer.for_the_agent);
            all.push(shop.says_yes_and_hears(id).await.0);
        }
        heard.push(all);
    }
    assert_eq!(heard[0], heard[1]);
}

#[tokio::test]
async fn one_thats_off_here_is_the_persons_to_turn_on() {
    let shop = Shop::new().await;
    let mut elsewhere = UsedIn::default();
    let project = shop.office.gateway.index().state.projects[&shop.project].clone();
    elsewhere.turn_project(shop.project, &project, false);
    shop.has_one(5, "Acme", ACME, elsewhere);
    let why = shop.asks("1", json!({"address": ACME})).await.unwrap_err();
    assert!(
        why.contains("off here") && why.contains("Only they"),
        "{why}"
    );
    let listed = shop.listed();
    let connectors = listed["connectors"].as_array().unwrap();
    let acme = connectors.iter().find(|its| its["name"] == "Acme").unwrap();
    assert!(acme["state"].as_str().unwrap().starts_with("off here"));
    assert_eq!(acme["at"], "mcp.acme.dev", "never the path");
    assert_eq!(listed["changes"][0]["change"], "connector_add");
}

#[tokio::test]
async fn asking_twice_is_one_question_and_what_changed_meanwhile_counts() {
    let mut shop = Shop::new().await;
    let with = || json!({"address": ACME});
    let id = shop.asked("1", with()).await;
    assert_eq!(shop.asked("2", with()).await, id);
    let looked = shop.office.question(id).unwrap();
    let project = shop.project;
    shop.edits(|state| {
        let its = state.projects.get_mut(&project).unwrap();
        its.group = Some("Work".to_owned());
    });
    assert!(
        shop.office.yes_to(id, &looked).unwrap().is_some(),
        "it's in a group now"
    );
    shop.has_one(5, "acme", "https://other.example/mcp", UsedIn::default());
    let looked = shop.office.question(id).unwrap();
    assert!(
        !looked.question.text.contains("lists it as"),
        "that name is taken now"
    );
    shop.has_one(6, "Mine", ACME, UsedIn::default());
    let refused = shop.office.question(id).unwrap_err();
    assert!(
        refused.to_string().contains("Mine is there already"),
        "{refused}"
    );
    let (heard, _) = shop.hears(id).await;
    assert!(heard.contains("Mine is there already"), "{heard}");
    assert_eq!(shop.connectors().len(), 2);
}

#[tokio::test]
async fn a_no_counts_for_the_whole_host_and_a_restart_keeps_the_question() {
    let mut shop = Shop::new().await;
    let id = shop.asked("1", json!({"address": ACME})).await;
    shop.office.gateway = shop.office.bench.opened_again_online();
    shop.office.comes_back();
    shop.office.works();
    shop.office.question(id).unwrap();
    shop.office.says_no(id).unwrap();
    let again = json!({"address": "https://mcp.acme.dev/other"});
    shop.asks("2", again).await.unwrap_err();
    shop.asked("3", json!({"name": "Linear"})).await;
}

#[tokio::test]
async fn a_chat_gets_it_only_for_chats_beside_it() {
    let mut shop = Shop::new().await;
    let project = shop.project;
    shop.edits(|state| {
        let its = state.projects.get_mut(&project).unwrap();
        (its.is_for_chats, its.name) = (true, "Chats in Work".to_owned());
        its.group = Some("Work".to_owned());
    });
    let id = shop.asked("1", json!({"name": "Linear"})).await;
    assert_eq!(
        shop.office.question(id).unwrap().question.text,
        "Only for chats in Work."
    );
    shop.says_yes_and_hears(id).await;
    let state = shop.office.gateway.index().state;
    let used_in = &state.connectors.values().next().unwrap().used_in;
    assert_eq!(used_in.words(&state), "Chats in Work");
}

#[test]
fn what_a_request_saves_can_only_be_an_address() {
    let reads = |its: Value| serde_json::from_value::<connectors::AddServer>(its).is_ok();
    let project = ProjectId::made_at(1);
    assert!(reads(
        json!({"by": "request", "address": ACME, "project": project})
    ));
    assert!(!reads(
        json!({"by": "request", "address": ACME, "project": project, "key": "a"})
    ));
    assert!(!reads(
        json!({"by": "hand", "address": ACME, "project": project})
    ));
}

#[tokio::test]
async fn an_agent_finds_connectors_by_what_the_person_calls_them() {
    let shop = Shop::new().await;
    for about in [
        "connector",
        "Add the Linear connector to this project",
        "an MCP server",
        "They want to use linear here",
    ] {
        assert!(shop.reads(about)["connectors"].is_array(), "{about}");
    }
    for about in ["extensions", "install an extension with an MCP server"] {
        assert!(shop.reads(about)["extensions"].is_array(), "{about}");
    }
    for about in ["theme", "extensions or connectors"] {
        assert_eq!(shop.reads(about)["areas"].as_array().unwrap().len(), 2);
    }
}
