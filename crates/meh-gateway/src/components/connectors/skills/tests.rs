use super::*;
use crate::{
    Keep, While,
    base::secrets::SecretId,
    components::{
        connectors::requests::get_connector_tools,
        skills::tests::{copies_of, gets, given, loses, reads, sets, turns},
    },
    shared::{access::Caller, flags},
    test_harness::{Adds, Bench, Laptop, connector, project, with_a_thread},
};
use meh_daemon_common::mcp::skills::tests::Files;
use meh_link::{
    api::{
        Scope,
        connector_skills::{Difference, FileToReview, SkillToReview},
        connectors::{ChangeConnector, RemoveConnector},
        skill_sources::{Review, SetSource, SkillIsNow, SkillSource, SourceSkill},
        tools::GetConnectorTools,
    },
    shared::{AskedFor, McpServer},
};
use meh_proto::id::ThreadId;

const URI: &str = "skill://refunds/SKILL.md";

struct Shop {
    bench: Bench,
    laptop: Laptop,
    files: Files,
    whose: ToolOwner,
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
    let its = gateway.index().threads[&thread].target.project().unwrap();
    gateway.set(project(its, "api")).unwrap();
    let remote = Some("github.com/acme/api".into());
    gateway.set(Adds::Remote { id: its, remote }).unwrap();
}

