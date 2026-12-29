use super::*;
use crate::{
    GatewayError,
    base::secrets::SecretId,
    test_harness::{Bench, Laptop, project},
};
use meh_link::{
    api::{
        Scope,
        connectors::RemoveConnector,
        projects::RemoveProject,
        settings::{Change, Named},
    },
    shared::{Connector, LegacyScope, McpServer, ProjectScope, State, setting::CantSet},
};
use meh_proto::id::{ConnectorId, ProjectId};

struct Office {
    bench: Bench,
    laptop: Laptop,
    project: ProjectId,
}

impl Office {
    fn new() -> Self {
        let bench = Bench::new();
        let laptop = Laptop::joins(&bench.gateway);
        let id = ProjectId::made_at(1);
        bench.gateway.set(project(id, "api")).unwrap();
        Self {
            bench,
            laptop,
            project: id,
        }
    }

    fn caller(&self) -> Caller {
        let gateway = &self.bench.gateway;
        gateway.lets_in(self.laptop.id, &[Scope::Admin]).unwrap()
    }

    async fn changes(&self, changes: impl Into<Vec<Change>>) -> Result<()> {
        let changes = changes.into();
        let gateway = self.bench.gateway.clone();
        change_settings(gateway, self.caller(), ChangeSettings { changes }).await
    }

    async fn asks<E: Endpoint<Answer = ()> + Setting>(&self, asked: E) -> Result<()> {
        set(self.bench.gateway.clone(), self.caller(), asked).await
    }

    fn has(&self, at: u64, connector: Connector) -> ConnectorId {
        let id = ConnectorId::made_at(at);
        let add = |state: &mut State| drop(state.connectors.insert(id, connector));
        self.bench.edits(add).unwrap();
        id
    }

    fn state(&self) -> State {
        self.bench.gateway.index().state
    }

    fn renamed(&self, name: &str) -> Change {
        Change::Name {
            of: Named::Project(self.project),
            name: name.into(),
        }
    }

    fn name(&self) -> String {
        let projects = &self.bench.gateway.index().state.projects;
        projects[&self.project].name.clone()
    }

    fn told_since(&self, before: usize) -> Vec<String> {
        self.bench.audited().split_off(before)
    }
}

#[tokio::test]
async fn changes_happen_all_or_none_with_a_line_for_each() {
    let its = Office::new();
    let before = its.bench.audited().len();
    let shown = its.bench.shown();
    let missing = Change::Name {
        of: Named::Project(ProjectId::made_at(9)),
        name: "web".into(),
    };
    let off = Change::AutomaticUpdates { on: false };
    let refused = its.changes([its.renamed("web"), off.clone(), missing]);
    let refused = refused.await.unwrap_err();
    assert!(
        matches!(refused, GatewayError::CantSet(CantSet::Gone("project"))),
        "{refused:?}"
    );
    assert_eq!(its.bench.shown(), shown);
    assert_eq!(its.told_since(before), [""; 0]);

    its.changes([its.renamed("web"), off]).await.unwrap();
    assert_eq!(its.name(), "web");
    let told = its.told_since(before);
    let [renamed, updates] = &told[..] else {
        panic!("{told:?}");
    };
    assert_eq!(updates, "turned automatic updates off");
    assert_eq!(renamed, "renamed project api to web");
}

fn tracker(is_for: LegacyScope) -> Connector {
    let secrets = [("Authorization".to_owned(), "KEY".to_owned())];
    Connector {
        name: "Tracker".into(),
        server: McpServer::Http {
            url: "https://mcp.tracker.dev".into(),
            secrets: secrets.into(),
            sign_in: true,
        },
        used_in: is_for.into(),
    }
}

#[tokio::test]
async fn what_is_sent_again_changes_nothing_and_isnt_in_the_log_twice() {
    let its = Office::new();
    let connector = its.has(1, tracker(LegacyScope::Every));
    let before = its.bench.audited().len();
    for _ in 0..2 {
        its.changes([its.renamed("web")]).await.unwrap();
        its.asks(RemoveConnector { connector }).await.unwrap();
    }
    assert_eq!(its.told_since(before).len(), 2);
    let shown = its.bench.shown();
    assert_eq!(its.bench.after_a_restart(), shown);
}

