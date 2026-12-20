use super::*;
use crate::gateway::{
    base::secrets::SecretId,
    bench::{Bench, Laptop, Worker},
};
use meh_link::api::{
    Report, What, WorkerCommand,
    profiles::RemoveProfile,
    settings::{Change, Grouped},
};
use serde::Serialize;
use tokio::task::JoinHandle;

const CLAUDE: Harness = Harness::ClaudeCode;
const KEY: &str = "sk-one-4f2a";

struct Office {
    bench: Bench,
    laptop: Laptop,
    atlas: Worker,
}

fn person(email: &str) -> Account {
    Account::Subscription {
        email: Some(email.into()),
        plan: None,
    }
}

fn found(harness: Harness, account: Account) -> FoundAccount {
    let models = vec![];
    FoundAccount {
        harness,
        account,
        models,
    }
}

fn is_the(asked: fn(&WorkerCommand) -> bool) -> impl Fn(&What) -> bool {
    move |what| matches!(what, What::Worker(its) if asked(&its.command))
}

fn tries_a_key(what: &What) -> bool {
    is_the(|its| matches!(its, WorkerCommand::SetKey(_)))(what)
}

fn finds(what: &What) -> bool {
    is_the(|its| matches!(its, WorkerCommand::FindAccounts(_)))(what)
}

fn tries_a_project(what: &What) -> bool {
    is_the(|its| matches!(its, WorkerCommand::UseAgentPlatform(_)))(what)
}