impl Shop {
    async fn new() -> Self {
        let files = Files::with_refunds();
        let url = files.serve().await;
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

    fn gateway(&self) -> &Gateway {
        &self.bench.gateway
    }

    fn from(&self) -> SkillOrigin {
        SkillOrigin::Connector(self.whose)
    }

    fn source(&self) -> Option<SkillSource> {
        self.gateway().index().skill_source(&self.from()).cloned()
    }

    fn its(&self) -> SourceSkill {
        let source = self.source().unwrap();
        assert_eq!(source.skills.len(), 1);
        assert_eq!(source.skills[0].name, "refunds");
        source.skills[0].clone()
    }

    fn is(&self) -> (SkillIsNow, Option<Review>) {
        let its = self.its();
        (its.is, its.review)
    }

    async fn becomes(&self, is: SkillIsNow, review: Option<Review>) {
        meh_testing::until(async || self.is(), |now| *now == (is, review.clone())).await;
    }

    async fn is_in_use(&self) {
        let is_on = |its: &SourceSkill| its.is == SkillIsNow::On && !its.is_updating;
        meh_testing::until(async || self.its(), is_on).await;
        assert_eq!(self.its().review, None);
    }

    async fn fails_with(&self, why: &str) {
        let says = |(_, review): &(SkillIsNow, Option<Review>)| matches!(review, Some(Review::Again { because }) if because.contains(why));
        meh_testing::until(async || self.is(), says).await;
    }

    fn caller(&self) -> Caller {
        let laptop = self.laptop.id;
        self.gateway().lets_in(laptop, &[Scope::Admin]).unwrap()
    }

    async fn looks(&self) {
        serving::look_again(self.gateway(), self.whose)
            .await
            .unwrap();
        self.is_listed().await;
    }

    async fn is_listed(&self) {
        let is_shown = async || {
            let listed = self.gateway().with(|core| {
                let view = core.view();
                let its = view.mine::<State>().skills.get(&self.whose).cloned();
                its.unwrap_or_default()
            });
            let listed = listed.skills.iter();
            let listed = listed.map(|(uri, its)| (uri.clone(), its.sum.clone()));
            let shown = self.source().into_iter().flat_map(|its| its.skills);
            let shown = shown.filter_map(|its| Some((its.id, its.sum?)));
            listed.collect::<BTreeMap<_, _>>() == shown.collect()
        };
        meh_testing::until(is_shown, |is_shown| *is_shown).await;
    }

    async fn reads(&self) -> Result<SkillToReview> {
        reads(self.gateway(), &self.from(), URI).await
    }

    async fn turns(&self, to: Option<&str>) -> Result<()> {
        turns(self.gateway(), &self.from(), URI, to).await
    }

    async fn turns_on(&self) -> SkillToReview {
        let its = self.reads().await.unwrap();
        self.turns(Some(&its.sum)).await.unwrap();
        self.is_in_use().await;
        its
    }
}

const WAITS: (SkillIsNow, Option<Review>) = (SkillIsNow::On, Some(Review::HasChanged));

#[tokio::test]
async fn a_skill_is_off_until_somebody_says_yes_to_exactly_what_it_is() {
    let shop = Shop::new().await;
    assert_eq!(shop.is(), (SkillIsNow::Off, None));
    let its = shop.reads().await.unwrap();
    assert!(its.sheet.ends_with("Read `more/a b.md`."), "{}", its.sheet);
    assert_eq!(its.files.len(), 2);
    let is_plain = |file: &FileToReview| file.since_last_time == Difference::Nothing;
    assert!(its.files.iter().all(is_plain));

    shop.files.put("skill://refunds/run.sh", "echo hi");
    shop.looks().await;
    let refused = shop.turns(Some(&its.sum)).await.unwrap_err();
    assert!(refused.to_string().contains("changed just now"));
    assert_eq!(shop.is(), (SkillIsNow::Off, None), "it never was on");

    shop.turns_on().await;
    let again = shop.bench.opened_again();
    let source = again.index().skill_source(&shop.from()).cloned();
    assert_eq!(source, shop.source(), "also after a restart");
    shop.turns(None).await.unwrap();
    assert_eq!(shop.is(), (SkillIsNow::Off, None));
}

#[tokio::test]
async fn one_that_changed_stays_as_it_was_until_somebody_says_yes_to_the_new_one() {
    let shop = Shop::new().await;
    let its = shop.turns_on().await;
    shop.looks().await;
    assert_eq!(shop.is(), (SkillIsNow::On, None));

    shop.files.put("skill://refunds/more/a%20b.md", "Else.");
    shop.files.put("skill://refunds/run.sh", "echo hi");
    shop.looks().await;
    assert_eq!(shop.is(), WAITS);
    let refused = shop.turns(Some(&its.sum)).await.unwrap_err();
    assert!(refused.to_string().contains("changed just now"));
    let since = shop.source().unwrap().waits_since_ms;
    shop.looks().await;
    let still = shop.source().unwrap().waits_since_ms;
    assert_eq!(still, since, "it's still the same one");

    let now = shop.reads().await.unwrap();
    let files = now.files.iter();
    let differs = files.map(|file| (&*file.path, file.since_last_time));
    assert_eq!(
        differs.collect::<Vec<_>>(),
        [
            ("SKILL.md", Difference::Nothing),
            ("more/a b.md", Difference::Changed),
            ("run.sh", Difference::New),
        ]
    );
    let gateway = shop.gateway();
    assert_eq!(copies_of(gateway, &its.sum).len(), 1);
    assert!(copies_of(gateway, &now.sum).is_empty());
    shop.turns_on().await;
    assert_eq!(copies_of(gateway, &now.sum).len(), 1);
}

#[tokio::test]
async fn a_new_version_thats_taken_back_or_cant_be_had_changes_nothing() {
    let shop = Shop::new().await;
    shop.turns_on().await;
    shop.files.put("skill://refunds/more/a%20b.md", "Else.");
    shop.looks().await;
    assert_eq!(shop.is(), WAITS);
    shop.files.put("skill://refunds/more/a%20b.md", "More.");
    shop.looks().await;
    assert_eq!(shop.is(), (SkillIsNow::On, None));

    let more = "skill://refunds/more/a%20b.md";
    shop.files.lists(more, "Never sent.");
    shop.looks().await;
    let newer = shop.its().sum.unwrap();
    let refused = shop.reads().await.unwrap_err();
    assert!(refused.to_string().contains("more/a b.md"), "{refused}");
    shop.turns(Some(&newer)).await.unwrap();
    shop.fails_with("more/a b.md").await;
    assert_eq!(shop.is().0, SkillIsNow::On);
    assert!(copies_of(shop.gateway(), &newer).is_empty());
}

#[tokio::test]
async fn it_only_goes_on_with_all_its_files_and_a_no_in_between_wins() {
    let shop = Shop::new().await;
    let more = "skill://refunds/more/a%20b.md";
    shop.files.lists(more, "Never sent.");
    shop.looks().await;
    let broken = shop.its().sum.unwrap();
    shop.turns(Some(&broken)).await.unwrap();
    shop.fails_with("more/a b.md").await;
    assert_eq!(shop.is().0, SkillIsNow::Off);

    shop.files.lists(more, "More.");
    shop.looks().await;
    let now = shop.its().sum.unwrap();
    shop.turns(Some(&now)).await.unwrap();
    assert_eq!(shop.is(), (SkillIsNow::Coming, None));
    shop.turns(None).await.unwrap();
    shop.reads().await.unwrap();
    shop.looks().await;
    assert_eq!(shop.is(), (SkillIsNow::Off, None));
}

#[tokio::test]
async fn new_versions_go_live_by_themselves_only_once_somebody_said_so() {
    let shop = Shop::new().await;
    let trusts = SetSource {
        from: shop.from(),
        is_trusted: Some(true),
        takes_all: Some(true),
        yes: BTreeMap::new(),
        off: [].into(),
    };
    sets(shop.gateway(), trusts).await.unwrap();
    shop.becomes(SkillIsNow::On, None).await;
    let first = shop.its().sum;
    shop.files.put("skill://refunds/run.sh", "echo hi");
    shop.looks().await;
    shop.becomes(SkillIsNow::On, None).await;
    let second = shop.its().sum;
    assert_ne!(first, second);
    let has_it = async || copies_of(shop.gateway(), second.as_ref().unwrap()).len();
    meh_testing::until(has_it, |copies| *copies == 1).await;
    let elsewhere = ChangeConnector {
        connector: connector(),
        server: at("https://shop.example.com/mcp"),
    };
    shop.gateway().set(elsewhere).unwrap();
    let is_trusted = async || shop.source().is_some_and(|its| its.is_trusted);
    meh_testing::until(is_trusted, |is_trusted| !is_trusted).await;
}

#[tokio::test]
async fn one_its_server_doesnt_have_any_more_stays_on_while_theres_a_copy() {
    let shop = Shop::new().await;
    let (worker, _, thread) = with_a_thread(&shop.bench);
    can_be_cloned(shop.gateway(), thread);
    let its = shop.turns_on().await;
    shop.files.has_none();
    shop.looks().await;
    assert!(shop.its().is_gone);
    assert!(gets(shop.gateway(), worker, &its.sum).await);
    loses(shop.gateway(), &its.sum);
    assert!(!gets(shop.gateway(), worker, &its.sum).await);
    shop.fails_with("").await;
    assert_eq!(shop.is().0, SkillIsNow::Off);
}

#[tokio::test]
async fn only_a_device_that_uses_it_gets_a_copy_and_only_of_what_was_approved() {
    let shop = Shop::new().await;
    let gateway = shop.gateway();
    let (worker, _, thread) = with_a_thread(&shop.bench);
    can_be_cloned(gateway, thread);
    let its = shop.turns_on().await;
    assert!(gets(gateway, worker, &its.sum).await);
    assert!(!gets(gateway, worker, "../key").await);
    let is_only_for = |group: Option<&str>| {
        let group = group.map(str::to_owned);
        let changed = shop.bench.edits(|state| {
            state.devices.get_mut(&worker).unwrap().group = group;
        });
        changed.unwrap();
    };
    is_only_for(Some("home"));
    assert!(
        !gets(gateway, worker, &its.sum).await,
        "it's for other projects"
    );
    is_only_for(None);
    shop.files.put("skill://refunds/more/a%20b.md", "Else.");
    shop.looks().await;
    let newer = shop.reads().await.unwrap().sum;
    assert!(!gets(gateway, worker, &newer).await);
    assert!(gets(gateway, worker, &its.sum).await);
    shop.turns(None).await.unwrap();
    assert!(!gets(gateway, worker, &its.sum).await);
    assert!(given(gateway, worker).is_empty());
}

#[tokio::test]
async fn a_device_gets_it_from_whichever_connector_still_has_it() {
    let mut shop = Shop::new().await;
    let (worker, _, thread) = with_a_thread(&shop.bench);
    can_be_cloned(shop.gateway(), thread);
    let its = shop.turns_on().await;
    let first = shop.whose;
    let first_copy = copies_of(shop.gateway(), &its.sum).remove(0);
    let (id, name, server) = (ConnectorId::made_at(9), "Other".into(), at(&shop.url));
    let added = Adds::Connector { id, name, server };
    shop.gateway().set(added).unwrap();
    shop.whose = id.into();
    shop.looks().await;
    shop.turns_on().await;
    shop.files.has_none();
    assert!(first < shop.whose, "it's asked first");
    std::fs::remove_file(first_copy).unwrap();
    assert!(gets(shop.gateway(), worker, &its.sum).await);
}

#[tokio::test]
async fn a_damaged_copy_is_fetched_again_and_noted_and_a_lost_one_only_fetched() {
    let shop = Shop::new().await;
    let gateway = shop.gateway();
    let (worker, _, thread) = with_a_thread(&shop.bench);
    can_be_cloned(gateway, thread);
    let its = shop.turns_on().await;
    let noted = || {
        gateway.with(|core| {
            let own = core.view().own();
            let taken = core.save(While::ItsTheGateway, Keep::ForSure, flags::take);
            let taken = taken.unwrap().into_iter();
            let its = taken.map(|its| (its.flag.on == own, its.flag.title));
            its.collect::<Vec<_>>()
        })
    };
    let copy = copies_of(gateway, &its.sum).remove(0);
    std::fs::remove_file(&copy).unwrap();
    assert!(gets(gateway, worker, &its.sum).await);
    assert_eq!(noted(), [], "it was only gone");
    std::fs::write(&copy, "Else.").unwrap();
    assert!(gets(gateway, worker, &its.sum).await);
    let title = "A damaged copy of the skill refunds wasn't used".to_owned();
    assert_eq!(noted(), [(true, title)]);
}

#[tokio::test]
async fn a_no_to_one_an_agent_wants_is_the_answer() {
    let shop = Shop::new().await;
    let gateway = &shop.bench.gateway;
    let from = shop.from();
    let asks = || {
        let asked = gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                step.edit(|state| Ok(state.asks_for_skill(from.clone(), URI, 5)))
            })
        });
        asked.unwrap()
    };
    let wanted = (SkillIsNow::Off, Some(Review::Wanted { since_ms: 5 }));
    assert_eq!(asks(), AskedFor::TheFirstTime);
    assert_eq!(shop.is(), wanted);
    shop.turns(None).await.unwrap();
    assert_eq!(shop.is(), (SkillIsNow::Off, None));
    assert_eq!(asks(), AskedFor::Before);
    assert_eq!(shop.is(), (SkillIsNow::Off, None));
}