#[tokio::test]
async fn where_a_connector_is_used_changes_unless_one_there_has_its_name() {
    let its = Office::new();
    let own = its.has(1, tracker(LegacyScope::Project(its.project)));
    let everyones = its.has(2, tracker(LegacyScope::Every));
    let connectors = || its.state().projects[&its.project].connectors.clone();
    assert_eq!(connectors(), [own].into());
    let before = its.bench.audited().len();
    let everywhere = || Change::UseIn {
        whose: own.into(),
        from: LegacyScope::Project(its.project).into(),
        used_in: ProjectScope::default(),
    };
    let turns = |project, on| Change::UseInProject {
        whose: own.into(),
        project,
        on,
    };
    let refused = its.changes([everywhere()]).await.unwrap_err();
    let taken = "every project already has a connector called Tracker";
    assert_eq!(refused.to_string(), taken);
    let rename = Change::Name {
        of: Named::Connector(everyones),
        name: "Shared".into(),
    };
    its.changes([rename, everywhere()]).await.unwrap();
    assert_eq!(connectors(), [own, everyones].into());
    its.changes([turns(its.project, false)]).await.unwrap();
    assert_eq!(connectors(), [everyones].into());
    let told = [
        "renamed the connector Tracker to Shared",
        "changed where the connector Tracker can be used: Chats and all projects",
        "turned the connector Tracker off in the project api",
    ];
    assert_eq!(its.told_since(before), told);
    let missing = ProjectId::made_at(9);
    let refused = its.changes([turns(missing, true)]).await.unwrap_err();
    assert!(matches!(
        refused,
        GatewayError::CantSet(CantSet::Gone("project"))
    ));
    let shown = its.bench.shown();
    assert_eq!(its.bench.after_a_restart(), shown);
}

#[tokio::test]
async fn a_removed_project_takes_its_connectors_with_their_keys_and_ends_their_sign_ins() {
    let its = Office::new();
    let own = its.has(1, tracker(LegacyScope::Project(its.project)));
    let everyones = its.has(2, tracker(LegacyScope::Every));
    let kept = |connector| {
        let name = "KEY".to_owned();
        let all = [
            SecretId::Connector { connector, name },
            SecretId::SignIn {
                whose: connector.into(),
            },
        ];
        all.map(|id| its.bench.holds(&id))
    };
    for connector in [own, everyones] {
        let name = "KEY".to_owned();
        let bench = &its.bench;
        let key = SecretId::Connector { connector, name };
        bench.is_given(&key, "hush").unwrap();
        let token = SecretId::SignIn {
            whose: connector.into(),
        };
        bench.is_given(&token, "a token").unwrap();
    }
    let project = its.project;
    its.asks(RemoveProject { project }).await.unwrap();
    assert_eq!(
        its.state().connectors.into_keys().collect::<Vec<_>>(),
        [everyones]
    );
    assert_eq!(kept(own), [None, None]);
    assert!(kept(everyones).iter().all(Option::is_some));
    let to_end = |gateway: &Gateway| {
        let core = gateway.core();
        let all = core.secrets.to_end().values().map(|it| it.name.clone());
        all.collect::<Vec<_>>()
    };
    let its_sign_in = [SecretId::SignIn { whose: own.into() }.to_string()];
    assert_eq!(to_end(&its.bench.gateway), its_sign_in);
    assert_eq!(to_end(&its.bench.opened_again()), its_sign_in);
    let again = its.changes([Change::UseInProject {
        whose: own.into(),
        project,
        on: true,
    }]);
    let gone = again.await.unwrap_err();
    assert!(matches!(
        gone,
        GatewayError::CantSet(CantSet::Gone("connector"))
    ));
}

#[tokio::test]
async fn a_removed_project_is_gone_for_whoever_changes_it_later() {
    let its = Office::new();
    let project = its.project;
    for _ in 0..2 {
        its.asks(RemoveProject { project }).await.unwrap();
    }
    let gone = its.changes([its.renamed("web")]).await.unwrap_err();
    assert!(matches!(gone, GatewayError::CantSet(CantSet::Gone(_))));
    assert_eq!(gone.to_string(), "that project was removed");
}