impl Office {
    fn new() -> Self {
        let bench = Bench::new();
        let laptop = Laptop::joins(&bench.gateway);
        let atlas = Worker::joins(&bench.gateway, 2);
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

    fn adds(
        &self,
        id: ProfileId,
        group: Option<&str>,
        from: ProfileSource,
    ) -> JoinHandle<Result<ProfileId>> {
        let group = group.map(str::to_owned);
        let asked = AddProfile { id, group, from };
        tokio::spawn(add(self.bench.gateway.clone(), self.caller(), asked))
    }

    fn a_key(&self, key: &str) -> ProfileSource {
        ProfileSource::Key {
            device: self.atlas.id,
            harness: CLAUDE,
            key: Hidden(key.into()),
        }
    }

    async fn says(&mut self, asked: fn(&What) -> bool, its: &impl Serialize) {
        let order = self.atlas.is_asked(asked).await;
        self.atlas.answers(&self.bench.gateway, order, its);
    }

    async fn adds_a_key(&mut self, id: ProfileId, key: &str) -> Result<ProfileId> {
        let adding = self.adds(id, None, self.a_key(key));
        let works = found(CLAUDE, Account::key(key.trim()));
        self.says(tries_a_key, &works).await;
        meh_testing::soon(adding).await.unwrap()
    }

    fn finishes(&self, profile: ProfileId, group: Option<&str>) -> JoinHandle<Result<ProfileId>> {
        let asked = FinishAgentSignIn {
            device: self.atlas.id,
            harness: CLAUDE,
            profile,
            group: group.map(str::to_owned),
        };
        tokio::spawn(finish(self.bench.gateway.clone(), self.caller(), asked))
    }

    fn key_of(&self, profile: ProfileId) -> Option<String> {
        self.bench.holds(&SecretId::Key { profile })
    }

    fn profiles(&self) -> std::collections::BTreeMap<ProfileId, Profile> {
        self.bench.gateway.index().state.profiles.clone()
    }

    fn is_in(&self, group: &str) {
        let group = Some(group.to_owned());
        let id = self.atlas.id;
        let gateway = &self.bench.gateway;
        gateway
            .set(Change::Group {
                of: Grouped::Device(id),
                group,
            })
            .unwrap();
    }
}

fn why(refused: Result<ProfileId>) -> String {
    refused.unwrap_err().to_string()
}

#[tokio::test]
async fn a_key_is_tried_and_then_its_there_with_its_profile() {
    let mut office = Office::new();
    let id = ProfileId::made_at(1);
    let adding = office.adds(id, None, office.a_key(&format!(" {KEY}\n")));
    let order = office.atlas.is_asked(tries_a_key).await;
    assert!(office.profiles().is_empty(), "it isn't tried yet");
    let result = Err(Failure::from("that key doesn't work"));
    let no = Report::Answer { order, result };
    office.atlas.reports(&office.bench.gateway, no);
    let refused = why(meh_testing::soon(adding).await.unwrap());
    assert!(refused.contains("that key doesn't work"), "{refused}");
    assert!(office.profiles().is_empty());
    assert_eq!(office.key_of(id), None);

    for _ in 0..2 {
        let added = office.adds_a_key(id, &format!(" {KEY}\n")).await;
        assert_eq!(added.unwrap(), id);
    }
    let other = office.adds_a_key(ProfileId::made_at(2), KEY).await;
    assert_eq!(other.unwrap(), id, "that key has a profile");
    assert_eq!(office.key_of(id).as_deref(), Some(KEY));
    assert_eq!(office.profiles().len(), 1);
    let said = format!("{:?}", office.bench.audited());
    assert!(said.contains("added profile Claude") && !said.contains("sk-one"));
}

#[tokio::test]
async fn a_profile_never_gets_another_key_than_its_own() {
    let mut office = Office::new();
    let [one, two] = [1, 2].map(ProfileId::made_at);
    office.adds_a_key(one, KEY).await.unwrap();
    office.adds_a_key(two, "sk-two-4f2a").await.unwrap();
    for another in ["sk-two-4f2a", "sk-new-4f2a", "sk-one-9c1d"] {
        let refused = why(office.adds_a_key(one, another).await);
        assert!(refused.contains("another key"), "{refused}");
    }
    assert_eq!(office.key_of(one).as_deref(), Some(KEY));
    assert_eq!(office.key_of(two).as_deref(), Some("sk-two-4f2a"));
}

#[tokio::test]
async fn a_key_only_goes_to_a_profile_that_lost_its_own_in_the_same_group() {
    let mut office = Office::new();
    let [home, work, new] = [1, 2, 3].map(ProfileId::made_at);
    let without_its_key = |group: &str| Profile {
        name: group.into(),
        harness: CLAUDE,
        account: Account::key(KEY),
        group: Some(group.into()),
    };
    let edited = office.bench.edits(|state| {
        state.profiles.insert(home, without_its_key("Home"));
    });
    edited.unwrap();
    office.is_in("Work");
    let works = found(CLAUDE, Account::key(KEY));
    let adding = office.adds(new, Some("Work"), office.a_key(KEY));
    office.says(tries_a_key, &works).await;
    let added = meh_testing::soon(adding).await.unwrap();
    assert_eq!(added.unwrap(), new);
    assert_eq!(office.key_of(home), None);

    let edited = office.bench.edits(|state| {
        state.profiles.insert(work, without_its_key("Work"));
    });
    edited.unwrap();
    let another = "sk-two-4f2a";
    let adding = office.adds(ProfileId::made_at(4), Some("Work"), office.a_key(another));
    office.says(tries_a_key, &works).await;
    let added = meh_testing::soon(adding).await.unwrap();
    assert_eq!(added.unwrap(), work);
    assert_eq!(office.key_of(work).as_deref(), Some(another));
    assert_eq!(office.key_of(home), None);
}

#[tokio::test]
async fn a_device_thats_no_part_of_the_group_isnt_given_a_key_to_try() {
    let mut office = Office::new();
    let id = ProfileId::made_at(1);
    office.is_in("Home");
    let adding = office.adds(id, Some("Work"), office.a_key(KEY));
    let refused = why(adding.await.unwrap());
    assert_eq!(
        refused,
        "gpu-2 isn't in the group Work. Use a device that is"
    );
    assert!(office.atlas.wasnt_asked(tries_a_key));

    office.is_in("Work");
    let adding = office.adds(id, Some("Work"), office.a_key(KEY));
    let works = found(CLAUDE, Account::key(KEY));
    office.says(tries_a_key, &works).await;
    meh_testing::soon(adding).await.unwrap().unwrap();
    assert_eq!(office.profiles()[&id].group.as_deref(), Some("Work"));

    office.is_in("Home");
    let again = office.adds(id, Some("Home"), office.a_key(KEY));
    let refused = why(again.await.unwrap());
    assert!(refused.contains("isn't in the group Work"), "{refused}");
}

#[tokio::test]
async fn what_a_device_found_never_changes_who_may_use_a_profile() {
    let mut office = Office::new();
    let id = ProfileId::made_at(1);
    let account = person("dana@acme.dev");
    let from = || ProfileSource::Found {
        harness: CLAUDE,
        account: account.clone(),
    };
    let added = office.adds(id, Some("Work"), from()).await.unwrap();
    assert_eq!(added.unwrap(), id);
    office.is_in("Home");
    let before = office.profiles();
    let again = office.adds(ProfileId::made_at(2), Some("Home"), from());
    assert_eq!(again.await.unwrap().unwrap(), id);
    assert_eq!(office.profiles(), before);

    for account in [
        Account::key(KEY),
        Account::ChatGpt {
            id: "oaiapp_one".into(),
            email: None,
        },
    ] {
        let from = ProfileSource::Found {
            harness: CLAUDE,
            account,
        };
        let adding = office.adds(ProfileId::made_at(3), Some("Home"), from);
        assert_eq!(why(adding.await.unwrap()), ISNT_TRIED);
    }
    assert_eq!(office.profiles(), before);

    let asked = GetAccounts {
        device: office.atlas.id,
    };
    let gets = get_accounts(office.bench.gateway.clone(), office.caller(), asked);
    let gets = tokio::spawn(gets);
    let all = [
        found(CLAUDE, account.clone()),
        found(CLAUDE, person("sam@client.co")),
        found(CLAUDE, Account::key(KEY)),
    ];
    office.says(finds, &all).await;
    let all = meh_testing::soon(gets).await.unwrap().unwrap();
    let with: Vec<_> = all.iter().map(|its| its.profiles.len()).collect();
    assert_eq!(with, [1, 0], "keys aren't accounts somebody signed in to");
}

#[tokio::test]
async fn a_cloud_project_is_tried_before_its_added() {
    let mut office = Office::new();
    let id = ProfileId::made_at(1);
    let from = ProfileSource::Cloud {
        device: office.atlas.id,
        project: "acme".into(),
        location: "global".into(),
    };
    let adding = office.adds(id, None, from);
    let harness = one_that_takes(AlsoTakes::CloudProject);
    let account = Account::AgentPlatform {
        project: "acme".into(),
        location: "global".into(),
    };
    let works = found(harness, account.clone());
    office.says(tries_a_project, &works).await;
    assert_eq!(meh_testing::soon(adding).await.unwrap().unwrap(), id);
    assert_eq!(office.profiles()[&id].account, account);
}

#[tokio::test]
async fn a_finished_sign_in_is_a_new_profile_or_the_account_it_had() {
    let mut office = Office::new();
    let [one, two] = [1, 2].map(ProfileId::made_at);
    let dana = found(CLAUDE, person("dana@acme.dev"));
    let sam = found(CLAUDE, person("sam@client.co"));

    let finishes = office.finishes(one, Some("Work"));
    office.says(finds, &[&dana]).await;
    let is = meh_testing::soon(finishes).await.unwrap();
    assert_eq!(is.unwrap(), one);
    assert_eq!(office.profiles()[&one].group.as_deref(), Some("Work"));

    let finishes = office.finishes(two, None);
    office.says(finds, &[&dana]).await;
    let refused = meh_testing::soon(finishes).await.unwrap();
    assert_eq!(why(refused), NOBODY_NEW);

    let again = office.finishes(one, None);
    office.says(finds, &[&sam]).await;
    let refused = why(meh_testing::soon(again).await.unwrap());
    assert!(refused.contains("isn't dana@acme.dev"), "{refused}");

    let again = office.finishes(one, None);
    office.says(finds, &[&sam, &dana]).await;
    let is = meh_testing::soon(again).await.unwrap();
    assert_eq!(is.unwrap(), one);
    assert_eq!(office.profiles().len(), 1);
}

#[tokio::test]
async fn a_removed_profile_never_comes_back_by_its_id() {
    let mut office = Office::new();
    let id = ProfileId::made_at(1);
    office.adds_a_key(id, KEY).await.unwrap();
    office
        .bench
        .gateway
        .set(RemoveProfile { profile: id })
        .unwrap();
    let refused = why(office.adds_a_key(id, KEY).await);
    assert!(refused.contains("was removed"), "{refused}");
    assert_eq!(office.key_of(id), None);
    assert!(office.profiles().is_empty());
}

#[tokio::test]
async fn adding_a_profile_lists_its_models_right_away() {
    let mut office = Office::new();
    let model = |id: &str| Model {
        id: id.into(),
        name: id.to_uppercase(),
        description: String::new(),
        efforts: vec!["low".into(), "high".into()],
        default_effort: Some("high".into()),
        is_default: true,
        is_older: false,
    };
    let with_model = |harness, account, id: &str| FoundAccount {
        harness,
        account,
        models: vec![model(id)],
    };
    let listed = |office: &Office, profile| {
        let index = office.bench.gateway.index();
        let all = index.models.get(&profile)?;
        Some(all.all[0].model.id.clone())
    };

    let [signed_in, by_key, by_cloud, existing] = [1, 2, 3, 4].map(ProfileId::made_at);

    let finishes = office.finishes(signed_in, None);
    let dana = with_model(CLAUDE, person("dana@acme.dev"), "opus");
    office.says(finds, &[&dana]).await;
    meh_testing::soon(finishes).await.unwrap().unwrap();
    assert_eq!(listed(&office, signed_in).as_deref(), Some("opus"));

    let adding = office.adds(by_key, None, office.a_key(KEY));
    let key = with_model(CLAUDE, Account::key(KEY), "sonnet");
    office.says(tries_a_key, &key).await;
    meh_testing::soon(adding).await.unwrap().unwrap();
    assert_eq!(listed(&office, by_key).as_deref(), Some("sonnet"));

    let cloud_from = ProfileSource::Cloud {
        device: office.atlas.id,
        project: "acme".into(),
        location: "global".into(),
    };
    let adding = office.adds(by_cloud, None, cloud_from);
    let cloud = with_model(
        Harness::Antigravity,
        Account::AgentPlatform {
            project: "acme".into(),
            location: "global".into(),
        },
        "neon",
    );
    office.says(tries_a_project, &cloud).await;
    meh_testing::soon(adding).await.unwrap().unwrap();
    assert_eq!(listed(&office, by_cloud).as_deref(), Some("neon"));

    let asked = GetAccounts {
        device: office.atlas.id,
    };
    let gets = tokio::spawn(get_accounts(
        office.bench.gateway.clone(),
        office.caller(),
        asked,
    ));
    let account = Account::Subscription {
        email: None,
        plan: Some("pro".into()),
    };
    let neon = with_model(Harness::Antigravity, account.clone(), "gemini-4-neon");
    office.says(finds, &[&neon]).await;
    meh_testing::soon(gets).await.unwrap().unwrap();
    let from = ProfileSource::Found {
        harness: Harness::Antigravity,
        account,
    };
    office.adds(existing, None, from).await.unwrap().unwrap();
    assert_eq!(listed(&office, existing).as_deref(), Some("gemini-4-neon"));
}