#[tokio::test]
async fn a_check_for_updates_also_asks_the_connectors_that_have_skills() {
    let shop = Shop::new().await;
    let gateway = &shop.bench.gateway;
    shop.turns_on().await;
    shop.files.put("skill://refunds/run.sh", "echo hi");
    let caller = shop.caller();
    gateway.with(|core| probe::looks_for_skills_now(&mut core.view(), &caller));
    shop.becomes(WAITS.0, WAITS.1).await;
}

#[test]
fn one_whose_skills_cant_be_listed_is_still_asked_again() {
    let bench = Bench::new();
    let (id, name, server) = (connector(), "Shop".into(), at("https://shop.example.com/"));
    let added = Adds::Connector { id, name, server };
    bench.gateway.set(added).unwrap();
    let whose = id.into();
    let is_asked = |has_more: bool| {
        let listed = Listed {
            has_more,
            ..Listed::default()
        };
        bench.gateway.with(|core| {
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

#[test]
fn one_whose_name_no_agent_can_use_or_another_has_is_left_out() {
    let at = |folder: &str, name: &str| ListedSkill {
        uri: format!("skill://{folder}/SKILL.md"),
        name: name.to_owned(),
        ..ListedSkill::default()
    };
    let all = [
        at("a", "refunds"),
        at("b", "../refunds"),
        at("c", "refunds"),
    ];
    let tools = |skills| ConnectorTools {
        skills,
        ..ConnectorTools::default()
    };
    let some = super::listed(&tools(all.to_vec())).unwrap();
    let uris: Vec<_> = some.skills.keys().map(String::as_str).collect();
    assert_eq!((uris, some.has_more), (vec![all[0].uri.as_str()], true));
    let only = super::listed(&tools(all[..1].to_vec())).unwrap();
    assert!(!only.has_more);
}

#[tokio::test]
async fn a_file_that_isnt_the_listed_one_is_never_shown() {
    let shop = Shop::new().await;
    let sheet = meh_daemon_common::mcp::skills::tests::REFUNDS.replace("Read", "Skip");
    shop.files.put(URI, &sheet);
    let refused = shop.reads().await.unwrap_err().to_string();
    assert!(!refused.contains("Skip"), "{refused}");
    shop.is_listed().await;
    assert!(shop.reads().await.unwrap().sheet.contains("Skip"));
}

#[tokio::test]
async fn a_review_marks_what_cant_be_seen_but_never_shows_a_key() {
    const KEY: &str = "sk-live-12345";
    let shop = Shop::new().await;
    let server = McpServer::Http {
        url: shop.url.clone(),
        secrets: [("X-Key".to_owned(), "KEY".to_owned())].into(),
        sign_in: false,
    };
    let key = SecretId::Connector {
        connector: connector(),
        name: "KEY".to_owned(),
    };
    let (id, name) = (connector(), "Shop".into());
    shop.gateway()
        .set(Adds::Connector { id, name, server })
        .unwrap();
    shop.bench.is_given(&key, KEY).unwrap();
    let becomes = async |more: &str| {
        let refunds = meh_daemon_common::mcp::skills::tests::REFUNDS;
        shop.files.put(URI, &format!("{refunds}{more}"));
        shop.looks().await;
        shop.reads().await.unwrap()
    };
    let its = becomes("Hi\u{202e}").await;
    assert!(its.sheet.ends_with("Hi[U+202E]"), "{}", its.sheet);
    let its = becomes("Use sk-live-\u{200b}12345\u{202e}").await;
    assert!(its.sheet.ends_with("Use •••"), "{}", its.sheet);
    let hidden = its.not_shown;
    assert_eq!((hidden.hidden_characters, hidden.marked_characters), (2, 0));
    let refunds = meh_daemon_common::mcp::skills::tests::REFUNDS;
    for key in [KEY, "sk-live-\u{200b}12345"] {
        let sheet = refunds.replace("Refunds: how to", &format!("With {key}"));
        shop.files.put(URI, &sheet);
        shop.looks().await;
        assert_eq!(shop.its().about, "With •••");
    }
    assert_eq!(shop.reads().await.unwrap().about, "With •••");
}

#[tokio::test]
async fn a_yes_goes_with_its_connector_and_sleeps_while_that_leads_elsewhere() {
    let shop = Shop::new().await;
    let gateway = shop.gateway();
    let (worker, _, thread) = with_a_thread(&shop.bench);
    can_be_cloned(gateway, thread);
    shop.turns_on().await;
    assert_eq!(given(gateway, worker), ["refunds"]);
    let moves = |url: &str| ChangeConnector {
        connector: connector(),
        server: at(url),
    };
    gateway.set(moves("https://shop.example.com/mcp")).unwrap();
    assert!(given(gateway, worker).is_empty());
    gateway.set(moves(&shop.url)).unwrap();
    shop.looks().await;
    shop.becomes(SkillIsNow::On, None).await;
    assert_eq!(given(gateway, worker), ["refunds"], "it's the same one");

    let connector = connector();
    gateway.set(RemoveConnector { connector }).unwrap();
    assert_eq!(shop.source(), None);
    assert!(given(gateway, worker).is_empty());
    assert!(shop.reads().await.is_err() && shop.turns(None).await.is_err());
}

#[tokio::test]
async fn what_a_connector_can_do_comes_with_its_skills() {
    let shop = Shop::new().await;
    let caller = shop.caller();
    let asked = GetConnectorTools {
        connector: shop.whose,
    };
    let its = get_connector_tools(shop.bench.gateway.clone(), caller, asked);
    let its = its.await.unwrap();
    assert_eq!(its.skills.len(), 1);
    assert_eq!(its.skills[0].uri, URI);
}
