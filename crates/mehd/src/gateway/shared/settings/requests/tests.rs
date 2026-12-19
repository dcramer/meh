use super::*;
use crate::gateway::{
    GatewayError,
    bench::{Bench, Laptop, project},
    changes::Op,
};
use meh_link::{
    api::{
        Scope,
        projects::{RemoveProject, RemoveProjectServer},
        settings::{Change, Named},
    },
    shared::{McpServer, State, setting::CantSet},
};
use meh_proto::id::ProjectId;
use std::collections::BTreeMap;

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

#[tokio::test]
async fn what_is_sent_again_changes_nothing_and_isnt_in_the_log_twice() {
    let its = Office::new();
    let (project, name) = (its.project, "docs".to_owned());
    let docs = McpServer::Http {
        url: "https://docs.dev".into(),
        secrets: BTreeMap::new(),
        sign_in: false,
    };
    let has_docs = |state: &mut State| {
        let its = state.projects.get_mut(&project).unwrap();
        its.servers.insert(name.clone(), docs);
    };
    its.bench.edits(has_docs).unwrap();
    let before = its.bench.audited().len();
    let removes = RemoveProjectServer { project, name };
    for _ in 0..2 {
        its.changes([its.renamed("web")]).await.unwrap();
        its.asks(removes.clone()).await.unwrap();
    }
    assert_eq!(its.told_since(before).len(), 2);
    let shown = its.bench.shown();
    assert_eq!(its.bench.after_a_restart(), shown);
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
