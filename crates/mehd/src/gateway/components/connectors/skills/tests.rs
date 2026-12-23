use super::*;
use crate::{
    gateway::{
        Core, While,
        bench::{Adds, Bench, Laptop, connector, project, with_a_thread},
        components::connectors::{copies, requests::get_connector_tools},
        shared::mismatches,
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
        mismatches::Mismatch,
        tools::GetConnectorTools,
    },
    shared::{AskedFor, McpServer},
};
use meh_proto::id::ThreadId;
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

fn can_be_cloned(gateway: &Gateway, thread: ThreadId) {
    let its = gateway.index().threads[&thread].project;
    gateway.set(project(its, "api")).unwrap();
    let changes = |step: &mut Step| {
        step.edit(|state| {
            let its = state.projects.get_mut(&its).unwrap();
            its.remote = Some("github.com/acme/api".into());
            Ok(())
        })
    };
    let changed = |core: &mut Core| core.save(While::ItsTheGateway, Keep::ForSure, changes);
    gateway.with(changed).unwrap();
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
                None if asked["method"] == "skills/get" => {
                    let error = json!({"code": -32602, "message": "there's no such skill"});
                    let answer = json!({"jsonrpc": "2.0", "id": asked["id"], "error": error});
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
        tokio::spawn(shop.bench.gateway.clone().works());
        shop.looks().await;
        shop
    }

    async fn is_on(&self) -> SkillToReview {
        let its = self.reads().await.unwrap();
        self.turns(Some(&its.sum)).await.unwrap();
        assert_eq!(self.stands(), Standing::On);
        its
    }

    async fn waits_for_a_newer_one(&self) {
        let shown = async || self.shown().newer_ms;
        meh_testing::until(shown, Option::is_some).await;
        assert_eq!(self.stands(), Standing::On);
    }

    async fn has_a_copy(&self, sum: &str) -> bool {
        let gateway = &self.bench.gateway;
        let pending = gateway.with(|core| copies::pending_as(&core.view(), self.whose, sum));
        for kept_as in [copies::agreed_as(self.whose, sum), pending] {
            if copies::written(gateway, self.whose, (&kept_as, sum))
                .await
                .is_some()
            {
                return true;
            }
        }
        false
    }

    fn shown(&self) -> ConnectorSkill {
        let state = self.bench.gateway.index().connectors[&connector()].clone();
        state.skills[0].clone()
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
    let mut agreed = state.agreed_skills_of(shop.whose);
    assert!(agreed.next().is_some_and(|(_, its)| its.is_on()));

    shop.turns(None).await.unwrap();
    assert_eq!(shop.stands(), Standing::Off);
    assert!(shop.bench.gateway.index().state.agreed_skills.is_empty());
}

#[tokio::test]
async fn one_that_changed_stays_as_it_was_until_somebody_says_yes_to_the_new_one() {
    let shop = Shop::new().await;
    let its = shop.is_on().await;
    shop.looks().await;
    assert_eq!(shop.shown().newer_ms, None);

    shop.files.put("skill://refunds/more/a%20b.md", "Else.");
    shop.files.put("skill://refunds/run.sh", "echo hi");
    shop.looks().await;
    shop.waits_for_a_newer_one().await;
    assert!(shop.agreed());
    let refused = shop.turns(Some(&its.sum)).await.unwrap_err();
    assert_eq!(refused.to_string(), CHANGED_SINCE);
    let since = shop.shown().newer_ms;
    shop.looks().await;
    assert_eq!(shop.shown().newer_ms, since, "it's still the same one");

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
    assert!(shop.has_a_copy(&its.sum).await && shop.has_a_copy(&now.sum).await);
    shop.turns(Some(&now.sum)).await.unwrap();
    assert_eq!((shop.stands(), shop.shown().newer_ms), (Standing::On, None));
    let agreed = &shop.bench.gateway.index().state.agreed_skills[&shop.whose][URI];
    assert!(agreed.covers(Some(&now.sum)) && !agreed.covers(Some(&its.sum)));
}

#[tokio::test]
async fn a_new_version_thats_taken_back_or_cant_be_had_changes_nothing() {
    let shop = Shop::new().await;
    let its = shop.is_on().await;
    shop.files.put("skill://refunds/more/a%20b.md", "Else.");
    shop.looks().await;
    shop.waits_for_a_newer_one().await;
    let newer = shop.shown().sum;
    let waits = shop.bench.opened_again().with(|core| {
        crate::gateway::components::connectors::show(&mut core.view());
        let state = core.index.connectors[&connector()].clone();
        state.skills[0].clone()
    });
    assert_eq!(
        (waits.standing, waits.sum),
        (Standing::On, newer),
        "also after a restart"
    );
    shop.files.put("skill://refunds/more/a%20b.md", "More.");
    shop.looks().await;
    assert_eq!(shop.shown().newer_ms, None);

    shop.files
        .lists("skill://refunds/more/a%20b.md", "Never sent.");
    shop.looks().await;
    let state = shop.bench.gateway.index().state;
    let newer = &state.agreed_skills[&shop.whose][URI].newer;
    let newer = newer.clone().unwrap().sum;
    let refused = shop.turns(Some(&newer)).await.unwrap_err();
    assert!(refused.to_string().contains("more/a b.md"), "{refused}");
    assert_eq!((shop.stands(), shop.shown().newer_ms), (Standing::On, None));
    assert_eq!(shop.reads().await.unwrap().sum, its.sum, "that's what's on");
}

#[tokio::test]
async fn it_only_goes_on_with_all_its_files_and_a_no_in_between_wins() {
    let shop = Shop::new().await;
    let its = shop.reads().await.unwrap();
    shop.files
        .lists("skill://refunds/more/a%20b.md", "Never sent.");
    shop.looks().await;
    let broken = shop.reads().await.unwrap();
    let refused = shop.turns(Some(&broken.sum)).await.unwrap_err();
    assert!(refused.to_string().contains("more/a b.md"), "{refused}");
    assert_eq!(shop.stands(), Standing::Off);
    assert!(!shop.has_a_copy(&broken.sum).await);

    shop.files.lists("skill://refunds/more/a%20b.md", "More.");
    shop.looks().await;
    let gateway = &shop.bench.gateway;
    let turned = copies::IsTurned::begins(gateway, shop.whose, URI, &its.sum);
    turned.has_its_copy().await.unwrap();
    gateway.with(|core| turned.still_is(&core.view())).unwrap();
    shop.turns(None).await.unwrap();
    assert!(gateway.with(|core| turned.still_is(&core.view())).is_err());
}

#[tokio::test]
async fn one_its_server_doesnt_have_any_more_goes_and_one_without_a_copy_is_off() {
    let shop = Shop::new().await;
    let its = shop.is_on().await;
    let folder = shop.bench.gateway.folder().join("skills/connectors");
    let copy = folder.join(copies::agreed_as(shop.whose, &its.sum));
    std::fs::write(&copy, "Else.").unwrap();
    assert!(!shop.has_a_copy(&its.sum).await, "it isn't what it was");
    let is_back = async || shop.has_a_copy(&its.sum).await;
    meh_testing::until(is_back, |has| *has).await;

    std::fs::remove_file(&copy).unwrap();
    shop.files.put("skill://refunds/more/a%20b.md", "Else.");
    assert!(!shop.has_a_copy(&its.sum).await);
    let stands = async || shop.stands();
    let has_changed = |its: &Standing| matches!(its, Standing::Changed { .. });
    meh_testing::until(stands, has_changed).await;

    shop.is_on().await;
    shop.files.has_none();
    shop.looks().await;
    let index = shop.bench.gateway.index();
    assert!(index.state.agreed_skills.is_empty());
    assert!(index.connectors[&connector()].skills.is_empty());
}

#[tokio::test]
async fn only_a_device_that_uses_it_gets_a_copy_and_only_of_what_was_agreed_to() {
    let shop = Shop::new().await;
    let gateway = &shop.bench.gateway;
    let (worker, _, thread) = with_a_thread(&shop.bench);
    can_be_cloned(gateway, thread);
    let its = shop.is_on().await;
    let gets = async |device, sum: &str| {
        let caller = gateway.lets_in(device, &[Scope::Work]).unwrap();
        let got = copies::skill_for(gateway, &caller, sum).await.unwrap();
        got.is_some_and(|got| crate::mcp::skills::Whole::read(&got, sum).is_ok())
    };
    assert!(gets(worker, &its.sum).await);
    assert!(!gets(worker, "../key").await);
    let is_only_for = |group: Option<&str>| {
        let group = group.map(str::to_owned);
        let changes = |step: &mut Step| {
            step.edit(|state| {
                state.devices.get_mut(&worker).unwrap().group = group;
                Ok(())
            })
        };
        let changed = |core: &mut Core| core.save(While::ItsTheGateway, Keep::ForSure, changes);
        gateway.with(changed).unwrap();
    };
    is_only_for(Some("home"));
    assert!(!gets(worker, &its.sum).await, "it's for other projects");
    is_only_for(None);
    shop.files.put("skill://refunds/more/a%20b.md", "Else.");
    shop.looks().await;
    shop.waits_for_a_newer_one().await;
    let newer = shop.reads().await.unwrap().sum;
    assert!(shop.has_a_copy(&newer).await && !gets(worker, &newer).await);
    assert!(gets(worker, &its.sum).await);
    shop.turns(None).await.unwrap();
    assert!(shop.has_a_copy(&its.sum).await && !gets(worker, &its.sum).await);
}

#[tokio::test]
async fn a_device_gets_it_from_whichever_connector_still_has_it() {
    let mut shop = Shop::new().await;
    let (worker, _, thread) = with_a_thread(&shop.bench);
    let its = shop.is_on().await;
    let first = shop.whose;
    let (id, name, server) = (ConnectorId::made_at(9), "Other".into(), at(&shop.url));
    let gateway = shop.bench.gateway.clone();
    can_be_cloned(&gateway, thread);
    gateway.set(Adds::Connector { id, name, server }).unwrap();
    shop.whose = id.into();
    shop.looks().await;
    shop.turns(Some(&its.sum)).await.unwrap();
    shop.files.has_none();
    let folder = gateway.folder().join("skills/connectors");
    assert!(first < shop.whose, "it's asked first");
    std::fs::remove_file(folder.join(copies::agreed_as(first, &its.sum))).unwrap();
    let caller = gateway.lets_in(worker, &[Scope::Work]).unwrap();
    let got = copies::skill_for(&gateway, &caller, &its.sum).await;
    assert!(got.unwrap().is_some());
}

#[tokio::test]
async fn a_damaged_copy_is_noted_only_if_it_was_agreed_to() {
    let shop = Shop::new().await;
    let gateway = &shop.bench.gateway;
    let (worker, _, thread) = with_a_thread(&shop.bench);
    can_be_cloned(gateway, thread);
    let its = shop.is_on().await;
    let folder = gateway.folder().join("skills/connectors");
    let noted = || {
        gateway.with(|core| {
            let own = core.view().own();
            let taken = core.save(While::ItsTheGateway, Keep::ForSure, mismatches::take);
            let taken = taken.unwrap().into_iter();
            let its = taken.map(|its| (its.on == own, its.what));
            its.collect::<Vec<_>>()
        })
    };
    let gets = async || {
        let caller = gateway.lets_in(worker, &[Scope::Work]).unwrap();
        copies::skill_for(gateway, &caller, &its.sum).await.unwrap()
    };
    let copy = folder.join(copies::agreed_as(shop.whose, &its.sum));
    assert!(gets().await.is_some());
    std::fs::remove_file(&copy).unwrap();
    assert!(gets().await.is_some());
    assert_eq!(noted(), [], "it was only gone");
    std::fs::write(&copy, "Else.").unwrap();
    assert!(gets().await.is_some());
    let about = Mismatch::Copy {
        from: SkillsFrom::Connector(shop.whose),
        name: Some("refunds".into()),
    };
    assert_eq!(noted(), [(true, about)]);

    shop.files.put("skill://refunds/more/a%20b.md", "Else.");
    shop.looks().await;
    shop.waits_for_a_newer_one().await;
    let newer = shop.reads().await.unwrap().sum;
    let pending = gateway.with(|core| copies::pending_as(&core.view(), shop.whose, &newer));
    std::fs::write(folder.join(pending), "Else.").unwrap();
    assert!(!shop.has_a_copy(&newer).await);
    assert_eq!(noted(), [], "nobody agreed to that one yet");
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
    shop.files.put("skill://refunds/run.sh", "echo hi");
    let caller = shop.caller();
    gateway.with(|core| trying::looks_for_skills_now(&mut core.view(), &caller));
    shop.waits_for_a_newer_one().await;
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
async fn a_device_that_finds_another_one_only_makes_the_gateway_look() {
    let shop = Shop::new().await;
    let gateway = &shop.bench.gateway;
    let (worker, _, thread) = with_a_thread(&shop.bench);
    can_be_cloned(gateway, thread);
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
    shop.waits_for_a_newer_one().await;
    assert!(shop.agreed());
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
