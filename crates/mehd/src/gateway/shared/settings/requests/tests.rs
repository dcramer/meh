use super::*;
use crate::gateway::{
    GatewayError,
    base::secrets::SecretId,
    bench::{Bench, Laptop, project},
    changes::Op,
};
use meh_link::{
    api::{
        Scope,
        connectors::RemoveConnector,
        projects::RemoveProject,
        settings::{Change, Named},
    },
    shared::{Connector, For, McpServer, State, setting::CantSet},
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

fn tracker(is_for: For) -> Connector {
    let secrets = [("Authorization".to_owned(), "KEY".to_owned())];
    Connector {
        name: "Tracker".into(),
        server: McpServer::Http {
            url: "https://mcp.tracker.dev".into(),
            secrets: secrets.into(),
            sign_in: true,
        },
        is_for,
    }
}

#[tokio::test]
async fn what_is_sent_again_changes_nothing_and_isnt_in_the_log_twice() {
    let its = Office::new();
    let connector = its.has(1, tracker(For::Every));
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
async fn who_a_connector_is_for_changes_unless_they_have_one_with_that_name() {
    let its = Office::new();
    let own = its.has(1, tracker(For::Project(its.project)));
    let everyones = its.has(2, tracker(For::Every));
    let connectors = || its.state().projects[&its.project].connectors.clone();
    assert_eq!(connectors(), [own].into());
    let before = its.bench.audited().len();
    let moves = |is_for| Change::ConnectorFor {
        connector: own,
        is_for,
    };
    let refused = its.changes([moves(For::Every)]).await.unwrap_err();
    let taken = "every project already has a connector called Tracker";
    assert_eq!(refused.to_string(), taken);
    let rename = Change::Name {
        of: Named::Connector(everyones),
        name: "Shared".into(),
    };
    its.changes([rename, moves(For::Every)]).await.unwrap();
    assert_eq!(connectors(), [own, everyones].into());
    its.changes([moves(For::Project(its.project))])
        .await
        .unwrap();
    let told = [
        "renamed the connector Tracker to Shared",
        "made the connector Tracker for every project",
        "made the connector Tracker for the project api",
    ];
    assert_eq!(its.told_since(before), told);
    let missing = For::Project(ProjectId::made_at(9));
    let refused = its.changes([moves(missing)]).await.unwrap_err();
    assert!(matches!(
        refused,
        GatewayError::CantSet(CantSet::Gone("project"))
    ));
    let shown = its.bench.shown();
    assert_eq!(its.bench.after_a_restart(), shown);
}

#[tokio::test]
async fn an_older_app_renames_one_without_changing_who_its_for() {
    let mut its = Office::new();
    let own = its.has(1, tracker(For::Project(its.project)));
    let gateway = its.bench.gateway.clone();
    let renames = |id, name: &str| Op::Connector {
        id,
        name: name.into(),
        server: tracker(For::Every).server,
    };
    its.laptop.changes(&gateway, renames(own, "Issues"));
    let connectors = its.state().connectors;
    let is = (&*connectors[&own].name, &connectors[&own].is_for);
    assert_eq!(is, ("Issues", &For::Project(its.project)));
    let new = ConnectorId::made_at(2);
    its.laptop.changes(&gateway, renames(new, "Issues"));
    let another = its.laptop.signs(renames(ConnectorId::made_at(3), "issues"));
    let refused = gateway.change(its.laptop.id, &[another]).unwrap_err();
    let taken = "every project already has a connector called issues";
    assert_eq!(refused.to_string(), taken);
}

#[tokio::test]
async fn a_removed_project_takes_its_connectors_with_their_keys_and_ends_their_sign_ins() {
    let its = Office::new();
    let own = its.has(1, tracker(For::Project(its.project)));
    let everyones = its.has(2, tracker(For::Every));
    let kept = |connector| {
        let name = "KEY".to_owned();
        let all = [
            SecretId::Connector { connector, name },
            SecretId::SignIn { connector },
        ];
        all.map(|id| its.bench.holds(&id))
    };
    for connector in [own, everyones] {
        let name = "KEY".to_owned();
        let bench = &its.bench;
        let key = SecretId::Connector { connector, name };
        bench.is_given(&key, "hush").unwrap();
        let token = SecretId::SignIn { connector };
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
    let its_sign_in = [SecretId::SignIn { connector: own }.to_string()];
    assert_eq!(to_end(&its.bench.gateway), its_sign_in);
    assert_eq!(to_end(&its.bench.opened_again()), its_sign_in);
    let again = its.changes([Change::ConnectorFor {
        connector: own,
        is_for: For::Every,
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
async fn an_older_apps_change_counts_when_its_made_after_a_newer_apps() {
    let its = Office::new();
    let gateway = &its.bench.gateway;
    let id = its.project;
    let mut old = Laptop::joins(gateway);
    old.changes(
        gateway,
        Op::Project {
            id,
            name: "old".into(),
        },
    );
    its.changes([its.renamed("new")]).await.unwrap();
    assert_eq!(its.name(), "new");
    old.changes(
        gateway,
        Op::Project {
            id,
            name: "older".into(),
        },
    );
    assert_eq!(its.name(), "older");
}
