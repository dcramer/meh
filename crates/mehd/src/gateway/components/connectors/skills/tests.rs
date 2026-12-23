use super::*;
use crate::{
    gateway::{
        bench::{Adds, Bench, Laptop, connector, project, with_a_thread},
        components::connectors::requests::get_connector_tools,
    },
    mcp::skills::{DIFFERS, tests::Files},
};
use axum::{
    Json, Router,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
};
use meh_link::{
    api::{
        Scope,
        connectors::{ChangeConnector, RemoveConnector},
        tools::GetConnectorTools,
    },
    shared::{AskedFor, McpServer},
};
use serde_json::{Value, json};
use tokio::net::TcpListener;

const URI: &str = "skill://refunds/SKILL.md";

struct Shop {
    bench: Bench,
    laptop: Laptop,
    files: Files,
    whose: Whose,
    url: String,
}

fn at(url: &str) -> McpServer {
    McpServer::Http {
        url: url.to_owned(),
        secrets: BTreeMap::new(),
        sign_in: false,
    }
}

impl Shop {
    async fn new() -> Self {
        let files = Files::with_refunds();
        let answers = files.clone();
        let asked = post(async move |Json(asked): Json<Value>| -> Response {
            match answers.answer(&asked) {
                Some(result) => {
                    let answer = json!({"jsonrpc": "2.0", "id": asked["id"], "result": result});
                    Json(answer).into_response()
                }
                None => StatusCode::ACCEPTED.into_response(),
            }
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!(
            "http://0.0.0.0:{}/mcp",
            listener.local_addr().unwrap().port()
        );
        let router = Router::new().route("/mcp", asked);
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let bench = Bench::new();
        let laptop = Laptop::joins(&bench.gateway);
        let shop = Self {
            bench,
            laptop,
            files,
            whose: connector().into(),
            url,
        };
        let (id, name, server) = (connector(), "Shop".into(), at(&shop.url));
        shop.bench
            .gateway
            .set(Adds::Connector { id, name, server })
            .unwrap();
        shop.looks().await;
        shop
    }

    fn caller(&self) -> Caller {
        let gateway = &self.bench.gateway;
        gateway.lets_in(self.laptop.id, &[Scope::Operate]).unwrap()
    }

    async fn looks(&self) {
        serving::look_again(&self.bench.gateway, self.whose)
            .await
            .unwrap();
    }

    async fn reads(&self) -> Result<SkillToReview> {
        let asked = GetConnectorSkill {
            connector: self.whose,
            uri: URI.into(),
        };
        get_connector_skill(self.bench.gateway.clone(), self.caller(), asked).await
    }

    async fn turns(&self, agreed_to: Option<&str>) -> Result<()> {
        let asked = TurnConnectorSkill {
            connector: self.whose,
            uri: URI.into(),
            agreed_to: agreed_to.map(str::to_owned),
        };
        turn_connector_skill(self.bench.gateway.clone(), self.caller(), asked).await
    }

    fn stands(&self) -> Standing {
        let state = self.bench.gateway.index().connectors[&connector()].clone();
        assert_eq!(state.skills.len(), 1);
        assert_eq!(state.skills[0].name, "refunds");
        state.skills[0].standing
    }

    fn agreed(&self) -> bool {
        let state = self.bench.gateway.index().state;
        state
            .agreed_skills_of(self.whose)
            .any(|(_, its)| its.is_on())
    }
}

#[tokio::test]
async fn a_skill_is_off_until_somebody_says_yes_to_exactly_what_it_is() {
    let shop = Shop::new().await;
    assert_eq!(shop.stands(), Standing::Off);
    assert!(!shop.agreed());
    let its = shop.reads().await.unwrap();
    assert!(its.sheet.ends_with("Read `more/a b.md`."), "{}", its.sheet);
    assert_eq!(its.files.len(), 2);
    let is_plain = |file: &FileToReview| file.since_last_time == Difference::Nothing;
    assert!(its.files.iter().all(is_plain));

    shop.files.put("skill://refunds/run.sh", "echo hi");
    shop.looks().await;
    let refused = shop.turns(Some(&its.sum)).await.unwrap_err();
    assert_eq!(refused.to_string(), CHANGED_SINCE);
    assert_eq!(shop.stands(), Standing::Off, "it never was on");

    let its = shop.reads().await.unwrap();
    shop.turns(Some(&its.sum)).await.unwrap();
    assert_eq!(shop.stands(), Standing::On);
    let again = shop.bench.opened_again();
    let state = again.index().state;
    assert!(
        state
            .agreed_skills_of(shop.whose)
            .all(|(_, its)| its.is_on())
    );

    shop.turns(None).await.unwrap();
    assert_eq!(shop.stands(), Standing::Off);
    assert!(shop.bench.gateway.index().state.agreed_skills.is_empty());
}

#[tokio::test]
async fn one_that_changed_is_off_until_somebody_says_yes_again() {
    let shop = Shop::new().await;
    let its = shop.reads().await.unwrap();
    shop.turns(Some(&its.sum)).await.unwrap();
    shop.looks().await;
    assert_eq!(shop.stands(), Standing::On);

    shop.files.put("skill://refunds/more/a%20b.md", "Else.");
    shop.files.put("skill://refunds/run.sh", "echo hi");
    shop.looks().await;
    assert!(matches!(shop.stands(), Standing::Changed { .. }));
    assert!(!shop.agreed());
    let refused = shop.turns(Some(&its.sum)).await.unwrap_err();
    assert_eq!(refused.to_string(), CHANGED_SINCE);

    let now = shop.reads().await.unwrap();
    let differs = now
        .files
        .iter()
        .map(|file| (&*file.path, file.since_last_time));
    assert_eq!(
        differs.collect::<Vec<_>>(),
        [
            ("SKILL.md", Difference::Nothing),
            ("more/a b.md", Difference::Changed),
            ("run.sh", Difference::New),
        ]
    );
    shop.turns(Some(&now.sum)).await.unwrap();
    assert_eq!(shop.stands(), Standing::On);
}

#[tokio::test]
async fn a_no_to_one_an_agent_wants_is_the_answer() {
    let shop = Shop::new().await;
    let gateway = &shop.bench.gateway;
    let from = SkillsFrom::Connector(shop.whose);
    let asks = || {
        let asked = gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                step.edit(|state| Ok(state.asks_for_skill(from.clone(), URI, 5)))
            })
        });
        asked.unwrap()
    };
    let is_wanted = || gateway.index().wanted_skills_that_are_off().count() == 1;
    assert_eq!(asks(), AskedFor::TheFirstTime);
    assert!(is_wanted());
    shop.turns(None).await.unwrap();
    assert!(!is_wanted());
    assert_eq!(shop.stands(), Standing::Off);
    assert_eq!(asks(), AskedFor::Before);
    assert!(!is_wanted());
}