#[tokio::test]
async fn a_phone_that_manages_can_change_speech_words() {
    use meh_link::{keys::DeviceKey, pairing::DeviceKind, shared::Device};
    use meh_proto::id::DeviceId;

    let its = Office::new();
    let phone = DeviceId::made_at(2);
    its.bench
        .edits(|state| {
            state.devices.insert(
                phone,
                Device::new(
                    "phone".into(),
                    DeviceKind::Phone,
                    DeviceKey::generate().public(),
                ),
            );
        })
        .unwrap();
    let caller = its.bench.gateway.lets_in(phone, &[SetWord::SCOPE]).unwrap();
    set(
        its.bench.gateway.clone(),
        caller.clone(),
        SetWord {
            word: "Cramer".into(),
            on: true,
        },
    )
    .await
    .unwrap();
    set(
        its.bench.gateway.clone(),
        caller.clone(),
        SetHeardAs {
            word: "Cramer".into(),
            heard: "Kramer".into(),
            on: true,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        its.state().words["Cramer"].heard_as,
        ["Kramer".to_owned()].into()
    );
    its.bench
        .edits(|state| {
            state
                .devices
                .get_mut(&phone)
                .unwrap()
                .turn(Scope::Manage, false);
        })
        .unwrap();
    assert!(its.bench.gateway.lets_in(phone, &[SetWord::SCOPE]).is_err());
    assert!(
        its.bench
            .gateway
            .lets_in(phone, &[SetHeardAs::SCOPE])
            .is_err()
    );
}

#[tokio::test]
async fn confirming_skills_accepts_unproven_commit_but_replayed_add_does_not() {
    let its = Office::new();
    let repo = "acme/skills";
    its.changes([Change::AddSkills {
        repository: repo.into(),
        group: None,
    }])
    .await
    .unwrap();
    its.bench
        .edits(|state| {
            state.skills.get_mut(repo).unwrap().sign_in = meh_link::shared::SignInUse::ForThisName;
        })
        .unwrap();
    let unproven = crate::shared::github::KnownRepository {
        id: 1,
        github_id: None,
        name: repo.into(),
        commit: "old".into(),
        source: Some(meh_daemon_common::git_credentials::CredentialSource::Anonymous),
        unproven_commit: Some("new".into()),
    };
    its.bench
        .gateway
        .with(|core| {
            core.save(crate::While::ItsTheGateway, Keep::ForSure, |step| {
                repositories::keep(step, repo, &unproven)
            })
        })
        .unwrap();

    its.changes([Change::AddSkills {
        repository: repo.into(),
        group: None,
    }])
    .await
    .unwrap();
    let after_replay = its
        .bench
        .gateway
        .with(|core| repositories::known_as(&core.view(), repo))
        .unwrap()
        .unwrap();
    assert_eq!(after_replay.unproven_commit.as_deref(), Some("new"));
    assert_eq!(after_replay.commit, "old");

    let missing = Change::Name {
        of: Named::Project(ProjectId::made_at(9)),
        name: "web".into(),
    };
    assert!(
        its.changes([
            Change::ConfirmSkills {
                repository: repo.into(),
            },
            missing,
        ])
        .await
        .is_err()
    );
    let after_failed_batch = its
        .bench
        .gateway
        .with(|core| repositories::known_as(&core.view(), repo))
        .unwrap()
        .unwrap();
    assert_eq!(after_failed_batch.unproven_commit.as_deref(), Some("new"));

    its.changes([Change::ConfirmSkills {
        repository: repo.into(),
    }])
    .await
    .unwrap();
    let after_confirm = its
        .bench
        .gateway
        .with(|core| repositories::known_as(&core.view(), repo))
        .unwrap()
        .unwrap();
    assert_eq!(after_confirm.unproven_commit, None);
    assert_eq!(after_confirm.commit, "new");
    assert_eq!(
        its.state().sign_in_use(repo),
        meh_link::shared::SignInUse::Always
    );
}

#[tokio::test]
async fn confirm_skills_rejects_an_unlisted_repository_without_creating_it() {
    let its = Office::new();
    let repo = "acme/unlisted";
    let err = its
        .changes([Change::ConfirmSkills {
            repository: repo.into(),
        }])
        .await
        .unwrap_err();
    assert!(matches!(err, GatewayError::CantSet(CantSet::Gone(_))));
    assert!(!its.state().skills.contains_key(repo));
}