#[tokio::test]
async fn a_check_for_updates_also_asks_the_connectors_that_have_skills() {
    let shop = Shop::new().await;
    let gateway = &shop.bench.gateway;
    let its = shop.reads().await.unwrap();
    shop.turns(Some(&its.sum)).await.unwrap();
    let works = tokio::spawn(gateway.clone().works());
    shop.files.put("skill://refunds/run.sh", "echo hi");
    let caller = shop.caller();
    gateway.with(|core| trying::looks_for_skills_now(&mut core.view(), &caller));
    let stands = async || shop.stands();
    let has_changed = |its: &Standing| matches!(its, Standing::Changed { .. });
    meh_testing::until(stands, has_changed).await;
    works.abort();
}

#[tokio::test]
async fn one_whose_skills_cant_be_listed_is_still_asked_again() {
    let shop = Shop::new().await;
    let whose = shop.whose;
    let is_asked = |has_more: bool| {
        let listed = OfOne {
            has_more,
            ..OfOne::default()
        };
        shop.bench.gateway.with(|core| {
            let saved = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                let listed = Arc::new(listed);
                step.change(move |state: &mut State| drop(state.skills.insert(whose, listed)));
                Ok(())
            });
            saved.unwrap();
            with_some(&core.view()).contains(&whose)
        })
    };
    assert!(is_asked(true));
    assert!(!is_asked(false));
}

#[tokio::test]
async fn a_device_that_finds_another_one_turns_off_only_what_it_had() {
    let shop = Shop::new().await;
    let gateway = &shop.bench.gateway;
    let (worker, _, thread) = with_a_thread(&shop.bench);
    let its_project = gateway.index().threads[&thread].project;
    gateway.set(project(its_project, "api")).unwrap();
    let its = shop.reads().await.unwrap();
    shop.turns(Some(&its.sum)).await.unwrap();
    let leads = serving::of(&gateway.index().state, shop.whose)
        .unwrap()
        .leads();
    let tells = async |worker, connector: &str, sum: &str| {
        let connector = connector.to_owned();
        let asked = AskConnector { thread, connector };
        let what = json!({"uri": URI, "sums": [sum], "why": "a file\ndiffers"});
        serving::ask(gateway, worker, asked, DIFFERS, what).await
    };
    tells(worker, &leads, "what it was before").await.unwrap();
    assert!(shop.agreed());
    assert!(tells(shop.laptop.id, &leads, &its.sum).await.is_err());
    assert!(tells(worker, "another", &its.sum).await.is_err());
    assert!(shop.agreed());
    shop.files.put("skill://refunds/more/a%20b.md", "Else.");
    tells(worker, &leads, &its.sum).await.unwrap();
    assert!(matches!(shop.stands(), Standing::Changed { .. }));
    assert!(!shop.agreed());
    let refused = shop.turns(Some(&its.sum)).await.unwrap_err();
    assert_eq!(refused.to_string(), CHANGED_SINCE, "one that was open");
    let now = shop.reads().await.unwrap();
    assert_ne!(now.sum, its.sum, "what's reviewed is never the old one");
    assert_eq!(now.files[1].since_last_time, Difference::Changed);
}

#[tokio::test]
async fn a_file_that_isnt_the_listed_one_is_never_shown() {
    let shop = Shop::new().await;
    let sheet = crate::mcp::skills::tests::REFUNDS.replace("Read", "Skip");
    shop.files.put(URI, &sheet);
    let refused = shop.reads().await.unwrap_err().to_string();
    assert!(refused.ends_with("Look at it again"), "{refused}");
    assert!(shop.reads().await.unwrap().sheet.contains("Skip"));
}

#[tokio::test]
async fn a_yes_goes_with_its_connector_and_when_that_leads_elsewhere() {
    let shop = Shop::new().await;
    let gateway = &shop.bench.gateway;
    let agrees = async || {
        let its = shop.reads().await.unwrap();
        shop.turns(Some(&its.sum)).await.unwrap();
        assert!(shop.agreed());
    };
    agrees().await;
    let moves = |url: &str| ChangeConnector {
        connector: connector(),
        server: at(url),
    };
    gateway.set(moves("https://shop.example.com/mcp")).unwrap();
    assert!(gateway.index().state.agreed_skills.is_empty());
    assert!(gateway.index().connectors[&connector()].skills.is_empty());

    gateway.set(moves(&shop.url)).unwrap();
    shop.looks().await;
    agrees().await;
    let connector = connector();
    gateway.set(RemoveConnector { connector }).unwrap();
    assert!(gateway.index().state.agreed_skills.is_empty());
    assert!(shop.reads().await.is_err() && shop.turns(None).await.is_err());
}

#[tokio::test]
async fn what_a_connector_can_do_comes_with_its_skills() {
    let shop = Shop::new().await;
    let caller = shop.bench.gateway.lets_in(shop.laptop.id, &[Scope::Admin]);
    let asked = GetConnectorTools {
        connector: shop.whose,
    };
    let its = get_connector_tools(shop.bench.gateway.clone(), caller.unwrap(), asked);
    let its = its.await.unwrap();
    assert_eq!(its.skills.len(), 1);
    assert_eq!(its.skills[0].uri, URI);
}
